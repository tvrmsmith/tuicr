use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem},
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::app::{App, FileTreeItem, FocusedPanel};
use crate::ui::diff_view::scroll_spans_by_width;
use crate::ui::styles;

const EXPANDED_GLYPH: &str = "\u{25bc}"; // ▼
const COLLAPSED_GLYPH: &str = "\u{25b6}"; // ▶
const REVIEWED_BOX: &str = "\u{25a3}"; // ▣
const UNREVIEWED_BOX: &str = "\u{25a2}"; // ▢

pub(super) fn render_file_list(
    frame: &mut Frame,
    app: &mut App,
    area: Rect,
    visible_items: &[FileTreeItem],
    lines: Vec<Line<'static>>,
) {
    let focused = app.focused_panel == FocusedPanel::FileList;

    let mut title = file_list_title(app);
    // After the filter qualifier, which keeps its precedence over every
    // grouping state: it changes what the counts mean (`gd-26r.15`). The room
    // left is the border line less its two corners.
    if let Some(status) = app.grouping_status() {
        let room = (area.width as usize).saturating_sub(2 + title.width());
        title.push_str(&status.chip(room));
    }

    let mut block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .style(styles::panel_style(&app.theme))
        .border_style(styles::border_style(&app.theme, focused));

    // Bottom border doubles as the filter status / prompt line. Using a
    // block title instead of reserving an inner row keeps the list geometry
    // (and therefore viewport_height and every scroll calculation) untouched.
    if let Some(bottom) = filter_footer(app) {
        block = block.title_bottom(bottom);
    }

    let inner = block.inner(area);
    app.file_list_inner_area = Some(inner);

    // When diff panel is focused, sync file list selection to current view
    // But preserve the current offset to not interfere with manual scrolling
    if app.focused_panel == FocusedPanel::Diff {
        let current_file_idx = app.diff_state.current_file_idx;
        for (tree_idx, item) in visible_items.iter().enumerate() {
            if let FileTreeItem::File { file_idx, .. } = item
                && *file_idx == current_file_idx
            {
                if app.file_list_state.selected() != tree_idx {
                    // Save current offset before changing selection
                    let current_offset = app.file_list_state.list_state.offset();
                    app.file_list_state.select(tree_idx);
                    // Restore offset to prevent auto-scrolling
                    *app.file_list_state.list_state.offset_mut() = current_offset;
                }
                break;
            }
        }
    }

    app.file_list_state.viewport_width = inner.width as usize;
    app.file_list_state.viewport_height = inner.height as usize;
    let max_content_width = lines.iter().map(Line::width).max().unwrap_or(0);
    app.file_list_state.max_content_width = max_content_width;

    let max_scroll_x = max_content_width.saturating_sub(inner.width as usize);
    if app.file_list_state.scroll_x > max_scroll_x {
        app.file_list_state.scroll_x = max_scroll_x;
    }
    let scroll_x = app.file_list_state.scroll_x;

    // The layout sized the panel from the rows at their natural width. A
    // grouped tree then fits its rows to the width it actually got: long
    // paths elide their middle and group counts sit flush right
    // (`docs/SIDEBAR_MODEL.md`). Panning is left alone: once the user
    // scrolls right they asked for the whole path, and `scroll_x` is
    // measured against the unelided width.
    let lines = if app.grouping.is_some() && scroll_x == 0 {
        build_tree_lines(app, visible_items, Some(inner.width as usize))
    } else {
        lines
    };

    let items: Vec<ListItem> = lines
        .into_iter()
        .map(|line| ListItem::new(scroll_spans_by_width(line, scroll_x)))
        .collect();

    // Full-row bg highlight on the selected row (no leading cursor glyph or
    // underline modifier) — mirrors how the diff view highlights its cursor
    // line.
    let list = List::new(items)
        .style(styles::panel_style(&app.theme))
        .highlight_style(styles::selected_style(&app.theme))
        .block(block);

    frame.render_stateful_widget(list, area, &mut app.file_list_state.list_state);

    // Park the terminal cursor at the end of the prompt buffer so typing has
    // a visible insertion point.
    if let Some(draft) = app.file_tree_draft() {
        let prefix = PROMPT_PAD + 2 + draft.buffer.width() as u16;
        frame.set_cursor_position(Position {
            x: (area.x + prefix).min(area.x + area.width.saturating_sub(1)),
            y: area.y + area.height.saturating_sub(1),
        });
    }
}

/// The visible tree rows as drawn, before horizontal scrolling. The layout
/// builds them once per frame: it sizes the panel to them, then renders them.
/// Rows here are at their natural width; `render_file_list` refits a grouped
/// tree to the panel once its width is known.
pub(super) fn file_tree_lines(app: &App, visible_items: &[FileTreeItem]) -> Vec<Line<'static>> {
    build_tree_lines(app, visible_items, None)
}

