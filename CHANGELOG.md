# Changelog

## Unreleased

- New: **Keep hidden colour** keeps the paint under alpha 0 for meshes or shapes that use the same texture without transparency.
- Fixed: Review no longer asks you to press Export again just because a skipped NIF's draft was saved or its hidden file details changed.
- Fixed: The Archives page says when a dropped or linked Mod folder is not used because an archive job is running.
- Fixed: Pack keeps a loader plugin while its archive stays under other capitals, in a folder that tells upper and lower case apart.
- Fixed: Pack and Create stop before anything moves when a file they would replace or remove is open in another program (`sdc pack` then exits with 3, not 1).
- Fixed: Pack refuses a read-only archive before it compresses anything, and the window before it asks.
- Fixed: With a typed name or folder, the Pack window asks about Create's textures archive before it compresses, not after.
- Fixed: Pack no longer refuses to write an archive again when its bytes haven't changed, just because another name's record lists it for Create.
- Fixed: The Pack question says when another pack record can't be read, and still names Create after a stopped replacement.
- Fixed: On the Archives page, dropping a file or an archive no longer cancels a dropped or chosen Mod folder that is still being checked, and **Open folder** says so when it can't look.
- Improved: `sdc export` can export selected sets with the mesh scan, keep settings with `--save` or compress pictures with `--manual`. Try another config or preset file, allow blocking codes or turn off type suggestions. Use `--on-existing skip` to keep existing DDS files or `--on-existing reencode` to rebuild Tessalith’s own outputs. Replacing other files requires `--overwrite-foreign`.
- New: `sdc status` checks a project or selected sets with your settings. See failed textures, questions and clashes even without an export folder. With one, see which files need work. Check DDS headers or name a DDS for details by mip. Reports go to stdout. The JSON object has `"kind":"status"`.
- Improved: **Copy CLI command** gives you `sdc export` with your folders and validation setting. The command uses your saved set edits and the last mesh scan.
- Changed: `sdc convert` and `sdc inspect` name their replacements in help and on stderr after a run. Tessalith 4.0 will remove both commands.
- New: `sdc nif shape` puts a static shape from Blender into a mesh, from an `.npz` file with its vertices and triangles: `--replace` gives a shape of the mesh a new form, `--like` adds a shape that looks like one it has. The manual has the Blender script.
- New: `sdc nif shape` also takes skinned shapes, armour and bodies, with the weights of the `.npz` file: `--replace` and `--like` as for static ones, the bones found by name. FaceGen heads are not among them.
- New: `sdc nif move` puts nodes and shapes under another node; they stay where they are in the world. `--as-skeleton` moves every bone of an animated mesh to where its skeleton has it, which repairs what `check` warns about. Its notes say when a part can start or stop moving with a clip or controller.
- New: `sdc nif set` makes a glow or colour that changes over time (`animate.emissive_multiple=0:0.5,1:2,2:0.5`), and `info` shows such lines.
- New: `sdc nif set alpha.flags=…` or `alpha.threshold=…` with `--shape` makes the alpha property on a named shape without one, with a note.
- New: with `--json`, each picture of `sdc nif render` says where its camera stood.
- Improved: `sdc nif render --help` says which side yaw 0 looks at, what the numbers of a view mean, what `--show` draws and what isn't drawn as in the game.
- New: `sdc nif render --hide <SHAPE>` leaves a shape out of the picture.
- Fixed: `sdc nif render` leaves out what a switch node doesn't show, with a note, so those parts and their textures no longer fail the mesh. A part there that can't be read is a warning in the 3D view too.
- Fixed: in `sdc nif render --view`, the yaw turns the picture at a pitch of 88 or 89 (or -88, -89) too. A view at those pitches can come out turned by half against before: in `top=0,89,1` the mesh's -Y is now up.
- Fixed: `sdc nif render --pose` no longer says that the picture may be wrong for a vanilla bow clip on its own skeleton.
- Fixed: `sdc nif render --pose` shows a bow or a door with the parents its own nodes have, as the game does, when the skeleton isn't an actor's. A bow whose bones hang under the wrong node now folds up in the picture; before, it looked right.
- Fixed: CLI help explains `--recursive`, `--dry-run` and OpenGL normals. `--config` identifies a folder and `dilate` reports a missing mask once.
- Fixed: Verbose `inspect`, `convert` and `export` show which channels fill a normal map, including coat normals and hair flow, and mark flipped green and rebuilt blue.
- Fixed: `sdc convert --dry-run --json` includes `dry_run` and the number of files ready in `batch_done`.
- Fixed: `sdc convert --dry-run` reports a file blocking an output folder or a folder blocking a DDS file with the same error as a conversion.
- Fixed: Tessalith reports source images it finds in skipped output folders and explains why a `[files]` entry there was skipped.
- Added L16 output for 16-bit grey textures such as Community Shaders terrain heightmaps. L16 DDS inputs keep all 16 bits and now count as 16-bit sources.
- Fixed: `sdc png` keeps all 16 bits of an L16 DDS in a grey PNG.

- New: `sdc nif check` warns about a bone of an animated mesh (a bow, a trap, a mill) that is below another bone than in its skeleton, so that its part doesn't follow the bone above it in game. It looks for the skeleton in `--mo2` or `--data`, then in the mesh's own data folder or archive, and a note says when it wasn't found.
- Fixed: `sdc nif info`, `check` and `clips` tell you when the text keys of a clip can't be read. Such a clip used to look like one without text keys.
- Fixed: Large projects respond faster when you open the texture menu, use Rename inputs, assign skin maps or inspect texture settings.
- Fixed: `sdc uv` reports why an archive could not be opened for each affected mesh.
- Fixed: The CLI uses PBR and CM in the text it prints when an Also export phase fails.
- Fixed: Scripts reading `sdc convert --json` can use `check_passed` to tell whether validation in place succeeded.
- Fixed: Large projects respond faster in Review, during export preparation and with the complex material card open.
- Fixed: If the recovery file or its index is locked when you save restored edits, the next save of that document retries cleanup. If the drive couldn’t give the restored file a full ID, **Save** and the restore notice’s **Undo** keep the file. **Undo** names the unchanged file in **Messages** so you can find it without another restore.
- Fixed: If a second crash moved your recovered edits and a file is locked, the next save of that document retries and reports the dated file on success.
- Fixed: A queued **Overwrite** cancels if another plan starts while it checks recorded profiles.
- Fixed: When a Vanilla landscape copy and one plain texture need the same path, the plain texture wins. You can update your export or approve **Overwrite** as usual. The skipped copy reports the conflict once even if the plain texture fails.
- Fixed: An automatic PBR folder prefix on one set leaves duplicate warnings for other sets intact in Vanilla exports.
- Fixed: Suggestions for a mistyped `--set` field respect the settings group and scope, even with filenames like `rock.color.png`. Only `file:` offers `helper.*` fields.
- Fixed: Two quick Redos that reuse a set name still tell you when the borrowing set loses a shared file.
- Fixed: A fill box keeps your draft when planning finishes, you select text or you switch windows. Enter checks the last keystroke. Leaving the box empty or with invalid text cancels any earlier arrow steps.
- Fixed: After a failed Mode switch, the bulk **Relative to** list uses the same slot names as the **Size** heading.
- Fixed: Copy settings checks the DDS tag and format against the selected Mode when it also changes texture type.
- Fixed: After a failed Mode switch, the bulk Undecided card offers and applies texture types for the selected Mode.
- Fixed: A delayed packing recipe change only reports a name clash when two sets claim the name.
- Fixed: Large projects respond faster when you edit mapped sets, paste CS PBR settings across sets or filter exported files by warnings.
- Fixed: Review is more responsive with many Undecided textures.
- Fixed: For PBR sets with a saved output name and an automatic match, Vanilla and Complex Material copies keep their source folder. Earlier copies stay on disk.
- Fixed: Reload and Undo report a lost share only for a set that previously shared the file.
- Fixed: Set cards update faster after edits at the start of a long chain of shared textures.
- Fixed: Undo keeps the old format and leaves Redo available when a preset alias changes the automatic texture type after a format correction.
- Fixed: Obsolete automatic RFAOS entries stay out of `sdc-project.toml` when you undo and reapply **Restore crash edits**.
- Fixed: If you pick Skin albedo, Diffuse, then Skin albedo before planning finishes, undoing the last two picks keeps your fills.
- Fixed: Undoing a duplicate, a move and an input rename leaves a previously clean project free of unsaved changes.
- Fixed: Reloading project files dismisses the crash-restore notice when it clears the Undo step.
- Fixed: **Clear read-only flag** keeps Undo, Review and queued exports unless it retries a failed load while idle with no unsaved edits.
- Fixed: The incomplete-scan warning stays until Tessalith finishes reading shader data and texture paths from the scan, even if an edit interrupts the refresh.
- Fixed: If planning fails after a Mode change, **Format** and **DDS tag** follow the selected Mode in the set editor, texture settings and bulk edits.
- Fixed: After a failed plan, stepping a fill away and back with the arrow keys and leaving the box applies the displayed value. Esc cancels.
- Fixed: After resetting **Enable parallax** on a loose complex material, the reset button disappears even if planning fails.
- Fixed: A packing recipe switch waiting for a fuzz map keeps a fill added during the wait, even if another file extension has an older fill.
- Fixed: If a packing recipe switch would use another set’s packed texture name, Tessalith refuses the switch and keeps both sets’ fills.
- Fixed: Ctrl+Z and Ctrl+Y on **Restore crash edits** include the export folder, **Export without review** and target mod. Later choices stay in place.
- Fixed: After a successful repair, **Not written** clears a records entry that waited only for the removal of an old path spelling.
- Fixed: During export, Reload asks you to try again when the export ends. A change to `sdc.toml` detected on returning to the window is checked again then.
- Fixed: If another crash moved restored edits to a dated file, Save keeps and names that file. Reopening won’t restore those edits over the save.
- Fixed: A crash recovery with the same final comment as `sdc.toml` no longer triggers an unsaved edits warning when the saved file lacks a final line break.
- Fixed: `sdc convert` and `inspect` give one `--set` example when a type or alpha question has a usable suggestion. Blocked alpha loss names the settings to check. Partial `--set` fields get completions, and `convert -o` help explains where to keep `_sdc`.
- Fixed: Changing or clearing a normal’s input alias lets it leave its automatic PBR type. Locked and manually chosen types stay. One Undo restores the alias and type.
- Fixed: The extra-map warning finds a kept DDS under its input alias and points to the unused texture when a PBR fuzz set has two files with the same output name.
- Fixed: `sdc export` stops before writing when a mesh makes a set a landscape and neither competing detail map can be read.
- Fixed: The 3D preview stays responsive while loading a skin’s `.csskin.json` from a slow drive or archive.
- Fixed: `sdc nif info` shows the vertices and triangles of a skinned SE shape instead of 0, and none where its skin partition is damaged.
- Fixed: `sdc nif check` and the Meshes view warn about "External_Emittance does not match BSX ExternalEmit" only once per mesh, when a lighting shader has the flag and BSXFlags do not; no fix clears the bit any more, a mesh without BSXFlags gets a fix that adds them, and the help no longer says that every finding has a fix.
- Fixed: while a new scan still reads the plugins, another window no longer pairs the new meshes with the records of the scan before; the plugins count as not read until the scan has read them.
- Fixed: Review lists both hair JSON files when two packed normals with similar names are hard links in the same folder.
- Fixed: Review lists a removed texture’s hair JSON when export may report a failure because another program replaced the DDS.
- Fixed: When export changes a packed hair normal to an ordinary normal, it warns once if an unrecorded JSON still says `normal_flow` is true, even after a case change.
- Fixed: After a case change, exporting one hair set clears its old packed flag even when another set has a hard link to its normal in the same folder.
- Fixed: Review and export spend less time checking packed hair normals in a large export folder.
- Fixed: Editing a normal map’s helper on disk marks the roughness or gloss map that bakes from it as changed too.
- Fixed: After a failed or cancelled read, Problems no longer offers to remove working `[files]` entries of packed maps and their sources, moved and shared ones included. It still names stale ones when packing is off.
- Fixed: Roughness and gloss bakes use the filled normal map even when a helper enlarges it. This fixes incorrect mips and false “size changed since planning” errors.
- Fixed: When a rule switches HDR to BC7 without setting a DDS tag, the preset editor shows the inherited tag and lets you correct it.
- Fixed: Dragging a set over other cards is smoother in projects with many sets.
- Fixed: If a dialog or close request interrupts a folder switch, Messages names the folder that didn’t open.
- Fixed: Opening a folder from Recent or the folder picker now takes in the text you’re typing, including in a popped-out window, before asking about unsaved edits.
- Fixed: Copy settings skips BC7 weighting while the source still needs a successful plan.
- Fixed: `sdc export --dry-run` flags a blocked record for new hair and CS skin JSON and for a borrowed copy whose source will be encoded again.
- Fixed: If Windows cannot start a scan, texture filters keep working with the last settled scan.
- Fixed: If Windows cannot start a texture lookup for one locked slot, other slots keep loading.
- Fixed: After an Advanced Skin pack fails in No set, its fuzz map stays visible, its settings still match and you can clear a share in another set.
- Fixed: a cut-off BSA is reported as a corrupt archive, and `sdc bsa list` and `extract` exit 2 for it instead of 3.
- Fixed: Create refuses a read-only archive it would replace or remove before asking or moving anything, and `sdc bsa create --overwrite` now says `planned to replace or remove`, since a later step can still fail.
- Fixed: when Create keeps an archive that isn't Tessalith's and unrecorded plugins of the matching name (`.esp`, `.esm` or `.esl`) lie beside it, the warning names them.
- Fixed: After a plan fails, you can try again in the set editor by picking a setting, even the value still on screen.
- Fixed: If **Fix path** can no longer find the set after an edit, it names the missing set and leaves the selection alone.
- Fixed: **Files** labels **Also** outputs. Clicking one follows its source, including any face of a cubemap. A helper opens **Helpers**. A failed packed texture that a helper belongs to opens its own set.
- Fixed: **Also** files and main export files with the same name have separate warnings, marks and counts. Set your marks on **Also** files again.
- Fixed: When the scan says the plugins haven’t been read, **Problems**, **CS PBR records** and **PBR Landscape** no longer say that no texture set uses the texture.
- Fixed: When this window reads new scan results from another window, automatic picks and the **Tag as grass** hint update even after a stopped scan. If the read fails, **Problems** keeps the warning.
- Fixed: Leaving Skin albedo or choosing Auto after Advanced Skin keeps an RFAOS recipe you picked yourself.
- Fixed: When Skin albedo needs a fuzz map to switch recipes, the fills follow after planning. A later edit gives the switch its own Undo step.
- The 3D view and `sdc nif render` draw skin with the detail map of your installed Community Shaders, where the `.csskin.json` names none. Without one they draw no detail, as before. Scan your mods again to pick it up.
- Changed: The tiles of a folder with many large DDS files load faster, and opening another folder stops the old ones.
- Fixed: `sdc export` beside a `tessalith.exe` that Windows can’t start says so at once instead of waiting on a Windows error dialog.
- Fixed: After a new scan, the XPMF Editor IDs and Exclude editor IDs lists show suggestions from that scan.
- Changed: The PGPatcher JSON editor stays quick in a project with hundreds of sets.
- Fixed: When two helpers share a filename, the export summary shows their full paths and each skipped target.
- Fixed: Also export lists separate files and links whose names differ only in case from an output it wrote.
- Fixed: `sdc convert` keeps the same `textures` layout across Also folders and repeat runs without moving existing outputs.
- Fixed: If Tessalith’s records for the PBR files are lost, the export list no longer marks a locked Vanilla copy as failed when it can still be current.
- Fixed: The export list flags an unreadable Vanilla copy when a changed PBR source requires Tessalith to read it.
- Fixed: A read-only `_sdc/manifest.lock` lets an export finish when its textures and Vanilla copies are up to date.
- Fixed: Export stops before replacing a texture if `_sdc/manifest.lock` is a broken link.
- Fixed: when another program makes a NIF at your edit's export path while the textures export, the Files tab lists it under **Not written**, where you can choose to overwrite it.
- Fixed: Scroll bars stay visible in Settings, Presets and the JSON editor. Narrow windows leave room for the Base preset, JSON fields and Review’s Also folders.
- Fixed: When a shared fuzz map is the only sign of PBR, the borrowing set explains why the automatic Default shader ignores it.
- **Problems** now warns: "The latest mod scan has no complete results: automatic grass, shader and alpha picks and maps from texture sets can be wrong. Let the scan finish, or scan your mods again, before you export".
- Fixed: When sharing a fuzz map leaves a PBR set without its `_f.dds` or a skin set with the default mask, the plan names the other set and explains how to supply the missing map.
- Fixed: When a rule converts a fuzz map for a set that uses Glow, the plan names the DDS file that Glow ignores.
- Fixed: Vanilla and CM diffuse recipes clamp linear EXR colours before converting to sRGB and enlarging the albedo. `if-changed` rebuilds Tessalith’s outputs derived from float albedos once.
- Fixed: `sdc uv` leaves uncovered texels clear around slanted triangles that wrap across many tiles. Extreme repeats still use the wrapped bounding box to keep the command responsive.
- Fixed: `CHAN-NOT-GRAY` checks the channels selected by the swizzle, including alpha. Each file is analysed again on its first plan after the update.
- Fixed: When two sets derive the same file, the failure belongs to the refused set in the export results and `--json`. If both paths are taken, the Files tab, Markdown report and `--verbose` show the set and recipe.
- Fixed: When a nested `textures` folder changes where other files export, the project warns once and names the missing prefix.
- Fixed: `sdc convert` refuses incompatible game path prefixes before writing any files, including when you mix files and folders.
- Fixed: after a plan fails, clearing a slot another set shares through yours waits for a successful plan if the project settings or input list changed or couldn't be checked.
- Fixed: adding a target to an automatically packed fuzz map keeps the green channel of `_rfaos`. Undo restores the automatic recipe and targets.
- Fixed: picking a channel source or switching Re-encode on or off leaves a shared `[files]` entry intact when two files differ only by extension.
- Fixed: renaming a set warns you when a preset suffix or a landscape detail map still reserves the name of an emptied set.
- Fixed: a set sharing a texture now follows it when a type change moves it to another slot, or when its packed file's maps move to another set. Where it can't follow, or the file is renamed or deleted on disk, a message names the sets that lost it.
- Fixed: saving an input rename brought back by crash recovery now asks about both project files when another window changed `sdc-project.toml`, so a set's settings don't stay under the old name.
- Fixed: in a set without a diffuse whose maps lie in different folders, a switch of the packing recipe now keeps the recipe and the fill values.
- Fixed: with MO2's overwrite folder outside the instance, the Meshes list no longer says its scan was of the folder that holds it.
- Fixed: `sdc nif set --clips` no longer writes new text keys, with only `start` and `end`, over a clip whose text keys can't be read. It names the clip and the reason, and writes nothing.
- Fixed: when two shapes of a mesh have the same warning, each Problems row now names its shape, and a click on it selects that shape.
- Tessalith reads and analyses new and changed textures in about a quarter less time. The results are the same.
- Fixed: the result of **Pack…** gives archive sizes as **Create** and `sdc pack` do (1.5 GiB, not 1536.0 MiB).
- Fixed: the Ctrl+K palette no longer lists a **Messages** row that does nothing while the Messages tab is unavailable.
- **Subsurface** is now a tick under **Features**, like the other features. Its group shows only while it is on (or still holds a colour or opacity), with **Type**: Standard or Foliage.
- With **Subsurface** set to Foliage, **Hair** and **Multilayer** are now greyed out, as they are with Standard.
- **Turn off subsurface** in Problems now turns off Foliage too.
- Fixed: the helper panel no longer offers a fuzz map the green channel of `_rfaos` where packing would then refuse it.
- Fixed: The set preview encodes up to two textures at a time to limit memory use on large sets.
- Fixed: Checking a pixel in the texture preview no longer decodes the whole mip on the window thread.
- Fixed: short and `Data/` paths in XPMF profiles keep PBR normals at BC7 by default and get the same preview and export checks as full paths.
- Fixed: a `_cnr` map no longer switches on Multilayer over Foliage. Problems and the PGPatcher JSON editor flag the same conflicts as for Standard.
- Fixed: Advanced Skin `.csskin.json` points to the exported controls map even when a texture set record moves it to a deeper or shallower folder.
- Fixed: **Old names** leaves out textures that XPMF profiles still use, even when the profile omits `.dds` or the project has no `textures` folder.
- Fixed: when both Subsurface switches clash with Hair or Multilayer, the suggested TOML edit names both switches.
- After a scan that was cancelled while it read the plugins, Tessalith no longer says that no texture set uses a texture, that no plugin record uses a mesh, that the target mod isn't in the scan, or, in the hint of **Tag as grass**, that no grass record names a texture. Scan again to get the records.
- An open path list no longer filters every scanned path each frame.
- Fixed: The PGPatcher JSON editor keeps the colour you’re typing when the field moves to another row.
- The JSON editor's path picker lists the latest scan's paths, not sometimes the previous scan's.
- The **Browse** lists of the Advanced Skin preview say when they show only the first 200 matches, and no list says so for exactly 200.
- A drive that doesn't answer no longer freezes the Archives view or holds up closing it; Pack and Create say "Checking the folder…", with Cancel, while they wait for it.
- Planning a large project does less work: after one edit, after Cancel, and with many opacity maps, unused raw maps or renamed sets.
- If a recorded XPMF profile or PGPatcher JSON can't be read on the first check, Export names the file before a PBR normal can lose its blue channel. `sdc export` and `--json` give the same fix.
- Fixed: Returning to the window while Tessalith plans keeps the Changed on disk marks for files edited after the plan read them.
- Tessalith checks recorded XPMF profiles and PGPatcher JSON files when you return to the window, open **Review** or ask to export. A waiting **Overwrite** checks when it can start.
- **Export set** and **Export group** honor **Export without review** when only the check of recorded files is pending.
- Opening or reloading a project forgets the recorded XPMF and PGPatcher files of the one before. If their check fails, an open dialog stays in place and **Messages** reports the failure.
- Fixed: Open export folder checks the folder again just before starting Explorer, even after the window has been minimized.
- After an interrupted crash recovery write, Tessalith restores an edit whose partner is already saved, or else the last complete pair. Other edits that can still be restored are offered on a later open, and **Messages** names their files.
- Fixed: When two outputs share a path set by a record mapping, `sdc export` points to the mapping that controls it.
- Fixed: Old names stops checking JSON files and replacement textures when a newer check is waiting.
- Fixed: The 3D preview filters BC5 and RG8 normals before rebuilding blue on TruePBR shapes (including built-ins) and Advanced Skin faces and bodies, even on shared maps.
- Fixed: Screen readers name each reset button after its setting, both for one texture and for a selection.
- Fixed: Problems warns when a shared map differs from the lending set’s PGPatcher entry and offers to share the other file when possible.
- Fixed: After a restart with all scan sources disabled, the set and Problems no longer say that no mesh uses the diffuse.
- Fixed: Review lists a removed hair normal’s JSON once when the DDS is gone and the records differ only in case.
- Fixed: `sdc export --dry-run` no longer reports a path conflict between two spellings of one hair JSON after its DDS is gone.

### `sdc nif` tells what it passed over

- `check` reads the geometry and the node tree: corners past the vertices, numbers that are no number, loops in the tree and shapes `render` could not draw are errors; scale 0, a wrong bounding sphere, flat normals or UVs, inside-out shapes and more are warnings. `set`, `copy`, `remove`, `node`, `order` and `convert` refuse a change that adds such an error, unless `--allow-errors`.
- `check --textures` lists the textures that are not found.
- `diff` pairs blocks by name first and place, not only by number, tells bone weights per bone, and tells which arrays of a shape differ. In `--json` that is a new change, `geometry`, also among the changes of `set`: a block can have two entries (fields and geometry), and a removed block has its number in the old file, every other entry the number in the new one.
- `export` says which triangles it leaves out and which positions are no number (`notes`).
- `info` says the node above each node, where there is collision, and the counts of LE shapes.
- `set --npz` with a file that fits no shape ends with "nothing applied" (exit 1).

## 3.7.1

### Main

- A bug-fix release: Pack and Create no longer delete or replace each other's archives without asking. Nothing else changes, and no texture is analysed or written again.

### Common

