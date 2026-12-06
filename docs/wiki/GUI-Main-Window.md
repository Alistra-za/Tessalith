# Main window

For anyone opening a first folder: how it opens, what the header and the Settings tab do, how to find a texture in the Textures column, and how to look into a BSA in the Archives view. The GUI saves your decisions in the folder's `sdc.toml`.

## Opening a folder

A launch without a project opens the **Textures** start screen. Click **Open folder…**, choose **Open** → **Open folder…**, pick one from **Recent** (the last 10), or drag a folder onto the window. A dropped file opens the folder that holds it. Tessalith reads the folder recursively and plans the conversion. Nothing is written to your textures.

![The start screen with two recent folders.](../img/gui/GUI-Main-Window/start-screen.png)

Reopening a project restores the saved view and column widths. Run `tessalith.exe <folder>` to open that folder in place of the last project. If Tessalith can't read it, the start screen stays open and the status line gives the path and reason. With no project, the header hides **Undo**, **Redo**, **Save** and the export button, and the bottom tabs stay hidden. In **Meshes** you can browse the MO2 list and open a texture folder from the banner. Pending NIF edits bring back **Undo**, **Redo**, **Review** and the bottom tabs so you can export the edits on their own. <!-- D:JY10 -->

While it opens, a progress bar counts the files to plan and **Cancel** returns to the folder you had before, with its undo history. When planning finishes, the thumbnails appear, settings become available and the status line gives one next step. It points first to **Undecided** for missing types, then **Problems**, then **Export to ▾** for a missing destination. If the project is ready, it names the header button to press. <!-- D:JY11 -->

Every later plan of the folder counts its files too, with its own words. After your own edit it reads "Re-checking after your change…", then "Re-checking after your change: {done} / {total} files…". Undo, Redo and every other re-plan read "Re-checking…", then "Re-checking {done} / {total} files…". <!-- D:LM17 -->

### When `sdc.toml` is rejected

An `sdc.toml` that can't be parsed, or that the engine refuses (an unknown field, an unknown type), is left out of the plan. A banner shows the error and the GUI stays read-only until you fix the file and press **Reload**. Most out-of-range values aren't a rejection: they are reported per file as `CFG-INVALID` ([Diagnostic codes](Diagnostic-Codes.md)).

When the rejected value came from a GUI edit, that edit is the top **Undo** step. Undo takes it back and makes the file editable again.

## Header