/// The tree rows, fitted to `fit_width` cells when it is given: grouped file
/// paths elide their middle and group counts move flush right. Without a
/// width every row keeps its full text and a group count sits one space
/// after its name.
fn build_tree_lines(
    app: &App,
    visible_items: &[FileTreeItem],
    fit_width: Option<usize>,
) -> Vec<Line<'static>> {
    let grouped = app.grouping.is_some();
    visible_items
        .iter()
        .map(|item| {
            match item {
                // The group name is rendered **verbatim** — no prettification,
                // no title-casing, no substituting a directory name for a poor
                // one. A generic name beside a large count is the cheapest
                // signal that the grouping is weak there, and papering over it
                // hides the signal (`docs/SIDEBAR_MODEL.md`).
                FileTreeItem::Group {
                    label,
                    reviewed,
                    total,
                    expanded,
                    drifted,
                    unbounded,
                    marked,
                    ..
                } => {
                    let icon = if *expanded {
                        EXPANDED_GLYPH
                    } else {
                        COLLAPSED_GLYPH
                    };
                    let marker = group_marker(*marked, *unbounded, *drifted);
                    let count = group_count(*reviewed, *total);
                    // The count is flush right, which is what makes the
                    // collapsed overview scannable as a column of sizes, so a
                    // name too wide for the panel gives way to it rather than
                    // pushing it past the right edge.
                    let (name, gap) = match fit_width {
                        Some(inner_width) => {
                            let name = elide_middle(
                                label,
                                inner_width.saturating_sub(3 + marker.width() + count.width()),
                            );
                            let gap = inner_width
                                .saturating_sub(2 + marker.width() + name.width() + count.width())
                                .max(1);
                            (name, gap)
                        }
                        None => (label.clone(), 1),
                    };
                    Line::from(vec![
                        Span::styled(format!("{icon} "), styles::dir_icon_style(&app.theme)),
                        Span::raw(marker),
                        Span::raw(name),
                        Span::raw(" ".repeat(gap)),
                        Span::styled(count, styles::dim_style(&app.theme)),
                    ])
                }
                FileTreeItem::Directory {
                    label,
                    depth,
                    expanded,
                    ..
                } => {
                    let indent = "  ".repeat(*depth);
                    let icon = if *expanded {
                        EXPANDED_GLYPH
                    } else {
                        COLLAPSED_GLYPH
                    };
                    Line::from(vec![
                        Span::raw(indent),
                        Span::styled(format!("{icon} "), styles::dir_icon_style(&app.theme)),
                        Span::raw(label.clone()),
                    ])
                }
                FileTreeItem::File {
                    file_idx,
                    label,
                    depth,
                } => {
                    let file = &app.diff_files[*file_idx];
                    let path = file.display_path();
                    let is_reviewed = app.session.is_file_reviewed(path);
                    let checkbox = if is_reviewed {
                        REVIEWED_BOX
                    } else {
                        UNREVIEWED_BOX
                    };
                    let checkbox_style = if is_reviewed {
                        styles::reviewed_style(&app.theme)
                    } else {
                        styles::pending_style(&app.theme)
                    };
                    if file.is_commit_message {
                        Line::from(vec![
                            Span::styled(format!("{checkbox} "), checkbox_style),
                            Span::raw(format!("  {}", path.display())),
                        ])
                    } else {
                        let indent = "  ".repeat(*depth);
                        let mut spans = vec![
                            Span::raw(indent),
                            Span::styled(format!("{checkbox} "), checkbox_style),
                        ];
                        // Same glyph and same ranking-by-omission as
                        // `group_marker`: a mark is the one fact on the row
                        // only the human knows, so it gets the slot right
                        // after the checkbox. An unmarked row pushes no span
                        // at all, matching how `group_marker` returns `""`
                        // and how pristine mode below drops its span outright
                        // — no fixed-width placeholder to keep aligned.
                        if app.session.is_file_marked(path) {
                            spans.push(Span::raw("? "));
                        }
                        // Pristine mode reviews unchanged code; the M/A/D
                        // badge would lie. Suppress it and leave the row as
                        // checkbox + filename.
                        if !app.is_pristine_mode {
                            let status = file.status.as_char();
                            spans.push(Span::styled(
                                format!("{status} "),
                                styles::file_status_style(&app.theme, status),
                            ));
                        }
                        // A grouped row carries the full relative path, which
                        // out-measures a narrow panel. Elide its middle so the
                        // file name — the part that distinguishes it from its
                        // siblings — survives (`docs/SIDEBAR_MODEL.md`).
                        let chrome: usize = spans.iter().map(|span| span.width()).sum();
                        let text = match fit_width {
                            Some(width) if grouped => {
                                elide_middle(label, width.saturating_sub(chrome))
                            }
                            _ => label.clone(),
                        };
                        // Generated files read as dimmed so the tree shows
                        // what is skippable at a glance. Deliberately not a
                        // glyph: `▶` already means "collapsed directory" in
                        // this panel, and the ▣/▢ checkbox stays about
                        // reviewed state alone.
                        if app.is_generated_file(path) {
                            spans.push(Span::styled(text, styles::dim_style(&app.theme)));
                        } else {
                            spans.push(Span::raw(text));
                        }
                        Line::from(spans)
                    }
                }
            }
        })
        .collect()
}

/// Drop the middle of `label` so it fits in `max_width` cells, marking the cut
/// with `…`. Two thirds of the budget go to the tail and the remainder to the
/// head, which is the 1:2 split mockup A is drawn at (`docs/SIDEBAR_MODEL.md`):
/// the tail carries the file name and the head still says which part of the
/// tree the row came from. Widths are display cells, not characters, so a
/// fullwidth segment is measured the way the panel renders it, and the walk is
/// by grapheme cluster so a combining mark cannot lead the tail (macOS hands
/// back NFD paths) nor a joiner dangle at the end of the head.
fn elide_middle(label: &str, max_width: usize) -> String {
    if label.width() <= max_width {
        return label.to_string();
    }
    if max_width <= 1 {
        return "\u{2026}".repeat(max_width);
    }

    let budget = max_width - 1;
    let tail_budget = budget * 2 / 3;
    let head_budget = budget - tail_budget;

    let mut head = String::new();
    let mut used = 0;
    for cluster in label.graphemes(true) {
        let width = cluster.width();
        if used + width > head_budget {
            break;
        }
        head.push_str(cluster);
        used += width;
    }

    let mut tail = String::new();
    let mut used = 0;
    for cluster in label.graphemes(true).rev() {
        let width = cluster.width();
        if used + width > tail_budget {
            break;
        }
        tail.insert_str(0, cluster);
        used += width;
    }

    format!("{head}\u{2026}{tail}")
}

/// A group row's `reviewed/total` badge.
fn group_count(reviewed: usize, total: usize) -> String {
    format!("{reviewed}/{total}")
}

