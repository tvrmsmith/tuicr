use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};

use crate::error::{Result, TuicrError};
use crate::model::{ClearScope, Comment, CommentType, LineRange, LineSide, ReviewSession};
use crate::persistence::manifest::{ManifestEntry, ManifestKind};
use crate::persistence::storage;
pub use crate::persistence::storage::DeleteOutcome;

/// File-backed access to persisted tuicr review sessions.
#[derive(Debug, Clone, Default)]
pub struct ReviewStore {
    reviews_dir: Option<PathBuf>,
}

impl ReviewStore {
    /// Use tuicr's platform data directory.
    pub fn new() -> Self {
        Self::default()
    }

    /// Use an explicit reviews directory. This is primarily useful for
    /// wrappers, tests, and tools that want isolated session storage.
    pub fn with_reviews_dir(reviews_dir: impl Into<PathBuf>) -> Self {
        Self {
            reviews_dir: Some(reviews_dir.into()),
        }
    }

    /// List persisted sessions for a repo selector — a checkout path or a
    /// forge coordinate like `owner/repo`. A checkout path matches its own
    /// local sessions and, via its `origin` remote, any PR sessions for the
    /// same repo; a coordinate matches local and PR sessions by `owner/repo`.
    pub fn list_sessions_for_repo(
        &self,
        selector: impl AsRef<Path>,
    ) -> Result<Vec<SessionSummary>> {
        let reviews_dir = self.reviews_dir()?;
        let entries = storage::list_sessions_for_selector_in_dir(&reviews_dir, selector.as_ref())?;
        let active_paths = storage::active_session_paths_in_dir(&reviews_dir)?;
        Ok(summaries_from_entries(&reviews_dir, &active_paths, entries))
    }

    /// List every persisted session, local and PR, newest first. Backs
    /// `tuicr review list --all` for when the caller does not know the repo.
    pub fn list_all_sessions(&self) -> Result<Vec<SessionSummary>> {
        let reviews_dir = self.reviews_dir()?;
        let entries = storage::list_all_sessions_in_dir(&reviews_dir)?;
        let active_paths = storage::active_session_paths_in_dir(&reviews_dir)?;
        Ok(summaries_from_entries(&reviews_dir, &active_paths, entries))
    }

    /// Resolve a PR session to its [`SessionRef`] from a PR slug
    /// (`gh:owner/repo/pr/<n>`). Returns `None` when no PR session is
    /// persisted for that slug.
    pub fn resolve_pr_session(&self, slug: &str) -> Result<Option<SessionRef>> {
        let reviews_dir = self.reviews_dir()?;
        Ok(storage::pr_session_path_in_dir(&reviews_dir, slug)?.map(SessionRef::from_path))
    }

    /// Load a persisted review session.
    pub fn get_review(&self, session_ref: &SessionRef) -> Result<ReviewSession> {
        storage::load_session(session_ref.path())
    }

    /// Add a local draft comment to a persisted session and save it.
    pub fn add_comment(
        &self,
        session_ref: &SessionRef,
        request: AddCommentRequest,
    ) -> Result<Comment> {
        let reviews_dir = self.reviews_dir()?;
        let (_session, comment) =
            storage::update_session_in_dir(session_ref.path(), &reviews_dir, |session| {
                add_comment_to_session(session, request)
            })?;
        Ok(comment)
    }

    /// Delete one comment by id from a persisted session.
    pub fn delete_comment(&self, session_ref: &SessionRef, comment_id: &str) -> Result<bool> {
        let reviews_dir = self.reviews_dir()?;
        let (_session, removed) =
            storage::update_session_in_dir(session_ref.path(), &reviews_dir, |session| {
                let Some(location) = session.find_comment_by_id(comment_id) else {
                    return Ok(false);
                };
                if session.remove_comment(&location) {
                    Ok(true)
                } else {
                    let forge = session
                        .pr_session_key
                        .as_ref()
                        .map(|key| key.repository.display_name())
                        .unwrap_or_else(|| "the forge".to_string());
                    Err(TuicrError::InvalidInput(format!(
                        "Comment already pushed to {forge} — read only in tuicr"
                    )))
                }
            })?;
        Ok(removed)
    }