- **Undo** and **Redo** go up to 200 steps (**Ctrl+Z**, **Ctrl+Y**). Hover either button for the step it will apply.
- **MO2…** picks the scan source: [Mod scanning](Mod-Scanning.md). **Preset** picks the preset the folder converts with and saves it as `preset` in `sdc.toml`; its last entry, **Presets…**, opens the **Presets** tab: [Presets and targets](Presets-and-Targets.md).
- **Textures**, **Meshes** and **Archives** switch the view. The header is the same in each, except that [Archives](#the-archives-view) has no **Open**, **Undo**, **Redo** or export controls and shows its extract folder where **Export to ▾** is. <!-- D:IL4 -->
- **Settings…** opens the [Settings tab](#settings-tab), where the Mode is set.
- **Save** (**Ctrl+S**) writes your project edits, including the value in the field you're typing in. A dot in the title means the project has edits to save. Type and alpha choices you make or undo need a save even if the value matches disk. For a new project with settings to write, **Write project files now** saves them before the first export. <!-- D:JY6 --> See [Review and Export](GUI-Review-and-Export.md#the-export-button) for the button beside **Save**.

As the header narrows, **Export to ▾** first cuts the export folder in the middle, down to its drive and last folder; hover it for the whole path. Then look in **⋯** for **Tools ▾**, then **MO2…**, then **Preset**. **Settings…** stays in the header. The destination, save and export controls stay together when they wrap. <!-- D:JY13,LC1 --> If a restored window is larger than your GPU can display, Tessalith reduces its size and logs the adjustment. <!-- D:JY17 -->

### Export to

**Export to ▾** holds the export folder, saved per project in `sdc-project.toml`. With none chosen it reads **Export to: not chosen ▾** and Review blocks the export: a project never takes over the folder you picked for another mod. <!-- D:FB1 -->

![The Export to menu.](../img/gui/GUI-Main-Window/export-to-menu.png)

Click **Choose export folder…** to set the destination. The picker starts in the first folder that exists among this project's destination, your last accepted export folder and the project folder (the most recent project's parent with no project open). The pickers for Also folders, target mod and saving a report start at the project folder or the most recent project's parent. <!-- D:JY14 --> **Open export folder** opens it in Explorer. If the button is grey, the reason appears beside its name. The two ticks here are **Also export as Vanilla** and **Also export as Complex material**. [What each folder holds](Set-Shaders.md#also-export-as-vanilla-and-cm).

With a project open, **Tools ▾** holds **PGPatcher JSON editor…**, **Make marker cube…**, **Re-encode every output** and **About Tessalith…**. The JSON editor needs `cs` mode and a loaded sets document. With no project open, **Make marker cube…** and **About Tessalith…** are under **More ▾**. <!-- D:JY12 -->

![Tools menu with the JSON editor, marker cube, one-export re-encode switch and About.](../img/gui/GUI-Main-Window/tools-menu.png)

**About Tessalith…** shows the copyright, the no-warranty line, the GPL-3.0-or-later licence link and the **Third-party licences** of the BC7 and BC6H forks. The last line opens this build's source: **Source for this release** (the tag) or **Source for this build** (the commit), or plain text **Source revision unavailable** when none is recorded. **Close** and Esc close it, and so does Enter unless a link has focus: then Enter opens that link.

### Status line and banner

Read `57 files → 68 textures (11 packed or generated) · 7 sets` as files found on disk, textures planned, and sets with cards. The status line also gives a VRAM estimate for the selection and the folder, and shows progress during an export. <!-- D:JY8 --> A banner appears under it when something needs you, such as a rejected `sdc.toml`. Everything it says is also kept in [Messages](GUI-Guide.md#messages).

## Settings tab

**Settings…** opens in the current view (from Archives, in the Textures or Meshes view under it), even with no folder open. In **Meshes**, docked Settings, Presets and the JSON editor cover the mesh list. **Back to meshes**, **Close** or **Pop out** reveals it again. <!-- D:JY15 --> See [which edit Undo reverses over Meshes](GUI-NIF-Edit.md#pending-edits-undo-and-source-changes). The top section belongs to the open folder. The lower one applies to every project. <!-- D:JI1 -->

![The Settings tab: the project's Mode, Preset and export folder, then the Preview, Checks, Export, Cache and Columns groups.](../img/gui/GUI-Main-Window/settings-tab.png)

### This project

These rows are saved in the open folder's files. With no folder open, the section reads "No project open".

| Row | Writes |
|---|---|
| **Mode** | `target` in `sdc.toml`: **Community Shaders (cs)** or **Base game (vanilla)**. It beats a preset's Target ([which target wins](Presets-and-Targets.md#which-target)). The header's **Preset** list shows this mode's presets ([Presets and targets](Presets-and-Targets.md)). |
| **Preset** | `preset` in `sdc.toml`, the same value as the header's **Preset**. |
| **Archive size** | [`encoder.rdo`](Project-Config-Fields.md#encoder) under `[defaults]` in `sdc.toml`. An inherited level shows where it came from, or says it varies by texture type. <!-- D:LP8 --> |
| **Export folder** (**Choose…**, **Open**) | The export folder in `sdc-project.toml`, the same value as [Export to ▾](#export-to). |
| **Export without review** | Sets `[project] export_without_review` in `sdc-project.toml`. [When Tessalith still opens Review](GUI-Review-and-Export.md#the-export-button). |

**Mode**, **Preset** and **Archive size** save with **Save**, and are greyed while `sdc.toml` is read-only. The export folder saves at once, or with **Save** while `sdc-project.toml` has unsaved edits.

### App settings

These apply to every project and save to `gui.toml` at once.

| Group | Controls |
|---|---|
| Preview | **Live encode**: the expanded preview encodes again after every edit; off, use **Encode now**. The preview toolbar has the same switch. |
| Checks | **Low detail**, **Green direction**, **Parallax**: [Artist checks](Texture-Types.md#artist-checks). |
| Export | **Validate exported DDS**: each export decodes every DDS again and checks it. Off by default. What gets checked, and when: [Validation and output](Validation-and-Output.md#what-is-checked). <!-- D:LG6 --> |
| Cache | **Analysis cache limit**: [Where Tessalith keeps its files](Installation.md#where-tessalith-keeps-its-files). |
| Columns | **Textures**, **Sets**: ticked shows the column. |

**Live encode** and the 3D set preview leave out **Archive size** and say so when it would apply. **Encode now** shows the exported bytes. <!-- D:LP8 -->

## Finding a texture

One tile per source file, with a thumbnail, name and badges. A packed output, or a texture whose alpha is data (a normal's specular, a mask), draws its colour only, without the alpha as transparency. <!-- D:LM15 --> An amber border means the texture waits for an answer ([Deciding](GUI-Texture-Panel.md#deciding)). Click selects a tile, double-click opens the 2D preview ([Previews](Previews.md)). Selecting several is on [Bulk editing and renaming](GUI-Bulk-and-Rename.md#editing-them-together).

Helper files (raw AO, metallic, roughness and other masks) are rows under the tiles, not tiles ([Packing PBR maps](Texture-Packing.md#helper-textures)). A cube made of six face files is one item ([Cubemaps](Cubemaps.md)).

### Filters

The pills *Undecided*, *Warnings*, *Failed* and *Not in a set* show how many textures each would list. *Not in a set* also counts a lone texture in a one-file set, which does export; only the **No set** label on a row means the texture isn't written ([Textures in no set](GUI-Sets-Column.md#textures-in-no-set)). *Undecided* and *Warnings* leave out textures in no set. <!-- D:HF1 --> **Filter ▾** adds *Filter by type*, *Output format*, *Set membership* and *Sort*, and the search box and the tile size buttons sit beside them. A texture shows only if it passes every filter, and a filter only hides: a selection keeps its hidden textures. **Clear filters** keeps the sort and the tile size. The type, format and set filters, the sort and the tile size are remembered in `gui.toml` ([Installation](Installation.md)). The four pills start off each time Tessalith starts, [as the Sets pills do](GUI-Sets-Column.md#finding-a-set). <!-- D:LM12 -->

## The Archives view

**Archives**, the third header tab, opens a Skyrim SE archive (`.bsa`, version 105) so you can see what a mod ships and take files out of it (**Browse and extract**), and packs a folder of your mod into archives (**Create**). Browsing never changes the archive, and your project stays open under it. <!-- D:IL4 -->

1. Click **Open archive…**, or drop a `.bsa` on the window.
2. Read the facts line: files and folders, the archive's size, **LZ4** or **not compressed**, then its archive flags and file flags.
3. Click a folder in the tree to list it and everything below it, or type part of a path in the filter box. Click a row to select it; **Ctrl** adds a row, **Shift** selects a range. The footer counts the files shown and the size of the selection.
4. Click **Extract all…**, **Extract folder…** (the selected folder and below) or **Extract selected…**, then choose a folder.

![The Archives view after an extract: the facts line, the three Extract buttons and a result with one file not written.](../img/gui/GUI-Main-Window/archives-view.png)

Tessalith remembers that folder until you quit. The header shows it as **Extract to: …**, and the three buttons then write there at once, without the **…**. To choose another folder, click **Extract to: …** (before the first extract it reads **Choose extract folder…**). A grey button says why on hover. <!-- D:IL4 -->

### Reading the result

The page says how many files went where. **Replaced** and **Unchanged** appear when they aren't 0. **Unchanged** counts files that were already there byte for byte; Tessalith doesn't touch them. **Cancel** stops before the next batch of files ([batch size](CLI-Reference.md#sdc-bsa-extract)). The files already written stay, and the result says **Cancelled** when files were left out.

**Not written** lists each file Tessalith kept off your disk, with its reason, for example an unsafe name, two entries for one path, a link or folder in the way, or a different file already there. These are the rules of `sdc bsa extract`: [what it will not write](CLI-Reference.md#sdc-bsa-extract).

A different file that is already there is never replaced on its own. **Overwrite** (**Overwrite 3 files**, with the count of such rows) replaces exactly the listed ones, from the archive the result came from, and only while each still has the size and time Tessalith saw. While the page shows another archive, or none, a **From** line above the result names that archive. A file whose time can't be read isn't offered; `sdc bsa extract --overwrite` replaces it.

**Open folder** shows the folder in Explorer. **Close** clears the result, so the next extract can start. If you close the window while an extract or a create runs, Tessalith asks first: **Stop and close** or **Keep going**.

### Creating archives

**Create** packs your mod's files into Skyrim SE archives. <!-- D:IL4 -->

1. Click **Choose…** beside **Folder** and pick the folder that holds `meshes`, `textures` and the rest. An empty **Name** becomes its name and an empty **Destination** `<folder> packed` beside it; change either if you like.
2. Set **Largest archive** in GB. The game can't load an archive over 2 GB, so more than 2 is refused, and 2 keeps a small margin.
3. Pick **LZ4** (smaller; the folders the game's own archives keep uncompressed stay as they are, [which ones](CLI-Reference.md#sdc-bsa-create)) or **Not compressed** (every file as it is).
4. Click **Create**. Both tabs show progress while packing and **Cancel** while the job runs.

![The Create tab with a folder chosen, two Exclude rules, one Except rule and one file picked to leave out.](../img/gui/GUI-Main-Window/archives-create.png)

Files fill `<Name>.bsa` first; textures that don't fit go to `<Name> - Textures.bsa`, then `<Name>1.bsa` and so on, each numbered archive with a plugin to load it. **Add a loader plugin** also writes `<Name>.esp`. With a separate **Destination** and that option off, ship your own matching plugin (for example, `MyMod.esp`) beside `MyMod.bsa`. A file directly in the folder stays loose, and so does a file Create can't store ([the rules](CLI-Reference.md#sdc-bsa-create)).

To leave files out, type rules in **Exclude**, one per line: `*.psd` matches a file name in any folder, `source\**` everything below `source`. **Except** packs files a rule matched anyway, for example `thismodsupports.json` when `*.json` is excluded. Tessalith keeps both lists in `gui.toml` each time you click **Create**. **Exclude file…** leaves out one file you pick, for the next run only, even when an **Except** rule matches it. Nothing is counted before the run: the result lists each file left out as `<path> (excluded)`.

Create asks before replacing or removing existing archives and lists their names, sizes, times and reasons. Click **Replace N files** to approve the list or **Keep them** to end the run without publishing. Packing can find more existing archives and prompt again. A folder, link or file that first appears during packing blocks Create at an archive name the run will write. At a stale archive name, Create keeps the entry and warns. [Loader plugins follow their own rules.](CLI-Reference.md#sdc-bsa-create) The result lists replacements and each archive's size, files and flags. **Open** shows it in **Browse and extract**. For textures only, use [Pack](GUI-Review-and-Export.md#packing-the-export-into-bsas). <!-- D:IL9 -->
