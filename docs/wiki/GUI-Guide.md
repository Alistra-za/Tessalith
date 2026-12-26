# GUI guide

A map of the GUI (`tessalith.exe`) for anyone who just opened it, plus the keys, the bottom panel and the dialog rules that apply everywhere. For a first set from source folder to DDS, start with [Getting started](Getting-Started.md).

## The main window

![Tessalith's main window with a folder open: the header on top, the Textures and Sets columns, the settings of the selected texture and the bottom panel with its Problems tab. Numbered red markers point at the areas listed below.](../img/gui/GUI-Guide/main-window.png)

The picture shows a small made-up mod. **Preview**, in the upper right corner of the centre, shows the selected texture or set large: see [Previews](Previews.md).

1. **Open, Undo, Redo**: [Main window](GUI-Main-Window.md#header).
2. **MO2…**, **Preset** and **Tools ▾** share this part of the header. [Header menus](GUI-Main-Window.md#header). The Mode (the target, `cs` or `vanilla`) is set in the [Settings tab](GUI-Main-Window.md#settings-tab); what modes and presets do: [Presets and targets](Presets-and-Targets.md).
3. **Textures / Meshes / Archives tabs**: [Main window](GUI-Main-Window.md#header); the Meshes view is [Mod scanning](Mod-Scanning.md), the Archives view opens and extracts a BSA, and packs a folder into BSAs ([The Archives view](GUI-Main-Window.md#the-archives-view)).
4. **Export to ▾**: [Export to](GUI-Main-Window.md#export-to).
5. **Save**: writes `sdc.toml` and `sdc-project.toml`.
6. **Review n files…**: [Review and Export](GUI-Review-and-Export.md#the-export-button).
7. **Texture filters**: [Finding a texture](GUI-Main-Window.md#finding-a-texture).
8. **Texture tiles**: [Finding a texture](GUI-Main-Window.md#finding-a-texture). An amber border means the texture waits for an answer: [Deciding](GUI-Texture-Panel.md#deciding).
9. **Sets filters**: [Finding a set](GUI-Sets-Column.md#finding-a-set).
10. **A set card**: [Sets column](GUI-Sets-Column.md#reading-a-set-card).
11. **Settings of the selected texture**: [Texture settings](GUI-Texture-Panel.md). Selecting a set opens the [Set editor](GUI-Set-Editor.md) instead.
12. **Settings…** (header): the [Settings tab](GUI-Main-Window.md#settings-tab), for the project's mode, preset and export folder and the app settings.
13. **Bottom panel tabs**: **Problems** ([Problems](GUI-Problems.md)), **Review** (only while an export is being reviewed: [Review](GUI-Review-and-Export.md#review)), **Messages** ([below](#messages)) and **Files** ([Files tab](GUI-Review-and-Export.md#the-files-tab)).

The line under the header is the [status line](GUI-Main-Window.md#status-line-and-banner).

## The bottom panel

Click a tab to open the panel on it. Click the tab that is showing, or the **▼** at the right, to collapse it. Drag its top edge to resize: every tab has the same height, and Tessalith keeps it after a restart. In a small window the panel is lower, so the view above it keeps room; a taller window gives your height back. <!-- D:RB1,RB4,RB7 -->

### Messages

Every status-line note and every toast (*Saved*, *Export finished*, *Scan finished*, the *Undid / Redid* note) is also logged in the **Messages** tab, newest first. <!-- D:CD5 --> **Clear** empties it, and it is gone when you close the window. **Ctrl+M** opens the tab, or collapses the panel when it already shows Messages. At start it also says when Tessalith had to use its built-in fonts ([fonts](Installation.md#what-you-need)).

After a plan, a batch of [values Tessalith recorded on its own](GUI-Problems.md#what-the-gui-writes-on-its-own) gets one row: "{n} types set automatically: {a}, {b}, {c}, and {m} more", or "{n} values set automatically: …" when the batch also set an alpha policy. Hover it for every file. When the batch set a file's type for the first time, the hover adds when Tessalith does that: a known ending such as `_n`, the folder, or the meshes and grass that use it. <!-- D:LM7 -->

Anything that needs a decision is a [dialog](#dialogs), not a toast.

## Keyboard

Press **F1** or **?** for the list of shortcuts, grouped by where they work. **Ctrl+K** opens the command palette: type part of an action's, a texture's or a set's name, and Enter runs it or selects it. It also opens the views, **Settings…** and **MO2…**. Enter acts only on a highlighted result, so it never starts Export by chance: a fresh palette highlights nothing, nor does a query whose letters are only scattered through a name. An arrow key or a click picks one of those. The best match can be greyed, with the reason why it is off. <!-- D:RH2 -->

### Keys in text fields

While a text field has the keyboard, only **Ctrl+K**, **Ctrl+S** and **Esc** act, so a shortcut never eats what you type.

- **Ctrl+S**, **Save**, the header's review or export button and Review's **Export** finish the edit and keep what you typed before carrying out the action.
- **Esc** in a field that commits when you leave it (a name, a match path) cancels the edit.
- No shortcut acts while a dialog, a menu or a box is open. A question from the Sets column blocks them in Textures only: in Meshes and Archives they work, and the question is still there when you return. <!-- D:PB9 --> A key whose action is off, such as Ctrl+Z with nothing to undo, does nothing.

### All shortcuts

For Ctrl+A in Textures and Sets, see [Selecting several](GUI-Bulk-and-Rename.md#selecting-several). In Archives, the global Messages, Undo and Redo shortcuts are off (a focused text field still undoes its own typing).

| Area | Keys | Action |
|---|---|---|
| Global | Ctrl+K | Command palette |
| Global | F1 or ? | Keyboard shortcuts |
| Global | Ctrl+M | Messages |
| Global | Ctrl+S | Save |
| Global | Ctrl+Z | Undo |
| Global | Ctrl+Y or Ctrl+Shift+Z | Redo |
| Textures grid | Ctrl+A | Select visible tiles or, from a set, matching sets with their own files outside folded groups |
| Textures grid | Left | Select the texture to the left |
| Textures grid | Right | Select the texture to the right |
| Textures grid | Up | Select the texture above |
| Textures grid | Down | Select the texture below |
| Textures grid | Shift+Left | Extend the selection to the left |
| Textures grid | Shift+Right | Extend the selection to the right |
| Textures grid | Shift+Up | Extend the selection up a row |
| Textures grid | Shift+Down | Extend the selection down a row |
| Textures grid | Enter or Space | Turn the preview on for the selected texture |
| Textures grid | Esc | Turn the preview off |
| Preview | [ | Previous texture |
| Preview | ] | Next texture |
| Preview | L | Magnifier lens on or off |
| Preview | T | Tile the picture 3×3 on or off |
| Preview | 1 | Show RGBA |
| Preview | 2 | Show R |
| Preview | 3 | Show G |
| Preview | 4 | Show B |
| Preview | 5 | Show A |
| Preview | 6 | Show the α-mask |
| Preview | PageUp | Larger mip |
| Preview | PageDown | Smaller mip |
| Sets | F2 | Rename the outputs of the selected PGPatcher PBR sets, or the inputs of the selected textures |
| 3D preview | Home | Recentre the 3D view (as a double-click) |
| 3D preview | V | Next 3D debug view (Lit, Albedo, Normals, …) |
| 3D preview | Ctrl+Shift+C | Copy the 3D view as an image |
| JSON editor | F8 | Next error in the PGPatcher JSON editor |
| JSON editor | Shift+F8 | Previous error in the PGPatcher JSON editor |
| Problems list | Enter or Space | Accept the focused Problems row's suggestion and go to the next row |
| [Dialogs](GUI-Guide.md#dialogs) | Enter | Press the dialog's safe default. In the [set-drop dialog](GUI-Sets-Column.md#moving-textures-between-sets), an unfocused Enter uses an available remembered answer. A focused answer button takes Enter itself. Replace still needs a click. |
| Dialogs | Esc | Cancel the dialog |

## Dialogs

- **Esc**, or a click outside, cancels. The rename dialogs, **Copy settings** and **Fill from names** ignore a click outside, so a stray click can't lose what you typed.
- In most dialogs, **Enter** presses the filled teal button, the safe default, and never saves, deletes or exports. <!-- D:FC5 --> In the [set-drop dialog](GUI-Sets-Column.md#moving-textures-between-sets), an unfocused Enter uses an available remembered answer. A focused answer button takes Enter itself. Replace still needs a click. The documents change when the drop completes. Duplicate creates its copy at that point. If Replace opens, both wait for confirmation. <!-- D:JW6 -->

Where to go next: [Troubleshooting](Troubleshooting.md) covers crash recovery.
