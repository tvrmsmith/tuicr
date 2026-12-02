# tuicr

**A code review TUI with vim keybindings: review any diff like a GitHub pull request, right from your terminal.**

Your own changes, a teammate's PR, or your coding agent's work: comment on lines, ranges and files,
then post the review to GitHub, GitLab, Gitea, Bitbucket, Azure DevOps or Gerrit, or copy it to the
clipboard for your agent.

[![Crates.io](https://img.shields.io/crates/v/tuicr)](https://crates.io/crates/tuicr)
[![License](https://img.shields.io/crates/l/tuicr)](./LICENSE)
[![Website](https://img.shields.io/badge/website-tuicr.dev-green)](https://tuicr.dev)

![demo](./public/tuicr-demo.gif)

> [!TIP]
> Pronounced "tweaker".

## Why tuicr

- **One continuous diff.** Every changed file scrolls past in one stream, as on a GitHub PR page.
- **Untracked files beside code.** Include local notes or checklists in a Git revision review with `-r` and `--file`.
- **Generated files collapse by default.** Press `Space` to expand them in the diff.
- **PR-style comments.** Comment on a line, a range, a file or the whole review, and suggest code changes.
- **Review tracking.** Mark files or hunks reviewed. The marks persist across sessions.
- **Grouped sidebar.** The file list groups the changeset by concern instead of by directory;
  `--no-grouping` reviews the plain directory tree instead.
- **git, jj and Mercurial.** Uncommitted changes, commit ranges, or a forge PR/MR.
- **Two ways out.** Copy numbered, agent-ready markdown, or push a real inline review to six forges.

## Install

```bash
curl -fsSL tuicr.dev/install.sh | sh
# or
brew install tuicr
# or
sudo pacman -S tuicr
```

<details>
<summary>Other install methods (cargo, mise, nix, Home Manager, binaries, source)</summary>

```bash
cargo install tuicr                 # Cargo
mise use github:agavra/tuicr        # Mise
nix run github:agavra/tuicr         # Nix (temporary; `nix profile install` to keep it)
programs.tuicr.enable = true;       # Home Manager, see docs/CONFIG.md
```

Pre-built binaries: [GitHub Releases](https://github.com/agavra/tuicr/releases). Linux releases
include dynamically linked GNU and static musl variants.

From source: `git clone https://github.com/agavra/tuicr.git && cd tuicr && cargo install --path .`

</details>

`tuicr update` upgrades the active installation. See [docs/CLI.md](docs/CLI.md#updating) for
which install methods it supports.

## 60-second walkthrough

```bash
tuicr -w                    # review uncommitted changes (plain `tuicr` opens a target picker)
tuicr -r main..HEAD         # or a commit range
tuicr pr 125                # or a PR/MR/change on any supported forge
```

1. Scroll with `j` / `k`; jump between files with `{` / `}`.
2. Press `c` on a line, type your comment, and press `Enter` to save it. `v` selects a range first.
3. Press `r` to mark the file reviewed. The sidebar tracks progress.
4. Press `y` to copy the review, then paste it into your coding agent.
   In a PR, run `:submit` instead to post the review on the forge.
5. `:wq` saves and quits (with comments, it first offers to copy the review). Reopen the same target later and your comments and marks are still there.

Press `?` at any time for the full key reference.

## Using it with a coding agent

`y` (or `:clip`) copies a numbered markdown review. After `tuicr -r main..HEAD`, with the
default settings, it looks like this:

```markdown
## Session: acme/app@feature-login/commits/1a2b3c4..9f8e7d6

I reviewed your code and have the following comments. Please address them.

Reviewing commits: 9f8e7d6, 1a2b3c4

## Local tuicr Comments

1. `src/auth.rs` - Consider adding unit tests
2. `src/auth.rs:42` - Magic number should be a named constant
3. `src/auth.rs:50-55` - This block could be refactored
```

Paste it into any coding agent (Claude, Codex, Cursor, etc.). `tuicr --stdout` prints the same
markdown to stdout. The `[export]` config section rewords or drops every line except the numbered
comments, and `comment_types` adds `**[ISSUE]**`-style tags ([docs/CONFIG.md](docs/CONFIG.md)).

- **Agent-launched panes.** The [tuicr skill](skills/tuicr/SKILL.md) lets your agent open tuicr in
  a cmux, Rex, tmux, Zellij, Herdr or Orca split pane, then read your comments when you are done.
- **Scripting saved reviews.** `tuicr review` lists, reads, adds and deletes comments without
  opening the TUI, for example
  `tuicr review add --session <slug> --target-file src/main.rs --line 42 "Handle the empty case"`.
  See [docs/REVIEW_CLI.md](docs/REVIEW_CLI.md). Rust tools can use the
  [library API](docs/LIBRARY.md).
- **Release boundary for polling agents.** Comments reach the session file the moment you confirm
  them, but `:send` (alias `:release`) is what tells a polling agent the batch is ready: it bumps
  the session's `release_count` and stamps each comment with the batch it went out in
  (`released_in`). `:w` stays a plain, idempotent save. Every comment carries the `author` that
  wrote it, and `tuicr review add --reply-to <comment-id>` records an answer to a specific comment,
  so an agent can tell your feedback from its own replies. `review list` proves `active` by the
  recorded pid, points an idle session at the live one with `superseded_by`, and reports a PR
  session's `head_sha`.

## Reviewing pull requests

`tuicr pr` reviews the PR for the current branch, and `tuicr pr <number|owner/repo#N|URL>` any
other one (`tuicr mr` is an alias). `:submit` opens a picker with Comment, Approve, Request changes
and Draft. Inline comments land on their lines; review-level comments become the review summary.

While a pull request is open, tuicr checks its head about once a minute. When someone pushes, it
reloads onto the new head the way `:e` does and names the move (`PR head moved abc1234 → def5678`).
If you are mid-comment or in a dialog, the reload waits until you are back in normal mode, and the
status bar shows it is pending.

| Forge | Tool / auth | Submit notes | Guide |
|---|---|---|---|
| GitHub | [`gh`](https://cli.github.com/) (`gh auth login`) | Draft leaves a pending review | [docs/GITHUB.md](docs/GITHUB.md) |
| GitLab | [`glab`](https://gitlab.com/gitlab-org/cli) | Draft posts draft notes; Request changes needs you as an assigned reviewer | [docs/GITLAB.md](docs/GITLAB.md) |
| Gitea | [`tea`](https://gitea.com/gitea/tea) (`tea logins add`) | Draft leaves a pending review; ranges collapse to their last line | [docs/GITEA.md](docs/GITEA.md) |
| Bitbucket Cloud | `bkt` | Draft posts pending comments; Data Center unsupported | [docs/BITBUCKET.md](docs/BITBUCKET.md) |
| Azure DevOps | `AZURE_DEVOPS_EXT_PAT`, or `az login` | Approve / Request changes cast a vote; no drafts, so Draft posts like Comment; needs a local clone | [docs/AZURE.md](docs/AZURE.md) |
| Gerrit | `GERRIT_USERNAME` / `GERRIT_PASSWORD` | Approve votes Code-Review +2, Request changes -1; Draft keeps Gerrit drafts; needs a local clone | [docs/GERRIT.md](docs/GERRIT.md) |

## Grouped sidebar

The file sidebar groups the changeset by concern instead of by directory: one collapsible
row per group, its files listed beneath it by full relative path. Collapse the groups and a
large review reads as a short overview of what changed. `--no-grouping` reviews the plain
directory tree instead, whose layout the `file_tree` config key controls.

The sidebar header says how the grouping stands: `· refining` while a `:regroup` is running,
`· heuristics only` or `· refine cancelled` when `[grouping].refine` produced nothing, and
`· 9% new · :regroup` once files have been placed into the grouping since the last full pass.
Those files' groups carry a `~` before their name. Let that number reach
`[grouping].regroup_threshold` (75% by default) and tuicr regroups the review itself, from
the heuristics alone — instant, offline, and never a model call.

No group is allowed to swallow the review: a full pass splits an oversized group by
directory, naming the pieces `client-plumbing · api`. The rare group it cannot split
that way — a single flat directory of generated files, say — keeps its files and carries a
`!` before its name, which says the grouping will not help you there.

`?` before a group or file's name is your own mark, not the engine's: press `x` on a
row that looks wrong to flag it as you read, with no need to say where it belongs. It
outranks `~` and `!` in the group row's marker slot, since those are facts tuicr can
re-derive at any time and your mark is the one thing on the row only you know.

The first `:w` or `:send` of a grouped review then asks what you made of the grouping:
a verdict of useful, mixed or useless, any of seven tags, and a note if you have one.
Your marks are shown there rather than re-picked. Enter submits, `Esc` skips, and
either way you are not asked again that session — `:grouping feedback` reopens it if
you change your mind. Quitting never asks. `[grouping].feedback = false` turns off the
prompt and the marks together.

A submitted verdict appends one line of JSON to `grouping-feedback.jsonl` in tuicr's
data directory (`~/Library/Application Support/tuicr` on macOS, `~/.local/share/tuicr`
on Linux), never to a file in the repository you are reviewing. A skip writes nothing.
Nothing reads the file back: it is there for a human working out where the grouping
goes wrong. `docs/GROUPING_FEEDBACK.md` documents what is in a line.

## Essential keys

| Key | Action |
|---|---|
| `j` / `k`, `Ctrl-d` / `Ctrl-u` | Scroll a line / half a page |
| `{` / `}`, `[` / `]` | Previous / next file, hunk |
| `<leader>p` | Jump to a file by path (leader is `;` by default) |
| `c` / `C` | Comment on the line / file |
| `v` / `V` | Visual mode for a range comment (`s` suggests a code change) |
| `r` / `R` | Toggle file / hunk reviewed |
| `x` | Toggle a grouping mark on the group or file under the cursor |
| `/`, `n` / `N` | Search the diff, next / previous match |
| `y` | Copy the review to the clipboard |
| `:submit` | Post the review to the PR's forge |
| `:send` | Release this batch of comments to a polling agent |
| `:grouping feedback` | Rate the grouping (reopens the prompt after a skip) |
| `:w`, `:wq`, `:q` | Save, save and quit, quit |
| `?` | Full help |

Every key and `:` command: [docs/KEYBINDINGS.md](docs/KEYBINDINGS.md).

## Configuration

Path: `~/.config/tuicr/config.toml` on Linux/macOS, `%APPDATA%\tuicr\config.toml` on Windows.

```toml
theme = "catppuccin-mocha"   # 24 bundled themes, or your own
diff_view = "side-by-side"   # or "unified"
editor = "nvim"              # for `e` / `:edit`; overrides $EDITOR
leader = ";"                 # prefix for leader shortcuts

[[comment_types]]            # optional; reviews are untyped by default
id = "issue"
color = "red"
definition = "must fix before merge"
```

All options, the theme list, local themes, Home Manager settings and `.tuicrignore`:
[docs/CONFIG.md](docs/CONFIG.md).

## How it compares

| | tuicr | [hunk](https://github.com/modem-dev/hunk) | [lumen](https://github.com/jnsahaj/lumen) | `gh pr review` | `git diff` |
|---|:---:|:---:|:---:|:---:|:---:|
| TUI diff viewer | ✅ | ✅ | ✅ | ❌ | ❌ |
| Write comments in the TUI | ✅ | ✅ | ✅ | ❌ | ❌ |
| Vim keybindings | ✅ | ❌ | partial¹ | ❌ | ❌ |
| Push inline review to GitHub | ✅ | ❌ | ❌ | partial² | ❌ |
| Push inline review to GitLab, Gitea, Bitbucket, Azure DevOps, Gerrit | ✅ | ❌ | ❌ | ❌ | ❌ |
| Agent-ready markdown export | ✅ | via CLI skill | ❌ | ❌ | ❌ |
| git | ✅ | ✅ | ✅ | ❌ | ✅ |
| jj | ✅ | ✅ | ✅ | ❌ | ❌ |
| Mercurial (hg) | ✅ | ❌ | ❌ | ❌ | ❌ |
| Standalone binary, no runtime needed | ✅ | ✅ | ✅ | ✅ | ✅ |

¹ Lumen has `j`/`k` navigation but no broader vim model (visual mode, `{N}G`, `Ctrl-d`/`Ctrl-u`,
etc.).

² `gh pr review` posts approve/comment/request-changes at the review level only. No inline line
comments.

## Documentation

| Page | Covers |
|---|---|
| [docs/CLI.md](docs/CLI.md) | Commands, flags, environment variables, exit codes, `tuicr update`, VCS backends |
| [docs/KEYBINDINGS.md](docs/KEYBINDINGS.md) | Every key and `:` command, the target selector and the Sessions tab |
| [docs/CONFIG.md](docs/CONFIG.md) | `config.toml` options, themes, comment types, export format, `.tuicrignore` |
| [docs/REVIEW_CLI.md](docs/REVIEW_CLI.md) | `tuicr review` for scripts and agents |
| [docs/LIBRARY.md](docs/LIBRARY.md) | The Rust library API (`ReviewStore`) |
| [docs/GITHUB.md](docs/GITHUB.md), [docs/GITLAB.md](docs/GITLAB.md), [docs/GITEA.md](docs/GITEA.md) | Forge setup, submit behaviour, limitations |
| [docs/BITBUCKET.md](docs/BITBUCKET.md), [docs/AZURE.md](docs/AZURE.md), [docs/GERRIT.md](docs/GERRIT.md) | Forge setup, submit behaviour, limitations |
| [docs/GROUPING_INDEX.md](docs/GROUPING_INDEX.md), [docs/GROUPING_FEEDBACK.md](docs/GROUPING_FEEDBACK.md) | Changeset grouping design docs and the grouping feedback log |
| [skills/tuicr/SKILL.md](skills/tuicr/SKILL.md) | The agent skill and its split-pane wrappers |

## Sponsors

Thanks to the folks below for keeping tuicr development going, it means a lot to have the
work I'm doing here appreciated!

<p>
  <a href="https://www.coderabbit.ai/">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="./public/sponsors/coderabbit-dark.svg">
      <img src="./public/sponsors/coderabbit-light.svg" alt="CodeRabbit" height="40">
    </picture>
  </a>
</p>

## License

MIT licensed. Contribution notes in [CONTRIBUTING.md](CONTRIBUTING.md).
