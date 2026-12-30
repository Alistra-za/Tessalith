# Sets column

For anyone grouping textures into material sets: reading a set card, finding a set, and moving textures and sets around. Selecting a set opens the [Set editor](GUI-Set-Editor.md) in the centre.

## Reading a set card

One card per material set. Its title is the set's id. An id that doesn't fit is cut (`…/stone/banner` for `architecture/stone/banner`) to its last two parts, or more when two sets would read the same; a title may also wrap or take its own line. <!-- D:JR2,JR5 --> A status pill shows what the set is ("vanilla", "PBR → JSON", "PBR, no JSON" for a PBR set on a target that writes none, "PBR Landscape", "skin"), with a red dot when it blocks export, amber when it isn't ready and green when it is. A set is ready when neither it nor its textures has a problem row; notes, rows you marked as intended and checks don't count ([Problems and Notes](GUI-Problems.md#problems-and-notes)). <!-- D:JO5 --> A created set with no files of its own is usually amber. A project-wide blocker can turn a card with an empty id red; for a borrower with no engine key, check **Project** in Problems for a blocked **Rename** path. Hover the pill for what the set writes and the state of each packed output. **⚠ n** opens the [ordinary set filter in Problems](GUI-Problems.md#narrowing-the-list). The shader combo sits on its own row; its hover says when Tessalith picked the shader.

A plain click on a thumbnail opens the set. For Ctrl+click, see [Selecting several](GUI-Bulk-and-Rename.md#selecting-several). Shift+click a thumbnail to open that texture's settings. With a thumbnail focused, Enter or Space opens the set. Hold Shift with either key to open the texture. <!-- D:JX1,JX2 --> While the set shows on a mesh, a click on a thumbnail [keeps the mesh](Previews.md#turn-the-preview-on).

Chips are lettered by the slot's suffix. The **?** beside the **Sets** heading lists what each letter, pill and **(auto)** means. <!-- D:LM5 --> Empty shader slots are hidden at rest. Hover the status pill to list them, or drag a texture over the card: a strip beside it shows the empty slots' letters, with a caption "{type}: no file yet" for each. A drop anywhere on the strip, captions included, goes to its card. <!-- D:JW1,NS4 --> Explorer files show no strip; dropping them on a card opens the files' folder. <!-- D:JW2,NS5 --> If the set owns or borrows a packed file, its chip reads RMAOS or RFAOS for that file. Linking slot 6 changes the thumbnail and keeps the lettering. An Advanced skin set with only a metallic input keeps RMAOS. The letter sits bottom-left on every chip. <!-- D:HE1 -->

A chip with a file hovers as its name, the slot's [type](Texture-Types.md#types-what-each-file-becomes) and "Shift+click to open its settings." A borrowed one has "borrowed from {set}" before its type. Linked, cleared and replaced slots read: <!-- D:LM5 -->

- **Linked:** "{slot} linked to {path}", then "{type}, from set {set}" or "{type}: {file}, set by path".
- **Cleared:** "{slot} (cleared): {file}", then "{type}: cleared, so the JSON leaves this slot empty".
- **Replaced by a link:** "{slot} (empty)", then "{type}: the link to {path} supplies the {slot} slot, so {file} is not written here".

A member that fills no chip but has a job adds its type's description under its role. <!-- D:JX1,LM5 -->

A small thumbnail on a chip's corner is a [helper](Texture-Packing.md#helper-textures) feeding that slot. A chip shows at most two; **+** or **+n** lists the rest, and a click on a file there opens its settings. <!-- D:JX4 --> A helper that appears on no chip or overflow list sits small at the end of the card. <!-- D:JW7 -->

A slot linked from another set ([From another set](GUI-Set-Editor.md#slot-menus)) has a small link mark at the top centre of its chip. A cleared slot shows a dim letter when it has a file to show underneath. <!-- D:JR1 --> A slot shared from another set has an outline in the text colour and two linked rings. A red **?** marks a borrow whose set is gone or a file that is gone. <!-- D:JW3 --> A slot shared from a set that shares it in turn reads the file that middle set shares, even when the middle set has its own file there. A loop of shares with no file in it shows the **?**. <!-- D:JN1,NS15 --> Delete the middle set, or **Clear** its share, and the far set's share passes on to the set the middle one shared from; after **Clear**, a middle set with its own file shares that instead. <!-- D:JN4,NS15 --> Right-click a **?** for **Remove from set** (or **Delete set** when nothing is left); each one is also a Problems row.

A set whose files are all DDS inputs Tessalith doesn't re-encode, such as a released mod's, is listed as vanilla and writes no JSON entry. <!-- D:JW1 --> **Re-encode this file** on its diffuse makes it a full set.

![A set card's right-click menu.](../img/gui/GUI-Sets-Column/set-card-menu.png)

The card's right-click menu holds **Export set** ([Exporting part of the project](GUI-Review-and-Export.md#exporting-part-of-the-project); with two or more sets selected it reads **Export n sets**), **Rename**, **Edit match…** (goes to the [Match row](GUI-PGPatcher-JSON.md#matching); off on a set with no PGPatcher JSON settings), the three **JSON settings** copy entries ([Bulk edits](GUI-Bulk-and-Rename.md#the-right-click-menu)), **Remove member**, **Delete set**, **Move to group** ([Groups](#groups)), **Move up**, **Move down**, **Move to…**, and **Map to target…** ([Set editor](GUI-Set-Editor.md#mapping-to-a-target)). Right-clicking a member that fills a slot opens that slot's menu instead: [Slot menus](GUI-Set-Editor.md#slot-menus). The **Rename** submenu is [Renaming](GUI-Bulk-and-Rename.md#renaming). <!-- D:LJ2 -->

## Finding a set

The search box matches any part of a set's id and ignores case. The pills *Not ready*, *Ready* and *No JSON* and **Filter ▾** (by shader) narrow the list, and they combine, except that *Ready* and *Not ready* turn each other off. <!-- D:RJ11 --> Hover *Ready* or *Not ready* for what Ready means. A filter only hides: the selection, the editor and the bulk panel stay. **Go to set** from Problems on a hidden set tells you it is hidden and offers **Clear filter**. Only the shader is remembered in `gui.toml`; the pills and the search start off each time Tessalith starts. <!-- D:LM12 -->

## Groups

Fold the sets you've finished into a group, so the column shows only what you're working on. A group is a header row with its name, how many sets it holds and the worst status among them (red blocks export, amber isn't ready, green is ready), and its sets sit indented under it. <!-- D:HF6 -->

- **Make one:** right-click a set, or a selection, then **Move to group** → **New group…** and type a name. Names are unique, upper or lower case alike; a taken name stays in the dialog with the reason. A group is gone when its last set leaves it.
- **Fold it:** click the header. Whether it's folded is kept per project in `gui.toml` and is not an undo step.
- **Join one:** **Move to group** → the group, or drag a set by its **≡** handle onto the header. Dragging a texture onto a header does nothing. <!-- D:HF8 -->
- **Header menu:** **Export group**, **Exclude from export** (**Include in export** takes it back; the header then reads *Excluded*; [Exporting part of the project](GUI-Review-and-Export.md#exporting-part-of-the-project)), **Rename…**, **Ungroup** (the sets stay) and **Select all sets**.
- **With a filter on,** a header shows only while a set in it passes, and reads `2 of 7`. A filter never folds or opens a group, and a set with no card isn't counted.
- **Revealing a set** unfolds its group if the set passes the filter. Selecting a different texture reveals its set; clicking the same one again leaves a group you folded closed. **Go to set** in Problems reveals the set when the selection changes. **Move to…** reveals the moved set when it has files of its own. <!-- D:HF7 -->

## Moving textures between sets

- Drag a texture from the Textures column onto a card to move it there, or onto empty space to start a new set. A filled slot asks **Replace** or **Cancel**.
- A texture from an untouched one-member automatic set moves directly, with a Replace question if the slot is filled. A texture from a set you created or edited, or one with several members, offers **Move it here**, **Share (borrow its finished output)** or **Duplicate the source for this set**. See [Shared roughness and the variance bake](Texture-Packing.md#variance-and-gloss-bake). For normal maps, see [Sharing specular alpha](#sharing-specular-alpha). The question highlights your last accepted answer when it's available, and holding Shift when you drop uses it; otherwise Shift opens the question. Enter: [Dialogs](GUI-Guide.md#dialogs). <!-- D:JW6 -->
- A shared slot follows its texture. When the texture moves to another set, starts a new set or comes in through **Fill from names…**, every set that shared it shares it from there, in the same undo step. Share another texture into a slot other sets share, and they share the new one from its set. Replacing the texture by a move or a duplicate keeps them on the set, with the new file. A type change that moves the texture to another slot takes a sharing set along when that slot is free for it. When a shared texture can't be followed, or is renamed or deleted on disk, a message names the sets left with an empty slot. <!-- D:JN2,JN3,TE2,TE3,TE4 --> **Share** keeps the finished DDS when the lending set changes its PGPatcher slot path, clears the slot or keeps the mesh's original texture. <!-- D:VQ1 -->
- **"Tessalith is still planning. Try again in a moment."** An edit that could change a shared slot waits for the plan, so the share can't follow the wrong file. **Share** and **Replace** always wait; moves, **Fill from names…**, **Remove member** and **Delete set** wait when the project has a shared slot. After a failed plan you can still remove a dead share or one no other set uses. If another set shares that slot through yours, **Clear** and **From this set** wait for a successful plan when the project settings or input list changed or Tessalith couldn't check them. <!-- D:NS15,PB9,TJ4 -->
- Drag a shared chip onto another card to share the same file there. A linked slot needs **Unlink** first, a cleared one **Use this file** or **Unlink**. Dropping the chip on its source or a card with the same share changes nothing. Tessalith refuses a share that would remove an automatic set's last texture of its own. Another occupied slot asks Replace. <!-- D:JW4 -->

**Duplicate the source for this set** makes the same kind of map as its source, also when you set the type by hand. <!-- D:RU1 --> It never takes a name that your project files already say something about. <!-- D:RU2 --> Its Undo deletes the copy and the settings Tessalith recorded for it. <!-- D:RH3 --> A copy that changed, or that another program has open, is kept, and Undo stops with a message. <!-- D:JW6 -->

A helper is never duplicated. For a raw helper, the question offers **Move it here** and **Share (use this file here too, no copy)**. For other helpers, Share reads **Share (borrow its finished output)**. <!-- D:JW5 --> A shared AO, roughness or opacity map is packed or filled from like the set's own, and a setting on the helper (what it fills, read from, invert) applies everywhere it is used. Dragging a raw helper from **No set** asks the same; it then feeds only the sets that share it. Sharing a raw helper needs a set with at least one texture of its own. The shared rows and **Stop sharing** are on [Set editor](GUI-Set-Editor.md#shared-helpers). <!-- D:HH5 -->

- **Fill from names…** finds files in the set's folder named like its diffuse plus a suffix the engine knows (`_n`, `_p`, `_rmaos`, exporter tails like `_normal`). A dialog lists each with the slot it fills, all ticked; **Fill** moves the ticked ones in as one undo step. If the files changed while the dialog was open, it shows the new list first: check the unticked rows and click **Fill** again. <!-- D:PB9 -->

### Sharing specular alpha

On Community Shaders, a regular set reads specular from its normal’s alpha. When your edit first makes a regular set share a PBR, PBR Grass, PBR Landscape or Advanced Skin set’s normal through the Normal slot, Tessalith can write `alpha.policy = "data"` in the same Undo step. <!-- D:JS7 -->

- The current plan and your edit must identify the owner, borrowers and their shaders. If two set IDs differ only in case, the first entry supplies the share. Replacing the borrower’s own normal changes its membership, so that Share leaves alpha alone.
- The file must be a tangent-space normal in the plan, with varying alpha or analysis still to come. A model-space normal (`msn`) in the same slot keeps its own alpha settings. Pinning the Normal slot on the set whose file is read protects it and any second normal in that set; a pin on a set between them doesn't. <!-- D:NS15,PB9 --> Its other conditions are those of [Keep alpha](GUI-Problems.md#keep-alpha).
- Both project files must be writable. Tessalith uses the exact full filename, a single case-insensitive full-name match, or a new full name when no table matches. An extensionless match alone, ambiguous full names or a key that also matches another input prevent the write.

Clearing the last regular share can take back the automatic **Data**; if the owner’s slot is pinned or the entry also controls another input, Tessalith keeps the value and its ownership record. Choosing **Data** yourself claims only the entry you edited. When the plan finds shared specular that would be lost, check [Keep alpha in Problems](GUI-Problems.md#keep-alpha).

## Reordering and deleting sets

Drag the **≡** handle, or use **Move up** and **Move down**. They are off while a Sets filter is on, because a hidden set would shift the numbers. **Move to…** stays on and takes a position or a name; it opens on the set's own place, and Enter waits until you type or press an arrow key. <!-- D:RH4 --> While you drag, the mouse wheel scrolls the list. <!-- D:JL6 -->

**Delete set** works on every set and asks nothing: it is one undo step, and the toast (`Deleted set {name} (3 textures now in no set)`) has an **Undo** button and goes when the step is undone. The textures go to *no set*, and the automatic set stays gone after a new plan or a reopen. A set with no files left just goes. A texture other sets share goes to the first of them in the column that can take it, as its own, and the others share it from there; the toast says where it went. A set is passed over when its slot is locked, it already has a file there, or it has no files and you didn't create it. If none can take it, it goes to *no set* (a packed map leaves with its raw maps), and the toast names the sets left with an empty slot. <!-- D:HF1,JN4,JN5,RJ10 -->

## Textures in no set

**Remove member** puts a texture in no set, however it got into the set, even the only one in it. A texture other sets share goes to the first of them that can take it instead, as Delete set does, unless the set still has another file in that slot. A packed map is greyed there: it follows its raw maps, so remove those. <!-- D:HF1,JN5,RJ12 -->

- A no-set texture is on no card and Tessalith writes nothing for it. Use it for a stray `_f`, `_ao` or `_mask` file.
- It stays in the Textures column, and its row reads **No set** where a type would be. Its warnings and questions count for nothing: no Problems row, Review row or status-bar number, and Export doesn't stop to ask.
- A no-set file can't clash with a same-named file in a set ([`IN-DUPLICATE`](Diagnostic-Codes.md)): it writes nothing.
- To put it back, drag it onto a card, or onto the empty space to start a new set. Right-click it in the Textures column for **Back to its automatic set**, the only way to bring back a big automatic set once Undo has gone.
- A deleted file's entry clears itself, and Messages says so.

The list is `no_set` under `[project]` in `sdc-project.toml`. An older `remove` line there is a one-file set that exports.

## Where set edits are saved

Set edits go to `sdc-project.toml`, beside `sdc.toml`: the set order, created sets, moves, borrows, helper shares, shader choices, output names, slot pins and the PGPatcher settings. If it can't be parsed, or a list in it is written in another form, the sets and the JSON go read-only ([what to do](Troubleshooting.md#the-gui-is-read-only)). Editing `sdc.toml` carries on. On the command line: [CLI reference](CLI-Reference.md#does-the-cli-use-my-gui-edits).

Each group is a `[[groups]]` table there with `name`, `sets` (set ids) and `excluded` (only while `true`). A group sits where its first set sits in the column, and a set with no card isn't shown or counted in it; being in a group never gives it a card.
