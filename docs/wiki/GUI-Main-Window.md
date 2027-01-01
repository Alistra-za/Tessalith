# Main window

For anyone opening a first folder: how it opens, what the header and the Settings tab do, how to find a texture, and how to look into a BSA in the Archives view. The GUI saves your decisions in the folder's `sdc.toml`.

## Opening a folder

A launch without a project opens the **Textures** start screen. Click **Open folder…**, choose **Open** → **Open folder…**, pick one from **Recent** (the last 10), or drag a folder onto the window; a dropped file opens its folder. A **Recent** folder that can't be opened is grey, and a click on it says why and offers **Remove from Recent**. <!-- D:RJ6 --> A folder without a file Tessalith reads says so and lists the types. <!-- D:RJ7 --> Tessalith reads it recursively and plans the conversion; nothing is written to your textures.

![The start screen with two recent folders.](../img/gui/GUI-Main-Window/start-screen.png)

Reopening a project restores the saved view and column widths. `tessalith.exe <folder>` opens that folder in place of the last project. If Tessalith can't read it, the start screen stays open and the status line gives the path and reason. With no project, the header hides **Undo**, **Redo**, **Save** and the export button, and the bottom tabs stay hidden. In **Meshes** you can browse the MO2 list and open a texture folder from the banner. Pending NIF edits bring back **Undo**, **Redo**, **Review** and the bottom tabs so you can export the edits on their own. <!-- D:JY10 -->

While it opens, a progress bar counts the files to plan and **Cancel** returns to the previous folder, with its undo history unless a project file changed meanwhile. When planning finishes, the thumbnails appear, settings become available and the status line gives one next step: **Undecided** for missing types, then **Problems**, then **Export to ▾** for a missing destination. A ready project gets the name of the header button to press. <!-- D:JY11 -->

Every later re-plan counts its files too. After your own edit the status line reads "Re-checking after your change…", then "Re-checking after your change: {done} / {total} files…"; after Undo, Redo and any other re-plan, "Re-checking…", then "Re-checking {done} / {total} files…". <!-- D:LM17 -->

### When `sdc.toml` is rejected

