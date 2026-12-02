//! Non-interactive review session commands.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::cli::{LineSideArg, ReviewCommand};
use crate::config;
use crate::error::{Result, TuicrError};
use crate::model::comment::{self, CommentLifecycleState};
use crate::model::{ClearScope, Comment, CommentType, LineRange, LineSide, ReviewSession};
use crate::persistence::storage;
use crate::review_store::{
    self, AddCommentRequest, CommentTarget, ReviewStore, SessionRef, SessionSummary,
};
use crate::slug::Slug;

pub fn run(command: ReviewCommand) -> Result<()> {
    let mut stdout = io::stdout();
    run_with_writer(command, &mut stdout)
}

fn run_with_writer(command: ReviewCommand, out: &mut impl Write) -> Result<()> {
    match command {
        ReviewCommand::List { repo, all } => list_sessions(&repo, all, out),
        ReviewCommand::Add {
            session,
            input,
            repo,
            comment_type,
            file,
            line,
            end_line,
            side,
            username,
            reply_to,
            content,
        } => add_comment(
            &session,
            &repo,
            AddCommentOptions {
                input,
                comment_type,
                file,
                line,
                end_line,
                side,
                username,
                reply_to,
                content,
            },
            out,
        ),
        ReviewCommand::Comments { session, repo } => show_comments(&session, &repo, out),
        ReviewCommand::Delete {
            session,
            comment_id,
            repo,
        } => delete_comment(&session, &repo, &comment_id, out),
        ReviewCommand::Clearc { session, repo } => {
            clear_comments(&session, &repo, ClearScope::CommentsOnly, out)
        }
        ReviewCommand::Clear { session, repo } => {
            clear_comments(&session, &repo, ClearScope::CommentsAndReviewed, out)
        }
    }
}

fn clear_comments(
    session: &str,
    repo: &Path,
    scope: ClearScope,
    out: &mut impl Write,
) -> Result<()> {
    let store = ReviewStore::new();
    let session_ref = resolve_session_ref(&store, repo, session)?;
    let (cleared, unreviewed) = store.clear_comments(&session_ref, scope)?;
    storage::delete_session_if_empty_and_inactive(session_ref.path())?;
    serde_json::to_writer_pretty(
        &mut *out,
        &serde_json::json!({ "cleared": cleared, "unreviewed": unreviewed }),
    )?;
    writeln!(out)?;
    Ok(())
}

fn delete_comment(
    session: &str,
    repo: &Path,
    comment_id: &str,
    out: &mut impl Write,
) -> Result<()> {
    let store = ReviewStore::new();
    let session_ref = resolve_session_ref(&store, repo, session)?;
    if !store.delete_comment(&session_ref, comment_id)? {
        return Err(TuicrError::InvalidInput(format!(
            "no comment with id '{comment_id}' in session '{session}'"
        )));
    }
    storage::delete_session_if_empty_and_inactive(session_ref.path())?;
    serde_json::to_writer_pretty(&mut *out, &serde_json::json!({ "deleted": comment_id }))?;
    writeln!(out)?;
    Ok(())
}

fn list_sessions(repo: &Path, all: bool, out: &mut impl Write) -> Result<()> {
    let store = ReviewStore::new();
    let summaries = if all {
        store.list_all_sessions()?
    } else {
        store.list_sessions_for_repo(repo)?
    };
    let output: Vec<_> = summaries
        .into_iter()
        .map(SessionSummaryOutput::from)
        .collect();
    serde_json::to_writer_pretty(&mut *out, &output)?;
    writeln!(out)?;
    Ok(())
}

struct AddCommentOptions {
    input: Option<String>,
    comment_type: String,
    file: Option<PathBuf>,
    line: Option<u32>,
    end_line: Option<u32>,
    side: LineSideArg,
    username: Option<String>,
    reply_to: Option<String>,
    content: Option<String>,
}

fn add_comment(
    session: &str,
    repo: &Path,
    options: AddCommentOptions,
    out: &mut impl Write,
) -> Result<()> {
    let store = ReviewStore::new();
    let session_ref = resolve_session_ref(&store, repo, session)?;
    let request_parts = build_add_request_parts(options)?;
    let (target, in_reply_to) = resolve_anchor(&store, &session_ref, request_parts.anchor)?;
    let comment_type = CommentType::from_id(&request_parts.comment_type);
    // One config read serves both the type check and the author fallback.
    let config = config::load_config()
        .ok()
        .and_then(|outcome| outcome.config);
    if let Some(warning) = unknown_comment_type_warning(&comment_type, config.as_ref()) {
        eprintln!("{warning}");
    }
    let author = resolve_cli_author(request_parts.username, config.as_ref());
    let comment = store.add_comment(
        &session_ref,
        AddCommentRequest {
            target: target.clone(),
            content: request_parts.content,
            comment_type,
            author,
            in_reply_to,
            commit_id: None,
        },
    )?;
    let output = CommentOutput::from_target(&target, &comment);
    serde_json::to_writer_pretty(&mut *out, &output)?;
    writeln!(out)?;
    Ok(())
}

#[derive(Debug)]
struct AddRequestParts {
    anchor: AddAnchor,
    comment_type: String,
    content: String,
    username: Option<String>,
}

/// Where a `review add` comment should land: either an explicitly targeted
/// anchor, or the anchor of the comment it replies to. The reply case can
/// only be resolved against the session, so it stays unresolved until
/// [`resolve_anchor`].
#[derive(Debug)]
enum AddAnchor {
    Target(CommentTarget),
    Reply { parent_id: String },
}

