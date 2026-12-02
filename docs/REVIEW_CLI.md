# Review Session CLI

`tuicr review` exposes persisted review sessions without opening the TUI. It is
intended for scripts and coding agents that need to inspect or update tuicr's
saved review state.

Interactive TUI sessions create a persisted session file as soon as a review
target becomes active, so agents can resolve the announced slug immediately.
A TUI still sitting on the review target selector has no target yet, so it
registers nothing and announces no `tuicr-session:` slug — otherwise every
launch would publish an empty attach target that never receives a comment. If
the auto-created file still has no comments and no reviewed files when the TUI
exits, tuicr removes it.

While a TUI is open, tuicr records the active session in
`active_sessions.json` beside the storage manifest with the process id, slug,
session path, and last-seen timestamp. `tuicr review list` also includes an
`active` boolean so agents can select the live session without guessing from
timestamps. `active` is proven by the recorded pid, not by the entry existing,
so a TUI that was killed stops looking attachable.

Sessions are never swept, so `list` accumulates finished reviews. A local
session that is idle while a live TUI reviews the same checkout carries
`superseded_by` pointing at that live session's slug — poll the successor, not
the corpse. It is derived per listing, so closing the newer TUI un-supersedes
the older session on the next call.

Session arguments accept any of:

- a local slug from `tuicr review list`
- a PR slug, e.g. `gh:slatedb/slatedb/pr/1745` (PR slugs resolve without `--repo`)
- an absolute or relative path to a session JSON file (anything ending in
  `.json` or that exists on disk is treated as a direct path)

## Commands

```bash
tuicr review list --repo .                            # checkout + its repo's PR sessions
tuicr review list --repo slatedb/slatedb              # all sessions for a forge repo
tuicr review list --all                               # every session across all repos
tuicr review comments --session agavra/tuicr@main/worktree
tuicr review comments --session gh:slatedb/slatedb/pr/1745
```

All `tuicr review` commands emit JSON by default. Timestamps are RFC3339 strings
so callers can parse them without locale-specific handling.

## The `--repo` selector

`--repo` is a repo selector, not just a path. It accepts:

- a checkout path (default `.`) — matches that checkout's local sessions and,
  via its `origin` remote, any PR sessions for the same repo
- a forge coordinate: `owner/repo`, `host/owner/repo`, `forge:host/owner/repo`,
  or a repo / PR URL — matches local and PR sessions by `owner/repo`

This is how PR sessions become discoverable. PR review sessions are keyed by
forge coordinates rather than a local checkout, so naming the repo — either by
standing in its checkout or passing `--repo slatedb/slatedb` — surfaces them.
`list` emits a usable slug for each; pass a PR slug to `--session` to read or
annotate it (no `--repo` needed, since PR slugs are self-contained).

A PR slug names the forge's default host (`gh:` is github.com) implicitly. A PR
session on any other host (a GitHub Enterprise server, a self-hosted GitLab,
and always Gerrit) is listed and resolved with an `@<host>` suffix, e.g.
`gh:owner/repo/pr/42@ghe.example.com`; a hostless slug never reaches it.

```bash
# from anywhere:
tuicr review list --repo slatedb/slatedb
#   -> [ ..., { "slug": "gh:slatedb/slatedb/pr/1745", "kind": "pr", ... } ]
tuicr review comments --session gh:slatedb/slatedb/pr/1745
```

Azure DevOps repos live under `organization/project/repository`, so their
`owner` is `org/project` and a bare `owner/repo` selector cannot name them. Use
a URL form, which is recognized by host:

```bash
tuicr review list --repo dev.azure.com/myorg/myproject/_git/myrepo
tuicr review list --repo git@ssh.dev.azure.com:v3/myorg/myproject/myrepo
#   -> [ ..., { "slug": "az:myorg/myproject/myrepo/pr/123", "kind": "pr", ... } ]
```

GitLab groups nest the same way, so a repo under `group/subgroup` has
`group/subgroup` as its owner:

```bash
tuicr review list --repo https://gitlab.com/org/team/svc
tuicr review list --repo git@gitlab.com:org/team/svc.git
#   -> [ ..., { "slug": "gl:org/team/svc/pr/123", "kind": "pr", ... } ]
```

The `forge:<host>/<owner>/<repo>` form is the path tuicr stores for PR sessions
and keeps every owner segment, so `forge:dev.azure.com/myorg/myproject/myrepo`
and `forge:gerrit.example.org/a/tools` (owner `a`) select exactly that repo.
A path whose repo segment is empty (`forge:host/owner/.git`) is not a valid
selector.

`--repo` for `add` / `comments` is only consulted when resolving a *local*
slug; PR slugs and JSON paths ignore it.

