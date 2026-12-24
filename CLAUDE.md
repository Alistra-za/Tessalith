# Tessalith: notes for coding agents

Tessalith converts source images into DDS textures for Skyrim SE/AE. It has a GUI (`tessalith.exe`) and a CLI (`sdc.exe`). Both share one engine and one per-project `sdc.toml`, so they write the same bytes. Read README.md for what it does and CONTRIBUTING.md for the basics. This file covers what an agent tends to get wrong.

## Crates
| Package | Path | What it is |
|---|---|---|
| `engine` | crates/engine | Planning, policy, presets, packing, bake, mips, encode, DDS write, manifest |
| `texcore` | crates/texcore | DDS reader/writer, pixel decoders, sRGB and game-gamma curves, cube maths, image loading (feature `load`). No C or C++; never depends on `engine` (Note HX) |
| `sdc-gui` | crates/gui | egui + wgpu GUI (`tessalith.exe`); kittest tests |
| `sdc` | crates/cli | CLI (`sdc.exe`) |
| `bcenc` | crates/bcenc | rgbcx's block encoders in Rust (BC1, BC3, BC4, BC5), which the engine encodes those formats with; no dependencies; pinned hashes of rgbcx's output are its test reference (Note NE) |
| `encoders-sys` | crates/encoders-sys | FFI to vendored encoders (bc7e, ISPC TC); objects are vendored, no ISPC compiler needed |
| `modscan`, `vfs`, `esp`, `nif`, `render3d`, `pgpsim` | crates/… | MO2 scan store, BSA reading, plugin/NIF parsing, 3D preview, PGPatcher simulation |

A sibling "NIF team" owns `modscan`, `vfs`, `esp`, `nif`, `render3d` and `pgpsim`. It works on `nif/*` branches; the owner merges `nif/main` into `main`. Change those crates only when the task says so. Record what you changed in a DECISIONS note and in a line for the NIF team's handoff file (see CLAUDE.local.md).