/// Turn an [`AddAnchor`] into the target the comment attaches to plus the
/// `in_reply_to` link to record. A reply inherits its parent's anchor, so a
/// caller only ever names the comment it is answering.
fn resolve_anchor(
    store: &ReviewStore,
    session_ref: &SessionRef,
    anchor: AddAnchor,
) -> Result<(CommentTarget, Option<String>)> {
    match anchor {
        AddAnchor::Target(target) => Ok((target, None)),
        AddAnchor::Reply { parent_id } => {
            let session = store.get_review(session_ref)?;
            let target = review_store::comment_anchor(&session, &parent_id).ok_or_else(|| {
                TuicrError::InvalidInput(format!(
                    "no comment with id '{parent_id}' in this session. Run `tuicr review comments --session <session>` to list comment ids."
                ))
            })?;
            Ok((target, Some(parent_id)))
        }
    }
}

/// Resolve the author for a CLI-authored comment.
///
/// Priority: explicit `--username` / JSON `username` ► config `username` ►
/// `Comment::DEFAULT_AUTHOR`. Trims whitespace so `--username " "` doesn't
/// produce an awkward all-whitespace badge.
fn resolve_cli_author(explicit: Option<String>, config: Option<&config::AppConfig>) -> String {
    if let Some(name) = explicit.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return name.to_string();
    }
    if let Some(name) = config
        .and_then(|cfg| cfg.username.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return name.to_string();
    }
    comment::DEFAULT_AUTHOR.to_string()
}

/// Warn when `--type` names a type that no `comment_types` entry defines.
///
/// `CommentType::from_id` turns any non-empty id into `Custom`, so a typo is
/// indistinguishable from a configured type: it is stored, exported as
/// `**[TYPO]**`, and shown with no badge in the TUI. Warning rather than
/// rejecting keeps the CLI usable when `comment_types` is unset — the default,
/// under which every id but `none` is technically undefined — and keeps
/// scripted callers from breaking on a config change they don't control.
fn unknown_comment_type_warning(
    comment_type: &CommentType,
    config: Option<&config::AppConfig>,
) -> Option<String> {
    if comment_type.is_none() {
        return None;
    }
    let configured = config.and_then(|cfg| cfg.comment_types.as_deref())?;
    if configured
        .iter()
        .any(|definition| definition.id == comment_type.id())
    {
        return None;
    }
    let known: Vec<&str> = configured
        .iter()
        .map(|definition| definition.id.as_str())
        .collect();
    Some(format!(
        "Warning: comment type '{}' is not configured; known types: {}",
        comment_type.id(),
        known.join(", ")
    ))
}

fn build_add_request_parts(options: AddCommentOptions) -> Result<AddRequestParts> {
    let mut comment_type = options.comment_type;
    let mut content = options.content;
    let mut file = options.file;
    let mut line = options.line;
    let mut end_line = options.end_line;
    let mut side = options.side;
    let mut username = options.username;
    let mut reply_to = options.reply_to;
    let mut target = None;

    if let Some(input) = options.input {
        let payload = parse_add_payload(&read_json_input(&input)?)?;
        if let Some(payload_comment_type) = payload.comment_type {
            comment_type = payload_comment_type;
        }
        if payload.content.is_some() {
            content = payload.content;
        }
        if payload.username.is_some() {
            username = payload.username;
        }
        if payload.reply_to.is_some() {
            reply_to = payload.reply_to;
        }
        if let Some(payload_target) = payload.target {
            target = Some(payload_target.into_comment_target()?);
        } else {
            if let Some(payload_file) = payload.file {
                file = Some(payload_file);
            }
            if payload.line.is_some() || payload.start_line.is_some() {
                line = payload.line.or(payload.start_line);
            }
            if let Some(payload_end_line) = payload.end_line {
                end_line = Some(payload_end_line);
            }
            if let Some(payload_side) = payload.side {
                side = parse_line_side(&payload_side)?;
            }
        }
    }

    let content = content.ok_or_else(|| {
        TuicrError::InvalidInput(
            "comment text is required either as COMMENT or JSON field `content`".to_string(),
        )
    })?;
    let anchor = match reply_to {
        // clap rejects the flag combination, but a JSON payload can still
        // carry both, and a reply's anchor is its parent's by definition.
        Some(parent_id) => {
            if target.is_some() || file.is_some() || line.is_some() || end_line.is_some() {
                return Err(TuicrError::InvalidInput(
                    "reply_to anchors the comment at its parent; drop the target fields"
                        .to_string(),
                ));
            }
            AddAnchor::Reply { parent_id }
        }
        None => AddAnchor::Target(match target {
            Some(target) => target,
            None => build_comment_target(file, line, end_line, side)?,
        }),
    };

    Ok(AddRequestParts {
        anchor,
        comment_type,
        content,
        username,
    })
}

fn read_json_input(input: &str) -> Result<String> {
    if input == "-" {
        let mut contents = String::new();
        io::stdin().read_to_string(&mut contents)?;
        return Ok(contents);
    }
    if let Some(path) = input.strip_prefix('@') {
        return fs::read_to_string(path).map_err(TuicrError::Io);
    }
    Ok(input.to_string())
}

fn parse_add_payload(input: &str) -> Result<AddCommentPayload> {
    serde_json::from_str(input)
        .map_err(|err| TuicrError::InvalidInput(format!("invalid JSON review payload: {err}")))
}

#[derive(Debug, Deserialize)]
struct AddCommentPayload {
    #[serde(default, alias = "type")]
    comment_type: Option<String>,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    target: Option<JsonCommentTarget>,
    #[serde(default)]
    file: Option<PathBuf>,
    #[serde(default)]
    line: Option<u32>,
    #[serde(default)]
    start_line: Option<u32>,
    #[serde(default)]
    end_line: Option<u32>,
    #[serde(default)]
    side: Option<String>,
    #[serde(default, alias = "author")]
    username: Option<String>,
    #[serde(default, alias = "in_reply_to")]
    reply_to: Option<String>,
}

#[derive(Debug, Deserialize)]
struct JsonCommentTarget {
    #[serde(default, rename = "type", alias = "kind")]
    target_type: Option<String>,
    #[serde(default)]
    file: Option<PathBuf>,
    #[serde(default)]
    line: Option<u32>,
    #[serde(default)]
    start_line: Option<u32>,
    #[serde(default)]
    end_line: Option<u32>,
    #[serde(default)]
    side: Option<String>,
}

