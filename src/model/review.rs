use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use super::comment::{Comment, LineSide};
use super::diff_types::{DiffFile, FileStatus};
use crate::forge::remote_comments::PrCommentsVisibility;
use crate::forge::traits::PrSessionKey;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClearScope {
    CommentsOnly,
    CommentsAndReviewed,
}

pub(crate) enum CommentLocation {
    Review {
        index: usize,
    },
    File {
        path: PathBuf,
        index: usize,
    },
    Line {
        path: PathBuf,
        line: u32,
        side: LineSide,
        index: usize,
    },
}

/// Reversible serde codec for session paths. Serde's own `PathBuf` impl
/// refuses non-UTF-8 paths, which would make the whole session unsaveable.
/// UTF-8 paths stay plain strings (so existing files read unchanged); on Unix
/// any other path is written as `"\0unix-hex:<hex bytes>"` (a path cannot
/// contain NUL, so the tag is unambiguous) and decoded back to the exact bytes.
mod path_codec {
    use serde::{Deserialize, Deserializer, Serializer};
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};

    const TAG: &str = "\0unix-hex:";

    fn encode(path: &Path) -> String {
        if let Some(s) = path.to_str() {
            return s.to_string();
        }
        #[cfg(unix)]
        {
            use std::fmt::Write;
            use std::os::unix::ffi::OsStrExt;
            let mut out = String::from(TAG);
            for b in path.as_os_str().as_bytes() {
                let _ = write!(out, "{b:02x}");
            }
            out
        }
        #[cfg(not(unix))]
        {
            path.to_string_lossy().into_owned()
        }
    }

    fn decode(s: String) -> PathBuf {
        #[cfg(unix)]
        if let Some(hex) = s.strip_prefix(TAG) {
            use std::os::unix::ffi::OsStringExt;
            let bytes: Option<Vec<u8>> = (0..hex.len() / 2)
                .map(|i| {
                    hex.get(2 * i..2 * i + 2)
                        .and_then(|h| u8::from_str_radix(h, 16).ok())
                })
                .collect();
            if let Some(bytes) = bytes {
                return PathBuf::from(std::ffi::OsString::from_vec(bytes));
            }
        }
        PathBuf::from(s)
    }

    pub fn serialize<S: Serializer>(path: &Path, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&encode(path))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<PathBuf, D::Error> {
        Ok(decode(String::deserialize(d)?))
    }

    pub mod map {
        use super::*;
        use serde::ser::SerializeMap;

        pub fn serialize<S: Serializer, V: serde::Serialize>(
            map: &HashMap<PathBuf, V>,
            s: S,
        ) -> Result<S::Ok, S::Error> {
            let mut out = s.serialize_map(Some(map.len()))?;
            for (k, v) in map {
                out.serialize_entry(&encode(k), v)?;
            }
            out.end()
        }

        pub fn deserialize<'de, D: Deserializer<'de>, V: Deserialize<'de>>(
            d: D,
        ) -> Result<HashMap<PathBuf, V>, D::Error> {
            let raw = HashMap::<String, V>::deserialize(d)?;
            Ok(raw.into_iter().map(|(k, v)| (decode(k), v)).collect())
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileReview {
    #[serde(with = "path_codec")]
    pub path: PathBuf,
    pub reviewed: bool,
    pub status: FileStatus,
    pub file_comments: Vec<Comment>,
    pub line_comments: HashMap<u32, Vec<Comment>>,
    #[serde(default)]
    pub reviewed_hunks: BTreeSet<String>,
    #[serde(default)]
    pub content_hash: Option<u64>,
    /// Which group this file was placed in, as a stable opaque id into
    /// [`ReviewSession::groups`] (`docs/REGROUPING_STATE.md`). `None` on a
    /// session saved before grouping existed, and on every session reviewed
    /// with grouping off.
    ///
    /// Review state itself is path-keyed and knows nothing about groups, so a
    /// file that changes group keeps everything it had.
    #[serde(default)]
    pub group_id: Option<String>,
    /// Grouping feedback (`gd-26r.41`): the reader's opinion that this file is
    /// in the wrong group, carrying no destination. Path-keyed like the rest
    /// of `FileReview`, which is why a file mark survives a landing that mints
    /// fresh group ids — `docs/GROUPING.md`'s "this is wrong" outlives the
    /// group it was said about, unlike [`ReviewSession::marked_groups`].
    #[serde(default)]
    pub marked: bool,
}

/// One row of the session's group table (`docs/REGROUPING_STATE.md`).
///
/// The grouping is a persisted artefact of the session, not a derived view:
/// reopening never regroups, so yesterday's review shows yesterday's groups.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionGroup {
    /// Stable identity. What [`FileReview::group_id`] and the sidebar's
    /// group-scoped expansion state key on — never the name, which a regroup
    /// may change while leaving the group intact.
    pub id: String,
    /// Display only, rendered verbatim.
    pub name: String,
    /// Position in reading order.
    pub order: usize,
    /// `heuristics` | `refined` | `incremental` — what produced *this* group. A
    /// partial refine response leaves untouched groups on their old source, so
    /// one session can hold a mix.
    pub source: String,
    /// Set when the group was opened by incremental assignment rather than by
    /// a full pass.
    #[serde(default)]
    pub new_since_full_pass: bool,
    /// Set when the size cap's single split pass could not bound this group
    /// (`gd-26r.23`). Persisted for the same reason the grouping itself is:
    /// reopening never regroups, so the row that said the engine gave up here
    /// has to keep saying it.
    #[serde(default)]
    pub unbounded: bool,
}

impl FileReview {
    pub fn new(path: PathBuf, status: FileStatus, content_hash: u64) -> Self {
        Self {
            path,
            reviewed: false,
            status,
            file_comments: Vec::new(),
            line_comments: HashMap::new(),
            reviewed_hunks: BTreeSet::new(),
            content_hash: Some(content_hash),
            group_id: None,
            marked: false,
        }
    }

    pub fn comment_count(&self) -> usize {
        self.file_comments.len() + self.line_comments.values().map(|v| v.len()).sum::<usize>()
    }

    pub fn add_file_comment(&mut self, comment: Comment) {
        self.file_comments.push(comment);
    }

    pub fn add_line_comment(&mut self, line: u32, comment: Comment) {
        self.line_comments.entry(line).or_default().push(comment);
    }

