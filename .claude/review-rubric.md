# Review finding rubric

One scale for every review finding: the task reviewer, `sdd-adversary` and `sdd-triage` all grade against this file. Each finding gets a **verdict**, a **tier**, a **reach** tag and whether it is **proven**.

## Verdict (adversary)
- **Stands:** the claim is true as written; the trace holds at every step.
- **Downgraded:** the claim is true but smaller than stated: a lower tier, a narrower reach, or a guard that limits it. Say which.
- **Disproved:** the claim is false: a guard prevents it, the code does not do what the claim says, or the trace breaks at a step. Cite the file:line that breaks it.

## Tier
- **Critical:** a user's file is overwritten or deleted, encoded output is wrong, or the user's own work is lost (a recovery text, a saved edit). Examples:
  - a setter wrote the whole in-memory map, so stale entries overwrote another window's records;
  - a crash between a rename and an index update left a crash recovery that was never offered again.
- **Important:** wrong behaviour the user sees, without data loss in normal use; or data loss that needs an accident to happen. Examples:
  - a dangling link at `sdc.toml` made the Overwrite dialog loop;
  - a failed `gui.toml` save, then a retry, wrote a stale value over a hand edit.
- **Minor:** a test that would not catch a plausible wrong implementation, a wrong message, a doc slip, an untested path with correct code. Examples:
  - a fixture checked that bytes survive but not that the backup is offered again;
  - duplicate keys in a pin file collapsed before validation.

## Reach
- **normal use:** the documented workflow does it: open, edit, save, export, re-export, restart. For developer tools: running the tool the documented way.
- **edge case:** a normal person can hit it without meaning to: a crash or power cut mid-save, a full disk, an antivirus or sync tool (OneDrive, Dropbox) holding a file, the same file edited in another editor while Tessalith runs, two Tessalith windows on one project, a hand-edited config, a reused output folder.
- **interference (won't fix):** needs another program or person acting on purpose: a link swapped in inside the check-to-use window, a planted file with the exact recorded bytes, tampering that restores size and mtime, a race a person cannot time by hand. These become known-limit lines in the docs, never a fix.

## Proven
A finding is **proven** when either holds:
- a test fails on the reviewed code and passes on a fix; or
- a step-by-step trace names file:line for each step, and the adversary checked every step and could not break any.

A claim with neither is **unproven**, whatever its tier.

## What blocks
- A task gets at most **2 review rounds**.
- Rounds 1 and 2: fix Stands/Downgraded findings at Critical or Important tier with reach normal use or edge case.
- After round 2: only a **proven Critical** with reach normal use or edge case blocks the task. Everything else goes to the plan's `deferred.md` (one line each: review, id, claim, tier, reach).
- Interference findings never block; they become known-limit lines for the docs task.
- `sdd-triage` decides, before the final branch review, which deferred findings are fixed before the merge.