impl JsonCommentTarget {
    fn into_comment_target(self) -> Result<CommentTarget> {
        let side = match self.side {
            Some(side) => parse_line_side(&side)?,
            None => LineSideArg::New,
        };
        let inferred_type = if self.file.is_none() {
            "review"
        } else if self.line.is_some() || self.start_line.is_some() {
            if self.end_line.is_some() {
                "line_range"
            } else {
                "line"
            }
        } else {
            "file"
        };
        let target_type = self
            .target_type
            .unwrap_or_else(|| inferred_type.to_string())
            .replace('-', "_")
            .to_ascii_lowercase();

        match target_type.as_str() {
            "review" => Ok(CommentTarget::Review),
            "file" => Ok(CommentTarget::File {
                path: required_file(self.file, "target.file")?,
            }),
            "line" => Ok(CommentTarget::Line {
                path: required_file(self.file, "target.file")?,
                line: required_line(self.line.or(self.start_line), "target.line")?,
                side: line_side_arg_to_model(side),
            }),
            "line_range" | "range" => Ok(CommentTarget::LineRange {
                path: required_file(self.file, "target.file")?,
                range: LineRange::new(
                    required_line(self.line.or(self.start_line), "target.start_line")?,
                    required_line(self.end_line, "target.end_line")?,
                ),
                side: line_side_arg_to_model(side),
            }),
            other => Err(TuicrError::InvalidInput(format!(
                "unknown JSON target type '{other}'"
            ))),
        }
    }
}

fn required_file(path: Option<PathBuf>, name: &str) -> Result<PathBuf> {
    path.ok_or_else(|| TuicrError::InvalidInput(format!("{name} is required")))
}

fn required_line(line: Option<u32>, name: &str) -> Result<u32> {
    let line = line.ok_or_else(|| TuicrError::InvalidInput(format!("{name} is required")))?;
    validate_line(line, name)?;
    Ok(line)
}

fn parse_line_side(side: &str) -> Result<LineSideArg> {
    match side.to_ascii_lowercase().as_str() {
        "old" => Ok(LineSideArg::Old),
        "new" => Ok(LineSideArg::New),
        other => Err(TuicrError::InvalidInput(format!(
            "unknown side '{other}', expected 'old' or 'new'"
        ))),
    }
}

fn line_side_arg_to_model(side: LineSideArg) -> LineSide {
    match side {
        LineSideArg::Old => LineSide::Old,
        LineSideArg::New => LineSide::New,
    }
}

fn show_comments(session: &str, repo: &Path, out: &mut impl Write) -> Result<()> {
    let store = ReviewStore::new();
    let session_ref = resolve_session_ref(&store, repo, session)?;
    let session = store.get_review(&session_ref)?;
    let comments = collect_comments(&session);
    serde_json::to_writer_pretty(&mut *out, &comments)?;
    writeln!(out)?;
    Ok(())
}

fn resolve_session_ref(store: &ReviewStore, repo: &Path, session: &str) -> Result<SessionRef> {
    let direct_path = PathBuf::from(session);
    if direct_path.exists() || direct_path.is_absolute() || session.ends_with(".json") {
        return Ok(SessionRef::from_path(direct_path));
    }

    // PR sessions are keyed by forge coordinates, not a local checkout, so they
    // resolve from the manifest by slug rather than the per-repo listing.
    if matches!(session.parse::<Slug>(), Ok(Slug::Pr(_))) {
        return match store.resolve_pr_session(session)? {
            Some(session_ref) => Ok(session_ref),
            None => Err(TuicrError::InvalidInput(format!(
                "no PR session found for '{session}'. Run `tuicr review list --all` to see available sessions."
            ))),
        };
    }

    let matches: Vec<_> = store
        .list_sessions_for_repo(repo)?
        .into_iter()
        .filter(|summary| summary.slug == session)
        .collect();
    match matches.as_slice() {
        [summary] => Ok(summary.session_ref.clone()),
        [] => Err(TuicrError::InvalidInput(format!(
            "session '{session}' was not found for repo {}. Run `tuicr review list --repo {}` to see available sessions.",
            repo.display(),
            repo.display()
        ))),
        _ => Err(TuicrError::InvalidInput(format!(
            "session '{session}' is ambiguous for repo {}",
            repo.display()
        ))),
    }
}

fn build_comment_target(
    file: Option<PathBuf>,
    line: Option<u32>,
    end_line: Option<u32>,
    side: LineSideArg,
) -> Result<CommentTarget> {
    let side = match side {
        LineSideArg::Old => LineSide::Old,
        LineSideArg::New => LineSide::New,
    };

    match (file, line, end_line) {
        (None, None, None) => Ok(CommentTarget::Review),
        (Some(path), None, None) => Ok(CommentTarget::File { path }),
        (Some(path), Some(line), None) => {
            validate_line(line, "--line")?;
            Ok(CommentTarget::Line { path, line, side })
        }
        (Some(path), Some(start), Some(end)) => {
            validate_line(start, "--line")?;
            validate_line(end, "--end-line")?;
            Ok(CommentTarget::LineRange {
                path,
                range: LineRange::new(start, end),
                side,
            })
        }
        (None, Some(_), _) => Err(TuicrError::InvalidInput(
            "--line requires --target-file for review comments".to_string(),
        )),
        (None, None, Some(_)) => Err(TuicrError::InvalidInput(
            "--end-line requires --line and --target-file".to_string(),
        )),
        (Some(_), None, Some(_)) => Err(TuicrError::InvalidInput(
            "--end-line requires --line".to_string(),
        )),
    }
}

fn validate_line(line: u32, name: &str) -> Result<()> {
    if line == 0 {
        return Err(TuicrError::InvalidInput(format!(
            "{name} must be greater than zero"
        )));
    }
    Ok(())
}

