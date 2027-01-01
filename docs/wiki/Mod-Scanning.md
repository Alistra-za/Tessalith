# Meshes and mod scanning

This page is for modders who want Tessalith to read their Mod Organizer 2 load order (or one folder) so it can decide alpha, shaders and grass for you, and to see which meshes use a texture. A scan reads meshes (NIFs, loose or in BSAs) and, for an MO2 instance, the active plugins. It is read-only: it never changes your mods, your MO2 instance or your game folder. Run the scan in the window. `sdc export`, `sdc status` and `sdc uv` can read the saved scan ([CLI reference](CLI-Reference.md#does-the-cli-use-my-gui-edits)).

## What the scan decides for you

| Use | Where you see it |
|---|---|
| Alpha meaning of colour maps | The Alpha row reads "from the meshes that use this texture" ([how](GUI-Texture-Panel.md#alpha-from-the-meshes)). |
| Set shader | When no map in the set decides it (PBR, Advanced skin, complex grass, complex `_m`, `_p`), the shader most scanned meshes use for the diffuse picks the set's shader, with the exceptions in [How the shader is picked](Set-Shaders.md#how-the-shader-is-picked). |
| Complex grass | After a scan that included plugins, the diffuse of a grass (GRAS) record's mesh gets a `complex_grass` suggestion ([the shape tests](PBR-Landscape.md#complex-grass)). |
| Path pickers | The input name ▾ list and the match pickers in the PGPatcher JSON editor list the texture paths and mesh folders the scan found. |
| Rename warnings | Renaming an output that scanned meshes still use under its old name (as slot 0) is flagged amber. PBR sets under `cs` are not flagged. |
| 3D preview | *Auto* in the set preview shows the set on a scanned game mesh that uses its diffuse. |

Your own choices in `sdc.toml` win over scan evidence.

## Choosing what to scan

The scan source is behind the **MO2…** button in the header, in the Textures and Meshes views. **Scan** starts it, **Cancel** stops it. Until you choose an instance or a folder, the row reads **Scan: choose an instance first**. If no profile is selected or the selected profile is missing, it reads **Scan: choose a profile first**. While scanning, hover the disabled **Choose…** or **Scan a folder…** for the reason. <!-- D:LD9 -->

![The MO2… popup.](../img/gui/Mod-Scanning/mo2-popup.png)

### An MO2 instance

**Choose…** picks the instance. Tessalith reads `ModOrganizer.ini` and follows the profile's mod list, so the scan sees what the game sees:

- Enabled mods in priority order, with the game's `Data` folder lowest and `overwrite` highest. Disabled mods and separators are skipped.
- Active BSAs: every `Skyrim - *.bsa` in `Data`, then the archives the game INIs list, then the ones the active plugins load.
- Active plugins in load order.

For each file path it works out which copy wins in game. If you start `tessalith.exe` from inside MO2, it finds the instance through `portable.txt` next to `ModOrganizer.exe`, or MO2's current instance under `%LOCALAPPDATA%\ModOrganizer\`, or else `ModOrganizer.ini` next to `ModOrganizer.exe`, and asks whether to use it.

### A folder

**Scan a folder…** scans the meshes under one folder, for example a mod you are building. A folder scan has no plugin pass, so there are no **Plugin overrides** and no complex-grass auto-tag.

## Running a scan

The scan skips FaceGen and LOD meshes. Skyrim LE meshes are read but not drawn in the 3D preview; anything that isn't a Skyrim SE or LE NIF is counted and skipped. Cancelling during the plugin pass keeps the mesh results and notes that plugin results are incomplete. Only one scan runs at a time. After an update changes the database format you're asked to scan again.

## PGPatcher output

Tessalith finds PGPatcher's output folder by its marker files: `ParallaxGen_Diff.json`, `PGPatcher.esp` or `PG_<number>.esp`, `PGPatcher_UpdateCache.bin` and `meshes\_pgpatcher_dups`. It treats that output as a layer derived from your source mods and links each patched mesh to its source, so you can open the source instead. A banner says when PGPatcher is running (the scan pauses; **Retry** rescans) or when its output looks incomplete (re-run PGPatcher).

## The Meshes view

The **Meshes** tab shows what the scan found. **Scan details** on the scan row lists what the last scan found, with any notes (missing mod folders, archive notes, meshes that failed to read).

![The Meshes view with no mesh selected.](../img/gui/Mod-Scanning/meshes-view.png)

### Finding a mesh

The NIFs column names the scan behind the list, for example “Scan data last written 2026-11-10. From the scan of G:\Acherus.” The date is the last write to the scan database. The NIFs column lists every mesh path once, with the copy that wins in game. Hover a row's chips for the details. Long paths shorten in the middle. Hover a path to read it in full. <!-- D:LD7,LD9 -->

- **Search paths and mods** matches the path or mod name. Upper and lower case don't matter, `\` reads as `/` and a leading `meshes/` is ignored.
- **Any mod** picks one mod and lists all of its copies, including the ones that lose. PGPatcher's output mod isn't offered.
- **Show all in Meshes** under a texture's **Used by {n} meshes** list opens this view with a **Uses <texture> ✕** chip, so only the meshes that use that texture are listed ([Used by meshes](GUI-Texture-Panel.md#used-by-meshes)). **✕** shows them all again.
- When nothing matches, **Clear search and filters** brings the list back. A mod you picked stays picked.
- Filters never deselect: when the selected NIF is hidden by them, the count line says so.

### Mesh detail

Select a mesh to see its copy (**In game**, or **Source** for a PGPatcher-patched one), the **Plugin overrides** (every winning plugin record that uses it) and what overrides it. **Edit** opens it for editing ([Editing a NIF](GUI-NIF-Edit.md)); it is off when the file it would open could not be read. Hover it for the reason.

### Shape cards

**Shapes of <file>** replaces the list with one card per shape. While **Edit** is open the column stays on the shapes, because the cards are where you pick the shape to edit.

- **#N** is the shape's PGPatcher 3D index, the number plugins use for alternate textures. Textures count from 1, as in the set editor.
- A **Texture set** dropdown appears when a plugin record gives the shape alternate textures (or, on a Skin Tint shape, an armor addon gives it a skin texture). Pick one to see it on the shape in the 3D view; nothing is saved. The game matches alternate textures by the 3D index, so the card lists a TXST under that index whatever shape name the record stores, and **Plugin overrides** flags a swap whose index no shape has. <!-- D:GO2 --> <!-- D:GO4 -->
- A texture that belongs to the open folder has **Open in Textures**.

A Face Tint or Skin Tint shape also has an **Advanced Skin preview** card, for trying Community Shaders' extra skin textures in the 3D view (the textures themselves are on [Advanced skin](PBR-Landscape.md#advanced-skin)). <!-- D:GN1 --> Nothing here is saved: the picks reset when another mesh is shown and when **Edit** opens or closes. <!-- D:GN4 -->

On such a shape the 3D view takes Community Shaders' skin detail map, `Shaders\Skin\skin_detail_n.dds`, from your installed copy (the winning mod's, or the game's `Data`) unless the `.csskin.json` names its own. Without one it draws no detail. <!-- D:OT1 -->

### Hair and cloth in motion

To see how SMP hair or cloth swings before you start the game:

1. Select the mesh. Skyrim LE meshes and a mesh open in **Edit** have no physics.
2. Press **Physics** under the 3D view. It reads the files and holds the mesh still.
3. Pick the **Actor** whose skeleton wears it, which a mesh doesn't say. Changing it later reads everything again and holds still.
4. Press **Play**. Pick a **Motion** (the actor stands for a second first) and a **Wind**. <!-- D:QF5,QF6 -->

It needs a processor with AVX2 and FMA, as the physics plugin's own build does; without them the button is off. <!-- D:QF3 -->

It runs Faster HDT-SMP's own joints and collision. It takes the load order from your last scan and reads the files when you open **Physics**: the physics file that the mesh's root node names, and the actor's `skeleton_female.nif` and `.hkx` (or `skeleton.nif` and `.hkx`). **Change…** picks another file. <!-- D:QF2,QF5 -->

What it leaves out:

- A separate body and other worn meshes, so hair and cloth fall through them. A shape that the mesh itself brings collides when the physics file names it.
- Game animations: the five motions are its own.
- Changing or saving physics values.
- `defaultBBPs.xml` and pattern files inside a BSA: it reads loose patterns only. <!-- D:QF7 -->

When it can't go on, the panel says why in one line.

| Message | What to do |
|---|---|
| This mesh names no physics file. Choose one. | Press **Change…** beside **Physics file**. |
| … isn't found. Choose the file. | The preview couldn't find or open it in your load order, nor in the mesh's own mod or archive. Press **Change…**. |
| This physics hangs on no bone of the actor. / This mesh has none of the actor's bones. | Check the **Actor**, the skeleton and the physics file. |
| … is nowhere after N s: the physics blew up | The simulation gave a bone no valid position or rotation. Try the mesh's physics values in game before you trust them. |
| …: it is larger than…, nested more than…, makes more than… | The file or mesh is over a limit of the preview. <!-- D:QJ1 --> |
| … gets a value that is no number or too large | Fix that bone, joint or shape in the physics file. <!-- D:QJ2 --> |
| …: the node … has no size or no place | Fix that node, or one above it, in the file that the message names. For a skeleton you can also pick another one. |
| …: its nodes form a ring | The skeleton is broken: a node is its own ancestor. |
| …: the physics stopped: … | Open **Physics** again. If it comes back, report it with the whole line. |

Lines without an error are notes: what the file asks for that isn't done here, or what the plugin would skip too.

## Scan errors

| Message | Meaning |
|---|---|
| PGPatcher is running | A scan won't read the instance while PGPatcher or PGTools runs. |
| another scan is already running on this scan database | Another Tessalith window is scanning. |
| scan database version N, this build reads M: scan again in the Meshes view | Another version wrote the database. Scan again. |
| … has no ModOrganizer.ini | The folder isn't an MO2 instance. Choose the one that holds `ModOrganizer.ini`. |
| no MO2 instance: … | The profile has no `modlist.txt`, or `ModOrganizer.ini` could not be read. |
| …\plugins.txt: …, or another file and the reason | `plugins.txt`, `Skyrim.ccc`, a game INI or the profile's `settings.ini` is there but can't be read, for example while another program has it locked (`Skyrim.ini` is not needed when `SkyrimCustom.ini` sets both archive lists). The scan stops and keeps the last results, unless it had just rebuilt the scan database. Scan again once the file is free. |
| MO2 settings: gamePath missing / selected_profile missing | `ModOrganizer.ini` lacks a required setting. |