    /// Clear comments from a persisted session.
    pub fn clear_comments(
        &self,
        session_ref: &SessionRef,
        scope: ClearScope,
    ) -> Result<(usize, usize)> {
        let reviews_dir = self.reviews_dir()?;
        let (_session, counts) =
            storage::update_session_in_dir(session_ref.path(), &reviews_dir, |session| {
                Ok(session.clear_comments(scope))
            })?;
        Ok(counts)
    }

    /// Delete a persisted session and prune its manifest entry, unless a
    /// live tuicr has it open (checked at delete time, under the storage
    /// lock). A file already gone from disk still has its manifest entry
    /// pruned and reports [`DeleteOutcome::Missing`].
    ///
    /// Unlike quit-time cleanup this also discards sessions that carry
    /// comments, so callers are expected to confirm first.
    pub fn delete_review(&self, session_ref: &SessionRef) -> Result<DeleteOutcome> {
        let reviews_dir = self.reviews_dir()?;
        storage::delete_inactive_session_in_dir(session_ref.path(), &reviews_dir)
    }

    /// Delete a persisted session this process itself has open.
    ///
    /// The registration this process wrote does not block the delete, while a
    /// registration from any other live tuicr still reports
    /// [`DeleteOutcome::Active`]. The owning TUI must also drop its in-memory
    /// copy (as the Sessions tab does), or its next save writes the review
    /// back.
    pub fn delete_open_review(&self, session_ref: &SessionRef) -> Result<DeleteOutcome> {
        let reviews_dir = self.reviews_dir()?;
        storage::delete_inactive_session_except_own_pid_in_dir(session_ref.path(), &reviews_dir)
    }

    /// Save a session through this store's storage root.
    pub fn save_review(&self, session: &ReviewSession) -> Result<SessionRef> {
        let reviews_dir = self.reviews_dir()?;
        storage::save_session_in_dir(session, &reviews_dir).map(SessionRef::from_path)
    }

    fn reviews_dir(&self) -> Result<PathBuf> {
        match &self.reviews_dir {
            Some(path) => Ok(path.clone()),
            None => storage::get_reviews_dir(),
        }
    }
}

/// Build a [`SessionSummary`] from a manifest entry, resolving its absolute
/// path and active state. Shared by the per-repo and `--all` listings.
fn summary_from_entry(
    reviews_dir: &Path,
    active_paths: &std::collections::HashSet<PathBuf>,
    slug: String,
    entry: ManifestEntry,
) -> (SessionSummary, Option<PathBuf>) {
    let path = reviews_dir.join(entry.path);
    let active = active_paths.contains(&storage::normalize_path_for_comparison(&path));
    let kind = match entry.kind {
        ManifestKind::Local => SessionKind::Local,
        ManifestKind::Pr { head_sha, .. } => SessionKind::Pr { head_sha },
    };
    // A legacy hostless manifest key for a non-default host only resolves
    // through its `@host` form, which the file's own key supplies.
    let slug = if matches!(kind, SessionKind::Pr { .. }) {
        storage::load_session(&path)
            .ok()
            .and_then(|s| storage::session_marker_slug(&s).ok())
            .filter(|marker| {
                marker
                    .strip_prefix(&slug)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('@'))
            })
            .unwrap_or(slug)
    } else {
        slug
    };
    let summary = SessionSummary {
        session_ref: SessionRef::from_path(path),
        slug,
        kind,
        updated_at: entry.updated_at,
        comment_count: entry.display.comment_count,
        reviewed_count: entry.display.reviewed_count,
        file_count: entry.display.file_count,
        unreleased_count: entry.display.unreleased_count,
        release_count: entry.display.release_count,
        released_at: entry.display.released_at,
        superseded_by: None,
        anchor: entry.display.anchor,
        active,
    };
    (summary, entry.canonical_repo_path)
}