fn collect_comments(session: &ReviewSession) -> Vec<CommentOutput> {
    let mut comments = Vec::new();
    for comment in &session.review_comments {
        comments.push(CommentOutput::from_parts(
            "review".to_string(),
            None,
            None,
            None,
            None,
            comment,
        ));
    }

    let mut files: Vec<_> = session.files.iter().collect();
    files.sort_by_key(|(path, _)| path.as_os_str().to_os_string());
    for (path, review) in files {
        let path_display = path.to_string_lossy().to_string();
        for comment in &review.file_comments {
            comments.push(CommentOutput::from_parts(
                path_display.clone(),
                Some(path_display.clone()),
                None,
                None,
                None,
                comment,
            ));
        }

        let mut line_comments: Vec<_> = review.line_comments.iter().collect();
        line_comments.sort_by_key(|(line, _)| *line);
        for (line, line_comments) in line_comments {
            for comment in line_comments {
                let (start_line, end_line) = comment
                    .line_range
                    .map(|range| (range.start, range.end))
                    .unwrap_or((*line, *line));
                let location = line_location(&path_display, start_line, end_line, comment.side);
                comments.push(CommentOutput::from_parts(
                    location,
                    Some(path_display.clone()),
                    Some(start_line),
                    Some(end_line),
                    comment.side,
                    comment,
                ));
            }
        }
    }

    comments
}

fn line_location(path: &str, start_line: u32, end_line: u32, side: Option<LineSide>) -> String {
    let line = if start_line == end_line {
        start_line.to_string()
    } else {
        format!("{start_line}-{end_line}")
    };
    match side {
        Some(LineSide::Old) => format!("{path}:{line} [old]"),
        _ => format!("{path}:{line}"),
    }
}

fn target_location(target: &CommentTarget) -> String {
    match target {
        CommentTarget::Review => "review".to_string(),
        CommentTarget::File { path } => path.display().to_string(),
        CommentTarget::Line { path, line, side } => {
            line_location(&path.to_string_lossy(), *line, *line, Some(*side))
        }
        CommentTarget::LineRange { path, range, side } => {
            line_location(&path.to_string_lossy(), range.start, range.end, Some(*side))
        }
    }
}

fn side_id(side: Option<LineSide>) -> Option<&'static str> {
    match side {
        Some(LineSide::Old) => Some("old"),
        Some(LineSide::New) => Some("new"),
        None => None,
    }
}

fn lifecycle_id(state: CommentLifecycleState) -> &'static str {
    match state {
        CommentLifecycleState::LocalDraft => "local_draft",
        CommentLifecycleState::PushedDraft => "pushed_draft",
        CommentLifecycleState::Submitted => "submitted",
    }
}

#[derive(Debug, Serialize)]
struct SessionSummaryOutput {
    slug: String,
    kind: &'static str,
    head_sha: Option<String>,
    path: String,
    updated_at: String,
    comment_count: usize,
    reviewed_count: usize,
    file_count: usize,
    unreleased_count: usize,
    release_count: u32,
    released_at: Option<String>,
    superseded_by: Option<String>,
    anchor: String,
    active: bool,
}

impl From<SessionSummary> for SessionSummaryOutput {
    fn from(summary: SessionSummary) -> Self {
        Self {
            slug: summary.slug,
            kind: summary.kind.id(),
            head_sha: summary.kind.head_sha().map(str::to_string),
            path: summary.session_ref.path().display().to_string(),
            updated_at: summary.updated_at.to_rfc3339(),
            comment_count: summary.comment_count,
            reviewed_count: summary.reviewed_count,
            file_count: summary.file_count,
            unreleased_count: summary.unreleased_count,
            release_count: summary.release_count,
            released_at: summary.released_at.map(|at| at.to_rfc3339()),
            superseded_by: summary.superseded_by,
            anchor: summary.anchor,
            active: summary.active,
        }
    }
}

#[derive(Debug, Serialize)]
struct CommentOutput {
    id: String,
    location: String,
    path: Option<String>,
    start_line: Option<u32>,
    end_line: Option<u32>,
    side: Option<&'static str>,
    author: String,
    in_reply_to: Option<String>,
    released_in: Option<u32>,
    comment_type: String,
    lifecycle_state: &'static str,
    created_at: String,
    content: String,
}

impl CommentOutput {
    fn from_target(target: &CommentTarget, comment: &Comment) -> Self {
        let (path, start_line, end_line, side) = match target {
            CommentTarget::Review => (None, None, None, None),
            CommentTarget::File { path } => (Some(path.display().to_string()), None, None, None),
            CommentTarget::Line { path, line, side } => (
                Some(path.display().to_string()),
                Some(*line),
                Some(*line),
                Some(*side),
            ),
            CommentTarget::LineRange { path, range, side } => (
                Some(path.display().to_string()),
                Some(range.start),
                Some(range.end),
                Some(*side),
            ),
        };
        Self::from_parts(
            target_location(target),
            path,
            start_line,
            end_line,
            side,
            comment,
        )
    }