- Fixed, data loss since 3.3.0 (when `sdc bsa create` and **Archives > Create** arrived): packing and creating under one name into one folder could delete or silently replace each other's archives. `sdc pack` or **Pack…** removed the `<Name>.bsa` that Create had written (meshes, scripts and the rest, with no copy kept, also with `--keep-main-bsa-free`) and replaced Create's textures archive; Create with `--overwrite` or **Replace** could remove Pack's textures archives. If you used both under one name, check that your archives are all there and rebuild what is missing.
  - Neither now removes or replaces an archive of the other without your consent (`--overwrite` for Create, **Replace** in the window). `sdc pack` stops at an archive of Create's under a name it wants to write; **Pack…** asks, or refuses when the file is not the one Pack recorded. A loader plugin stays while an archive needs it.
  - The same holds for two names that overlap in one folder: `X` can write an `X1 - Textures.bsa`, which is also a file of the name `X1`. Once Create has written such a name, Pack under the other name asks or stops there every time.
  - Archives that an earlier version packed or created are never removed, and a warning names them. Pack still replaces one that holds only `.dds` files under `textures\`, and says so. A rebuild records who wrote it.
  - Older versions of Tessalith refuse the new pack record in `_sdc`, so 3.7.0 and older can't pack or create under that name in a folder 3.7.1 has written to.

## 3.7.0

### Main

- With Community Shaders 2.1.0, PBR and Advanced Skin normals are BC5 by default. Rougher roughness mips, a hair normal that carries its flow, and a fuller 3D view.
- New commands `sdc export`, `sdc nif` and `sdc png`. Settings Tessalith can't use are skipped and listed, not refused, and many exports and editors are fixed.
- Before your first export, read **After you update** under Engine, and the skipped settings under Common.

### Engine

- **After you update.** The first open of a project analyses every source once more.
  - A plain export writes again: PBR and Advanced Skin normals that move to BC5, and the files named as written again below.
  - Roughness, gloss, menu and sky art and RDO outputs of 3.6 are kept at their paths until you ask for them.
  - For a project saved in the GUI, use **Re-encode every output**, or run `sdc export <project> --ev` (with `-o <folder>` if no export folder is saved; with **Also export**, the folder the three folders go in).
  - If you made the files with `sdc convert`, repeat your own command and, for this one run, give it `--on-existing if-changed --ev` in place of its `--on-existing`, `--ev` (or `--encoder-version`) and `--property` options.
  - Some files get a new name or place, and the old ones stay: see the PBR, packed, several-mods, **Also export** and `textures` folder entries below. Before you pack, check **Old names** in the **Files** tab and the old folders, and delete only what you're sure no mesh, plugin or other mod uses: the list can miss files.
  - Check by hand: a colour typed as 0 to 255, rows marked for an **unreadable file**, and the settings listed under Common as skipped or ignored. Scan your mods once more for `.csskin.json` files.
- **A PBR normal under Community Shaders is BC5 by default, and needs Community Shaders 2.1.0 or newer: an older one shows those surfaces almost black.** This holds in an Advanced Skin set, and in a PBR set for a file under `textures\pbr\`.
  - Normals that move to BC5 are written again at the next export; a format you chose stays. To go back, set **Format** to BC7 for the type in your project or preset.
  - It stays BC7 where something that reads the normal needs blue (another set's shader, an XPMF profile or a coat slot), where **Alpha** keeps a varying alpha (anything but **Remove**), and with **Normal base level** on Keep.
  - The default can switch to BC5 at the next export once nothing needs blue. If an XPMF profile or PGPatcher JSON on disk still reads blue, export its set to replace that file, then export the normal again. A file left in place keeps the normal at BC7.
  - A BC5 or RG8 you picked for a PBR normal that an XPMF profile or a coat slot also reads is now blocked: those shaders take blue as stored.
- **New texture type Hair normal + flow** (`hair_normal_flow`): one `_n.dds` with the normal in red and green and the flow in blue and alpha. It needs Community Shaders with PR 3538 and PGPatcher with PR 905, neither released yet.
  - Tick **Helper** on the `_flow` of a Hair set and pick **Hair flow** (`helper.role = "hairflow"`); the `_flow` then gets no DDS. [How to pack one](docs/wiki/Texture-Packing.md#pack-a-hair-flow-into-its-normal)
  - The GUI and `sdc export` write `foo_n.json` beside a Hair set's normal, once Tessalith has written the DDS files and they still match its records. With a packed flow, `normal_flow: true` makes that PGPatcher take a `_flow` map out of slot 7 and turn Back Lighting off; with a separate flow (a relative ASCII `.dds` path), `flow_map` makes it replace slot 7 and turn Back Lighting on.
  - When you pack a flow or drop it, an old `foo_flow.dds` in the mod can still be found by name: see the rule on old files under **After you update**.
- **Roughness and gloss are rougher in smaller mips; mip 0 is unchanged.** The roughness gained from bumpy normal maps is stronger (up to `mips.bake_clamp`), on `_rmaos`, `_rfaos`, `_cnr` and a complex `_m` with **Variance bake** on.
  - A `_cnr` averages coat roughness, and complex `_m` gloss keeps mixes of shiny and rough areas rougher. The smallest mip of an `_m` is unchanged.
  - Older files still at their paths are kept. A project saved in the GUI: see **After you update**. For `sdc convert`, take your usual `sdc convert` command (same folders, `--recursive`, `--output` and settings) and, for this one run, give it `--on-existing if-changed --ev --property rmaos,mips --property skin_rfaos,mips --property coat_normal,mips --property complex_material,mips`, in place of any `--on-existing`, `--ev` (or `--encoder-version`) and `--property` it already has. This covers every older file of these four types with more than one mip or no recorded mip count, also where its bytes stay the same.
- RDO prices textures with the archives' new compression. An older RDO output is kept: see **After you update**; for RDO alone, add `--property rdo` to your own `sdc convert ... --ev` command.
- A block-compressed texture without mips (menu and sky art) is written at a multiple of 4, such as 1004x604 for 1002x602; Direct3D 11 can't load other sizes. `format = "rgba8"` keeps the exact size.
  - Older `ui_sky` and `hdr_sky` files are kept: see **After you update**; for them alone, add `--property ui_sky --property hdr_sky` to your own `sdc convert ... --ev` command. A file of another type without mips counts as up to date: if its size isn't a multiple of 4, delete the DDS and export again.
- A JPEG or TIFF with an orientation tag (a phone photo, say) is now turned as the tag says, and its size follows. A turned normal map has its pixels turned only, not its vectors.
- Fixed: a TIFF with premultiplied alpha was read as straight alpha, so soft edges came out dark.
- Fixed: a folder named `Sky` or `Interface` above `textures` took the mipmaps from every texture in it.
- A plain export writes these three again: orientation 2 to 8, premultiplied TIFFs with partly transparent pixels, and files whose mip settings change. If the picture only fills a helper channel or is a face of a six-file cubemap, use **Re-encode every output**.
- Fixed: a texture under a second `textures` folder took the edge setting of the meshes of another texture. Where that changes it, the file is written again.
- `LOSS-ALPHA-SWIZZLE` warns when Tessalith removes on its own a non-opaque alpha made by `channels.swizzle`, not for a PBR normal or a grayscale map taking alpha as data. The files are the same.
- Fixed in the roughness bake:
  - with **Straight alpha** on for an EXR normal, roughness got rougher in the distance where alpha was below 1; those files are written again;
  - a bake is written again once if `mips.levels = "none"` changes the normal map's size and that map has to be stretched to fit the baked file at either size;
  - if you set such a normal map back to `full` before your first 3.7 export, the old bake is kept: use **Re-encode every output**;
  - a complex `_m` with `mips.bake_clamp` of 0 or less, or above 1, fails with `CFG-INVALID`, as the other baked types do.
- **A packed file is named after its own set's diffuse.** A set whose first map was moved in from another folder wrote its `_rmaos`, `_rfaos` or `_m` under that map's name; it now goes beside the diffuse (`south/old_ear_rfaos.dds`).
  - Only a set you changed in the GUI can get a new name: one with a map or another diffuse moved into it, or whose diffuse `[inputs]` reads under another name.
  - Check the `[files]` entries of these sets before you export, also where none is reported as unmatched: the key follows the diffuse's folder and input name (`a/slab_rmaos` can become `c/slab_rmaos`). Move the renamed file's settings to its new key; another set may now use the old key or write the old DDS.
  - If two sets' packed files now read one `[files]` name with settings (or in a project whose sets you changed in the GUI), one fails with `IN-DUPLICATE` (exit 1). Give one set another name with **Rename inputs**.
  - The old DDS stays, and `sdc pack` packs what is in the folder: see the rule on old files under **After you update**.
- Under Community Shaders, a PBR set without a PBR albedo now writes its own maps under `textures\pbr\`, when it writes a PGPatcher entry and no mapping places them. An ordinary diffuse stays where it was.
  - The first export copies a file it can verify as current and encodes the others again. The old files stay, and meshes you edited by hand keep reading them.
  - To choose the place yourself, use **Rename > Outputs** with *Whole path*. A PBR set with an output name saved by an older version moves under `textures\pbr\` too and keeps the name.
- A project folder that holds several mods refused every name in the **Input name** box and the Match picks. Such a project with input names now takes its PBR match key and `textures\pbr\` folder from them: the next export writes there, and the old files stay.
- **Also export** from the GUI writes the Vanilla and Complex material files of a PBR set to the source's folder, as `sdc` does, not under `textures\pbr\`, where no vanilla mesh reads them. The XPMF profile there names them there. [Where the files lie](docs/wiki/Set-Shaders.md#what-you-get)
  - A **Rename > Outputs** name or a match you typed holds in all three folders, also for `_m` files; the Vanilla and Complex material folders leave out `pbr`.
  - The next export copies the files it can verify as current. The old files stay, listed under **Old names** (the rule is under **After you update**).
- A project inside a `textures` folder whose export or Also folder makes another `textures` folder in the project keeps one layout. The old files stay.
  - Example: project `MyMod\textures\armor`, export folder `textures\armor\textures\build`: `build\x.dds` of a later export is written at `build\textures\armor\x.dds` again.
  - With `armor\textures` as export folder and an Also export elsewhere, `armor PBR\x_n.dds` becomes `armor PBR\textures\armor\x_n.dds`.
- Under `if-changed`, a renamed output is copied from its old file when Tessalith can verify that one as current, and encoded again otherwise; the old file stays. An edited or unrecorded file at the new path is kept and listed. [When](docs/wiki/Validation-and-Output.md#re-runs-and-if-changed)
- BSAs that Tessalith packs use a new compression: files unpack about 10 % faster, are about 0.8 % larger and take about 1.5x as long to compress. Older archives of its own are still recognised, while unchanged and with the `_sdc` folder beside them.
- Fixed in which files an export writes and keeps:
  - an export could write into the target mod through a link or junction on the way; it now stops and names the folder, also when the target mod can't be resolved;
  - it could replace a DDS of your own project through a folder link back into it, after you chose to overwrite; that file now fails;
  - in a project opened inside `textures`, a record of 3.6 or earlier with a `textures` folder in its relative path can name two files; both are now kept under **Not written**, also if the export folder is now absolute, so check each file before **Overwrite**;
  - a folder named `manifest.lock` in `_sdc` made it replace a DDS it couldn't record; it now stops first;
  - a hard-linked copy of an export folder shared its record file; each folder now gets its own;
  - in a project on a folder inside `textures`, **Rename > Outputs** paths to another folder were listed under **Not written** at every later export;
  - `wall_n.png` in a PBR set and a `wall_n.png.tga` beside it: neither was written;
  - an image saved again during conversion could be recorded as made from the old one; it now fails with `source changed since planning; re-run`;
  - a map set by hand and shared to another set was reported in its own set as a second map, when the other set's packing failed;
  - a `no_set` entry that names two files (`rock.png`, `rock.tga`) took out only the first;
  - a detail map in a numbered set such as `rock_01` could move to the set `rock`.
- Fixed in packing:
  - a map set to fill `rmaos.r` was not used when its set packed `_rfaos`, and the other way round; R, B and A now mean the same channel in both;
  - a type change between `_rmaos` and `_rfaos` could lose the packed texture's fills; **Undo this change** brings back a removed fill;
  - with `packing.recipe = rfaos`, a type change off Skin albedo moved the fills to an `_rmaos` that was never built;
  - a change to or from Skin albedo right after **Clear recipe**, or its Redo, could end in another packed output;
  - `packing.prefer = "raw"` failed in the GUI for a PBR set in `textures\pbr` with a finished `_rmaos` and loose maps;
  - a texture that follows slot 6 or 4 (`resize_relative_to`) could be written too small when that slot's packing failed;
  - a set without a diffuse with an old `output_name` wrote a packed file to another folder when a map came from one;
  - the reason for two aspect ratios could name `packing.prefer = raw` when it was `prepacked`.
- Fixed in shared slots and borrowed maps:
  - a set that borrows a slot from a set that borrows it from a refused file got a PGPatcher entry;
  - outside Community Shaders, a borrowed map was not copied over Tessalith's own file of that name, which was reported as edited outside it.
- Fixed in **Also export**:
  - it could make the Vanilla and Complex material files from default values when a map lost its place to another file;
  - into a relative folder it could list a file it had written as not written;
  - a set that isn't PBR lost its packed `_m` in the Vanilla folder when it shared a map of a PBR set;
  - a PBR grass set without `_n` now says it gets no complex-grass texture;
  - a PBR landscape set that was left out still got a `_p` in the Vanilla folder when it used another landscape's height map, and that set could lose its own;
  - **Export set**, **Export n sets** and **Export group** rewrote the XPMF profile in the Vanilla folder.
- Fixed: an XPMF profile of a project whose folder holds mod folders (`MyMod/textures/...`) named paths the game has no file at. Export the affected sets again to correct the paths Tessalith fills in; correct typed paths yourself, and check **Not written** for edited profiles.
- Fixed: a cubemap in one cross-shaped image with light, uneven unused corners failed as "looks like a picture, not a cross". A guessed cross is now checked as stored; an old cubemap counted as up to date stays unchecked (**Re-encode every output** checks it). `cubemap.layout` still says it is a cross.
- Fixed: with the export folder on a drive or share root, textures at the top of the project ignored a move to another set, a rename or a packed output path.
- Fixed: a colour typed by hand as whole numbers, such as `[1, 1, 1]`, was read as 0 to 255 and exported almost black. Write colours as 0 to 1, and divide a hand-written 0 to 255 colour by 255.

### GUI

- **The 3D view shows much more of a mesh, and the NIF editor plays it.**
  - **Play** in the NIF editor moves doors, levers and lids (pick a clip under **Clips**); a mesh still opens as stored.
  - Effect shader shapes (smoke, glow, flame) and particles are drawn; particles move on **Play**, ribbon trails are not drawn. **Effects** in **View ▾** turns both off.
  - **Collision** in **View ▾** shows it: blue stands still, orange follows a moving part, green is moved by physics, purple is a trigger.
  - Skin shows Community Shaders' Subsurface Scattering, and the view uses its 2.1.5 shaders (metal shinier, PBR snow darker). The mesh editor names the PBR flags **Thin surface** and **Foliage**.
  - A face or body skin is drawn with its `.csskin.json` (Advanced Skin): its values and texture paths, instead of looking for a `_rfaos` or `_wet` beside the skin. Maps you pick on the skin card still win. Scan your mods once more.
- **A new slot path that names one of your project's textures follows it** when the file moves or is renamed. For an older path, **Unlink** and pick it again.
  - If the project writes just one file of that name elsewhere and nothing is found at the path, Problems offers **Use {path}**; where a mod scan confirms it, Tessalith asks before writing the PGPatcher entry. Without a scan it only warns.
  - If a linked texture stops being written, **Unlink** it or choose another: the set stays out of the PGPatcher JSON, and `sdc export` stops even with `--accept-questions`.
  - **Link to a file in this set** links slots 1 to 8 to any file the set writes; a slot takes a path once the plan has finished.
- **Matching, preview and old files have one place each.**
  - One **Match** row under the name box replaces the **Matching** group and the match mark; **+** adds a match on any of the eight slots. On the next export, a renamed set's entry keeps `match1` to `match8` and names the renamed files in slot commands, not `match_diffuse` and `rename`. A PBR set offers no new `path_contains`.
  - A pick under **Match 2** to **Match 8** also names the set when a name is left without the slot's suffix (not for the cubemap, **Match 5**). If another set has that name, nothing changes. The **Match** row sets the match alone.
  - **That's intended** marks a set that matches nothing as ready, outside the PGPatcher JSON.
  - One **Preview** button replaces the **2D | 3D** switch and **✕ Close**; **Esc** turns it off. On a set's mesh, a click on a card's picture opens that texture's settings window.
  - After an export, the **Files** tab lists old files that have a new name or place under **Old names**. Tessalith doesn't move or delete them.
- **Not written** files can be marked for **Overwrite** while the export runs; **Undo** takes it back.
- A set's shader pick sets the type of the set's own diffuse unless it's pinned or its `[files]` entry is shared; a borrowed one stays as it was. **Auto** restores the previous type unless you've changed it since. A PBR set you give a regular shader leaves `textures\pbr` and the PGPatcher JSON.
- Problems: *{file} isn't read by the {shader} shader* offers **Change type to {type}** first, where there is one type to choose and the file's type can change.
- With **Also export** on, the target mod can't be a folder the export writes, lie in one or hold one.
- A type the target lacks is refused by single edits, bulk edits and **Copy settings**, with the reason.
- Every normal map but a model-space one has a **Green direction** row (DirectX or OpenGL).
- The set editor also lists a texture no slot row shows, such as an **Environment Map** mask, and fits the column without scrolling sideways.
- The command palette (**Ctrl+K**) opens **Textures**, **Meshes**, **Archives**, **Settings…** and **MO2…**, and **Enter** no longer runs a loose letter match.
- Smaller changes to the window:
  - the bottom panel keeps one height for all tabs, after a restart too;
  - **F1** scrolls and lines up; **Failed only** and **Has warnings** show counts;
  - long texture names are cut in the middle, unreadable textures say **Can't read**, and a missing **Recent** folder is grey;
  - a folder without textures says which types Tessalith reads; the window is at least 960 x 600;
  - **Ready** / **Not ready** show counts and turn each other off; long **Not ready** reasons show on hover;
  - grey, amber, red and link text reads better (at least 4.5:1);
  - the Textures filter **Not in a set** is now **On its own**;
  - the large preview keeps your selection; **Left**/**Right** step through textures;
  - **F2** on a set opens **Rename**; **Resize** stopped by the **Size floor** says so;
  - **Remove from set** and **Remove member** are grey for packed maps, and the **Deleted set** message goes when the delete is undone;
  - the menu and hover texts of single textures and unknown suffixes are corrected, and **Esc** closes the MO2 question.
- Fixed in projects, saving and crash recovery:
  - **Save** turned `sdc.toml` and `sdc-project.toml` with Windows line ends into LF ones;
  - after a crash, a backup that differed only in Tessalith's own records could hide real edits, and the next Save deleted both;
  - unsaved edits that can't be restored were deleted by the next Save; they now stay, with the reason;
  - a crash could lead to a Save that deleted unsaved edits you never saw; **Save** now removes recoveries this session offered or wrote;
  - a crash could bring back one project file's unsaved edits without the other's; new ones come back together, but check both files for a crash in 3.6;
  - **Cancel** while a folder opened after a crash left an **Undo** that deleted your backup;
  - unreadable recovery files each gave a message of their own;
  - **Keep open** lost an open dialog's ticks or values, and **Export without review** waited for a Save over one recorded type;
  - a `gui.toml` kept as `gui.toml.bad` whose save failed didn't say so.
- Fixed in `sdc-project.toml`:
  - unreadable values in its lists of what Tessalith wrote were replaced; they now stay;
  - a value leaving `[project]` took its comments along;
  - `sets`, `groups` or `pgp_sections` not written as `[[...]]` tables, or a `no_set` or `order` that is no list, were ignored; the file is now read-only until fixed (empty lists are fine);
  - a set listed twice in a group lost the second listing; two `[[sets]]` entries for one set: the first now counts everywhere;
  - hand-written quoted keys or tables could be hidden or deleted by an edit, a reset or a Community Shaders block;
  - a set edit refused because the file is read-only didn't say why;
  - a hand edit of `sdc.toml` while set changes were unsaved is read first, and an export no longer uses old settings;
  - a momentary lock on `sdc.toml` left the project read-only until **Reload**.
- Fixed in exports and Review:
  - Review's **Export** could write a file it didn't list, when a source or preset changed; it now writes nothing and shows the new list;
  - Review didn't notice a changed source of the second of two packed files with one name, and exported it;
  - an **Export** waiting for a plan ran after **Reload from disk**;
  - Review's counts and button (**Will be written (0)**, **Export 0 files**, a kept NIF edit) were wrong;
  - a press that a just-typed field turned into a new plan did nothing;
  - **Go to set** led to an empty editor, and a NIF row named the export folder with **Also export** on;
  - a **Cancel** between **Also export** folders still wrote the JSON files;
  - a kept PGPatcher JSON had no line in the details, and a deleted or linked file was called edited;
  - an export could keep its own JSON files or borrowed copies under **Not written**;
  - a record that neither file could take was reported as saved;
  - a second export in a project inside `textures` listed its own PBR files under **Not written** and left the sets out of the JSON;
  - in such a project, **Show in Explorer** could open a source and a cancelled export had no row;
  - an **Also export** folder named like a project folder could leave a set out of the PGPatcher JSON, or make **Show in Explorer** open a source;
  - the next export could close the window or open another folder;
  - an export with many packed sources slowed the window;
  - with **Export group**, a set with no textures of its own now writes its CS PBR files;
  - a `sdc-project.toml` that can't be read made **Export** use the app-wide folder; it now waits for **Reload**;
  - **Export this NIF** waits for it too;
  - a changed `sdc.toml` during an export could let **Overwrite** replace a hand-edited JSON;
  - a lost graphics device didn't say the job may have been interrupted;
  - sets left out of an export still gave Problems rows that stopped **Export without review**.
- Fixed in sets, names and slots:
  - a rename through the name box or **Rename inputs** could lose a set's PGPatcher or packed-file settings;
  - swapping two names could give each set the other's settings; **Save** now asks about both project files at once;
  - settings saved in another window after a rename were lost; **Save** now asks first;
  - a new input name that moved settings dropped comments, and a set made by a drop vanished when renamed;
  - the input name list kept showing an old refusal;
  - a DDS you keep beside its source stopped a new input name;
  - a slow press on a suggestion later renamed the set by surprise;
  - moving a set that isn't its group's first to a place outside took the whole group along; such a move now does nothing, and **Move to group** takes a set out;
  - dropping a set on its own group made an empty Undo step;
  - **Clear** on a slot after a failed plan could leave a sharing set without a texture, and **Unlock** did nothing for a hand-written `slot02`;
  - a **Replace** that another file filled instead now says so; long share chains no longer slow the window;
  - the refusal line under a slot stayed after you unpinned it or removed the file;
  - a cleared pinned slot showed no padlock;
  - blockers of a set with no files stood under Project;
  - **Map to target…** could write over the wrong file (`_msn` over `_n`), missed `_crn`, `_flow` and `_noise`, and said nothing uses `Ä` paths; map sets mapped before again;
  - **Map to target…** now says why a target folder can't be read, and lists the new target mod after a reload.
- Fixed in **Duplicate the source for this set**:
  - the copy could be another kind of map, or lose a type or input name;
  - its name could collide with another output or take over settings meant for another file;
  - Undo left its type recorded, or left the copy in the folder while another program held it.
- Fixed in per-file settings and undo:
  - an edit or reset of one texture could change another's settings (dotted set names, a shared `[files]` entry); it is now refused with the reason;
  - the **Texture type** of a packed texture could be picked or copied; its row is now off;
  - an edit right after a **Texture type** change could use the old type, and type changes and **Copy settings** were slow right after a preset change;
  - the bulk **Texture type** list and **Resize** note now show what will be refused or has no effect;
  - a pick of **Format**, a channel **Source** or **Enable parallax** right after another change could be ignored, and a ticked **Helper** box followed to the next project;
  - emissive colours copy the value the JSON gets; a mixed **Threshold** typed over is no longer read as 128;
  - an out-of-range setting was not named and opened no group;
  - a right-click on another texture no longer writes an unentered number there;
  - the helper panel offered channels that packing then refused, and a fuzz map the metallic one.
- Fixed in number boxes and typed text:
  - preset, complex material, CS PBR, skin and XPMF boxes applied each digit, took `inf` as the maximum, and rewrote values when left;
  - **Threshold** and **Strength** boxes made an Undo step per digit; **Esc** now keeps the old value, `inf`/`nan` are refused;
  - a recipe or cubemap number, or the JSON name, changed when you only clicked in and out;
  - text you had not yet entered was lost on a dropped folder, a popped-out X, or a **Save**;
  - a NIF editor texture path typed without Enter was lost, and number boxes rounded the value when left.
- Fixed in the PGPatcher JSON editor:
  - **Remove** on a hand-written dotted key could delete another setting;
  - **+1 more in Problems**, **Go to set** and **Show** could open nothing;
  - the mesh folder picker found nothing with a slash, and keys starting `match` or ending `_on` were hidden;
  - a glint edit or template left the PBR material object behind, or dropped unknown glint parameters and comments; **Sync Glint parameters** too;
  - ticking **Multilayer** or a subsurface mode left a zero in the texture set;
  - an empty colour table got the default colour silently; it is now left out and named;
  - a delete section: the button did nothing outside cs mode, its warning looked at the wrong textures, and a leading separator matched nothing;
  - **Copy JSON settings** and unticking a TruePBR or cubemap box did not always do what they showed;
  - the PBR Landscape card and CS PBR cards now say what they do without a scan or in a read-only file.
- Fixed in the preset editor:
  - **Revert** emptied a new preset, and closing the window dropped an unsaved one;
  - a packing fill of 0 couldn't be typed;
  - **Mode** picks could be lost, and a preset without **Target** kept the old mode's rows;
  - a valid **DDS tag** pick in a suffix branch was ignored; a branch of two rules took picks into the wrong one;
  - removing an alias deleted read-only rules; resets and rule removal dropped comments;
  - **Save preset** turned Windows line ends into LF; **Where these settings come from** left a setting out.
- Fixed in the preview, the textures list and the cubemap controls:
  - a BC5 or RG8 normal showed a white heatmap, a phantom blue channel on `_flow`, or HDR transparency as opaque;
  - a preview stayed tiny after the small mips, **1:1** was too large above 100 % scale, and **Heatmap** kept its picture in memory;
  - a kept cubemap DDS could be tiled, and **Lens** did nothing on cubemaps and was squashed near the edge;
  - cubemap **Filter** listed filters it never uses, and **Edge** was greyed under Box though enlarging uses it;
  - the set preview missed new meshes after a scan, or kept an old picture of a file dated before 1970;
  - **Sort: Status**, **Used by** and the **Failed** and **On its own** pills listed the wrong things, **Open in Textures** was missing for a kept DDS, and **Clear filter** scrolled to the old matches.
- Fixed in keyboard, windows and screen readers:
  - Ctrl+S, Ctrl+Z, Ctrl+K and other shortcuts did nothing in popped-out windows, and Ctrl+C could copy a label;
  - a new export folder or dropped folder could act behind a dialog or your current window;
  - keyboard focus was lost after hiding a column, or in **Search** after a file change;
  - **Enter** or **Space** confirmed an undecided alpha question, or could swallow a click on a button;
  - with no folder open, the command palette said **Export** was off while the header offered it;
  - **Enter** in a fresh **Move to…** moved the set to position 1;
  - screen readers could not tell the reset or **Show in Explorer** buttons apart;
  - a message could vanish at once, and Tessalith closed when Windows couldn't start a thread;
  - the drop line was drawn over the set's own place, and **Clear** looked enabled when it could not work.
- Fixed in layout and speed:
  - the bulk panel cut its notes, a narrow column reset its width, and **Mesh path contains** and **Rename** were too narrow;
  - a long output path widened the set editor;
  - the window was slow with hundreds of textures in a set, many undecided ones, or meshes of many PBR sets.
- The hover of **Model-space specular** (`msn_specular`) calls it a specular mask, not glossiness.
- **Show in Explorer** now selects a file whose path has a space.
- Fixed in Archives and Pack:
  - a recovery report scrolled out of view could be missed on close;
  - extract details overflowed in a short window, and Shift+Tab flashed on **Extract**;
  - **Pack** and **Create** held the window while sizes were read, and when putting your old file back failed they didn't say why;
  - **Create** read every archive whole and couldn't be cancelled, and now names the packs that list a file and that the game still loads kept archives;
  - a Unix socket in the folder stopped **Create**, or was listed as left loose;
  - **Pack** stopped part way on a read-only file, missed loose copies, and reported odd sizes and names;
  - **Pack…** now takes **Name** and **Destination** from the folder you picked, and asks before replacing earlier archives if you change either. With both defaults it can still replace that folder's own archives without asking;
  - a Pack window hid behind a recovery report, and **Stop the export and close** could close past one.
- Fixed in mod scans and Meshes:
  - a failed, stopped or cancelled scan left stale or "no mesh uses" answers, also in a second window;
  - **Problems** and the set editor showed old results after a scan;
  - a scan missed MO2 folders and mods with non-ASCII names, ranked a missing plugin's archive as active, and dropped unreadable JSON silently;
  - **Scan a folder…** on a missing folder emptied its results; **Cancel** did nothing, and an unreadable folder lost its results;
  - the **Browse** filter found nothing for two words, and the scan paused while looking for grass textures;
  - the Meshes list stayed empty, **Show in Meshes** hid other mods' meshes, and a paused scan showed all textures missing;
  - a scan that could not start because PGPatcher was running left the answers from the meshes before;
  - a damaged or hostile plugin or BSA could use up all memory during a mod scan and end the app;
  - failed loads of MO2 instances, skin picks or archives now say why.
- Fixed in the 3D view:
  - parts of clothes and armour stood apart, and hidden shapes are no longer shown, as in game;
  - skinned meshes from mods, heads, eyes, *Projected UV* meshes, *Tree Anim* leaves, and shapes without a skeleton were left out;
  - vertex colours and alpha were ignored without the *Vertex Colors* flag, and textures repeated despite *Texture wrap*;
  - decals flickered or vanished, one huge shape blanked the view, and a broken mesh could stall for minutes;
  - heat haze showed as a solid card;
  - paths with letters such as `ä` or a doubled separator were not found;
  - a skin-card map could get the wrong colour space, damaged textures were named by a code word, and a shader failure left shapes out until restart.
- Fixed in the NIF editor:
  - closing the window lost a NIF edit that couldn't be saved;
  - approving NIF edits with no project while minimized could end the app without writing them;
  - a NIF from a newer version with an unknown step now says so;
  - editing a controller also changed an effect shader or child node that shared the keys; **Start is after stop** showed on every clip mesh;
  - **Animated** was locked and ticked wrongly, a bad character wiped your text, and **Fix** changed the wrong shape;
  - a curve click jumped to the wrong time, and warning buttons opened the wrong shape;
  - the Advanced Skin preview showed an old picture or no wetness map;
  - the load order line now names the mod the edit loses to;
  - a revert could block the next export, and an unsaved edit record stayed listed as not written.
- Fixed: a network share that no longer answers froze the window; **Open export folder** and **Pack…** wait for it.
- Fixed: **Open folder…** froze the window, and startup was slow, with a network drive or recent archive that doesn't answer.
- Fixed: **Open folder** in Problems could open a missing path, and the export summary listed folders twice or not at all.
- Fixed: the advice for two files on one path named a `rename` that a set with a stored output name doesn't use.
- Fixed: marking one **unreadable file** row as intended hid every other one, later ones too. Make those marks again.
- Fixed: an extra-map row could not tell a kept DDS from another file of its output name.
- Fixed: the window hung while the menu of many selected ungrouped sets was open.
- Fixed: **Re-encode** of several DDS files that make one output wrote neither.
- Fixed: **Problems** never warned that an output replaces a target mod file in a project inside `textures`.

### CLI

- **`sdc export <folder>` writes a saved project's textures and JSON files**, as the GUI's **Export** does; `sdc.toml` and `sdc-project.toml` stay as they are, and so does `sdc convert`. Mesh edits are not exported, and a project inside its target mod is refused: use the GUI for both. [How to use it](docs/wiki/CLI-Reference.md#sdc-export)
  - Open questions stop the export. With `--accept-questions`, undecided textures are left out (exit 1), and a set that matches nothing stays out of the PGPatcher JSON. Also `-o`, `--dry-run`, `--overwrite-foreign`, `--ev`, `--verbose` and `--json`.
  - Keep `sdc.exe` and `tessalith.exe` of one release together, in a folder only you can write to: `sdc` runs `tessalith.exe` without a window.
- **`sdc nif` works on meshes**: `info`, `check`, `diff` and `dump` read them, `set` changes fields, `render` draws them, `convert` makes SE meshes from LE ones, `collision` makes collision, and more. It never changes the input. [How](docs/wiki/CLI-Reference.md#sdc-nif)
- **`sdc png <PATTERN>...` writes the picture in a DDS as a PNG** (EXR for HDR), to check a result by eye; a DDS inside a project needs `--out`. [How to use it](docs/wiki/CLI-Reference.md#sdc-png)
- **`sdc convert` and `sdc inspect` print a short summary; a script that reads the line per file must add `--verbose`.** [How to read it](docs/wiki/CLI-Reference.md#reading-the-log)
  - `sdc inspect` lists only the DDS files with a problem; name a file, or add `--verbose`, for its full report.
- **A script should keep checking exit 2 and also look for `CFG-SKIPPED` on successful runs.** A missing choice such as `target`, `preset` or `[export] also` still stops `sdc convert` with exit 2. `--set`, `--allow` and the other arguments are as strict as before.
- Errors suggest a spelling when one name is close enough, and list bad `--set` and `--allow` names and values together; a setting the target lacks can still stop at the first. With `--json` a stopping error is a JSON line.
- `sdc convert` and `sdc inspect` say when a `--set "file:<glob>..."` matches no input; such a pattern in `[files]` belongs in `[[rules]]`.
- New section [For agents and scripts](docs/wiki/CLI-Reference.md#for-agents-and-scripts).
- `sdc presets schema project` prints the schema of `sdc-project.toml`; `schema all --out <folder>` writes eight, and without `--overwrite` keeps differing files (exit 1).
- `--set format=rgba16f` under Vanilla is refused before any work (exit 2).
- Fixed in `sdc dilate`:
  - with `--overwrite`, `dilate` and `uv` could replace a file the run had just written or refused to replace;
  - `--overwrite` could replace another file for a non-Unicode input name, or a mask it had found beside an input;
  - if it can't list a folder it still writes new files but replaces none, even with `--overwrite` (exit 1, or 2 if no image matched); an input name that isn't valid Unicode is refused; a `..` after a wildcard and junctions under `--recursive` were handled wrongly;
  - one image named twice gave exit 1, and an existing output was checked only after reading.
- Fixed in other commands:
  - the `--json` stream of an export could end a shared map twice or not at all, or report a working `[files]` key as unmatched;
  - a packed texture that wasn't written now gets a result for every source in `--json`;
  - `sdc inspect --json` showed a temporary folder with your user name;
  - with Also export, Ctrl-C didn't stop the search for files the run had not written;
  - `sdc pack` wrote "1 files".

### Common

- **Tessalith skips settings it doesn't know or can't use, and lists them (`CFG-SKIPPED`), instead of refusing the file**, in `sdc.toml`, the user config and presets.
  - A setting that decides what is written, where or how much is checked (`target`, `preset`, `[export] also`, and [others](docs/wiki/CLI-Reference.md#settings-that-need-your-choice)) needs your choice first: `sdc convert` exits 2 and says what to write; the GUI shows a red row.
  - An invalid TOML or a newer schema version stops planning until repaired, also in the GUI. Some formerly refused presets now load without the bad settings, so their suffix aliases count and files can get another type and name; one that still can't load is listed as `CFG-PRESET-SKIPPED`.
- The limit on the roughness that bumpy normal maps add is a row, **Bake limit** (`mips.bake_clamp`), and the switch is **Variance bake** (`mips.variance_bake`) on the map that gets the roughness: on for `_rmaos`, `_rfaos` and `_cnr`, off for a complex `_m`. It replaces **Normal handling**.
  - `mips.normal` is ignored, without a message. If your project set it, check these three cases before your next export:
  - a normal map set not to bake: its `_rmaos` or `_rfaos` bakes again, so turn **Variance bake** off on that texture;
  - a normal map set to bake into the gloss of its `_m`: the `_m` stops baking, so turn **Variance bake** on on the `_m`;
  - a `_cnr` set not to bake bakes again: turn **Variance bake** off on it.
  - Made before the next export, these keep the files whose bake stays under `if-changed`. Once, any texture that isn't a `_n` or `_cnr` and had `mips.normal = "renormalize_bake"` (also from `[defaults]`, a rule or a preset) is written again.
- A preset can set defaults for all colour, normal or data maps in `[categories.color]`, `[categories.normal]` and `[categories.data]`, with a preset editor row each.
  - **A preset's `[defaults]` no longer takes `mips`**: an older one loads without it and a message says so. Move it to the categories. `[defaults] mips` in `sdc.toml` works as before.
  - A preset's mip filter that a texture can't use becomes box, with a message; `cs-max` sets Kaiser for colour maps only.
- If you wrote `mips` as a list, write its settings by name before exporting: the ninth value was `coverage` and is now `variance_bake`, so the old list can be skipped. Valid `mips` and `mips.alpha_filter` lists now count like the settings by name.
- An export folder or Also folder that is the project's `sdc.toml`, `sdc-project.toml` or `_sdc`, or lies in one, is refused before anything is written.
- **Cancel** also stops the last step of an export with Also folders, the search for files it didn't write.
- Planning with many files and `[inputs]` names is faster: about 4 seconds less with 10,000 files and 2,000 names.
- A `scan.db` of another version is rebuilt instead of stopping the scan; the file is Tessalith's own.
- Fixed in input names (`[inputs]`):
  - `//` and `/./` are read as `/`, and such a name is refused with `IN-ALIAS-INVALID` when it is taken, instead of taking another file's name;
  - a file two entries fit could be shown under another name than it is converted by;
  - **Rename inputs** and **Clear input alias** for one file could rename another, or left settings behind;
  - a held `sdc-project.toml` let a rename write only `sdc.toml`; now neither is written;