## Gates
During a plan: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy --workspace -- -D warnings`, and tests of the changed crates only (owner, 2026-10-29). Before a merge into `main`, run those on the merge head, plus `cargo check -p render3d` when `render3d` or `texcore` changed and the ISPC pins with `SDC_TEST_AVX512=1` on an encoder branch. Then merge, push `main`, and check the CI run: CI is the merge gate (owner, 2026-11-25), and a CI failure is fixed on `main` before the next merge. Run `tools\gate.ps1 -Out <log folder>` once before a release commit, or when the owner asks. It adds a build of `render3d` alone (`cargo check -p render3d`; run it yourself after touching `render3d` or `texcore`), the whole test suite, the ISPC pins with `SDC_TEST_AVX512=1` (`avx512`, Note HZ3), `render_` and `render::` alone and the doc checks, and prints PASS or FAIL per step.
- **A per-crate test run adds `-p sdc`** (owner, 2026-11-10; Note HT2), as in the two commands below. With `sdc` selected, features resolve as in the workspace run, so the gate reuses the build; `-p engine` alone rebuilds 15 packages under other features. Without `--test`, the CLI's test binaries are built and run too.
- **The GUI tests are one binary, `it`** (Note HU). Each `crates/gui/tests/<name>.rs` is a module of `tests/it/main.rs`: run one file with `cargo test -p sdc-gui -p sdc --test it <name>::`. A new file gets its two lines there. A file that changes process-wide state (an environment variable, the panic hook) gets a `[[test]]` entry in `crates/gui/Cargo.toml` instead, and joins the list in `it::process_state_needles_match_the_files_kept_apart`. A test fails when a file is in neither place or in both.
- **`.githooks/pre-commit`** checks fmt (when a `.rs` is staged) and, in the staged change, control bytes, duplicate note headings, a note letter missing from the DECISIONS index, the mistakes-entry format, game or mod assets by extension, a force-added ignored file, and (with `core.autocrlf=true`) a `.rs` working copy at LF or a CR byte in a staged text blob. Neither the gate nor CI runs it. Turn it on in a clone with `git config core.hooksPath .githooks`.
- **GPU tests (`render_*` and `render::`) run alone.** They can hang for 30+ minutes when the GPU is busy.
- **`cargo test -p engine -p sdc --test golden`** is a quick pre-check; the workspace run already includes it.
- **`cargo test -p engine -p sdc --test encode_versions`** pins encoder inputs and built-in profile hashes; a change it accepts rewrites `crates/engine/tests/encode_versions/*.json`. Commit that diff with the change.
- **Capture test output to a file** and read the `test result:` lines.
- **On Windows, set `CARGO_BUILD_JOBS=4`** when several builds run at once. Otherwise linking fails with os error 1450 ("insufficient system resources"). That error is not a code failure.
- **Release exes land in `target\x86_64-pc-windows-msvc\release\`**, because `.cargo/config.toml` sets the target triple, not in `target\release\`. An `sdc-gui.exe` there is stale; the GUI is `tessalith.exe`.

## Disk
Build folders fill the drive fast: one reaches 50–170 GB.
- One build folder (`CARGO_TARGET_DIR`, or a worktree's `target/`) serves one worktree at a time. Never give each subagent its own.
- A build that runs beside another, or on a different commit, gets its own folder and deletes it when done: two commits building into one folder overwrite each other's crates.
- Check free space on the build drive before a full gate, and stop below ~20 GB.
- Delete a worktree's `target/` before removing the worktree.

## Hard rules
- **Goldens are byte-identical.** Encoded output must not change unless a DECISIONS note says why. If a golden would change, stop and say so.
- **A measured speed change may alter bytes in an unreleased version** (owner, 2026-11-27). Its DECISIONS note names the affected paths, records the timing and decoded-quality results, specifies CPU-independent arithmetic, and names the `encode_version` arms (or approved format tag) it sets, once for that release. Re-pin only the fixture keys the note explains. Rust code (`engine`, `texcore`, `bcenc`) uses CPU-independent arithmetic. The ISPC encoders (BC7 and BC6H) may write different bytes on each ISPC path (SSE2/SSE4, AVX2, AVX-512) and on each CPU vendor (owner, 2026-12-12; Notes HZ2, JC1): their byte pins are recorded on AMD AVX2, tests cap the path at AVX2 (HZ3) and skip on Intel (JC2), and quality, not byte parity, is the gate across paths. A `bcenc` change that alters bytes amends Note HY, bumps the `encode_version` arms per Note DM, and re-pins with `SDC_ACCEPT_PINS=1`, naming the pins it changed (Note NE4).
- **Tests never touch the real user data folders**: `%LOCALAPPDATA%\sdc` (scan.db, logs) and `%APPDATA%\sdc` (gui.toml, presets). Use temp dirs.
- **Tests that need the owner's game or mod data** stay `#[ignore = "<what it needs>"]` or gated on an `SDC_*` environment variable, and a gated test prints its reason (`eprintln!("skipped: ...")`) before it returns (`it::return_scan::every_early_return_in_a_test_says_why`, Note LH3).
- **No game or mod assets in the repo**: no `.dds`, `.bsa`, `.esp` or real textures. Fixtures are generated in tests. The exceptions are the pinned CS shader source in `crates/render3d/shaders/cs/` (Note GT) and the eight crop sheets in `docs/img/research/bc1-channel-weighted/` (owner, 2026-11-29, NF1). The pre-commit hook fails a staged `.dds`, `.bsa`, `.ba2`, `.esp`, `.esm` or `.esl`.
- **Exports and the files the user edits are written through `engine::publish`** (Note LY4). `publish::publish` observes the destination, judges it against the caller's `Claim` (the recorded hash, an approval of the hash the user saw, a legacy stamp, or `any`), then publishes a new file no-clobber (a flushed temp in the destination folder, then a no-replace move) or replaces a file it owns after a re-check right before the swap; every `engine::publish` write flushes before its rename (Note BC10). That covers DDS outputs, Also copies, the cube marker, exported JSON, borrowed copies, `_sdc/generated.json`, schema files, `sdc.toml`, `sdc-project.toml`, `gui.toml`, presets, crash recovery files and manifest compaction. Record the hash of the buffer written (`Outcome::Done.sha256`), never a re-read. Delete with `publish::remove_if` (hashed and deleted through one handle) and move with `publish::rename_noclobber`, never a plain `remove_file` or `rename` on a path another program could own. `engine::dds::write_atomic` (it lives in `texcore::dds`) remains only for the analysis cache; the NIF edit files (drafts, records, kept autosaves) publish too (Note LY17).
- **Never overwrite a file Tessalith did not write.** This matters most next to PGPatcher's outputs. A file is Tessalith's only when its bytes hash to what Tessalith recorded writing there (Note LY1; the one exception is a record from 3.2.0 or earlier, which has no hash and counts while the file's size and date still match, LY2); anything else is kept and listed after the export, and only the user's explicit choice replaces it (the drawer's **Overwrite**, bound to the hash the row showed; `--overwrite-foreign`, `--on-existing overwrite` or a command's `--overwrite`).
- **BSA extraction and packing publish through `vfs`.** GUI Archives extraction and `sdc bsa extract` use `crates/vfs/src/archive/extract.rs`. The owner approved publishing extracted files without flushing the staged file first. GUI **Pack…**, Archives **Create**, `sdc pack` and `sdc bsa create` publish their archive and plugin outputs through `crates/vfs/src/pack/publish.rs`.
- **Version:** the workspace version is the engine version, and it is part of every output's identity. Bump it only on purpose. An engine change that alters a type's output bytes or validation verdict sets that type's arm in `engine::manifest::encode_version` to the new engine version (Note DM). New `Profile` fields are `#[serde(default, skip_serializing_if = ...)]` (`encode_versions::builtin_profile_hashes_are_pinned` fails when a new field changes a built-in preset's profile hash, for sub-types whose `encode_version` arm was not bumped this release). A release commit sets `RELEASED_ENGINE_VERSION` to the released version, puts that version's CHANGELOG.md section into release shape and replaces RELEASE-NOTES.md with that version's notes (`docs/DOCUMENTATION.md` §6). The version follows semantic versioning (Note DM8): MAJOR breaks existing use, MINOR adds a backward-compatible feature, PATCH fixes a bug.
- **Schemas:** after adding a code, shader or config field, regenerate with `sdc presets schema all --out schema --overwrite` and commit only real diffs. A `///` doc comment on an enum variant turns that schema into `oneOf`, so use `//` there (`schemas::a_unit_enum_is_never_written_as_one_of_in_a_committed_schema` checks the committed schemas; Note JT4).

## How work is recorded
- **Three files hold the rulings.** `.claude/DECISIONS.md` has an index (one line per crate or area, naming its notes), a digest of the 1.x rulings still in force, then the notes from 2.0 on in full. Read the index and the digest section for your area before changing behaviour; Grep the file, it is too large to Read whole. `.claude/DECISIONS-1.x.md` is the 1.x record behind each digest cite, frozen at 2.0: never edited, its IDs still citable, rulings under its `# Archived` heading not in force. `.claude/DECISIONS-ARCHIVE.md` holds superseded rulings from 2.0 on: history only, never cited.
- **Every judgement call becomes a ruling in `.claude/DECISIONS.md`.** Append a new `## Note XX — <topic> (<who>, <date>)` at the end with the next free letters. Number the items XX1, XX2, and so on. **When you add a note, add its letter to the index line of every crate or area it governs** (the pre-commit hook fails only a letter that is nowhere in the index).
- **Note letters are split by team (owner, 2026-10-28).** The main team uses the F block, then H, J and so on; the NIF team uses G, then I, K and so on. Take the next free letter in your block as it stands on the base branch at merge time, and rename your note if it's taken. A letter is free only when none of the three files uses it. A merge must leave no duplicate headings in `DECISIONS.md` or `DECISIONS-ARCHIVE.md`: `grep -oE '^## Note [A-Z]+' <file> | sort | uniq -d` must print nothing.
- **DECISIONS.md holds live rulings only.** A superseded ruling from 2.0 on moves verbatim to the archive under its original ID; a partly superseded item is edited to the current rule and its old wording archived; a 1.x ruling a new note overrides is dropped from the digest. IDs are never reused. Details: `docs/DOCUMENTATION.md` §7.
- **Documentation follows `docs/DOCUMENTATION.md`.** Read it before editing README.md, docs/wiki, docs/gui.md or DECISIONS.md: current state only (history goes in CHANGELOG.md), one home per fact, page size budgets, generated screenshots.
- **Behaviour recorded as a ruling is intended.** Don't "fix" it without a new ruling.
- **A comment starting `shortcut:`** marks a known limit, and says when to upgrade it.
- **A comment says why or states a constraint, never what the code does or what it used to do** (owner, 2026-12-02).
  - Keep: why it is done this way (with a Note pointer), invariants and preconditions (`// SAFETY:`, "caller holds the lock", "must run before publish"), units, ranges and format facts, doc comments on public items (the contract), and warnings about a trap ("looks redundant; removing it breaks X").
  - Remove: a comment that says what the next line does, history ("changed from X", "fixed bug Y"; git holds that), and descriptions of code that lives elsewhere ("the GUI calls this after ...").
  - Implementers delete comments of the remove kinds in the functions their task already edits, in the same commit; not a sweep of the file or the repo. When unsure whether a comment carries a why, keep it. Reviewers grade comments as `CODING_STANDARDS.md` says.

## Workflow
- Do feature work on a branch in `.worktrees/<name>`, not on the base branch.
- Commit explicit paths.
- Bug fixes start with a failing test. Make one commit per fix.
- Merges into the base branch are local; after a merge into `main`, push `main` and check CI (Gates). Feature branches are never pushed under their own name. For the long full tests, an unfinished branch may go to GitHub as `test/<name>` (owner, 2026-12-23): `prepush-scan.ps1` on it first, then `git push origin <branch>:refs/heads/test/<name>`; delete the remote branch after the run.
- When two branches both append a note to `.claude/DECISIONS.md`, keep both.
- Temporary files go in the session scratchpad or in `.claude/scratch/` (gitignored; delete your own when done), never loose in the repo root or `crates/`.
- **Every commit builds.** Don't split a shared-file registration from the code that uses it.
- **Review conflicted merges.** After a merge that resolved conflicts, check it with `git show --remerge-diff <merge>`.

## Gotchas
- **Path case folding:** game-path keys (meshes, scan, BSA) fold ASCII only, while set ids and `[files]` keys fold Unicode (Note BF).

## Mistakes log
- Before you start, read `.claude/mistakes/general.md` and the file for your area: `engine.md` (engine, CLI, encoders) or `gui.md`. A session controller (dispatching tasks and reviews, merging, releasing, reporting) also reads `controller.md`.
- When something goes wrong that the next agent would repeat, append one line: `- YYYY-MM-DD <what went wrong> → <what to do instead> (<where: file or command>)`. `.claude/mistakes/README.md` has the rules.

## Where things are
- `CODING_STANDARDS.md`: judgement rules a reviewer enforces; name it in every review dispatch.
- `.claude/review-rubric.md`: the tier, reach and "proven" scale for review findings. `sdd-adversary` (after each task review) and `sdd-triage` (before a long plan's final review) grade against it; a task gets at most 2 review rounds.
- `docs/wiki/`: user-facing behaviour; the GUI pages are `docs/wiki/GUI-*.md` (`docs/gui.md` is a link to them). Update them when the UI changes, following `docs/DOCUMENTATION.md`. `docs/wiki` is the source of the GitHub wiki: after editing it, run `tools\publish-wiki.ps1` (`-Out <dir>` previews the converted pages).
- `crates/gui/MAP.md`: GUI crate map (which file owns which panel, model area or test group).
- `docs/research/`: the measurements behind encoder, mip-filter and coverage choices.
- `.claude/workflows/*.js`: the saved workflows. Each file's `meta` block and header comment say what it does and which arguments it takes: `trace-debug` (whole-repo bug hunt) and `quality-audit` (whole-repo quality pass) share one section table; `pre-merge-review` and `merge-main`; `ui-proof` (headless proof of one GUI feature); `in-game-capture`; `golden-capture` (NIF team).
- `tools/`: each script's header comment has its options. `doc-shots.ps1` (screenshot refresh with difference overlays) and `doc-markers.ps1` (ruling markers) run before a push; `doc-dupes.py` finds facts repeated across the docs; `doc-lint.py` checks the mechanical rules of `docs/DOCUMENTATION.md` (gate and CI); `decisions-archive.py` moves superseded rulings to the archive; `scan-query.py` runs read-only SQL on a scan database (`py -3.13 -I`); `package-release.ps1` builds the release zip.
