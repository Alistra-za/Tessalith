# Documentation policy

These rules apply to every agent or person who writes documentation for Tessalith. They are owner rules (2026-10-31).

They cover these files:
- **User-facing docs:** README.md, docs/wiki/, docs/gui.md.
- **The ruling log:** .claude/DECISIONS.md.
- **History:** CHANGELOG.md (versions) and docs/presets-changelog.md (presets).

docs/research/ is a record of measurements. It may describe old results, but each page states the date and the build it measured. Research is organised by format or texture type (BC1, BC4 family, BC7, BC6H, mips and alpha), not by date: a new measurement goes into its format's section and replaces or extends what is there, rather than becoming another dated chapter.

## 1. Current state only
Documentation describes the build on `main` as it is now. History lives only in the changelog.
- Delete anything that is no longer true. Don't mark it "old" or "deprecated", and don't strike it through.
- **Banned in user-facing docs:**
  - "now", "no longer", "was renamed";
  - "used to", "previously", "since `<version>`", "in earlier versions" and "(new)" badges, which `tools/doc-lint.py` fails on.
- A name in `tools/retired-names.txt` (a removed file, switch or define), used as a current instruction in the README, CONTRIBUTING, the wiki, `docs/research`, README-VENDOR or `.claude/DECISIONS.md`: doc-lint fails it (rule `retired`). A line passes when it links a commit-pinned blob or tree, says within 80 characters of the name that it is removed or refused, sits in a README-VENDOR history section, or is listed on purpose as an `@allow` line in `tools/retired-names.txt` (an entry that matches no line fails).
  
  A feature is described as what it is, not as what changed.
- **Where an upgrade note goes:** a user who upgrades needs to know what changed, for example "the Resize option was renamed". That goes in the version's CHANGELOG.md entry. A doc page may link to that entry ("Upgrading from 1.1: see CHANGELOG 1.2.0") but doesn't repeat it.
- **When a feature is removed:** delete its section, its screenshots, and every reference to it in the same commit.

## 2. One home per fact
Every fact has exactly one home: the one place where it is explained in full, with its reasons, its limits and an example.
- **A fact appears at most twice:** its home plus one short reference.
- **Three times is the cap,** only when a third mention is essential. For example, a warning that prevents data loss may also appear next to the button that causes it.
- **The same fact reworded still counts.** "BC7 is used for colour with alpha" and "alpha textures encode as BC7" are one statement.
- **A short reference is one line,** and it links to the home: "Tessalith never overwrites a file it didn't write ([why](wiki/Validation-and-Output.md#re-runs-and-if-changed))". Quick-reference tables, Getting-Started, tooltip lists and the sidebar are all short references.
- **Before you add a sentence,** grep docs/ and README.md for the fact. If it already has a home, link to it. If the new place should be the home, move the full text there and turn the old place into a link.
- **One home per topic family:**
  - GUI behaviour: the GUI pages in docs/wiki;
  - CLI behaviour: CLI-Reference;
  - settings keys: Project-Config (the file layout) and Project-Config-Fields (the profile fields);
  - texture types: Texture-Types;
  - encoder choice: Research, which links to docs/research.
  
  docs/gui.md either becomes the home for its topic, with the wiki linking to it, or shrinks to a link. It never repeats the wiki.

## 3. Precise
- **Name things exactly as the UI and CLI do.**
  - Button and menu names are **bold** and copied character for character.
  - Settings keys, flags and file names are in `code`.
- **Give values, not adjectives.**
  - Write "at most 512 px", not "small".
  - Write "Slowest and Max use the peak-preserving BC6H mode", not "higher efforts handle highlights better".
- **Say what happens.** "Export skips the file and adds a Problems row" is precise. "Export may have trouble with it" is not.
- **Every claim can be checked against the code or a test.** If you can't find where the code does it, don't write it.
- **State defaults and limits in the home only.** A short reference never restates a number, because numbers drift. It links instead.

