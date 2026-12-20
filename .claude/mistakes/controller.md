# Mistakes: Session controllers (SDD dispatch, reviews, merges, releases, reports to the owner or another team)

Format and rules: [README.md](README.md). Implementers and reviewers skip this file.

- 2026-12-01 Told the owner guard refusals hit "about half of refined blocks", but the counter counted candidates, not blocks → read what a counter counts (its report or source) before turning it into a ratio (SDD reports to the owner)
- 2026-12-05 Reported a trial's quality as passing from a summary, and the owner chose an option on it; the `*-selection.tsv` verdict file said STOP → read the verdict file a compare writes before reporting its result (bench compare scripts)
- 2026-12-07 Told the NIF session an encode_version arm was 3.4.0 from memory; `crates/engine/src/manifest.rs` said 3.2.0 → open the source file before stating a version, SHA or arm in a message to another session (cross-session messages)
- 2026-12-07 Removing an implementer's force-added gitignored report with `git rm --cached` on its folder also untracked `.claude/scratch/.gitkeep`, which main tracks → name the single file in `git rm --cached`, and read `git ls-files <folder>` on main first (git rm --cached)
- 2026-12-07 A dispatch named a wrong path for the VM claim script, typed from memory → copy script and file paths into a dispatch from a listing or a memory file, never retype them (SDD dispatch prompts)
- 2026-12-08 A 30-minute wait loop on a Codex review timed out while the job ran 34 minutes → wait on a queue job's `.done` with `~/.claude/scripts/wait-done.ps1 -Done <job>.done -TimeoutMin 45` from a background shell, and re-arm on timeout (Codex queue waits)
- 2026-12-14 Removed a plan worktree before copying its gitignored `.superpowers/sdd/<plan>` workspace out, so the ledger, reports and reviews were lost → copy the workspace to `converter\.superpowers\sdd\` before `git worktree remove` (controller, end of plan)
- 2026-12-20 An implementer's `git revert` commit had no Assisted-by trailer and prepush-scan failed on unpushed main → tell implementers to amend a revert with the trailer (`git revert --no-edit` then `git commit --amend -F <file>`) (prepush-scan.ps1)
- 2026-12-20 Removed a worktree before copying its .superpowers/sdd workspace, so the implementer report was lost → copy first, check the copy exists, then `git worktree remove` (never chain remove before cp) (refactor batch A)
- 2026-12-20 Pushed main after prepush-scan printed FAIL because the push followed a `;`, not `&&` (the failures were made-up user-folder paths in test strings) → run the scan alone, read its last line, then push in a separate command (prepush-scan.ps1)
