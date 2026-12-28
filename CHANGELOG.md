# Changelog

## Unreleased

- Fixed: an XPMF profile of a project whose folder holds mod folders named textures as `MyMod/textures/...`, which the game has no file at. It now names them from `textures/`, and existing profiles are written anew at the next export.
- Fixed: a set that borrows a slot from a set that borrows it from a refused file got a PGPatcher entry; it gets none, like the set between them.
- Fixed: outside Community Shaders, a borrowed map was not copied over the file Tessalith had itself exported at that name, which was reported as edited outside Tessalith.
- Fixed: an export with many packed source files slowed the window.
- Fixed: the advice for two files on one path named a `rename` that a set with a stored output name doesn't use.
- Fixed: a BC5 or RG8 picked for a PBR normal that a landscape (XPMF) profile or a coat slot also reads is now blocked: those shaders take blue as stored, so the surface was wrong in game.
- Fixed: **Also export** could make the Vanilla and Complex material files of a set from default values when one of its maps lost its place to another file.
- Fixed: **Also export** into a relative folder could list a file it had just written as not written.
- Fixed: with several folders that could not be read, **Open folder** in Problems could open a path that does not exist, and the summary of an export could list one twice or not at all.
- Fixed: an `[inputs]`-renamed albedo's `[files]` key for its complex `_m`, which works, was reported as matching nothing in the `--json` stream of an export (an **Also export** still sends the PBR folder's events there). Nor is the key of a packed file that could not be planned.
- Fixed: in the `--json` stream a shared map of a refused packed file could end twice, not at all, or as skipped a second way.
- Fixed: **Also export** did not name the helper channels it skipped for the Vanilla and Complex material folders only.
- Fixed: the helper panel offered channels of a packed output that packing then refused, and offered a fuzz map the metallic channel.
- The 3D view shows a face or body skin with its `.csskin.json` (Community Shaders' Advanced Skin): the file's values and textures. Scan your mods once more; an older scan doesn't list these files.
- Fixed: a colour typed by hand as whole numbers, such as `[1, 1, 1]`, was read as 0 to 255 and exported almost black. Write colours as 0 to 1; a hand-written 0 to 255 colour must be divided by 255.
- Fixed: **Remove** in the JSON editor, on a hand-written key with a dot, could delete another setting from the project.
- Fixed: copying an emissive colour to another set now copies the value the PGPatcher JSON gets.
- Fixed: `12 8` typed over a mixed **Threshold** was read as 128 and written to every selected texture.
- Fixed: the number boxes of the preset editor and of the complex material, CS PBR, skin and XPMF cards applied each digit as it was typed, and took `inf` as the end of the range.
- Fixed: clicking into a number box of those cards and leaving it could change the stored value.
- Fixed: **+1 more in Problems** could open an empty list.
- Fixed: **Go to set** and the JSON editor's **Show** could find nothing when the set changed at the same moment.
- Fixed: the refusal under a set's slots stayed after you unpinned the slot elsewhere or undid the pin.
- Fixed: the JSON editor's mesh folder picker found nothing when the search held a slash.
- Fixed: the JSON editor hid a hand-written key that only starts with `match`, or one that ends in `_on`.
- Fixed: **Export** in Review could write a file that Review did not list, or write a listed one differently, when a source was added or a preset was edited on disk while Review was open. No DDS, JSON or mesh is written now: Messages name what changed, and Review shows the new list for another press.
- Fixed: the set preview did not look for meshes and textures again after a mod scan.
- Fixed: marking one **unreadable file** row as intended also hid every other one, later ones too. Marks made on such rows before need making again.
- Fixed: with `packing.recipe = rfaos` from a preset or a config, a type change off Skin albedo moved the hand-set fills to an `_rmaos` output that was never built. They now stay on `_rfaos`.
- Fixed: a change to or from Skin albedo right after **Clear recipe**, or a Redo of it, could end in another packed output.
- Fixed: an extra-map row could not tell a kept DDS from another file of its output name, and offered only **Change shader…**.
- Fixed: Enter or Space on a note row of an undecided texture confirmed its alpha question.
- Fixed: a blocker of a set with no files of its own stood under Project, and the set read as ready or empty.
- Fixed: sets and files left out of an export still gave Problems rows that stopped **Export without review**.
- Fixed: the set preview kept the old picture when a file dated before 1970 was replaced by one of the same size.
- Fixed: an out-of-range setting was not named and opened no group.
- Fixed: a network share that no longer answers could freeze the window while the **Export to** menu, **Settings** or the **Files** tab looked up the export folder, and on a return to the window while it looked at the source files, the old files or the export folder. **Open export folder** and **Pack…** now stay off until the folder has answered.
- Fixed: in **Archives**, a report of old archives that had to be moved aside counted as seen while it was scrolled out of view, so the next close could end the app without showing it. The close now scrolls to it.
- Fixed: in **Archives**, the extract details grew past their room in a short window, **Shift+Tab** flashed a focus ring on **Extract**, and a screen reader's focus on it could jump to the button beside it.
- Fixed: **Pack** and **Create** could hold the window while the sizes of an archive open in **Archives** were still being read.
- Fixed: when a `gui.toml` that could not be read was kept as `gui.toml.bad` and the save then failed, the message did not say so.
- Fixed: a NIF edit file from a newer version with a step this one does not know, and a `sdc nif` command whose reader failed, now say so.
- Fixed: in the **Advanced Skin preview**, a wet amount raised while **Community Shaders features** was off did not show the wetness map when the features were turned on again.
- Fixed: a Unix socket file in the folder stopped **Create**; it is now skipped, as a link is. **Pack** skips it too: it stopped only on one named like a texture, and otherwise listed it among the files left loose.
- Fixed: a mesh scan that stopped before it started (the folder gone, or `modlist.txt` not readable) left the Meshes and Textures views treating the earlier scan as unfinished.
- Fixed: while a mesh scan ran, or after one was cancelled or failed, a set could say that no mesh of the latest scan uses its texture; after a scan that failed while reading the plugins, it could say the same of texture sets.
- Fixed: after **Stop the pack and close**, the Pack window stayed hidden behind a recovery report until the app closed.
- Fixed: an export stopped with **Stop the export and close** could close the app past a recovery report that **Create** had just raised.
- Fixed: closing the window right after approving NIF edits in Review with no project open, while minimized, could end the app without writing them.
- **Esc** closes the Meshes view's Mod Organizer 2 question, which now looks like the other dialogs. It comes back at the next start.
- Fixed: the Meshes view did not say why an MO2 instance, a skin card pick, an archive or a layer texture could not be read, and said an instance that does not load was not an MO2 mod. The 3D view's lists of problems now say how many more there are.
- Fixed: a pinned slot that was cleared showed no padlock on its set card.
- Fixed: **Map to target…** said a target mod folder that cannot be read has no plugin. It now says that the folder cannot be read, and why.
- Fixed: the **Failed** and **On its own** pills of the Textures view could count a packed file that their list does not show.
- Fixed: on a cubemap the **Filter** row offered filters such as Kaiser that a cubemap never uses, without saying so.
- Fixed: **Edge** was greyed out under the Box filter, so also on every normal and data map, although a texture that is enlarged, for example to a power of two, uses it. Set it to **Clamp** for a texture that doesn't tile.
- Fixed: an export could write into the target mod through a link or a junction on the way, for example a `textures` folder in the export folder that leads into that mod. The export now stops and names the folder. It also stops when the target mod can't be resolved, for example when it is a junction that leads nowhere or lies on a drive that isn't there.
- A **PBR normal** under Community Shaders is now written as BC5 by default: in an Advanced Skin set, and in a PBR set when the file is under `textures\pbr\`. It needs Community Shaders 2.1.0 or newer: an older one shows those surfaces almost black. To go back, set **Format** to BC7 for the type in your project or preset. It stays BC7 where something that reads the normal needs the blue channel (another set's shader, an XPMF profile or a coat slot), where the **Alpha** setting keeps a varying alpha (anything but **Remove**), and with **Normal base level** on Keep. PBR normals that move to BC5 are written again at the next export; a format you chose stays.
- Fixed: when **Pack** or **Create** could not put your old file back, it did not say why.
- Fixed: **Create** read every archive already there in full, its own twice, and could not be cancelled until it was done. It now reads only those that have the size of one it wrote, once, and **Cancel** takes effect between two of them. Another archive that cannot be read no longer stops the run.
- Fixed: a damaged or hostile plugin or BSA could use up all memory during a mod scan and end the app.
- Fixed: the window could hang while the menu of many selected sets that are in no group was open.
- Fixed: right after a **Texture type** change, bulk editing, **Green** and Copy settings could write other settings judged by the old type. They now wait for the plan.
- Fixed: the bulk **Texture type** list did not say which types some of the selected textures would refuse.
- Fixed: the bulk **Resize** row's "no effect" note counted textures that Resize does not write.
- Fixed: the mod scan ranked the archive of a plugin that is not on disk as active.
- Fixed: the mod scan missed the mods folder of an older Mod Organizer when its path has non-ASCII letters, and did not offer a portable one without `portable.txt`.
- Fixed: the mod scan missed a mod or plugin whose name has a curly quote, a dash or the euro sign when Mod Organizer's text file is not UTF-8.
- Fixed: **Scan a folder…** on a folder that is not there, such as one on an unplugged drive, emptied its scan results instead of saying so.
- Fixed: after a mod scan in one Tessalith window, the PBR cards of a second one, and its notes about files at a linked path, could keep the answers from before.
- Fixed: the **Browse** filter of a texture slot and of the skin card found no scanned texture for two words such as `body rfaos`. It now matches each word, in any order.
- Fixed: **Cancel** did nothing while a mod scan walked folders and archives.
- Fixed: a folder that could not be read during a mod scan lost its scan results, so the next scan read them all again.
- Fixed: after a mod scan failed in the plugin pass, plugin lists could show the load order of the scan before.
- Fixed: an unreadable `ParallaxGen_Diff.json` in overwrite was dropped without a word.
- Fixed: the mod scan could pause for a fifth of a second on large setups each time it looked for grass textures.
- Fixed: the window could freeze for a second or more for each PBR set while it looked up which meshes use its textures.
- Fixed: the 3D view showed a shape as not patched when its texture path has a doubled separator.
- Fixed: the 3D view named a damaged texture's fault with a code word such as `Truncated`. It now says it in words.
- Fixed: **Pack** stopped part way on a read-only file it had written before, and could fail the same way on every later run. It now refuses before changing anything.
- Fixed: Pack did not warn about loose copies when you packed a `textures` folder into the folder that holds it.
- Fixed: Pack and **Create** reported sizes such as "1024.0 KiB", said files were excluded when some could not be packed, failed late on a very long name, and did not name the other file of two that differ only in case.
- Fixed: **Create** now says that the game still loads an archive it keeps, and names every other pack that lists a file.
- Fixed: a DDS you keep beside its source, such as `rock.dds` beside `rock.png`, stopped the set from taking a new input name.
- Fixed: **Rename inputs** and **Clear input alias** left the set's settings behind, such as its shader, slot paths and output name, for a set without a diffuse of its own.
- Fixed: in a project folder that holds several mods, the **Input name** box and the Match picks refused every name. Such a project that already has input names now takes its PBR match key and `textures\pbr\` folder from them: the next export writes there, and the old files stay on disk.
- Fixed: **Rename outputs** and **Rename inputs** on hundreds of sets spent much of their time searching `sdc-project.toml` for each set in turn.
- Fixed: a new input name that moved a set's settings dropped the comments beside its `id` and `renamed_from` lines in `sdc-project.toml`.
- Fixed: a set made by a drop while the Sets column was filtered disappeared when you renamed it.
- Fixed: the input name list kept showing an old refusal each time it was opened.
- New command `sdc nif` for meshes, from the command line: `info`, `check`, `diff` and `dump` read them, `set` changes textures, flags, names, places and any other field, `render` draws them with a studio light, `convert` makes SE meshes from LE ones, `collision` makes collision, and `clips`, `export`, `copy`, `remove`, `new`, `node` and `order` do the rest. It reads meshes in archives and in an MO2 load order, and never changes the input. [How](docs/wiki/CLI-Reference.md#sdc-nif)
- The 3D view shows collision: tick **Collision** in **View ▾**. Blue stands still, orange follows a moving part such as a door, green is moved by physics, purple is a trigger.
- **Export this NIF** waits while `sdc-project.toml` can't be read. Before, it could write to another export folder than the one the project names.
- The NIF editor plays moving parts: a door opens, a lever turns, a chest lid lifts. Pick a clip under **Clips** and press **Play**. A mesh still opens as it is stored.
- The 3D view draws particles: flames, smoke, sparks. They stand still until you press **Play** under the 3D view of the NIF editor. Ribbon-like trails are not drawn.
- The 3D view draws shapes with an effect shader: smoke, haze, glow and flame, standing still. Turn them off with **Effects** in **View ▾**; that hides particles too.
- In the 3D view the point light now also lights effects that the scene lights, not only the surfaces around them.
- Fixed: in the 3D view the parts of some clothes and armour stood apart, for example a hood above its mask or shoes above the ankles. They now stand together, as in game.
- The 3D view no longer shows shapes that the mesh file hides (the *Hidden* flag), as in game. A note names them.
- Fixed: the 3D view showed nothing of a few skinned meshes from mods, which keep an empty copy of their vertices beside the real ones.
- Fixed: the 3D view left out heads and eyes with the TruePBR flag, and skinned meshes with the *Projected UV* flag.
- Fixed: the 3D view ignored a mesh's vertex colours and vertex alpha when the *Vertex Colors* flag was off. The game sets that flag itself.
- Fixed: the 3D view left out eye shapes without a skeleton, and env map, multilayer and hair shapes without a skeleton that have model-space normals.
- Fixed: in the skin card, a picked map that the mesh also uses as a texture could be drawn with the wrong colour space, in either place.
- Fixed: one shape with an enormous position or scale left the whole 3D view empty. It is now left out, with a note.
- Fixed: the 3D view repeated every texture past its edge, whatever the shape's *Texture wrap* said.
- Fixed: in the 3D view a decal, such as dirt or moss, could flicker or vanish against the surface under it.
- Fixed: a small broken mesh file could keep a scan or the opening of a mesh busy for many minutes.
- Fixed: a texture path with letters outside ASCII, such as `ä`, could be taken for another, so the file was not found: in the preview of a set, on the skin card and for PBR patching.
- Fixed: editing the keys or the value of a controller in the mesh editor also changed the animation of an effect shader or a child node that shared them (particle controllers are not looked at yet).
- Fixed: after a passing failure to build a shader, the 3D view could leave shapes out until the next edit or, in one case, until Tessalith was closed.
- Fixed: the 3D view left out most leaves of trees and bushes that sway in the wind (the *Tree Anim* flag).
- Fixed: the mesh editor warned "Start is after stop" about every mesh with clips.
- The 3D view no longer shows heat haze as a solid card, for example over a campfire. In game it only bends what is behind it.
- The 3D view shows Community Shaders' Subsurface Scattering on skin.
- The 3D view uses the shaders of Community Shaders 2.1.5 (it was 1.9.0). Metal looks shinier, and a PBR snow or ash layer looks darker and is PBR on ordinary meshes too, as in the game with that version. Glass, cobwebs and other blended meshes without a skeleton no longer get the fabric look that Community Shaders gives clothes. The mesh editor names two more PBR flags, **Thin surface** and **Foliage**.
- An output that only got a new name is copied from its old file instead of being encoded again, for example after you rename a set or its source files. The old file stays where it is. The **Files** tab, the reports, `sdc convert --verbose` and `--json` say which file it was copied from, and the totals say how many were copied. [When](docs/wiki/Validation-and-Output.md#re-runs-and-if-changed)
- Fixed: closing the window lost a NIF edit that couldn't be saved, without a word, for example with the project folder gone. Tessalith now tries once more and then asks.
- Fixed: an image saved again while Tessalith was converting it could leave a DDS of the new image recorded as made from the old one. Such a file now fails with `source changed since planning; re-run`, and nothing is written for it.
- `--set format=rgba16f` under Vanilla is now refused before any work, with exit 2 (it failed each file with exit 1), as `bc6h_uf16` already is.
- BSAs that Tessalith packs (**Pack…**, Archives **Create**, `sdc pack` and `sdc bsa create`) use a new compression setting. In a benchmark of compressed files from archives, files compressed this way unpacked about 10 % faster (one thread, from memory), were about 0.8 % larger and took about 1.5x as long to compress. Tessalith still recognises an archive that an older version packed, as long as the `_sdc` folder beside it is there and the archive has not been changed since. **Create** asks before it replaces an archive, as before.
- RDO prices each texture with the archives' new compression. Under `if-changed`, an RDO output from an older version is kept until `--ev --property rdo` re-encodes it.
- New texture type **Hair normal + flow** (`hair_normal_flow`), for a Community Shaders version with PR 3538: one `_n.dds` with the normal in red and green and the flow in blue and alpha. To make it, tick **Helper** on the `_flow` of a Hair set and pick the role **Hair flow** (`helper.role = "hairflow"`); the `_flow` then gets no DDS of its own. The two halves are averaged separately in every mip. [How to pack one](docs/wiki/Texture-Packing.md#pack-a-hair-flow-into-its-normal)
- A GUI export writes `foo_n.json` beside the `foo_n.dds` of a Hair set that has a flow, for a PGPatcher version with PR 905. A packed normal gets `normal_flow: true`. A separate flow gets `flow_map` with its path, if Tessalith exported both DDS files and neither has changed since. That makes that PGPatcher replace the mesh's slot 7 texture and turn on Back Lighting.
- A texture type that the target lacks is refused by single edits, bulk edits and **Copy settings**. The last two report the reason.
- Roughness and gloss in smaller mips change in three ways. Mip 0 is unchanged.
  - The roughness gained from bumpy normal maps is stronger, up to the same limit (`mips.bake_clamp`). This applies to `_rmaos`, `_rfaos`, `_cnr` and a complex material `_m` with **Variance bake** on. The smallest mip of that `_m` keeps its value.
  - A PBR coat normal (`_cnr`) averages coat roughness (alpha) the way `_rmaos` roughness is averaged, so areas that mix rough and smooth stay rougher at a distance.
  - Complex material gloss (`_m` green) keeps mixes of shiny and rough areas rougher in smaller mips. The smallest mip is unchanged, so Community Shaders still reads the same maps as complex.
  - Existing files that are otherwise up to date are kept. To encode them again, take the `sdc convert` command you normally use (same folders, `--recursive`, `--output` and settings). For this one run, give it `--on-existing if-changed --ev --property rmaos,mips --property skin_rfaos,mips --property coat_normal,mips --property complex_material,mips`, in place of any `--on-existing`, `--ev` (or `--encoder-version`) and `--property` it already has: the first two may appear only once. This covers every older file of these four types that has more than one mip or no recorded mip count, also where its bytes stay the same.
- The limit on the roughness that bumpy normal maps add (`mips.bake_clamp`) is now a row in the GUI: **Bake limit**, under **Normal map**, for one texture or in a bulk edit. It shows on the texture that gets the roughness (`_rmaos`, `_rfaos`, `_cnr` and complex material `_m`), and says so when nothing bakes into it. `sdc convert --help` names it too: `--set subtype:rmaos.mips.bake_clamp=0.4`.
- The switch of that bake is on the texture that gets the roughness: **Variance bake** (`mips.variance_bake`), above **Bake limit**, for one texture or in a bulk edit. It is on for `_rmaos`, `_rfaos` and `_cnr`, and off for a complex material `_m`. It replaces **Normal handling** on the normal map. `mips.normal` is ignored on every texture: a project that sets it still loads, without a message. If your project set it, three things change:
  - A normal map set to not bake: its `_rmaos` or `_rfaos` bakes again. Turn **Variance bake** off on that texture.
  - A normal map set to bake into the gloss of its `_m`: the `_m` stops baking. Turn **Variance bake** on on the `_m`.
  - A `_cnr` set to not bake bakes again. Turn **Variance bake** off on it.
  - Make these changes before the next export, and `if-changed` keeps the files whose bake stays as it was. One exception, once: any texture that isn't a `_n` or a `_cnr` and had `mips.normal = "renormalize_bake"`, also from `[defaults]`, a rule or a preset, is written again.
- Fixed: under `if-changed`, a roughness map or a baked `_m` gloss is written again when `mips.levels = "none"` stops its normal map from being resized to a power of two, or when that is undone. Before, the file with the old bake could be kept.
  - Written again once: a baked file whose normal map has `mips.levels = "none"` and a size that is not a power of two. This happens only when leaving out that resize gives the normal map another size, and the normal map has to be stretched to fit the baked file with either size.
  - One case isn't repaired: you set `mips.levels` back to `full` on such a normal map before the first export with this version. The baked file is then kept. Delete that `.dds` and export again.
- A complex material `_m` with a `mips.bake_clamp` of 0 or less, or above 1, now fails with `CFG-INVALID`, as `_rmaos`, `_rfaos` and `_cnr` already did.
- The hover of **Model-space specular** (`msn_specular`) calls it a specular mask instead of glossiness.
- `sdc convert` and `sdc inspect` print a short summary: totals, sets by shader, problems with what to do about each, and the files that were not converted. **A script that reads the line per file adds `--verbose`.** `Not written` stops at 20 files; `--verbose` lists them all. A long run prints a line about every 30 seconds. `--json` writes the same events as before. [How to read it](docs/wiki/CLI-Reference.md#reading-the-log)
- `sdc inspect` counts the DDS files it finds in a folder and lists only those with a problem, which it finds from little more than the header. Name a DDS on the command line, or add `--verbose`, for its full report.
- Errors of `sdc convert` and `sdc inspect` name the nearest valid field, type, code or config key, and list every `--set` and `--allow` with a wrong name or value at once (a value the target can't use still comes alone). An unknown `--subtype` of `sdc validate` and `sdc presets show` gets the same hint. With `--json`, an error that stops a command is also a JSON object, the last line of stdout.
- `sdc convert` and `sdc inspect` say when a `--set "file:<glob>..."` matches no input file, and that a pattern in `[files]` belongs in `[[rules]]`.
- New section [For agents and scripts](docs/wiki/CLI-Reference.md#for-agents-and-scripts) in the CLI reference.
- New command `sdc export <folder>`: it exports a whole project as the GUI's **Export** does, from the command line. You get the same files: the DDS textures, the PGPatcher JSON and every other JSON file, for all sets as you saved them. `sdc.toml` and `sdc-project.toml` stay as they are, and so does `sdc convert`. [How to use it](docs/wiki/CLI-Reference.md#sdc-export)
  - `--dry-run` says for each file what would happen. `-o` picks another export folder.
  - Open questions stop the export; `--accept-questions` goes on without the answers.
  - `--overwrite-foreign` also replaces files that aren't Tessalith's, and `--ev` encodes the files of older versions again.
  - `--verbose` lists every file, and `--json` is for scripts.
  - Keep `sdc.exe` and `tessalith.exe` of one release together, in a folder that only you can write to: `sdc` runs `tessalith.exe` without a window.
- `sdc presets schema project` prints the JSON Schema of `sdc-project.toml`. `sdc presets schema all` now writes eight files: `project.schema.json` is new. A different file of that name in the folder is kept, with exit 1, unless you add `--overwrite`.
- An empty `scan.db`, or one from another version that Tessalith doesn't recognise, is rebuilt. The scan used to stop with "is not a Tessalith scan database".
- Fixed: an export could keep one of Tessalith's own JSON files or borrowed-slot copies and list it under **Not written**. It happened when only `sdc-project.toml` had the record of that file, and an earlier export had started the list for that kind of file in `_sdc\generated.json`.
- Fixed: after a crash, a backup of `sdc-project.toml` that differed only in Tessalith's own file records counted as unsaved edits. It could hide an older backup with real edits, and the next **Save** deleted both. Such a backup is now skipped, and the older one is restored.
- Fixed: a list of what Tessalith wrote in `sdc-project.toml` (`auto_pbr`, `auto_normal`, `auto_data` or a table of file hashes) with a value it can't read was replaced by its next automatic write. The text now stays as you wrote it, and so does a single entry that can't be read, also one in `auto_skin` or `auto_type`: a shader pick that would have to replace it is refused with the reason.
- Fixed: when neither `_sdc\generated.json` nor `sdc-project.toml` could take the hash of a file just exported, the export said it was recorded. It now says why it wasn't, and the record waits under **Not written**. Where another Tessalith window was writing `_sdc\generated.json` for too long, the export says that instead, as before.
- Fixed: unsaved edits from a crash that can't be restored were deleted by the next **Save**, without a word. The file now stays, and **Messages** names it with the reason. The banner of a project file that can't be read no longer promises that such edits come back.
- Fixed: a value that leaves `[project]` in `sdc-project.toml` took the comments above, beside and in it along, for example the last entry of `auto_type` when a set's shader goes back to **Auto**. The comments now stay.
- Fixed: `sets`, `groups` or `pgp_sections` in `sdc-project.toml` in another form than `[[sets]]` tables, or a `no_set` or `order` that is no list, was ignored, and an edit could replace your text. The file is now read-only until you fix it, like one with a TOML error, and the message says how to write the value.
- Fixed: with an `sdc-project.toml` that can't be read, **Export** could write to the app-wide export folder, with the sets of excluded groups and without your shader picks. It now waits until you correct the file and click **Reload**.
- Fixed: a PGPatcher colour written as a table without a value in `sdc-project.toml` (`fuzz.color = {}`) got the default colour in the JSON without a word. It is now left out, and the export names it, as with any other value that is no colour.
- Fixed: dropping a set on the group it is already in made an Undo step that did nothing, marked the project as unsaved and cleared **Redo**.
- Fixed: a set that `sdc-project.toml` lists twice in a group lost the second listing when another set joined or left the group.
- Fixed: a glint edit in the PGPatcher settings or the JSON editor, and a template for the PBR texture set, left the PBR material object behind although it shares its glint parameters. It now follows, as with an edit under **Shared**.
- Fixed: a template for a PBR texture set or material object dropped the glint parameters Tessalith doesn't know, and the comments beside its values. They now stay.
- Fixed: ticking **Multilayer** or picking a subsurface mode left a zero or black value in the PBR texture set when `sdc-project.toml` had another value for the same setting outside the texture set.
- Fixed: in a project opened inside a `textures` folder (for example `Mod\textures\armor`), the second export listed Tessalith's own PBR textures under **Not written** and left their sets out of the PGPatcher JSON.
- Fixed: in such a project, an export with **Also export as Vanilla** or **Also export as Complex material** on said of PBR textures it had just written that they were "not written by this export; kept as it is".
- Fixed: an export could replace a DDS file of your own project when a folder inside the export folder is a link back into it and you had chosen to overwrite files that aren't Tessalith's. Such a file now fails, with the source named, in the GUI, in `sdc convert` and in `sdc export`.
- Fixed: with **Also export as Vanilla** on, **Export set**, **Export n sets** and **Export group** no longer rewrite the landscape (XPMF) profile in the Vanilla folder.
- Fixed: **Also export** from the GUI put the Vanilla and Complex material files of a PBR set under `textures\pbr\` when its sources are elsewhere, and no vanilla mesh reads them there. They now go to the source's folder under its base name, as `sdc` writes them, and the landscape (XPMF) profile in the Vanilla folder names them there. [Where the files lie](docs/wiki/Set-Shaders.md#what-you-get)
  - A **Rename > Outputs** name or a match you typed holds in all three folders, also for the `_m` files, and the Vanilla and Complex material folders leave out `pbr`: a match of `armor\steel` gives `textures\armor\steel.dds` there.
  - The next export copies unchanged files from the old place. The old files stay there: the export notes name them, and **Old names** in the **Files** tab lists them. Delete them before you pack the folders.
- Fixed: with **Also export**, a set that isn't PBR lost its packed `_m` in the Vanilla folder without a message when it shared a map of a PBR set.
- Fixed: **Also export as Complex material** says so when a PBR grass set gets no complex-grass texture because it has no `_n`.
- Fixed: a map whose role you set by hand, shared to another set, was reported in its own set as a second map its shader doesn't use. It happened when the other set's packing failed because its maps have different shapes.
- Fixed: with **Also export as Vanilla** on, a PBR landscape set that was left out or couldn't be converted still got a `_p` in the Vanilla folder when it used the height map of another landscape, and that other set could lose its own `_p`.
- Fixed: a normal map whose type was picked by hand had no green check once another map filled its alpha.
- Fixed: when a packed texture was not written, because its sources had different aspect ratios or another file had its path, not every source got a result in `--json`. Every source gets one now.
- Fixed: an **Also export** run with `sdc convert --on-existing skip` could say of files it kept that they were "not written by this export", when it kept more than 20 or with `--verbose`.
- Fixed: a `no_set` entry that names two files (`rock` for `rock.png` and `rock.tga`) took only the first out of its set, and the second was still written.
- Fixed: a detail map in a set with a numbered name, such as `rock_01`, could move to the set `rock`.
- Fixed: when a finished `_rmaos` and a loose map had different aspect ratios, the reason could name `packing.prefer = raw`, also when the setting was `prepacked`.
- Fixed: a detail map that couldn't be read was counted as failed and as skipped when its set had a second one.
- Fixed: **Export group** also writes the CS PBR files of a set that has no textures of its own, and such a set in an excluded group no longer blocks the export.
- Fixed: a setting made on a packed texture (`_rmaos`, `_rfaos` and the like) could change another texture. With a dot in the set's name, an edit or a reset of `rock_rmaos.v2_rmaos` changed the `[files]` entry of `rock_rmaos`. An entry spelled with the extension (`iron_rmaos.png`) overrode the edit and stayed after a reset. Every setting now edits the texture's own entry. If `sdc.toml` has no name for that texture alone, or an entry it shares decides the setting, the edit is refused and the reason is shown. A change between `_rmaos` and `_rfaos` is also refused if the texture's name without a file extension belongs to another texture, because the recipe is written under that name.
- Fixed: an edit or a reset of one texture could change or delete the settings of another. It happened when one `[files]` entry names both, such as `wall` for `wall.png` and `wall.tga`, or `wall_n.png` for `wall_n.png.tga`. The entry still counts for both, but an edit now goes to an entry of the texture's own, and a reset leaves the shared one as it is. Where the shared entry would still decide, the edit is refused with the reason. An alpha setting that Tessalith reads from the meshes isn't written to a shared entry either.
- Fixed: with `sdc-project.toml` held by another program in a way that keeps it from being replaced, a save of a rename wrote `sdc.toml` and then failed. The names were then new, and the settings still under the old ones. Now neither file is written, and Tessalith says why.
- Fixed: **Rename inputs** and **Clear input alias** for one file could rename another. Where one `[inputs]` entry renames both (`wall` for `wall.png` and `wall.tga`), the change is now refused and the entry named, unless you change both files together.
- Fixed: a file that two `[inputs]` entries fit could be shown under another name than the one it is converted by. This happened where the first entry gives it the name of another file. A new name then went to the entry that is not in use.
- Fixed: a type change that switches a set between `_rmaos` and `_rfaos` could lose the packed texture's fills. It moved them although the helpers' assigned channels couldn't build the other map, and it removed a roughness channel filled through `packing.fill.glossiness`. That channel's row now shows the value the texture gets and can be reset. If only a fuzz map without a role you set could cause the switch, the type changes and the recipe and fills stay where they are. **Undo this change** is offered for a removed fill after a type change too, for one texture or many.
- Fixed: a map set to fill `rmaos.r` was not used when its set packed `_rfaos`, for example after a change to Advanced Skin, and the other way round. For roughness (R), AO (B) and specular (A) both names now mean the same channel, and such a map is enough to pack either file. The GUI shows the name of the file the set packs. Green stays separate, because it is metallic in one and fuzz in the other. If it can't be filled, the reason is shown even when the map fills another channel.
- **Changed: a packed file is named after its own set's diffuse.** A set whose first map was moved in from another folder wrote its `_rmaos`, `_rfaos` or `_m` under that map's name, so two sets that used each other's maps wrote each other's files and read each other's settings. Its file now goes beside the diffuse (`south/old_ear_rfaos.dds`).
  - Only a set you changed in the GUI can get a new file name: one with a map or another diffuse moved into it, or one whose diffuse `[inputs]` reads under another name. All other sets keep theirs.
  - The `[files]` entry moves with the name, also for a set that shares a map from another folder (`a/slab_rmaos` is now `c/slab_rmaos`) or whose first map `[inputs]` reads from another folder. Tessalith reports the old entry as unmatched. Move its settings to the new name.
  - **A project can now get an error where it silently wrote wrong values before.** If `[inputs]` names or moved maps make the packed files of two sets read one `[files]` name, the settings under it went into both. Now one of them is not written and counts as failed (`IN-DUPLICATE`, exit code 1), also in `sdc`. Problems names both files, and **Also export** and the PGPatcher JSON leave the set out. Give one of the two another name with **Rename inputs** (`[inputs]`). Two such files without settings under that name are still written, except in a project whose sets you changed in the GUI.
  - The old DDS stays where it is, and `sdc pack` packs what is in the folder, so delete the old file first.
- Fixed: a set's new input name lost the settings of its packed file (`_rmaos`, `_rfaos`, `_p`, `_m`), such as a fill. This happened in the name box, with **Rename inputs** and with **Clear input alias**. The settings now go along in the same undo step. A name whose packed file already has settings in `sdc.toml` is refused, with the entry named. Two entries for one packed file that differ only in upper and lower case become one. If they set something differently, the name is refused.
- Fixed: after **Rename inputs** swapped the names of two sets, each could end up with the other's settings. It happened when one of the two project files was changed outside Tessalith before the save. While a rename is unsaved, **Save** now asks one question for `sdc.toml` and `sdc-project.toml`, **Reload both files** or **Overwrite both files**. It writes both or neither.
- Fixed: an export could use old settings if you had edited `sdc.toml` by hand while changes to sets weren't saved yet. The hand edit is now read first, and the unsaved changes to sets stay. **Undo** starts afresh then, as after any reload.
- Fixed: if another program held `sdc.toml` for a moment while Tessalith read it, the project stayed read-only until you clicked **Reload**. It is now read again when you come back to the window.
- Fixed: **Cancel** while a folder was opening after a crash left the message with **Undo** on screen. That **Undo** deleted the backup of your unsaved edits. The backup now stays, and the edits come back when you open the folder again.
- Fixed: an **Export** that was still waiting for a plan ran after you chose **Reload from disk** for a project file changed outside Tessalith. It is now dropped with the edits it was for.
- Fixed: after a reload of `sdc-project.toml` with another target mod in it, **Map to target** went on listing the files of the target mod before.
- Fixed: the next export could close the window, or open another folder, when it finished. It happened when you had told Tessalith to stop an export and close, then tried to close again and left that second question open until the export ended.
- Fixed: when a mod scan could not start because PGPatcher was running, Tessalith could go on using what it knew from the meshes before, for example after you had opened another folder.
- Fixed: when two packed files share one name in the list, Review didn't notice that a source of the second one had changed on disk, and exported it. It now plans again first and shows the new list.
- Fixed: right after a preset change, a type change of many textures and **Copy settings** were slow in a large project, until the new plan was ready.
- Fixed: settings saved for a set in one window were lost to the set if another window had renamed it and saved after that. **Save** now asks about both project files first. **Reload both files** keeps those settings and drops your unsaved changes. **Overwrite both files** keeps the rename. The other window's settings then stay under the old name, or are gone if this window had other unsaved changes to write to `sdc-project.toml`, such as the JSON name. If `sdc-project.toml` can't be read at that moment, nothing is saved and the reason is shown.
- Fixed: a texture whose size follows slot 6 or slot 4 (`resize_relative_to`) could be written too small when the packing of that slot's map failed because its raw maps have different shapes. The failed file no longer gives a size.
- Fixed: the **Texture type** of a packed texture could be picked and copied to other textures, although what is packed into it decides its type. The row is now off and says so.
- Picking a set's shader now always changes the type of the set's own diffuse, whatever it was and whoever set it. The type is `skin_albedo` for **Advanced Skin**, `pbr_albedo` for the PBR shaders, `landscape_diffuse` for **Landscape**, `complex_grass` for **Complex grass** and `diffuse` for the others. It used to stay when you had set it, or when a shared fuzz map had changed what Tessalith suggests. **Auto** brings back the type from before your first pick, unless you changed the type since. The packed file (`_rmaos` or `_rfaos`) follows the type, as it does when you change it in the **Texture type** row. A pinned diffuse, one shared from another set and one whose `[files]` entry also matches another texture stay. A pick that has to change the type waits until the plan shows the type you set last: until then it is refused. A PBR set you give a regular shader now leaves `textures\pbr` and the PGPatcher JSON.
- Problems: the row *{file} isn't read by the {shader} shader* offers **Change type to {type}** first, where the shader reads one other type in that slot. It offers no type for an inner layer (`_i`) or a DDS kept as it is: there **Remove from set** stays first. If several of the set's textures share the file name and the row can't tell which one is meant, it has **Change shader…** alone. The rows for packed files are as before.
- With **Also export as Vanilla** or **Also export as Complex material** on, the target mod can't be one of the folders the export writes, sit inside one or hold one. Picking such a mod is refused, and an overlap that comes later blocks the export. The folder that holds your mods can still be the Also location.
- An export folder or Also folder that is the project's own `sdc.toml`, `sdc-project.toml` or `_sdc` folder, or lies in one of them, is refused before anything is written, also by `sdc convert` (exit 2). A folder made in the place of one of the two files kept the project from being opened again.
- **Cancel** also stops the last step of an export with Also folders, the search for files it did not write. The export notes then list none of those files.
- `sdc convert` with Also export: Ctrl-C during that search stops it too, and no `not written by this export` line is printed.
- Tessalith now skips settings it doesn't know or can't use, and lists them, instead of refusing the file. This holds for `sdc.toml`, the user config and presets, so a file from an older version opens and keeps its text. The new code is `CFG-SKIPPED`.
  - A setting that decides what is written, where, or how much is checked needs your choice before an export, for example `target`, `preset` or `[export] also` ([the list](docs/wiki/CLI-Reference.md#settings-that-need-your-choice)). `sdc convert` then exits 2 and says what to write. The GUI shows a red row; **Use the default** takes the text out.
  - **A script that relied on exit 2 for a misspelt setting must look for `CFG-SKIPPED`.** `--set`, `--allow` and the other arguments are as strict as before.
  - An `sdc.toml` that isn't valid TOML, or that has a newer schema version, stops planning until it is repaired. The GUI used to plan the folder with default settings.
  - A preset that was refused for such a setting now loads, and its suffix aliases count. Files with those suffixes can get another type and output name than before.
  - An edit of a project leaves other settings that can't be used as they are, with their comments, or says which one is in the way.
- A preset can set the defaults of all colour, normal or data maps, in `[categories.color]`, `[categories.normal]` and `[categories.data]`. They come after `[defaults]` and before `[subtypes]`, and take the same settings as a type.
  - **A preset's `[defaults]` no longer takes `mips`.** An older preset that has it still loads, without that one setting, and a message says so. Move it to the categories you want it for. `[defaults] mips` in `sdc.toml` works as before.
  - A mip filter from a preset never blocks a texture: one that can't use it gets box, with a message. It used to be an error when the preset set the filter for a type or in a rule.
  - The preset editor has a row for each: **All colour maps**, **All normal maps** and **All data maps**, with their mipmap settings. It also lists what it can't use in a preset, with the reason. **Reset preset** clears these rows too.
  - `cs-max` sets Kaiser for colour maps only. The files are the same, and normal and data maps no longer say that their filter was ignored.
- `mips` or `mips.alpha_filter` written as a list, such as `alpha_filter = ["tent"]`, now counts like the same settings by name, so a project or preset that has one can get other files. Before, a file's `mips` list was skipped with a message, and an `alpha_filter` list was ignored without one.
- The bottom panel has one height for all its tabs, so it no longer jumps when you switch between Problems, Review, Messages and Files. A height you drag it to is kept after a restart.
- **Show in Explorer** now selects a file whose path has a space. It opened Documents instead.
- Files listed under **Not written** can be chosen for **Overwrite** while the export still runs. They are overwritten when it has ended, or not at all if it is cancelled, fails or the project changes; Messages says so then. **Undo** takes the choice back.
- The shortcut list (**F1**) shows a scroll bar, and its descriptions line up in one column.
- **Failed only** and **Has warnings** in **Files** look like the other filter buttons and show how many files each lists.
- The hover of a texture with an unknown suffix says to set its type. It named a command-line option.
- A texture that can't be read shows a warning sign and **Can't read** on its tile, and its set no longer lists that same map as missing.
- A long texture name on a tile is cut in the middle, so its suffix and extension stay readable, and **Rename** gives the names more room.
- A folder in **Recent** that is gone or can't be read is grey, and a click on it says why and offers **Remove from Recent**. It opened an empty project with an error.
- An open folder without textures says so and lists the file types Tessalith reads. **Export** in Review is off there, unless a NIF edit or a JSON file waits.
- The window can't be made smaller than 960 x 600, the start screen scrolls when **Recent** is long, and column lines no longer run through the bottom panel.
- The **Deleted set** message goes when the delete is undone, also with **Ctrl+Z**.
- **Ready** and **Not ready** above the sets turn each other off, and each shows how many sets a click on it lists. With both on, the list was empty.
- **Remove from set** and **Remove member** are grey for a packed map (`_rmaos` and the like) and say why. They looked usable and did nothing but show an error.
- The menu of a single texture no longer lists **Copy settings from ... to 0 selected**, and the line under a packed map reads *packed on export* instead of *run*.
- The reasons after **Not ready:** in the set editor use the room there is before they are cut, and a cut one shows its whole text on hover. They stopped at 60 characters. **Rename** on a set or a group opens with the old name selected.
- **F2** on a set opens its **Rename** dialog, and says why when it can't. On a PGPatcher PBR set it opened **Rename outputs**, which stays in the set's menu and in the command palette.
- A **Resize** that the **Size floor** stops says so on its row, for one texture or in a bulk edit: *no effect: 128 px is under the 512 px size floor*.
- The set editor lists a texture that no slot row shows, such as the mask of an **Environment Map** set, under the rows, with its size and format, and a diffuse with its alpha.
- Every normal map but a model-space one has a **Green direction** row under **Format**: DirectX, or OpenGL to flip its green. It showed only when Tessalith had something to say about the map.
- Grey, amber, red and link text is easier to read in both themes: at least 4.5:1 against the window.
- New `sdc png <PATTERN>...` writes the picture in a DDS as a PNG, to check a finished texture by eye. `--channels split` writes one grey image per channel, `--mip N` another level. BC6H and float formats become an EXR with their real values, or with `--clip` a PNG. A cubemap is one strip of six faces. The images go to a `png` folder beside each DDS, or to `--out`; a DDS inside a project (`sdc.toml`) needs `--out`, so the next export doesn't read the images as textures. [How to use it](docs/wiki/CLI-Reference.md#sdc-png).
- Fixed: with `--overwrite`, `sdc dilate` and `sdc uv` could replace a file the same run had just written, or had refused to replace, when two inputs reached one output folder by two paths (a junction or a short folder name). The second input is now refused.
- Fixed: `sdc dilate --overwrite` could replace another file when an input's name wasn't valid Unicode. Such an input is now refused by name, with exit 1.
- Fixed: `sdc dilate` left out a folder it couldn't read, said nothing and exited 0. It now names the folder and exits 1; the other images are still written, but `--overwrite` replaces nothing until the folder can be read.
- Fixed: `sdc dilate` with a `..` after a `*` or `?` (`tex\*\..\rock_*.png`) refused a file it reached through two folders as a second input and exited 1, or filled an image in a `dilated` folder.
- Fixed: `sdc dilate --recursive` walked a folder again for every junction that led to it. One that led back to a folder above it was walked dozens of times, and with two of them the command did not end.
- The set editor has one **Match** row under the name box, with the texture paths a PGPatcher entry matches. It replaces the **Matching** group and the match mark on the Diffuse and Normal rows. **+** beside the name box adds a match on any of the eight slots, Diffuse and Normal included. The JSON is the same as before.
- **A pick under Match 2 to Match 8 now also names the set** after the texture, without the slot's suffix: `armor/steel/plate_n` under **Match 2** names the set `armor/steel/plate`. It used to set the match alone; the **Match** row still does that. The list says beforehand what a pick does. If another set has the name, nothing changes and the list says which one.
- A set that matches nothing has **That's intended** at the top of its editor. It then reads ready and stays out of the PGPatcher JSON; **Undo mark** takes it back.
- Fixed: after a rename through the name box or **Rename inputs**, a set could lose its PGPatcher settings when its diffuse had a suffix (`rock_d.png`). The renamed set also stays selected, with its Match choice, and an edit made while the rename is still being planned can no longer reach another set.
- Planning a project with many files and many `[inputs]` names is faster: about 4 seconds less with 10,000 files and 2,000 names, in a test build.
- **A slot path that names one of your project's own textures now follows it.** Pick it with **From another set**, or type its path: when the file moves, after a rename, a mapping, or a change of match, diffuse or shader, the slot names the new path. Before, it kept the old one. If the texture is no longer written, the slot and **Problems** say so, with **Unlink**, and the set stays out of the PGPatcher JSON. Paths to other files stay as typed.
  - Paths stored by an earlier version stay as they are. To make one follow, **Unlink** it and pick or type it again.
- **Link to a file in this set** in a slot's menu links slots 1 to 8 to any file the set writes, for example its own `_rmaos` in slot 8.
- A slot path that names no file of your project offers **Use {path}** when the project writes one file of that name in another folder. After a mod scan in the same session, **Problems** warns too if the game has no file at the path you typed.
- A slot takes a file or a path only once the plan has finished. A path applied in **Slot commands…** before that waits in its box and is then written by itself.
- Fixed: Review said **Will be written (0)** before a first export. It now counts every DDS file it lists, and says *up to* when some of them may turn out to be up to date.
- The command palette (**Ctrl+K**) has **Textures**, **Meshes**, **Archives**, **Settings…** and **MO2…**. Enter no longer runs a result whose name only holds the typed letters scattered: "settings" used to select every texture. An action that is off is shown greyed with the reason when it matches best.
- Fixed: Undo of **Duplicate the source for this set** left the deleted copy's recorded type in `sdc.toml`, with a Problems row about a missing file.
- Fixed: Enter in a fresh **Move to…** moved the set to position 1. The dialog now opens on the set's own place, and Enter waits until you type or press an arrow key.
- Opening the large preview keeps several selected textures selected: **Enter** opens the tile the keyboard is on, **Left** and **Right** step through the textures, and **Esc** comes back to the same selection.
- Fixed: the bulk panel cut its notes, such as "applies to 4 of 4", in the middle of free space, and a folded group read "Effort Effort: mixed". Its labels and controls now line up as in the panel of one texture.
- Fixed: Review counted a NIF edit as written although you chose to keep the file on disk. It is now listed under **NIF edits skipped**.
- Fixed: Review's button said **Export 0 files** for a project that only writes JSON files. It now says **Export 1 JSON file**.
- Fixed: with no folder open, the command palette said that **Export** was off while the header offered it for NIF edits.
- The Textures filter **Not in a set** is now called **On its own**. It lists what it did: textures alone in a one-file set, and textures in no set.
- Selecting a set no longer moves or narrows the **Textures** and **Sets** columns: they change only when you drag or collapse them or resize the window. The set editor fits the room it has instead: file names are cut in the middle, then the file goes under the slot's name, then the dropdowns go to a second line, and an empty slot takes one line. From the smallest window up, nothing in it scrolls sideways. In a small window the bottom panel always leaves it room.
- Fixed: a **Textures** or **Sets** column dragged narrower than 200 px went back to its default width after a restart.
- Fixed: in **Advanced TruePBR settings** the **Mesh path contains** and **Rename** boxes were too narrow to read a path in.
- After an export, the **Files** tab lists the old files that have a new name or place under **Old names**, each with its new name, its size and **Show in Explorer**: copied ones, and ones encoded again, such as a PBR normal that moved and is now BC5. A file you edited, or one that a slot path or a JSON file of the mod still names, is not listed. Tessalith doesn't move or delete them: another mod or mesh may still use one.
- Fixed: a click on a button that only a click can press (a red dialog button such as **Discard and reload**, a fix in **Problems** such as **Remove match**, or **Overwrite** and **Keep** under **Not written**) did nothing when Enter or Space was pressed at the same moment. Enter and Space alone still do nothing on these buttons.
- Fixed: after a mod scan, **Problems** and the set editor could go on showing what the scan before it had found, until the next scan or a restart.
- A PBR set without a diffuse writes its files into `textures\pbr\`, like every other PBR set, and its PGPatcher entry names them there. The first export copies a file to the new place when it is up to date and its record from the last export matches it. It encodes the others again: changed ones, and those last exported with 3.2.0 or earlier. The old files stay. Meshes you edited by hand to the old paths keep using the old files. To keep such a set where it was, use **Rename > Outputs** with *Whole path*, which works on these sets too. A set with an output name from an older version moves too and keeps the name. **Old names** in the **Files** tab lists the old files it copied from.
- Fixed: in a project opened on a folder inside `textures`, files that a **Rename > Outputs** path sends to another folder beside it were written once and then listed under **Not written** at every later export.
- A slot path that names a file nobody has stops the export until you answer. PGPatcher leaves out a whole shape when one of its textures is missing. The row in Problems and Review says which scan knows no such file, also one from an earlier session, and offers **Use {path}** and **Mark as intended**. Tessalith also looks in your mod folders for a file added since that scan. With no scan it only warns.
- Fixed: with `wall_n.png` in a PBR set and a `wall_n.png.tga` beside it, neither file was written, because both got the PBR set's path. Each now has its own.
- One **Preview** button, in the upper right corner of the centre, replaces a set's **2D | 3D** switch and **✕ Close** on a texture's preview. On, a set shows on a mesh and a texture as its source beside the encoded result. Off, you get the slots or the settings. It stays as you left it for the next set or texture, and after a restart. **Esc** turns it off, and the arrow keys, **F2** and **Ctrl+A** work while it is on.
- While a set shows on a mesh, a click on a picture of a set's card keeps the mesh and opens that texture's settings in the settings window. The button of that window names what it opens, such as **eye.png settings…**, and is filled while the window is closed.
- Fixed: with a relative export folder (`export_folder = "out"`, `-o out`) and a project opened inside a `textures` folder, an export could replace a file that isn't Tessalith's. It took the record of another file, which 3.6 or earlier had written beside the project's own output folder, for the record of that one. Where such an old record can mean two files, both are now kept and listed under **Not written**, and **Overwrite** replaces one that is yours.
- Fixed: with **Straight alpha** on for an EXR normal map, the roughness (or `_m` gloss) baked from it got rougher in the distance where the map's alpha was below 1. `if-changed` writes those files again.
- Fixed: `packing.prefer = "raw"` failed in the GUI for a PBR set that already lies in `textures\pbr` and has both a finished `_rmaos` and loose maps. The packed file was refused with `IN-DUPLICATE`, the old `_rmaos` was converted in its place, and **Export** could stop because the sets kept changing. The loose maps are packed now, as `sdc convert` did.
- Fixed: an input name (`[inputs]`) spelled with `//` or `/./` could take another file's name. The renamed picture was then written as that file's DDS, and the file itself was skipped. Such a name is now read as the plain path and refused with `IN-ALIAS-INVALID` when it is taken.
- Fixed: with a drive (`E:\`) or a network share itself as the export folder, a texture moved to another set in the GUI, a renamed set and a packed file's output path had no effect for textures at the top of the project folder.
- Fixed: with the `cs-max` preset, a format set by hand on a 16-bit colour map, such as `format = "bc7"`, failed with `CFG-INVALID` until `color.tag` was set too.
- Fixed: **Revert** on a new or duplicated preset emptied it, and it could not be saved any more. It now goes back to how the preset began.
- Fixed: a packing fill of 0 could not be typed in the preset editor. A fill that is not set now reads *not set* instead of 0.
- Fixed: in **Settings**, picking the old **Mode** again while the plan for the new one was still running did nothing, and the project changed Mode.
- Fixed: the preset editor ignored a pick of a valid **DDS tag** in a suffix branch whose format differs from the type's.
- Fixed: with the **Presets** tab open, a preset without a **Target** kept the rows of the old **Mode** after a change of the Mode.
- Fixed: **Where these settings come from** left out a setting you had put back to Tessalith's own default where `sdc-base` has another value, for example **Size floor** 512 px on a height map.
- Fixed: with two rules on the same files in a preset, **Save preset** could give the one that was left the text and comments of the one that went.
- Fixed: a rule taken out of a `rules = [...]` list in a preset left its comment beside the rule before it, and lost the one above it.
- Fixed: resetting a setting in the preset editor deleted the comments above and beside it from the preset's file.
- Fixed: in the preset editor, a suffix branch that a preset file writes as two rules took a pick into the first, where the second still won, and ↺ cleared the first alone.
- Fixed: removing a suffix alias, or duplicating a preset, deleted rules that the preset editor lists as read-only when they named the alias's files.
- Fixed: **Save preset** turned a preset file with Windows line ends into one with LF line ends.
- Fixed: **Save** turned `sdc.toml` and `sdc-project.toml` with Windows line ends into files with LF line ends.
- Fixed: a set edit refused because `sdc-project.toml` is read-only did not say why it is read-only.
- Fixed: `CHAN-NOT-GRAY` looked at a grayscale map's channels before `channels.swizzle` had moved them. A right remap such as `ggg1` was reported, and a pick of a channel that the swizzle makes constant wasn't.
- Fixed: a cubemap in one cross-shaped image could fail with "looks like a picture, not a cross" when its unused corners were light and not quite even. The check read them brighter than the file has them. Dark uneven corners are now refused by the same limit; `cubemap.layout` still says that such an image is a cross.
- Fixed: a texture without mips (menu and sky art) could be written at a size the game can't load. In a block-compressed format Direct3D 11 needs a width and a height that are multiples of 4, and such a texture kept its own, for example 1002x602. Each side is now rounded up, to 1004x604; `format = "rgba8"` keeps the exact size.
  - An older `ui_sky` or `hdr_sky` file is kept until you ask for it: `sdc convert <project> --recursive --on-existing if-changed --ev --property ui_sky --property hdr_sky`. A file of another type without mips counts as up to date. If its size isn't a multiple of 4, delete the DDS and export again.
- Fixed: text you were typing in a popped-out window (Presets, PGPatcher JSON or Settings) was left out when you pressed **Save** in the main window, and **Save** stayed grey if it was the only change. A click or a shortcut in any window now keeps what you typed in the others.
- Fixed: the X of a popped-out window dropped the text you were typing in it. It is now kept, as with **Close**.
- Fixed: Ctrl+S, Ctrl+Z, Ctrl+K and the other global shortcuts did nothing in a popped-out window.
- Fixed: in **Meshes**, a folder dropped on the window while a dialog or the command palette was open was opened anyway. It is now ignored, as in the other views.
- Fixed: a new export folder could bring the selection to the front while you worked in **Presets**, **PGPatcher JSON** or **Settings**.
- Fixed: Ctrl+C in a text field could copy a label you had selected instead of the field's text.
- Fixed: Tessalith took long to start when a recent archive was on a network share that is offline. A recent archive that is gone now leaves the list on the **Archives** page instead of at the start.
- Fixed: the keyboard focus was lost when you hid or showed a column with Space in **Settings**.
- Fixed: in a texture's preview the heatmap of a normal map in BC5 or RG8 was white everywhere, and the readout gave an error for a channel the file doesn't have. Both now compare only the channels the format stores.
- Fixed: a texture's preview showed a `_flow` or another two-channel map in BC5 or RG8 with a blue channel it doesn't have. Blue is now rebuilt only for normal maps, as the game's shaders do. For a DDS that is kept as it is, its name decides.
- Fixed: in a texture's preview, **A** and **α-mask** showed an HDR texture with transparency as opaque.
- Fixed: a texture's preview stayed tiny after you stepped to the smallest mips and back.
- Fixed: **1:1** in a texture's preview drew the texture too large at a display scale above 100 %. It is one texel per screen pixel now.
- Fixed: a cubemap DDS that is kept as it is could be tiled with **Tile 3×3** in its preview, and the names of its faces couldn't be turned off. On any cubemap, **T** and the command palette turned tiling on for the texture you opened next.
- Fixed: the **Lens** was squashed near the edge of the window and magnified a spot beside the pointer.
- Fixed: **Search** in the Textures column lost the keyboard when a file changed on disk, and what you typed next worked as shortcuts.
- Fixed: **Sort: Status** listed textures that are in no set among the undecided ones and those with warnings.
- Fixed: **Open in Textures** was missing for a DDS of the open folder that is kept as it is.
- Fixed: after another folder was chosen in the **Pack…** dialog, **Name** and **Destination** stayed those of the first one, so one mod could be packed over another mod's archives. Both now follow the folder, unless you changed them.
- Fixed: **Pack…** replaced the archives of an earlier pack without a question. It now lists them and asks first when the Name or Destination isn't the folder's own default. Packing the same folder again with both defaults asks nothing, and `sdc pack` works as before.
- Fixed: **Re-encode** for several DDS files took two that make the same output file, and then neither was written. It now takes the first and lists the other as left out.
- Fixed: **Open folder…** froze the window, for a minute or more, when the last project was on a network drive that doesn't answer. The window now keeps working, and the file dialog opens after about 2 seconds without that start folder.
- Fixed: **Used by** kept the list and the alpha marks of a texture's old file name after its output got a new one.
- Fixed: in a project opened at or inside a `textures` folder, **Problems** never said that an output replaces a file of the target mod.
- Fixed: **Map to target…** could write a map over the wrong file of the target mod when that has two files for one slot, for example a model-space normal over `_n` where the target has `_n` and `_msn`. Each map now goes to the file with its own ending. A set mapped before keeps its paths: map it again.
- Fixed: **Map to target…** and the *Replaces* row in **Problems** left out coat normals of the target mod named `_crn`. The row now also lists the flow and noise maps an export replaces (`_flow`, `_noise`).
- Fixed: **Map to target…** said that nothing uses a file whose path has a capital letter such as `Ä`, although a mesh or a record names it.
- Fixed: **Duplicate the source for this set** could make a copy that was another kind of map than its source, with **Replace** already done. A `_wet` map came in as a second diffuse. A type you set by hand and a name set with **Rename inputs** were lost too.
- Fixed: **Duplicate the source for this set** could give the copy a name whose DDS another file already writes (`bar_n.tga` beside `bar_n.png`), so neither was converted.
- Fixed: Undo of **Duplicate the source for this set** said it was done but left the copy in the folder when another program had it open. It now stops with the reason, and works once the file is free.
- Fixed: with two `[[sets]]` entries for one set in `sdc-project.toml`, for example after a merge by hand, the export used the shader, the output name or the texture set record of a later one, while the GUI showed and changed the first. The first one now counts everywhere.
- Fixed: when planning had failed after you moved a texture to another set, **Clear** on the slot it left could leave a set that shares the slot without a texture.
- Fixed: after **Replace**, nothing said so when another file of the set filled the slot instead of the one you dropped, for example in a set with a `_msn` and a `_n`. A message now names both.
- Fixed: a long chain of sets that share a slot from each other made the GUI slow after each change.
- Fixed: in a set without a diffuse that has an old `output_name`, a packed file went to another folder than without the name when one of its maps came from another folder.
- Fixed: **Unlock** and clearing a shared slot did nothing for a slot written by hand as `slot02`.
- Fixed: **Reset** did nothing, and an edit could be hidden, for a PGPatcher setting written by hand as a quoted dotted key such as `"glint.screen_space_scale"`.
- Fixed: adding or removing a Community Shaders block, or setting a value, could delete a table written by hand at that setting's key in `sdc-project.toml`.
- Fixed: **Duplicate the source for this set** into a set named like a map, such as `steel_b`, made a diffuse that was read as that map.
- Fixed: **Duplicate the source for this set** could give the copy a name that `sdc.toml` or `sdc-project.toml` already says something about. The copy then took over settings meant for another file, brought a file back that you had put in no set, or undid the name of a renamed set. It now gets the next free number.
- Fixed: a folder named `Sky` or `Interface` above `textures` (a mod folder, say) took the mipmaps from every texture in it. Those files are written again, with mipmaps.
- Fixed: a JPEG or TIFF with an orientation tag, for example a phone photo, came out sideways or mirrored. It is now turned as the tag says, and the size follows. Outputs of such files are written again.
- Fixed: a TIFF with premultiplied (associated) alpha was read as straight alpha, so soft edges came out dark. Outputs of such files are written again.
- Fixed: an alpha made by `channels.swizzle` was dropped without a word on a source with no alpha, for example `rgb0` on a normal map, which then had full specular. The new warning `LOSS-ALPHA-SWIZZLE` says so; the files are written as before.
- Fixed: a texture under a second `textures` folder (`textures\mod\textures\a`) took the edge setting of the meshes that use `textures\a`. Where that changes the setting, the file is written again.
- Fixed: the published schemas of the manifest and of `--json` events now describe `edge_evidence`, which the profile of a texture with a mesh edge hint has; such a line did not validate.
- Fixed: moving a set that is in a group, but is not its first, to a place outside the group (by dragging or **Move to**) took the whole group there, or left the set at the group's end. Such a move now does nothing; **Move to group** takes a set out.
- Fixed: in the input name box, a slow or slightly moved press on a suggestion did nothing you could see, but a later Enter, Esc or click elsewhere then renamed the set to that suggestion.
- Fixed: closing the window dropped a preset you hadn't saved, without a word. Tessalith now asks.
- Fixed: in the set editor, a pick of **Format**, of a channel's **Source** or of **Enable parallax** made right after another change could be ignored, so a change back was lost. They now wait until that change is planned. A fill number typed at such a moment is kept.
- Fixed: a number typed into the **Threshold** slider's box, or into the box of **Strength** under **Keep metal brightness**, was saved digit by digit, each digit with its own Undo step. It is now one change, made when you leave the box.
- Fixed: Esc in a number box, such as a fill or **Bake limit**, saved the typed number. It now keeps the old one.
- Fixed: `inf` or `nan` typed into a number box, such as a fill, set the largest value the box takes. It now keeps the old one.
- Fixed: a ticked **Helper** box without a role was also ticked for a file of the same name in the next project you opened.
- Fixed: **Go to set** in Review could lead to an empty editor when the set's files had just got another path.
- Fixed: the red line under a set's slots, such as "slot 7 is locked; unlock it first", stayed after the file had been removed.
- Fixed: **Clear filter** in the Sets column scrolled to the sets that had matched before. It now shows the open set, or the top of the list.
- Fixed: a long output path without spaces made the set editor wider than its column. It is now cut, with the whole path on hover.
- Fixed: the window was slow with hundreds of textures in one set, and Review with many undecided textures.
- Fixed: a screen reader called the reset buttons of **Format** and **Texture type** only "↺". They now have names.
- Fixed: `sdc inspect --json` and `--verbose` showed a temporary folder, and with it your user name, in the reason for two files writing one output.
- Fixed: `sdc inspect --verbose` on a folder without images did not name the entries it could not read.
- Fixed: `sdc dilate` ended with exit 1 when one image was named or found by two paths, although everything was written. It now takes each image once.
- Fixed: `sdc dilate` read the image and its mask before it saw that the output was already there.
- Fixed: `sdc pack` wrote "1 files". It now writes "1 file", as `sdc bsa create` does.
- Fixed: `sdc dilate` could replace a mask it had found beside an input, when an output reached that file by another path, such as a link.
- Fixed: **Sync Glint parameters** left a glint number that only the material object had, so nothing seemed to happen and the old value kept being exported.
- Fixed: without a scan, the PBR Landscape card said the PGPatcher entry would be dropped once a scan found no mesh. It is kept, and the card now says so.
- Fixed: with a mode other than cs, **+ Add a delete section** in the JSON editor did nothing. The button is now not shown there.
- Fixed: **Copy JSON settings** and **Paste** could skip a feature because of another that the same copy turns off, which left the set with neither.
- Fixed: unticking a TruePBR feature that the set stored as on, while its texture also turns it on, left it on.
- Fixed: with a project file that cannot be edited, the CS PBR cards looked enabled, and **Add EDID** threw the typed text away.
- Fixed: unticking a cubemap box whose value the preset or a rule sets did nothing.
- Fixed: the "Deletes shapes" warning of a delete section looked at a set's own textures, not at a typed Match path, and missed or misplaced names with a dot.
- Fixed: a leading separator typed into a delete section’s match path was exported, so the section matched nothing. It is now dropped, a newly typed drive path is not stored, and a stored path that looks wrong is named in the JSON editor.
- Fixed: with a folder named `manifest.lock` in the export folder's `_sdc`, an export replaced a changed DDS that it couldn't record, and the next export kept it as someone else's. The export now stops before it writes anything.
- Fixed: an export folder made as a hard-linked copy of another one shares its record file with it, and an export of one made the other keep its own DDS files as changed. An export now gives its folder a record file of its own.
- Fixed: two exports of one project could put its files at different paths, and the window and `sdc export` at different ones. This happened with a project inside a `textures` folder whose export folder or Also folder made another `textures` folder in the project. Such a project now keeps one layout: with the project `MyMod\textures\armor` and the export folder `textures\armor\textures\build`, a file that a later export put at `build\x.dds` is written at `build\textures\armor\x.dds` again. The same holds for a `textures` folder you had in the project that is its saved export or Also folder: with `armor\textures` as the export folder and an Also export elsewhere, `armor PBR\x_n.dds` becomes `armor PBR\textures\armor\x_n.dds`. The old files stay where they are.
- Fixed: a right-click on another texture while you had typed a number and not yet entered it, such as **Bake limit**, wrote the number to the texture you clicked.
- Fixed: a JSON name you had typed and not yet entered in the **PGPatcher JSON** editor could be written into the project of a folder you then dropped on the window.
- Fixed: text you had typed and not yet entered could be lost when you dropped a folder on the **Meshes** view, or when a folder opened after you stopped an export for it.
- Fixed: clicking into a recipe number of **Also export** or a cubemap number and leaving it could change a saved value that was out of range or had more decimals than the box shows.
- Fixed: clicking into the JSON name and leaving it removed a space at its start.
- Fixed: a press of Review's **Export** that a field you had just typed in turned into a new plan did nothing and said nothing. A line beside the button now asks you to press again.
- Fixed: the line that shows where a dragged set will land was also drawn over the set's own place and its own group.
- Fixed: on a cubemap, **Lens** could be switched on and did nothing.
- Fixed: after **Heatmap** was switched off, the last picture it was made from stayed in memory until you closed the texture.
- Fixed: with an **Also export** on, a NIF row in **Review** named the export folder instead of the folder the NIF is written to.
- Fixed: **Clear** beside a set's old output name looked enabled while it could not work.
- Fixed: a screen reader could not tell the **Show in Explorer** buttons of the **Files** tab apart.
- Fixed: in the NIF editor a texture path typed without Enter was lost when you clicked another shape or **Root**, or closed the window.
- Fixed: clicking into a number box of the NIF editor and leaving it rewrote the value with its rounded text. The boxes now show the exact number, apply what you type once, when you leave them (**Esc** keeps the old value), and refuse `inf` and `nan`. A NaN in the file is no longer turned into infinity by a look.
- Fixed: on the **Extra data** tab of the NIF editor, **Animated** showed as ticked and locked on an animated NIF whose BSXFlags lacked it. It now shows what the file has, and you can tick it.
- Fixed: a character a NIF string can't hold, typed in an extra data box, wiped what you had typed.
- Fixed: **Fix** on a texture slot of a shared texture set changed another shape than the one you were editing.
- Fixed: a click on a curve could move the preview to the wrong time, for a controller that starts late, has a phase or plays backwards.
- Fixed: a warning's button opened the Shader tab without selecting the shape, and the shader type note stayed under another shape.
- Fixed: the Meshes list stayed empty until a restart after the scan database could not be opened at start.
- Fixed: **Show in Meshes** could hide meshes of other mods behind the **This project** filter.
- Fixed: the paused-scan banner stayed during a retried scan, **Source** / **In game** clicked during a scan showed every texture missing, and a paused scan could select a mesh from old rows.
- Fixed: the Advanced Skin preview showed the old picture after a file was exported again or the export folder changed.
- Fixed: the NIF editor's load order line now says which mod the edit loses to, and no longer asks you to drag a mod below **Overwrite**.
- Fixed: after reopening an exported NIF edit, a revert could block the next export with "holds other edits".
- Fixed: a NIF that was exported but whose edit record could not be saved stayed in the not-written list.
- Fixed: after a crash, a Save could delete unsaved edits that Tessalith had never shown you. It now removes only the recovery files it restored; others stay on disk and Messages names them.
- Fixed: when `sdc.toml` was changed outside Tessalith and read again during an export, **Overwrite** could still replace a hand-edited JSON with text made from the old settings. The file is now kept and listed.
- Fixed: when the graphics device was lost during an export, Pack or an Archives job, the app did not say that the job may have been interrupted.
- Fixed: a **Cancel** that landed between two **Also export** folders, or just after the last file, still wrote the JSON files.
- Fixed: a PGPatcher JSON that was kept because it had been changed outside Tessalith had no line in the export details.
- Fixed: in a project opened inside `textures`, an export that left some sets out could mistake a converted texture for one of them. **Show in Explorer** then opened its source, and after a **Cancel** it had no row in **Files**.
- Fixed: a message that appeared after you had not touched the window for a while could vanish at once.
- Fixed: Tessalith closed when Windows could not start a new thread. It now shows an error.
- Fixed: with an **Also export** folder named like a folder of your project (for example `pbr`), a file kept in that folder could leave its set out of the PGPatcher JSON.
- Fixed: **Show in Explorer** on an up-to-date converted file of an **Also export** folder could open its source texture.
- Fixed: a file that was not written because it was deleted after you approved it, or because it is a link, was called edited outside Tessalith.
- Fixed: after a crash, opening a project could bring back one project file's unsaved edits without the other's, for example renamed set names without their input names. The two now come back together or not at all, and **Messages** says why. Their files are kept.
- Fixed: many crash recovery files that could not be read each gave a message of their own, and one that was read after all was reported as not restored.
- Fixed: **Keep open** lost the ticks or values of an open Copy settings, JSON settings or **Make marker cube…** dialog. The question before **Don't save** now says when an open dialog will close with your edits.
- Fixed: **Export without review** waited for the next **Save** when only an automatically recorded texture type was unsaved.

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
- Normal handling, Effort, the DDS tag's UNORM entry and Settings' Mode (**Community Shaders (cs)**, **Base game (vanilla)**) use plain words too. No stored value changes.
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