## 3a. Brief (owner, 2026-11-02)
The docs grew too large, mostly from over-explaining and over-stating limits. Write for a reader who can infer.
- **Don't explain what the name already says.** A generic term or a self-describing setting gets no sentence of its own. Explain only what a reader could get wrong.
- **State a limit once, plainly, at its home.** Don't repeat a caveat, soften it with "note that…", or warn about cases nobody will hit.
- **A methodology caveat is explained once, where it first comes up, then dropped.** Example: perceptual metrics (error weighting tuned for colour seen by the eye) don't fit linear data such as normals, masks and height. Say that and why once, at its first use on the page. Later rows and tables just omit or mark those cells. Repeating the caveat reads as surprise at our own method.
- **Voice and page shape (owner, 2026-11-07):** write and review user-facing pages (README, docs/wiki, release notes) with the `modder-voice` skill: who the page is for in the first line, task headings, each rule with its reason, a reason behind every deliberate "no", edge cases left to DECISIONS. Its reference shape is [PGPatcher's Mod Authors page](https://github.com/hakasapl/PGPatcher/wiki/Mod-Authors); [GUI-PGPatcher-JSON](wiki/GUI-PGPatcher-JSON.md) is a page written with it.
- **Tools:** after drafting, run the `humanizer` skill on the prose. It keeps the facts and cuts AI-style padding.

## 4. Page size and structure
- **Size budget:** a wiki page holds at most about 20 KB of text, around 3,300 words; past about 15 KB (2,500 words) doc-lint warns. Over the limit, compact it; never split it or add a page (owner, 2026-11-29). A page under about 2 KB merges into its parent.
- **Lookup tables:** reference pages that are mostly tables (Texture-Types, Project-Config, Project-Config-Fields, Diagnostic-Codes, PBR-Reference) may run to 30 KB. Past that, compact it. PBR-Reference holds the F0 tables and the PBR effects on one page (owner, 2026-11-21).
- **The command line has one page:** CLI-Reference holds every `sdc` command, flag, example, exit code and CLI message, with no size cap (owner, 2026-11-08). Other pages carry no CLI material, at most a one-line link to it.
- **The GUI guide is split by area of the window, not one page per screen.** A page is named after the area as the UI labels it, and a small area folds into its neighbour. The GUI pages are:
  - GUI-Guide: the annotated window, the bottom panel, shortcuts and dialogs;
  - GUI-Main-Window, GUI-Texture-Panel, GUI-Sets-Column, GUI-Set-Editor, GUI-Bulk-and-Rename;
  - GUI-Problems and GUI-Review-and-Export;
  - GUI-PGPatcher-JSON;
  - GUI-NIF-Edit and GUI-NIF-Animation.
  
  GUI-Guide.md is the one-screen overview: an annotated main-window picture that links to each area page. A page that outgrows the budget is compacted, not split.
- **Every page opens with one to three lines** saying what the page covers and who it is for.
- **_Sidebar.md lists every page.** A new or removed page updates it in the same commit.
- **Links between pages use the `Page.md#anchor` form,** as publish-wiki.ps1 expects. Check the links after moving a section or renaming a heading with `tools\publish-wiki.ps1 -Out <dir>`.

## 5. Screenshots
Every menu, context menu, panel and tab the guide documents has a screenshot on its page, unless the screen explains itself (the buttons say what they do) or it cannot be rendered headlessly; those are listed as exempt in shots.toml.
- **Generated, never hand-taken.** A headless kittest test renders each shot from a generated demo project. The demo uses made-up textures, never game or mod assets. The pattern is `crates/gui/tests/doc_shots.rs`.
- **Settings are fixed** so the same build renders the same pixels: one window size, one UI scale, the dark theme and the system fonts the app loads (hashes in shots.toml).
- **Layout:**
  - images go in `docs/img/gui/<page>/<shot>.png`;
  - a manifest, `docs/img/gui/shots.toml`, lists each shot with the test that makes it and the pages that use it.
- **Every image has alt text** that says what it shows. Captions don't repeat the text around them.
- **Before every push, refresh the shots and compare them** (the tool to build is `tools\doc-shots.ps1`):
  1. Render all shots into a temp folder.
  2. Compare each with the committed PNG. A pixel counts as changed when any channel differs by more than 8. A shot counts as changed when more than 0.1 % of its pixels changed. This ignores anti-aliasing noise.
  3. For each changed shot, write a difference overlay next to the new render: the old image dimmed, with the changed pixels in magenta. Also write a summary table: shot, changed %, and the pages that use it.
  4. Look at each overlay.
     - If the change is intended, replace the committed PNG and re-read the pages that use it, because the text may describe the old layout.
     - If it isn't intended, it's a GUI bug, so report it.
  5. Unchanged shots keep their committed bytes. Never re-commit identical-looking PNGs, which only churns the history.
  
  A shot that no test renders any more is deleted along with every reference to it.

## 6. The changelog
- CHANGELOG.md has one section per version, newest first, with one entry per user-visible change.
- **The changelog is where history goes.** When a doc page loses an "earlier versions…" sentence, check that the change is in the changelog, and add it if it's missing.
- Unreleased changes collect under `## Unreleased` until a release commit names the version. There an entry is one bullet, as long as the change needs, in the order the work merged. Nothing is shortened or sorted at a merge or a push. A released version gets no new entry: `tools/changelog-released.py` fails in CI when it has more than at its tag.
- **The release commit puts the version's section into release shape (owner, 2026-11-18).** A reader of a release looks for their area and scans it. In one pass over that section:
  1. **Five headings, in this order:** `### Main` always, then `### Engine`, `### GUI`, `### CLI`, `### Common`, an empty one left out.
     - Main is the update in short: two to four lines that name its main focus, for a reader who reads nothing else. It is written in the release pass, last, from the entries under the other headings, and says nothing they do not.
     - Engine is what changes the files Tessalith writes or how fast it writes them. Its entries are ordered by part: encoders, texture types and alpha, mips, packing, bake, outputs and the manifest, presets.
     - GUI is what only `tessalith.exe` shows.
     - CLI is what only `sdc.exe` shows: a command, a flag, its output text.
     - Common is a change that touches more than one of them, or belongs to none: an `sdc.toml` key with its GUI control, the crates, the licences and the build.
  2. **A minor entry is one line:** one sentence of at most about 160 characters that says what the user now sees. Its measurements, reasons and edge cases are cut.
  3. **What a user who upgrades must know or do is never cut:** a renamed option or output, a file to delete, and the `sdc convert … --ev` command of the next rule stay in full, whatever the length.
  4. **Headline news keeps its lines.** A change that is a reason to update by itself, such as BC1 to BC5 encoding four times as fast, keeps several sentences or sub-bullets and comes first under its heading. A release has a few of these, not one per plan.
  5. **Similar bug fixes share one entry:** three or more fixes in one part of the program become one bullet, such as "Fixed in menus and lists:", with a short sub-bullet each. A lone fix is a one-line entry after the features under its heading.
  6. **The pass touches only the version being released, except for rule 7.** Every older section already has this shape. The long entries remain in git history (`git log -p CHANGELOG.md`).
  7. **A feature a later version removed keeps only its removal entry (owner, 2026-11-18).** When the section being released removes a feature, key, flag, code, command or control, the release commit takes out of the older sections the entries that added it or changed it, or only the clause about it where an entry also names things that still exist. The removal entry stays whole, with the error a user now gets, what to do instead and the files to delete. Only that exact thing goes: a thing that was renamed or replaced and still exists keeps its entries.

  The shape:
  ```
  ## <version>

  ### Main
  - Faster encoding: BC1 to BC5 more than four times as fast, BC7 and BC6H faster on CPUs with AVX-512.
  - Outputs written by an older encode version are kept until you ask for them with `--ev`.

  ### Engine
  - BC1, BC3, BC4 and BC5 textures encode more than four times as fast. (Headline: its measurements and what changes for the user follow here, in a few sentences.)
  - BC7 and BC6H encode about 1.5 times as fast on CPUs with AVX-512; there their bytes differ from an AVX2 CPU's.

  ### GUI
  - New **Re-encode every output** item in **Export to ▾**: the next export encodes every recorded output again.
  - Fixed in menus and lists:
    - a list opened with a click stays open after that click;
    - once a list inside a panel reaches its end, the wheel scrolls the panel.

  ### CLI
  - New `sdc convert` flags `--ev` and `--property` encode the outputs of an older encode version again.

  ### Common
  - New setting `encoder.bc1_search` (`default` or `fast`), set by the texture panel's **Effort** row on BC1 and BC3.
  ```
- **RELEASE-NOTES.md is the short version (owner, 2026-11-23).** It is what the release posts: the `nexus` job of `.github/workflows/release.yml` sends it as the Nexus Mods changelog of the version, and the `github` job makes it the body of the GitHub release, with the built zip attached (a draft when no release exists for the tag yet).
  - It holds one version only. The release commit replaces the whole file: `## <version>` (the tag without its `v`), then the update in bullets, then a last line `Full changelog: https://github.com/Alistra-za/Tessalith/blob/main/CHANGELOG.md`. After a release the file keeps those notes until someone starts the next draft, headed `## Unreleased`; the release jobs refuse a draft and any other version's notes.
  - The bullets paraphrase the version's Main section and its headline entries, in the author's voice: what a user gets and what they must do, not how it was built. At most twelve bullets, each a sentence or three. A command a user must run after updating stays in full.
  - `tools/doc-lint.py` checks the shape (rule `release-notes`).
- **A change to a texture type's output names the command that picks it up (Note JA10).** `if-changed` keeps outputs written by an older encode version unless the run has `--ev`, so the entry is how users learn to re-encode them. An entry for a change that moves an `encode_version` arm, `BC1_ENCODE_ID` or an encoder tag ends with the `sdc convert` command, scoped with `--property` to what the change touched, and says those outputs are otherwise kept. Two examples:
  - a fix to alpha mipmaps: `sdc convert … --on-existing if-changed --ev --property cutout,mips`;
  - a BC1 encoder change: `sdc convert … --on-existing if-changed --ev --property bc1 --property bc3`.
  
  The words are listed in [CLI-Reference](wiki/CLI-Reference.md#property-words).

## 7. DECISIONS.md: live rulings only
DECISIONS.md is the ruling log: why the code behaves as it does. It keeps only rulings that are in force. Three files hold the record:
- **`.claude/DECISIONS.md`:** an index (one line per crate or area, naming the notes that govern it), a digest of the 1.x rulings still in force (each line cites its 1.x IDs), then the notes from 2.0 on in full. A new note goes at the end and adds its letter to the index line of every crate or area it governs.
- **`.claude/DECISIONS-1.x.md`:** the 1.x record, frozen at 2.0 and never edited. Its IDs stay citable. Rulings archived before 2.0 sit under its `# Archived` heading.
- **`.claude/DECISIONS-ARCHIVE.md`:** superseded rulings from 2.0 on.
- **A letter is free only when none of the three files uses it.**
- **Fully reverted or superseded rulings from 2.0 on move to `.claude/DECISIONS-ARCHIVE.md`.** They move verbatim, under their original ID, headed `ARCHIVED (superseded by Note XX, <date>)`.
- **A partly superseded item is edited in place to the current rule.** The replaced wording goes to the archive under the same ID.
- **IDs are permanent.** Code comments and commits cite them ("Note BC10"), so a letter is never reused. An archived ID stays findable by grep in the archive.
- **When you archive a ruling, update the code comments that cite it** to cite the ruling that replaced it.
- **A live note keeps the rule and its reason.** Narratives of how a ruling was reached, and measurement tables, go to docs/research. The note links to them.
- **What agents read:**
  - Agents read DECISIONS.md.
  - They open DECISIONS-1.x.md when a digest line or a citation points there, and DECISIONS-ARCHIVE.md only when a citation points there or someone asks about history.
  - Archived rulings are not in force. Never cite one as a reason for current behaviour.

**Why archive, and why the 2.0 reset.** DECISIONS.md had grown to about 1.3 MB across 139 notes. That is too big to read whole, so agents search it. A search returns superseded rulings beside the live ones with no way to tell them apart. Agents have planned from stale rulings: the first drafts of the 2026-10-29 fix plans were rejected for exactly that. At 2.0 the 1.x record was frozen whole and replaced by the index and digest, which an agent can read.

## 8. Checklist for a documentation change
1. Find the fact's home. Edit it there, with the skills in §3a.
2. Grep for other mentions. At most one short reference stays, two only if essential. Every reference links to the home.
3. Delete what is no longer true, everywhere, and make sure the change is in CHANGELOG.md.
4. Check page sizes and compact any page over budget.
5. If the GUI changed, run the screenshot refresh and compare (section 5).
6. If a ruling was reverted, move it to the archive (section 7).
7. Preview the wiki with `tools\publish-wiki.ps1 -Out <dir>`. Publish only when the owner asks.
8. Run `tools\doc-markers.ps1` and fix every marker it lists (section 9).
9. Run `py -3.13 -I tools\doc-lint.py` and fix every failure it lists.

## 9. Ruling markers
A statement of Tessalith behaviour that a ruling decided carries a hidden marker at that fact's one home (§2), so the ruling behind it can be found and a stale sentence is caught when the ruling is archived.
- **Syntax:** `<!-- D:<ID>[,<ID>…] -->` at the end of the sentence or table row it governs, one space before it. `<ID>` is an item ID from DECISIONS.md or DECISIONS-1.x.md (`FC5`, `AG126`, `DM8`), or a note letter alone (`FE`) when the whole note is the ruling. A placeholder `F?n` is allowed only on a branch.
- **Scope:** only the home is marked. Short references that link to the home are not. The three DECISIONS files, CHANGELOG.md, docs/research/ and this file are never marked.
- **Never invent a ruling:** a statement no ruling decided stays unmarked.
- **The check:** run `tools\doc-markers.ps1` before a push, with `tools\doc-shots.ps1`. It fails a marker that names an unknown ID, an archived one (in DECISIONS-ARCHIVE.md, or only under `# Archived` in DECISIONS-1.x.md: the sentence is stale), one whose item says "(superseded by X)", one inside a code block, and an `F?` placeholder on `main`. Fix a stale sentence to the current ruling and cite its ID, or delete it if it is no longer true (§1). `-ListUnmarked` lists live rulings with no marker, for information.