    pub fn toggle_hunk_reviewed(&mut self, key: String) -> bool {
        if self.reviewed_hunks.contains(&key) {
            self.reviewed_hunks.remove(&key);
            false
        } else {
            self.reviewed_hunks.insert(key);
            true
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum SessionDiffSource {
    #[default]
    WorkingTree,
    Staged,
    Unstaged,
    StagedAndUnstaged,
    CommitRange,
    WorkingTreeAndCommits,
    StagedUnstagedAndCommits,
    /// Remote pull request review. Per-PR identity lives in
    /// `ReviewSession::pr_session_key`; this variant is a discriminator so
    /// the persistence layer can route to PR-specific filename construction.
    PullRequest,
    /// Single-file annotation surface opened with `--file <file>`. The
    /// persisted `base_commit` is a stable hash of the canonical target path.
    File,
    /// Whole-repo annotation surface. Every tracked file is shown in
    /// context-only rendering, sourced from `git ls-files`. The persisted
    /// `base_commit` for these sessions starts with `"pristine:"` so the
    /// reload path can match by prefix instead of exact HEAD.
    Pristine,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewSession {
    pub id: String,
    pub version: String,
    pub repo_path: PathBuf,
    #[serde(default)]
    pub branch_name: Option<String>,
    pub base_commit: String,
    #[serde(default)]
    pub diff_source: SessionDiffSource,
    #[serde(default)]
    pub commit_range: Option<Vec<String>>,
    /// Identity for PR-mode sessions. `None` for local sessions. Default is
    /// `None` so existing local session JSON deserializes unchanged.
    #[serde(default)]
    pub pr_session_key: Option<PrSessionKey>,
    /// Per-session visibility setting for existing remote forge comments.
    /// Only meaningful in PR mode. Defaults to `Unresolved` so a fresh PR
    /// session — or a session saved before this field existed — shows
    /// unresolved threads.
    #[serde(default)]
    pub remote_comments_visibility: PrCommentsVisibility,
    /// Persisted inline commit selector range for PR sessions. Indices
    /// reference the per-head-SHA `pr_commits` list captured at open
    /// time. `None` means "all commits" (or no selector). Older sessions
    /// without this field deserialize as `None`.
    #[serde(default)]
    pub commit_selection_range: Option<(usize, usize)>,
    /// PR mode only: the reviewer marked the PR description reviewed, which
    /// collapses it to its title row. Older sessions without this field
    /// deserialize as `false`.
    #[serde(default)]
    pub pr_description_reviewed: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// How many times the human has released this session with `:send`.
    /// Monotonic, and the only unambiguous "the batch is ready" signal a
    /// polling agent has: `updated_at` moves on every comment keystroke and
    /// on every idempotent `:w`, so it cannot punctuate a review. `0` means
    /// nothing has been released yet. Old session JSON rehydrates as `0`.
    #[serde(default)]
    pub release_count: u32,
    /// When the most recent `:send` happened, or `None` if the session has
    /// never been released.
    #[serde(default)]
    pub released_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub review_comments: Vec<Comment>,
    #[serde(with = "path_codec::map")]
    pub files: HashMap<PathBuf, FileReview>,
    /// The session's groups, in reading order. Empty on a session saved before
    /// grouping existed, and on every session reviewed with grouping off.
    #[serde(default)]
    pub groups: Vec<SessionGroup>,
    /// Grouping feedback (`gd-26r.41`): groups the reader marked as wrong,
    /// keyed by the same id string as [`SessionGroup::id`] and
    /// [`FileReview::group_id`]. Dropped wholesale on a landing
    /// (`App::land`, `src/app/regroup.rs`) because every landing mints fresh
    /// group ids, so a group mark points at nothing recoverable once one
    /// happens.
    #[serde(default)]
    pub marked_groups: BTreeSet<String>,
    /// How many times the session has landed a grouping — `:regroup`, a
    /// refine answer, or the `gd-26r.36` auto-regroup backstop — since it was
    /// opened. Modelled on `release_count` above: monotonic, `0` means the
    /// session opened on its persisted grouping and never landed a new one,
    /// and old session JSON rehydrates as `0`.
    ///
    /// Read seam for `gd-26r.43`'s log entry, which uses it to tell an
    /// offline reader that the snapshot it is reading was not the only
    /// partition the human saw. Nothing in this ticket consumes it.
    #[serde(default)]
    pub landing_count: u32,
    pub session_notes: Option<String>,
}

impl ReviewSession {
    fn file_review_is_invalidated(review: &FileReview, content_hash: u64) -> bool {
        review.reviewed && review.content_hash != Some(content_hash)
    }

    pub fn new(
        repo_path: PathBuf,
        base_commit: String,
        branch_name: Option<String>,
        diff_source: SessionDiffSource,
    ) -> Self {
        let now = Utc::now();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            version: "1.3".to_string(),
            repo_path,
            branch_name,
            base_commit,
            diff_source,
            commit_range: None,
            pr_session_key: None,
            remote_comments_visibility: PrCommentsVisibility::default(),
            commit_selection_range: None,
            pr_description_reviewed: false,
            created_at: now,
            updated_at: now,
            release_count: 0,
            released_at: None,
            review_comments: Vec::new(),
            files: HashMap::new(),
            groups: Vec::new(),
            marked_groups: BTreeSet::new(),
            landing_count: 0,
            session_notes: None,
        }
    }

    pub fn reviewed_count(&self) -> usize {
        self.files.values().filter(|f| f.reviewed).count()
    }

    pub fn has_reviewed_state(&self) -> bool {
        self.pr_description_reviewed
            || self
                .files
                .values()
                .any(|file| file.reviewed || !file.reviewed_hunks.is_empty())
    }

    /// Registers a file in the session. Returns true if the file was previously
    /// reviewed but its content changed, causing reviewed status to be reset.
    pub fn add_file(&mut self, path: PathBuf, status: FileStatus, content_hash: u64) -> bool {
        if let Some(review) = self.files.get_mut(&path) {
            // Read before the overwrite below: `rehashed` needs the hash the
            // file was last seen with, which the next line destroys.
            let old_hash = review.content_hash;
            let invalidated = Self::file_review_is_invalidated(review, content_hash);
            review.content_hash = Some(content_hash);
            if old_hash.is_some_and(|old| old != content_hash) {
                // A content-changed file is reassigned by incremental
                // assignment (`docs/REGROUPING_STATE.md`), and dropping its id
                // here is how it becomes unplaced. Nothing is lost by moving
                // it: the `reviewed` flag it carried is cleared below for the
                // same reason, so a reassignment never relocates something the
                // human had approved. A session saved before hashes existed
                // (`old_hash` unset) is not a content change and keeps its
                // grouping.
                review.group_id = None;
            }
            if invalidated {
                review.reviewed = false;
            }
            return invalidated;
        }
        self.files
            .insert(path.clone(), FileReview::new(path, status, content_hash));
        false
    }

    pub fn add_diff_file(&mut self, file: &DiffFile) -> bool {
        let path = file.display_path().clone();
        let invalidated = self.add_file(path.clone(), file.status, file.content_hash);
        if let Some(review) = self.files.get_mut(&path) {
            let valid_hunks: BTreeSet<_> = file.hunk_review_keys().into_iter().collect();
            review
                .reviewed_hunks
                .retain(|key| valid_hunks.contains(key));
        }
        invalidated
    }

    pub(crate) fn reconcile_diff_files(&mut self, diff_files: &[DiffFile]) {
        for file in diff_files {
            self.add_diff_file(file);
        }
    }

    pub(crate) fn invalidated_diff_file_count(&self, diff_files: &[DiffFile]) -> usize {
        diff_files
            .iter()
            .filter(|file| {
                self.files.get(file.display_path()).is_some_and(|review| {
                    Self::file_review_is_invalidated(review, file.content_hash)
                })
            })
            .count()
    }

    /// Register a transient filtered diff without dropping hunk keys that
    /// belong to the broader persisted review scope.
    /// A subset hash must not overwrite the persisted one, so an existing
    /// file keeps its `reviewed` flag, `content_hash` and hunk marks.
    pub fn add_diff_file_preserving_hunks(&mut self, file: &DiffFile) -> bool {
        let path = file.display_path().clone();
        if !self.files.contains_key(&path) {
            self.add_file(path, file.status, file.content_hash);
        }
        false
    }

    pub fn get_file_mut(&mut self, path: &PathBuf) -> Option<&mut FileReview> {
        self.files.get_mut(path)
    }

    pub(crate) fn remove_comment(&mut self, location: &CommentLocation) -> bool {
        match location {
            CommentLocation::Review { index } => {
                if self
                    .review_comments
                    .get(*index)
                    .is_some_and(|comment| !comment.is_locked())
                {
                    self.review_comments.remove(*index);
                    return true;
                }
            }
            CommentLocation::File { path, index } => {
                if let Some(review) = self.get_file_mut(path)
                    && review
                        .file_comments
                        .get(*index)
                        .is_some_and(|comment| !comment.is_locked())
                {
                    review.file_comments.remove(*index);
                    return true;
                }
            }
            CommentLocation::Line {
                path,
                line,
                side,
                index,
            } => {
                if let Some(review) = self.get_file_mut(path)
                    && let Some(comments) = review.line_comments.get_mut(line)
                    && comments.get(*index).is_some_and(|comment| {
                        !comment.is_locked() && comment.side.unwrap_or(LineSide::New) == *side
                    })
                {
                    comments.remove(*index);
                    if comments.is_empty() {
                        review.line_comments.remove(line);
                    }
                    return true;
                }
            }
        }
        false
    }

    pub(crate) fn find_comment_by_id(&self, comment_id: &str) -> Option<CommentLocation> {
        for (index, comment) in self.review_comments.iter().enumerate() {
            if comment.id == comment_id {
                return Some(CommentLocation::Review { index });
            }
        }
        for (path, review) in &self.files {
            for (index, comment) in review.file_comments.iter().enumerate() {
                if comment.id == comment_id {
                    return Some(CommentLocation::File {
                        path: path.clone(),
                        index,
                    });
                }
            }
            for (line, comments) in &review.line_comments {
                for (index, comment) in comments.iter().enumerate() {
                    if comment.id == comment_id {
                        return Some(CommentLocation::Line {
                            path: path.clone(),
                            line: *line,
                            side: comment.side.unwrap_or(LineSide::New),
                            index,
                        });
                    }
                }
            }
        }
        None
    }

    /// Every comment in the session, review-level and per-file, in no
    /// particular order.
    pub fn comments_mut(&mut self) -> impl Iterator<Item = &mut Comment> {
        self.review_comments
            .iter_mut()
            .chain(self.files.values_mut().flat_map(|file| {
                file.file_comments
                    .iter_mut()
                    .chain(file.line_comments.values_mut().flatten())
            }))
    }

    /// Every comment in the session, review-level and per-file, in no
    /// particular order.
    pub fn comments(&self) -> impl Iterator<Item = &Comment> {
        self.review_comments
            .iter()
            .chain(self.files.values().flat_map(|file| {
                file.file_comments
                    .iter()
                    .chain(file.line_comments.values().flatten())
            }))
    }

    /// Comments written since the last release.
    pub fn unreleased_count(&self) -> usize {
        self.comments().filter(|c| !c.is_released()).count()
    }

    /// Publish the current batch: bump `release_count`, stamp every
    /// unreleased comment with the new batch number, and record the time.
    /// Returns how many comments the bump admitted.
    ///
    /// The counter moves even when nothing is unreleased. `:send` means "look
    /// now", and "I am done, no further notes" is a message the human needs to
    /// be able to send after answering an agent's replies — that was the
    /// go-idle-waiting-on-a-human failure the loop experiment recorded.
    pub fn release(&mut self) -> usize {
        self.release_count += 1;
        let batch = self.release_count;
        self.released_at = Some(Utc::now());
        let mut released = 0;
        for comment in self.comments_mut() {
            if comment.released_in.is_none() {
                comment.released_in = Some(batch);
                released += 1;
            }
        }
        released
    }

    pub fn has_comments(&self) -> bool {
        !self.review_comments.is_empty() || self.files.values().any(|f| f.comment_count() > 0)
    }

    pub fn comment_count(&self) -> usize {
        self.review_comments.len()
            + self
                .files
                .values()
                .map(|f| f.comment_count())
                .sum::<usize>()
    }

    pub fn clear_comments(&mut self, scope: ClearScope) -> (usize, usize) {
        let mut cleared = self.review_comments.len();
        let mut unreviewed = 0;
        self.review_comments.clear();
        for file in self.files.values_mut() {
            cleared += file.comment_count();
            file.file_comments.clear();
            file.line_comments.clear();
            if scope == ClearScope::CommentsAndReviewed {
                if file.reviewed || !file.reviewed_hunks.is_empty() {
                    unreviewed += 1;
                }
                file.reviewed = false;
                file.reviewed_hunks.clear();
            }
        }
        // The PR description's mark is reset too, but it is not a file, so it
        // stays out of the unreviewed-files count.
        if scope == ClearScope::CommentsAndReviewed {
            self.pr_description_reviewed = false;
        }
        (cleared, unreviewed)
    }

    /// Writes a grouping into the session: the group table in reading order,
    /// and each file's group id.
    ///
    /// Files the grouping does not mention keep whatever they had, so a
    /// grouping computed over a narrowed changeset does not blank the ids of
    /// files that are merely out of view.
    pub fn record_grouping(&mut self, grouping: &crate::grouping::Grouping) {
        self.groups = grouping
            .groups()
            .iter()
            .enumerate()
            .map(|(order, group)| SessionGroup {
                id: group.id.as_str().to_string(),
                name: group.name.clone(),
                order,
                source: group.source.as_str().to_string(),
                new_since_full_pass: group.new_since_full_pass,
                unbounded: group.unbounded,
            })
            .collect();

        for assignment in grouping.assignments() {
            if let Some(review) = self.files.get_mut(&assignment.path) {
                review.group_id = Some(assignment.group_id.as_str().to_string());
            }
        }
    }

    /// Whether the session's grouping already describes *this* changeset, which
    /// is the question "has this review been grouped already?" and therefore the
    /// question "would a refine be a second one?".
    ///
    /// A **majority** of the paths, not all of them and not one of them, and it
    /// has to be tolerant in one direction and strict in the other. Reopening a
    /// session whose working tree moved a little under it must not refine again
    /// (`docs/REGROUPING_STATE.md`: the wait is once per review), so a few
    /// unplaced files cannot make the answer `false`. Switching to a target the
    /// session never grouped must refine, so a couple of paths in common cannot
    /// make it `true`.
    ///
    /// Distinct from [`Self::grouping_for`], which now answers for any drift at
    /// all by placing the files that moved. This is the gate; that is the work.
    pub fn covers(&self, changeset: &crate::grouping::changeset::Changeset) -> bool {
        if self.groups.is_empty() || changeset.is_empty() {
            return false;
        }
        let known: BTreeSet<&str> = self.groups.iter().map(|group| group.id.as_str()).collect();
        let placed = changeset
            .files
            .iter()
            .filter(|file| {
                self.files
                    .get(&PathBuf::from(&file.path))
                    .and_then(|review| review.group_id.as_deref())
                    .is_some_and(|id| known.contains(id))
            })
            .count();
        placed * 2 > changeset.len()
    }

    /// The grouping this session was last saved with, carried onto `changeset`.
    ///
    /// `None` only when the session has never been grouped. Reopening a session
    /// never regroups (`docs/REGROUPING_STATE.md`): a grouping that still
    /// describes the working tree comes back verbatim, group ids and all, and
    /// drift below that level is **incremental assignment**, not a reason to
    /// recompute. Every file that kept its group id stays exactly where it was;
    /// the files that appeared, moved or lost their id to a content change are
    /// placed by [`crate::grouping::assign_incrementally`].
    ///
    /// Recomputing the whole partition over any drift at all — which is what
    /// this did before `gd-26r.33` — is deterministic and free, and it throws
    /// away the one thing incremental assignment exists to keep: a reader who
    /// is working through the groups must not have them renamed and renumbered
    /// because one file appeared.
    pub fn grouping_for(
        &self,
        changeset: &crate::grouping::changeset::Changeset,
    ) -> Option<crate::grouping::Grouping> {
        use crate::grouping::passes::GroupingConfig;
        use crate::grouping::{GroupId, GroupSource, PresentedGroup, assign_incrementally};

        if self.groups.is_empty() {
            return None;
        }

        let known: HashMap<&str, &SessionGroup> = self
            .groups
            .iter()
            .map(|group| (group.id.as_str(), group))
            .collect();

        let mut members: HashMap<&str, Vec<String>> = HashMap::new();
        for file in &changeset.files {
            // A file with no review record, no id, or an id the table no longer
            // holds is simply unplaced. It reaches incremental assignment
            // below, which is the one rule that covers every non-regroup path.
            let Some(group_id) = self
                .files
                .get(&PathBuf::from(&file.path))
                .and_then(|review| review.group_id.as_deref())
                .filter(|id| known.contains_key(id))
            else {
                continue;
            };
            members.entry(group_id).or_default().push(file.path.clone());
        }

        let mut table: Vec<&SessionGroup> = self.groups.iter().collect();
        table.sort_by_key(|group| group.order);

        // A group holding nothing in *this* changeset keeps its order slot and
        // its id while any file in the session still names it — a narrowed
        // commit range must not lose the group its files return to. A group
        // nothing names at all is dead and is dropped, so switching between
        // unrelated ranges cannot silt the table up.
        let named: BTreeSet<&str> = self
            .files
            .values()
            .filter_map(|review| review.group_id.as_deref())
            .collect();

        let kept: Vec<PresentedGroup> = table
            .into_iter()
            .filter(|group| named.contains(group.id.as_str()))
            .map(|group| PresentedGroup {
                id: GroupId::from_persisted(group.id.clone()),
                name: group.name.clone(),
                source: GroupSource::from_persisted(&group.source),
                new_since_full_pass: group.new_since_full_pass,
                unbounded: group.unbounded,
                members: members.remove(group.id.as_str()).unwrap_or_default(),
            })
            .collect();

        Some(assign_incrementally(
            changeset,
            kept,
            GroupingConfig::default(),
        ))
    }

    pub fn is_file_reviewed(&self, path: &PathBuf) -> bool {
        self.files.get(path).map(|r| r.reviewed).unwrap_or(false)
    }

    pub fn is_hunk_reviewed(&self, path: &PathBuf, key: &str) -> bool {
        self.files
            .get(path)
            .is_some_and(|review| review.reviewed_hunks.contains(key))
    }

    /// Grouping feedback (`gd-26r.41`): whether `path` carries a "this file is
    /// in the wrong group" mark. `false` for a path the session has no
    /// [`FileReview`] for.
    pub fn is_file_marked(&self, path: &Path) -> bool {
        self.files.get(path).is_some_and(|review| review.marked)
    }

    /// Flips `path`'s mark and returns the new state. A no-op that returns
    /// `false` when the session has no [`FileReview`] for `path` — there is
    /// nothing to carry the mark.
    pub fn toggle_file_mark(&mut self, path: &Path) -> bool {
        let Some(review) = self.files.get_mut(path) else {
            return false;
        };
        review.marked = !review.marked;
        review.marked
    }

    /// Whether the group named by `id` carries a mark.
    pub fn is_group_marked(&self, id: &str) -> bool {
        self.marked_groups.contains(id)
    }

    /// Flips the mark on the group named by `id` and returns the new state.
    pub fn toggle_group_mark(&mut self, id: &str) -> bool {
        if self.marked_groups.remove(id) {
            false
        } else {
            self.marked_groups.insert(id.to_string());
            true
        }
    }

    /// Drops every group mark. Called on a landing (`App::land`,
    /// `src/app/regroup.rs`), which mints fresh group ids wholesale, so a mark
    /// left behind would point at a group that no longer exists in any
    /// recoverable sense.
    pub fn clear_group_marks(&mut self) {
        self.marked_groups.clear();
    }

    /// Every marked file's path, sorted for a deterministic read.
    ///
    /// Read seam for `gd-26r.42`'s verdict prompt, which shows the
    /// accumulated marks rather than offering a file picker. Nothing in this
    /// ticket consumes it.
    pub fn marked_files(&self) -> Vec<&Path> {
        let mut paths: Vec<&Path> = self
            .files
            .values()
            .filter(|review| review.marked)
            .map(|review| review.path.as_path())
            .collect();
        paths.sort_unstable();
        paths
    }

    /// Every marked group's id, sorted for a deterministic read.
    ///
    /// Read seam for `gd-26r.42`'s verdict prompt. Nothing in this ticket
    /// consumes it.
    pub fn marked_group_ids(&self) -> Vec<&str> {
        self.marked_groups.iter().map(String::as_str).collect()
    }

    /// Records that the session landed a grouping. Saturating, since a landing
    /// counter that wrapped would undercount rather than overflow visibly.
    pub fn record_landing(&mut self) {
        self.landing_count = self.landing_count.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::comment::{Comment, CommentType};
    use crate::model::{DiffHunk, DiffLine, LineOrigin};

    // Arbitrary hash value for tests that don't care about the specific hash.
    const SOME_HASH: u64 = 0xdeadbeef;

    fn test_session() -> ReviewSession {
        ReviewSession::new(
            PathBuf::from("/repo"),
            "abc123".to_string(),
            None,
            SessionDiffSource::WorkingTree,
        )
    }

    fn test_hunk(new_start: u32, content: &str) -> DiffHunk {
        DiffHunk {
            header: format!("@@ -{new_start},1 +{new_start},1 @@"),
            lines: vec![DiffLine {
                origin: LineOrigin::Context,
                content: content.to_string(),
                old_lineno: Some(new_start),
                new_lineno: Some(new_start),
                raw_content: None,
                highlighted_spans: None,
                stage: None,
            }],
            old_start: new_start,
            old_count: 1,
            new_start,
            new_count: 1,
        }
    }

    fn test_diff_file(path: &str, hunks: Vec<DiffHunk>) -> DiffFile {
        let content_hash = DiffFile::compute_content_hash(&hunks);
        DiffFile {
            old_path: None,
            new_path: Some(PathBuf::from(path)),
            status: FileStatus::Modified,
            hunks,
            is_binary: false,
            is_too_large: false,
            is_commit_message: false,
            content_hash,
            full_text: None,
        }
    }

    #[test]
    fn should_return_zero_when_clearing_empty_session() {
        let mut session = test_session();
        let (cleared, unreviewed) = session.clear_comments(ClearScope::CommentsAndReviewed);
        assert_eq!(cleared, 0);
        assert_eq!(unreviewed, 0);
    }

    #[test]
    fn should_clear_review_level_comments() {
        let mut session = test_session();
        session.review_comments.push(Comment::new(
            "note".to_string(),
            CommentType::from_id("note"),
            None,
        ));
        session.review_comments.push(Comment::new(
            "issue".to_string(),
            CommentType::from_id("issue"),
            None,
        ));

        let (cleared, unreviewed) = session.clear_comments(ClearScope::CommentsAndReviewed);
        assert_eq!(cleared, 2);
        assert_eq!(unreviewed, 0);
        assert!(session.review_comments.is_empty());
    }

    #[test]
    fn should_clear_file_and_line_comments() {
        let mut session = test_session();
        let path = PathBuf::from("src/main.rs");
        session.add_file(path.clone(), FileStatus::Modified, SOME_HASH);
        let file = session.get_file_mut(&path).unwrap();
        file.add_file_comment(Comment::new(
            "comment".to_string(),
            CommentType::from_id("note"),
            None,
        ));
        file.add_line_comment(
            10,
            Comment::new("line".to_string(), CommentType::from_id("note"), None),
        );

        let (cleared, _) = session.clear_comments(ClearScope::CommentsAndReviewed);
        assert_eq!(cleared, 2);

        let file = session.files.get(&path).unwrap();
        assert!(file.file_comments.is_empty());
        assert!(file.line_comments.is_empty());
    }

    #[test]
    fn should_find_review_level_comment_by_id() {
        let mut session = test_session();
        let first = Comment::new("first".to_string(), CommentType::from_id("note"), None);
        let second = Comment::new("second".to_string(), CommentType::from_id("note"), None);
        let second_id = second.id.clone();
        session.review_comments.push(first);
        session.review_comments.push(second);

        let location = session.find_comment_by_id(&second_id);

        assert!(matches!(
            location,
            Some(CommentLocation::Review { index: 1 })
        ));
    }

    #[test]
    fn should_find_file_level_comment_by_id() {
        let mut session = test_session();
        let path = PathBuf::from("src/main.rs");
        session.add_file(path.clone(), FileStatus::Modified, SOME_HASH);
        let comment = Comment::new("note".to_string(), CommentType::from_id("note"), None);
        let comment_id = comment.id.clone();
        let file = session.get_file_mut(&path).unwrap();
        file.add_file_comment(comment);

        let location = session.find_comment_by_id(&comment_id).unwrap();

        let CommentLocation::File {
            path: found_path,
            index,
        } = location
        else {
            panic!("expected file-level comment location");
        };
        assert_eq!(found_path, path);
        assert_eq!(index, 0);
    }

    #[test]
    fn should_find_line_level_comment_by_id_with_side() {
        let mut session = test_session();
        let path = PathBuf::from("src/main.rs");
        session.add_file(path.clone(), FileStatus::Modified, SOME_HASH);
        let comment = Comment::new(
            "note".to_string(),
            CommentType::from_id("note"),
            Some(LineSide::Old),
        );
        let comment_id = comment.id.clone();
        let file = session.get_file_mut(&path).unwrap();
        file.add_line_comment(42, comment);

        let location = session.find_comment_by_id(&comment_id).unwrap();

        let CommentLocation::Line {
            path: found_path,
            line,
            side,
            index,
        } = location
        else {
            panic!("expected line-level comment location");
        };
        assert_eq!(found_path, path);
        assert_eq!(line, 42);
        assert_eq!(side, LineSide::Old);
        assert_eq!(index, 0);
    }

    #[test]
    fn should_return_none_for_unknown_comment_id() {
        let mut session = test_session();
        session.review_comments.push(Comment::new(
            "note".to_string(),
            CommentType::from_id("note"),
            None,
        ));

        assert!(session.find_comment_by_id("no-such-id").is_none());
    }

    #[test]
    fn should_count_review_level_and_file_and_line_comments() {
        let mut session = test_session();
        assert_eq!(session.comment_count(), 0);

        session.review_comments.push(Comment::new(
            "note".to_string(),
            CommentType::from_id("note"),
            None,
        ));

        let path = PathBuf::from("src/main.rs");
        session.add_file(path.clone(), FileStatus::Modified, SOME_HASH);
        let file = session.get_file_mut(&path).unwrap();
        file.add_file_comment(Comment::new(
            "comment".to_string(),
            CommentType::from_id("note"),
            None,
        ));
        file.add_line_comment(
            10,
            Comment::new("line".to_string(), CommentType::from_id("note"), None),
        );

        assert_eq!(session.comment_count(), 3);
    }

    #[test]
    fn should_reset_reviewed_status_on_all_files() {
        let mut session = test_session();
        let path_a = PathBuf::from("a.rs");
        let path_b = PathBuf::from("b.rs");
        session.add_file(path_a.clone(), FileStatus::Modified, SOME_HASH);
        session.add_file(path_b.clone(), FileStatus::Added, SOME_HASH);

        session.get_file_mut(&path_a).unwrap().reviewed = true;
        session.get_file_mut(&path_b).unwrap().reviewed = true;

        let (cleared, unreviewed) = session.clear_comments(ClearScope::CommentsAndReviewed);
        assert_eq!(cleared, 0);
        assert_eq!(unreviewed, 2);
        assert!(!session.is_file_reviewed(&path_a));
        assert!(!session.is_file_reviewed(&path_b));
    }

    #[test]
    fn should_only_count_reviewed_files_as_unreviewed() {
        let mut session = test_session();
        let reviewed = PathBuf::from("reviewed.rs");
        let pending = PathBuf::from("pending.rs");
        session.add_file(reviewed.clone(), FileStatus::Modified, SOME_HASH);
        session.add_file(pending.clone(), FileStatus::Modified, SOME_HASH);

        session.get_file_mut(&reviewed).unwrap().reviewed = true;

        let (_, unreviewed) = session.clear_comments(ClearScope::CommentsAndReviewed);
        assert_eq!(unreviewed, 1);
    }

    #[test]
    fn should_clear_both_comments_and_reviewed_status() {
        let mut session = test_session();
        let path = PathBuf::from("src/lib.rs");
        session.add_file(path.clone(), FileStatus::Modified, SOME_HASH);
        let file = session.get_file_mut(&path).unwrap();
        file.reviewed = true;
        file.add_file_comment(Comment::new(
            "comment".to_string(),
            CommentType::from_id("note"),
            None,
        ));

        session.review_comments.push(Comment::new(
            "review".to_string(),
            CommentType::from_id("note"),
            None,
        ));

        let (cleared, unreviewed) = session.clear_comments(ClearScope::CommentsAndReviewed);
        assert_eq!(cleared, 2);
        assert_eq!(unreviewed, 1);
        assert!(!session.is_file_reviewed(&path));
    }

    #[test]
    fn should_clear_hunk_reviewed_status() {
        let mut session = test_session();
        let file = test_diff_file("src/main.rs", vec![test_hunk(10, "same")]);
        let path = file.display_path().clone();
        let key = file.hunk_review_key(0).unwrap();

        session.add_diff_file(&file);
        session
            .get_file_mut(&path)
            .unwrap()
            .toggle_hunk_reviewed(key.clone());

        let (cleared, unreviewed) = session.clear_comments(ClearScope::CommentsAndReviewed);

        assert_eq!(cleared, 0);
        assert_eq!(unreviewed, 1);
        assert!(!session.is_hunk_reviewed(&path, &key));
    }

    #[test]
    fn should_preserve_reviewed_status_when_requested() {
        let mut session = test_session();
        let path = PathBuf::from("src/lib.rs");
        session.add_file(path.clone(), FileStatus::Modified, SOME_HASH);
        let file = session.get_file_mut(&path).unwrap();
        file.reviewed = true;
        file.add_file_comment(Comment::new(
            "comment".to_string(),
            CommentType::from_id("note"),
            None,
        ));

        session.review_comments.push(Comment::new(
            "review".to_string(),
            CommentType::from_id("note"),
            None,
        ));

        let (cleared, unreviewed) = session.clear_comments(ClearScope::CommentsOnly);
        assert_eq!(cleared, 2);
        assert_eq!(unreviewed, 0);
        assert!(session.is_file_reviewed(&path));
    }

    #[test]
    fn should_store_content_hash_on_new_file() {
        let mut session = test_session();
        let path = PathBuf::from("new.rs");
        session.add_file(path.clone(), FileStatus::Added, 42);

        let file = session.files.get(&path).unwrap();
        assert_eq!(file.content_hash, Some(42));
        assert!(!file.reviewed);
    }

    #[test]
    fn should_keep_reviewed_when_hash_unchanged() {
        let mut session = test_session();
        let path = PathBuf::from("stable.rs");
        session.add_file(path.clone(), FileStatus::Modified, 100);
        session.get_file_mut(&path).unwrap().reviewed = true;

        let invalidated = session.add_file(path.clone(), FileStatus::Modified, 100);
        assert!(!invalidated);
        assert!(session.is_file_reviewed(&path));
    }

    #[test]
    fn should_reset_reviewed_when_hash_changes() {
        let mut session = test_session();
        let path = PathBuf::from("changed.rs");
        session.add_file(path.clone(), FileStatus::Modified, 100);
        session.get_file_mut(&path).unwrap().reviewed = true;

        let invalidated = session.add_file(path.clone(), FileStatus::Modified, 200);
        assert!(invalidated);
        assert!(!session.is_file_reviewed(&path));
    }

    #[test]
    fn should_not_report_invalidated_for_unreviewed_file_with_changed_hash() {
        let mut session = test_session();
        let path = PathBuf::from("pending.rs");
        session.add_file(path.clone(), FileStatus::Modified, 100);

        let invalidated = session.add_file(path.clone(), FileStatus::Modified, 200);
        assert!(!invalidated);
        assert!(!session.is_file_reviewed(&path));
    }

    #[test]
    fn should_update_hash_even_when_not_reviewed() {
        let mut session = test_session();
        let path = PathBuf::from("evolving.rs");
        session.add_file(path.clone(), FileStatus::Modified, 100);
        session.add_file(path.clone(), FileStatus::Modified, 200);

        let file = session.files.get(&path).unwrap();
        assert_eq!(file.content_hash, Some(200));
    }

    /// Snapshot of a session JSON produced before PR 3 landed. New fields
    /// must deserialize with defaults; this guards against accidental
    /// breaking changes to the on-disk format.
    const LEGACY_SESSION_JSON: &str = r##"{
        "id": "abc-uuid",
        "version": "1.2",
        "repo_path": "/tmp/test-repo",
        "branch_name": "main",
        "base_commit": "deadbeef",
        "diff_source": "working_tree",
        "created_at": "2026-05-01T12:00:00Z",
        "updated_at": "2026-05-01T12:00:00Z",
        "review_comments": [],
        "files": {},
        "session_notes": null
    }"##;

    mod release_boundary {
        use super::*;

        /// A session with one review-level comment and one line comment, so a
        /// release has to reach both storage locations.
        fn session_with_two_comments() -> ReviewSession {
            let mut session = test_session();
            let path = PathBuf::from("src/main.rs");
            session.add_file(path.clone(), FileStatus::Modified, 1);
            session.review_comments.push(Comment::new(
                "overall".to_string(),
                CommentType::None,
                None,
            ));
            session.get_file_mut(&path).unwrap().add_line_comment(
                42,
                Comment::new("here".to_string(), CommentType::None, None),
            );
            session
        }

        #[test]
        fn should_stamp_every_unreleased_comment_with_the_new_batch_number() {
            // given
            let mut session = session_with_two_comments();
            assert_eq!(session.unreleased_count(), 2);
            // when
            let released = session.release();
            // then
            assert_eq!(released, 2);
            assert_eq!(session.release_count, 1);
            assert!(session.released_at.is_some());
            assert!(session.comments().all(|c| c.released_in == Some(1)));
            assert_eq!(session.unreleased_count(), 0);
        }

        #[test]
        fn should_leave_earlier_batches_alone_on_a_second_release() {
            // given a released session that gains one more comment
            let mut session = session_with_two_comments();
            session.release();
            session
                .review_comments
                .push(Comment::new("late".to_string(), CommentType::None, None));
            // when
            let released = session.release();
            // then only the new comment joins batch 2
            assert_eq!(released, 1);
            assert_eq!(session.release_count, 2);
            assert_eq!(
                session
                    .comments()
                    .filter(|c| c.released_in == Some(1))
                    .count(),
                2
            );
            assert_eq!(
                session
                    .comments()
                    .filter(|c| c.released_in == Some(2))
                    .count(),
                1
            );
        }

        #[test]
        fn should_bump_the_counter_even_when_nothing_is_unreleased() {
            // given a session with nothing new to say
            let mut session = session_with_two_comments();
            session.release();
            // when the human sends anyway — "that is all, no further notes"
            let released = session.release();
            // then the poller still sees the counter move
            assert_eq!(released, 0);
            assert_eq!(session.release_count, 2);
        }

        #[test]
        fn should_default_release_state_for_legacy_session_json() {
            // given a session JSON predating the release boundary
            let session: ReviewSession = serde_json::from_str(LEGACY_SESSION_JSON).unwrap();
            // then it reads as never released
            assert_eq!(session.release_count, 0);
            assert_eq!(session.released_at, None);
        }
    }

    #[test]
    fn should_deserialize_pre_pr3_session_without_breakage() {
        // given a session JSON from before PR 3 landed
        // when
        let session: ReviewSession =
            serde_json::from_str(LEGACY_SESSION_JSON).expect("legacy session should parse");
        // then — new fields default to None / their default and identity is preserved
        assert_eq!(session.id, "abc-uuid");
        assert_eq!(session.base_commit, "deadbeef");
        assert_eq!(session.diff_source, SessionDiffSource::WorkingTree);
        assert!(session.pr_session_key.is_none());
        assert!(session.commit_range.is_none());
        // Per spec: an older session without remote_comments_visibility
        // defaults to `Unresolved` on read so PR-mode behavior stays sane.
        assert_eq!(
            session.remote_comments_visibility,
            PrCommentsVisibility::Unresolved
        );
    }

    #[test]
    fn should_round_trip_remote_comments_visibility_on_session() {
        // given
        let mut session = ReviewSession::new(
            PathBuf::from("forge:github.com/agavra/tuicr"),
            "abcdef0123456789".to_string(),
            Some("reviews".to_string()),
            SessionDiffSource::PullRequest,
        );
        session.remote_comments_visibility = PrCommentsVisibility::All;
        // when
        let json = serde_json::to_string(&session).unwrap();
        let restored: ReviewSession = serde_json::from_str(&json).unwrap();
        // then
        assert_eq!(
            restored.remote_comments_visibility,
            PrCommentsVisibility::All
        );
    }

    #[test]
    fn should_round_trip_commit_selection_range_on_pr_session() {
        // given a PR session with a strict-subset commit range selection
        let mut session = ReviewSession::new(
            PathBuf::from("forge:github.com/agavra/tuicr"),
            "abcdef0123456789".to_string(),
            Some("reviews".to_string()),
            SessionDiffSource::PullRequest,
        );
        session.commit_selection_range = Some((1, 3));
        // when
        let json = serde_json::to_string(&session).unwrap();
        let restored: ReviewSession = serde_json::from_str(&json).unwrap();
        // then
        assert_eq!(restored.commit_selection_range, Some((1, 3)));
    }

    #[test]
    fn should_round_trip_comment_commit_id_on_session() {
        // given a session with a file comment and a line comment both scoped
        // to a single commit
        use crate::model::comment::LineSide;
        let mut session = test_session();
        session.add_file(PathBuf::from("src/lib.rs"), FileStatus::Modified, SOME_HASH);
        let file_comment = Comment::new(
            "file note on commit aaa".to_string(),
            CommentType::from_id("note"),
            None,
        )
        .with_commit_id("aaa111");
        let line_comment = Comment::new(
            "line note on commit bbb".to_string(),
            CommentType::from_id("issue"),
            Some(LineSide::New),
        )
        .with_commit_id("bbb222");
        let review = session.get_file_mut(&PathBuf::from("src/lib.rs")).unwrap();
        review.add_file_comment(file_comment.clone());
        review.add_line_comment(42, line_comment.clone());

        // when serialized and restored
        let json = serde_json::to_string(&session).unwrap();
        let restored: ReviewSession = serde_json::from_str(&json).unwrap();

        // then the commit_id survives the round trip
        let r = restored.files.get(&PathBuf::from("src/lib.rs")).unwrap();
        assert_eq!(r.file_comments.len(), 1);
        assert_eq!(
            r.file_comments[0].commit_id,
            Some("aaa111".to_string()),
            "file comment commit_id must round-trip"
        );
        let line = r.line_comments.get(&42).unwrap();
        assert_eq!(line.len(), 1);
        assert_eq!(
            line[0].commit_id,
            Some("bbb222".to_string()),
            "line comment commit_id must round-trip"
        );
    }

    #[test]
    fn should_default_commit_id_to_none_for_legacy_comment_json() {
        // given a comment JSON saved before commit_id existed
        let json = r#"{
            "id": "legacy-id",
            "content": "old note",
            "comment_type": "note",
            "created_at": "2024-01-01T00:00:00Z",
            "line_context": null,
            "side": null,
            "line_range": null,
            "author": "user",
            "lifecycle_state": "local_draft",
            "remote_review_id": null,
            "remote_comment_id": null
        }"#;
        // when
        let comment: Comment = serde_json::from_str(json).unwrap();
        // then
        assert_eq!(
            comment.commit_id, None,
            "comment JSON without commit_id must default to None"
        );
        assert_eq!(
            comment.in_reply_to, None,
            "comment JSON without in_reply_to must default to None"
        );
    }

    #[test]
    fn should_default_pr_description_reviewed_to_false_for_legacy_session() {
        // given a session JSON saved before pr_description_reviewed existed
        // when
        let session: ReviewSession =
            serde_json::from_str(LEGACY_SESSION_JSON).expect("legacy session should parse");
        // then
        assert!(!session.pr_description_reviewed);
    }

    #[test]
    fn should_round_trip_pr_description_reviewed_on_pr_session() {
        // given
        let mut session = ReviewSession::new(
            PathBuf::from("forge:github.com/agavra/tuicr"),
            "abcdef0123456789".to_string(),
            Some("reviews".to_string()),
            SessionDiffSource::PullRequest,
        );
        session.pr_description_reviewed = true;
        // when
        let json = serde_json::to_string(&session).unwrap();
        let restored: ReviewSession = serde_json::from_str(&json).unwrap();
        // then
        assert!(restored.pr_description_reviewed);
        assert!(restored.has_reviewed_state());
    }

    #[test]
    fn should_clear_pr_description_reviewed_only_with_reviewed_marks() {
        let mut session = ReviewSession::new(
            PathBuf::from("forge:github.com/agavra/tuicr"),
            "abcdef0123456789".to_string(),
            None,
            SessionDiffSource::PullRequest,
        );
        session.pr_description_reviewed = true;

        session.clear_comments(ClearScope::CommentsOnly);
        assert!(session.pr_description_reviewed);

        let (cleared, unreviewed) = session.clear_comments(ClearScope::CommentsAndReviewed);
        assert_eq!(
            (cleared, unreviewed),
            (0, 0),
            "the description is not a file"
        );
        assert!(!session.pr_description_reviewed);
    }

    #[test]
    fn should_default_commit_selection_range_to_none_for_legacy_session() {
        // given a session JSON saved before commit_selection_range existed
        // when
        let session: ReviewSession =
            serde_json::from_str(LEGACY_SESSION_JSON).expect("legacy session should parse");
        // then
        assert_eq!(session.commit_selection_range, None);
    }

    #[test]
    fn should_round_trip_pr_session_via_serde() {
        // given
        let mut session = ReviewSession::new(
            PathBuf::from("forge:github.com/agavra/tuicr"),
            "abcdef0123456789".to_string(),
            Some("reviews".to_string()),
            SessionDiffSource::PullRequest,
        );
        let key = PrSessionKey::new(
            crate::forge::traits::ForgeRepository::github("github.com", "agavra", "tuicr"),
            125,
            "abcdef0123456789".to_string(),
        );
        session.pr_session_key = Some(key.clone());
        // when
        let json = serde_json::to_string(&session).unwrap();
        let restored: ReviewSession = serde_json::from_str(&json).unwrap();
        // then
        assert_eq!(restored.pr_session_key, Some(key));
        assert_eq!(restored.diff_source, SessionDiffSource::PullRequest);
    }

    #[test]
    fn should_default_reviewed_hunks_for_legacy_file_review() {
        let json = r#"{
            "path": "src/main.rs",
            "reviewed": false,
            "status": "modified",
            "file_comments": [],
            "line_comments": {},
            "content_hash": 123
        }"#;

        let review: FileReview = serde_json::from_str(json).unwrap();
        assert!(review.reviewed_hunks.is_empty());
    }

    #[test]
    fn should_roundtrip_reviewed_hunks() {
        let mut session = test_session();
        let file = test_diff_file("src/main.rs", vec![test_hunk(10, "same")]);
        let path = file.display_path().clone();
        let key = file.hunk_review_key(0).unwrap();

        session.add_diff_file(&file);
        session
            .get_file_mut(&path)
            .unwrap()
            .toggle_hunk_reviewed(key.clone());

        let json = serde_json::to_string(&session).unwrap();
        let loaded: ReviewSession = serde_json::from_str(&json).unwrap();
        assert!(loaded.is_hunk_reviewed(&path, &key));
    }

    #[test]
    fn should_preserve_reviewed_hunk_when_only_line_numbers_shift() {
        let mut session = test_session();
        let original = test_diff_file("src/main.rs", vec![test_hunk(10, "same")]);
        let path = original.display_path().clone();
        let key = original.hunk_review_key(0).unwrap();

        session.add_diff_file(&original);
        session
            .get_file_mut(&path)
            .unwrap()
            .toggle_hunk_reviewed(key.clone());

        let shifted = test_diff_file("src/main.rs", vec![test_hunk(30, "same")]);
        let shifted_key = shifted.hunk_review_key(0).unwrap();
        session.add_diff_file(&shifted);

        assert_eq!(key, shifted_key);
        assert!(session.is_hunk_reviewed(&path, &shifted_key));
    }

    #[test]
    fn should_use_line_aware_keys_for_repeated_identical_hunks() {
        let mut session = test_session();
        let original = test_diff_file(
            "src/main.rs",
            vec![test_hunk(10, "same"), test_hunk(20, "same")],
        );
        let path = original.display_path().clone();
        let first_key = original.hunk_review_key(0).unwrap();
        let second_key = original.hunk_review_key(1).unwrap();

        session.add_diff_file(&original);
        session
            .get_file_mut(&path)
            .unwrap()
            .toggle_hunk_reviewed(first_key.clone());

        let shifted = test_diff_file(
            "src/main.rs",
            vec![test_hunk(30, "same"), test_hunk(40, "same")],
        );
        session.add_diff_file(&shifted);

        assert_ne!(first_key, second_key);
        assert_ne!(first_key, shifted.hunk_review_key(0).unwrap());
        assert_ne!(second_key, shifted.hunk_review_key(1).unwrap());
        assert!(!session.is_hunk_reviewed(&path, &first_key));
        assert!(!session.is_hunk_reviewed(&path, &second_key));
    }

    #[test]
    fn should_not_move_reviewed_status_between_identical_hunks() {
        let mut session = test_session();
        let original = test_diff_file(
            "src/main.rs",
            vec![
                test_hunk(10, "same"),
                test_hunk(20, "same"),
                test_hunk(30, "same"),
            ],
        );
        let path = original.display_path().clone();
        let first_key = original.hunk_review_key(0).unwrap();
        let second_key = original.hunk_review_key(1).unwrap();
        let third_key = original.hunk_review_key(2).unwrap();

        session.add_diff_file(&original);
        let review = session.get_file_mut(&path).unwrap();
        review.toggle_hunk_reviewed(first_key.clone());
        review.toggle_hunk_reviewed(second_key.clone());

        let updated = test_diff_file(
            "src/main.rs",
            vec![
                test_hunk(10, "same"),
                test_hunk(20, "changed"),
                test_hunk(30, "same"),
            ],
        );
        let updated_first_key = updated.hunk_review_key(0).unwrap();
        let updated_third_key = updated.hunk_review_key(2).unwrap();
        session.add_diff_file(&updated);

        assert_eq!(first_key, updated_first_key);
        assert_eq!(third_key, updated_third_key);
        assert!(session.is_hunk_reviewed(&path, &updated_first_key));
        assert!(!session.is_hunk_reviewed(&path, &updated.hunk_review_key(1).unwrap()));
        assert!(!session.is_hunk_reviewed(&path, &updated_third_key));
    }

    #[test]
    fn should_prune_reviewed_hunks_that_no_longer_exist() {
        let mut session = test_session();
        let original = test_diff_file(
            "src/main.rs",
            vec![test_hunk(10, "kept"), test_hunk(20, "removed")],
        );
        let path = original.display_path().clone();
        let kept_key = original.hunk_review_key(0).unwrap();
        let removed_key = original.hunk_review_key(1).unwrap();

        session.add_diff_file(&original);
        let review = session.get_file_mut(&path).unwrap();
        review.toggle_hunk_reviewed(kept_key.clone());
        review.toggle_hunk_reviewed(removed_key.clone());

        let updated = test_diff_file(
            "src/main.rs",
            vec![test_hunk(10, "kept"), test_hunk(30, "new")],
        );
        session.add_diff_file(&updated);

        assert!(session.is_hunk_reviewed(&path, &kept_key));
        assert!(!session.is_hunk_reviewed(&path, &removed_key));
    }

    #[test]
    fn should_preserve_reviewed_hunks_for_transient_diff_views() {
        let mut session = test_session();
        let full = test_diff_file(
            "src/main.rs",
            vec![test_hunk(10, "first"), test_hunk(20, "second")],
        );
        let path = full.display_path().clone();
        let first_key = full.hunk_review_key(0).unwrap();
        let second_key = full.hunk_review_key(1).unwrap();

        session.add_diff_file(&full);
        let review = session.get_file_mut(&path).unwrap();
        review.toggle_hunk_reviewed(first_key.clone());
        review.toggle_hunk_reviewed(second_key.clone());

        let subset = test_diff_file("src/main.rs", vec![test_hunk(10, "first")]);
        session.add_diff_file_preserving_hunks(&subset);

        assert!(session.is_hunk_reviewed(&path, &first_key));
        assert!(session.is_hunk_reviewed(&path, &second_key));
    }

    mod grouping_feedback {
        use super::*;

        #[test]
        fn should_toggle_a_file_mark_on_then_off() {
            let mut session = test_session();
            let path = PathBuf::from("src/lib.rs");
            session.add_file(path.clone(), FileStatus::Modified, SOME_HASH);

            assert!(!session.is_file_marked(&path));
            assert!(
                session.toggle_file_mark(&path),
                "the first toggle marks the file"
            );
            assert!(session.is_file_marked(&path));
            assert!(
                !session.toggle_file_mark(&path),
                "the second toggle clears it"
            );
            assert!(!session.is_file_marked(&path));
        }

        #[test]
        fn should_leave_an_unknown_path_unmarked_when_toggled() {
            let mut session = test_session();
            let unknown = PathBuf::from("nowhere.rs");

            let result = session.toggle_file_mark(&unknown);

            assert!(
                !result,
                "a path with no FileReview has nothing to carry the mark"
            );
            assert!(!session.is_file_marked(&unknown));
        }

        #[test]
        fn should_toggle_a_group_mark_on_then_off() {
            let mut session = test_session();

            assert!(!session.is_group_marked("group-1"));
            assert!(
                session.toggle_group_mark("group-1"),
                "the first toggle marks the group"
            );
            assert!(session.is_group_marked("group-1"));
            assert!(
                !session.toggle_group_mark("group-1"),
                "the second toggle clears it"
            );
            assert!(!session.is_group_marked("group-1"));
        }

        #[test]
        fn should_clear_every_group_mark_while_leaving_file_marks_alone() {
            let mut session = test_session();
            let path = PathBuf::from("src/lib.rs");
            session.add_file(path.clone(), FileStatus::Modified, SOME_HASH);
            session.toggle_file_mark(&path);
            session.toggle_group_mark("group-1");
            session.toggle_group_mark("group-2");

            session.clear_group_marks();

            assert!(
                session.marked_groups.is_empty(),
                "a landing mints fresh group ids, so every group mark is dropped"
            );
            assert!(
                session.is_file_marked(&path),
                "a file mark is path-keyed and survives a landing"
            );
        }

        #[test]
        fn should_list_marked_files_sorted() {
            let mut session = test_session();
            for path in ["z.rs", "a.rs", "m.rs"] {
                session.add_file(PathBuf::from(path), FileStatus::Modified, SOME_HASH);
                session.toggle_file_mark(&PathBuf::from(path));
            }

            assert_eq!(
                session.marked_files(),
                vec![Path::new("a.rs"), Path::new("m.rs"), Path::new("z.rs")],
                "the read seam is sorted so a caller gets a deterministic order"
            );
        }

        #[test]
        fn should_list_marked_group_ids_sorted() {
            let mut session = test_session();
            session.toggle_group_mark("zeta");
            session.toggle_group_mark("alpha");

            assert_eq!(session.marked_group_ids(), vec!["alpha", "zeta"]);
        }

        #[test]
        fn should_count_landings_starting_from_zero() {
            let mut session = test_session();
            assert_eq!(session.landing_count, 0, "a fresh session has never landed");

            session.record_landing();
            assert_eq!(session.landing_count, 1);

            session.record_landing();
            assert_eq!(session.landing_count, 2);
        }

        #[test]
        fn should_round_trip_grouping_feedback_fields() {
            let mut session = test_session();
            let path = PathBuf::from("src/lib.rs");
            session.add_file(path.clone(), FileStatus::Modified, SOME_HASH);
            session.toggle_file_mark(&path);
            session.toggle_group_mark("group-1");
            session.record_landing();

            let json = serde_json::to_string(&session).unwrap();
            let restored: ReviewSession = serde_json::from_str(&json).unwrap();

            assert!(restored.is_file_marked(&path));
            assert!(restored.is_group_marked("group-1"));
            assert_eq!(restored.landing_count, 1);
        }

        /// Pre-`gd-26r.41` session JSON, lacking `marked`, `marked_groups` and
        /// `landing_count` entirely. New fields must rehydrate to their
        /// defaults rather than fail to parse.
        const LEGACY_SESSION_JSON_WITHOUT_MARKS: &str = r##"{
            "id": "abc-uuid",
            "version": "1.3",
            "repo_path": "/tmp/test-repo",
            "branch_name": "main",
            "base_commit": "deadbeef",
            "diff_source": "working_tree",
            "created_at": "2026-05-01T12:00:00Z",
            "updated_at": "2026-05-01T12:00:00Z",
            "review_comments": [],
            "files": {
                "src/lib.rs": {
                    "path": "src/lib.rs",
                    "reviewed": false,
                    "status": "modified",
                    "file_comments": [],
                    "line_comments": {}
                }
            },
            "session_notes": null
        }"##;

        #[test]
        fn should_default_grouping_feedback_fields_for_legacy_session_json() {
            let session: ReviewSession =
                serde_json::from_str(LEGACY_SESSION_JSON_WITHOUT_MARKS).unwrap();

            assert!(session.marked_groups.is_empty());
            assert_eq!(session.landing_count, 0);
            let file = session.files.get(&PathBuf::from("src/lib.rs")).unwrap();
            assert!(!file.marked, "legacy FileReview JSON has no marked field");
        }
    }

