# Configuration

tuicr reads a TOML config file at startup.

| Platform      | Path                                                                          |
| ------------- | ----------------------------------------------------------------------------- |
| Linux / macOS | `$XDG_CONFIG_HOME/tuicr/config.toml` (default: `~/.config/tuicr/config.toml`) |
| Windows       | `%APPDATA%\tuicr\config.toml`                                                 |

Local themes live in the sibling `themes/` directory:

| Platform      | Theme directory                                                       |
| ------------- | --------------------------------------------------------------------- |
| Linux / macOS | `$XDG_CONFIG_HOME/tuicr/themes/` (default: `~/.config/tuicr/themes/`) |
| Windows       | `%APPDATA%\tuicr\themes\`                                             |

Unknown keys are ignored with a startup warning.

Startup warnings come from sources that do not know about each other — the
config parse, a theme, the VCS backend, the refine arm — so a single run can
raise several. They share one slot in the status bar and are shown in turn, each
for a few seconds and tagged `(2/3)` while more are waiting. None is dropped,
whatever else warned first.

## Full example

```toml
theme = "catppuccin-mocha"
appearance = "system"
theme_dark = "gruvbox-dark"
theme_light = "gruvbox-light"

diff_view = "side-by-side"
image_protocol = "auto"
ignore_whitespace = "auto" # or true / false; omitted defaults to false
commit_order = "descending"
initial_commit_selection = "all"
include_untracked = true
staged_markers = false
show_file_list = true
minimal_ui = false
file_list_position = "left"
show_pr_checks = false
show_pr_comments = true
pr_comments_visibility = "unresolved"
file_tree = "nested"
show_commits = true
show_reviewed = true
mouse = true
mouse_scroll_lines = 3
leader = ","
editor = "nvim"
comment_vim = false
q_quits = false
copy_on_quit = "ask"
comment_tab_width = 4
wrap = false
wrap_style = "flow"
export_legend = true # superseded by [export].legend
relative_line_numbers = false
word_diff = true
cursor_line = true
search_highlight = true
render_markdown = true
render_markdown_diffs = false
transparent_background = true
scroll_offset = 5
hunk_jump_align = "visible"
no_update_check = false
review_watch_interval_ms = 1000
single_file_view = false
username = "user"
diff_watch_interval_ms = 0

backend = "libgit2"

# Clipboard mechanism override. Omit for automatic per-environment detection
# (the default). When set, it is an ordered list tried in turn.
# clipboard = ["arboard", "osc52"]

# Command that receives copied text on stdin, tried first. It gets 5 seconds;
# on failure tuicr warns and falls back to the normal order.
# clipboard_command = "tmux load-buffer -"

comment_types = [
  { id = "note", label = "question", definition = "ask for clarification", color = "yellow" },
  { id = "suggestion", definition = "possible improvements" },
  { id = "issue", definition = "problems to fix" },
  { id = "praise", definition = "positive feedback" },
  { id = "nit", label = "nitpick", definition = "small optional tweaks", color = "#d19a66" },
]

[ignore_whitespace_overrides] # only used with ignore_whitespace = "auto"
rs = false                    # keep Rust whitespace changes
custom = true                 # ignore whitespace in *.custom files

[grouping]
refine = false
refine_timeout_ms = 180000
refine_model = "claude-opus-5"
# vertex_project = "my-project"   # defaults to your credentials' project
vertex_location = "global"
regroup_threshold = 75
feedback = true

[forge]
comment_type_prefix = true
comment_type_format = "[{LABEL}] "
pr_search = "review-requested:@me draft:false"

[export]
intro = "I reviewed your code and have the following comments. Please address them."
scope_line = true
pr_metadata = true
comments_header = "## Local tuicr Comments"
remote_comments_header = "## Existing GitHub Comments"
legend = true
session_header = true
code_context = false