    fn from_parts(
        location: String,
        path: Option<String>,
        start_line: Option<u32>,
        end_line: Option<u32>,
        side: Option<LineSide>,
        comment: &Comment,
    ) -> Self {
        Self {
            id: comment.id.clone(),
            location,
            path,
            start_line,
            end_line,
            side: side_id(side),
            author: comment.author.clone(),
            in_reply_to: comment.in_reply_to.clone(),
            released_in: comment.released_in,
            comment_type: comment.comment_type.id().to_string(),
            lifecycle_state: lifecycle_id(comment.lifecycle_state),
            created_at: comment.created_at.to_rfc3339(),
            content: comment.content.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    use crate::model::{FileStatus, SessionDiffSource};

    fn test_session(repo_path: PathBuf) -> ReviewSession {
        let mut session = ReviewSession::new(
            repo_path,
            "abc1234".to_string(),
            Some("main".to_string()),
            SessionDiffSource::WorkingTree,
        );
        session.add_file(PathBuf::from("src/main.rs"), FileStatus::Modified, 0);
        session
    }

    #[test]
    fn should_build_review_comment_target_by_default() {
        let target = build_comment_target(None, None, None, LineSideArg::New).unwrap();
        assert!(matches!(target, CommentTarget::Review));
    }

    #[test]
    fn should_build_line_range_comment_target() {
        let target = build_comment_target(
            Some(PathBuf::from("src/main.rs")),
            Some(12),
            Some(10),
            LineSideArg::Old,
        )
        .unwrap();

        assert!(matches!(
            target,
            CommentTarget::LineRange {
                range: LineRange { start: 10, end: 12 },
                side: LineSide::Old,
                ..
            }
        ));
    }

    #[test]
    fn should_reject_zero_line() {
        let err = build_comment_target(
            Some(PathBuf::from("src/main.rs")),
            Some(0),
            None,
            LineSideArg::New,
        )
        .unwrap_err();
        assert!(matches!(err, TuicrError::InvalidInput(_)));
    }

    #[test]
    fn should_build_add_request_from_flat_json_payload() {
        let parts = build_add_request_parts(AddCommentOptions {
            input: Some(
                r#"{"file":"src/main.rs","line":42,"side":"old","type":"issue","content":"fix it"}"#
                    .to_string(),
            ),
            comment_type: "note".to_string(),
            file: None,
            line: None,
            end_line: None,
            side: LineSideArg::New,
            username: None,
            reply_to: None,
            content: None,
        })
        .unwrap();

        assert_eq!(parts.comment_type, "issue");
        assert_eq!(parts.content, "fix it");
        assert!(matches!(
            parts.anchor,
            AddAnchor::Target(CommentTarget::Line {
                path,
                line: 42,
                side: LineSide::Old,
            }) if path.as_path() == Path::new("src/main.rs")
        ));
    }

    #[test]
    fn should_build_add_request_from_nested_json_payload() {
        let parts = build_add_request_parts(AddCommentOptions {
            input: Some(
                r#"{"comment_type":"suggestion","content":"collapse this","target":{"type":"line_range","file":"src/main.rs","start_line":5,"end_line":7}}"#
                    .to_string(),
            ),
            comment_type: "note".to_string(),
            file: None,
            line: None,
            end_line: None,
            side: LineSideArg::New,
            username: None,
            reply_to: None,
            content: None,
        })
        .unwrap();

        assert_eq!(parts.comment_type, "suggestion");
        assert!(matches!(
            parts.anchor,
            AddAnchor::Target(CommentTarget::LineRange {
                range: LineRange { start: 5, end: 7 },
                side: LineSide::New,
                ..
            })
        ));
    }

    fn save_pr_session(store: &ReviewStore) -> SessionRef {
        use crate::forge::traits::{ForgeRepository, PrSessionKey};

        let key = PrSessionKey::new(
            ForgeRepository::github("github.com", "slatedb", "slatedb"),
            1745,
            "43e3566924690c06a45b2177b4dd2df59a0f09c6".to_string(),
        );
        let mut session = ReviewSession::new(
            PathBuf::from("forge:github.com/slatedb/slatedb"),
            key.head_sha.clone(),
            Some("reviews".to_string()),
            SessionDiffSource::PullRequest,
        );
        session.pr_session_key = Some(key);
        store.save_review(&session).unwrap()
    }

    #[test]
    fn should_find_pr_session_by_repo_coordinate() {
        let temp = tempdir().unwrap();
        let store = ReviewStore::with_reviews_dir(temp.path().join("reviews"));
        let session_ref = save_pr_session(&store);

        // A bare repo coordinate surfaces the PR session and emits its slug.
        let listed = store
            .list_sessions_for_repo(Path::new("slatedb/slatedb"))
            .unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].slug, "gh:slatedb/slatedb/pr/1745");
        assert_eq!(
            listed[0].kind,
            crate::review_store::SessionKind::Pr {
                head_sha: "43e3566924690c06a45b2177b4dd2df59a0f09c6".into()
            }
        );

        // The emitted slug resolves the same way regardless of --repo.
        let resolved =
            resolve_session_ref(&store, Path::new("slatedb/slatedb"), &listed[0].slug).unwrap();
        assert_eq!(resolved, session_ref);
    }

