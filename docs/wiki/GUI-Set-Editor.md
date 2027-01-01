# Set editor and mapping to a target

For anyone filling a material set's slots, wiring packed channels, or pointing a set at a record, mesh or file of your target mod. Cards, moves and filters are on [Sets column](GUI-Sets-Column.md).

## The set editor

Select a set to open its editor. The centre column shows [readiness](#is-the-set-ready), the [input name box](GUI-Bulk-and-Rename.md#input-name-box), the **Match** menu, **+** and the [Match row](GUI-PGPatcher-JSON.md#matching) on TruePBR sets, and [**Preview**](Previews.md#turn-the-preview-on), which shows the set on a mesh. With **Preview** off, [Output files](#output-files) and slot rows precede two tabs. **Material** (**Set** without PGPatcher JSON) holds [PGPatcher settings](GUI-PGPatcher-JSON.md#whats-on-the-material-tab) or an [Advanced skin](PBR-Landscape.md#advanced-skin) or [PBR Landscape](PBR-Landscape.md) card. [**Also export**](#also-export-tab) holds Vanilla and CM settings.

![The set editor.](../img/gui/GUI-Set-Editor/set-editor.png)

## Is the set ready?

Readiness stays above the slot rows as you scroll. See [what counts against Ready](GUI-Sets-Column.md#reading-a-set-card). <!-- D:JO7 -->

- "Ready: nothing in this set needs you." with a green dot.
- "Ready: left out of the PGPatcher JSON, as intended." for a set that [matches nothing](GUI-PGPatcher-JSON.md#matching) and that you marked.
- "Not ready:" with an amber dot, up to three reasons as buttons, then "+k more in Problems" for the rest. A reason longer than two lines is cut; hover it for the whole text. <!-- D:RJ14 -->
- A red dot instead means the set blocks the export, as on its card. <!-- D:JO7 -->
- "Not ready: this set has no files yet." with no reason buttons, for a set you created that has nothing in it yet. A set whose entries match no file lists what is wrong instead, such as "No file matches …". <!-- D:JO7 -->

Click a reason to go to its fix:

- **A missing map** reads "no {slot} (Assign…)". This turns **Preview** off, scrolls to that slot row and outlines it, as [Go to set](GUI-Problems.md#go-to-set) does, and puts the keyboard on its **Assign…**. Slots 3 and 7, and slot 8 of a PBR set, add their number: "no Emissive, slot 3 (Assign…)". <!-- D:JO7 -->
- **Any other reason** unhides its kind and opens its row. [Keyboard focus in Problems](GUI-Problems.md#narrowing-the-list). <!-- D:JO7 -->
- **+k more in Problems** shows the hidden kinds among this set's reasons again, then opens the [ordinary set filter](GUI-Problems.md#narrowing-the-list). <!-- D:JO7 -->

## Output files

**Output files** lists planned DDS files from this set’s slots and members, including a file a share or link displaced and files without slots. Other sets list their own files. Hover a path for its full spelling. The closed header counts files present now, such as “2 of 3 on disk”. **Show in Explorer** appears for each file on disk. <!-- D:JR3 -->

## Slot rows

For a [custom shader group](Presets-and-Targets.md#add-a-shader-group), look under the target's name in **Shader**. The rows show the type and file ending for each slot.

Built-in shaders have one row per PGPatcher slot they use, in slot order, at most 8. An empty row adds its slot number, such as "Height (slot 4)"; **Skin wet**, **Skin detail**, **Projected noise** and **Detail normal** have none. <!-- D:PA7 --> A filled slot the shader can't use stays, amber, with the reason on hover. The cubemap has no row: set it with a slot command. A stored link or cleared slot that no row shows gets a line below the rows, with **Unlink** or **Restore**. <!-- D:NS14 -->

A heading line names the columns ("Slot", "File", "Size", "Format") while a row has a format dropdown, and "Alpha" while the Diffuse row has one. As the editor narrows, the file goes under the slot's name and an empty slot takes one line, then the dropdowns go to a second line. A name or value cut short shows in full on hover. <!-- D:JR4,NZ3,RI2 -->

**Size** is the size written. Its list holds the texture's own size and its half, quarter and eighth, each size once; a written size outside those steps is listed too. A pick sets [**Resize** and **Relative to**](GUI-Texture-Panel.md#resize-and-size-floor) (the texture itself) in one undo step, and **↺** clears both. It's greyed when `sdc.toml` can't set the size for this texture alone. **Format** shows the format and its space, with the full text on hover, and lists [what fits this texture](GUI-Texture-Panel.md#which-formats-are-listed). Change a linked or borrowed texture in its own set. <!-- D:NZ4,PA4,PA6 -->

When you borrow the **Normal** slot, [your roughness bake uses the highest-priority normal](Texture-Packing.md#variance-and-gloss-bake) your shader accepts from the lending set. The slot can show a different file.

When a PGPatcher entry or skin material uses a borrowed slot, **Problems** warns if no entry or material uses your own DDS. Export still writes it, and the warning can name a pack missing from **Output files**. The row names the lender and, when known, each shared pack input's owning set. <!-- D:LB -->

Remove the share or the own file, or drop the borrow. If a mesh or another mod uses the DDS, choose **Mark as intended** for this set and slot. <!-- D:LB -->

- Landscape sets add **Projected noise** and **Detail normal**. They aren't PGPatcher slots: [PBR Landscape](PBR-Landscape.md).
- Slot 7 holds the set's `_cnr` or `_f`. With both, the row turns red, lists each with a ✕ to take one out, and export warns "_cnr and _f both use slot 7", because PGPatcher has one slot 7. A `_g` and an `_sk` on slot 3 clash the same way.
- An empty slot 3 reads **Emissive** in a PBR set and **Skin** in an Advanced Skin set; either kind can be dropped on it. <!-- D:NZ5 -->
- Slot 8 of a PBR set reads **Subsurface / Coat diffuse**. A `_coat` in it reads **Coat colour + strength**. <!-- D:NZ6 -->
- A texture with no row, such as an environment mask, a complex `_m` or a second diffuse, is listed under the rows with its Size and Format, and a diffuse with its Alpha. <!-- D:RJ17 --> A complex `_m` also has its **Enable parallax** box there ([Texture settings](GUI-Texture-Panel.md#changing-a-setting)).

Drop a file from Explorer on a row to fill it. It must be a texture of the open folder and fit the slot; files are never copied, and the row says why if it refuses. The **Shader** dropdown lists the Mode's shaders, **Auto** clears your pick, and how a shader is chosen is on [Set shaders](Set-Shaders.md#how-the-shader-is-picked).

A pick also changes the type of the set's own diffuse, whatever it was and whoever set it, in the same undo step. The type is `skin_albedo` for **Advanced Skin**, `pbr_albedo` for the PBR shaders, `landscape_diffuse` for **Landscape**, `complex_grass` for **Complex grass** and `diffuse` for the others. **Auto** brings back the type from before your first pick, unless you changed the type since. The packed file (`_rmaos` or `_rfaos`) follows the type, as it does when you change it in the **Texture type** row. Leaving Skin albedo switches back only an `_rfaos` recipe Tessalith chose. Picking the recipe yourself keeps it, even if you pick the same value. <!-- D:TV3 --> A pinned diffuse, one shared from another set, and one whose `[files]` entry also matches another texture stay. *Wait for the plan to finish* means the pick has to change the type, and the plan doesn't show the last one yet: pick again when it does. A PBR set with a regular shader leaves the PGPatcher JSON. <!-- D:PW1 -->

`sdc export` and `sdc status` read your saved shader pick. `sdc convert` relies on file types instead. When you pick **PBR**, **PBR grass** or **PBR Landscape** for a set with a `_fuzz` or `_sheen` map, Tessalith writes the types `sdc convert` needs in the same undo step:

- `subtype = "pbr_fuzz"` on the fuzz map. It gets none when the set has its own `_f`, when you set its `helper.role`, or when it is a DDS kept as it is.
- The PBR type (`pbr_albedo`, `pbr_normal`, `pbr_emissive`) on eligible members whose type Tessalith chose.

Picking **Auto** or a shader outside the PBR family takes back what that pick wrote on the other members, unless you changed it since. A shader outside the PBR family, other than **Advanced Skin**, also restores `glow` on glow maps Tessalith typed while the set was PBR, so `sdc convert` types those files the same way (the fuzz map is another matter: [Does the CLI use my GUI edits?](CLI-Reference.md#does-the-cli-use-my-gui-edits)). A file in a pinned slot keeps its type either way. <!-- D:JQ9,JQ16,JQ31,JQ54,JQ59 -->

[Picking a shader for a normal](Set-Shaders.md#picking-a-shader-for-a-normal) explains when the Normal slot follows your choice.

## Alpha

The Diffuse row's alpha dropdown shows the texture's alpha type (**Remove**, **Cutout**, **Blend**, **Cutout + Blend**, **Data**: [Alpha](Texture-Types.md#alpha)). Picking another type writes `alpha.policy` as one undo step. **Confirm** sits under it while the alpha is asked, and **↺** goes back to the inherited type once the texture has its own. <!-- D:JI5 -->

## Slot menus

Right-click a slot row, or a member chip on a card. **Show in Explorer** there selects the source file.

- **Clear**, **From this set** and **Path** each take one Undo step. Clear and From this set drop a share on a borrowed slot. <!-- D:HC7 --> On a set that writes a JSON entry, a cleared row reads “Left out of the JSON: you cleared this slot.” **Use this file** removes the clear and uses the file underneath, including a shared file. <!-- D:JR1 -->
- **From another set** links slots 1 to 8 to a map for the same game slot. Slot 7 offers Coat and Fuzz. Click the source set to open it. A **Path** to one of your project's files is the same link; any other reads “set by path”. **Link to a file in this set** does the same with any file this set writes, whatever its kind: its `_rmaos` in slot 8, say. <!-- D:RG7 --> **Unlink** removes the slot command and keeps any share underneath. Both Unlink and Use this file are off on a pinned slot. <!-- D:JR1 --> A link to a local map can turn on [automatic feature settings](GUI-PGPatcher-JSON.md#your-textures-turn-features-on).
- On an Advanced skin set's empty **Skin wet** or **Skin detail** row, **Assign…** lists that kind of file from the set's own folder, if it's in no set or alone in a set of its own that you haven't changed. A file still waiting for a type is listed as *undecided* and is typed for the slot when you pick it. Pick a file to move it into the set, as one undo step. **From another set** borrows another set's map instead. These two slots have no Path. <!-- D:JD1 -->
- **Pin this slot (always use this file)** keeps the slot's file as it is. A pinned slot refuses drags and slot commands, bulk edits skip it (*slot locked*), and automatic re-typing leaves it alone. Pinning the diffuse of an Advanced skin set has a side effect: [Texture types](Texture-Types.md#suffixes). The pin never goes into the PGPatcher JSON ([where it's saved](GUI-Sets-Column.md#where-set-edits-are-saved)).
- **Keep the original texture** / **Let PGPatcher replace the texture** toggles the slot's PGPatcher lock (`lock_diffuse`, `lock_normal`, `lock_emissive`, `lock_parallax`, `lock_rmaos`, `lock_cnr`, `lock_subsurface`) on a set that writes a PGPatcher entry. PGPatcher then leaves the mesh's own texture in that slot. The file is still exported, and the card shows a padlock, *kept by PGPatcher*. A `slotN` command on the same slot wins ("slotN overrides the lock"). There is no slot 5 lock: PGPatcher always clears that slot unless a `slot5` command sets it.

A link follows its texture: rename it, map it or change its matches, and the slot names the new path. If the texture is no longer written, the slot says why, and the set stays out of the PGPatcher JSON until you **Unlink** it or pick another. A path that two of your files are written to stays as typed. <!-- D:RG1,RG2,RG3 -->

Where a typed path names none of your files, but one of them has that file name in another folder, the row says where it is written and offers **Use {path}**. Tessalith never changes the path by itself: another mod may have a file there. <!-- D:RG6 --> If nobody has one, [the export asks first](GUI-Problems.md#rows-and-their-fixes).

**Slot commands…** on a row is the same list plus *Pin slot N*. A path you apply there while Tessalith is planning is written when the plan has finished; keep the window open. <!-- D:RG4 -->

![The menu of the RMAOS row in the set editor.](../img/gui/GUI-Set-Editor/slot-menu.png)

## Packed channel sources

The set's shader and maps pick the packed map, `_rmaos` or `_rfaos`; the row's title shows which. A `packing.recipe` in `sdc.toml` can change that ([Clear recipe](GUI-Problems.md#clear-recipe)). <!-- D:JR10 -->

Under a packed output's **Format**, each editable channel has a source picker: a helper, or **value** with a number box. In a slot row its name stands in the Alpha column. <!-- D:PA2 --> A long file name is cut at the front, so you can still read its suffix, and the full name shows on hover. <!-- D:JR4 --> Picking a helper adds the channel to that helper's `helper.fills` and takes it off the others, as one undo step ([Packing PBR maps](Texture-Packing.md#helper-textures)). **value** uses the channel's `packing.fill.*` with a **Reset**; it is greyed when the channel's file feeds it by name. The engine still decides: a pick that can't fill the channel shows the helper as not used, with the reason.

## Also export tab

The set editor's second tab holds the [Also export as Vanilla and CM](Set-Shaders.md#also-export-as-vanilla-and-cm) settings: one switch for this set, then the ones every set shares. <!-- D:JI2 -->

![The Also export tab of a PBR set: the Skip tick, the two Also export as ticks and the recipe numbers.](../img/gui/GUI-Set-Editor/also-export-tab.png)

- **This set:** **Skip vanilla/CM for this set** keeps a PBR set out of the Vanilla and CM folders. It stays greyed until you turn on one of the two ticks below. A set that isn't PBR reads "Also export reads PBR sets only; this set is not one".
- **All sets in this project:** **Also export as Vanilla** and **Also export as Complex material** (the same ticks as in **Export to ▾**), then the [recipe](Set-Shaders.md#the-recipe) numbers. The numbers stay greyed until a tick is on, and they apply to every set. The line under them says so: they're saved in this project's `sdc.toml` and used when **Vanilla** or **Complex material** is ticked. <!-- D:JK1 -->
- Hover a greyed control for the reason: an export is running, or `sdc.toml` is read-only. Outside the `cs` mode an unticked **Also export as** box is greyed too.

## Shared helpers

Under the slot rows, each helper the set shares ([Sets column](GUI-Sets-Column.md#moving-textures-between-sets)) has a row with its name, outlined in the text colour, with two linked rings before the name. Click the row to open the helper. **Shared with** lists every set sharing it. Channel source pickers include shared helpers. **✕** (**Stop sharing**) removes it from this set only. The file stays put. Deleting the file clears the share and adds a line to Messages. <!-- D:HH7 -->

## Mapping to a target

Choose **Map to target…** to write the set’s files at paths from a plugin’s texture set record (`TXST`), a target mesh or a target texture. Use **Change mapping…** to pick another target or **Remove mapping** to restore the default output names.

- **Greyed when** no [scan](Mod-Scanning.md) with records exists and no target mod is set ("Scan your mods first"), and for a PGPatcher PBR set with an albedo under `cs` with no target mod: those name their outputs in the JSON, so use **Rename outputs**. <!-- D:HG8,HL4 -->
- **The target mod** is the mod folder you're working on. The dialog's top row shows it, read only, with **Choose…** and **Clear**. Tessalith only reads the target and never writes into it, so it refuses a folder that is your export folder or [one Also export writes](Set-Shaders.md#also-export-as-vanilla-and-cm), sits inside one or holds one, with the reason in red. <!-- D:HL1,PX7 -->
- With a target mod, choose **Record** (from its plugins), **Mesh** (texture paths on its shapes) or **File** (a texture base such as `textures/…/arch`, with suffixes grouped). Without a target mod, the list shows every winning scan record. Mesh and file mappings store `base` in `[sets.txst]`. A slot the source lacks goes to the base's folder, with the file's default name on the base's name. Where the target has two files for one slot, such as `_n` and `_msn`, a map goes to the one with its own ending. Only loose files appear. A BSA-packed target supplies records only. A target outside the scan has none (“Records come from the MO2 scan; this mod isn't in it”, “…this folder has no plugin” for a texture folder, or “…this folder can't be read” with the reason). <!-- D:HL3 -->
- **`used by (N)`** counts the target's records and its distinct mesh paths (meshes sharing a colour path count once) that name the row's colour path, the row's own mesh or record included, so you see what a file replaces. <!-- D:HL2 -->
- Search winning records by EDID, FormID, plugin or colour path. Every search word must match. Select a row to see each file’s new path or “keeps its own path”. Click **Map** to save. Enter also saves while no widget has focus. Clicking outside leaves the mapping alone. <!-- D:HG8 -->
- **The mapping survives load-order changes.** <!-- D:HG8 --> `[sets.txst]` in `sdc-project.toml` copies the record's paths, so a new scan never moves an output by itself. The card shows `Record: …`. The target mod itself is kept as `[project] target_mod` in the same file; `sdc convert` doesn't read it.
A slot file is written at the record's path, ahead of **Rename outputs**. A file with no slot in the record keeps its path. A record path outside `textures/` or not ending in `.dds` is never written, and two sets on one path give the duplicate-output row. A file already there that Tessalith didn't write is kept and reported as `OUT-UNKNOWN-EXISTING` ([Validation and output](Validation-and-Output.md#re-runs-and-if-changed)). <!-- D:HG5,HG6 -->

An empty slot of a mapped set reads one of three ways:

| Row | Meaning |
|---|---|
| The other set's file, dot hover **borrowed from {set}** | Another set in the project writes the record's path. Nothing is added to `sdc-project.toml`, and one `_n` is written. <!-- D:HG7 --> |
| Grey **From record: body_s.dds** | No set writes the path. The slot counts as supplied: no missing-map warning. |
| **empty** | The record names nothing for the slot. |

A file the set has, a borrow and a pin all win over a fill. **Clear** turns a fill off and brings its missing-map warning back; **From {set}** or **Use the record's slot** turns it on again. <!-- D:HG7,HG9 --> After a scan, a mapped set whose paths differ from the record gets a Problems row "Record {EDID} changed" with **Use new paths**. A record missing from the scan gets an Info row and the mapping stays. <!-- D:HG8 -->