## Add Comments

Use flags for quick manual comments:

```bash
tuicr review add --session agavra/tuicr@main/worktree \
  --target-file src/main.rs \
  --line 42 \
  --side new \
  --type issue \
  "Handle the empty case here."
```

Target flags:

- omit `--target-file` for a review-level comment
- pass `--target-file <path>` for a file-level comment
- add `--line <n>` for a line comment
- add `--end-line <n>` for a range comment
- use `--side old|new` for inline comments
- use `--username <name>` to identify the comment author; otherwise tuicr uses
  the configured `username` or `"user"`

`--username <name>` stamps the author on the new comment, falling back to the
config `username` and then to `user`. Agents should always pass it, so their
comments are distinguishable from the human's on the way back out.

## Reply to a Comment

`--reply-to <comment-id>` records that a comment answers another one. Ids come
from `tuicr review comments`. The reply is anchored at its parent's file, line,
and side, so the target flags are rejected alongside `--reply-to`:

```bash
tuicr review add --session agavra/tuicr@main/worktree \
  --reply-to 79c9b3e1-0a7a-4efe-9d43-f7085d7c1a82 \
  --username claude-agent \
  "Fixed: extracted TOKEN_EXPIRY_SECONDS."
```

The link is what makes an agent's addressed-set reliable. Co-anchoring alone is
ambiguous: two comments on one line cannot be told apart by position, and a
reply at the same line looks like fresh feedback on the next poll.

Replies are a local convention. They are stored as ordinary comments with an
`in_reply_to` link, are not a lifecycle state (every local comment stays
`local_draft`), and post to a forge as plain comments at the parent's anchor.

## Delete and clear comments

Delete one comment by id:

```bash
tuicr review delete --session agavra/tuicr@main/worktree --comment-id <id>
```

The id is the `id` field reported by `tuicr review comments`. Deleting a
comment that does not exist is an error. Only local drafts can be deleted: a
comment already pushed to the forge is refused with `Comment already pushed to
<forge> — read only in tuicr`.

Clear every comment in a session:

```bash
tuicr review clearc --session agavra/tuicr@main/worktree
```

`clearc` keeps review marks. `clear` also resets them:

```bash
tuicr review clear --session agavra/tuicr@main/worktree
```

All three commands remove the session itself once nothing is left — no
comments and no review marks — the same cleanup the TUI performs on exit.
A session open in a running tuicr is kept, so an agent can empty it and keep
adding to it while the TUI watches. If the TUI created that session it removes
it on exit when still empty; otherwise the empty session stays behind, hidden
on the Sessions tab (`a` shows it, `dd` deletes it).

## JSON Input

For machine input, pass a JSON payload with `--input`. The value can be literal
JSON, `@path/to/payload.json`, or `-` to read stdin.

```bash
tuicr review add --session agavra/tuicr@main/worktree --input - <<'JSON'
{
  "type": "issue",
  "content": "Handle the empty case here.",
  "file": "src/main.rs",
  "line": 42,
  "side": "new"
}
JSON
```

Flat JSON fields:

- `content`: required comment text
- `type` or `comment_type`: comment classification, defaults to `none` (untyped, no `[TYPE]` tag)
- `file`: file path; omit for a review-level comment
- `line`: line number for a line comment
- `start_line` and `end_line`: range bounds
- `side`: `old` or `new`, defaults to `new`
- `username` or `author`: comment author; uses the same fallback as
  `--username`
- `reply_to` (alias `in_reply_to`): id of the comment being answered; cannot be
  combined with any target field

Nested targets are also accepted:

```json
{
  "comment_type": "suggestion",
  "content": "This range can be simplified.",
  "target": {
    "type": "line_range",
    "file": "src/main.rs",
    "start_line": 10,
    "end_line": 14,
    "side": "old"
  }
}
```

Target types:

- `review`
- `file`
- `line`
- `line_range` or `range`

Inside `target`, `kind` is accepted as an alias for `type`, and `-` is read as `_`, so
`"kind": "line-range"` works. When `type` is omitted it is inferred from the
fields present: no `file` means `review`, `file` alone means `file`, a `line` or
`start_line` means `line`, and an added `end_line` means `line_range`.

## Output

`list` returns a JSON array:

```json
[
  {
    "slug": "agavra/tuicr@main/worktree",
    "kind": "local",
    "head_sha": null,
    "path": "/Users/alice/Library/Application Support/tuicr/reviews/sessions/9f6c1b3e09a54e2a.json",
    "updated_at": "2026-05-22T17:20:00.123456+00:00",
    "comment_count": 1,
    "reviewed_count": 0,
    "file_count": 3,
    "anchor": "main",
    "active": true,
    "release_count": 2,
    "released_at": "2026-05-22T17:21:00Z",
    "unreleased_count": 0,
    "superseded_by": null
  }
]
```