/// Point every idle local session at the live session that replaced it.
///
/// A relaunch under different flags (`tuicr` then `tuicr -w`) makes a second
/// session with a different slug on the same checkout, and the first one keeps
/// listing as a plausible attach target that will never receive another
/// comment. A session is superseded when it is not active and some *other*
/// local session on the same canonical checkout path is; the newest such live
/// session wins. This is derived per listing, never stored, so closing the
/// newer TUI un-supersedes the older session on the next call.
fn apply_superseded_by(summaries: &mut [(SessionSummary, Option<PathBuf>)]) {
    let live: Vec<(PathBuf, String, DateTime<Utc>)> = summaries
        .iter()
        .filter(|(summary, _)| summary.active && summary.kind == SessionKind::Local)
        .filter_map(|(summary, repo)| {
            repo.clone()
                .map(|repo| (repo, summary.slug.clone(), summary.updated_at))
        })
        .collect();

    for (summary, repo) in summaries.iter_mut() {
        if summary.active || summary.kind != SessionKind::Local {
            continue;
        }
        let Some(repo) = repo.as_ref() else { continue };
        summary.superseded_by = live
            .iter()
            .filter(|(live_repo, live_slug, _)| live_repo == repo && live_slug != &summary.slug)
            .max_by_key(|(_, _, updated_at)| *updated_at)
            .map(|(_, live_slug, _)| live_slug.clone());
    }
}

fn summaries_from_entries(
    reviews_dir: &Path,
    active_paths: &std::collections::HashSet<PathBuf>,
    entries: Vec<(String, ManifestEntry)>,
) -> Vec<SessionSummary> {
    let mut summaries: Vec<_> = entries
        .into_iter()
        .map(|(slug, entry)| summary_from_entry(reviews_dir, active_paths, slug, entry))
        .collect();
    apply_superseded_by(&mut summaries);
    summaries.into_iter().map(|(summary, _)| summary).collect()
}

/// Opaque reference to a persisted review session.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SessionRef {
    path: PathBuf,
}

impl SessionRef {
    pub fn from_path(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Whether a persisted session tracks a local checkout or a forge PR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionKind {
    Local,
    /// `head_sha` is the PR head commit the session reviews. A new head gets
    /// its own session, so this never moves within one session.
    Pr {
        head_sha: String,
    },
}

impl SessionKind {
    pub fn id(&self) -> &'static str {
        match self {
            SessionKind::Local => "local",
            SessionKind::Pr { .. } => "pr",
        }
    }

    pub fn head_sha(&self) -> Option<&str> {
        match self {
            SessionKind::Local => None,
            SessionKind::Pr { head_sha } => Some(head_sha),
        }
    }
}

/// Lightweight metadata for a persisted session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSummary {
    pub session_ref: SessionRef,
    pub slug: String,
    pub kind: SessionKind,
    pub updated_at: DateTime<Utc>,
    pub comment_count: usize,
    pub reviewed_count: usize,
    pub file_count: usize,
    /// Comments written since the last `:send`.
    pub unreleased_count: usize,
    /// How many batches the human has released with `:send`. A poller watches
    /// this for movement; `updated_at` cannot serve, since it moves on every
    /// comment add and on every idempotent `:w`.
    pub release_count: u32,
    pub released_at: Option<DateTime<Utc>>,
    /// Slug of the live session that has taken this one's place, when this
    /// session is not itself active and another local session on the same
    /// checkout is. Derived per listing rather than stored, so it clears
    /// itself the moment the newer TUI closes.
    pub superseded_by: Option<String>,
    pub anchor: String,
    pub active: bool,
}

/// Request to add a local draft comment to a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddCommentRequest {
    pub target: CommentTarget,
    pub content: String,
    pub comment_type: CommentType,
    /// Author to stamp on the resulting comment. Caller is responsible for
    /// picking a sensible default (`Comment::DEFAULT_AUTHOR`) when none is
    /// supplied.
    pub author: String,
    /// Id of the comment this one replies to, when the caller asked for a
    /// threaded reply. Callers that want the reply to sit at its parent's
    /// anchor resolve that anchor with [`comment_anchor`] and pass it as
    /// `target`; this field only records the link.
    pub in_reply_to: Option<String>,
    /// Commit SHA to stamp on the comment when it was created while the
    /// inline commit selector showed exactly one commit. `None` for
    /// review-level comments and full-range selections. Library callers
    /// (the `review add` CLI) leave this `None`.
    pub commit_id: Option<String>,
}

