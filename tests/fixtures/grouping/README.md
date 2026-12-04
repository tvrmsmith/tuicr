# Grouping fixtures

Test input for the grouping engine: a real changeset, plus the grouping it is
expected to produce, plus how closeness to that grouping is scored.

Guidelines the expected groupings follow: `docs/GROUPING.md`.

## Status: calibration-grade, not a gold standard

This fixture is **provisional**. Its first expected grouping (kept as
`orca-971b16754.v1.groups`) was derived from filename tokens and reviewed by a
human who does not know the source codebase well, so it rewarded groupings
that matched filename tokens: the heuristics scored 0.394 against it, and its
largest group was a 38-file residual.

The current key (Dec 2026) was reworked from the commit itself: its message,
the names of the tests it adds and its changed hunks. It has 15 groups and
shares about half its pairs with the first key (F1 0.497). It was drafted by a
Claude model and approved by the fork's owner, so it may still lean toward how
Claude groups files. It is not authored ground truth by someone who knows orca.

That matters for how scores are read. Use it to catch gross regressions and to
compare passes against each other, not to declare a pass good. Scores in
`docs/GROUPING_PASSES.md` from before the rework are against the first key.

Real ground truth is meant to arrive later, harvested from corrections a human
makes during actual reviews of repos they know. See the follow-up ticket.

## Contents

| file | what |
| --- | --- |
| `orca-971b16754.files` | the changeset: `<status>\t<path>`, one line per file |
| `orca-971b16754.groups` | expected grouping: `[group]` headers, indented paths |
| `orca-971b16754.v1.groups` | the first, filename-derived key; the sidebar row-cost tests still use it |
| `refine/orca-971b16754/` | recorded agent-CLI runs of the model refine pass |
| `orca-f1d85450.files`, `.groups` | the second public fixture: a feature split by concern |
| `refine/orca-f1d85450/` | recorded refine runs on it |
| `fire-check-synthetic.files` | invented changeset, unscored: makes the rarely-firing passes fire |

### The recorded refine runs

`refine/<fixture>/<shape>-<model>-<nn>.json` is the agent CLI's own
`--output-format json` envelope from one run of the refine pass (`gd-26r.11`):
the answer, the token counts, the cost and the wall clock, exactly as the CLI
reported them.

They are committed as *evidence*. The pass itself is nondeterministic and costs
money, so no test calls it; `refine_report` replays these envelopes and scores
them with the same harness that scores the heuristics, which means every
fixture-1 number in the refine section of `docs/GROUPING_PASSES.md` can be
re-derived offline with no API key. Fixture 2's numbers need its runs, which
live beside it and are not published. Re-record with `scripts/grouping-refine-runs.sh`.

Runs against fixture 2 carry its private paths in both prompt and answer, so
they live beside it under `$TUICR_GROUPING_FIXTURES/refine/` and are not here.

### The second fixture lives outside this repo

Fixture 2 (`meridian-6c22fda02`, 158 files) and the fire-check changeset
(`meridian-097e2defa-10cc878df`, 148 files) come from a private work monorepo
whose file paths cannot be published, so they are **not** checked in. The
harness loads them at runtime from `$TUICR_GROUPING_FIXTURES`, defaulting to
`~/.local/share/tuicr-fixtures`. Tests that need them are marked `#[ignore]`, so
a run without the directory lists them as ignored rather than passing green
having asserted nothing; run them with `--ignored` once the directory is there.

Same two-file layout: `<name>.files` and `<name>.groups`. The fire-check
changeset has no `.groups` — it exists only to make the mechanical and config-CI
passes meet a lockfile, a CI file and a rename, and is never scored.

Fixture 2's group *names* are as private as its paths — they are fragments of
those paths — so the per-group result tables live beside it too, in
`meridian-6c22fda02.notes.md`. `docs/GROUPING_PASSES.md` keeps every fixture-2
number that carries no private identifier and points at that file for the rest.

`fire-check-synthetic.files` is a checked-in stand-in for that fire check:
twelve invented paths, no repository behind them, no hand grouping. It is here
so those passes are exercised on a machine — CI included — that has no private
fixture, since neither calibration fixture carries a lockfile or a `.github/`
path.

Findings from both fixtures: `docs/GROUPING_PASSES.md`.

### Provenance