    #[test]
    fn should_reset_reviewed_when_legacy_session_has_no_hash() {
        let mut session = test_session();
        let path = PathBuf::from("legacy.rs");

        // Simulate a legacy session entry without content_hash.
        session.files.insert(
            path.clone(),
            FileReview {
                path: path.clone(),
                reviewed: true,
                status: FileStatus::Modified,
                file_comments: Vec::new(),
                line_comments: HashMap::new(),
                reviewed_hunks: BTreeSet::new(),
                content_hash: None,
                group_id: None,
                marked: false,
            },
        );

        let invalidated = session.add_file(path.clone(), FileStatus::Modified, 999);
        assert!(invalidated);
        assert!(!session.is_file_reviewed(&path));
        assert_eq!(session.files.get(&path).unwrap().content_hash, Some(999));
    }

    #[cfg(unix)]
    #[test]
    fn should_round_trip_non_utf8_file_paths() {
        use std::os::unix::ffi::OsStringExt;
        let bad = PathBuf::from(std::ffi::OsString::from_vec(b"caf\xe9.txt".to_vec()));
        let mut session = test_session();
        session.add_file(bad.clone(), FileStatus::Modified, 1);
        session.add_file(PathBuf::from("src/main.rs"), FileStatus::Modified, 2);

        let json = serde_json::to_string(&session).expect("non-UTF-8 path must serialize");
        let loaded: ReviewSession = serde_json::from_str(&json).unwrap();

        assert!(loaded.files.contains_key(&bad));
        assert_eq!(loaded.files[&bad].path, bad);
        assert!(loaded.files.contains_key(&PathBuf::from("src/main.rs")));
        assert!(json.contains("\"src/main.rs\""));
    }
}