/// Where a new local draft comment should be attached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommentTarget {
    Review,
    File {
        path: PathBuf,
    },
    Line {
        path: PathBuf,
        line: u32,
        side: LineSide,
    },
    LineRange {
        path: PathBuf,
        range: LineRange,
        side: LineSide,
    },
}

/// The target an existing comment is anchored at, looked up by id.
///
/// `tuicr review add --reply-to` uses this so a reply lands at exactly the
/// anchor of the comment it answers, instead of the caller restating a
/// file/line that could drift from the parent's.
pub fn comment_anchor(session: &ReviewSession, comment_id: &str) -> Option<CommentTarget> {
    if session
        .review_comments
        .iter()
        .any(|comment| comment.id == comment_id)
    {
        return Some(CommentTarget::Review);
    }

    for (path, review) in &session.files {
        if review
            .file_comments
            .iter()
            .any(|comment| comment.id == comment_id)
        {
            return Some(CommentTarget::File { path: path.clone() });
        }

        for (line, comments) in &review.line_comments {
            let Some(comment) = comments.iter().find(|comment| comment.id == comment_id) else {
                continue;
            };
            let side = comment.side.unwrap_or_default();
            return Some(match comment.line_range {
                Some(range) => CommentTarget::LineRange {
                    path: path.clone(),
                    range,
                    side,
                },
                None => CommentTarget::Line {
                    path: path.clone(),
                    line: *line,
                    side,
                },
            });
        }
    }

    None
}

/// Add a local draft comment to an in-memory session.
///
/// This is the shared primitive used by the TUI and by [`ReviewStore`].
pub fn add_comment_to_session(
    session: &mut ReviewSession,
    request: AddCommentRequest,
) -> Result<Comment> {
    let content = request.content.trim().to_string();
    if content.is_empty() {
        return Err(TuicrError::InvalidInput(
            "comment cannot be empty".to_string(),
        ));
    }

    let mut comment = match &request.target {
        CommentTarget::Review | CommentTarget::File { .. } => {
            Comment::new(content, request.comment_type, None)
        }
        CommentTarget::Line { side, .. } => {
            Comment::new(content, request.comment_type, Some(*side))
        }
        CommentTarget::LineRange { range, side, .. } => {
            Comment::new_with_range(content, request.comment_type, Some(*side), *range)
        }
    };
    comment = comment.with_author(request.author);
    if let Some(parent_id) = request.in_reply_to {
        comment = comment.with_in_reply_to(parent_id);
    }
    // Review-level comments are never commit-scoped: they describe the whole
    // review, not a line in one commit's diff.
    if let (Some(sha), false) = (
        request.commit_id,
        matches!(request.target, CommentTarget::Review),
    ) {
        comment = comment.with_commit_id(sha);
    }

    match request.target {
        CommentTarget::Review => session.review_comments.push(comment.clone()),
        CommentTarget::File { path } => {
            file_review_mut(session, &path)?.add_file_comment(comment.clone());
        }
        CommentTarget::Line { path, line, .. } => {
            file_review_mut(session, &path)?.add_line_comment(line, comment.clone());
        }
        CommentTarget::LineRange { path, range, .. } => {
            file_review_mut(session, &path)?.add_line_comment(range.end, comment.clone());
        }
    }

    session.updated_at = Utc::now();
    Ok(comment)
}