With `--all`, PR sessions appear alongside local ones with `"kind": "pr"` and a
PR slug:

```json
[
  {
    "slug": "gh:slatedb/slatedb/pr/1745",
    "kind": "pr",
    "head_sha": "43e3566924690c06a45b2177b4dd2df59a0f09c6",
    "path": "/Users/alice/Library/Application Support/tuicr/reviews/sessions/172e168db0d525e5.json",
    "updated_at": "2026-05-22T17:20:00.123456+00:00",
    "comment_count": 0,
    "reviewed_count": 0,
    "file_count": 12,
    "anchor": "pr/1745",
    "active": false,
    "release_count": 0,
    "released_at": null,
    "unreleased_count": 0,
    "superseded_by": null
  }
]
```

`head_sha` is the PR head commit a `pr` session reviews, the revision the TUI
shows; it is `null` for every other kind. Each PR head gets its own session, so
`head_sha` never moves within one session. When the PR head moves, the TUI
reloads onto it and the listing reports the new head's session, with
`release_count` starting again from 0. A `:send` therefore covers exactly the
`head_sha` listed beside its `release_count`. Draft comments the TUI carries
onto the new head arrive with `released_in` cleared, so they count as
unreleased there and the first `:send` on the new head publishes them again
under its own batch numbering.

`comments` returns a JSON array:

```json
[
  {
    "id": "79c9b3e1-0a7a-4efe-9d43-f7085d7c1a82",
    "location": "src/main.rs:42",
    "path": "src/main.rs",
    "start_line": 42,
    "end_line": 42,
    "side": "new",
    "author": "user",
    "in_reply_to": null,
    "comment_type": "issue",
    "author": "alice",
    "lifecycle_state": "local_draft",
    "created_at": "2026-05-22T17:20:00.123456+00:00",
    "released_in": 1,
    "content": "Handle the empty case here."
  }
]
```

`add` returns the new comment as a single object with the same fields as one
`comments` entry (not an array).

`delete` returns the id it removed:

```json
{
  "deleted": "79c9b3e1-0a7a-4efe-9d43-f7085d7c1a82"
}
```

`clearc` and `clear` return how many comments they removed and how many files
lost review marks (`unreviewed` is always `0` for `clearc`):

```json
{
  "cleared": 3,
  "unreviewed": 1
}
```

Timestamps are RFC 3339 in UTC with a `+00:00` offset and, when nonzero,
sub-second digits.

`author` is the name the comment was written under: `user` for the human by
default, whatever `--username` was passed for an agent. `in_reply_to` is the id
of the comment this one answers, or `null` for a top-level comment.

## The Release Boundary

Comments land in the session file the instant they are confirmed in the TUI, so
delivery is already immediate. What a polling agent cannot see from the file is
*punctuation*: whether the human is mid-thought or done with this batch.
`updated_at` moves on every comment and on every `:w` (which is idempotent),
so it cannot answer that.

`:send` in the TUI (alias `:release`) is the boundary. It bumps a monotonic
`release_count`, stamps every unreleased comment with the new batch number, and
saves. `:w` is unchanged and never releases.

- `list.release_count` — how many batches the human has sent. Monotonic; poll it
  and act when it moves.
- `list.released_at` — when the last `:send` happened, or `null` if never.
- `list.unreleased_count` — comments written but not yet sent.
- `comments[].released_in` — the batch a comment went out in, or `null` while
  unreleased.

`:send` bumps the counter even when nothing is unreleased: "I am done, no
further notes" is a message the human needs to be able to send after answering
an agent's replies. Editing a released comment clears its `released_in`, so the
next `:send` republishes it under a new batch — a poller that read the old
wording would otherwise never learn it changed.

`comments` does not filter on release state; it returns everything with
`released_in` attached, so the release filter composes with the `author` and
`in_reply_to` join below rather than replacing it. To read only what the human
has sent:

```bash
tuicr review comments --session agavra/tuicr@main/worktree \
  | jq 'map(select(.released_in))'
```

## Filtering by Author

The CLI does not filter: `comments` always returns the whole session and
callers filter client-side. The query an agent actually wants is not "not mine"
but "human comments I have not answered yet", which is a join over both fields:

```bash
tuicr review comments --session agavra/tuicr@main/worktree | jq '
  (map(select(.in_reply_to)) | map(.in_reply_to)) as $answered
  | map(select(.author == "user" and (.id | IN($answered[]) | not)))'
```

Substitute the human's configured `username` for `"user"` if they set one.