- Source: `stablyai/orca`, commit `971b16754`
- Title: `fix(github): load PR diffs for Enterprise remotes (#8932)`
- 161 files, 9932 insertions, 1957 deletions
- Regenerate the input (requires access to that repo):
  ```
  git show --name-status --format= 971b16754 | sort -k2 | awk '{printf "%s\t%s\n",$1,$2}'
  ```

### The second public fixture

`orca-f1d85450` is a feature rather than a mechanical sweep, so its concerns do
not show in file names: most of its 74 files share the `agent-session` and
`structured` vocabulary.

- Source: `stablyai/orca`, commit `f1d8545024b92175c76dbcfbe7c25ce373b18a87`
- Title: `feat(chat): support structured /clear and /compact commands (#19164)`
- Key (Dec 2026): 9 groups in reading order, drafted by a Claude model from
  the commit message, test names and hunks, the same way as the reworked first
  key. Unrelated test cleanups (a dropped `lastActivityAt`, a reformatted e2e
  spec) are a group of their own, last.
- The heuristics score 0.253 against it and lose to the parent-directory
  baseline (0.573), which is why it is here. Orca lays a feature out by layer,
  so on this commit directories carry much of the concern structure.

### Paths only, no content

The fixture records file paths, change status and nothing else. The source
repository is private, so diff bodies cannot be checked in here.

The consequence is a real limit, not a formality: **any heuristic that reads
diff content — and any model pass that reads hunks — cannot be scored against
this fixture.** Only path shape, filename tokens, change kind, and rename
pairing are testable. A grouping approach that needs content needs a different
fixture.

## Scoring

Two groupings of the same file set are compared by **pairwise co-membership**.
For every unordered pair of files, each grouping either puts them together or
does not:

- true positive — both groupings co-group the pair
- false positive — the computed grouping co-groups a pair the expected one splits
- false negative — the expected grouping co-groups a pair the computed one splits

Then precision, recall and their harmonic mean, F1. Group *names* are ignored,
so a pass that finds the right partition under different names scores full
marks; only the partition is judged.

Pairwise F1 was chosen because it degrades in the two directions that actually
matter and tells them apart: over-merging shows up as low precision,
over-splitting as low recall. A metric that collapsed both into one number
would hide which mistake a pass is making.

### Report the baselines alongside the score

A pairwise F1 in isolation is easy to misread, because degenerate partitions
can score deceptively well on a changeset with one dominant concern. Always
report, on the same fixture:

- **all-one-group** — every file in a single group. Recall 1.0, precision poor.
- **one-file-per-group** — no pair co-grouped. Precision undefined, recall 0.
- **top-level directory** and **parent directory** — the cheap heuristics any
  real pass must beat to justify itself.

A pass that does not clearly beat all four is not doing useful work, whatever
its absolute F1. Parent-directory is the one that bites: it is weak on a
TypeScript app, where directories are layers, and strong on a monorepo where
the tree *is* the concern tree — it is the strongest baseline on fixture 2 by a
wide margin (0.312, against 0.155 for top-level directory), and it beat the
heuristic passes outright until `gd-26r.21` fixed the defects behind that.

### Order is out of scope here

Group *order* is not scored. Pairwise co-membership compares partitions, and a
partition has no order, so nothing in this fixture or in the scorer grades the
sequence a reviewer is asked to read the groups in.

The two arms are not symmetrical about it either. The model refine pass returns
a proposed reading order and `Refined.order` keeps it; the heuristic arm carries
no order at all — `Grouping` holds a bag of assignments, `Partition.groups` is a
name-keyed `BTreeMap`, and the report prints groups by size. So
`docs/GROUPING.md` rules 2, 3 and 8 — groups sort by intent-centrality, drive-by
changes ordered last, mechanical and generated changes ordered last — are
unscored on both arms and unattempted on the heuristic one.

This is a known gap tracked as `gd-26r.22`, not an oversight. Closing it means
giving the heuristics an order, adding an order metric, and adding ordered
expectations to both fixtures' `.groups` files — a separate piece of work from
the partition scoring this fixture exists for.

### Report the shape too

Alongside the score, report group count and largest-group share. They catch the
failure a single number hides: a partition can score respectably while putting
most of the changeset in one bucket, which is the problem grouping exists to
solve. On the first fixture the expected grouping is 15 groups with a largest
share of 21%; on the second, 9 groups and 18%.