fn file_review_mut<'a>(
    session: &'a mut ReviewSession,
    path: &Path,
) -> Result<&'a mut crate::model::review::FileReview> {
    session.get_file_mut(&path.to_path_buf()).ok_or_else(|| {
        TuicrError::InvalidInput(format!("session does not contain file {}", path.display()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::comment::CommentLifecycleState;
    use crate::model::{FileStatus, SessionDiffSource};
    use tempfile::tempdir;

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

    /// Add a comment at `target` and return it. Keeps the anchor tests to
    /// the one line that matters.
    fn add(session: &mut ReviewSession, target: CommentTarget) -> Comment {
        add_comment_to_session(
            session,
            AddCommentRequest {
                target,
                content: "check this".to_string(),
                comment_type: CommentType::from_id("none"),
                author: crate::model::comment::DEFAULT_AUTHOR.to_string(),
                in_reply_to: None,
                commit_id: None,
            },
        )
        .unwrap()
    }

    #[test]
    fn should_find_the_anchor_of_a_comment_at_every_target_kind() {
        let mut session = test_session(PathBuf::from("/repo"));
        let path = PathBuf::from("src/main.rs");
        let targets = [
            CommentTarget::Review,
            CommentTarget::File { path: path.clone() },
            CommentTarget::Line {
                path: path.clone(),
                line: 42,
                side: LineSide::Old,
            },
            CommentTarget::LineRange {
                path,
                range: LineRange::new(10, 14),
                side: LineSide::New,
            },
        ];

        for target in targets {
            let comment = add(&mut session, target.clone());
            assert_eq!(comment_anchor(&session, &comment.id), Some(target));
        }
    }

    #[test]
    fn should_find_no_anchor_for_an_unknown_comment_id() {
        let mut session = test_session(PathBuf::from("/repo"));
        add(&mut session, CommentTarget::Review);

        assert_eq!(comment_anchor(&session, "not-a-real-id"), None);
    }

    #[test]
    fn should_record_the_reply_link_on_the_new_comment() {
        let mut session = test_session(PathBuf::from("/repo"));
        let parent = add(&mut session, CommentTarget::Review);

        let reply = add_comment_to_session(
            &mut session,
            AddCommentRequest {
                target: CommentTarget::Review,
                content: "fixed it".to_string(),
                comment_type: CommentType::from_id("none"),
                author: "claude-agent".to_string(),
                in_reply_to: Some(parent.id.clone()),
                commit_id: None,
            },
        )
        .unwrap();

        assert_eq!(reply.in_reply_to, Some(parent.id));
        assert_eq!(reply.author, "claude-agent");
    }

    #[test]
    fn should_delete_comment_by_id_through_store() {
        let temp = tempdir().unwrap();
        let store = ReviewStore::with_reviews_dir(temp.path().join("reviews"));
        let mut session = test_session(PathBuf::from("/repo"));
        let comment = Comment::new("note".to_string(), CommentType::from_id("note"), None);
        let comment_id = comment.id.clone();
        session.review_comments.push(comment);
        let session_ref = store.save_review(&session).unwrap();

        let deleted = store.delete_comment(&session_ref, &comment_id).unwrap();

        assert!(deleted);
        let loaded = store.get_review(&session_ref).unwrap();
        assert!(loaded.review_comments.is_empty());
        assert!(!store.delete_comment(&session_ref, &comment_id).unwrap());
    }

    #[test]
    fn should_clear_comments_keeping_review_marks() {
        let temp = tempdir().unwrap();
        let store = ReviewStore::with_reviews_dir(temp.path().join("reviews"));
        let mut session = test_session(PathBuf::from("/repo"));
        session.review_comments.push(Comment::new(
            "note".to_string(),
            CommentType::from_id("note"),
            None,
        ));
        let path = PathBuf::from("src/main.rs");
        session.files.get_mut(&path).unwrap().reviewed = true;
        let session_ref = store.save_review(&session).unwrap();

        let (cleared, unreviewed) = store
            .clear_comments(&session_ref, ClearScope::CommentsOnly)
            .unwrap();

        assert_eq!(cleared, 1);
        assert_eq!(unreviewed, 0);
        let loaded = store.get_review(&session_ref).unwrap();
        assert!(loaded.review_comments.is_empty());
        assert!(loaded.files.get(&path).unwrap().reviewed);
    }

    #[test]
    fn should_clear_comments_and_review_marks() {
        let temp = tempdir().unwrap();
        let store = ReviewStore::with_reviews_dir(temp.path().join("reviews"));
        let mut session = test_session(PathBuf::from("/repo"));
        session.review_comments.push(Comment::new(
            "note".to_string(),
            CommentType::from_id("note"),
            None,
        ));
        let path = PathBuf::from("src/main.rs");
        session.files.get_mut(&path).unwrap().reviewed = true;
        let session_ref = store.save_review(&session).unwrap();

        let (cleared, unreviewed) = store
            .clear_comments(&session_ref, ClearScope::CommentsAndReviewed)
            .unwrap();

        assert_eq!(cleared, 1);
        assert_eq!(unreviewed, 1);
        let loaded = store.get_review(&session_ref).unwrap();
        assert!(loaded.review_comments.is_empty());
        assert!(!loaded.files.get(&path).unwrap().reviewed);
    }

    #[test]
    fn should_refuse_to_delete_pushed_comment() {
        let temp = tempdir().unwrap();
        let store = ReviewStore::with_reviews_dir(temp.path().join("reviews"));
        let mut session = test_session(PathBuf::from("/repo"));
        let mut comment = Comment::new("note".to_string(), CommentType::from_id("note"), None);
        comment.lifecycle_state = CommentLifecycleState::PushedDraft;
        let comment_id = comment.id.clone();
        session.review_comments.push(comment);
        let session_ref = store.save_review(&session).unwrap();

        let result = store.delete_comment(&session_ref, &comment_id);

        assert!(matches!(result, Err(TuicrError::InvalidInput(_))));
        let loaded = store.get_review(&session_ref).unwrap();
        assert_eq!(loaded.review_comments.len(), 1);
    }

    #[test]
    fn should_add_review_level_comment_to_session() {
        let mut session = test_session(PathBuf::from("/repo"));

        let comment = add_comment_to_session(
            &mut session,
            AddCommentRequest {
                target: CommentTarget::Review,
                content: "looks good".to_string(),
                comment_type: CommentType::from_id("praise"),
                author: crate::model::comment::DEFAULT_AUTHOR.to_string(),
                in_reply_to: None,
                commit_id: None,
            },
        )
        .unwrap();

        assert_eq!(session.review_comments, vec![comment]);
    }

    #[test]
    fn should_add_file_comment_to_session() {
        let mut session = test_session(PathBuf::from("/repo"));

        let comment = add_comment_to_session(
            &mut session,
            AddCommentRequest {
                target: CommentTarget::File {
                    path: PathBuf::from("src/main.rs"),
                },
                content: "file note".to_string(),
                comment_type: CommentType::from_id("note"),
                author: crate::model::comment::DEFAULT_AUTHOR.to_string(),
                in_reply_to: None,
                commit_id: None,
            },
        )
        .unwrap();

        let review = session.files.get(&PathBuf::from("src/main.rs")).unwrap();
        assert_eq!(review.file_comments, vec![comment]);
    }

    #[test]
    fn should_add_line_range_comment_by_range_end() {
        let mut session = test_session(PathBuf::from("/repo"));
        let range = LineRange::new(10, 12);

        let comment = add_comment_to_session(
            &mut session,
            AddCommentRequest {
                target: CommentTarget::LineRange {
                    path: PathBuf::from("src/main.rs"),
                    range,
                    side: LineSide::New,
                },
                content: "range note".to_string(),
                comment_type: CommentType::from_id("suggestion"),
                author: crate::model::comment::DEFAULT_AUTHOR.to_string(),
                in_reply_to: None,
                commit_id: None,
            },
        )
        .unwrap();

        let review = session.files.get(&PathBuf::from("src/main.rs")).unwrap();
        assert_eq!(review.line_comments.get(&12), Some(&vec![comment]));
    }

    #[test]
    fn should_reject_unknown_file() {
        let mut session = test_session(PathBuf::from("/repo"));

        let err = add_comment_to_session(
            &mut session,
            AddCommentRequest {
                target: CommentTarget::File {
                    path: PathBuf::from("missing.rs"),
                },
                content: "note".to_string(),
                comment_type: CommentType::from_id("note"),
                author: crate::model::comment::DEFAULT_AUTHOR.to_string(),
                in_reply_to: None,
                commit_id: None,
            },
        )
        .unwrap_err();

        assert!(matches!(err, TuicrError::InvalidInput(_)));
    }

    #[test]
    fn should_list_and_update_sessions_through_store() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let reviews_dir = temp.path().join("reviews");
        let store = ReviewStore::with_reviews_dir(reviews_dir.clone());
        let session = test_session(repo.clone());
        let session_ref = store.save_review(&session).unwrap();

        let listed = store.list_sessions_for_repo(&repo).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].session_ref, session_ref);
        assert_eq!(listed[0].file_count, 1);
        assert_eq!(listed[0].comment_count, 0);
        assert!(!listed[0].active);

        crate::persistence::storage::mark_session_active_in_dir(
            &session,
            session_ref.path(),
            &reviews_dir,
        )
        .unwrap();
        let listed = store.list_sessions_for_repo(&repo).unwrap();
        assert!(listed[0].active);

        store
            .add_comment(
                &session_ref,
                AddCommentRequest {
                    target: CommentTarget::Line {
                        path: PathBuf::from("src/main.rs"),
                        line: 7,
                        side: LineSide::New,
                    },
                    content: "line note".to_string(),
                    comment_type: CommentType::from_id("note"),
                    author: crate::model::comment::DEFAULT_AUTHOR.to_string(),
                    in_reply_to: None,
                    commit_id: None,
                },
            )
            .unwrap();

        let loaded = store.get_review(&session_ref).unwrap();
        let review = loaded.files.get(&PathBuf::from("src/main.rs")).unwrap();
        assert_eq!(review.line_comments.get(&7).unwrap().len(), 1);

        let listed = store.list_sessions_for_repo(&repo).unwrap();
        assert_eq!(listed[0].comment_count, 1);
    }

    /// Two sessions on one checkout: a working-tree one and a staged one, as
    /// `tuicr` then `tuicr -w` produces. Returns their refs in that order.
    fn two_sessions_on_one_checkout(
        temp: &tempfile::TempDir,
    ) -> (
        ReviewStore,
        PathBuf,
        ReviewSession,
        SessionRef,
        ReviewSession,
        SessionRef,
    ) {
        let repo = temp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let store = ReviewStore::with_reviews_dir(temp.path().join("reviews"));

        let first = test_session(repo.clone());
        let first_ref = store.save_review(&first).unwrap();

        let mut second = ReviewSession::new(
            repo.clone(),
            "abc1234".to_string(),
            Some("main".to_string()),
            SessionDiffSource::StagedAndUnstaged,
        );
        second.add_file(PathBuf::from("src/main.rs"), FileStatus::Modified, 0);
        let second_ref = store.save_review(&second).unwrap();

        (store, repo, first, first_ref, second, second_ref)
    }

    #[test]
    fn should_point_an_idle_session_at_the_live_one_on_the_same_checkout() {
        let temp = tempfile::tempdir().unwrap();
        let (store, repo, _first, _first_ref, second, second_ref) =
            two_sessions_on_one_checkout(&temp);

        crate::persistence::storage::mark_session_active_in_dir(
            &second,
            second_ref.path(),
            &temp.path().join("reviews"),
        )
        .unwrap();

        let listed = store.list_sessions_for_repo(&repo).unwrap();
        let live = listed.iter().find(|s| s.active).unwrap();
        let idle = listed.iter().find(|s| !s.active).unwrap();

        assert_eq!(idle.superseded_by.as_deref(), Some(live.slug.as_str()));
        assert_eq!(live.superseded_by, None);
    }

    #[test]
    fn should_clear_superseded_by_once_the_live_session_goes_away() {
        let temp = tempfile::tempdir().unwrap();
        let (store, repo, _first, _first_ref, second, second_ref) =
            two_sessions_on_one_checkout(&temp);
        let reviews_dir = temp.path().join("reviews");

        crate::persistence::storage::mark_session_active_in_dir(
            &second,
            second_ref.path(),
            &reviews_dir,
        )
        .unwrap();
        crate::persistence::storage::clear_active_session_for_pid_in_dir(&reviews_dir).unwrap();

        // Derived per listing, so closing the newer TUI un-supersedes the
        // older session rather than leaving a stale marker behind.
        let listed = store.list_sessions_for_repo(&repo).unwrap();
        assert!(listed.iter().all(|summary| summary.superseded_by.is_none()));
    }

    #[test]
    fn should_not_supersede_a_session_on_a_different_checkout() {
        let temp = tempfile::tempdir().unwrap();
        let reviews_dir = temp.path().join("reviews");
        let store = ReviewStore::with_reviews_dir(&reviews_dir);

        let one = temp.path().join("one");
        let two = temp.path().join("two");
        std::fs::create_dir_all(&one).unwrap();
        std::fs::create_dir_all(&two).unwrap();
        store.save_review(&test_session(one.clone())).unwrap();
        let live = test_session(two.clone());
        let live_ref = store.save_review(&live).unwrap();
        crate::persistence::storage::mark_session_active_in_dir(
            &live,
            live_ref.path(),
            &reviews_dir,
        )
        .unwrap();

        let listed = store.list_sessions_for_repo(&one).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].superseded_by, None);
    }

    #[test]
    fn should_carry_release_state_on_the_session_summary() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let store = ReviewStore::with_reviews_dir(temp.path().join("reviews"));
        let mut session = test_session(repo.clone());
        add(
            &mut session,
            CommentTarget::File {
                path: PathBuf::from("src/main.rs"),
            },
        );
        store.save_review(&session).unwrap();

        let listed = store.list_sessions_for_repo(&repo).unwrap();
        assert_eq!(listed[0].release_count, 0);
        assert_eq!(listed[0].unreleased_count, 1);
        assert_eq!(listed[0].released_at, None);

        session.release();
        store.save_review(&session).unwrap();

        let listed = store.list_sessions_for_repo(&repo).unwrap();
        assert_eq!(listed[0].release_count, 1);
        assert_eq!(listed[0].unreleased_count, 0);
        assert!(listed[0].released_at.is_some());
    }
}