An `sdc.toml` that isn't valid TOML, or that has a newer schema version, stops planning: a folder opens without textures, and an open one keeps those of its last plan. A banner shows the error, and the GUI stays read-only until you fix the file and press **Reload**; then the textures appear. When unsaved edits are the cause (yours, or ones restored after a crash), **Undo** takes them back, and until then nothing is saved or exported. <!-- D:PV10 --> A setting Tessalith can't use is no rejection: it is [skipped and listed](Project-Config.md#where-the-files-are). A number out of range is reported per file as `CFG-INVALID` ([Diagnostic codes](Diagnostic-Codes.md)).

### When a setting needs your choice

Every export waits, **Export this NIF** included, while `sdc.toml` or the user config holds [one of these settings](CLI-Reference.md#settings-that-need-your-choice) that Tessalith can't use, or while the preset you chose isn't there. A `target` or `preset` the project names itself counts instead of the user config's, so then nothing waits for that one. You can still edit and **Save**. The row in Problems and Review says what to do; hover it for the file.

- **Mode or preset:** pick one. Clicking the value already shown counts.
- **Use the default:** takes that text out of `sdc.toml`, as one undo step. <!-- D:PV6 -->
- **Anything else:** set it where the row's button leads, or click **Open in editor**, fix or remove the line, then **Reload**.

## Header

- **Undo** and **Redo** go up to 200 steps (**Ctrl+Z**, **Ctrl+Y**). Hover either button for the step it will apply.
- **MO2…** picks the scan source: [Mod scanning](Mod-Scanning.md). **Preset** picks the preset the folder converts with and saves it as `preset` in `sdc.toml`; its last entry, **Presets…**, opens the **Presets** tab: [Presets and targets](Presets-and-Targets.md).
- **Textures**, **Meshes** and **Archives** switch the view. The header is the same in each, except that [Archives](#the-archives-view) shows only the tabs and **Settings…**. <!-- D:IN12 -->
- **Settings…** opens the [Settings tab](#settings-tab), where the Mode is set.
- **Save** (**Ctrl+S**) writes your project edits, including the value in the field you're typing in. A dot in the title means unsaved edits. Type and alpha choices you make or undo need a save even if the value matches disk. For a new project with settings to write, **Write project files now** saves them before the first export. <!-- D:JY6 --> The button beside **Save**: [Review and Export](GUI-Review-and-Export.md#the-export-button).

As the header narrows, **Export to ▾** first cuts the export folder in the middle, down to its drive and last folder; hover it for the whole path. Then **Tools ▾**, **MO2…** and **Preset** move into **⋯**, in that order. **Settings…** stays in the header. The destination, save and export controls wrap together. <!-- D:JY13,LC1 --> A restored window larger than your GPU can display is reduced, and the adjustment is logged. <!-- D:JY17 -->

### Export to

**Export to ▾** holds the export folder, saved per project in `sdc-project.toml`. With none chosen it reads **Export to: not chosen ▾** and Review blocks the export: a project never takes over the folder you picked for another mod. <!-- D:FB1 -->

![The Export to menu.](../img/gui/GUI-Main-Window/export-to-menu.png)

**Choose export folder…** sets the destination. The picker starts in the first folder that exists among this project's destination, your last accepted export folder and the project folder (the most recent project's parent with no project open). The pickers for Also folders, target mod and saving a report start at the project folder or that parent. <!-- D:JY14 --> **Open export folder** opens it in Explorer; when it is grey, the reason appears beside its name. The two ticks here are **Also export as Vanilla** and **Also export as Complex material**. [What each folder holds](Set-Shaders.md#also-export-as-vanilla-and-cm).

With a project open, **Tools ▾** holds **PGPatcher JSON editor…**, **Make marker cube…**, **Re-encode every output** and **About Tessalith…**. The JSON editor needs `cs` mode and a loaded sets document. With no project open, **Make marker cube…** and **About Tessalith…** are under **More ▾**. <!-- D:JY12 -->

![Tools menu with the JSON editor, marker cube, one-export re-encode switch and About.](../img/gui/GUI-Main-Window/tools-menu.png)

**About Tessalith…** shows the copyright, the no-warranty line, the GPL-3.0-or-later licence link and the **Third-party licences** of the BC7 and BC6H forks. The last line links this build's source: **Source for this release** (the tag) or **Source for this build** (the commit); with no revision recorded it reads **Source revision unavailable** as plain text. **Close** and Esc close it, and so does Enter, unless a link has focus: then Enter opens that link. <!-- D:NM7 -->

### Status line and banner

Read `57 files → 68 textures (11 packed or generated) · 7 sets` as files found on disk, textures planned, and sets with cards. The status line also gives a VRAM estimate for the selection and the folder, and shows export progress. <!-- D:JY8 --> A banner appears under it when something needs you, such as a rejected `sdc.toml`; all of it is also kept in [Messages](GUI-Guide.md#messages).

## Settings tab

**Settings…** opens in the current view (from Archives, in the Textures or Meshes view under it), even with no folder open. In **Meshes**, docked Settings, Presets and the JSON editor cover the mesh list; **Back to meshes**, **Close** or **Pop out** reveals it. <!-- D:JY15 --> [Which edit Undo reverses over Meshes](GUI-NIF-Edit.md#pending-edits-undo-and-source-changes). The top section belongs to the open folder, the lower one to every project. <!-- D:JI1 -->

![The Settings tab: the project's Mode, Preset and export folder, then the Preview, Checks, Export, Cache and Columns groups.](../img/gui/GUI-Main-Window/settings-tab.png)

### This project

These rows are saved in the open folder's files; with none open, the section reads "No project open".

| Row | Writes |
|---|---|
| **Mode** | Choose **Community Shaders (cs)**, **Base game (vanilla)** or a [custom target](Presets-and-Targets.md#custom-targets). Hover a custom name or move to it with the arrow keys for the file and newest format. The header’s **Preset** list follows the base. |
| **Preset** | `preset` in `sdc.toml`, the same value as the header's **Preset**. |
| **Archive size** | [`encoder.rdo`](Project-Config-Fields.md#encoder) under `[defaults]` in `sdc.toml`. An inherited level shows where it came from, or says it varies by texture type. <!-- D:LP8 --> |
| **Export folder** (**Choose…**, **Open**) | The export folder in `sdc-project.toml`, the same value as [Export to ▾](#export-to). |
| **Export without review** | Sets `[project] export_without_review` in `sdc-project.toml`. [When Tessalith still opens Review](GUI-Review-and-Export.md#the-export-button). |

**Problems** lists broken target files. Only the one you use stops export. Fix the file and click **Reload** on its row. You keep your unsaved edits. If the file changed since you opened the project, check the new plan before exporting again. **Save** writes the file name without `.toml` to `target` in `sdc.toml`. <!-- D:XE17 -->

A custom mode turns off **Also export** in the window and in `sdc export`. Switch back to **Community Shaders (cs)** to use your saved ticks again. <!-- D:XE8 -->

**Mode**, **Preset** and **Archive size** save with **Save**. The export folder saves at once, or with **Save** while `sdc-project.toml` has unsaved edits. All of them, and the set edits, are greyed while `sdc.toml` is read-only.

### App settings

These apply to every project and save to `gui.toml` at once.

| Group | Controls |
|---|---|
| Preview | **Live encode**: the expanded preview encodes again after every edit; off, use **Encode now**. The preview toolbar has the same switch. |
| Checks | **Low detail**, **Green direction**, **Parallax**: [Artist checks](Texture-Types.md#artist-checks). |
| Export | **Validate exported DDS**: each export decodes every DDS again and checks it; off by default ([what is checked](Validation-and-Output.md#what-is-checked)). <!-- D:LG6 --> |
| Cache | **Analysis cache limit**: [Where Tessalith keeps its files](Installation.md#where-tessalith-keeps-its-files). |
| Columns | **Textures**, **Sets**: ticked shows the column. |

**Live encode** and the 3D set preview leave out **Archive size** and say so when it would apply; **Encode now** shows the exported bytes. <!-- D:LP8 -->

## Finding a texture

One tile per source file, with a thumbnail, name and badges. A packed output, or a texture whose alpha is data (a normal's specular, a mask), draws its colour only, without the alpha as transparency. <!-- D:LM15 --> An amber border means the texture waits for an answer ([Deciding](GUI-Texture-Panel.md#deciding)). Click selects a tile, double-click also turns the [preview](Previews.md) on; for several see [Bulk editing and renaming](GUI-Bulk-and-Rename.md#editing-them-together).

Helper files (raw AO, metallic, roughness and other masks) are rows under the tiles ([Packing PBR maps](Texture-Packing.md#helper-textures)). A cube of six face files is one item ([Cubemaps](Cubemaps.md)).

### Filters

The pills *Undecided*, *Warnings*, *Failed* and *On its own* show how many textures each would list. *On its own* counts a lone texture in a one-file set, which does export, and a texture in no set; only a row's **No set** label means it isn't written ([Textures in no set](GUI-Sets-Column.md#textures-in-no-set)). *Undecided* and *Warnings* leave out textures in no set. <!-- D:HF1,RH7 --> **Filter ▾** adds *Filter by type*, *Output format*, *Set membership* and *Sort*; the search box and the tile size buttons sit beside them. A texture shows only if it passes every filter, and a filter only hides: a selection keeps its hidden textures. **Clear filters** keeps the sort and the tile size. The type, format and set filters, the sort and the tile size are remembered in `gui.toml` ([Installation](Installation.md)); the four pills start off each time, [as the Sets pills do](GUI-Sets-Column.md#finding-a-set). <!-- D:LM12 -->

## The Archives view

**Archives**, the third header tab, opens a Skyrim SE archive (`.bsa`, version 105) to see what a mod ships and extract files (**Browse and extract**), and packs your mod folder into archives (**Create**). Browsing leaves the archive and project untouched. <!-- D:IL4 -->

![Archives with nothing open.](../img/gui/GUI-Main-Window/archives-empty.png)

1. Click **Open archive…**, one of the last five listed, or drop a `.bsa` on the window. <!-- D:IN14 -->
2. The facts line: files, size, **LZ4** or **not compressed**; hover **Details** for flags. <!-- D:IN9 -->
3. Click a tree folder to list its files and below, or filter by part of a path; the footer counts the files shown. Click a row to select it (**Ctrl** adds, **Shift** a range); the footer adds the size. **Ctrl+A**, the arrows (**Shift** extends), **Home**, **End**, **Esc** and **Enter** (enters a folder) work. Click a heading to sort, again to reverse; double-click a **Folder** cell to enter it. <!-- D:IN10,IN11 -->
4. Click **Extract**; it says what it writes: **Extract 2 files** (selected), **Extract 14 shown** (the filter), **Extract scripts (62 files)** (the clicked folder), else **Extract all 116 files**. **Enter** never writes; it says "Click to run". <!-- D:IN13 -->

![The Archives view with two files selected.](../img/gui/GUI-Main-Window/archives-view.png)

The files go to the path after **to**: `<archive name> extracted` beside the archive, or a folder you pick there; **Open folder when done** opens it. With no file shown, **Extract** is grey and says why. <!-- D:IL4,IN8 -->

### Reading the result

![An extract's result: six files written, one not written.](../img/gui/GUI-Main-Window/archives-result.png)

The result is a band in the row under **Extract**: a dot (green, amber with files left out, red failed or cancelled), a sentence (**already there**, **not written**), **Open folder**, a details toggle (**Show 1 file**), an **x**. A job shows a progress bar there; **Cancel** stops before the next [batch](CLI-Reference.md#sdc-bsa-extract), written files stay. <!-- D:IN7 -->

**Not written** lists each file kept off your disk and why: an unsafe name, two entries for one path, a link or folder in the way, a different file there ([the CLI's rules](CLI-Reference.md#sdc-bsa-extract) are the same).

A different file there is never replaced on its own. **Overwrite 3 files** replaces exactly the listed ones, from the result's archive (**From** in the details), only while each still has the size and time Tessalith saw; a file whose time can't be read isn't offered.

A next job replaces the result; files listed for **Overwrite** hold the next extract until you overwrite or dismiss them. <!-- D:IN6 -->

### Creating archives

1. **Mod folder:** click **Choose…**, drop the folder on the window or use **Use the open project's export folder**. A line under it counts the files. <!-- D:IM2,IN16,IN17 -->
2. **Output:** **Name** must be ASCII (it names every archive and plugin). **Name** and **Destination** follow the folder until you edit them; a second folder then keeps what you typed and says so. <!-- D:IK2,IM2 --> A line under **Output** (the **Will write** column when wide) shows `<Name>.bsa` in the destination and, past the limit, `<Name> - Textures.bsa`, `<Name>1.bsa` and so on, a plugin per numbered set; the next counts files left out. The tick asks for `<Name>.esp`; one Tessalith did not write is kept with a warning. Create also writes an `_sdc` folder (its record of what it made, a lock and scratch folders) in the destination; keep it there and leave it out of an upload. Click **Create archives**; both tabs show progress and **Cancel**. Closing the window mid-job asks **Stop and close** or **Keep going**. <!-- D:IN15,IN18 -->
3. **Options**, folded to one line: **Split archives at** in GiB (2 at most; a decimal such as `1.5` or `1,5` works, and so do `K`, `M` and `G` after the number, as in `1900M`; a file too big for an **empty** archive stops the run and names a size that fits), **LZ4** or **Not compressed** ([which folders stay uncompressed](CLI-Reference.md#sdc-bsa-create)), and the pattern boxes. <!-- D:IM6 -->

![The Create tab with a folder and patterns chosen.](../img/gui/GUI-Main-Window/archives-create.png)

A file directly in the folder, or one Create can't store, stays loose ([the rules](CLI-Reference.md#sdc-bsa-create)).

**Leave out** takes one pattern per line: `*.psd` matches a file name in any folder, `source\` or `source\**` everything below `source` (a trailing `\` names the folder). **But still pack** packs files a pattern matched anyway. **Create archives** saves both lists in `gui.toml`; each box shows its patterns' file counts, or why none. **Leave out a file…** drops one picked file for the next run only, even from a still-pack pattern; **×** takes it back, and a file directly in the folder is refused. <!-- D:IM8 -->

Create asks first when an archive name is taken: a panel names the folder and gives each archive's size, date, fate and reason. **Replace N archives** approves; **Don't replace** writes nothing, and so does **Esc** while a button has the focus. <!-- D:IL9,IN19 -->

![The replace question: two archives, each with size, date and writer.](../img/gui/GUI-Main-Window/archives-replace.png)

The result lists replacements and each archive's size, files and flags; **Open** shows it in **Browse and extract**. For textures only, use [Pack](GUI-Review-and-Export.md#packing-the-export-into-bsas).

![A Create result: two archives, each with Open.](../img/gui/GUI-Main-Window/archives-created.png)
