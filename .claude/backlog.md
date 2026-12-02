# Backlog: known bugs left after a plan

Findings that a plan did not fix before its merge, whose reach is **normal use** or **edge case** (owner, 2026-12-02). Interference-only findings go to their DECISIONS note as known limits instead, and accepted behaviour stays in the note that rules it.

How it is kept:
- At each merge, the controller copies the plan's after-merge items (the `sdd-triage` list and anything left in the plan's `deferred.md` with reach normal use or edge case) here, before the worktree is removed.
- One row per item. Tier and reach follow `.claude/review-rubric.md`. "Where" is the file (and line at the commit named) a fix would start from.
- When an item is fixed, set its status to the fixing commit; drop the row at the next release.

| Added | Plan | Id | Finding | Tier, reach | Where | Status |
|---|---|---|---|---|---|---|