#[cfg(test)]
mod list_slug_tests {
    use super::*;
    use crate::forge::traits::{ForgeRepository, PrSessionKey};
    use crate::model::SessionDiffSource;

    // A legacy hostless manifest entry of a non-default host must be listed
    // with a slug that `resolve_pr_session` accepts (list -> --session flow).
    #[test]
    fn should_list_resolvable_slug_for_legacy_non_default_host_session() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("reviews");
        let key = PrSessionKey::new(ForgeRepository::github("ghe.internal", "o", "r"), 42, "abc");
        let mut session = ReviewSession::new(
            PathBuf::from("forge:ghe.internal/o/r"),
            "abc".to_string(),
            Some("b".to_string()),
            SessionDiffSource::PullRequest,
        );
        session.pr_session_key = Some(key.clone());
        let target = storage::legacy_pr_target(&key);
        let path = dir.join(&target.relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_string(&session).unwrap()).unwrap();
        let entry = crate::persistence::manifest::entry_from_session(
            &session,
            target.relative,
            target.anchor,
        );
        let mut m = crate::persistence::manifest::load_manifest(&dir).unwrap_or_default();
        m.upsert(target.manifest_slug, entry);
        crate::persistence::manifest::save_manifest(&dir, &m).unwrap();

        let store = ReviewStore::with_reviews_dir(&dir);
        let listed = store.list_all_sessions().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].slug, "gh:o/r/pr/42@ghe.internal");
        let resolved = store.resolve_pr_session(&listed[0].slug).unwrap();
        assert_eq!(resolved.map(|r| r.path().to_path_buf()), Some(path));
    }
}