- Fixed: **Rename outputs** and **Rename inputs** on hundreds of sets were slow.
- Fixed: `CHAN-NOT-GRAY` checked a grayscale map's channels before `channels.swizzle`.
- Fixed: with `cs-max`, a format set by hand on a 16-bit colour map failed until `color.tag` was set.
- Fixed: the published schemas of the manifest and of `--json` events now describe `edge_evidence`.
- Fixed: **Also export** did not name the helper channels it skipped for the Vanilla and Complex material folders.
- Fixed: a detail map that couldn't be read was counted as failed and skipped when its set had another.
- Fixed: a normal map whose type was picked by hand had no green check once another map filled its alpha.

## 3.6.0

### Main

- Faster and better Max encodes: BC6H at Max takes about 30 % less time with the same files, and BC7 `_rmaos`, `_rfaos`, `_m` and generic data are closer to the source.
- Bulk edits on big projects are much faster: a **Format** pick on 10,000 textures takes about half a second instead of 34 to 50 seconds.
- The set editor's **Format** and **Size** lists are tidier, and many fixes to undo, shared slots, weightings, Review and Also export.
- Only a Max BC7 data map from an older version is written again, and only when you ask for it with `--ev`.

### Engine

- **BC6H at Max encodes faster, with the same files.** The encode step takes about 30 % less time (0.71 of the old time on in-range images, 0.68 on HDR ones; 133 test images, AVX2 only, not timed on SSE2 or AVX-512) and writes the same bytes, so no file is encoded again. [Numbers](docs/research/encoder-benchmark.md#the-polish-pool-and-the-final-sweeps-2026-12-16-note-pc)
- **BC7 at Max is closer to the source on `_rmaos`, `_rfaos`, `_m` and generic data**, with **Archive size** off. Maps with opaque alpha gain +0.22 dB and +0.17 dB on 13 and 51 test images not used for tuning (`_rmaos` and generic data), at 0.996 of the old time (whole chain, 43 images, AVX2 on the test machine). Opaque means **Remove**, or alpha exactly 255 everywhere with no coverage step. Maps that carry data in alpha (**Data** alpha) gain too: +0.02 to +0.12 dB RGBA on held-out images for `_rmaos`, `_m` and generic data, at 0.997 of the old time (52 images, Linux VM, AVX2). The estimate that ranks BC7 partitions now also signs mode 7, the only mode that blocks with alpha below 255 rank that way. [Numbers](docs/research/bc7e-tuning.md#the-signed-partition-estimate-at-max-2026-12-16-note-pc)
  - New on this route: `_rfaos` and `_m` with opaque alpha. I measured `_rfaos` on 2 images only and `_m` with the alpha removed on the test set; neither is a tested gain.
  - Left out: an `_m` written with alpha 0, and a map whose alpha lane is `0`. They keep the old encode. `normal` maps, Default and lower efforts, **Cutout** and **Blend** alpha that is not opaque for certain, **Perceptual**, a weighted **BC7 weighting** and an **Archive size** level that takes effect stay as they were. A map with **Archive size** set on a type with no such level, such as `_m`, still takes the route.
  - The message "source changed since planning; save it again and re-run" now covers an opaque-for-certain map (not a **Data** one) whose source gained alpha below 255, and a Max `_m` whose source lost its alpha after the plan.
  - An earlier Max file of such a map is kept until you ask for it (the GUI's **Re-encode every output** does it with everything else): `sdc convert <project> --recursive --on-existing if-changed --ev --property rmaos --property skin_rfaos --property complex_material --property generic_data`
- Alpha made by a swizzle (`channels.swizzle`) counts in the alpha checks. A format that can't store it, such as RGB8 or BC5, is blocked with `LOSS-ALPHA-DATA`; the file already exported stays. A swizzle that makes **Data** alpha opaque (`rgb1`) no longer blocks those formats.
- A helper whose fill turns its target into a cubemap (through a preset rule) fails that file with the reason. 3.5.0 wrote a flat texture. Set the target's type, or remove the helper.
- Fixed in Also export:
  - it keeps a Vanilla file that was encoded on its own and is still up to date, for example one at a higher **Effort**, instead of copying the PBR file over it;
  - it keeps the Vanilla copy of a PBR file that was kept for a lower **Effort**, and copies the PBR file again when it was encoded again to the same size and date;
  - a Vanilla manifest that can't be read stops it before anything is copied, and a dry run fails too.

### GUI

- **Bulk edits on big projects are much faster.** On 10,000 textures a **Format** pick takes about half a second instead of 34 to 50 seconds, and a type change to PBR under a second instead of minutes. The plan that follows takes its usual time.
- Set rows in the set editor:
  - the channel names of a packed row (`_rmaos`, `_rfaos`) stand in the Alpha column, and the source dropdowns line up under **Format**;
  - a closed **Format** dropdown shows only the format and its space, such as "BC4 · linear", and every open list is sorted by bits per pixel, lowest first;
  - a texture's **Format** list leaves out BC1 while it keeps data alpha, and a colour texture's list leaves out BC4, BC5, R8 and RG8; a format it already has stays listed;
  - the **Size** list shows the texture's own steps, each once, and selects the size that is written; a pick also sets **Relative to** to the texture itself, and **↺** clears both.
- Slot names in the set editor, its menus and messages drop the file ending: "Normal", not "Normal _n". Only an empty row shows its slot number, such as "Height (slot 4)". The Meshes tab names slots 3 and 8 of a True PBR shape as **Emissive** and **Subsurface / Coat diffuse**.
- Fixed in weightings and undo:
  - a BC7 or BC1/BC3 weighting you pick is saved as you picked it; it could fall back to the preset's or rule's weighting after a failed plan, an undo, or when two files shared one `[files]` entry;
  - a weighting on a texture whose alpha is **Data**, such as **Alpha x4**, stays set when you change the alpha later;
  - a step you make while Tessalith is still fixing a format, such as **Mark as intended**, keeps its own undo step, and a rename that only changes case no longer brings back a format fix you undid;
  - reloading `sdc-project.toml` alone keeps the formats a preset switch still has to set, and still announces a set your last type choice made;
  - every on or off click on a set's settings is an undo step of its own;
  - pinning a set's Normal slot also keeps the alpha setting of a second normal in that set.
- Fixed in shared slots and drops:
  - moves, shares, **Replace**, **Fill from names…**, **Delete set** and the other edits that can change a shared slot wait until the plan has finished; a project with no shared slots waits only for shares and replacements;
  - a refused drop says why, and dropping a file on the set it is already in, or one an Undo took away, is refused with the reason;
  - **Fill from names…** fills only what its dialog shows, and **New group…** no longer saves a set that an Undo took away.
- Fixed in Review and Problems:
  - **Review** notices a changed alpha helper, cube face or baked normal: it plans again and writes nothing until you press **Export** again;
  - Review says "will be overwritten, as you chose" for an edited JSON you ticked under **Not written**; it said the file would be kept;
  - clicking another texture in **Files**, on a Problems row, on Review's name link or on a Textures tile shows that texture, not the one behind the large preview;
  - a failed recipe that shares a file with another set's helper opens its own set from Problems.
- The 3D set preview shows a BC5 or RG8 normal with its blue rebuilt, as Community Shaders' `dev` build does, instead of too dark.
- A landscape diffuse whose **Data** alpha is all white can take **BC1**; it was greyed out. Bulk edits no longer set BC1 where a swizzle makes the alpha vary.
- Shortcuts work in Meshes and Archives while a question from the Sets column waits in Textures. A Diffuse slot linked to a Complex grass texture is named "Complex grass".
- A `[files]` table named after a packed output's file, such as `rock_rmaos.png`, is no longer reported as matching no file. A project with no `.recovery.index.json` no longer warns that "crash edits were not restored" when a neighbouring file can't be read.

### CLI

- `sdc convert` says on stderr why a hand-set helper fill target got no job, as `helper <file>: <target> not filled: <reason>`. A target listed twice is planned once.

## 3.5.0

### Main

- Better mips: Kaiser no longer leaves halos at hard edges, and it now works on cutout and blended textures.
- Cubemap blur uses the same lobe as Community Shaders' dynamic cubemaps, and more normal maps get the direction-aware BC7 weights.
- **Archive size** covers opaque colour BC1, and Strong saves more on BC7 data and normal maps.
- **Review** writes only the list you saw, and settings, links and undo got many fixes.
- Every output from an earlier version counts as an older encode. Most are kept until you ask for them with `--ev`; the Engine entries name the ones a plain run writes again.

### Engine

- **Encode everything again.** Run `sdc convert <project> --recursive --on-existing if-changed --ev`. To do one part, add the `--property` an entry below names.
- **Archive size covers more and saves more.** (`encoder.rdo`, `--property rdo`)
  - Opaque colour BC1 under Perceptual gets levels (about 20 % smaller at 3 dB loss), and so does opaque BC1 `_rmaos` (about 16 %).
  - Strong on BC7 data maps (`_rmaos`, `_rfaos`, flow, two-channel, generic data) saves about 6.1 % of archive bytes (4.5 % before) for about 2.5 dB RGBA PSNR (1.6 dB before).
  - Strong on BC7 normal maps saves about 14.3 % (8.6 % before) for about 33 % more mean angle (12 % before). Light and Balanced keep their levels. [Numbers](docs/research/rdo.md#strong-for-bc7-data-and-normal-maps-note-ns22)
  - A normal map with an Archive size level is encoded without the direction weights, and a plain `if-changed` run writes it again if it had them. A `coat_normal` with `encoder.bc7_weights = "alpha16"` keeps its weights and gets no level.
  - `RDO-NO-LEVEL` (info) names the main reasons a texture still gets no level.
- **Direction-aware BC7 weights on more normal maps.** Vanilla opaque normals and PBR Landscape normals now get them at Fast, Default and Max, outside `textures/terrain/`.
  - A `normal` under `textures/landscape/` keeps its encode. A set's shader pick no longer changes which normals get the weights.
  - A plain `if-changed` run writes the newly weighted outputs again. The rest are kept: `--property normal` (and `pbr_normal`, `coat_normal`, `rmaos`).
  - A Community Shaders normal's Vanilla twin is copied again instead of encoded on its own.
- **Channel weighted** (`encoder.bc1_weights = "channel"`) is only for `_rmaos`, `_rfaos`, complex `_m` and generic data. Elsewhere it is ignored with `ENC-BC1-WEIGHTS-IGNORED`; those outputs are kept until you run `--ev` with their texture type, for example `--property diffuse`.
- **Cubemap blur uses a GGX lobe**, like the dynamic cubemaps Community Shaders builds: about the same contrast and highlights as before, with longer tails, so a light has a wider, fainter glow. It changes every cubemap with blur, so all four styles. (`--property cubemap`)
- Cubemap mirrors and 90-degree turns move every texel exactly, so a thin bright line no longer softens. (`--property cubemap`)
- PBR Landscape `_n` files are now `pbr_normal`, which drops any alpha the `_n` had unless a project setting keeps it. A plain `if-changed` run writes them again. A type saved in `sdc.toml` stays until you change it.
- `landscape_diffuse` can be BC1 once its alpha is removed or is 255 everywhere; it was refused before.
- The colour hidden under fully transparent texels is filled smoothly instead of in square blocks, so cutouts compress a little cleaner at their edges. (`--property alpha`)
- An EXR or float source with +inf alpha is no longer read as fully opaque, unless all its other alpha is opaque.
- **Kaiser mips without halos.** Kaiser mips and resizes stay within the range of the source texels they cover, on every texture. (`--property mips`; for a Kaiser texture resized and written without mips, its texture type, for example `--property ui_sky`)
  - `mips.anti_ringing` no longer does anything: projects that set it still load, with one `CFG-KEY-IGNORED` line in Messages. Delete the key. A project with `mips.anti_ringing = true` is written again by a plain `if-changed` run.
- **Kaiser on cutout and blended colour.** Kaiser is weighted by alpha, and the alpha itself is built as box does. `cs-max` now uses it there, and a plain `if-changed` run writes those outputs again. On hard cutouts the gain over box is small, and tent shimmers least in motion. [Numbers](docs/research/mip-quality.md#kaiser-on-alpha-weighted-colour)
- Enlarging a map with a wrap edge (the default) blends across the seam. This touches sources a few pixels under a power of two. (`--property <type>`, for example `--property rmaos`)
- With `mips.edge = "auto"`, the clamp mode of the meshes that use a texture decides its edge when the mod scan has it.
  - The GUI saves the result as `mips.edge` in the file's `[files]` entry, and `sdc convert` reads it only from there. It stays until you set it back to `auto`.
  - The next plain `if-changed` run writes that output again. `auto` is never the default.
- With `cs-compact` or `vanilla-compact`, a normal map takes its size from a kept slot-1 `.dds` diffuse instead of raising `RESIZE-NO-REFERENCE`. A plain `if-changed` run writes those maps again.
- A packed output is encoded again when you change which source channel feeds it, and not when you rename a byte-identical source.
- Complex material gloss bake: rough mips average roughness, so gloss at the small mips follows the bumpy areas more closely. (`--property complex_material`)
- A complex `_m` with parallax on and no alpha in its source keeps alpha exactly 0 at every mip.
- A baked gloss is baked again when only its normal map's `mips.edge` or size reference changes. With `cs-compact`, or a `vanilla-compact` gloss bake, a plain `if-changed` run writes baked maps again once.
- **Shared slots follow the whole chain.** When two sets share a slot through a third that also has its own file there, all of them read the file the middle set shares.
  - A project with such a chain can change on its next export without an edit: the PGPatcher JSON, skin and XPMF files can name the other texture, it can move to another PBR folder, and a roughness map can be baked again. Old files stay on disk.
  - If the shared texture is a normal whose alpha a regular set reads as specular, check **Keep alpha** in Problems.
- Also export keeps a Vanilla copy when it keeps the older PBR file the copy came from, instead of encoding it again.
- Also export copies matching Vanilla files from the PBR folder when the project is opened at or inside its `textures` folder.
- RG8 is allowed on a `pbr_normal` under `cs`, uncompressed, wherever BC5 is. Like BC5 it needs Community Shaders' `dev` build.
- A derived output that drops its source's format or tag says so with `CFG-INHERIT-DROPPED` (info).
- A helper larger than its colour map now warns that the colour map is enlarged (`FILL-COLOUR-UPSCALED`). The file is the same.

### GUI

- **Review writes only what it lists.** If the plan, a source or `sdc.toml` changed when you press **Export**, nothing is written: check the list and press **Export** again. If the press also saves a field you just changed, a NIF field included, press it again. A NIF edit you change or close while the textures are still exporting is skipped, with a message. Known limit: a source added on disk while Review is open can still change what the export writes.
- **Copy and paste with other programs.** The Copy buttons, Ctrl+C, Ctrl+X and Ctrl+V in text fields, and **Copy image** in the 3D view use the Windows clipboard. If Windows refuses a copy, nothing says so.
- **Slot rows show and set more.** The set editor's columns are now Slot, File, Size, Alpha and Format.
  - The new **Size** dropdown shows the size a texture is written at and lists the size each Resize value gives.
  - **Match on this** stands beside the slot's name, and **Confirm** and **↺** stand under their dropdown.
- **BC5 and RG8 on the normals of PBR and Advanced Skin sets.** Picking one makes a *Normal map* a *PBR normal*. Both need Community Shaders' `dev` build.
  - They are not offered where the normal keeps an alpha, its base level as a *PBR normal* would be Keep, or a set whose shader reads Z directly shares it.
- A texture's **Format** lists show one uncompressed colour format beside the one set: RGB8 where it loses nothing, else RGBA8 (alpha kept, sRGB or a DX10 header).
- An open **Format** list shows the bits per pixel of each format, such as "BC7 8 bpp" or "RGBA16F 64 bpp".
- An empty slot 3 reads "Emissive" in a PBR set and "Skin" in an Advanced Skin set, and slot 8 of a PBR set reads "Subsurface / Coat diffuse".
- New **Mark n shown as intended** button in **Problems**: marks every markable row in the filtered list, as one undo step.
- A texture's *Undecided* box has a **Go to** button for the setting that fixes its blocking warning, and that group gets a red dot.
- The **Filter** menu offers Kaiser on see-through textures, with a note on its trade-off.
- In bulk and Presets:
  - **Effort** works on mixed formats, as one undo step; BC1 has no Max and is skipped there;
  - the **Format** lists show plain format names;
  - the Presets window has a **DDS tag** row, and every cubemap setting has its **?** help.
- **Treat as DirectX** on one texture writes DirectX, so it wins over a preset or rule that says OpenGL. **Copy settings** can copy **Green**.
- Ticking **Multilayer** replaces a black coat colour and a coat strength of 0, and fills unset coat roughness and specular, so the coat shows.
- A slot link or a cleared slot with no row of its own, such as slot 5, gets a line with **Unlink** or **Restore**.
- Undoing a format fix Tessalith made as its own undo step now sticks, and Redo still works.
- **Copy JSON settings** no longer copies `disabled`; each set keeps its own.
- **Pack…** lets go of an archive the Archives page still holds open in its destination, so it can replace it.
- **Rename inputs** and **Clear input alias**:
  - sets renamed together move at once, so each keeps its own settings when one takes the name another gives up;
  - **Clear input alias** moves the set's `sdc-project.toml` entry back too, in one undo step.
- Moving, sharing, removing or clearing a texture in a chain of shared slots waits for the running plan and says so.
- The thumbnail cache is about 2.7 times smaller on disk. It rebuilds once.
- Two open Tessalith windows no longer overwrite each other's entries in `gui.toml`.
- A screen reader gets the reason a texture panel setting or **Export without review** is greyed out.
- Fixed in menus, lists and fields:
  - Enter or Space on a menu entry closes the menu, as a click does;
  - dropping a texture on a caption of the empty-slot strip puts it in the strip's card;
  - dragging files from Explorer over a set card no longer shows the empty-slot strip;
  - a Sets search of only `/` or `\` no longer hides every set;
  - an undecided card's type list follows the latest suggestion until you pick;
  - picking the shader a set already has changes nothing.
- Fixed in the preview and panels:
  - a cube-map DDS that is not square is refused with its size;
  - the expanded preview fits a cube's cross when it arrives and keeps your zoom and pan;
  - **Encode now** brings back the "Preview of the suggested settings" notice;
  - a texture's size line says "Reading the source size…" while it reads;
  - a hidden Sets column no longer takes room from Textures;
  - in the light theme, disabled text is easier to read and text boxes have a visible edge.
- Fixed in exports and saving:
  - **Export to** keeps `\\host\share` of a network folder;
  - **Save** is on only when you have unsaved edits;
  - Review lists a JSON path that is a link as a link even when its content is already right;
  - the not-written scan skips linked folders, and one unreadable file no longer hides the rest of the list;
  - **Features** opens the group Tessalith writes when a hand-edited JSON turns on two that exclude each other;
  - **Used by** counts each NIF once;
  - a rename into a read-only `sdc.toml` or `sdc-project.toml` names that file.

### CLI

- New `sdc dilate --kind colour|normal|data` sets the kind for every input. Without it, a file whose suffix `sdc dilate` does not know is now filled as colour, not raw data.
- `sdc dilate` refuses an output that would replace an input before it asks for `--overwrite`.
- `sdc uv` skips a texture whose path leaves `--out` and exits 1.
- A recipe that fails names its own set: `FAIL  <source> -> <output>`.
- An all-digit `--set channels.swizzle=1010` stays text.

### Common

- New setting `mips.alpha_filter`, in a preset or `sdc.toml`: a mip filter per alpha type, for example tent on cutouts and Kaiser elsewhere.
- A file that two `[inputs]` keys match is renamed by the first valid alias, and the other reports `IN-ALIAS-INVALID`.
- An `allow` entry in `[files]` that is not a string gives an error that shows the value.
- A colour setting that is not three numbers (`fuzz.color = "red"`) is left out of the PGPatcher JSON, and the export names it once.
- The message for a skipped preset file no longer starts with "preset parse error".

## 3.4.1

### Main

- A bug-fix release: crash edits Tessalith could not read are kept for you, and a fixed read-only project no longer restores an older backup.
- `FMT-BC5-NORMAL` blocks a BC5 PBR normal only where a borrower whose shader reads Z directly really borrows it.
- Archives fixes: closing Tessalith while a job runs, Create's checks before it replaces archives, and keyboard focus.

### Engine

- `FMT-BC5-NORMAL` now blocks BC5 only on the PBR `_n` a borrower whose shader reads Z directly really borrows, also while that file waits for your answer or has an error.
- An Advanced Skin set's PBR normal can be BC5 under `cs` with Community Shaders' dev build, which rebuilds Z for Advanced Skin as for PBR; other non-PBR shaders still block it.

### GUI

- Fixed in crash recovery:
  - A recovery file another program held while the project opened is no longer deleted by **Save** in that session, and **Messages** names it. Close that program and open the folder again before you save to get those edits back.
  - **Save** no longer deletes the crash edits waiting beside an `sdc.toml` that was read-only when the folder opened and that you fixed by hand since. Open the folder again before you save to get them back.
  - A project that was read-only with crash edits waiting no longer restores an older backup over the fixed file: only the recovery its banner named skips the age check.
- Fixed when you close Tessalith (it still checks for unsaved changes before it closes):
  - Closing from the taskbar while the window is minimized no longer cuts a running extract or Create short, or closes past unsaved edits, a running export or a running Pack: the window comes back and asks, as an open window does.
  - If you already chose Stop, or cancelled the Pack, the window comes back without asking and waits for the job to stop.
  - Closing as a job finishes waits for that job's last steps, such as writing Review's NIF edits, then closes by itself. An extract or Create that finishes while its close question is unanswered no longer needs a second close.
  - After **Stop and close**, a Create that needs recovery shows its report on the Archives page even from Textures or Meshes, and a close before you have seen the report shows it first.
  - An open Pack window steps aside for the Archives close question or a Create recovery report, and comes back as you left it.
- Fixed in Archives:
  - The file filter, and the texture search in Textures, keep the keyboard when a mod scan starts or ends.
  - The Browse table scrolls sideways in a narrow window, so the Compressed column can be reached.
  - **Leave out a file** refuses a link or a folder with a note, instead of leaving out a regular file with a similar name.
  - A Create recovery report, which names where the old archives were kept, stays on the Create tab until you dismiss it, even when you start another job, and goes to **Messages** too.
  - With two Tessalith windows open, Create keeps the rules you typed and takes the other window's newer rules only in a box you left alone. A rule it cannot use stops Create before it writes anything, naming the box and the rule.
- **Copy settings** no longer refuses **Channel weighted** on a BC1 or BC3 texture whose 1-bit alpha came from a rule, when the copied **Alpha** switches to or from **Remove**.
- The Format pickers of a PBR `_n` that a borrower whose shader reads Z directly borrows no longer offer BC5; a BC5 already set stays listed so you can see it.

### Common

- Fixed in Pack and Create, in Tessalith and in `sdc pack` and `sdc bsa create`:
  - Pack and Create keep a stale plugin or archive that another pack's record lists under another name for the same file, such as a Windows short name, and Create says which stale plugins it kept and why.
  - Create no longer stops when a stale archive that another pack's record claims has two entries whose names differ only in case: it leaves both alone and says so.
  - Create checks every archive name for two entries whose names differ only in case before it asks to replace anything, so answering No can no longer hide them.

## 3.4.0

### Main

- BC6H Max decodes closer to the source on every measured image, and its search now runs in Tessalith's ISPC kernel.
- BC7 and BC6H share three efforts, Fast, Default and Max, and the old effort names still load.
- Better normal maps for Community Shaders: direction-aware BC7 weights, and BC5 for PBR normals.
- A redesigned **Archives** page, PGPatcher 2.5.0 and XPMF 0.9.0.

### Engine

- **Better BC6H Max.** At Max, BC6H first tries other block modes and partitions (a re-pick) for each 4x4 block whose error is at least half the mip's average, then runs the Max search, on both of its routes: sRGB-encoded colour at or below 1.0, and everything else (real HDR, and linear RGB even when every value is at or below 1.0). Both now run in Tessalith's ISPC kernel instead of Rust.
  - Every measured image decodes closer to its source than with 3.3's Max: sRGB-encoded colour by 0.13 dB RGB PSNR on average (115 of 115 images better), HDR by 0.08 dB mPSNR (18 of 18 better), and the HDR set's peak-texel failures drop from 16 to 13.
  - Max takes longer: on one thread in the test VM, about 3.1 times 3.3's Max time for in-range colour and 1.4 times for HDR.
  - Max BC6H outputs get new bytes, and their record names the Max routes their mips took (`bc6h_max`). A Max BC6H output an earlier Tessalith wrote reads as an older encode, and plain `if-changed` keeps it. To encode those outputs again, run `sdc convert <project> --recursive --on-existing if-changed --ev --property bc6h_uf16`. [Benchmark results](docs/research/encoder-benchmark.md#re-pick-in-production-2026-12-07-note-nn)
- **BC7 weights for normal maps.** With Community Shaders, a BC7 `pbr_normal`, `coat_normal` or `normal` map with its alpha removed weighs each 4x4 block's red, green and blue error by how far the block's directions disagree on that channel, at Fast, Default and Max. Ultrafast, a `normal` that keeps specular in alpha, every other texture type, `textures/terrain/` paths and a `Landscape` or `PbrLandscape` shader pick keep today's encode.
  - Every measured input decodes closer to its source, the 12 measured cells by 0.19 to 0.39 dB of pooled mean angle each, and encoding took at most 1.09 times as long on the test VM.
  - A BC7 output an earlier Tessalith wrote reads as an older encode, and plain `if-changed` keeps it. To encode those outputs again, run `sdc convert . --recursive --on-existing if-changed --ev --property bc7`.
  - Tessalith compares the encoder tags `bc7e_patch`, `bc7e_fixes` and `rgbcx_patch` by name only, so a kernel change that only makes encoding faster no longer marks outputs as older.
- **BC5 for PBR normals.** You can now pick BC5 for the normal map (`_n`) of a PBR set under Community Shaders. Only Community Shaders builds with PR 3385 (its `dev` branch from 2026-12-07) rebuild the blue channel and read it; older builds render it dark. The presets still write BC7.
  - BC5 on an Advanced Skin normal, a coat normal or a plain normal is still blocked by `FMT-BC5-NORMAL`, and so is BC5 on a `_n` that a non-PBR set also reads. The GUI does not offer BC5 while **Normal base level** is Keep or the set is not PBR.
  - A BC5 PBR normal drops its alpha, and **Data** on the Alpha row stops with `LOSS-ALPHA-DATA` when the source alpha varies. An Also export to Vanilla writes its vanilla normal in the preset's format.
  - Other `pbr_normal` outputs count as older but keep their bytes. To re-encode BC5 PBR normals, run `sdc convert <project> --recursive --on-existing if-changed --ev --property pbr_normal,bc5`.

### GUI

- **Archives page redesign.** The Archives page is rebuilt: its empty state, table, Extract button, result band, replace question and Create form.
  - The page:
    - With no archive open, the page offers **Drop a .bsa here**, **Open archive…** and your last five archives; a failed open shows the reason and **Open another…**.
    - The header keeps only the view tabs and **Settings…** (**Ctrl+S** still saves), and the bottom bar shows. One button per page carries the accent colour.
    - **Enter** or **Space** on **Extract**, **Create** or **Replace** writes nothing; "Click to run: Enter does not start a write" shows beside the button.
    - Messages use the modder's words, without code quotes, and a file an extract skips starts its row with the stored name.
    - In the light theme, greyed-out fields keep readable text and text boxes show an edge.
  - Browse and extract:
    - One **Extract** button replaces the three and the header's extract folder button. It names what it writes (**Extract 3 files**, **Extract 14 shown**, **Extract all 116 files**) and writes at once, to `<archive name> extracted` beside the archive or a folder you pick by clicking the path. With a filter typed, it extracts only the shown files.
    - A result is a band with a green, amber or red mark, one sentence and an x; its details open over the table, and a running job shows a progress bar with Cancel.
    - A shown result no longer locks the page: start the next job or edit the Create form. Files listed for Overwrite still hold the next extract.
    - The file table sorts by any heading and takes the keyboard (**Ctrl+A**, **Up**, **Down**, **Home**, **End**, **Esc**, **Enter**); **Stored as** is now **Compressed**.
    - The facts line reads `five.bsa · 5 files · 1.2 MiB · LZ4`, with the flags behind **Details**, and folder rows read `meshes · 2 files`.
  - Create:
    - Create is three sections, **Mod folder**, **Output** and a folded **Options**, and a wide window adds a **Will write** column, with one card per archive after a run.
    - Create counts the folder before the run: what can be packed, what your patterns and picks leave out, and each Exclude and Except rule's matches, or why it matched none.
    - Set the Mod folder by dropping a folder or with **Use the open project's export folder**. Name and Destination follow the folder unless you changed them.
    - The replace question is a panel that names the folder and what happens to each archive, with **Replace 2 archives** and **Don't replace**, which takes the focus.
    - A file picked from the folder's top level to leave out is refused with a warning.
- New **About Tessalith…** in **Tools** and **More**: the copyright, the no-warranty line, the licences and a link to the source of your build.

### CLI

- `sdc bsa create` says `will be replaced` or `will be replaced or removed` on each existing archive it lists.
- `sdc bsa create` warns about an Exclude rule that matched no file or an Except rule that kept none, and says why when it can.
- `sdc bsa create` and `sdc bsa extract` say `1 file`, not `1 files`.

### Common

- **Shared encoder effort.** BC7 and BC6H use `ultrafast`, `fast`, `default` and `max` in `encoder.effort`. Texture, bulk and preset pickers show Fast, Default and Max where available, and a loaded Ultra fast stays visible. Default BC7 and BC6H outputs keep their bytes on the same encoder dispatch path, except the normal-map routes of the BC7 weights entry.
  - In `encoder.effort`, `veryfast` and `basic` load as `fast`, and `veryslow`, `slowest` and `slow` load as `default`. Fast itself searches more: BC7 moves from level 2 to level 3, which improves cutout RGB and alpha and makes Fast Preview slower, and BC6H from level 1 to level 2.
  - In `encoder.bc45_search_radius`, `slowest` loads as `default`. A new encode with it uses radius 5 in place of radius 10 for BC3 alpha, BC4 and BC5, which can change the bytes and lower quality; choose Max for a deeper search. Comparable radius-10 outputs are kept.
  - Ordinary exports keep comparable older encodes from the affected BC7 and BC6H routes. To refresh them from the project folder, run `sdc convert . --recursive --on-existing if-changed --ev --property bc7 --property bc6h_uf16`.
  - Saving keeps the settings you did not touch as you wrote them.
- **PGPatcher 2.5.0.** PGPatcher removed the `cubemap` and `lock_cubemap` PBR JSON keys. Tessalith no longer offers them, and the vendored PGPatcher schema is the 2.5.0 file. Opening a project drops both keys from its sets and extra PGPatcher entries with one line in Messages, and the next Save writes the project without them. A JSON that still has them fails validation, and the In game simulation clears slot 5 unless `slot5` sets it.
- **XPMF 0.9.0.** Landscape profiles have **Material UV scale** and **Detail UV scale** rows, with Override and Reset, written to the profile; the 3D preview tiles the projected textures by them.
- A file Create would pack that can't fit alone in an empty archive stops the run with a size limit that fits, in GB in the GUI and as `--max-size <k>K` in `sdc bsa create`, which also suggests `--exclude`.
- **Encoders built from Tessalith's own fork.** BC7 and BC6H now come from Tessalith's GPL-3.0-or-later forks of bc7e and Intel's BC6H kernel, built together in one compile unit; on its own the fork leaves encoded output unchanged. The release ZIP build fails when a required licence file is missing.

## 3.3.0

### Main

- Open, extract and create Skyrim SE BSAs in **Archives** or with `sdc bsa`, or pack just your exported textures.
- Smooth 16-bit colour maps can use BC6H and show at the right brightness in Community Shaders. There are new Standard and Max presets, and a new Max effort for BC6H.
- **Archive size** can shrink a BSA at the cost of longer converts and visible changes to the textures.
- Tessalith keeps files another tool wrote or you edited by hand until you choose to replace them.

### Engine

- **BC6H Max** is a new effort that refines each mip. It searches for closer stored RGB on sRGB-encoded mips whose RGB half-floats stay at or below 1.0 and preserves peaks on other mips, including linear colour. Against **Slowest**, the sRGB test sets gained +0.4373 dB RGB PSNR and took 5.48 times as long (AMD Ryzen 7 9800X3D, forced AVX2, 16 threads, and 5.64 times on one thread in the test VM). The HDR set gained +0.3622 dB multi-exposure PSNR and took 21.3 times as long (21.8 times in the VM), with peak-texel failures down from 22 to 16.
  - MaxValue starts with ISPC L7 NEIGH and refines endpoint pairs together in Rust, gaining 0.214 dB RGB PSNR over that ISPC search alone. Against **Slowest**, it gained 0.11 and 0.61 SSIMULACRA2 on the two sRGB sets.
  - MaxPeak starts with ISPC L5, then tries neighbour and joint endpoint moves in Rust under a per-block peak guard.
  - Production output was checked byte for byte against the trial on AMD AVX2. The Intel test VM wrote different bytes. In the AMD AVX-512 trial, in-range quality stayed within 0.0035 dB of AVX2, and HDR peak-texel failures stayed the same. [Benchmark results](docs/research/encoder-benchmark.md#bc6h-max-levels-2026-12-01-note-ng)
  - Switching from a lower effort to **Max** re-encodes the output under `if-changed`. If only the encode version is older, `if-changed` keeps the DDS. With **Max** selected for the textures you want, run `sdc convert <project> --recursive --on-existing if-changed --ev --property bc6h_uf16` to re-encode the BC6H outputs stamped with an older encode version.
  - A DDS already written at **Max** by a 3.3.0 development build carries the same encode version. To refresh one of those DDS files, pass only its original source. For example, from the source folder with your Max settings, run `sdc convert "armor_g.png" --config "sdc.toml" --output "<existing DDS folder>" --on-existing overwrite --dry-run --json`. Check that the plan lists only the BC6H DDS you intend to replace at its existing path, then repeat without `--dry-run`.
- **BC6H for colour** is for smooth 16-bit sources under `cs`, outside cubemaps. PBR albedo, subsurface and fuzz can use BC6H. A refused source is blocked with `FMT-BC6H-SOURCE` and the reason, including when a rule or preset requested it. To let it through, add `--allow FMT-BC6H-SOURCE`. [When to use BC6H for colour](docs/wiki/Texture-Types.md#when-to-use-bc6h-for-colour)
  - The GUI offers BC6H where the source allows it. PBR albedo, subsurface and fuzz still refuse RGBA16F.
  - BC6H and RGBA16F colour maps with `color.content = "srgb"` store sRGB-encoded values for non-PBR colour types outside cubemaps, so they render at the same brightness as BC7 in Community Shaders. PBR colour and `color.content = "linear"` store linear values. Float glows keep values above 1.0. Mips are still filtered in linear light.
  - A mip of sRGB-encoded colour with all stored RGB half-floats at or below 1.0 uses the same stored-value search at **Very slow** and **Slowest**. On 15 skin bakes that is 63.4 dB RGB and 66.5 dB luma, against BC7 **Very slow**'s 56.9 and 59.1. On 100 blurred photos BC6H beats BC7 on 54, ties on 1 and loses on 45 (measured on the AVX-512 path of an AMD Ryzen 7 9800X3D). Numbers are in Note NC4 in `.claude/DECISIONS.md`.
  - BC6H colour files written before 3.3.0 store linear values. Rebuild older BC6H and RGBA16F colour outputs from their original sources to pick up the brightness fix. `if-changed` keeps older outputs. To encode them again, run `sdc convert <project> --recursive --on-existing if-changed --ev --property bc6h_uf16` for BC6H or `sdc convert <project> --recursive --on-existing if-changed --ev --property rgba16f` for RGBA16F. The BC6H command still stops on sources refused with `FMT-BC6H-SOURCE`.
  - Tessalith reads BC6H and RGBA16F DDS colour inputs as stored, so their values are encoded once. This fixes BC7 and other outputs that came out too bright when made from those DDS inputs. `if-changed` keeps them. To convert them again, run `sdc convert <project> --recursive --set reencode=true --on-existing overwrite`.
    - `--set reencode=true` opts in every DDS input in the project. Leave it out when `sdc.toml` already opts in the files you want, for example through **Re-encode this file**.
    - `--on-existing overwrite` encodes every output again and can replace files Tessalith has no record of.
- BC3 requests with removed alpha, including landscape diffuse, write four-colour BC1 at half the DDS payload size and keep the project's BC3 request. To pick up the change from the original source, run `sdc convert <project> --recursive --on-existing if-changed`.
- BC7 `_s` and `_f` maps guard A by default and keep alpha exact in 4x4 blocks that are all 0 or 255, and keep those values in mixed blocks where the encoder can. Community Shaders reads alpha as a weight. Under `if-changed`, outputs whose guard setting changed encode again on the next run.
- Fixed three EXR and float-source checks.
  - Straight-alpha EXR emissive picks BC6H automatically only when stored colour goes above 1.
  - `LOSS-CLAMP-HDR` reports the stored colour range for straight-alpha EXR outside cubemaps and ignores removed float alpha unless a grey map reads from it.
  - `IN-NONFINITE` checks the stored colour of straight-alpha EXR and ignores values that overflow only when divided by alpha.
- **Standard and Max presets** give you two more choices for Community Shaders. **Quality** (`cs-quality`) stays the default.
  - `cs-standard` sits between Quality and Compact. It uses perceptual BC1 for opaque PBR albedo and channel-weighted BC1 for `_rmaos` whose alpha is absent or all 255. It keeps specular alpha in BC7. `_rmaos`, `_s`, `_f` and `_cnr` go to half the albedo size, with a 512-pixel floor on the larger side.
  - `cs-max` uses the highest encoder searches, including Max BC4/BC5 search radius, and Kaiser mips where the map allows them. It picks BC6H for eligible 16-bit or float colour sources with absent or near-opaque alpha. `_s`, `_f` and landscape diffuse need alpha absent or all 255. Cubemaps and 8-bit maps keep Quality's format.
  - Preset rules can match the file's own alpha with `source_alpha` (`absent`, `opaque`, `not_varying`) regardless of meshes or `alpha.policy`, and its bits per channel with `min_bit_depth` (16 or 32 for float sources).

### GUI

- **Archives**, beside **Textures** and **Meshes**, opens Skyrim SE BSAs without a project. Drop one on the window or open it from the page to see folders, file sizes and storage methods, and to filter and select files. Use **Choose extract folder…** to set where files go for this session, then extract everything, a folder or the selected files. If a file differs, Tessalith lists it and asks before replacing it with **Overwrite <n> files**.
- Colour-map previews in BC6H or RGBA16F match BC7 brightness. Real HDR and BC6H or float DDS inputs are tone mapped.
- Float previews convert to half for upload about 3.9x as fast (128-135 ms, down from 494-513 ms, for 4096 x 4096 with mips and 20 threads claimed by other jobs).
- A bulk edit or **Copy settings** on **BC7 weighting** undoes in one step.

### CLI

- `sdc bsa list` prints a Skyrim SE BSA's entries. Add `--sha256` to read and hash each file. `sdc bsa extract` takes the whole archive, a `--folder` or `--file` names. It lists any files it skipped and why. To replace a different file, pass `--overwrite`. All 589,936 files across 434 archives matched an independent reader.

### Common

- **Create Skyrim SE BSAs** from a whole mod folder with **Archives > Create** or `sdc bsa create`. Exclude files with `*` or `**` rules, add exceptions or pick individual files to keep loose.
  - Textures go to `<Name> - Textures.bsa` and the rest to `<Name>.bsa`, with numbered splits (`<Name>1.bsa` and up) past the size cap and an optional blank loader plugin per set. Sounds stay uncompressed inside compressed archives. In-game checks loaded the plugin, textures from every archive layout and a stored sound.
  - Existing archives at the planned names are listed with size and date before replacement or removal. Use **Replace** or **Keep them** in **Create**, or `--overwrite` on the command line. An archive that appears during the run or a folder in an archive's place stops the run before replacement.
- **Tessalith protects files it didn't write** from replacement or deletion, including a PGPatcher JSON edited by hand. Texture, JSON, copy and cube-marker exports list files they kept and offer to overwrite them. Review's **Protected** group is called **Not Tessalith's**, and Review leaves edited PGPatcher JSON for the export to report.
  - The manifest records `output_sha256` to check the bytes Tessalith wrote. A record from 3.2.0 or earlier uses size and date until it has a hash. Tessalith keeps files you replaced by hand and can re-encode a file you only touched. [Files Tessalith didn't write](docs/wiki/Validation-and-Output.md#files-tessalith-didnt-write)
  - In **Files**, **Not written (n)** sits above **Export details**. Use **Overwrite n selected files** to replace the versions shown or **Keep these n files**. The cube-marker dialog offers **Overwrite**.
  - `sdc convert` prints `Not written (N)` to stderr and exits 1 when it keeps files. Run again with `--overwrite-foreign` to replace them. `batch_done` reports `not_written`, and a kept recorded output warns `OUT-CHANGED-EXISTING`.
  - `sdc presets schema … --out` keeps a differing schema and exits 1. Add `--overwrite` to replace it. `sdc cubemap-marker` also takes `--overwrite`.
  - Recovery uses `<file>.recovery.index.json` to offer or delete recorded recovery files. To recover a `.recovery` file from 3.2.0 or earlier, open it in a text editor and copy your edits back.
- **Archive size** in **Settings** sets `encoder.rdo` to **Off**, **Light**, **Balanced** or **Strong**. It defaults to **Off**. The three levels can make eligible BC1, BC3 and BC7 textures smaller inside a BSA. DDS size and GPU memory use stay the same.
  - For colour, **Balanced** is where more quality loss starts to buy less saving. It saved 4.68 % of archive bytes on opaque BC7 colour (95 % CI 3.10-6.41 %) with a mean loss of 0.71 dB RGB PSNR. BC1 **Strong** lost 2.014 dB RGB PSNR and saved 23.26 % by class, giving each texture equal weight, or 20.39 % of archive bytes.
  - Conversion with **Balanced** took 11.03x as long at one job and 6.36x at 16 jobs across the three BC7 classes. The one-job / 16-job ratios were 8.39x / 4.42x for opaque BC7, 11.89x / 7.70x for BC7 colour with alpha and 12.95x / 7.85x for BC7 data. BC1 took 11.13x / 4.01x at **Balanced** and 10.37x / 3.77x at **Strong**. BC3 colour with alpha took 6.62x / 2.61x at **Balanced**. These are full converts on a six-core VM under Wine, against **Off**.
  - In the production check, the quality loss and class saving had to fall within their predicted ranges or within 0.15 dB and 1.0 percentage point of their respective point predictions. BC1 Strong's class saving exceeded that tolerance and was accepted.
  - I didn't check these levels in game. I accept visible artefacts at the shipped levels. Tessalith 3.0.x rejects configs that set `encoder.rdo`. [Measurements](docs/research/rdo.md)
  - Live previews skip RDO. Use **Encode now** to check the encoded texture.
  - If an RDO encode version changes, `if-changed` keeps the older outputs. To re-encode outputs that use RDO or have an RDO encode ID in the manifest, run `sdc convert <project> --recursive --on-existing if-changed --ev --property rdo`.
- **Pack…** and `sdc pack` put exported textures into Skyrim SE BSAs with large textures stored for parallel unpacking by Faster Archives. The game reads the archives with or without the mod.
- **BC1/BC3 weighting** replaces the **Perceptual** tick for BC1 and BC3 in the texture and preset editors. Pick **Linear**, **Perceptual** or **Channel weighted** (`encoder.bc1_weights = "channel"`) to trade metallic accuracy for more roughness and AO detail on packed maps such as `_rmaos`. It weighs each block's channels by their own ranges. Channel weighting is off by default, applies only to BC1 and BC3 colour, and yields to `encoder.perceptual`. The measurements cover BC1. [Measurements](docs/research/bc1-packed-channels.md#channel-weighted-bc1-2026-11-29)
- Saved reports use the confirmed path, and the profile report warns when its file exists.
- Tessalith checks for conflicts when saving project configs or presets, and reads outside edits to `gui.toml` before saving it.
- The C++ rgbcx encoder left the build, and the Rust encoder tests against stored hashes of its output with no change to the DDS bytes.

## 3.2.0

### Main
- Faster: Kaiser mipmaps build about 2.2 times as fast on one thread, and BC6H encodes about 1.8 times as fast at its default effort.
- BC7 and BC6H encoder fixes bring both closer to the source and change their bytes, and Kaiser mips change too. Outputs whose only change is an older encode version are kept until you run the `--ev` commands below; packed maps and normal maps whose settings changed encode again on the next run.
- New mip settings (anti-ringing, automatic edge mode, Kaiser width and cutout coverage ranking), Kaiser on in-range HDR textures, and a 3D preview with your own HDRI, shadows and a gradient background.
- TruePBR: Emissive, Subsurface and Multilayer export PBR defaults for companion values you haven't set.

### Engine
- BC6H HDR textures (`hdr_sky` and TruePBR emissive) encode faster and land closer to the source, so their bytes change at every effort.
  - At `slowest` (the default) 22 test images took 0.55 of their 3.1.0 time on one thread, about 1.8 times as fast; `veryslow` takes 0.55, `basic` 0.67, `fast` 0.93.
  - On 18 real HDR images at `slowest` the picture is 0.031 dB closer to the source on average, better on all 18; `fast` and `basic` gain most (0.058 and 0.072 dB).
  - All 4,536 constant-grey test values decode exactly, where 2,194 came out one half-float step too dark in 3.1; nearly flat patches collapse to one colour less often.
  - Numbers: docs/research/encoder-benchmark.md#audit-follow-up-quality-phase-patch-0007-2026-11-25-note-lt.
  - A BC7 `pbr_emissive` also counts as older, but this change leaves its bytes alone and the command below skips it. Existing BC6H outputs are kept by `if-changed` and counted as older. To encode them again, run `sdc convert <project> --recursive --on-existing if-changed --ev --property bc6h_uf16`.
- BC7 textures encode with fixes to the built-in bc7e encoder, so BC7 bytes change at every effort.
  - Against 3.1 at the default effort (`veryslow`), each type with its shipped settings: opaque colour +0.088 dB, `_rmaos` +0.128 dB (+0.336 with specular in alpha), complex `_m` +0.098 dB, tangent-space normals with specular +0.061 dB, PBR normals +0.661 dB, model-space normals +0.138 dB. No measured texture class is worse there.
  - `_rmaos` and `_rfaos` guard G, and a complex `_m` guards A and G. Those maps and normal maps use `encoder.bc7_flat_tolerance = "data"`, which tolerates more near-flat noise.
  - With the alpha guard (exact opaque) on, whole blocks at alpha 0 or 255 stay exact, and in mixed blocks the encoder keeps those values where it can. Those textures change: alpha 0.04 to 0.47 dB closer, RGB 0.01 to 0.34 dB farther.
  - **Alpha ×N** uses its weights to pick mode 6's alpha indices and flat-area p-bits, so textures set to it change.
  - Encode time at `veryslow`: opaque colour 5 % slower and colour with alpha 6 to 7 %, from the finer weighting. `_rmaos` is about 22 % slower, mostly from its channel guard and flat tolerance: without them it is 5 % slower. Numbers: docs/research/bc7e-tuning.md#kernel-fixes-patch-0005-2026-11-25-note-lr.
  - `_rmaos`, `_rfaos`, complex `_m` and normal-map outputs encode again on their own, because their settings changed; opaque BC5 skin detail maps and these types written outside BC7 can encode again to the same bytes. Other existing BC7 outputs are kept by `if-changed` and counted as older. To encode them again, run `sdc convert <project> --recursive --on-existing if-changed --ev --property bc7`.
- The BC7 and BC6H encoders are built with ISPC 1.32.0 for every CPU path. The compiler update alone matched the previous bytes on all three tested AMD paths, and the Intel encoder witness tests passed. BC7 and BC6H outputs written by an earlier build are counted as older and kept by `if-changed`. To encode them again, run `sdc convert <project> --recursive --on-existing if-changed --ev --property bc7 --property bc6h_uf16`.
- BC4 and BC5 at the default search radius encode slightly faster, with the same bytes. The BC3 gain reported for 3.1 came from other encoder changes: pair skipping alone slowed BC3 at the default radius.
- Kaiser mipmaps build faster: on 252 test textures the mip step takes 0.45 of its time on one thread (about 2.2 times as fast) and 0.26 across six threads (about 3.8 times as fast), with the same bytes as the revised filter below. A whole Kaiser convert that also encodes BC7 takes 0.92 of its wall time. Numbers: docs/research/mip-quality.md#kaiser-speed.
- **Kaiser mips change bytes.** Each Kaiser tap is now the mean of the filter over its source texel, as NVTT does, where it was the filter at the texel's centre, so a profile that uses `mips.filter = "kaiser"` writes different DDS bytes even at the default width. Box stays the default, and box, tent and Mitchell are unchanged. `if-changed` keeps the older outputs of the types that can use Kaiser. To encode them again, run `sdc convert <project> --recursive --on-existing if-changed --ev --property diffuse --property pbr_albedo --property ui_sky --property skin_albedo --property landscape_diffuse --property glow --property subsurface_tint --property backlight_tint --property pbr_subsurface --property pbr_fuzz`.
- BC6H and RGBA16F colour textures can use Kaiser for mips that are not a cubemap's and not alpha-weighted. Filtered RGB within 0 to 1 uses Kaiser, clamped to that range; a value above 1, a NaN or an infinity selects `tent` and reports `CFG-FILTER-RANGE` with its peak. A project that sets Kaiser for every type without a scope used to get box on these HDR outputs and now gets Kaiser or tent, so their bytes change; the BC6H command above encodes them again. Numbers: docs/research/mip-quality.md#kaiser-on-bc6h-and-rgba16f.
- Three new mip settings, with defaults (`wrap`, `3`, `box`) that leave every default output as it was. Numbers: docs/research/mip-quality.md.
  - `mips.edge = "auto"` picks wrap or clamp per axis from the texture's own seam; `landscape_diffuse` always wraps.
  - `mips.coverage_rank = "tent"` ranks which cutout texels pass the alpha test by a tent filter; on 500 cutouts it matched the alpha worse than `box`.
  - `mips.kaiser_width` (3 to 8) sets how far the Kaiser filter reaches.
- Fixed: a new DDS at a full path of 260 characters or more is written, where it failed with "The system cannot find the path specified. (os error 3)".

### GUI
- TruePBR: while Emissive, Subsurface or Multilayer is on, an emissive, subsurface or coat value you haven't set is written as a PBR default (colours white; emissive scale, opacity, coat strength and roughness 1; coat specular level 0.04), not left for PGPatcher to read from mesh fields that hold something else or, for emissive, are often black.
  - Sets with those features on export these values from now on, sets made emissive by a `_g` included. **Use the mesh's** beside the emissive colour or scale keeps the mesh's value.
  - Turning on Emissive or Subsurface also replaces a stored zero scale or opacity, or a black companion colour, with its starting value.
  - A linked CS PBR texture-set file fills its omitted mapped keys from the set's PGPatcher entry; a deliberately unlinked block stays as authored.
  - Numbers added from the JSON editor's **+ key** start at a working value, an unset number with no default reads "not set", and the CS PBR texture set's subsurface and fuzz ticks start visible.
- 3D preview:
  - The bundled studio HDRI is gone. **View ▾ > Background > HDRI file…** loads your own Radiance `.hdr` (2:1, 64 to 4096 pixels wide) as background and ambient light, and both 3D panels remember the file. With a solid background, shiny surfaces reflect an environment made from the scene's ambient light. An old `hdri = true` in `gui.toml` loads as a solid background.
  - The sun and the point light cast shadows.
  - New **Gradient** background, with a floor that catches the shadows.
- The texture panel opens on the name, type, format, size, meshes and problems; other settings sit in closed groups that remember which ones you open.
- The bulk panel's **Green** row sets the OpenGL or DirectX convention for selected, typed, unlocked tangent-space normal maps in one undo step.

### Common
- The old **Exact opaque alpha** control is now **A** in the texture panel's **Channel guard** row (BC7 only). Its key stays `alpha.exact_opaque`, also accepted as `encoder.channel_guard.a`; new `encoder.channel_guard.r`, `.g` and `.b` keep a channel's flat 0 or 255 where BC7 can.
- Reading every entry of `Skyrim - Meshes0.bsa` takes about 30 % less time than in 3.1: Tessalith decodes BSA archives with liblz4 1.11.1 in place of lz4_flex.

## 3.1.0

### Main
- Faster encoding: BC1, BC3, BC4 and BC5 more than four times as fast with the same bytes, and BC7 and BC6H about 1.5 times as fast on CPUs with AVX-512.
- BC6H gets four encoder fixes, and BC3, BC4 and BC5 get a new **Max** search (3.0.0's `max` is `slowest`).
- Outputs written by an older encode version are kept until you ask for them with `--ev`, and validation after encoding is off by default.
- `_fuzz` and `_sheen` maps and, in the GUI, normals follow their set's shader; the GUI opens Review before an export, Problems can reach zero, and the Advanced drawer's settings move to a **Settings** tab, the texture panel and the set editor.

### Engine
- BC1, BC3, BC4 and BC5 textures encode more than four times as fast, and the files are byte for byte what 3.0.0 writes.
  - Converting 300 test textures as BC1 or BC3 took about 14 seconds where 3.0.0 took 63 to 68, and as BC4 or BC5 about 5 to 6 seconds where it took 20 to 28. Tessalith runs its own Rust port of the rgbcx encoder (`bcenc`), which skips work the original repeats; the original stays in the build as the reference the port is tested against. Numbers: docs/research/encoder-benchmark.md#encode-time-of-the-rust-port-of-rgbcx-2026-11-13-note-hy.
  - On CPUs with AVX2 the four formats encode faster again, with the same output and nothing to set: per block, BC1 takes 0.88 to 0.90 of the time and BC3 about 0.91 of it (on a Ryzen 7 9800X3D); the BC4 and BC5 gain is smaller and depends on the CPU. Numbers: docs/research/encoder-benchmark.md#speed-per-path-on-cpus-with-avx2-2026-11-22-note-hy.
  - BC3 at the default `encoder.bc45_search_radius`, and BC4 and BC5 on CPUs with AVX2, skip endpoint pairs the encoder can prove are no better than the best it has, with the same output: BC3 takes about 0.95 of its old time and BC4 and BC5 0.97 to 0.98 (an Intel Core i9-13900K, measured in a VM). Numbers: docs/research/bc4-family.md#max-near-exhaustive.
- BC7 and BC6H textures encode faster on CPUs with AVX-512: about 1.5 times as fast on the one CPU measured, a Ryzen 7 9800X3D, before the BC6H kernel fixes (Intel CPUs were not measured). On such a CPU their bytes differ from what an AVX2 CPU writes, at equal quality. Existing outputs are not re-encoded because of it. Numbers: docs/research/avx512-ispc.md.
  - On CPUs without AVX2, BC7 and BC6H use ISPC's SSE2 code, with the same bytes; CPUs with AVX2 are not affected. Measured before the BC6H kernel fixes, a CPU with AVX but no AVX2 takes 1.76 times as long as before for BC7 and 1.50 times for BC6H, and one with SSE4.2 but no AVX 1.29 and 1.09 times. Numbers: docs/research/avx512-ispc.md#without-avx2-the-sse2-path.
- BC6H HDR textures (`hdr_sky` and TruePBR emissive) encode with four fixes in the ISPC encoder, so their bytes change at every effort.
  - A black texel beside a very bright one (brighter than about 1344.0) no longer turns the whole block grey at the slower efforts. Endpoint colours round to the value the GPU decodes, where they were sometimes one step off near black and near the top of the range. A block encoded with one pair of endpoints keeps its best refinement pass instead of the last one. At efforts `fast` and `basic`, a block whose widest colour range sits just inside what mode 2 allows can use that mode.
  - On 18 real HDR images at BC6H's default effort (`slowest`) the picture gets closer to the source by 0.069 dB on average (95 % interval ±0.018 dB, better on all 18). Efforts `veryfast` and `ultrafast` are the exception: they lose 0.003 dB on average (interval ±0.002 dB) and 0.10 dB on one test image with a sun, and I kept the fix anyway because every slower effort gains about 0.07 dB. BC6H encoding takes 2 to 5 % longer than before at every effort (5 % at `slowest`), timed on one Intel CPU. Numbers: docs/research/encoder-benchmark.md#kernel-fixes-patch-0004-2026-11-22-note-lo.
  - A BC7 `pbr_emissive` is counted as written by an older encode version too, but its bytes are the same, so the command below leaves it. Existing BC6H outputs are kept by `if-changed` and counted as older. To encode them again, run `sdc convert <project> --recursive --on-existing if-changed --ev --property bc6h_uf16`.
- `--on-existing if-changed`, the default and what every GUI export uses, keeps two kinds of output that 3.0.0 encoded again, and counts them on every run:
  - an output written by an older encode version (a Tessalith update that changed how its texture type is encoded);
  - an output encoded at a higher quality target than the settings now ask for (`encoder.effort`, `encoder.bc45_search_radius` or `encoder.bc1_search` set lower).
  - The CLI adds the counts to its `done` line, the GUI to the export's Notes, and `--json` gets the `OUT-KEPT-OLDER-ENCODE` and `OUT-KEPT-LOWER-TARGET` events. A raised target, a changed source or any other changed setting still encodes the output again. See docs/wiki/Validation-and-Output.md#re-runs-and-if-changed.
- On the `cs` target, a `_fuzz` or `_sheen` map no longer makes a set Advanced skin by itself: the set's other maps pick the shader, and with nothing else to go on the set is PBR. To keep a set skin, choose **Advanced Skin** as its shader.
  - The map is read by the set's shader. In a PBR set it is the PBR fuzz texture, colour and weight, written as `<base>_f.dds` (it turns PGPatcher's fuzz on), and the set packs `_rmaos`, not `_rfaos`; if the set has its own `_f`, that `_f` is the fuzz texture and the map is listed as unused. In an Advanced skin set the map is the greyscale mask in the `_rfaos` G channel, as before. Under any other shader it isn't converted, and Problems lists it under Notes as unused. `sdc convert` can't see a shader chosen in the GUI, so there it still converts the map.
  - Where an earlier version recorded a set's diffuse as `subtype = "skin_albedo"` in `sdc.toml` only because of a `_fuzz` or `_sheen` map, the set leaves Advanced skin when you open or reload the project (not when `sdc.toml` is read-only). A Problems row lists the changed files on hover, and **Undo this change** puts them back until you make another change; Save writes the switch. If you undo the switch and save, it runs again the next time the project opens: choose **Advanced Skin** as the set's shader to keep the set skin. `sdc convert` keeps building such a project as Advanced skin until the GUI has saved it once.
  - Where no such `skin_albedo` was recorded, the set leaves Advanced skin at once. `sdc convert` agrees, except where the scanned meshes or a shader you chose in the GUI pick the shader (docs/wiki/CLI-Reference.md#does-the-cli-use-my-gui-edits).
  - Output names change with this. On `cs`, a `_fuzz` map typed `pbr_fuzz` is written as `<base>_f.dds` when its output has the default name (no output path or input alias set) and the set has no `_f`; under High it was written as `<base>_fuzz.dds`. A set that left Advanced skin exports a PGPatcher JSON entry and `_rmaos` in place of its `.csskin.json` and `_rfaos`. Tessalith doesn't delete old outputs, so the old files stay in the export folder, the set's old `.csskin.json` beside the diffuse included: delete them yourself.
  - A project that exports into its own source folder: a set whose earlier `_rfaos.dds` is still in that folder stays Advanced skin until you delete that file. A PBR set's fuzz map keeps converting there: the `<base>_f.dds` it wrote last time is its own output, not the set's `_f`. A `<base>_f.dds` you made yourself at that path is kept and the run says so (`OUT-UNKNOWN-EXISTING`); only `sdc convert --on-existing overwrite` replaces it.
- On the next encode with `mips.normal_base = "keep"`, standalone XYZ base normals and coat normals keep their average authored length in smaller mips, up to what XYZ can hold. Baked `_rmaos` and `_rfaos` roughness, opt-in complex `_m` gloss and self-baked coat roughness respond only to variation in direction, so a flat patch of short normals no longer gets rougher at mip 1. Mip 0 stays as authored.
  - With BC5 acknowledged, a base normal set to Keep fails at Resolve, even under `if-changed`. The error is `CFG-INVALID`. Its existing DDS and record stay in place. If it was the only eligible normal for a roughness member, the member reports `SET-MISSING-COMPANION` (Info) and loses the bake, and a member baked before rebuilds unbaked. Choose XYZ storage such as BC7, or set `mips.normal_base = "renormalize"`.
  - Projects without `mips.normal_base = "keep"` gain nothing from re-encoding for this change. By default, `if-changed` keeps otherwise matching older outputs. To update an affected project, run this command; the properties select whole texture types, including their default profiles:

    ```text
    sdc convert src --recursive --on-existing if-changed --ev --property normal --property landscape_normal --property pbr_normal --property coat_normal --property rmaos --property skin_rfaos --property complex_material
    ```
- Advanced Skin detail normals start from unit length even with `mips.normal_base = "keep"`. The encode version is 3.1.0. To rebuild otherwise matching older outputs, run `sdc convert src --recursive --on-existing if-changed --ev --property skin_detail`.
- Tangent normal outputs in formats that drop Z start from unit length even with Keep, and the texture panel locks **Normal base level** for those outputs and for Advanced Skin detail. To rebuild otherwise matching older outputs, run `sdc convert src --recursive --on-existing if-changed --ev --property coat_normal --property detail_normal`.
- Shared roughness maps bake once when every set uses the same normal; Problems explains when the sets cannot share a bake.
- Advanced Skin skips an authored `landscape_normal` for its roughness bake ([how the bake picks its normal](docs/wiki/Texture-Packing.md#variance-and-gloss-bake)).
- A TruePBR set whose albedo has an input name matches the meshes that use that name: the PGPatcher match key, the set preview's mesh list and the outputs under `textures\pbr\` follow the input name. Such a project writes its outputs under the new name on the next export; the old ones stay on disk.

### GUI
- New **Settings…** button in the header, which opens a **Settings** tab beside Presets. **This project** holds the Mode (moved from the Presets tab), the Preset, the export folder and **Export without review**. **App settings** holds Live encode, the three checks, the analysis cache limit and the **Textures** and **Sets** column ticks, which replace the header's eye buttons.
- The **Advanced** drawer at the window's right edge is gone; its settings are in the **Settings** tab, the texture panel, the set editor's **Also export** tab and a Problems row for unmatched `[files]` entries. An older `gui.toml` still loads.
- The texture panel has the fields the Advanced drawer held: **Levels** under Mipmaps, a **Size** group (Resize, Relative to, Size floor), **DDS header** under Compression, and a folded **Where these settings come from** section. The bulk panel edits Size and DDS header too.
- The set editor's **Advanced** tab is now **Also export**: this set's **Skip vanilla/CM for this set** tick (moved from the Material tab), the project's two **Also export as** ticks and the Vanilla recipe numbers. Review's **Recipe settings…** opens it.
- **Effort** sets the encoder search on BC1 (Fast, Default), BC3, BC4 and BC5 (Fast, Default, Slowest, Max); on those formats it used to write `encoder.effort`, which they ignore. The separate search rows are gone.
- The set editor's RMAOS/RFAOS dropdown is gone: the set's shader and maps pick `_rmaos` or `_rfaos`, and the packed row's title shows which. `packing.recipe` still works in `sdc.toml`, presets and `--set`.
- **Rename inputs…** is no longer in the Sets view; rename inputs from the Textures view. F2 on a set that is not a PGPatcher PBR set says so.
- The header's **Review n files…** opens Review for the whole project, and exporting a set, group or selection opens Review for that selection. Press **Export** in Review to write the files.
- Tick **Export without review next time** to skip Review when the project is ready and has only its regular outputs to write; the header button then reads **Export n files now**.
- Review lists the DDS and JSON outputs, and **Also updated:** shows the other files the export touches (project settings, records, borrowed copies, edited NIFs), with why on hover.
- Review's file count is the number of DDS files the export writes; with **Also export** on it is the PBR folder's, and the button reads **Export 24 files + Vanilla folder**.
- With a project open, **Tools ▾** holds **PGPatcher JSON editor…**, **Make marker cube…** and the new **Re-encode every output**.
- **Re-encode every output** makes the next export encode every recorded output again; files Tessalith has no record of are still kept. The tick lasts one export.
- Problems can reach zero: rows that only say what a default did are Notes, behind a **Notes** pill unless they have a button, and the tab reads `Problems (2) · Notes (67)`.
- Warning and check rows have **Mark as intended**, saved in `sdc-project.toml`: the row moves to Notes and leaves the count in **Files**, and **Undo mark** brings it back.
- A set is Ready when it and its textures have no problem row; notes, rows marked as intended and checks don't count. The set editor's first line says Ready, or Not ready with up to three reasons as buttons that take you to the fix.
- **Go to set** closes an expanded preview, scrolls to the file or slot the row is about and outlines it for two seconds.
- The editor for a set with no matching file shows its missing-file rows.
- A set's **⚠ n** and **+k more in Problems** open the [set filter](docs/wiki/GUI-Problems.md#narrowing-the-list).
- A set with no files of its own shows "Not ready: this set has no files yet." if it is empty or you marked all its problems as intended.
- In the Sets column, Ctrl+A and Shift+click ranges skip folded groups.
- More Problems rows have a fix button: **Change shader…**, **Set type…** (also on `CFG-UNAVAILABLE`, in place of an **Acknowledge** that changed nothing), **Turn parallax off** and **Rebuild Z**.
- Fixes that remove or switch something off (**Remove from set**, **Delete set**, **Remove match**, **Turn off {feature}**, **Turn parallax off**) run on a mouse click only.
- Hidden kinds show in the tab (`Problems (12 · 60 hidden)`), and the list says what is hidden.
- After **Rebuild Z** the exported row says it is queued until the next export, and a row's buttons sit right after its sentence.
- New **Clear recipe** in Problems on `cs`, for a recipe other than `auto` written on the set's own `_rmaos` or `_rfaos` that the set can't build, that its two packed files disagree on, or that names a map its shader doesn't read; it removes that recipe from both files in one undo step.
- A packed map the set's shader doesn't read offers **Change shader…**, not **Remove from set**; on `cs`, with a recipe other than `auto` written on the set's own `_rmaos` or `_rfaos`, it offers **Clear recipe** first.
- Problems warns when a PGPatcher entry or skin material uses a borrowed slot and none of them uses the set's own DDS. Remove a share, drop the borrow, or choose **Mark as intended**.
- Saved `[files]` entries that name no file in the current mode are one Problems row, with **Entries ▾** to remove them one at a time and **Remove all**.
- **Export details** in **Files** and in the Markdown report lists what the export did besides converting textures.
- PGPatcher JSON links on a set that keeps its entry:
  - a linked slot shows the file the JSON names, the card marks the link, the set's 3D view shows it, and Problems drops the missing-map warning for it;
  - a file a link displaces still converts and is listed under **Output files**; **Unlink** and **Use this file** keep any share underneath, one Undo step each;
  - a link to a local map can turn on Emissive, Parallax, Coat, Fuzz or Subsurface by its destination slot, and clearing the slot removes the feature it supplied; an explicit off still wins;
  - `CHK-PARALLAX-SCALE` compares keyed Landscape and PBR Landscape sets with an effective height;
  - export accepts a required map a link supplies, and a partial export brings in linked lenders as it does shared files; an excluded lender's DDS must exist at the exact output path or the entry is held.
- Set cards:
  - empty shader slots are hidden at rest: hover the status pill to list them, or drag a texture or files over the card;
  - a slot shared from another set is outlined in the text colour with two linked rings, and its chip can be dragged onto another set to share the file there too;
  - a slot shows at most two helper thumbnails, with a **+** that lists the rest;
  - a click on a thumbnail opens the set, and Shift+click opens the texture's settings;
  - a title keeps at least the last two parts of the set's id (`…/stone/banner`), and takes its own line when it doesn't fit beside the status pill.
- The set-drop question highlights your last accepted answer (Move, Share or Duplicate); hold Shift at release to use it. Dragging a helper onto a set no longer offers **Duplicate**.
- New in a set's right-click menu: **Copy JSON settings from <set> to N selected…**, and **Copy JSON settings** with **Paste JSON settings from <set> to N selected…**.
- **Edit match…** on a set card opens the set editor at its Matching group.
- In the set editor, 2D **Output files** lists each planned DDS of the set, and **Show in Explorer** appears for files already on disk.
- The slot rows put Slot, File, Format and the diffuse Alpha label above the controls, and the channel source pickers under a packed map line up in one column.
- **Match on this** on the Diffuse and Normal rows is the small link mark the cards use.
- Coat, Emissive, Glint and Fuzz keep their on/off state in **Features**, and closed Subsurface and XPMF headers show their mode or state.
- The diffuse row has an alpha dropdown in place of the **Opaque** toggle, with **Confirm** while the alpha is a proposal and ↺ to go back to the inherited alpha.
- Choosing **Advanced Skin** for a set that opened as PBR makes it an Advanced skin set: the albedo becomes `skin_albedo`, an `_f` is packed into the `_rfaos` as the fuzz mask, and the export writes a `.csskin.json` and no PGPatcher JSON entry. A type you picked yourself stays.
- Choosing **PBR**, **PBR grass** or **PBR Landscape** for a set with a `_fuzz` or `_sheen` map writes the types `sdc convert` needs. Auto or a shader outside the PBR family removes the ones you haven't changed since, and a shader outside the PBR family other than **Advanced Skin** also turns the recorded `pbr_albedo`, `pbr_normal` and `pbr_emissive` back into `diffuse`, `normal` and `glow`, so `sdc convert` types those files the same way.
- In the GUI a grey map (envmask, height, model-space specular, skin `_sk`, projected noise, gray) is BC4 or R8 only, and a format a texture's type doesn't allow resets itself and says so in Problems (`FMT-CS-SKIN-LOADER` included). The CLI still writes what `sdc.toml` says.
- Normals follow their set's shader:
  - an untouched `_n` the GUI types `pbr_normal` (in a PBR Landscape set, the landscape normal too) drops its alpha silently by default, and a retyped landscape normal re-encodes once without it or a warning; leaving PBR can clear a `pbr_normal` an older project lists in `auto_pbr`; an `_rmaos` that starts baking re-encodes once with `sdc convert … --on-existing if-changed`;
  - a plain `normal` in a PBR, PBR Grass, PBR Landscape or Advanced Skin set can supply its roughness bake and keep its specular alpha;
  - sharing a PBR-family normal with a regular set can write `alpha.policy = "data"`, and if shared specular would be lost Problems offers **Keep alpha** ([when Share writes Data](docs/wiki/GUI-Sets-Column.md#sharing-specular-alpha));
  - Tessalith changes a following normal's settings only where its entry controls that one input, and **Keep alpha**, a shader pick, **Switch**, **Revert** and **Reset all** use the same check;
  - a failed **Save** keeps the recorded normal list out of the unsaved-edits prompt.
- A complex-grass source whose corner normal isn't unit length is a note while Tessalith renormalises the written file, unless the normal base level is kept as authored.
- A single undecided texture offers up to three likely types as buttons, and the bulk panel asks "What kind are these {n} textures?" for an undecided selection, with **Apply to {n}**.
- The bulk panel's option lists count how many selected textures each option writes ("BC7 ({k} of {n})").
- A packed tile's hover lists its source files, and a source's hover the outputs it is packed into.
- Every texture type has a plain name and a one-line description, shown on hover and found by the type menu's search.
- Effort, the DDS tag's UNORM entry and Settings' Mode (**Community Shaders (cs)**, **Base game (vanilla)**) use plain words too. No stored value changes.
- The window and the wiki say "type" where they said "sub-type". The `subtype` key in `sdc.toml`, `--subtype` and `--set subtype=` keep their names.
- When a type you choose makes a new set, Messages says so, with a **Show** button that selects the set.
- The automatic recording row in Messages names the first three files it typed, and its hover lists each file.
- Opening a folder with automatic type or alpha picks leaves **Save** off; in a new project **Write project files now** saves them at once.
- The status line counts source files, planned textures and sets, and export progress counts each extra export separately.
- Launch Tessalith without a project to see **Open folder…** and recent folders; `tessalith.exe <folder>` opens a project directly.
- The export folder dialog starts at the project's destination, then the last export folder you picked, then the project folder.
- The header stays on one row down to 1055 px wide; **Tools ▾**, **MO2…** and **Preset** move into **⋯** as space runs out.
- **Settings…**, Presets and the PGPatcher JSON editor open in Meshes, and **Back to meshes** returns to the mesh you were editing.
- The **Preset** picker lists the target's default once, at the top, tagged `· default`.
- The Textures and Sets status pills start off every run and are not saved; which set editor tab is open is not saved either.
- "Used by N meshes" counts each copy of a NIF in the scan, and each shape link opens that copy in Meshes.
- The plan bar says "Re-checking after your change…" after your own edit and "Re-checking…" for other re-plans.
- The 3D preview renders a frame in less than half the time on the one PC measured (an RTX 4090), with the same pixels. Numbers: docs/research/render3d-backends.md#after-the-gpu-conversion.
- NIF edits are saved with the project, and export writes the edited NIF and its record to the export folder. An unexported draft from an older version moves out of that folder on your next edit.
- The NIF edit footer shows where the draft is saved, and **Edit** is a button beside the NIF's name. Switching or closing projects ends the NIF edit session once its changes are saved.
- The Meshes list names the scan it shows and when it was last written. The NIF editor uses **Texture wrap**, **Shader flags 1** and **Shader flags 2**.
- The GUI runs on egui 0.37. Screen readers hear a name for every box, list and number field, and Undo and Redo say which step they undo.
- Fixed in menus and lists:
  - a list or menu opened with a click no longer risks closing on the same click;
  - once a list inside a panel reaches its end, the wheel scrolls the panel;
  - in a menu, Up, Down and Enter move between and pick the entries;
  - while you drag a set, the mouse wheel scrolls the Sets list;
  - a scroll bar only takes clicks along its own length, and a panel inside another no longer draws past its parent's edge.
- Fixed in sharing:
  - a shared slot follows its texture when the texture moves to another set or another texture is shared into the slot;
  - deleting a set or removing a texture from it gives the texture to the first set that shared it and can take it;
  - a share of a share finds the texture, and a set that shares a slot from itself keeps its own file;
  - if your project already has a slot such a share left empty, the next export fills it: its PGPatcher JSON names the texture, a vanilla set gets its copy of it, and on Community Shaders a shared normal feeds its roughness bake. If that set is a PBR set listed before the texture's other PBR sets in the Sets column, the texture's own Community Shaders PBR output moves to that set's prefix: the export writes it at the new path, leaves the old file on disk, and points the other sets' JSON lines at the new path;
  - a set that borrows its normal or packed map no longer says the shader needs that map;
  - Replace waits for a successful plan after a type change, and Undo keeps a file that replaced a duplicate with different contents while the copy was finishing.
- Fixed in the window and panels:
  - after an edit that needs a full re-plan, the texture panel waits for that plan instead of taking edits early;
  - behind the Presets, JSON and Settings tabs, an open set editor or preview no longer keeps the Textures and Sets columns narrow;
  - the Textures and Sets columns show their scroll bar, and the 3D view's **Mesh** dropdown wraps instead of running past the window's edge;
  - a packed tile, such as an eye `_rmaos`, draws opaque instead of almost black;
  - on a high-DPI display, the starting size is at most 8192 physical pixels per side and fits the GPU's limit once known;
  - texture slots scroll above the NIF edit footer when the bottom panel is open;
  - counts of one read in the singular ("1 file, 1 problem");
  - Tessalith starts when Segoe UI is missing: it uses Arial or another common font, else its own built-in fonts, which Messages reports, and CJK file names use a Windows font for their script.
- Fixed in Problems:
  - a set's Problems filter follows it when it loses its last file or its export root changes;
  - the **Kinds ▾** hover no longer says Review lists every warning;
  - when an `_f` takes a fuzz map's output name, the unused-map Note names the file's resolved type.
- **Assign…** on an Advanced skin set's empty **Skin wet** or **Skin detail** row works: it lists that kind of file from the set's folder, and **From another set** borrows another set's map.
- Renaming a texture's input from the rename dialog keeps its set's Also export opt-out, and moving an opt-out keeps the comments in `[export]`.

### CLI
- New `sdc convert` flags `--ev` (alias `--encoder-version`) and `--property`. `--ev` encodes the outputs of an older encode version again; `--property <words>` limits that to outputs with those properties: a format, `alpha`, `cutout`, `mips` or a texture type, comma for all of them, the flag repeated for any. From this version on, a release entry that changes how a type is encoded ends with the command that picks it up, in the form `sdc convert … --on-existing if-changed --ev --property <words>`. `--ev` with `--on-existing skip` or `overwrite` is an error. See docs/wiki/CLI-Reference.md#re-encoding-after-an-update.

### Common
- Validation after encoding is off by default. `sdc convert` and GUI exports no longer decode and check every DDS after encoding, so they finish sooner, and the files are byte for byte the same either way.
  - Complex material `_m` and complex grass textures are still always checked. `sdc convert --validate` and the new **Validate exported DDS** in Settings (App settings, Export) turn the check on for every type. With it on, outputs an earlier run left unchecked are checked where they are, without encoding them again, and the `done` line counts them.
  - Without it, `sdc convert` no longer exits 4 for most files that fail a check: add `--validate` to a script that relies on exit 4. See docs/wiki/Validation-and-Output.md#what-is-checked.
- **Max** on the **Effort** row of BC3, BC4 and BC5 (`encoder.bc45_search_radius = "max"`) is a new, slower search: after the radius-10 search it tries every endpoint pair within 16 of the block's lowest and highest value, and never leaves a block with more error than **Slowest**. **Slowest** (`"slowest"`) is the radius-10 search that `max` meant in 3.0.0.
  - A project or preset that already says `max` gets the new search, so its BC3, BC4 and BC5 files may change and take longer to write; write `slowest` to keep the radius-10 search. A config that sets `slowest` can't be read by 3.0.0.
  - BC3, BC4 and BC5 files that 3.0.0 or older wrote at `max`, or whose record names no engine version, are encoded again on the next `if-changed` run; if you change `max` to `slowest` first, they are kept, as long as nothing else about them changed. Numbers: docs/research/bc4-family.md#max-near-exhaustive.
- New setting `encoder.bc1_search` (`default` or `fast`, set by the texture panel's **Effort** row on BC1 and BC3). `fast` searches BC1 endpoints at rgbcx level 12 instead of 18, in about a third of the time for about 0.1 dB of colour PSNR. `fast-preview` sets it. `default` writes the same bytes as before and is not saved to `sdc.toml`; a config that sets `fast` can't be read by 3.0.0.
  - Outputs `fast-preview` wrote with 3.0.0 are kept on the next run, and a run over such BC1 or BC3 outputs reports them as kept at a higher quality target every time; that is expected, not a fault. Numbers: docs/research/encoder-benchmark.md#fast-bc1-search-2026-11-14.
- The BC7 weighting dropdown gains Alpha ×4, ×32 and ×64 (`encoder.bc7_weights` = `alpha4`, `alpha32`, `alpha64`), for the built-in BC7 encoder only. No existing output changes; an `sdc.toml` that uses them is refused by older versions.
- The engine's and the CLI's messages say "type" where they said "sub-type", for example `unknown type 'nope'`, and `sdc inspect` prints each planned file's line as `  type pbr_albedo  format …`. Messages no longer cite spec sections or Note letters. Anything that matches the old message prose needs updating, event-stream warning text included (`--json`). The JSON schemas' descriptions are unchanged. Exported files are byte-identical.
- `PACK-UNUSED-INPUT` tells you to remove the file, or change the set's shader or the file's type, not to change the recipe.
- New crate `texcore` (DDS I/O, decoders, colour curves, cube maths, image loading; no C or C++): `render3d` depends on it, not `engine`, which re-exports every moved item at its old path. No output byte changes.
- `sdc.exe` and `tessalith.exe` are each 463 KB smaller: the ISPC Texture Compressor code holds only its BC6H encoder, with no BC6H byte changed.

## 3.0.0

### Main
- Sets gain groups, partial exports, shared helpers, a *no set* state and mapping to texture set records.
- Advanced skin sets write a `.csskin.json` on every export, and the 3D preview has Community Shaders 1.9.0 built in.
- Removed: panorama, ball and photo cubemap sources, RNM normal layers, **Generate from normal map** and the GUI's UV checker.
- The engine is GPL-3.0-or-later, every export has the `textures` folder, and a lone file with an underscore and no known suffix waits for a type.

### Engine
- Cubemaps are made from six faces, a cross, a strip or a cube DDS. Panorama (`equirect`), `mirror_ball`, `angular` and single-photo (`photo`) sources, `cubemap.ground_fill` and `cubemap.horizon` are removed, with the GUI's Set layout menu and Ground group. A project or preset that names one is refused with "removed in 3.0" and a hint. Convert a panorama, ball or photo to six faces, a cross or a strip first. A square or 2:1 image typed as a cube is Unresolved with "not a cube source"; change its sub-type. A cube's lower half is the source's own pixels.
- RNM normal layers are removed: Tessalith no longer blends `_bump`, `_bump2`, `_detailnorm`, `_detailnorm2` and `_bent` files (or their masks, or the `n_` and `cnr_` prefixes) into a normal, so **a set that had layer files exports a different base normal on its next export**. Blend detail into a normal in your image editor before you export.
  - `_bump`, `_bump2`, `_detail2`, `_detailnorm2`, `_bent`, the mask terms and the two prefixes are not recognised: a layer file such as `rock_bump.png` is a set of its own, and alone it waits for a type (`sdc convert` exits 1), so delete it or assign a type.
  - Every `rnm.*` key, the `RNM-*` codes in an `allow` list and a `helper.role` that names a layer are refused with "removed in 3.0" and a hint; delete them. A file called `rnm` still loads.
  - The GUI loses the RNM section, the blended-normal preview, the normal card's teal outline and the **Blends into** row; `sdc inspect` prints no `rnm` lines.
- The export always has the `textures` folder. A project opened at a `textures` folder, or at a folder inside one (`MyMod\textures\armor`), used to write `<export>\armor\x.dds`; it now writes `<export>\textures\armor\x.dds`, the path the game, the PGPatcher JSON and the Community Shaders JSON name. **Such a project writes to new paths on its next export, with its `_sdc` manifest in `<export>\textures\...\_sdc`; the files and the manifest at the old paths stay on disk**: delete them yourself. Set names and your set settings are unchanged. A project opened at the mod folder, or at a folder with no `textures` in its path, writes where it did. See docs/wiki/Validation-and-Output.md#where-the-files-go.
- Community Shaders Advanced skin material files: every export writes `<diffuse>.csskin.json` for each Advanced skin set, with the values set on the skin card, the paths of the set's `_rfaos`, `_wet` and `_detail_n` (a borrowed slot points at the host set's file) and the diffuse's size and hash. There is no button and no opt-out; the card's **Export JSON** placeholder is gone. An edited file is kept, a stale one is left in place and listed in the export notes. A set with no diffuse or a borrowed diffuse writes no file, and a value outside the Community Shaders range blocks the export. See docs/wiki/GUI-Set-Materials.md#advanced-skin-card.
- `skin_wet` is always BC7; the BC4 height form is gone. A grey `_wet` is not written (new warning `SKIN-WET-GREY`) and the rest of the batch still writes. `skin_rfaos`, `skin_wet` and `skin_detail` accept only the formats the Community Shaders loader reads (BC1, BC3, BC7, RGBA8, plus BC5 for `skin_detail`); another format is `FMT-CS-SKIN-LOADER`, which `--allow` cannot lift. Existing `skin_wet` outputs re-encode once.
- New sub-type `skin_detail`, suffix `_detail_n`, recognised only in an Advanced skin set on `cs`: BC5 when its source is opaque and BC7 otherwise. A set's `_wet` and `_detail_n` have slots 9 and 10 in the GUI, so another Advanced skin set can borrow them; they never reach a PGPatcher JSON or a texture set.
- The detail normal has three names: `_detail`, `_detailnorm` and `_detail_n`. In a landscape or PBR landscape set each is the `detail_normal` sub-type, in a `cs` Advanced skin set `skin_detail`, and in any other set they stay undecided. 2.x knew `_detail_n` only on a skin set and the other two only on a landscape set. The output keeps your spelling, two of them in one set is `IN-DUPLICATE`, and the GUI refuses an output name that ends in one of them.
- A file alone in its set with an underscore and no recognised suffix (`rock_bump.png`, or an ordinary `barrel_01.png`) no longer becomes a colour map: it waits for a type. A CLI project that relied on that default now exits 1 for those files, with `unknown suffix: assign a type with --set file:<path>.subtype=<type> or a [files] entry`. A set shader no longer types such a file either: `--set set:<id>.shader=advanced_skin` on a lone `x_y.png` used to export a `skin_albedo` and now exits 1. `--allow SUG-LOW-CONFIDENCE` no longer converts a job that has no suggestion (it used to write it as `generic_data`), waiting or not. In the GUI a waiting file is an Undecided row with no set card until you pick a type; one a scanned mesh uses as its diffuse, or a GRAS model's diffuse, does not wait. See docs/wiki/Texture-Types.md#texture-sets.
- A set of only `_n`, `_sk` and `_wet` maps with the Advanced Skin shader is a shared skin set: its maps are skin maps and it warns of no missing diffuse or `_rfaos`. Its `_wet` and `_detail_n` join it; for every other set the join still follows the set's maps, not its chosen shader.
- An explicit `alpha.policy = "remove"` on a colour map whose alpha varies is opaque colour to the preset's rules, as a mesh `remove` is: under cs-compact it is BC1, not BC7.
- A cutout texture that is resized (a `resize` mode, or a size that is not a power of two) keeps its source's alpha-test coverage on every mip, the largest included; it used to keep the coverage of its resized largest mip, so thin cutouts could lose texels. Under `if-changed`, every diffuse, PBR albedo, UI/sky and skin albedo output is written again once; only resized cutouts change.
- A helper shared into another set, or joined under a hand-set role, gives that set's packed output its own card and `[files]` key (`x_rmaos`), so fills and recipes set on it reach it and a `[files]` entry on it is no longer `CFG-FILE-UNMATCHED`, and an output name or texture-set record on that set puts it in the set's own folder; settings under the old key are not moved.
- An `_rmaos`, `_rfaos` or complex `_m` of another shape or a non-power-of-two size than its `_n` gets the variance bake instead of `SET-BAKE-RATIO`; a member with one mip level is not baked.
- A renamed PGPatcher set can have more than one match or a path contains again: its entry then keeps its matches and names the renamed files in slot commands instead of writing `rename`; a set with one match writes `match_diffuse` + `rename` as before. The "not written" markers are gone.
- PGPatcher JSON: every PBR set gets its entry, also with no PBR albedo, no mesh or no record; with no albedo the mesh keeps its own diffuse.
- Also export leaves out a PBR set whose recipe failed, with the note "not derived: N map(s) failed in the PBR export". A set with `packing.prefer = raw` and mismatched raw maps is left out too, although its pre-packed `_rmaos` converts.
- A texture whose alpha a helper fills is checked on the filled image, so its warnings and readouts see the filled alpha.
- Fixed in packing and the bake:
  - a packed output whose source feeds some channels inverted and others not re-encodes when that source's invert is toggled; under `if-changed` every such output is written again once;
  - a pre-packed `_rmaos` or `_rfaos` with a flat alpha takes a separate specular into that alpha; an alpha with content, or another loose map beside the image, still keeps the file;
  - two raw maps of one name (`mouth_ao.psd` and `mouth_ao.png`) are no longer `IN-DUPLICATE`: the first by path feeds the channel and the other is `PACK-UNUSED-INPUT`. Only a raw map, a skin `_f` or a normal layer you set by hand counts; two normal layers found by name stay duplicates;
  - not fully fixed: a twin removed from its set with **Remove from set** still makes a set of its own, and writes the same output as the first, until the groups work;
  - the variance bake no longer changes mip 0 of an `_rmaos`, `_rfaos` or complex `_m`, which matters when it is smaller than its `_n`. These types re-encode once.
- Fixed in inputs and outputs:
  - an export folder inside the opened folder no longer moves the output root; before, the second export wrote a flat copy without the `textures` folder. A project that already flipped goes back to the `textures` paths on its next export; the flat copy and its `_sdc` manifest stay on disk, so delete them yourself;
  - a set mapped to a texture set record, or to a target file, with an `_s` backlight map no longer blocks the export with a collision against itself;
  - a file link (symlink) whose target is in the output folder is no longer read as an input, unless the run is in place.

### GUI
- The 3D preview uses Community Shaders 1.9.0 (AIO build 2026-10-03) built into Tessalith, with its default settings, and works with no Community Shaders installed. It no longer looks for your Community Shaders folder, so **Shader folder…**, the "Community Shaders not found" line and the "moved/updated" prompt are gone, and your own CS settings, enabled features and Game Gamma no longer change the preview. An old `shaders` key in `gui.toml` is ignored. See docs/wiki/GUI-Set-Preview-3D.md.
- Set groups: the Sets column shows each group as a header with its name, its set count and the worst status of its sets, with its sets indented under it.
  - Click the header to fold it (kept per project in `gui.toml`). **Move to group** is in a set's and a selection's right-click menu, and a set dropped on a header joins it.
  - A group sits where its first set sits. Deleting a set takes it out of its group, and Undo puts it back.
  - Each group is a `[[groups]]` table in `sdc-project.toml` with a `name`, the `sets` in it and `excluded`. See docs/wiki/GUI-Sets-Column.md#groups.
- **Export set**, **Export n sets** and **Export group** export only those sets, plus any set they borrow a slot from; the rest of the export folder, its per-set JSON and its PGPatcher JSON entries stay as they are. **Exclude from export** on a group header leaves its sets out of every whole-project export, Also export's Vanilla and CM folders included, until **Include in export**. Also export runs only on a whole-project export. `sdc convert` exports everything as before. See docs/wiki/GUI-Review-and-Export.md#exporting-part-of-the-project.
- **Delete set** works on every set: its textures go to *no set* and the automatic set doesn't come back, even after a new plan. **Remove member** puts the texture in no set too, also the only one in a set and one you moved in. A texture in no set is on no card, isn't written, shows **No set** in the Textures column, counts for no warning, question or Undecided total, and doesn't make its same-named twin `IN-DUPLICATE`. Drag it onto a card, or use **Back to its automatic set**. The list is `no_set` under `[project]` in `sdc-project.toml`. See docs/wiki/GUI-Sets-Column.md#textures-in-no-set.
- A set can share another set's helper (an AO, a roughness, a mask) with no copy:
  - the set it is shared with packs or fills from it as if it were its own, writing in that set's folder under that set's name; a share writes no file of its own;
  - a shared roughness makes a `cs` set PBR, and a helper in no set can be shared too;
  - in the GUI, drag a helper onto another set's card and pick **Share (use this file here too, no copy)**; a helper in no set is dragged from its row in the Textures column;
  - the set editor (**Stop sharing**), the helper panel (**Shared with**) and the **Source** picker list shared helpers; one only another set uses reads `used by <set>`;
  - the line is `share` in the set's `sdc-project.toml` entry. See docs/wiki/GUI-Set-Editor.md#shared-helpers.
- A set can be mapped to a texture set record:
  - **Map to target…** opens a picker over a read-only target mod's records, mesh paths and texture file bases (the scan's winning records when no target mod is set), with **Change mapping…** and **Remove mapping** once mapped;
  - the card shows `Record: EDID (0x814, plugin)`, a slot the record supplies reads "From record: file", and after a scan a changed record raises a Problems row with **Use new paths**;
  - a mapped set writes each file in a slot the record names to the record's path, the `.csskin.json` follows the diffuse, and other files keep theirs;
  - the mapping is `[sets.txst]` in `sdc-project.toml`;
  - an empty slot borrows from the set that writes the record's path (one `_n` written), or counts as supplied when no set writes it;
  - a skin set that takes its normal this way also takes that set's `_wet` and `_detail_n`, and a shared-map set of a skin set becomes Advanced skin itself;
  - its own file, an explicit borrow and a pin win; **Clear** turns a fill off (`no_fill`) and **From <set>** turns it back on.
- **Rename outputs** appears only on PGPatcher PBR sets on Community Shaders; with no such set selected it leaves the menus and the dialog's mode switch, and a vanilla set renames through Map to target. A set that already has an `output_name` keeps writing under it, and the set editor can clear it.
- **Rename outputs** can move a PGPatcher PBR set's outputs to another folder (*Whole path*, or a path such as `armor\steel\plate` in **Rename**); Outputs rows show game paths.
- The texture panel's rows line up in one label and one control column. The Colour group is gone: **Input content** (was Content) and **DDS tag** are in Compression, after Format. Picking another format keeps the DDS tag when that format allows it.
- In the texture panel, **Helper** is a tick under Sub-type; unticking a helper writes `helper.role = "none"`, as **Not a helper** did.
- Setting rows of the texture and bulk panels and the Helper tick have a **?** after the label; hovering it or the label says what the row does.
- The alpha question has a **Confirm** button beside its dropdown, in the texture panel, Problems and Review, that keeps the proposed type.
- NIF Edit no longer edits clips (add, remove, rename, timing, Convert to clips). Existing clips still play, and the keys of a clip-driven controller stay editable. A saved edit drops its clip edits when it opens.
- The skin card edits the 22 parameters of the new Community Shaders contract in six groups. Values saved under the old names (`SkinMainRoughness`, `F0`, `UseSSS`, `sssWidth` and the rest) are not translated: the next edit of the set removes them and the card starts from not set.
- A shared skin set reads "shared" on its card, shows only its maps, writes no `.csskin.json` and shows no skin warning.
- Set cards:
  - each helper is a badge on the corner of the slot chip it fills, with the file and its fill on hover ("fills RMAOS R"); a click opens the helper panel;
  - empty chips and trailing tiles carry their letter or tag bottom-left, and 5 chips fit a 260-point Sets column (minimum 133 points);
  - a click anywhere free on a card opens the set, and the shader combo has its own row at the card's right.
- Sets column:
  - the search box and shader filter have their own names for screen readers, and the shader list shows how many sets use each shader;
  - filter counts are what a click shows, and the list starts at the top when a filter changes;
  - opening a set takes its room from Textures before Sets;
  - a search keeps the matched folder in a cut title;
  - status text is readable in both themes, and the texture settings checkboxes have names.
- A set line (`add` or `remove`) that names a file deleted from disk clears itself, with an Info line in Messages, instead of leaving a red **?** chip. It is not an undo step. Nothing is cleared while the plan has no files or the project folder is missing, a line is kept when the file's own folder is missing, and borrows keep their chip.
- A set no longer warns `SHADER-MISSING-MAP` for a map a scanned mesh or a winning texture set record already supplies beside its diffuse (GUI only).
- Problems: a set no mesh or record uses yet, or with no albedo, shows an info row and is still exported; collisions and mismatches stay warnings.
- Problems has a **Kinds ▾** menu that hides kinds of warning and info row in a project. Review still lists every warning.
- The analysis cache's limit is 500 MB (was 200 MB) and thumbnails are stored compressed. Set it with **Analysis cache limit** under Advanced → Cache (`analysis_cache_mb` in `gui.toml`); a new limit applies the next time Tessalith starts. Entries an older version wrote still read.
- A cube DDS opened as a source previews its whole cross within the preview limit instead of decoding several GB first; one with no small enough mip is not previewed and says so.
- Fixed in the Sets column:
  - opening a set in a narrow window no longer leaves its card out of view;
  - the "hidden by the Sets filter" line wraps, with **Clear filter** below it;
  - long card titles are cut in the middle so the leaf stays;
  - the "Drop here to start a new set" hint is grey instead of amber;
  - dragging a group's first set down onto a card drops the group where the insertion line shows, and dropping it on a set of its own group does nothing;
  - a set with a PBR map but no PBR albedo (a lone `_f`) says "PBR → JSON" on Community Shaders and "PBR, no JSON" elsewhere, not PBR over a "vanilla" pill;
  - an Advanced skin set's packed roughness slot says RFAOS, not RMAOS.
- Fixed in the set editor and renaming:
  - changing a set's input name also renames it in the project order and in other sets' borrows when it has no entry in `sdc-project.toml`;
  - **Rename inputs** and the input name box read a preset's suffix aliases, so a member named by an alias keeps its suffix;
  - renaming a set to the name of an automatic set the engine still makes is refused with the reason; before, the set lost its settings;
  - renaming an Advanced skin set's outputs, or giving it an input name, keeps the `_wet` and `_detail_n` suffixes, and Rename refuses two outputs of one set on one name;
  - the input name box shows `body` for `body_albedo`, so typed names no longer snap back or double the suffix;
  - **Clear** and **From this set** on a borrowed slot drop the borrow.
- Fixed in the texture and helper panels:
  - changing a texture's sub-type clears a format and DDS tag the new type does not allow, also on the quick re-plan;
  - Copy settings also writes a field another ticked field unlocks on the target, such as the alpha threshold with a cutout policy;
  - clicking a centre tab commits the text field being edited; before, the typed value was lost;
  - the helper panel's Fills rows line up, one line per target, and a packed target is named by its output (`bake_1001_rmaos R`).
- Fixed in the previews:
  - in the set preview, a member that stops being blocked is simulated again, so its "will be skipped" row clears and its material is patched;
  - a failed preview shows the error as plain text instead of Rust debug output;
  - CS hair self-shadow no longer leaves hair lit by ambient light only.
- Fixed in Problems and the path pickers:
  - rows about a packed channel or a shader's map say which map and channel, not "add the missing map";
  - textures named only in a texture set record (TXST) are offered by the path pickers;
  - the path pickers and the missing-map check read a record's slots by lighting slot, so its `_rmaos` no longer shows as slot 3 or its `_sk` as a height.
- **Export set**, **Export n sets** and **Export group** keep their sets when you choose or change the export folder while their Review is open or the export waits for a plan; before, the export wrote nothing.
- **Export set**, **Export n sets** and **Export group** with an Also tick check the PBR folder they write, not the export folder.
- In NIF Edit, a texture path typed without Enter is kept when you click a tab or another control, and the click's own edit is kept too; a **Fix** on that same slot is dropped.
- NIF Edit no longer takes an export folder that holds the mesh it edits: the NIF's row is blocked with the reason until you choose another folder.
- The analysis cache's size prune keeps the entries you use: opening a folder refreshes its entry's time when it is over a day old.
- The line shown when the toast's Undo comes too late says: press Ctrl+Z to undo or Ctrl+Y to redo.

### CLI
- New `sdc uv <PATTERN>` writes an image of a texture's UV islands, from the GUI's scan database or `--meshes`; it replaces the GUI's UV coverage checker.
- New `sdc dilate <PATTERN>...` fills the texels outside a `_matid` mask or the `_uvmask` image `sdc uv` writes, keeps the masked texels, and writes to a `dilated` folder.
- `sdc dilate` never replaces an input of the same run, or the `--mask` file, with or without `--overwrite`; that input writes nothing and the run exits 1.
- `sdc validate` reads the alpha of all six faces of a cube DDS, so a marker from `sdc cubemap-marker` no longer fails `VAL-ALPHA-GUARANTEE`.

### Common
- Tessalith 3.0.0 also carries the 2.1 work, which was never released on its own.
- The engine (`engine`, `encoders-sys`) is now GPL-3.0-or-later like the rest of Tessalith; it was MPL-2.0. The vendored encoders keep their own licences.
- **Generate from normal map** is removed: the dialog, **Regenerate…**, **Delete generated file…**, the "generated" marker and the stale-map row (`GEN-STALE`) are gone, with the engine solver behind them. Files named `_generated` are still read as ordinary sources (`GEN-REPLACED`, `GEN-AO`, and `_curves_generated` for Also export), so make a height, AO or curvature map in another tool and name it that way. An `allow` list or `--allow` that names `GEN-STALE` is refused with "removed in 3.0". An old `[generated]` table in `sdc-project.toml` loads without a message and is left as it is.
- The UV coverage checker is removed from the GUI: the preview's **UV coverage** toggle, **Check all UV coverage** and **Stop checking UV coverage**, the UV switch under Advanced → Checks, and the `CHK-UV-GUTTER` warning. An `allow` list or `--allow` that names `CHK-UV-GUTTER` is refused with "removed in 3.0" and a hint to use `sdc uv`. An old `uv` key under `[checks]` in `gui.toml` is ignored.
- The GUI records an alpha the scanned meshes drop (`remove` on a colour map whose alpha varies) in `sdc.toml`, so `sdc convert` plans it the same.
- New wiki page, Specular reference: the F0 of 81 non-metal materials and the albedo colour of 39 metals, for setting **Specular level** on a True PBR set.

## 2.0.0

### Main
- Every output re-encodes once, and records written by 1.x are stale.
- NVTT and many keys, codes and commands are removed; a config, preset or allow list that names a removed key or code is an error that says so.
- BC6H keeps small bright highlights, BC1 can keep 1-bit alpha, and every output with mips is a power of two.
- XPMF profiles for Landscape sets, a flat **Meshes** list, and a Review that only holds what blocks or needs an answer.

### Engine
- 2.0.0 re-encodes every output once (one encode version for every texture type). Records written by 1.x are stale, so the next export writes them again. The version change alone changes no bytes; bytes change only where a line below says so.
- BC1 and BC3 colour encode for NVIDIA and AMD together (rgbcx `cBC1Dual`); every BC1 and BC3 output re-encodes once. `--bc1-decoder` and the GUI's BC1 decoder setting are gone (a `bc1_model` key in a config is an error that says so; an old `gui.toml` with `bc1_decoder` still loads). Validation, previews and readouts decode BC1 as NVIDIA does; a BC1 DDS read as an input keeps the exact decode.
- BC6H (HDR) at encoder effort `slowest` and `max` uses a peak-preserving mode: small, very bright highlights such as a sun keep their brightness (venice_sunset's peak goes from 0.22 to 0.92 of the source). Other blocks encode as `veryslow`. BC6H now uses `slowest` unless you set the effort yourself (a config, preset, rule, `[files]` entry or `--set`; `veryslow` still gives the plain mode), including a texture of another type set to BC6H by hand. An 8-bit emissive stays BC7 at `veryslow`. `fast-preview` keeps `fast`.
- Every output with mips is a power of two: the longer side rounds up when it is within 5 % of the next power of two and down otherwise, and the shorter side keeps the shape, rounding up within 15 % (1000x1000 becomes 1024x1024, 1800x1800 becomes 1024x1024, 1024x768 becomes 1024x512; the rule is in docs/wiki/Project-Config-Fields.md#format-and-size). A side that grows is enlarged with linear interpolation. Cube faces round the same way.
  - Such sources no longer stop with `DIM-NPOT`; it is a warning, raised only for a texture with `mips.levels = "none"`, which keeps its size.
  - `resize = "pot-down"` and `drop_top_mip` (the Advanced **Half size** tick and the **Resize to a power of two** button) are removed, and a config, preset or `--set` naming either is an error that says so.
  - `resize` gains `quarter` and `eighth`, and each halving stops at `resize_floor` (512, the GUI's **Size floor**); height maps under `half` go down to 256, so under `cs-compact` and `vanilla-compact` a 512 height map with no diffuse in its set shrinks to 256 (one beside a diffuse is measured from it, see `resize_relative_to`).
- BC3 alpha, BC4 and BC5 use a better block search (cutout alpha about +3 dB); existing BC3, BC4 and BC5 outputs re-encode once. BC4 and BC5 take about 1.7 to 1.9 times as long and BC3 under 10 % longer, the `fast` presets included.
- The BC3 alpha guard uses each texture's alpha-test value (`alpha.threshold`, `alpha.compare` or its meshes') instead of 128; at the default threshold the output is unchanged.
- New output format `rgb8` (24-bit B8G8R8 with a legacy header, as vanilla tint masks) refuses kept alpha (`FMT-RGB8-ALPHA`), `_SRGB` and `header = "dx10"`; existing outputs do not change.
- DDS inputs also read 24-bit R8G8B8, A8L8 and L16 (from the high byte), and the 3D view loads them as body textures; A8L8 and L16 are never written.
- BC1 and RGB8 are accepted on a type with `data` alpha when that alpha is empty (none, or 255 everywhere). Any other `data` alpha still raises `FMT-BC1-ALPHA` or `FMT-RGB8-ALPHA`, and a `complex_material` stays refused for BC1.
- Alpha counts as opaque when only stray texels are below 251 (under 0.1 % of the image, no connected group over 16). Such a texture no longer asks about its alpha or raises `LOSS-ALPHA-DATA`, and one blocked or asked only because of them converts with its alpha removed by default (a complex `_m` becomes an env mask with parallax off); an explicit `alpha.policy` is honoured as before. Bytes for files that were not affected do not change, cached image analysis is recomputed once, and `sdc validate` reads a stored DDS the same way.
- `channels.grayscale_source` also takes `g`, `b` and `a` (it had `r` and `luma`); the default stays `r` and no existing output changes. `CHAN-NOT-GRAY` names the pick, and for `g`, `b` or `a` fires only when that channel is flat. `helper.read` on a raw map still picks for that map alone.
- New sub-type `gray` in the type picker's Grayscale maps group: a plain grey map written as BC4 (the default) or R8, that you pick on the file.
- Krita and OpenRaster files (`.kra`, `.ora`) are not read: they are reported as `IN-DECODE`. Export the image as PNG from the editor.
- Mip filter: Tent is allowed on `cutout`, `blend` and `cutout_blend` colour and weights each tap by the source alpha, so transparent colour does not bleed into the opaque edge; alpha stays the area-exact box. Box is the default and its output does not change; a texture that set `mips.filter = "tent"` on such colour used box in 1.x and now writes the tent.
- Packed, derived and alpha-fill sources of different sizes but one aspect ratio are enlarged to the largest (`PACK-SOURCE-RESIZED`) instead of refused; another ratio still fails (`PACK-SIZE-MISMATCH`). No existing output changes.
- `vanilla-quality` (and `vanilla-compact`, which inherits it) encodes `diffuse` and `glow` perceptually in BC1, BC3 and BC7, so those outputs re-encode once; where the alpha is `data` the preset's value drops out instead of raising `FMT-PERCEPTUAL-DATA`. `cs-quality`, `cs-compact` and `fast-preview` are unchanged. `VAL-MIP-ERROR` scores a perceptual BC1, BC3 or BC7 texture by Rec.709 luma PSNR, and `sdc presets show` and the preset editor show a BC6H texture's effective effort.

### GUI
- Meshes view: one flat list of NIF files titled **Meshes**, with a search over path or mod, an **Any mod** picker and chips (Wins, All, Overridden, Conflicted, Problems). Mod chips sit on the rows. **Show in Meshes** from a texture's Used by meshes adds a "Uses <texture>" chip.
  - Upgrading from 1.1: the scan database is emptied once; scan again in the Meshes view.
- Review only holds what blocks or needs an answer: blockers, undecided textures and the Keep or Overwrite questions.
  - Its Warnings column (the ticks and **Acknowledge all**), the half-size question and the **Stale outputs** list with **Delete** are gone. Tessalith no longer offers to delete old outputs; they stay in the export folder.
  - Export pitfalls are ordinary Warning rows in Problems and never hold back Export.
  - Review opens at 40 % of the window height, waits for overwrite answers and offers hand remedies as row buttons. Enter never saves, deletes or exports; Esc only closes.
- Removed from the Meshes view and the 3D preview:
  - **Plugin file references…** (the Missing and Unused window) and the set editor's **Used by plugins**;
  - **Show inert**: **Plugin overrides** lists every winning record that uses the mesh;
  - the **Stale patch** chip, the "PGPatcher output is out of date" banner with **Show list**, and the "PGPatcher check" line;
  - **Scan without PGPatcher output**: with PGPatcher running, the banner says to close it and press **Retry**;
  - the mod-level **Generated** chip, and the shape card's Details lines other than which mod each texture comes from;
  - the **UV checker** debug view;
  - the 3D frame-time footer line and the "CS settings: N fields unset" line;
  - the preview timing log (`SDC_PREVIEW_LOG`), the Details **Timings** section and the scan's per-step timings and "N ms"; "Scanned in N s" stays;
  - `set_preview_max` in `gui.toml` (ignored if present).
- Meshes view, shape cards:
  - a **Texture set** dropdown previews the alternate texture sets that plugin records assign to the shape, in the 3D view only;
  - an **Advanced Skin preview** card on Face Tint and Skin Tint shapes picks the RFAOS and wetness maps and a **Wet amount** from 0 to 1, for the preview only.
- NIF edits in the worklist: NIF warnings are worklist rows, **Export NIF** is a Review row with **Diff…**, and NIF edits need an export folder you chose.
  - An empty RMAOS slot is an amber row, and cancelling Review writes no NIF edits.
  - Upgrading from 1.1: NIF edits made without an export folder are in `mods\sdc NIF Edits`. Choose that folder in **Export to ▾** to reopen them.
- Header and editor:
  - **Export** stays neutral until the project is clean, and there is no inherited export folder;
  - **Mode** moved to the **Presets** tab (This project), **Export to** reads "not chosen" until a folder is chosen (**More ▾** only with no project open);
  - Review's button is **Choose the export folder…**, and the header's Review/Export text counts NIF edits, also with no folder open;
  - the set editor is one scrolling column, with helpers in a collapsible group;
  - Presets and the TruePBR JSON editor are centre-column tabs with **Pop out**, and a built-in preset offers only Duplicate;
  - one type picker, Problems rows that accept their suggestion in one click, diagnostic codes on the hover and in Messages, and plainer labels.
- Renamed: *Pin this slot (always use this file)*, *Keep the original texture* / *Let PGPatcher replace the texture*, the **PGPatcher JSON** editor (was TruePBR JSON) and its **+ Add a delete section**.
- GUI settings removed (their `gui.toml` keys are ignored and dropped at the next save):
  - **Worker threads** and **Memory budget** (Advanced → Batch): the GUI runs the engine with its defaults, and the copied CLI command no longer carries `--jobs` (`sdc convert --jobs` and `--mem-budget` stay);
  - **Largest previewed side** and **Allow 16384 previews**: previews go up to 4096 pixels on a side, or the GPU's limit when that is lower;
  - **Reduce motion**, with all the motion it governed: toasts, progress bars, fades, flashes and the scroll to a moved set show their end state at once.
- The **Measure whether full size adds anything** switch in Advanced is gone and Export never asks about half size; **Low detail** warns in Problems. An old `[checks] drop_top_mip` line in `gui.toml` is ignored.
- Preview: **Pin this result**, the Compare controls, the `P` key and the **Split** layout are removed, with the **Side by side** button and the `preview_layout` setting; the preview shows the source beside the encode. An old `gui.toml` with `preview_layout` loads, and the key drops on the next save.
- The alpha question is one **Alpha type** dropdown set to the proposed type, with one Problems line; the `Decide…` menu is gone and Enter on the row confirms the type shown. Choices are written as before.
- The 3D preview's reflection cube is GGX-prefiltered as Community Shaders does it, so rough surfaces don't show sharp streaks.
- The 3D **In game** preview simulates PGPatcher 2.3.1: a JSON that would crash the game stops the run, and `disabled` in a complex material JSON is honoured.
- Unsaved edits survive a crash: the next open restores them, with a toast that can undo it. After a lost graphics device the app restarts.
- A DDS input can be re-encoded (**Re-encode this file**, or **Re-encode *n* DDS files** in the bulk panel) and shows its stored image; an all-DDS set is a set.
- The input name box edits the whole path by segment (double-click, Ctrl+Left/Right, Ctrl+Up/Down lists); the path lock rail is gone.
- The command palette's Enter acts only after you type or move the highlight, and automatic types alone no longer ask on close.
- In the Meshes view with a NIF selected, the bottom panel leaves room for the 3D preview.
- The TruePBR editors list a feature's group (Coat, Emissive, Glint, Fuzz) only while the feature is on, and mark values of an off feature "kept, not used". Nothing in the JSON changes.
- A PGPatcher feature clash in Problems offers **Turn off X** and **Turn off Y**, where 1.x offered one button for the later feature.
- A `DERIVE-NIF-SUGGEST` row in Problems has no **Show in Messages** button: its values are on the row's hover.
- The GUI's JSON Lines export report leaves out the per-mip progress events.
- Fixed in the texture panel and previews:
  - typing a value into a pack fill box is one edit (one undo step), applied when you leave the box;
  - the 2D and set previews update when a helper's Invert or Read, a bake, a cube face or a derive source changes;
  - dragging the Alpha threshold slider on a shared alpha property keeps the split;
  - an edit on a large project no longer blocks the texture panel for a whole re-plan: on 10,000 textures it takes the next edit after 0.13 s (was 10.4 s);
  - the scan-database read after a re-plan no longer greys the panel;
  - the tile of a stored HDR DDS (BC6H, RGBA16F, RGBA32F) is tone-mapped like the preview, and the preview no longer turns a negative value bright;
  - Up and Down move through the helper rows under the tiles, and a re-plan of unchanged files no longer reloads each target an alpha helper fills.
- Fixed elsewhere in the GUI:
  - a greyed-out set control says why it is read-only (the `sdc-project.toml` error);
  - NIF validate reads non-ASCII texture paths and BSX names as Windows-1252, the same as apply;
  - renaming a large selection no longer slows down quadratically;
  - the Sets column: Tab and screen readers reach a card scrolled out of view, card heights follow a new width at once, and a far Go to set lands the set at the top;
  - the Sets column's first card in view stays put while the heights above it are learned;
  - the 3D settings window keeps its saved size.

### CLI
- Removed from `sdc`: `presets diff`, `presets export`, `presets validate`, `convert --fill` (use `--set packing.fill.<role>=<value>`) and `encoders` (`sdc --version` prints the encoder versions after the engine version).
- In `--json` output a `set_resolved` event's pack jobs lose `hand_placed`, and every packed source's `fill` names its channels (`ch:<rgba>`); the event schema version stays 2.

### Common
- XPMF profiles: a Landscape or PBR Landscape set can write `SKSE\Plugins\XPMF\tessalith_<set>.json` on Export, from an **XPMF profile** card in the set editor. Landscape sets get two optional maps, **Projected noise** (`_noise`, written as BC4) and **Detail normal**, that the profile points at, and the 3D preview's Material object layer shows the profile's textures and coverage. An Also export with Vanilla ticked writes those two maps and a `pbr = false` copy of the profile into the Vanilla folder too. See docs/wiki/XPMF-Profiles.md.
  - Upgrading from 1.1: in a landscape set, `_detail` and `_detailnorm` are the set's detail normal and no longer blend into `_n`; a landscape set's `_noise` is written as BC4 with no action by you. A set that had a `_detail` or `_noise` file now writes those outputs, and its `_n` changes (the detail blend is gone).
  - Upgrading from 1.1: `noise` is a file suffix, so every `*_noise.png` joins the set of its base name (`perlin_noise.png` joins set `perlin`; a `[sets."../perlin_noise"]` entry no longer matches). A user preset suffix alias named `noise` is refused on load (`CFG-PRESET-SKIPPED`; `--preset-file` exits 2).
- BC1 can keep 1-bit alpha: turn on `encoder.bc1_alpha` (GUI: **1-bit alpha** in the Alpha group, BC1 only) for a `cutout`, `blend` or `cutout_blend` texture. Texels below the alpha-test cutoff become transparent black, and a new warning, `ALPHA-BC1-ONE-BIT`, flags sources with soft alpha. See docs/wiki/Texture-Types.md#alpha-policies.
  - Upgrading from 1.1: `encoder.bc1_transparent_black` is removed; a config or preset that still has the line, even `= false`, is an error that names `encoder.bc1_alpha`. Delete the line.
- NVTT (the optional BC7/BC6H encoder, not bundled) removed: `encoder.backend = "nvtt"` and `--nvtt` now fail (as does an allow list naming `ENC-NVTT-MISSING`, `ENC-NVTT-VERSION` or `ENC-NVTT-FAILED`); re-encode with the built-in encoders. The GUI loses the NVTT section in Advanced, the Encoder row in the texture panel and the Textures column's Encoder filter, and `sdc encoders` stops looking for NVTT. `VAL-BC6H-PEAK` advice is now only `encoder.effort = "slowest"`.
- The format alone picks the encoder: `encoder.backend` and `encoder.rgbcx_level` are removed (BC1 and BC3 colour always use rgbcx level 18, the value every built-in preset set), and a config, preset or `--set` that names either is an error that says so. The GUI loses the rgbcx level row in Advanced. Output bytes do not change.
- Diagnostic codes removed; an allow list naming one is an error that says so:
  - `IN-FLOAT-LDR`, which was never emitted;
  - fifteen info and low-value warning codes that gave the user nothing to act on: `LOSS-BITDEPTH`, `CHAN-CONSTANT-ALPHA-DATA`, `CHAN-NORMAL-SHORT`, `ALPHA-254`, `ALPHA-NEAR-OPAQUE`, `ALPHA-PBR-NORMAL-DROPPED`, `IN-ICC-IGNORED`, `SKIN-WET-FORM`, `PACK-ORM-OVERRIDDEN`, `RNM-AO-MISSING`, `DERIVE-NO-SCAN`, `DERIVE-NO-ENVMAP`, `CHAN-AO-INVERTED` and `CHAN-GLOSS-AS-ROUGH` and `SET-COMPANION-OUTSIDE`. What each reported is no longer reported; decisions and output bytes do not change.
- The re-encode report is removed: `sdc convert` no longer prints what the new version re-encodes, and the GUI's Review no longer lists it. A record written by 1.x is still stale and re-encodes. Cached image analysis is recomputed once.
- CLI and GUI extras removed:
  - `.dds.json` sidecars: `sdc convert --sidecar` and the `OUT-SIDECAR-KEPT` code are gone, and Tessalith neither writes nor deletes `.dds.json` files. One left by 1.x stays on disk; delete it by hand.
  - `sdc patch-header`, the `DDS-HEADER-PATCHED` and `DDS-HEADER-UNPATCHABLE` codes, and the GUI's header check, **Tag on patch** and **Patch header…**. Re-encode the file from its source image instead.
  - An allow list naming `OUT-SIDECAR-KEPT`, `DDS-HEADER-PATCHED` or `DDS-HEADER-UNPATCHABLE` is an error that says so.
- `rfaos` is no longer read as a sub-type: use `skin_rfaos`. A key or value that 2.0 removed is an error that names every such key (ten, then a count) and its fix, in `sdc.toml`, presets and `--set`; the GUI opens such a file read-only. A user preset skipped for one is a Problems row with the reason, and a project that names it says it was skipped instead of "not installed".
- The five `validation.*` thresholds (`min_mip_psnr_db`, `coverage_tolerance_pts`, `complex_m_warn_alpha`, `bc6h_min_peak_ratio`, `pgpatcher_non_white_share`) are fixed at the values every preset used; naming one is an error. `validation.mips` stays. Output bytes do not change.
  - The project-wide `[defaults] packing.fill` is removed the same way and its **Clear** line leaves the Advanced drawer: delete the `[defaults]` fill lines by hand and set fills per set on the packed output.
- A preset or `sdc.toml` that sets `subtype`, `target`, `category` or `resize_reference` in `[defaults]` or `[subtypes.X]` is now a load error that names the table and the key and says it has no effect there. Until now the three profile keys were ignored and `resize_reference` skewed the size checks. Delete the line.
- The Also export writes no zip, no `SHA256SUMS.txt` and no `conversion-report.md`. Output bytes do not change.
  - `[export] zip` is removed (a config, preset or `--set` that names it is an error that says so), and so are the warning codes `ALSO-ZIP-FAILED`, `ALSO-REPORT-FAILED` and `ALSO-OWNED-UNREADABLE` (an allow list naming one is an error).
  - The GUI loses the Review checkbox **Also write a zip of each folder** and the Problems row **Reset also.json**.
  - An Also export keeps no `_sdc/also.json`; one a 1.x export left is never read, rewritten or deleted. Files an earlier export left in the three folders are still listed in the export notes as "not written by this export".
  - After an Also export the command line prints those files, and the PBR sets left out of Vanilla and CM, as plain lines on stderr.
- `encoder.perceptual` also applies to BC1 and BC3 colour (Rec.709 luma); it stays off by default and `FMT-PERCEPTUAL-DATA` still refuses it on data maps. The GUI shows a **Perceptual** tick in Compression for BC1 and BC3, and the preset editor one for BC1, BC3 and BC7.
- New setting `resize_relative_to` (GUI: **Relative to**, next to Resize): `slot1` to `slot8` measure `resize` from the source size of the set's map in that texture-set slot instead of the texture's own size, and never enlarge. `cs-compact` and `vanilla-compact` use `slot1` for every map but the diffuse, so a normal or mask already exported smaller than its diffuse is no longer halved again. A map whose set has none or several maps in that slot is resized from its own size and gets the info code `RESIZE-NO-REFERENCE`.
- Automatic decisions (the ones Tessalith makes without asking) are recorded in `sdc.toml`, so the GUI and CLI agree on them.
- The **Value range** and **Plastic look** artist checks are removed (`CHK-RANGE`, `CHK-PLASTIC`), with the preview's **Range** overlay and their two switches in Advanced → Checks. An allow list naming either code is an error that says so, and an old `[checks]` line for either in `gui.toml` is ignored.
- The bc7e objects must carry both sdc patches: a tree whose `bc7e_ispc.h` lacks either marker no longer builds, so the mode-6 byte-patch fallback for `alpha.exact_opaque` and the `CFG-INVALID` refusal of `encoder.effort = "max"` are gone.
- The host plugins (chaiNNer, GIMP, Paint.NET, Photoshop) moved to branch `host-plugins` (bug fixes only, not kept in parity with the engine), with their pages. `main` no longer builds them.
- The measurement tool `sdc-bench` and the raw BC7 tuning data (CSV, TSV) moved from `main` to a local branch `bench`; the BC4 reference test lives in `encoders-sys` and `engine`.
- `docs/research/` is organised by format, with `docs/research/README.md` as the index, and the Known issues page is a section of Troubleshooting.

## 1.1.0

### Main
- Cubemaps: a new `cubemap` texture type, with a Cubemap section in the GUI and a new `sdc cubemap-marker`.
- Helper textures fill a channel of another output of their set, so some existing outputs change on the next export.

### Engine
- Cubemaps: a new `cubemap` texture type for `_e` environment maps and files under `textures\cubemaps\`. It reads six face files (`_posx` to `_negz`), crosses and strips, and existing cube DDS files, and writes a cube DDS with a full mip chain. See docs/wiki/Cubemaps.md.
  - `cubemap.*` settings in `sdc.toml` give four styles (`vanilla_metal`, `room`, `eye`, `hd`), face turns and flips, yaw and mirror, blur and colour adjustments. Colour uses Community Shaders' game curve (`pow(c, 1.6)`), not sRGB.
  - Files under `textures\cubemaps\` that 1.0.0 wrote as 2D are cubemaps: one shaped like a cross or strip is written as a cube, and any other shape (a square one, say) is skipped as unclear until you set `cubemap.layout`. Other texture types are unchanged.
- A set whose shader is Advanced Skin (saved in the GUI project, or `--set set:<id>.shader=advanced_skin`) is an Advanced skin set: its diffuse (inferred, or written as plain `diffuse`) becomes `skin_albedo`, and it packs `_rfaos` instead of `_rmaos` when it can build one. Existing Advanced Skin projects switch `_rmaos` to `_rfaos` on the next export; the old `_rmaos.dds` stays in the export folder until you delete it.
- `--on-existing if-changed` re-encodes only the texture types whose output changed in a new version. Upgrading from 1.0.0 re-encodes nothing.

### GUI
- Cubemaps in the GUI: a Cubemap section in the settings panel, a six-face cross preview, and Export to > Make marker cube... Settings are written to `sdc.toml`, so the GUI and CLI make the same bytes.
- The GUI keeps its image analyses in `%LOCALAPPDATA%\sdc\analysis-cache` (pruned to 200 MB at start, safe to delete), so reopening a folder reuses the analyses of unchanged files.

### CLI
- New `sdc cubemap-marker` writes the 1×1 dynamic-cubemap marker.
- New codes `CUBE-FACES` and `CUBE-NO-MIPS`. `sdc inspect` and `sdc validate` flag cubes wider than 1 pixel with one mip, a lit 1×1 marker, an sRGB cube, and 2D files named `_e` or under `textures\cubemaps\`. **`sdc validate` now fails those 2D files**, because the game reads them as cubes.

### Common
- Helper textures: raw maps and masks are *helpers* that fill a channel of another output of their set. An `_opacity` map fills the colour texture's alpha, and a `_specular` map fills the alpha of a non-PBR `_n` as well as its packed channel when the set packs one. See docs/wiki/Texture-Types.md#helper-textures.
  - You can set a helper's role (or make it *Not a helper* to convert it alone), the channels it fills (including the `_cnr` coat roughness, `_f` fuzz weight and `_s` subsurface weight alphas), the channel it is read from and Invert.
  - Set them in the GUI on the helper's panel and on a packed card's new Source picker, in `sdc.toml` with `helper.role`, `helper.fills`, `helper.read` and `helper.invert` on the helper file's `[files]` entry, and with `--set file:<glob>.helper.<key>=`.
  - In the GUI every helper is a row in a new Helpers group under the tiles (pill on by default).
- **Existing projects: some outputs change on the next export.** A set with a helper that 1.0.0 ignored, beside a target whose alpha is empty (none, fully opaque or flat), now fills that alpha: a colour texture beside an `_opacity` file, and a non-PBR `_n` beside a `_specular` file. That output gains an alpha and may change format (a BC1 diffuse moves to an alpha format). A target with a real alpha keeps it. `--on-existing if-changed` re-exports only those outputs (the helper is now recorded as a source of the output); nothing else re-encodes. To keep the old output, set `helper.role = "none"` on the helper (it is then converted on its own) or `helper.fills = []` (it is then not used).

## 1.0.0

### Main
- First official release: it covers everything since 0.8.0-alpha.2 (0.9.0 was never released).
- Edit NIF files on the Meshes page: shader and material fields, extra data, alpha properties and animation keys, written with **Export NIF**.
- New **Also export as Vanilla / Complex Material**, **Artist checks** and **BC7 weighting**.
- Every recorded output re-encodes once on the first `if-changed` run after you upgrade.

### Engine
- **Upgrading: one re-encode.** The version change makes every `--on-existing if-changed` run re-encode each recorded output once after you upgrade. The bump itself changes no pixels and no presets.
- Derived outputs (Also export) no longer re-encode when you move a project folder. The first `if-changed` run after upgrading re-encodes them once.
- Fixed in the engine:
  - followed links: recursive discovery follows folder links, and a link loop or a dead link is reported instead of hanging or being read back as input;
  - a NaN alpha pixel no longer turns an opaque float image almost opaque, and a corrupt PSD with no pixel data is refused instead of crashing;
  - the derive env-map gate finds the colour map by its own key (`_d` kept).

### GUI
- Meshes page: edit NIF files in the GUI. Change shader and material fields, edit extra data, add and remove alpha properties, and see the result in the 3D preview. **Export NIF** writes the edited mesh as a loose file into your Textures export folder (or an `sdc NIF Edits` mod in MO2). See docs/gui.md.
- Meshes page redesign:
  - shape cards update as you edit, and gain a Clips section, heel height, a known-extra-data list and controllers;
  - **Export NIF** is a footer that stays in view and names its work ("Export NIF · 3 edits", "Export NIF again"); Enter or Space on it never exports or overwrites.
- Animation: a clock with play, pause and scrub, a key editor with colour pickers, and controller editing (add, remove, retarget).
- The In game preview animates UV scroll, emissive, glossiness, specular, alpha and alpha threshold the way the game does.
- Export NIF drops the orphan blocks that your edits left behind; a mesh with no orphans exports byte-identical to before.
- Shader-flag checks: Skin Tint and FaceGen detail need their shader type, and a mesh that would crash the game or render black is an error that blocks export.
- Edit history: undo, redo, revert and Keep mine / Take source behave the same everywhere, and a refusal message goes away once it no longer applies.
- The 3D preview matches Community Shaders' deferred path more closely: **Accurate (deferred)** in the *View* menu, on by default. Missing textures show a fill instead of white.
- **Artist checks**: advice for banding, very dark or bright areas, normal-map curl and stepped height or metalness maps, under **Checks**; they never block an export.
- Fixed in the mod scan and Meshes:
  - MO2 files are read one line at a time, so a byte-order mark or a non-UTF-8 mod name no longer breaks the scan;
  - the loose-file walk skips only the actor facegen folder, so other folders are no longer missed;
  - a scan that is stopped, or one started while a mesh read is in flight, no longer leaves "Used by meshes" empty;
  - the Meshes path filter folds ASCII case only, and the NIF edit source ignores path-separator spelling (`/` or `\`);
  - a new 3D load no longer waits behind a replaced load's queued compiles.
- Fixed in renaming and the JSON editor:
  - Rename Inputs refuses two rows that would write the same output, and the JSON rename box refuses device and map-suffix names;
  - Fill from names checks slot clashes inside the batch, and a file dropped from Explorer onto a slot card gets the same slot 3 and 7 check as a drag inside the app;
  - the JSON editor's pending match pills stay visible, follow a mode change and shift when you remove a row, and Shift+F8 goes to the previous error.
- Fixed in keyboard shortcuts:
  - Ctrl+Shift+Z with nothing to redo no longer undoes, and Shift+Tab in the input-name box no longer takes the ghost suggestion;
  - a disabled shortcut yields to an enabled one on the same keys.
- Fixed elsewhere in the GUI:
  - moving a file back to its set, or a set that shares an extension-less key, splits and restores correctly;
  - the Also gate with no project open says to open a folder;
  - the presets' Delete confirmation is per preset;
  - Encode now pressed during an export runs when the export ends;
  - a non-Unicode path is left out of `gui.toml` instead of failing the settings save;
  - an edit that changes no text leaves the project clean, and a `[files]` lookup also finds a key without an extension.

### Common
- First official release. It covers everything since 0.8.0-alpha.2 (0.9.0 was never released).
- **Also export as Vanilla / Complex Material**: from a PBR set, write a vanilla or Complex Material version beside the PBR one. `_curves`, `_curvature` and `_cavity` files join their set as packing inputs instead of making their own set, and write nothing by themselves.
- **BC7 weighting** dropdown replaces the Perceptual check box: Linear (default), Perceptual, Alpha ×2, ×8 or ×16, for the built-in BC7 encoder only; other formats warn that it is ignored. The `encoder.bc7_weights` setting is also available from `--set`, `[files]` and rules. Output with the default setting is unchanged.
- A quoted dotted `[files]` key is a config error that names the field; before, the value was silently dropped.

## 0.8.0-alpha.2

### Main
- GUI layout v2: a rebuilt header, one dialog frame, a split-out Review tab and a Sets column with a filter.
- New bc7e quality level `encoder.effort = "max"`, off by default.

### Engine
- New bc7e quality level `encoder.effort = "max"` (sdc patch 0002, a wider search on top of `veryslow`), off by default, so the default output is unchanged.

### GUI
- GUI layout v2. The header is rebuilt, and dialogs share one frame with a fixed button order. The export Review tab is split out, the Sets column has a filter, and the Presets window and the 3D settings window have moved. See docs/gui.md.
- Set cards show their position number. **Move to…** in a set's menu takes a position or a set name; while a filter is on, it is the only way to reorder.
- The Sets column draws only the cards on screen, so it stays fast with hundreds of sets; Tab and screen readers reach only those, Ctrl+K and Move to… every set.
- Motion: toasts rise and fade, Export fades to the accent colour, progress bars glide, dragged textures show a ghost, and reordered sets and changed slots flash.
- Toasts stay while the pointer is on them, the columns fade in when a folder opens, and Ctrl+K, F1 and path autocomplete open at once.
- Rename dialog: a **Whole path** toggle (Inputs) runs Find, Replace, Prefix and Suffix over the folders too; the clipped *New* column is gone and *Output* shows the result.
- Fewer per-frame costs in the GUI; background-only reads (output sizes, *used by*, report save) may appear up to 250 ms later.

## 0.8.0-alpha.1 (first public alpha)

### Main
- Works out what each file is, packs loose maps into Skyrim's layouts, builds the mips and checks every output against Skyrim's rules.
- Upgrading from 0.7: the `cpm` target is gone, and some defaults change.
- This is an alpha: back up your mod folders first.

### Engine
- Works out what each file is from its name and folder, groups files into material sets, packs loose maps into Skyrim's layouts (`_rmaos`, `_rfaos`, complex `_m`), builds the mips and picks the BC format and the `_SRGB`/UNORM tag.
- Targets `cs` (Community Shaders with TruePBR, the default) and `vanilla` (which also packs the complex-material `_m` and complex grass).
- Inputs: PNG, TGA, TIFF, EXR, PSD/PSB. Output: BC1, BC3, BC4, BC5, BC6H, BC7.
- Coverage-preserving mips for cutout alpha, renormalised normal mips, normal-mip variance baked into TruePBR roughness.
- TruePBR: PGPatcher JSON written per set. Complex grass. Mod scan of MO2 meshes and plugins to decide each diffuse's alpha meaning and shader.

### GUI
- GUI with encoded-mip preview, pixel readout and a 3D preview.

### Common
- Tessalith converts a folder of source images to DDS for Skyrim SE/AE. The GUI (`tessalith.exe`) and the CLI (`sdc.exe`) share one engine and one per-project `sdc.toml`. This is an alpha: back up your mod folders first.
- Every output is decoded and checked against Skyrim's rules; `sdc validate` checks DDS files from other tools.

### Changes that matter when upgrading from 0.7

Breaking:

- **The `cpm` target is gone.** `cpm` in `--target`, `sdc.toml`, the user config or a preset is an error (exit 2), `--preset cpm-quality` no longer exists, and a user preset with `target = "cpm"` is skipped with `CFG-PRESET-SKIPPED`. Use `vanilla` with the set's shader on complex material instead.
- **Vanilla gains complex grass and complex material.** Under `vanilla` a set packs the complex `_m` only when its shader is complex material; every other vanilla set keeps the env-mask `_m`, so existing vanilla output is unchanged.
- **Plain `_normal`, `_nrm` and `_norm` default to DirectX green.** They no longer block or ask; an info line (`IN-GREEN-UNSTATED`) says DirectX was assumed. `_normalgl` still flips. For an OpenGL map set `channels.green_convention = "opengl"` or use the GUI's *Treat as OpenGL* button. JSON event output no longer has `needs: ["green_convention"]`.
- **Hair diffuse defaults to cutout + blend** (was cutout), with coverage mips on. Mesh evidence still wins.
- **A complex `_m` with no source alpha now writes alpha 0** (was 255, which Community Shaders reads as a plain env mask).
- **One PGPatcher match key per entry.** A renamed set writes `match_diffuse` + `rename` only, with no `matchN`.
- **Rules layer.** Every matching rule of a source (each preset, the user config, the project config) applies in file order, field by field, where before only the first matching rule of each source applied.
- **Skin sets write no PGPatcher JSON** (Advanced skin).
- **Re-encode once.** The version bump re-encodes each recorded output once under `--on-existing if-changed`. Pixel output and presets are otherwise unchanged.

### Known issues

See [docs/wiki/Troubleshooting.md](docs/wiki/Troubleshooting.md#known-issues).