/// The marker slot of a group row: `? ` on a group the reader marked
/// (`gd-26r.41`), `! ` on a group the size cap could not bound (`gd-26r.23`),
/// `~ ` on a group incremental assignment produced (`gd-26r.15`), nothing
/// otherwise (`docs/SIDEBAR_MODEL.md`).
///
/// **One slot, one glyph**, and `?` outranks both `!` and `~` in a row that
/// could carry more than one. `!` and `~` are engine facts, re-derivable at
/// any time by re-running the pass; the mark is the one thing on the row only
/// the human knows, and re-deriving anything never recovers it. `!` outranks
/// `~` in turn: `~` says the row is a little stale, `!` says the row will not
/// help you at all, which is the more urgent of the two and the one the count
/// column cannot say for itself. A cap-forced *split* carries neither: those
/// groups are as fresh as anything else the pass produced.
///
/// Between the expand icon and the label, never between the label and the
/// count: the count is flush right and that column is what makes a collapsed
/// overview scannable as a list of sizes (`gd-26r.31`). Restyling the label
/// instead was rejected — invisible on a theme without italics, and unreadable
/// to anyone comparing two shades.
fn group_marker(marked: bool, unbounded: bool, drifted: bool) -> &'static str {
    if marked {
        "? "
    } else if unbounded {
        "! "
    } else if drifted {
        "~ "
    } else {
        ""
    }
}

/// Columns the file list needs to show its widest row (plus a column of
/// breathing room), its title and its filter line unclipped, borders
/// included. The layout caps this, so an open prompt asks for all it allows.
pub(super) fn file_list_desired_width(app: &App, lines: &[Line]) -> u16 {
    // The prompt is typed into the bottom border; give it all the room the
    // layout allows rather than resizing the panel on every keystroke.
    if app.file_tree_draft().is_some() {
        return u16::MAX;
    }
    let rows = lines.iter().map(|line| line.width() + 1).max().unwrap_or(0);
    // Ask for the room the whole chip needs; the layout's cap still bounds
    // it, and the chip drops its advisory tail when the cap leaves too little.
    let chip = app
        .grouping_status()
        .map_or(0, |status| status.chip(usize::MAX).width());
    let title = file_list_title(app).width() + chip;
    let footer = filter_footer(app).map_or(0, |line| line.width());
    u16::try_from(rows.max(title).max(footer) + 2).unwrap_or(u16::MAX)
}

fn file_list_title(app: &App) -> String {
    let (reviewed, total) = app.review_progress();
    let mut title = format!(" Files \u{00b7} {reviewed}/{total} ");
    // A filter changes what the counts above mean, so say how much is hidden.
    if app.file_filter_active() {
        title.push_str(&format!(
            "\u{00b7} {} of {} ",
            app.file_count(),
            app.unfiltered_file_count()
        ));
    }
    let generated = app.generated_file_count();
    if generated > 0 {
        title.push_str(&format!("\u{00b7} {generated} generated "));
    }
    title
}

/// Leading `│` border plus one space before the prompt sigil.
const PROMPT_PAD: u16 = 2;

/// Bottom-border content for the file tree: the active prompt while one is
/// open, otherwise a summary of the applied filters and search.
fn filter_footer(app: &App) -> Option<Line<'static>> {
    let theme = &app.theme;

    if let Some(draft) = app.file_tree_draft() {
        return Some(Line::from(vec![
            Span::styled(
                format!(" {} ", draft.prompt.sigil()),
                styles::mode_style(theme),
            ),
            Span::styled(
                format!("{} ", draft.buffer),
                Style::default().fg(theme.fg_primary),
            ),
        ]));
    }

    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut push = |label: char, value: String| {
        if !spans.is_empty() {
            spans.push(Span::styled(
                " \u{00b7} ",
                Style::default().fg(theme.fg_dim),
            ));
        }
        spans.push(Span::styled(
            format!("{label}:"),
            Style::default().fg(theme.fg_dim),
        ));
        spans.push(Span::styled(value, Style::default().fg(theme.fg_secondary)));
    };

    // Only the filters earn a slot here: they change what the panes contain
    // and there is no other persistent cue for them. The `/` query is left
    // out on purpose — the panel is narrow (a third pattern truncates to
    // noise), and every `n`/`N` step reports the query and match position in
    // the status bar anyway.
    if let Some(include) = app.file_filter.include.as_ref() {
        push('i', include.source.clone());
    }
    if let Some(exclude) = app.file_filter.exclude.as_ref() {
        push('e', exclude.source.clone());
    }
    // Hiding reviewed files has no pattern to show, and the title fraction
    // deliberately keeps counting them, so this line is the only persistent
    // cue that rows are missing.
    if !app.show_reviewed() {
        if !spans.is_empty() {
            spans.push(Span::styled(
                " \u{00b7} ",
                Style::default().fg(theme.fg_dim),
            ));
        }
        spans.push(Span::styled(
            "reviewed hidden",
            Style::default().fg(theme.fg_secondary),
        ));
    }

    if spans.is_empty() {
        return None;
    }
    spans.insert(0, Span::raw(" "));
    spans.push(Span::raw(" "));
    Some(Line::from(spans))
}

#[cfg(test)]
mod tests {
    //! Render checks for the file tree panel, driven through the real
    //! `ui::render`: the prompt/filter line in its bottom border, the middle
    //! elision of grouped file rows, and group rows themselves.
    use super::elide_middle;
    use crate::app::tests::grouping_tests::{
        build_app_over, empty_session, make_file as file, stub_vcs_info,
    };
    use crate::app::{App, FileTreeItem, FileTreeMode, FileTreePrompt, FocusedPanel};
    use crate::grouping::changeset::Changeset;
    use crate::grouping::{GroupId, GroupSource, Grouping, PresentedGroup};
    use crate::model::{DiffFile, FileStatus, ReviewSession};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;
    use std::path::PathBuf;
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;

    /// The sidebar tests build the same app the `crate::app` tests do; only the
    /// two panel flags below are this module's own.
    fn build_app(files: Vec<DiffFile>, session: ReviewSession) -> App {
        let mut app = build_app_over(files, session);
        app.show_file_list = true;
        app.focused_panel = FocusedPanel::FileList;
        app
    }

    fn app_with(paths: &[&str]) -> App {
        let session = empty_session(&stub_vcs_info());
        build_app(paths.iter().map(|p| file(p)).collect(), session)
    }