[generated]
collapse = true
count = true
```

## Options

| Key                        | Default      | Description                                                                                                                                                |
| -------------------------- | ------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `theme`                    | (none)       | Explicit theme name. See [Themes](#themes) for bundled names and local theme lookup.                                                                       |
| `appearance`               | `system`     | `dark`, `light`, or `system`. Used when no explicit theme is set.                                                                                          |
| `theme_dark`               | (none)       | Theme name for dark appearance (paired with `theme_light`).                                                                                                |
| `theme_light`              | (none)       | Theme name for light appearance (paired with `theme_dark`).                                                                                                |
| `diff_view`                | `unified`    | `unified` or `side-by-side`. Toggle in-app with `:diff`.                                                                                                   |
| `image_protocol`           | `auto`       | Controls what `Enter` on a PR-description media row does: `auto`, `kitty`, `sixel`, or `iterm2` open the in-TUI media viewer; `off` always falls back to the external opener. `auto` uses the terminal's detected protocol, except that a detected `kitty` under Orca or zellij, where kitty graphics don't render, becomes `sixel` when the terminal supports it and the external opener otherwise; a terminal with no graphics protocol also gets the external opener. |
| `commit_order`             | `descending` | Inline commit selector order: `descending` (newest on top, the default) or `ascending` (oldest on top).                                                    |
| `initial_commit_selection` | `all`        | Which commits are selected when a multi-commit review first opens: `all`, or `oldest` to start on just the oldest commit and walk forward with `(` / `)`.  |
| `ignore_whitespace`        | `false`      | Whitespace comparison for local Git, jj, and hg diffs: `false` compares normally, `true` ignores all whitespace, and `"auto"` chooses by file extension. PR diffs are unchanged. See [Whitespace comparison](#whitespace-comparison). |
| `ignore_whitespace_overrides` | (none)    | Table of extension-to-boolean overrides, used only with `ignore_whitespace = "auto"`. `true` ignores whitespace; `false` compares normally. |
| `include_untracked`        | `true`       | Include untracked files in local Git working-tree and unstaged reviews, including `-r ... -w` and selector status checks. Set `false` to skip the untracked-file scan; tracked and staged changes remain visible. |
| `staged_markers`           | `false`      | Set `true` to mark staged (`●`) and unstaged (`○`) lines in both diff layouts of a combined staged and unstaged Git review (`tuicr -w`). Each combined diff load then reads the staged and unstaged diffs, including during diff watching. |
| `show_file_list`           | `true`       | Whether the file list panel is visible on startup. Toggle with `<leader>e`.                                                                                |
| `minimal_ui`               | `false`      | Diff-focused presentation: hides the brand header, the diff panel frame, and the status footer's contents while idle (the row stays reserved for commands and messages), and opens on the first file instead of the overview. Toggle with `:set minimal!`. |
| `file_list_position`       | `left`       | `left` or `right`: which side of the diff the file list and comment navigator sit on. `<leader>h` / `<leader>l` move focus toward the pane on that side. |
| `compact_folders` | `false` | Deprecated alias for `file_tree = "compact"`. Honoured only when `file_tree` is unset. |
| `show_pr_checks`           | `false`      | Whether PR CI checks are fetched and shown. Set to `true` to include GitHub check rollups.                                                           |
| `show_pr_comments`         | `true`       | Whether PR conversation comments are fetched and shown. Set to `false` to skip PR comments.                                                         |
| `pr_comments_visibility`   | `unresolved` | Default visibility for PR review comment threads: `unresolved` (default), `all` (resolved/outdated threads shown muted), or `hide`. Seeds each review that starts at the default; `:comments` still switches mid-session and a restored session keeps its saved visibility. |
| `file_tree`                | `nested`     | File list layout. `nested` gives every directory its own row; `compact` joins a run of single-child directories into one row (`src/main/github/`); `flat` drops directory rows entirely and labels each file with its full path. **Ungrouped tree only** — the grouped sidebar has no directory rows in any mode. Fixed for the session. |
| `show_commits`             | `true`       | Whether the inline commit selector pane is shown when a multi-commit review opens, including reviews opened later from the selector or a PR. Toggle it for the current review with `<leader>s` or `:set commits!`. |
| `show_reviewed`            | `true`       | Whether files already marked reviewed appear in the file tree and the diff. Set `false` to start a session showing only what is left. Toggle with `:set reviewed!`. |
| `mouse`                    | `true`       | Wheel scrolling, clicks, and drag-to-select.                                                                                                               |
| `mouse_scroll_lines`       | `3`          | Lines scrolled per mouse wheel tick in the diff, file list, comment list, help, and summary views; the commit list moves its cursor this many rows. Must be between 1 and 100; other values are ignored with a startup warning. |
| `leader`                   | `;`          | Single-character prefix for panel focus, sidebar toggles, and review-comment shortcuts. Invalid multi-character values are ignored with a startup warning. |
| `editor`                   | `$EDITOR`    | Editor command for the `e` / `:edit` handoff, split with shell-like quoting rules (e.g. `"code -w"`). Falls back to `$EDITOR`, then `vi`. |
| `comment_vim`              | `false`      | Vim modal editing in the comment box; toggle at runtime with `:vim`. When off, default emacs/readline bindings.                                            |
| `q_quits`                  | `false`      | Restore bare `q` as a quit key in review modes. `:q`, `ZZ`, and `ZQ` work regardless of this setting.                                                     |
| `copy_on_quit`             | `"ask"`      | Whether `:wq`, `:x`, and `ZZ` copy the review to the clipboard when comments exist. `"ask"` prompts on `:wq`/`:x` and copies on `ZZ`; `"always"` copies without asking; `"never"` saves and quits without copying (for workflows that hand comments off with `tuicr review`). `--stdout` always exports. |
| `comment_tab_width`        | `4`          | Spaces inserted by Tab while typing in the vim comment box (Insert mode).                                                                                  |
| `wrap`                     | `false`      | Line wrap in the diff view. Toggle with `:set wrap!`.                                                                                                      |
| `wrap_style`               | `flow`       | Where wrapped unified diff rows continue: `flow` wraps from the left edge, `gutter` keeps wrapped content after the line-number gutter, leaving continuation rows without a line number or change bar. |
| `relative_line_numbers`    | `false`      | Show gutter numbers as rendered-row distances from the cursor; the cursor line keeps its own line number. Toggle with `:set relativenumber!`.              |
| `word_diff`                | `true`       | Pair each changed line's old and new versions and give the words that differ a stronger background. Lines rewritten past recognition stay unemphasized. Toggle with `:set worddiff!`. |
| `cursor_line`              | `true`       | Highlight the current cursor line and visual selection.                                                                                                    |
| `search_highlight`         | `true`       | Highlight `/` search matches in the diff view. Clear at runtime with `Esc`; `n` / `N` re-enable.                                                           |
| `render_markdown`          | `true`       | Render markdown (headings, emphasis, lists, tables, code blocks) in the PR description panel, review comments, and PR conversation comments. Collapsible `<details>` sections fold in the PR description panel. Remote forge review threads stay raw. `false` shows the highlighted source. Editing, export, and submit always use the raw markdown. |
| `render_markdown_diffs`    | `false`      | Render `.md` and `.markdown` diffs as markdown instead of highlighted source. Reads the full file at load, and a failed read shows source and a warning. Gerrit reviews skip the read, so a modified, renamed, or copied file there shows source with no warning. |
| `transparent_background`   | `true`       | Let the terminal background show through panels. `false` paints the theme's `panel_bg`.                                                                    |
| `scroll_offset`            | `0`          | Minimum lines visible above and below the cursor when scrolling (like Vim's `scrolloff`).                                                                  |
| `hunk_jump_align`          | `visible`    | Where `]`/`[` hunk jumps and `}`/`{` file jumps leave their target: `visible` scrolls hunk jumps only as far as needed and keeps a file jump's new file header at the top, `top` puts the target at the top and `center` centers it. `top` and `center` leave `scroll_offset` lines above the target when the diff has them. |
| `no_update_check`          | `false`      | Skip startup update check when `true`.                                                                                                                     |
| `review_watch_interval_ms` | `1000`       | Poll interval for persisted review-session changes. Set to `0` to disable automatic local-session reloads.                                                 |
| `single_file_view`         | `false`      | Start in single-file view for supported review targets. Pristine `--all-files` mode always starts in single-file view.                                     |
| `username`                 | `"user"`     | Display name stamped on local comments and used as the viewer identity for local comment coloring.                                                         |
| `diff_watch_interval_ms`   | `0`          | Poll interval for re-reading the local diff so uncommitted changes show without `:e`. The same tick refreshes the commit pane, including the "Staged changes" and "Unstaged changes" rows (in Git repos both rows always stay, even when a side is empty). A commit-range review, from `-r` or picked in the commit selector, keeps its range in the pane. With `-w` it refreshes only those two rows. Without it the pane never gains them. `0` (default) disables it. Ignored for PR and `--all-files` reviews. |
| `backend`                  | `libgit2`    | Git backend: `libgit2` or `cli`. Sparse-checkout repos auto-route to `cli`.                                                                                |
| `clipboard`                | (none)       | Ordered list of clipboard mechanisms for `:clip` / visual yank, e.g. `["arboard", "osc52"]`. Values: `arboard`, `pbcopy`, `subprocess` (xclip/wl-copy), `osc52`. Omit the key for automatic per-environment detection. |
| `clipboard_command`        | (none)       | Shell command that receives copied text on stdin, e.g. `"tmux load-buffer -"`. Tried before any other method. It must read all of the text and exit 0 within 5 seconds; a slower command is killed. If it fails or times out, tuicr copies with the normal order and warns, naming the failure and the method that copied instead: on the status bar, or on stderr after exit for the `:wq` copy. |
| `comment_types`            | (none)       | Comment categories. Untyped by default. See [Comment types](#comment-types).                                                                               |
| `generated`                | (table)      | Collapse and progress settings for files `.gitattributes` marks `linguist-generated` or `gitlab-generated`. Collapsed by default. See [Generated files](#generated-files). |
| `export_legend`            | `true`       | Include the `Comment types:` legend in the exported review. Superseded by `legend` under [Export](#export).                                                |

## Git diff generation

The default `libgit2` backend uses patience diff and the indent heuristic to
keep changes aligned with code blocks. Set `backend = "cli"` to use Git's diff
output and its configured diff algorithm. These choices affect local Git
reviews; pull-request diffs come from the forge.

## Whitespace comparison

`ignore_whitespace = "auto"` ignores whitespace in files with extensions
`json`, `js`, `jsx`, `mjs`, `cjs`, `ts`, `tsx`, and `rs`. Unknown extensions,
extensionless files, Python, and YAML compare normally unless overridden.

Use `[ignore_whitespace_overrides]` to replace the decision for an extension.
For example, `rs = false` keeps Rust whitespace changes and `custom = true`
ignores whitespace in `*.custom` files. Values keep the same meaning regardless
of the built-in defaults. Keys are case-insensitive extensions without a leading
dot, path, or glob. The table is ignored with a warning outside auto mode.

Auto mode is a review heuristic, not a guarantee of equivalent behavior:
whitespace inside strings can still matter in the listed languages. These
settings affect only local VCS diffs; pull-request diffs are unchanged.

## Themes

Bundled themes:

`dark`, `light`, `ayu-light`, `ayu-mirage`, `onedark`, `github-light`, `github-dark`, `github-dark-colorblind`, `catppuccin-latte`, `catppuccin-frappe`, `catppuccin-macchiato`, `catppuccin-mocha`, `everforest-dark`, `everforest-light`, `gruvbox-dark`, `gruvbox-light`, `nord-dark`, `nord-light`, `nord-dark-high-contrast`, `nord-light-high-contrast`, `solarized-light`, `solarized-dark`, `tokyo-night-storm`, `tokyo-night-day`.

Local themes:

- `--theme <name>` and config `theme = "<name>"` first check bundled theme names, then try `<themes dir>/<name>.toml`.
- `theme_dark` and `theme_light` follow the same bundled-then-local lookup.
- Bundled names win if a local file uses the same name.
- TOML comments are supported, so local theme files can document where palette values came from.

### Local theme file format

Local theme files are flat TOML files with required palette keys matching tuicr's UI colors.
Use the checked-in example for a complete file, then adjust the palette values to taste.

```toml
# ~/.config/tuicr/themes/my-theme.toml
# Local theme file names are selected by theme name.
# `theme = "my-theme"` loads `my-theme.toml` from the local themes directory.

panel_bg = "#011627"
bg_highlight = "#1d3b53"
fg_primary = "#c3ccdc"
fg_secondary = "#a1aab8"
# Optional: color selection markers independently of focused pane borders.
selection_marker = "#242d38"
# `syntax_theme` points to a local `.tmTheme` file, relative to this file.
syntax_theme = "my-theme.tmTheme"

# Remaining keys are required. See `examples/tuicr-teal.toml` for the full list.
diff_add = "#21c7a8"
diff_del = "#ff5874"
status_bar_bg = "#252c3f"
mode_bg = "#82aaff"
```

Notes:

- Palette color keys are required, except for the optional `selection_marker`.
- Color values accept named terminal colors or `#RRGGBB`.
- `syntax_theme` is optional. When present it must point to a local `.tmTheme` file.
- Relative `syntax_theme` paths resolve relative to the local theme TOML file. If the local theme TOML file is a symlink and the syntax theme is not beside the symlink, tuicr also looks beside the symlink target.
- If `syntax_theme` is omitted, tuicr falls back to a bundled dark or light syntax theme based on the local theme background.
- If the configured syntax theme is missing or invalid, tuicr warns and uses the bundled syntax theme while keeping the local UI theme.
- `theme`, `theme_dark`, and `theme_light` may name either a bundled theme or a local theme file without the `.toml` suffix.
- A ready-to-copy example lives at [`examples/tuicr-teal.toml`](../examples/tuicr-teal.toml) with its matching [`examples/tuicr-teal-syntax.tmTheme`](../examples/tuicr-teal-syntax.tmTheme) syntax theme.

To try the checked-in example locally:

```sh
mkdir -p ~/.config/tuicr/themes
cp examples/tuicr-teal.toml examples/tuicr-teal-syntax.tmTheme ~/.config/tuicr/themes/
tuicr --theme tuicr-teal
```

### Selection markers

Local themes can set the optional `selection_marker` color independently of
`border_focused`, which otherwise colors both diff cursor markers/range bars and
focused pane borders. Selector arrows also use `selection_marker` when set;
omitting it preserves each indicator's existing appearance.

For matching marker and highlight colors, set these in your **local theme file**:

```toml
selection_marker = "#242d38" # optional marker foreground
cursor_line_bg = "#242d38"   # existing diff cursor-row background
bg_highlight = "#242d38"     # existing list/visual-selection background
```

The marker setting does not change row backgrounds, focused pane borders, or
informational text. PR numbers and commit hashes continue to use `cursor_color`.
It does not add backgrounds to selected commit-range rows that previously had none.
Values accept the same named colors or `#RRGGBB` syntax as other theme colors;
an invalid value rejects the theme. Switching themes uses the new theme's marker
setting; cancelling a theme preview restores the original setting.

### Resolution precedence

When multiple sources are set, tuicr resolves the theme in this order:

1. `--theme <THEME>` flag
2. `theme` in the config file
3. `theme_dark` + `theme_light` in config (chosen by appearance)
4. `theme_dark` alone or `theme_light` alone in config (appearance ignored)
5. `--appearance <MODE>` flag (only when no explicit theme or variants are set)
6. `appearance` in config (only when no explicit theme or variants are set)
7. Bundled default (`system`)

Invalid `--theme` values cause an immediate non-zero exit. The same is true when a selected
local theme file exists but is invalid. Invalid config-selected local themes emit startup warnings
and fall back through normal precedence.

## Syntaxes

Diffs are highlighted with the grammars bundled from [bat](https://github.com/sharkdp/bat). For a
language they lack, drop its Sublime Text grammar (`*.sublime-syntax`) into the sibling
`syntaxes/` directory (`~/.config/tuicr/syntaxes/` on Linux / macOS, `%APPDATA%\tuicr\syntaxes\`
on Windows). It applies to the file extensions the grammar's `file_extensions` lists.

Grammars that `extends:` another (a Sublime Text 4 feature) are not supported. A file that fails to
parse is skipped with a startup warning, as is one with an empty context list in a `push`/`set` list
(`push: [[]]`) or a non-string `escape`, which crash the grammar loader. Loading any grammar here adds about 200ms to startup.

## Comment types

Comment categories control:

- The classification badge shown in the TUI (color + label)
- The `[TYPE]` tag in the exported markdown and in comments submitted to a forge
- The Tab cycle order in comment mode

### Fields

| Field        | Required | Description                                                                             |
| ------------ | -------- | --------------------------------------------------------------------------------------- |
| `id`         | yes      | Stable internal value. Saved in sessions and used for matching.                         |
| `label`      | no       | Visible tag in the UI, export, and submitted comments (`[QUESTION]`, `[NITPICK]`). Defaults to `id` uppercased. |
| `definition` | no       | Guidance text for LLMs, included in the exported `Comment types:` legend.               |
| `color`      | no       | Comment badge / border color. Terminal name (`yellow`, `light_red`) or hex (`#RRGGBB`). |

### Defaults

If `comment_types` is missing, comments are **untyped** (`None`): no `[TYPE]` tag is prepended on
submit or export, and no badge is shown in the TUI. Define `comment_types` to opt into
classifications.

### The `None` type

`None` is always available regardless of config — it is the default when no types are configured,
and it is appended to the end of the Tab cycle when they are, so you can always leave a comment
untyped. An untyped comment never renders a `[TYPE]` tag, a badge, or a legend entry (file-level
comments still keep their `File-level:` marker on submit).

### `tuicr review add --type`

When `comment_types` is configured, `tuicr review add --type <id>` warns on stderr if `<id>` is not
one of them, listing the ids that are. The comment is still stored and the command still exits `0`,
so scripted callers keep working. With `comment_types` unset there is nothing to check against and
no warning is emitted.

### Replacement semantics

`comment_types` is a full replacement of the _configured_ types. If you define 2 types, those 2 —
plus `None` — are available, and the first configured type becomes the default. Invalid entries are
ignored with startup warnings; if every entry is invalid, tuicr falls back to `None` only.

### Minimal example

```toml
comment_types = [
  { id = "question", definition = "ask for clarification" },
  { id = "blocker", color = "red", definition = "must be fixed before merge" },
]
```

## Grouping

The sidebar groups a review's files by concern instead of by directory. The groups are computed by local heuristics, instantly and offline, and that is the default. The `[grouping]` section turns on a second arm: one model call that revises the heuristic grouping before you see it.

```toml
[grouping]
refine = true
refine_timeout_ms = 180000
refine_model = "claude-opus-5"
vertex_project = "my-project"
vertex_location = "global"
regroup_threshold = 75
feedback = true
```

| Key                 | Default            | Description                                                                                                                                                        |
| ------------------- | ------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `refine`            | `false`            | Revise the heuristic grouping with one model call at startup. Requires Google Cloud credentials (see below). Off by default: it costs money and it blocks the review until the grouping is final. |
| `refine_timeout_ms` | `180000`           | How long to wait for **one** attempt before giving up and opening with the heuristic grouping. A response tuicr cannot read is retried once with its own full budget, so the worst case is twice this. Must be greater than zero; values above `86400000` (one day) are clamped to it with a warning. |
| `refine_model`      | `claude-opus-5`    | Publisher model id. Anthropic (`claude-*`) and Google (`gemini-*`) models are both understood.                                                                     |
| `vertex_project`    | (from credentials) | Google Cloud project billed for the call. Falls back to `GOOGLE_CLOUD_PROJECT`, then to the `quota_project_id` in your credentials file.                           |
| `vertex_location`   | `global`           | Vertex region.                                                                                                                                                     |
| `feedback`          | `true`             | Ask what you made of the grouping, once per session, on the first `:w` or `:send`. `false` turns off the prompt and the `x` mark together: the whole mechanism, nothing half-on. |
| `regroup_threshold` | `75`               | The drift percentage — the `n% new` the sidebar header counts — at which tuicr regroups on its own. Heuristics-only whatever `refine` says: the automatic regroup is instant, offline and free, and never costs a model call. `0` turns it off; values above `100` are refused with a warning. |

How much the model thinks is not configurable. Low effort is what the shipped model was measured at; the alternative is slower, dearer, and better on only some changesets, which is not a setting anyone can be advised on.

**Refine blocks.** The grouping is not shown until it is final, and the call typically takes 30–70 seconds on a large changeset — sometimes longer. Press `esc`, `q` or `Ctrl-C` to stop waiting and continue with the heuristic grouping immediately.

Where the wait appears depends on how the diff was chosen, because refine runs as soon as there is a changeset to group:

- **A target given on the command line** — `tuicr -r`, `--revisions`, `--working-tree`, `--all-files`, `tuicr pr <n>`. The changeset exists before the review opens, so the wait is a progress line on stderr showing the file count and the elapsed time, and the review opens when it ends.
- **A target picked inside tuicr** — bare `tuicr`, or bare `tuicr pr`, which opens the picker. The screen is already up, so the same wait is drawn as a panel over it once the diff loads, and the review is behind it when it ends.

Either way the wait happens once per target you pick, and again each time you pick another one. Only picking refines: leaving the target selector with `esc` restores what was on screen without a call, even when that means going back to the working tree. Changing what is *in* an open review — toggling which commits of the range you are looking at, `:reload`, a PR re-fetch — does not refine again: the target is the same one, and each reshuffle would otherwise cost another blocking call. Reopening a session that already has a saved grouping keeps that grouping rather than refining over it, and says so in a warning rather than passing silently.

The cancel keys need a terminal on stdin. When there is not one — a run with no controlling terminal, such as CI or a detached process — the wait keeps its timeout but loses its cancel key, and `Ctrl-C` ends tuicr as usual instead of opening the heuristic session.

Cancelling, timing out, a network failure, a response tuicr cannot read — all land in the same place: the review opens with the heuristic grouping, which never fails and always covers every file. Refine can only improve the grouping or leave it alone; it can never leave you without one.

**A lapsed login asks first.** Before sending anything, tuicr checks that your credentials still refresh. When they do not, it stops and asks: `l` runs `gcloud auth application-default login` and checks again, `r` checks again after you log in somewhere else, `Enter` or `Esc` opens the review on the heuristic grouping, and `q` quits tuicr. With no terminal on stdin nobody can answer, so tuicr falls back to the heuristics without asking.

**A repaired answer says so.** An answer that invents a path, places one twice, or omits one is not rejected: the offending placement is repaired against the heuristic grouping and counted, and the count is shown as a startup warning (`docs/GROUPS_CONTRACT.md`). A warning there means the grouping you are reading is partly tuicr's, not the model's.

Grouping is off entirely with `--no-grouping`, which also skips refine.

**The sidebar is a toggle, not a startup-only setting.** `<leader>g`, or `:set groups!`, switches between the grouped list and the plain directory tree at any point in a review. Whichever one you start in is the one `--no-grouping` decides; the other is a keypress away. Toggling off keeps the grouping, so toggling back is instant and never regroups — and never refines, whatever `refine` says. `:regroup` remains the only way to ask for a new grouping. Each sidebar also remembers its own expanded rows, so a trip through the other one leaves your arrangement exactly as you left it.

Starting with `--no-grouping` and then pressing `<leader>g` computes the grouping there and then, with the heuristics alone.

**A very drifted review regroups itself.** Files that appear while a review is open — a `:reload`, a switch to a different range of commits — are filed into the existing groups without disturbing what you are reading, and the header counts how much of the review that accounts for (`42% new`). When that number reaches `regroup_threshold`, tuicr runs a full heuristic pass rather than letting you read a grouping that no longer describes the changeset. It lands the way `:regroup` does: all groups collapse, the cursor moves to the collapsed group holding the file you are on, and the diff pane does not move.

The threshold is deliberately high, and the backstop never refines: it is free, instant and offline, so a crossing cannot spend money or make you wait. It also fires on the same number the header shows, so it can only happen after you have watched it approach — and never on the frame a session reopens, because reopening shows you yesterday's groups.

**tuicr asks what you made of the grouping.** Press `x` on a group or file row that looks wrong and it carries a `?`; that costs one keystroke and says nothing about where the file belongs. Then the first `:w` or `:send` of a grouped review opens a prompt: a verdict of useful, mixed or useless, which is required, up to seven tags, and a note if you want to leave one. The marks you made along the way are shown there, not re-picked — on a 400-file review no prompt can offer you a list to tick, which is the whole reason marking happens while you read.

Enter submits and `Esc` skips, and either answer settles the session: you are not asked again until you reopen the review. `:grouping feedback` reopens the prompt whenever grouping is on, which is the way back in if you skipped and then changed your mind. Quitting never asks, whatever is unsaid. Reviews with no grouping at all are never asked either, and a heuristics-only review is — that is the free path most reviews take and its verdict counts.

`feedback = false` turns all of it off, the prompt and the marks together. A prompt that fires on `:w` with no way to silence it is how you teach someone to stop hitting `:w`.

### Credentials for refine

Refine calls Vertex AI directly over HTTPS with your existing application default credentials. Run `gcloud auth application-default login` once, and set a project if `gcloud` has not:

```sh
export GOOGLE_CLOUD_PROJECT=my-project
```

Only user credentials are supported. tuicr treats a service account key as a failed login and asks what to do, as above.

### Overriding the arm for one run

Each of the three Vertex settings also reads an environment variable, **and the variable wins over the config file**. Use the file for what this machine normally does, and a variable for one run that does something else — trying another model, or billing a different project — without editing a file and remembering to edit it back:

```sh
TUICR_REFINE_MODEL=gemini-3-flash-preview tuicr
```

| Variable                | Overrides         |
| ----------------------- | ----------------- |
| `TUICR_REFINE_MODEL`    | `refine_model`    |
| `TUICR_VERTEX_PROJECT`  | `vertex_project`  |
| `TUICR_VERTEX_LOCATION` | `vertex_location` |

In full, the project resolves as `TUICR_VERTEX_PROJECT`, then `vertex_project`, then `GOOGLE_CLOUD_PROJECT`, then the `quota_project_id` in the credentials file.

## Forge

Settings under the `[forge]` section control how tuicr submits reviews to GitHub, GitLab, Gitea,
Bitbucket, Azure DevOps, and Gerrit.

```toml
[forge]
comment_type_prefix = false
```

| Key                   | Default | Description                                                                                                                                                                 |
| --------------------- | ------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `comment_type_prefix` | `true`  | Prepend `[TYPE] ` to comment bodies on submit (e.g. `[ISSUE] Magic number should be a constant`). The tag uses the type's `label`, uppercased — the same text the TUI badge and export show. Set to `false` to send the raw comment body without a classification tag. |
| `comment_type_format` | `"[{LABEL}] "` | Template for that prefix. `{label}` is the type's `label` as written in `comment_types` (or its `id`), `{LABEL}` the same uppercased. Must contain one of them, otherwise it is ignored with a startup warning. Only affects submitted comments; the TUI badge and the clipboard export keep the `[TYPE]` form. |
| `pr_search`           | unset   | GitHub search for the Pull Requests review scope (`r`). Same syntax as `gh pr list --search` (for example `review-requested:@me draft:false status:success`). Applied only on GitHub; other forges ignore it. Unset keeps `review-requested:@me`. When set, the scope shows as `search` in the PR tab. |

When enabled (the default), submitted comments look like:

```
[SUGGESTION] Consider adding unit tests
[ISSUE] Magic number should be a named constant
[NOTE] File-level: This module could use a doc comment
```

When disabled, the same comments are submitted without the prefix:

```
Consider adding unit tests
Magic number should be a named constant
This module could use a doc comment
```

For [Conventional Comments](https://conventionalcomments.org/), use lowercase labels and a
`label:` format. Decorations go in the label itself:

```toml
comment_types = [
  { id = "suggestion" },
  { id = "nitpick", label = "nitpick (non-blocking)" },
]

[forge]
comment_type_format = "**{label}:** "
```

```
**suggestion:** Consider adding unit tests
**nitpick (non-blocking):** File-level: Prefer `snake_case` here
```

This applies to inline line comments, file-level comments, and review-level comments pushed via
`:submit`. The prefix works the same way on GitLab, Gitea, Bitbucket, Azure DevOps, and Gerrit
submissions.

## Export

Settings under the `[export]` section control the Markdown that `y` and `:clip` copy to the clipboard, and that `--stdout` prints. They do not affect reviews you push to a forge with `:submit`; see [Forge](#forge) for those.

Every key defaults to what tuicr has always emitted, so your exports stay byte-identical until you set one. Setting a string key to `""` omits that line along with the blank line after it:

```toml
[export]
intro = ""
scope_line = false
comments_header = "## Comments"
```

| Key                      | Default                                                                      | Description                                                                                                                                 |
| ------------------------ | ---------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------- |
| `intro`                  | `I reviewed your code and have the following comments. Please address them.` | Opening line above the comment list. Set to `""` to omit it.                                                                                |
| `scope_line`             | `true`                                                                       | Emit the `Reviewing <scope>` line naming the staged, unstaged, commit, or pull request scope.                                               |
| `pr_metadata`            | `true`                                                                       | Emit the `URL:` and `Head:` lines in pull request mode. Independent of `scope_line`, because an agent needs both to fetch the pull request. |
| `comments_header`        | `## Local tuicr Comments`                                                    | Heading above comments you wrote in the TUI. Set to `""` to omit it.                                                                        |
| `remote_comments_header` | `## Existing GitHub Comments`                                                | Heading above unresolved forge threads. Appears only in pull request mode. Set to `""` to omit it.                                          |
| `legend`                 | `true`                                                                       | Emit the `Comment types:` legend. Takes precedence over the top-level `export_legend` key when set.                                         |
| `session_header`         | `true`                                                                       | Emit the `## Session: <slug>` header naming the session. Set to `false` for agents that treat it as noise.                                  |
| `code_context`           | `false`                                                                      | Put the commented lines, plus up to two diff lines either side, in a `diff` code block under each line and range comment. See [Code context](#code-context). |

The example above produces an export that opens directly on the comment list:

```markdown
## Comments

1. **[ISSUE]** `src/auth.rs:42` - Magic number should be a named constant
```

### Code context

With `code_context = true`, each line and range comment carries the code it is about, so an agent need not open the file to see it:

````markdown
1. **[ISSUE]** `src/lib.rs:13` - Name this
   ```diff
   @@ -12,3 +12,4 @@
   -    let y = 2;
   +    let y = 3;
   +    let z = 4;
        x + y + z
    }
   ```
````

The lines come from the diff already loaded, so context stops at the edge of the hunk rather than reaching into unchanged code. The two lines of context are diff rows, whether added, removed or unchanged, so they can cover fewer than two lines of the new file. The `@@` header gives the first line number on each side.

File-level and review-level comments stay as they are. A line or range comment also gets no block when:

- its lines are not in the hunks, including lines you revealed by expanding a gap;
- the diff shown now is not the one it was written against. A comment made on one commit gets code only while exactly that commit is selected, and a comment made on the full diff gets code only while no commit subset is selected.

### Relationship to `export_legend`

The top-level `export_legend` key predates this section and still works. When both are set, `legend` wins. When `[export]` omits `legend`, `export_legend` stays in force, so adding an `[export]` block to trim the intro will not switch the legend back on.

## Generated files

Files marked as code-generated in `.gitattributes` start collapsed to their header row, so a review of hand-written code is not buried under regenerated protobufs or API clients. Press `Space` in the diff to expand one.

A file counts as generated when `.gitattributes` sets either `linguist-generated` (GitHub's Linguist) or `gitlab-generated`. Both documented spellings work:

```gitattributes
*.pb.go linguist-generated=true
schema.generated.ts gitlab-generated
vendor/** linguist-generated=true
```

Resolution is delegated to git itself, so nested `.gitattributes` files, `.git/info/attributes`, `core.attributesFile`, and `[attr]` macros all behave the way `git check-attr` does. An explicit opt-out — `-linguist-generated`, `linguist-generated=false`, `-gitlab-generated`, or `gitlab-generated=false` — wins over an opt-in on either attribute, so a directory-wide rule can be excepted per file.

To show generated files expanded, or to leave them out of review progress:

```toml
[generated]
collapse = false
count = false
```

| Key        | Default | Description                                                                                                                       |
| ---------- | ------- | --------------------------------------------------------------------------------------------------------------------------------- |
| `collapse` | `true`  | Hide the diff body of generated files, leaving the header row. `Space` expands one file; `:set generated!` toggles all of them.     |
| `count`    | `true`  | Count generated files toward the `Files · reviewed/total` progress indicator. |

Whenever generated files are detected (`collapse = true` or `count = false`), the file list title reports `N generated`, headers carry a `[generated]` label, and generated filenames are dimmed in the tree. A collapsed file's header also shows how many comments and visible remote threads its hidden body holds, for example `· 2 comments`.

`count` is deliberately independent of `collapse`: expanding a generated file to look at it should not add it to the denominator, or review progress would drop as a side effect of looking. You can also exclude generated files from progress without collapsing them.

Runtime commands:

| Command             | Effect                                            |
| ------------------- | ------------------------------------------------- |
| `:set generated`    | Collapse generated files.                         |
| `:set nogenerated`  | Show generated files.                             |
| `:set generated!`, `:generated` | Toggle.                               |

`.gitattributes` is read from the local worktree, so this needs a git repository: mercurial and non-colocated jujutsu repos report nothing as generated (colocated jujutsu repos work), and in pull request mode the attributes come from your local checkout rather than the pull request's head; with no matching local checkout nothing is collapsed. Detection also quietly finds nothing when libgit2 cannot open the repository, for example one using the reftable ref format or the `relativeworktrees` extension. Attributes are re-read on reload (`:e`), so editing `.gitattributes` mid-session takes effect without a restart.

To hide files from a review entirely rather than collapse them, use `.tuicrignore` below.

## .tuicrignore

tuicr reads `.tuicrignore` from the repository root and excludes matching files from all review diffs. Rules follow gitignore-style pattern matching, including `!` negation.

`.gitignore` files are also honored automatically, at every directory level the way git applies them: a nested `.gitignore` can re-include what a parent one ignores.

Example:

```gitignore
target/
dist/
*.lock
!Cargo.lock
```

## File tree layout

`file_tree` picks how the file list lays out the directories above each file,
and is fixed for the session; there is no runtime toggle.

- `nested` (default) gives every path ancestor its own row.
- `compact` joins a run of single-child directories into one row, so
  `app/src/main/kotlin/Editor.kt` appears as one `app/src/main/kotlin/`
  directory row with `Editor.kt` one level below it. A chain stops at a
  directory containing a review file directly or more than one child
  directory. Chains follow the active file filters, so hiding a sibling can
  join more directories. Opening or closing a joined row affects the whole
  chain; expand-all, collapse-all, and full-path search continue to work. Long
  labels use the existing horizontal scrolling.
- `flat` drops directory rows entirely and labels each file with its full path.

`compact_folders = true` is the older spelling of `file_tree = "compact"`. It
still works, but only where `file_tree` says nothing.

## Home Manager

With Home Manager, enable tuicr with `programs.tuicr.enable = true;` and put the
same settings in `programs.tuicr.settings`:

```nix
programs.tuicr = {
  enable = true;
  settings = {
    theme = "catppuccin-mocha";
    diff_view = "side-by-side";
    mouse = true;
  };
};
```
