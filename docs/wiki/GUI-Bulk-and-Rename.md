# Bulk editing and renaming

For anyone fixing many textures or sets at once, reading files under corrected names, or renaming a set's outputs.

## Selecting several

Ctrl+click adds or removes one entry. Shift+click selects a range in the column's order. Both work on helper rows. In Textures, Ctrl+A selects the visible texture tiles and skips helper rows. Textures and sets are selected separately. Changing a filter keeps hidden selections in the bulk edit.

With a set active, Ctrl+A selects visible sets with files of their own that pass the Sets filter. Ctrl+A and Shift+click ranges skip folded groups. If no set qualifies for Ctrl+A, your selection stays as it was. Folding a group keeps its already selected cards in the bulk edit. <!-- D:JV6 --> If either the active set or the card you click has no files of its own, Ctrl+click and Shift+click select only the card you click. <!-- D:JV3 -->

## Editing them together

With two or more textures selected, the centre shows their settings in one panel. A row only writes when you touch it, and it writes every selected texture that can take the value; the reasons for the others are on hover. **↺** resets a field on all of them, even a locked one. With several sets selected, chips pick which of their maps to edit. **Re-encode n DDS files** does for the selected DDS inputs what **Re-encode this file** does for one ([Texture settings](GUI-Texture-Panel.md#dds-files-in-the-folder)).

Every bulk edit is one undo step and one plan. A read-only `sdc.toml` takes none. When the selected textures' formats read different Effort keys ([Effort](GUI-Texture-Panel.md#effort)), the Effort row offers **Fast**, **Default** and **Max**, and a pick writes each texture's own key. BC1 is skipped on **Max**, and so is any format with no search setting. <!-- D:JI4,NS9 -->

### Choosing a type for the undecided ones

When some of the selected textures wait for a type, a card comes first: **What kind are these {n} textures?** (**What kind is this texture?** for one). It asks only about the textures you selected, whether or not they are in the current Review run. <!-- D:LM8 -->

1. Click a likely-type button, or open **Type for {n} textures**, which starts on **Choose a type**. The buttons come from the same sources as a single texture's ([where they come from](GUI-Texture-Panel.md#picking-the-type)), pooled over the selection. Here a button only fills the dropdown and writes nothing; on a single texture it sets the type and moves on. The dropdown lists only types every one of those textures is offered, so no texture is skipped. <!-- D:LM8,LM9 -->
2. Click **Apply to {n}**. Every texture on the card gets the type as one undo step and one plan.

Under **Apply** a line counts the selected textures that already have a type ("{m} other selected textures already have a type."); the card leaves them alone. **Apply** is off with "Pick a type from the list first" until you pick, and while a plan runs or `sdc.toml` is read-only. It reads your selection again at the click, so a texture that decided meanwhile is not touched. <!-- D:LM8 -->

### What an edit reaches

A row that writes the same value to every texture says how many of the selected textures it reaches: "applies to {k} of {n}", also when k is n. Hover it for why the others are skipped. <!-- D:LM11 -->

- **Rows with options that differ in reach:** the mip filter, BC7 weighting, BC1/BC3 weighting, Format and DDS tag list every option as "{option} ({k} of {n})", counting the textures a write of that value reaches. A texture that already holds the value counts. An option that reaches none is greyed ("None of the selected textures can take this"), and while an edit is running every other option is greyed too ("Wait for the plan to finish"). A read-only `sdc.toml` greys every row, and the panel says why. The row's note groups options of equal reach, widest first, two groups at most, then "others vary". <!-- D:LM11 -->
- **Texture type:** a type that some of the selected textures would refuse reads "{type} ({k} of {n})" in the list, for example where a packing recipe can't follow it. A type none of them can take is greyed.
- **A packed output** is a tile of its own, so Ctrl+A selects it, and an unlocked setting such as mip levels is written to the output's own entry. A source that feeds an output but has no job of its own is skipped. Hover either tile: the output says what it is made from, the source says "Packed into {output}: changing this file changes {output}." and, for one with no job, that bulk edits skip it. <!-- D:LM16 -->
- **Variance bake and Bake limit** show when a selected texture can [receive the bake](Texture-Packing.md#turning-it-on-or-off); the others are skipped. After you change a texture's own **Texture type**, every row but **Texture type**, **Format** and **DDS tag**, its **↺**, the **Green** buttons and Copy settings leave that texture alone until the plan is done ("Wait for the plan to finish"). If that plan fails, they wait for the next one that works ("The plan must run again first"). If Copy settings copies **Texture type** too, it goes by the new type at once. <!-- D:PU7,PU8 -->

When the selection holds normal maps, a **Green** row under Format sets them all to OpenGL (**Treat as OpenGL (flip green)**) or DirectX (**Treat as DirectX**) in one undo step. Normal maps in a locked slot, model-space normals (`_msn`), textures still waiting for their type, and other textures are left as they are, and the row's hover says why. Like **Apply**, it is off while a plan runs or `sdc.toml` is read-only, and it reads your selection again at the click. <!-- D:LQ -->

## The right-click menu

Right-clicking a selected tile or set keeps the selection; right-clicking another entry selects it alone.

![A texture tile's right-click menu.](../img/gui/GUI-Bulk-and-Rename/tile-menu.png)

- **Copy settings from <texture> to N…**, with two or more textures selected, <!-- D:RJ13 --> opens a checklist of the last-clicked texture's own settings, all ticked. Untick what you want to keep. The checklist drops any settings that the source's new plan makes unavailable. **Apply** needs at least one eligible setting ticked. A format a target's type doesn't allow is skipped for it, so a [grey map](GUI-Texture-Panel.md#how-edits-are-saved) never takes BC7. Copy skips **1-bit alpha** and **BC1/BC3 weighting** on a texture whose **Texture type** it changes. Copy those settings again once the new type is applied. Copy also skips **BC1/BC3 weighting** while the source's or the target's plan is still running. <!-- D:NF4,NH7 --> **Green** is on the list when the source sets its own convention; it is judged on the type the copy gives the target, and skipped like the **Green** row above. <!-- D:NS8 --> Textures only: to copy between sets, use **Select members of kind** first. The material values of a set copy with the JSON entries below.
- **Copy JSON settings from <set> to N selected…** copies the last-clicked set's exported material values (PGPatcher, CS PBR texture set and material object, complex material, XPMF, Advanced skin) to the other selected sets. <!-- D:LJ1 -->
- **Copy JSON settings** and **Paste JSON settings from <set> to N selected…** do the same through a clipboard that lasts until Tessalith closes, also into another project.
- Matches, slot commands, Rename, locks, paths, record fields, each set's export choice, its XPMF PBR switch and `disabled` in its complex material JSON stay its own. <!-- D:NS16 --> A value a target can't take is skipped, and the reason shows in Messages. Copy settings and bulk edits skip BC6H on a colour map whose source can't take it ([the rule](Texture-Types.md#when-to-use-bc6h-for-colour)), with that reason, and switching the project's preset to one that would give such a map BC6H keeps its old format in its own `sdc.toml` entry and says so in Problems, with an Undo while that is the last step (an entry still waiting behind Redo steps when you save and reopen is lost: the map shows as blocked, and you pick its format). <!-- D:NC5,NC12 -->
- **Reset all settings for N…** removes their `sdc.toml` entries after asking. It keeps your acknowledgements, skips a texture in a pinned slot, and leaves a normal with a [packed hair flow](Texture-Packing.md#what-changes-in-the-panels) its own texture type and alpha settings.

## Renaming

Right-click a texture, or a PGPatcher PBR set for Outputs. **F2** on textures opens Inputs, which is offered in the Textures view only. <!-- D:LJ3 --> **F2** on a set renames the set itself, as **Rename…** in its menu does. <!-- D:RJ15 --> The dialog has two modes.

| Mode | What it does | Saved where |
|---|---|---|
| **Inputs** | Reads a misnamed source under a corrected name (a normal map without `_n`, a file in the wrong folder). The tile shows *read as <name>*. The file on disk is never renamed, and it keeps its own settings and set. | `sdc.toml`: `[inputs."<file>"] as = "<new path>"`. **Clear input alias** in the tile menu removes it and moves the set's entry back to the id the file's own name gives. |
| **Outputs** | Gives a PGPatcher PBR set's outputs a new base name, or with *Whole path* a new folder too. Each keeps its suffix (`steel.dds`, `steel_n.dds`, `steel_rmaos.dds`). The rows show game paths under the export folder (`textures/pbr/armor/wall`). <!-- D:HJ9 --> Outputs already exported under the old name stay where they are. The entry appears only when a selected set is a PGPatcher PBR set on Community Shaders; a mixed selection renames those sets and the label shows their count. A vanilla set renames through **Map to target**. <!-- D:HJ1 --> | The set's PGPatcher **Rename**, so the JSON follows, through slot commands when the set has more than one match ([Rename](GUI-PGPatcher-JSON.md#rename)). A set that already has an `output_name` in `sdc-project.toml` keeps writing under it, and the set editor can clear it. <!-- D:HJ2 --> |

![The rename dialog in Inputs mode.](../img/gui/GUI-Bulk-and-Rename/rename-inputs.png)

Unless you tick *Whole path*, the dialog changes only the base name, the part before `_n`, `_normal` and so on. Tick *Regex* for a pattern and use `$1` in *Replace* for a group; *Whole path* also runs over the folders. In Outputs mode a new folder is written as PGPatcher slot commands ([Rename](GUI-PGPatcher-JSON.md#rename)). <!-- D:HJ5 --> **Apply** stays off while a row is red: two names collide, an output lands on a file another texture writes, Windows can't use the name, the path leaves `Data`, the extension changed, or an output name ends in a map suffix.

## Input name box

The set editor's heading shows the path the set's textures are read as, without the diffuse's suffix (`body` for `body_albedo.png`). Type a new one and press Enter, or click away: every member of the set gets an `[inputs]` alias as one undo step, and its TruePBR settings, pins and borrows follow. So do the settings of its packed file. The name is refused if `sdc.toml` already has some under it, or has two entries for the file that disagree. <!-- D:PZ8 --> On a TruePBR set the PGPatcher match key follows too, so the entry matches the meshes that use the new name, and the outputs move under `textures\pbr\` with it. <!-- D:JH1 -->

A grey completion follows what you type, drawn from the last scan and this project's diffuse paths. Amber means the name is unknown, which only warns. A red outline means it can't be used, with the reason on hover.

| Key | Effect |
|---|---|
| **Tab** | Takes the grey completion up to the next `/`. |
| **Esc**, twice | The first closes the list, the second puts the old name back. |
| **Ctrl+Up / Ctrl+Down** | List the known names for the path segment (the part between two `/`) under the cursor, to replace just that segment. |

The **▾** lists the known paths under the folder before the last segment, with a filter box.

On a TruePBR set the **Match** menu beside it picks the slot that list works on. **Match 1 · Diffuse** is the list above. Under **Match 2** to **Match 8** it holds the scan's textures for that slot, or every known texture with **All slots** ticked. A pick there sets that match in the PGPatcher JSON and names the set after the texture, without the slot's suffix, in one undo step: `armor/steel/plate_n` under **Match 2** names the set `armor/steel/plate`. <!-- D:PZ3 -->

- The line above the list says what a pick does before you click.
- A cubemap (**Match 5**), or a texture without one of the slot's suffixes, sets the match and leaves the name.
- When another set, its settings or its files have the name, the click changes nothing and the list says which set is in the way. It does the same while Tessalith is still planning. <!-- D:PZ4 -->

To set a match without renaming, use the [Match row](GUI-PGPatcher-JSON.md#matching).