    /// Everything above, plus a grouping recorded on the session so the group
    /// name is the record's rather than whatever the heuristics derive — the
    /// same route a refined grouping takes back out of a session file.
    fn app_with_group_named(name: &str, paths: &[&str]) -> App {
        let files: Vec<DiffFile> = paths.iter().map(|p| file(p)).collect();
        let mut session = empty_session(&stub_vcs_info());
        for file in &files {
            session.add_file(file.display_path().clone(), file.status, file.content_hash);
        }
        session.record_grouping(&Grouping::restore(
            &Changeset::from_diff_files(&files),
            vec![PresentedGroup {
                id: GroupId::new(),
                name: name.to_string(),
                source: GroupSource::Heuristics,
                new_since_full_pass: false,
                unbounded: false,
                members: paths.iter().map(|p| (*p).to_string()).collect(),
            }],
        ));

        let mut app = build_app(files, session);
        app.enable_grouping();
        app.expand_all_dirs();
        assert_eq!(
            group_row(&app).0,
            name,
            "the session restored the record's grouping, not a heuristic one"
        );
        app
    }

    /// The first group row's name and its `reviewed/total` badge.
    fn group_row(app: &App) -> (String, String) {
        app.build_visible_items()
            .iter()
            .find_map(|item| match item {
                FileTreeItem::Group {
                    label,
                    reviewed,
                    total,
                    ..
                } => Some((label.clone(), super::group_count(*reviewed, *total))),
                _ => None,
            })
            .expect("a group row")
    }