    #[test]
    fn should_match_pr_session_via_forge_repo_path_coordinate() {
        let temp = tempdir().unwrap();
        let store = ReviewStore::with_reviews_dir(temp.path().join("reviews"));
        save_pr_session(&store);

        // The `forge:host/owner/repo` form (as stored on disk) also resolves.
        let listed = store
            .list_sessions_for_repo(Path::new("forge:github.com/slatedb/slatedb"))
            .unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].slug, "gh:slatedb/slatedb/pr/1745");
    }

    #[test]
    fn should_not_match_pr_session_for_unrelated_repo() {
        let temp = tempdir().unwrap();
        let store = ReviewStore::with_reviews_dir(temp.path().join("reviews"));
        save_pr_session(&store);

        assert!(
            store
                .list_sessions_for_repo(Path::new("other/project"))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn should_list_pr_session_in_list_all() {
        let temp = tempdir().unwrap();
        let store = ReviewStore::with_reviews_dir(temp.path().join("reviews"));
        save_pr_session(&store);

        let all = store.list_all_sessions().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].slug, "gh:slatedb/slatedb/pr/1745");
    }

    #[test]
    fn should_resolve_pr_session_by_slug_without_repo() {
        let temp = tempdir().unwrap();
        let store = ReviewStore::with_reviews_dir(temp.path().join("reviews"));
        let session_ref = save_pr_session(&store);

        // PR slugs are self-contained: `--repo` is irrelevant.
        let resolved =
            resolve_session_ref(&store, Path::new("."), "gh:slatedb/slatedb/pr/1745").unwrap();
        assert_eq!(resolved, session_ref);
    }

    #[test]
    fn should_error_for_unknown_pr_slug() {
        let temp = tempdir().unwrap();
        let reviews = temp.path().join("reviews");
        let store = ReviewStore::with_reviews_dir(&reviews);
        let err = resolve_session_ref(&store, Path::new("."), "gh:nope/nope/pr/9999").unwrap_err();
        assert!(matches!(err, TuicrError::InvalidInput(_)));
    }

    #[test]
    fn should_list_add_and_show_comments() {
        let temp = tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let reviews = temp.path().join("reviews");
        let store = ReviewStore::with_reviews_dir(&reviews);
        let session = test_session(repo.clone());
        let session_ref = store.save_review(&session).unwrap();

        let mut out = Vec::new();
        let sessions = store.list_sessions_for_repo(&repo).unwrap();
        assert_eq!(sessions.len(), 1);
        let slug = sessions[0].slug.clone();

        let resolved = resolve_session_ref(&store, &repo, &slug).unwrap();
        assert_eq!(resolved, session_ref);

        let comment = store
            .add_comment(
                &resolved,
                AddCommentRequest {
                    target: CommentTarget::Line {
                        path: PathBuf::from("src/main.rs"),
                        line: 42,
                        side: LineSide::New,
                    },
                    content: "check this".to_string(),
                    comment_type: CommentType::from_id("issue"),
                    author: "review-agent".to_string(),
                    in_reply_to: None,
                    commit_id: None,
                },
            )
            .unwrap();

        let loaded = store.get_review(&session_ref).unwrap();
        let comments = collect_comments(&loaded);
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].id, comment.id);
        assert_eq!(comments[0].location, "src/main.rs:42");
        assert_eq!(comments[0].comment_type, "issue");
        assert_eq!(comments[0].author, "review-agent");

        show_comments(&session_ref.path().display().to_string(), &repo, &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value[0]["comment_type"], "issue");
        assert_eq!(value[0]["author"], "review-agent");
        assert_eq!(value[0]["location"], "src/main.rs:42");
        assert_eq!(value[0]["content"], "check this");
    }

    /// Every CLI command that can empty a session must leave it in place
    /// while a running tuicr has it open (#769).
    #[test]
    fn should_keep_an_open_session_when_any_cli_command_empties_it() {
        type MakeCommand = fn(String, String, PathBuf) -> ReviewCommand;
        let cases: [(&str, MakeCommand); 3] = [
            ("delete", |session, comment_id, repo| {
                ReviewCommand::Delete {
                    session,
                    comment_id,
                    repo,
                }
            }),
            ("clearc", |session, _, repo| ReviewCommand::Clearc {
                session,
                repo,
            }),
            ("clear", |session, _, repo| ReviewCommand::Clear {
                session,
                repo,
            }),
        ];
        for (name, make_command) in cases {
            // given — a session with one comment, open in a running TUI
            let temp = tempdir().unwrap();
            let repo = temp.path().join("repo");
            std::fs::create_dir_all(&repo).unwrap();
            let reviews = temp.path().join("reviews");
            storage::set_test_reviews_dir(Some(reviews.clone()));
            let store = ReviewStore::with_reviews_dir(&reviews);
            let session = test_session(repo.clone());
            let session_ref = store.save_review(&session).unwrap();
            let comment = store
                .add_comment(
                    &session_ref,
                    AddCommentRequest {
                        in_reply_to: None,
                        target: CommentTarget::Review,
                        content: "question?".to_string(),
                        comment_type: CommentType::from_id("note"),
                        author: "reviewer".to_string(),
                        commit_id: None,
                    },
                )
                .unwrap();
            storage::mark_session_active_in_dir(&session, session_ref.path(), &reviews).unwrap();
            let session_arg = session_ref.path().display().to_string();

            // when — an agent removes the last comment through the CLI
            let result = run_with_writer(
                make_command(session_arg, comment.id, repo.clone()),
                &mut Vec::new(),
            );

            // then — the file stays, so the TUI and the agent keep sharing it
            let kept = session_ref.path().exists();
            storage::set_test_reviews_dir(None);
            result.unwrap_or_else(|e| panic!("review {name} failed: {e}"));
            assert!(kept, "review {name} must keep an open session");
            assert!(
                store
                    .get_review(&session_ref)
                    .unwrap()
                    .review_comments
                    .is_empty(),
                "review {name} must still remove the comment"
            );
        }
    }

    fn config_with_types(ids: &[&str]) -> config::AppConfig {
        config::AppConfig {
            comment_types: Some(
                ids.iter()
                    .map(|id| config::CommentTypeConfig {
                        id: (*id).to_string(),
                        ..Default::default()
                    })
                    .collect(),
            ),
            ..Default::default()
        }
    }

    #[test]
    fn should_warn_when_type_is_not_configured() {
        // given a config declaring note and issue
        let config = config_with_types(&["note", "issue"]);

        // when a typo slips through
        let warning = unknown_comment_type_warning(&CommentType::from_id("isue"), Some(&config));

        // then the id and the valid ids are both named
        let warning = warning.expect("an unconfigured type should warn");
        assert!(warning.contains("'isue'"), "got {warning}");
        assert!(warning.contains("note, issue"), "got {warning}");
    }

    #[test]
    fn should_not_warn_for_a_configured_type() {
        let config = config_with_types(&["note", "issue"]);
        assert!(
            unknown_comment_type_warning(&CommentType::from_id("issue"), Some(&config)).is_none()
        );
    }

    #[test]
    fn should_not_warn_when_comment_types_are_unconfigured() {
        // `comment_types` is unset by default, which leaves every id but
        // `none` undefined. Warning there would fire on every typed comment
        // the agent skill documents, so an absent list means no opinion.
        assert!(unknown_comment_type_warning(&CommentType::from_id("issue"), None).is_none());
        assert!(
            unknown_comment_type_warning(
                &CommentType::from_id("issue"),
                Some(&config::AppConfig::default())
            )
            .is_none()
        );
    }

    #[test]
    fn should_not_warn_for_the_untyped_default() {
        // `--type none` is always valid and never carries a badge.
        let config = config_with_types(&["issue"]);
        assert!(
            unknown_comment_type_warning(&CommentType::from_id("none"), Some(&config)).is_none()
        );
    }

    #[test]
    fn should_still_store_a_comment_whose_type_is_unconfigured() {
        // given a session and a type no config declares
        let dir = tempdir().unwrap();
        let store = ReviewStore::with_reviews_dir(dir.path());
        let session = test_session(PathBuf::from("/tmp/repo"));
        let session_ref = store.save_review(&session).unwrap();

        // when
        let comment = store
            .add_comment(
                &session_ref,
                AddCommentRequest {
                    target: CommentTarget::File {
                        path: PathBuf::from("src/main.rs"),
                    },
                    content: "body".to_string(),
                    comment_type: CommentType::from_id("isue"),
                    author: "Codex".to_string(),
                    in_reply_to: None,
                    commit_id: None,
                },
            )
            .expect("an unconfigured type must not block the write");

        // then the warning is advisory only — the comment is still stored
        assert_eq!(comment.comment_type.id(), "isue");
    }

    #[test]
    fn should_include_author_in_add_comment_output() {
        let comment = Comment::new(
            "check this".to_string(),
            CommentType::from_id("issue"),
            Some(LineSide::New),
        )
        .with_author("review-agent");
        let value = serde_json::to_value(CommentOutput::from_target(
            &CommentTarget::Line {
                path: PathBuf::from("src/main.rs"),
                line: 42,
                side: LineSide::New,
            },
            &comment,
        ))
        .unwrap();
        assert_eq!(value["author"], "review-agent");
    }

    /// A session holding one human line comment on `src/main.rs:42`, plus the
    /// store it lives in. The shape the agent loop actually reads back.
    fn session_with_human_comment(temp: &tempfile::TempDir) -> (ReviewStore, SessionRef, Comment) {
        let repo = temp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let store = ReviewStore::with_reviews_dir(temp.path().join("reviews"));
        let session_ref = store.save_review(&test_session(repo)).unwrap();
        let parent = store
            .add_comment(
                &session_ref,
                AddCommentRequest {
                    target: CommentTarget::Line {
                        path: PathBuf::from("src/main.rs"),
                        line: 42,
                        side: LineSide::New,
                    },
                    content: "check this".to_string(),
                    comment_type: CommentType::from_id("issue"),
                    author: comment::DEFAULT_AUTHOR.to_string(),
                    in_reply_to: None,
                    commit_id: None,
                },
            )
            .unwrap();
        (store, session_ref, parent)
    }

    #[test]
    fn should_emit_author_and_reply_link_on_comments() {
        let temp = tempdir().unwrap();
        let (store, session_ref, parent) = session_with_human_comment(&temp);
        let (target, in_reply_to) = resolve_anchor(
            &store,
            &session_ref,
            AddAnchor::Reply {
                parent_id: parent.id.clone(),
            },
        )
        .unwrap();
        store
            .add_comment(
                &session_ref,
                AddCommentRequest {
                    target,
                    content: "fixed it".to_string(),
                    comment_type: CommentType::from_id("none"),
                    author: "claude-agent".to_string(),
                    in_reply_to,
                    commit_id: None,
                },
            )
            .unwrap();

        let mut out = Vec::new();
        show_comments(
            &session_ref.path().display().to_string(),
            temp.path(),
            &mut out,
        )
        .unwrap();
        let value: serde_json::Value = serde_json::from_slice(&out).unwrap();

        // Both comments sit at the same anchor; only author + in_reply_to
        // tell the human's feedback from the agent's answer to it.
        assert_eq!(value[0]["location"], "src/main.rs:42");
        assert_eq!(value[0]["author"], "user");
        assert_eq!(value[0]["in_reply_to"], serde_json::Value::Null);
        assert_eq!(value[1]["location"], "src/main.rs:42");
        assert_eq!(value[1]["author"], "claude-agent");
        assert_eq!(value[1]["in_reply_to"], parent.id);
    }

    #[test]
    fn should_anchor_reply_at_its_parent() {
        let temp = tempdir().unwrap();
        let (store, session_ref, parent) = session_with_human_comment(&temp);

        let (target, in_reply_to) = resolve_anchor(
            &store,
            &session_ref,
            AddAnchor::Reply {
                parent_id: parent.id.clone(),
            },
        )
        .unwrap();

        assert_eq!(
            target,
            CommentTarget::Line {
                path: PathBuf::from("src/main.rs"),
                line: 42,
                side: LineSide::New,
            }
        );
        assert_eq!(in_reply_to, Some(parent.id));
    }

    #[test]
    fn should_reject_reply_to_an_unknown_comment_id() {
        let temp = tempdir().unwrap();
        let (store, session_ref, _) = session_with_human_comment(&temp);

        let err = resolve_anchor(
            &store,
            &session_ref,
            AddAnchor::Reply {
                parent_id: "not-a-real-id".to_string(),
            },
        )
        .unwrap_err();

        assert!(matches!(err, TuicrError::InvalidInput(_)));
    }

    #[test]
    fn should_build_reply_anchor_from_json_payload() {
        let parts = build_add_request_parts(AddCommentOptions {
            input: Some(r#"{"reply_to":"parent-id","content":"fixed it"}"#.to_string()),
            comment_type: "none".to_string(),
            file: None,
            line: None,
            end_line: None,
            side: LineSideArg::New,
            username: None,
            reply_to: None,
            content: None,
        })
        .unwrap();

        assert!(matches!(
            parts.anchor,
            AddAnchor::Reply { parent_id } if parent_id == "parent-id"
        ));
    }

    #[test]
    fn should_reject_a_json_reply_that_also_names_a_target() {
        // clap rejects the flag combination; the JSON path needs its own guard.
        let err = build_add_request_parts(AddCommentOptions {
            input: Some(
                r#"{"reply_to":"parent-id","file":"src/main.rs","line":42,"content":"fixed it"}"#
                    .to_string(),
            ),
            comment_type: "none".to_string(),
            file: None,
            line: None,
            end_line: None,
            side: LineSideArg::New,
            username: None,
            reply_to: None,
            content: None,
        })
        .unwrap_err();

        assert!(matches!(err, TuicrError::InvalidInput(_)));
    }

    /// The single session in `store` for `repo`, serialized exactly as
    /// `review list` emits it.
    fn listed_json(store: &ReviewStore, repo: &Path) -> serde_json::Value {
        let summaries = store.list_sessions_for_repo(repo).unwrap();
        assert_eq!(summaries.len(), 1);
        serde_json::to_value(SessionSummaryOutput::from(
            summaries.into_iter().next().unwrap(),
        ))
        .unwrap()
    }

    #[test]
    fn should_emit_release_state_on_list_and_comments() {
        let temp = tempdir().unwrap();
        let (store, session_ref, _parent) = session_with_human_comment(&temp);
        let repo = temp.path().join("repo");
        let session_arg = session_ref.path().display().to_string();

        // Before :send the comment is present but unreleased, so an agent
        // that respects the boundary knows not to act on it yet.
        let mut out = Vec::new();
        show_comments(&session_arg, &repo, &mut out).unwrap();
        let comments: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(comments[0]["released_in"], serde_json::Value::Null);

        // `list_sessions` reads the platform reviews dir, so the listing shape
        // is checked through the output type the command serializes.
        let listed = listed_json(&store, &repo);
        assert_eq!(listed["release_count"], 0);
        assert_eq!(listed["unreleased_count"], 1);
        assert_eq!(listed["released_at"], serde_json::Value::Null);
        assert_eq!(listed["superseded_by"], serde_json::Value::Null);

        // After :send the batch number is on the comment and the counter has
        // moved on the listing.
        let mut session = store.get_review(&session_ref).unwrap();
        session.release();
        store.save_review(&session).unwrap();

        let mut out = Vec::new();
        show_comments(&session_arg, &repo, &mut out).unwrap();
        let comments: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(comments[0]["released_in"], 1);
        // The release filter composes with the author/reply fields rather
        // than replacing them.
        assert_eq!(comments[0]["author"], "user");
        assert_eq!(comments[0]["in_reply_to"], serde_json::Value::Null);

        let listed = listed_json(&store, &repo);
        assert_eq!(listed["release_count"], 1);
        assert_eq!(listed["unreleased_count"], 0);
        assert!(listed["released_at"].is_string());
    }

    #[test]
    fn should_emit_reviewed_head_sha_for_pr_session() {
        let temp = tempdir().unwrap();
        let store = ReviewStore::with_reviews_dir(temp.path().join("reviews"));
        save_pr_session(&store);

        let listed = listed_json(&store, Path::new("slatedb/slatedb"));

        assert_eq!(listed["kind"], "pr");
        assert_eq!(
            listed["head_sha"],
            "43e3566924690c06a45b2177b4dd2df59a0f09c6"
        );
    }

    #[test]
    fn should_emit_new_head_sha_with_fresh_release_count_after_head_moves() {
        use crate::forge::traits::{ForgeRepository, PrSessionKey};

        let temp = tempdir().unwrap();
        let store = ReviewStore::with_reviews_dir(temp.path().join("reviews"));
        let old_ref = save_pr_session(&store);
        let mut old = store.get_review(&old_ref).unwrap();
        old.release();
        store.save_review(&old).unwrap();

        // A push moves the head; the reload saves a session keyed on it.
        let new_head = "9f1c2b7d4e5a60718293a4b5c6d7e8f901234567".to_string();
        let key = PrSessionKey::new(
            ForgeRepository::github("github.com", "slatedb", "slatedb"),
            1745,
            new_head.clone(),
        );
        let mut session = ReviewSession::new(
            PathBuf::from("forge:github.com/slatedb/slatedb"),
            new_head.clone(),
            Some("reviews".to_string()),
            SessionDiffSource::PullRequest,
        );
        session.pr_session_key = Some(key);
        store.save_review(&session).unwrap();

        let listed = listed_json(&store, Path::new("slatedb/slatedb"));

        assert_eq!(listed["head_sha"], new_head.as_str());
        assert_eq!(listed["release_count"], 0);
    }

    #[test]
    fn should_emit_null_head_sha_for_local_session() {
        let temp = tempdir().unwrap();
        let (store, _session_ref, _parent) = session_with_human_comment(&temp);

        let listed = listed_json(&store, &temp.path().join("repo"));

        assert_eq!(listed["kind"], "local");
        assert_eq!(listed["head_sha"], serde_json::Value::Null);
        assert!(listed.as_object().unwrap().contains_key("head_sha"));
    }

    #[test]
    fn should_return_unreleased_comments_alongside_released_ones() {
        let temp = tempdir().unwrap();
        let (store, session_ref, _parent) = session_with_human_comment(&temp);
        let repo = temp.path().join("repo");

        let mut session = store.get_review(&session_ref).unwrap();
        session.release();
        store.save_review(&session).unwrap();
        store
            .add_comment(
                &session_ref,
                AddCommentRequest {
                    target: CommentTarget::File {
                        path: PathBuf::from("src/main.rs"),
                    },
                    content: "still thinking".to_string(),
                    comment_type: CommentType::None,
                    author: comment::DEFAULT_AUTHOR.to_string(),
                    in_reply_to: None,
                    commit_id: None,
                },
            )
            .unwrap();

        // No default filtering: the CLI hands back the whole session and the
        // caller decides what the release state means.
        let mut out = Vec::new();
        show_comments(&session_ref.path().display().to_string(), &repo, &mut out).unwrap();
        let comments: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(comments.as_array().unwrap().len(), 2);
        let states: Vec<_> = comments
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["released_in"].clone())
            .collect();
        assert!(states.contains(&serde_json::json!(1)));
        assert!(states.contains(&serde_json::Value::Null));
    }
}