    /// The row key of the group named `label`, for toggling its mark the same
    /// way `App::toggle_group_mark_by_id` does.
    fn group_id(app: &App, label: &str) -> String {
        app.build_visible_items()
            .iter()
            .find_map(|item| match item {
                FileTreeItem::Group { id, label: l, .. } if l == label => Some(id.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no group row named {label}"))
    }

    fn draw(app: &mut App) -> Buffer {
        draw_sized(app, 120, 24)
    }

    fn draw_at(app: &mut App, width: u16) -> Buffer {
        draw_sized(app, width, 24)
    }

    fn draw_sized(app: &mut App, width: u16, height: u16) -> Buffer {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| crate::ui::render(frame, app))
            .expect("draw frame");
        terminal.backend().buffer().clone()
    }

    /// The file list alone, filling the frame.
    fn render_alone(frame: &mut ratatui::Frame, app: &mut App) {
        let items = app.build_visible_items();
        let lines = super::file_tree_lines(app, &items);
        super::render_file_list(frame, app, frame.area(), &items, lines);
    }

    fn buffer_text(buffer: &Buffer) -> String {
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Just the file-list panel's columns, so an assertion about the sidebar
    /// cannot be satisfied by the diff pane's own header. The cut comes from
    /// the inner area the renderer just stored, so it follows the split
    /// instead of restating it.
    fn sidebar_text(app: &App, buffer: &Buffer) -> String {
        let inner = app.file_list_inner_area.expect("the panel was rendered");
        let end = (inner.x + inner.width).min(buffer.area.width);
        (0..buffer.area.height)
            .map(|y| {
                (0..end)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn grouped_app_with(paths: &[&str]) -> App {
        let mut app = app_with(paths);
        for path in paths {
            app.session
                .add_file(PathBuf::from(path), FileStatus::Modified, 0);
        }
        app.enable_grouping();
        app.expand_all_dirs();
        app
    }

    /// The panel is 20% of the terminal, so at 120 columns a grouped file row
    /// has 22 inner cells less 6 of chrome (indent, checkbox, status badge) —
    /// 16 for a path of 33.
    #[test]
    fn should_elide_the_middle_of_a_grouped_path_and_keep_the_file_name() {
        let mut app = grouped_app_with(&["src/main/generated/api/v2/repo.ts"]);

        let buffer = draw(&mut app);
        let text = sidebar_text(&app, &buffer);

        assert!(
            text.contains("src/m\u{2026}v2/repo.ts"),
            "expected a middle-elided path in the tree, got:\n{text}"
        );
    }

    /// Mockup A's own rows (`docs/SIDEBAR_MODEL.md`) drawn through the
    /// renderer at the mockup's 38-cell inner width. The mockups omit the
    /// M/A/D badge, so a shipped grouped row spends 6 cells of chrome rather
    /// than the 4 they draw: 32 cells of path, split as an 11-cell head, the
    /// ellipsis and a 20-cell tail.
    #[test]
    fn should_split_the_mockup_rows_the_way_the_renderer_draws_them() {
        let mut app = app_with_group_named(
            "enterprise-host-routing",
            &[
                "src/main/github/github-enterprise-repository.ts",
                "mobile/src/tasks/github-project-host-routing-source.test.ts",
            ],
        );

        // 20% of 200 columns is a 40-cell panel, so 38 inside its border.
        let buffer = draw_at(&mut app, 200);
        let text = sidebar_text(&app, &buffer);

        assert_eq!(
            app.file_list_inner_area.map(|inner| inner.width),
            Some(38),
            "this test only measures mockup A if the panel is the mockup's width"
        );
        assert!(
            text.contains("src/main/gi\u{2026}rprise-repository.ts"),
            "expected mockup A's first row, got:\n{text}"
        );
        assert!(
            text.contains("mobile/src/\u{2026}uting-source.test.ts"),
            "expected mockup A's second row, got:\n{text}"
        );
    }

    /// A grouped sidebar holding one group a full pass produced and one
    /// incremental assignment opened, restored through the session the way a
    /// reopened review restores it — which is what makes the marker and the
    /// drift share persisted facts rather than facts about this process.
    fn drifted_app() -> App {
        let steady = ["src/auth/login.rs", "src/auth/session.rs", "docs/auth.md"];
        let arrived = ["infra/terraform/network.tf"];
        let files: Vec<DiffFile> = steady
            .iter()
            .chain(arrived.iter())
            .map(|p| file(p))
            .collect();
        let mut session = empty_session(&stub_vcs_info());
        for file in &files {
            session.add_file(file.display_path().clone(), file.status, file.content_hash);
        }
        session.record_grouping(&Grouping::restore(
            &Changeset::from_diff_files(&files),
            vec![
                PresentedGroup {
                    id: GroupId::new(),
                    name: "steady".to_string(),
                    source: GroupSource::Heuristics,
                    new_since_full_pass: false,
                    unbounded: false,
                    members: steady.iter().map(|p| (*p).to_string()).collect(),
                },
                PresentedGroup {
                    id: GroupId::new(),
                    name: "arrivals".to_string(),
                    source: GroupSource::Incremental,
                    new_since_full_pass: true,
                    unbounded: false,
                    members: arrived.iter().map(|p| (*p).to_string()).collect(),
                },
            ],
        ));

        let mut app = build_app(files, session);
        app.enable_grouping();
        app.expand_all_dirs();
        app
    }

    /// One file in four arrived since the last full pass, and the header says
    /// so after the counts, in plain text, with the command that fixes it.
    #[test]
    fn should_report_drift_in_the_sidebar_header_with_the_command_that_clears_it() {
        let mut app = drifted_app();

        // 20% of 180 columns is a 36-cell panel, which is the narrowest header
        // that holds the counts and the whole advisory.
        let buffer = draw_at(&mut app, 180);
        let text = sidebar_text(&app, &buffer);

        assert!(
            text.contains("Files \u{00b7} 0/4 \u{00b7} 25% new \u{00b7} :regroup"),
            "expected the drift chip after the counts, got:\n{text}"
        );
    }

    /// The advisory goes whole rather than truncating to `:regr`, and the
    /// percentage — the part the slot exists for — stays.
    #[test]
    fn should_drop_the_regroup_advice_from_a_header_too_narrow_for_it() {
        let mut app = drifted_app();

        let buffer = draw_at(&mut app, 150);
        let text = sidebar_text(&app, &buffer);

        assert!(
            text.contains("Files \u{00b7} 0/4 \u{00b7} 25% new"),
            "expected the drift share to survive the narrow header, got:\n{text}"
        );
        assert!(
            !text.contains(":regr"),
            "expected no truncated advisory, got:\n{text}"
        );
    }

    /// The marker sits between the expand icon and the label. The count column
    /// stays flush right, which is the whole reason it does not sit there.
    #[test]
    fn should_mark_only_the_group_incremental_assignment_opened() {
        let mut app = drifted_app();

        let buffer = draw_at(&mut app, 180);
        let text = sidebar_text(&app, &buffer);

        let marked = text
            .lines()
            .find(|line| line.contains("arrivals"))
            .expect("the drifted group has a row");
        let unmarked = text
            .lines()
            .find(|line| line.contains("steady"))
            .expect("the full-pass group has a row");
        assert!(
            marked.contains("\u{25bc} ~ arrivals"),
            "expected the marker before the label, got:\n{text}"
        );
        assert!(
            marked.trim_end().ends_with("0/1"),
            "the count stays flush right beside the marker, got: {marked}"
        );
        assert!(
            !unmarked.contains('~'),
            "a group a full pass produced carries no marker, got: {unmarked}"
        );
    }

    /// The same slot, the other glyph (`gd-26r.23`): a group the size cap's one
    /// split pass could not bound says so with `!`, and the split it *could*
    /// make says nothing at all — those pieces are ordinary groups of the pass.
    ///
    /// Restored through the session like the drift marker above, because a
    /// reopened review never regroups and the row has to keep saying it.
    #[test]
    fn should_mark_only_the_group_the_size_cap_could_not_bound() {
        let flat = ["src/gen/a.rs", "src/gen/b.rs"];
        let split = ["src/api/c.rs"];
        let files: Vec<DiffFile> = flat.iter().chain(split.iter()).map(|p| file(p)).collect();
        let mut session = empty_session(&stub_vcs_info());
        for file in &files {
            session.add_file(file.display_path().clone(), file.status, file.content_hash);
        }
        session.record_grouping(&Grouping::restore(
            &Changeset::from_diff_files(&files),
            vec![
                PresentedGroup {
                    id: GroupId::new(),
                    name: "generated".to_string(),
                    source: GroupSource::Heuristics,
                    new_since_full_pass: false,
                    unbounded: true,
                    members: flat.iter().map(|p| (*p).to_string()).collect(),
                },
                PresentedGroup {
                    id: GroupId::new(),
                    name: "client \u{b7} api".to_string(),
                    source: GroupSource::Heuristics,
                    new_since_full_pass: false,
                    unbounded: false,
                    members: split.iter().map(|p| (*p).to_string()).collect(),
                },
            ],
        ));

        let mut app = build_app(files, session);
        app.enable_grouping();
        app.expand_all_dirs();

        let buffer = draw_at(&mut app, 180);
        let text = sidebar_text(&app, &buffer);

        let marked = text
            .lines()
            .find(|line| line.contains("generated"))
            .expect("the unbounded group has a row");
        let piece = text
            .lines()
            .find(|line| line.contains("client"))
            .expect("the split piece has a row");
        assert!(
            marked.contains("\u{25bc} ! generated"),
            "expected the marker before the label, got:\n{text}"
        );
        assert!(
            marked.trim_end().ends_with("0/2"),
            "the count stays flush right beside the marker, got: {marked}"
        );
        assert!(
            !piece.contains('!') && !piece.contains('~'),
            "a piece the split pass did bound carries no marker, got: {piece}"
        );
    }

    /// A group the reader marked (`gd-26r.41`) says so with `?` in the same
    /// slot `!` and `~` share.
    #[test]
    fn a_marked_group_renders_the_mark_before_its_name() {
        let mut app = app_with_group_named("host-routing", &["src/host.ts", "src/routing.ts"]);
        let id = group_id(&app, "host-routing");
        app.session.toggle_group_mark(&id);

        let buffer = draw(&mut app);
        let text = sidebar_text(&app, &buffer);

        assert!(
            text.contains("\u{25bc} ? host-routing"),
            "expected the mark glyph before the label, got:\n{text}"
        );
    }

    /// The mark outranks `!`: both are engine-visible facts about the same
    /// group, but `!` is re-derivable from the partition at any time and the
    /// mark is the one fact on the row only the human supplied. Losing it to
    /// `!` in the shared slot would make it invisible on exactly the group
    /// the reader most wanted to flag.
    #[test]
    fn the_mark_outranks_the_unbounded_glyph_on_a_marked_group() {
        let flat = ["src/gen/a.rs", "src/gen/b.rs"];
        let files: Vec<DiffFile> = flat.iter().map(|p| file(p)).collect();
        let mut session = empty_session(&stub_vcs_info());
        for file in &files {
            session.add_file(file.display_path().clone(), file.status, file.content_hash);
        }
        session.record_grouping(&Grouping::restore(
            &Changeset::from_diff_files(&files),
            vec![PresentedGroup {
                id: GroupId::new(),
                name: "generated".to_string(),
                source: GroupSource::Heuristics,
                new_since_full_pass: false,
                unbounded: true,
                members: flat.iter().map(|p| (*p).to_string()).collect(),
            }],
        ));

        let mut app = build_app(files, session);
        app.enable_grouping();
        app.expand_all_dirs();
        let id = group_id(&app, "generated");
        app.session.toggle_group_mark(&id);

        let buffer = draw(&mut app);
        let text = sidebar_text(&app, &buffer);

        assert!(
            text.contains("? generated"),
            "expected the mark to win the shared slot, got:\n{text}"
        );
        assert!(
            !text.contains("! generated"),
            "the unbounded glyph must not appear once the group is marked, got:\n{text}"
        );
    }

    /// The mark outranks `~` for the same reason it outranks `!`: drift is
    /// re-derivable from `new_since_full_pass`, the mark is not.
    #[test]
    fn the_mark_outranks_the_drift_glyph_on_a_marked_group() {
        let mut app = drifted_app();
        let id = group_id(&app, "arrivals");
        app.session.toggle_group_mark(&id);

        let buffer = draw_at(&mut app, 180);
        let text = sidebar_text(&app, &buffer);

        assert!(
            text.contains("? arrivals"),
            "expected the mark to win the shared slot, got:\n{text}"
        );
        assert!(
            !text.contains("~ arrivals"),
            "the drift glyph must not appear once the group is marked, got:\n{text}"
        );
    }

    /// File rows have no marker slot of their own (`gd-26r.41`): the mark
    /// lands between the checkbox and the status char, the same glyph a
    /// marked group carries.
    #[test]
    fn a_marked_file_row_renders_the_mark_between_the_checkbox_and_the_status_char() {
        let mut app = app_with(&["src/main.rs"]);
        app.session.toggle_file_mark(&PathBuf::from("src/main.rs"));

        let text = buffer_text(&draw(&mut app));

        assert!(
            text.contains("\u{25a2} ? M main.rs"),
            "expected the mark between the checkbox and the status char, got:\n{text}"
        );
    }

    /// An unmarked row must render exactly as it did before this feature: no
    /// placeholder column standing in for the absent mark.
    #[test]
    fn an_unmarked_file_row_renders_no_mark_column() {
        let mut app = app_with(&["src/main.rs"]);

        let text = buffer_text(&draw(&mut app));

        assert!(
            text.contains("\u{25a2} M main.rs"),
            "expected the plain checkbox-status-name row, got:\n{text}"
        );
        assert!(
            !text.contains('?'),
            "an unmarked row must carry no mark glyph, got:\n{text}"
        );
    }

    /// Toggled off, the sidebar is the plain file tree again: no chip, no
    /// marker, nothing about a grouping that is not on screen.
    #[test]
    fn should_carry_no_grouping_chrome_in_the_ungrouped_sidebar() {
        let mut app = drifted_app();
        app.toggle_grouping();

        let buffer = draw_at(&mut app, 180);
        let text = sidebar_text(&app, &buffer);

        assert!(
            !text.contains("new"),
            "expected no drift chip in the ungrouped header, got:\n{text}"
        );
        assert!(
            !text.contains('~'),
            "expected no marker on a directory tree, got:\n{text}"
        );
    }

    #[test]
    fn scroll_preserves_partial_wide_and_combining_graphemes() {
        use ratatui::text::Line;
        let line = Line::from("界e\u{301}/next");
        assert_eq!(
            super::scroll_spans_by_width(line.clone(), 1).to_string(),
            " e\u{301}/next"
        );
        assert_eq!(super::scroll_spans_by_width(line, 3).to_string(), "/next");
    }

    #[test]
    fn should_measure_a_fullwidth_path_in_cells_not_characters() {
        // Fourteen characters, twenty-three cells: measured as characters this
        // fits in a 16-cell row and is handed to ratatui to clip.
        let label = "日本語/設定/読み込み.rs";

        let elided = elide_middle(label, 16);

        assert!(
            elided.width() <= 16,
            "elided to {} cells: {elided}",
            elided.width()
        );
        assert!(
            elided.starts_with("日本") && elided.ends_with("込み.rs"),
            "expected head and tail of the path, got {elided}"
        );
    }

    /// Both cuts have to land on a grapheme boundary at every width, so no
    /// combining mark ever leads the tail and no joiner ever dangles at the end
    /// of the head.
    fn assert_cuts_on_cluster_boundaries(label: &str) {
        let boundaries: Vec<usize> = label
            .grapheme_indices(true)
            .map(|(at, _)| at)
            .chain(std::iter::once(label.len()))
            .collect();

        for max_width in 2..=label.width() {
            let elided = elide_middle(label, max_width);
            let Some((head, tail)) = elided.split_once('\u{2026}') else {
                continue;
            };
            assert!(
                boundaries.contains(&head.len()),
                "head cut mid-cluster at width {max_width}, got {elided:?}"
            );
            assert!(
                boundaries.contains(&(label.len() - tail.len())),
                "tail cut mid-cluster at width {max_width}, got {elided:?}"
            );
        }
    }

    /// macOS hands paths back in NFD, so an accented component is a base
    /// character followed by a combining mark. The reverse walk that builds the
    /// tail reaches the mark first; taking it without its base stacks it on the
    /// ellipsis.
    #[test]
    fn should_not_orphan_a_combining_mark_onto_the_ellipsis() {
        assert_cuts_on_cluster_boundaries("src/ge\u{301}ne\u{301}re\u{301}/api/v2/fo\u{301}rm.rs");
    }

    /// The head has the mirror problem: a zero-width joiner or variation
    /// selector costs nothing to admit, so the head can keep one whose partner
    /// it then rejects.
    #[test]
    fn should_not_dangle_a_joiner_before_the_ellipsis() {
        assert_cuts_on_cluster_boundaries(
            "src/\u{1f468}\u{200d}\u{1f4bb}/wo\u{fe0f}rk/v2/handler\u{fe0f}.rs",
        );
    }

    #[test]
    fn should_stop_eliding_once_the_user_pans_the_panel() {
        let mut app = grouped_app_with(&["src/main/generated/api/v2/repo.ts"]);
        app.file_list_state.scroll_x = 1;

        let buffer = draw(&mut app);
        let text = sidebar_text(&app, &buffer);

        assert!(
            text.contains("src/main/generate"),
            "panning asks for the whole path, not an elided one, got:\n{text}"
        );
    }

    /// Elision is the grouped sidebar's answer to full paths. The ungrouped
    /// tree under `Flat` draws the same full paths and is out of this slice's
    /// scope: it clips and leans on horizontal panning, not on a directory
    /// tree, which `Flat` does not draw.
    #[test]
    fn should_leave_an_ungrouped_flat_path_unelided() {
        let mut app = app_with(&["src/main/generated/api/v2/repo.ts"]);
        app.file_tree_mode = FileTreeMode::Flat;
        app.expand_all_dirs();

        let buffer = draw(&mut app);
        let text = sidebar_text(&app, &buffer);

        // 22 inner cells less 4 of chrome: the row clips at `generated`.
        assert!(
            text.contains("src/main/generated"),
            "expected the clipped head of the path, got:\n{text}"
        );
        assert!(
            !text.contains('\u{2026}'),
            "the ungrouped tree clips rather than elides, got:\n{text}"
        );
    }

    /// A name too wide for the panel must not push the count off the row: the
    /// flush-right `reviewed/total` is what makes the collapsed overview
    /// scannable as a column of sizes.
    #[test]
    fn should_keep_a_group_count_on_the_row_when_the_name_is_too_wide() {
        let mut app = app_with_group_named(
            "enterprise-host-routing",
            &["src/main/github/host.ts", "src/main/github/routing.ts"],
        );

        // 22 inner cells: a 23-cell name and a 3-cell count cannot both fit.
        let buffer = draw(&mut app);
        let text = sidebar_text(&app, &buffer);

        let (name, count) = group_row(&app);
        assert!(
            name.width() + count.width() > 22,
            "this test only bites if the name would otherwise clip the count"
        );
        assert!(
            text.contains("enter\u{2026}st-routing 0/2"),
            "expected the name to give way to the count, got:\n{text}"
        );
    }

    /// Panning turns the group row's elision off for the same reason it does on
    /// file rows: the pan is how the user reads the rest of a long name.
    #[test]
    fn should_stop_eliding_a_group_name_once_the_user_pans_the_panel() {
        let mut app = app_with_group_named(
            "enterprise-host-routing",
            &["src/main/github/host.ts", "src/main/github/routing.ts"],
        );
        app.file_list_state.scroll_x = 1;

        let buffer = draw(&mut app);
        let text = sidebar_text(&app, &buffer);

        assert!(
            text.contains("nterprise-host-rout"),
            "the panned row draws the name unelided, got:\n{text}"
        );
        assert!(
            !text.contains('\u{2026}'),
            "and drops the ellipsis the unpanned row carries, got:\n{text}"
        );
    }

    #[test]
    fn should_draw_a_group_row_collapsed_and_expanded() {
        let mut app = app_with_group_named("host-routing", &["src/host.ts", "src/routing.ts"]);

        let buffer = draw(&mut app);
        let expanded = sidebar_text(&app, &buffer);

        assert!(
            expanded.contains("\u{25bc} host-routing"),
            "an expanded group is drawn with the open glyph, got:\n{expanded}"
        );
        assert!(
            expanded
                .lines()
                .any(|row| row.contains("host-routing ") && row.ends_with(" 0/2")),
            "the count is flush right against the panel edge, got:\n{expanded}"
        );
        assert!(
            expanded.contains("src/host.ts"),
            "an expanded group lists its members, got:\n{expanded}"
        );

        app.collapse_all_dirs();
        let buffer = draw(&mut app);
        let collapsed = sidebar_text(&app, &buffer);

        assert!(
            collapsed
                .lines()
                .any(|row| row.contains("\u{25b6} host-routing ") && row.ends_with(" 0/2")),
            "a collapsed group keeps its count, got:\n{collapsed}"
        );
        assert!(
            !collapsed.contains("src/host.ts"),
            "a collapsed group emits no rows below it, got:\n{collapsed}"
        );
    }

    #[test]
    fn should_render_the_prompt_sigil_and_buffer_while_a_prompt_is_open() {
        let mut app = app_with(&["src/main.rs", "README.md"]);
        app.begin_file_tree_prompt(FileTreePrompt::Include);
        for ch in r"\.rs$".chars() {
            app.file_tree_prompt_insert_char(ch);
        }

        let text = buffer_text(&draw(&mut app));

        assert!(
            text.contains(r"i \.rs$"),
            "expected the include prompt in the tree border, got:\n{text}"
        );
    }

    #[test]
    fn should_render_applied_filters_in_the_border_after_the_prompt_closes() {
        let mut app = app_with(&["src/main.rs", "tests/smoke.rs", "README.md"]);
        app.begin_file_tree_prompt(FileTreePrompt::Include);
        for ch in r"\.rs$".chars() {
            app.file_tree_prompt_insert_char(ch);
        }
        app.commit_file_tree_prompt();
        app.begin_file_tree_prompt(FileTreePrompt::Exclude);
        for ch in "^tests/".chars() {
            app.file_tree_prompt_insert_char(ch);
        }
        app.commit_file_tree_prompt();

        let text = buffer_text(&draw(&mut app));

        assert!(
            text.contains(r"i:\.rs$") && text.contains("e:^tests/"),
            "expected both applied patterns in the tree border, got:\n{text}"
        );
        // Title reports the filtered count against the unfiltered total.
        assert!(
            text.contains("1 of 3"),
            "expected a filtered/total count in the tree title, got:\n{text}"
        );
    }

    #[test]
    fn should_leave_the_border_clean_when_no_filter_is_set() {
        let mut app = app_with(&["src/main.rs"]);

        let text = buffer_text(&draw(&mut app));

        assert!(
            !text.contains("i:") && !text.contains("e:"),
            "unfiltered tree should not advertise filters, got:\n{text}"
        );
    }

    #[test]
    fn should_announce_hidden_reviewed_files_in_the_border() {
        let mut app = app_with(&["src/main.rs", "README.md"]);
        app.set_show_reviewed(false);

        let text = buffer_text(&draw(&mut app));

        assert!(
            text.contains("reviewed hidden"),
            "expected the reviewed-hidden cue in the tree border, got:\n{text}"
        );
    }

    #[test]
    fn should_keep_the_progress_fraction_in_the_title_while_hiding_reviewed_files() {
        let mut app = app_with(&["src/main.rs", "README.md"]);
        let reviewed = app
            .diff_files
            .iter()
            .position(|file| file.display_path().display().to_string() == "README.md")
            .expect("README.md in the diff");
        app.toggle_reviewed_for_file_idx(reviewed, false);

        app.set_show_reviewed(false);

        let text = buffer_text(&draw(&mut app));
        // Counting the hidden row as not-shown would render `0/1` here.
        assert!(
            text.contains("1/2"),
            "expected progress over the whole population, got:\n{text}"
        );
    }

    #[test]
    fn should_not_advertise_hiding_when_reviewed_files_are_shown() {
        let mut app = app_with(&["src/main.rs"]);

        let text = buffer_text(&draw(&mut app));

        assert!(
            !text.contains("reviewed hidden"),
            "default state should not advertise hiding, got:\n{text}"
        );
    }

    #[test]
    fn should_size_the_file_list_to_its_widest_row_on_a_wide_terminal() {
        let mut app = app_with(&["src/main.rs", "README.md"]);

        let text = buffer_text(&draw_sized(&mut app, 200, 24));

        let list = app.file_list_area.expect("file list rendered");
        // Widest rows are `  ▢ M main.rs` and `▢ M README.md` (13 columns),
        // plus one column of breathing room and both borders.
        assert_eq!(list.width, 13 + 1 + 2, "{text}");
        let diff = app.diff_area.expect("diff rendered");
        assert_eq!(diff.x, list.x + list.width);
        assert_eq!(list.width + diff.width, 200);
        assert!(text.contains("Files · 0/2"), "{text}");
    }

    #[test]
    fn should_not_reserve_badge_columns_in_pristine_mode() {
        let mut app = app_with(&["a_long_file_name.rs"]);
        app.is_pristine_mode = true;

        let text = buffer_text(&draw_sized(&mut app, 200, 24));

        // `▢ a_long_file_name.rs` (21 columns, no M/A/D badge), plus one
        // column of breathing room and both borders.
        let list = app.file_list_area.expect("file list rendered");
        assert_eq!(list.width, 21 + 1 + 2, "{text}");
    }

    #[test]
    fn should_widen_the_file_list_to_fit_its_title() {
        let mut app = app_with(&["a.rs", "b.lock"]);
        app.generated_files.insert(PathBuf::from("b.lock"));

        let text = buffer_text(&draw_sized(&mut app, 200, 24));

        // The generated count makes the title the widest thing in the panel;
        // it ends one space before the corner.
        assert!(text.contains(" generated ┐"), "{text}");
    }

    #[test]
    fn should_cap_the_file_list_at_a_fifth_of_the_width() {
        let mut app =
            app_with(&["src/a_file_name_far_too_long_to_fit_in_a_fifth_of_the_screen.rs"]);

        draw_sized(&mut app, 120, 24);

        assert_eq!(app.file_list_area.expect("file list rendered").width, 24);
    }

    #[test]
    fn should_give_an_open_tree_prompt_the_whole_cap() {
        let mut app = app_with(&["src/main.rs"]);
        app.begin_file_tree_prompt(FileTreePrompt::Include);

        draw_sized(&mut app, 120, 24);

        assert_eq!(app.file_list_area.expect("file list rendered").width, 24);
    }

    #[test]
    fn should_widen_the_file_list_to_show_an_applied_filter() {
        let mut app = app_with(&["src/main.rs", "src/lib.rs"]);
        let pattern = r"^src/(main|lib|util)\.rs$";
        app.begin_file_tree_prompt(FileTreePrompt::Include);
        for ch in pattern.chars() {
            app.file_tree_prompt_insert_char(ch);
        }
        app.commit_file_tree_prompt();

        let text = buffer_text(&draw_sized(&mut app, 200, 24));

        assert!(text.contains(&format!("i:{pattern}")), "{text}");
        assert!(app.file_list_area.expect("file list rendered").width < 40);
    }

    #[test]
    fn nested_horizontal_scroll_moves_every_row() {
        let mut app = app_with(&["a/b/c/long_filename.rs"]);
        app.file_tree_mode = FileTreeMode::Nested;
        app.expand_all_dirs();
        let mut terminal = Terminal::new(TestBackend::new(18, 8)).unwrap();
        terminal
            .draw(|frame| render_alone(frame, &mut app))
            .unwrap();
        app.file_list_state.scroll_x = 4;
        terminal
            .draw(|frame| render_alone(frame, &mut app))
            .unwrap();
        let text = buffer_text(terminal.backend().buffer());
        assert!(text.contains("▼ c/"), "{text}");
        assert!(text.contains("▢ M long"), "{text}");
    }

    #[test]
    fn pristine_mode_width_excludes_the_status_badge() {
        let mut app = app_with(&["file.rs"]);
        app.is_pristine_mode = true;
        let mut terminal = Terminal::new(TestBackend::new(30, 8)).unwrap();
        terminal
            .draw(|frame| render_alone(frame, &mut app))
            .unwrap();
        assert_eq!(app.file_list_state.max_content_width, 9);
    }
}
