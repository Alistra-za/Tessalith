# PGPatcher settings and the JSON

This page is for mod authors making a PBR mod that PGPatcher patches: how to set a PBR set's PGPatcher values in Tessalith and get a JSON out of it. What each key does in game is in [PGPatcher's Mod Authors page](https://github.com/hakasapl/PGPatcher/wiki/Mod-Authors); this page covers how Tessalith edits and writes them.

## Before you start

- The set needs the **PBR** shader and the project needs `cs` mode. The JSON is written in `cs` mode only.
- Open the set and go to the set editor's **Material** tab. Everything below lives there, in the [Match row](#matching) or in the [JSON editor](#the-json-editor), and they edit the same values: a change in one shows in the other at once, and undo is shared. Each on or off click is an undo step of its own. <!-- D:PB9 -->

![The PGPatcher settings of a set.](../img/gui/GUI-PGPatcher-JSON/pgp-material.png)

## What's on the Material tab

| Group | What you set |
|---|---|
| Material | Specular level ([F0 by material](PBR-Reference.md#setting-f0-on-a-true-pbr-set)), Roughness scale, and Displacement scale while Parallax is on. |
| Features | Emissive, Parallax, Subsurface, Hair, Multilayer (coat), Glint, Fuzz. |
| Coat | Coat colour, specular level, roughness, strength, diffuse, normal, parallax and inner UV scale. Shown while Multilayer is on. |
| Subsurface | **Type** (Standard or Foliage), then colour and opacity. Shown while Subsurface is on. <!-- D:TA3 --> |
| Emissive, Glint, Fuzz settings | Their own values. Shown while the feature is on. |
| NiAlphaProperty | The `alphaprop_*` keys ([below](#nialphaproperty)). |
| CS PBR records | Community Shaders' records ([PBR Landscape](PBR-Landscape.md#cs-pbr-records)). |
| Advanced TruePBR settings | Mesh path contains, [Rename](#rename), UV, vertex colours and depth, texture locks. Path contains shows only on a set that already has one: PGPatcher deprecates it, and `match1` to `match8` name a set's textures exactly. <!-- D:IZ2 --> |

A feature's state shows once. Coat, Subsurface, Emissive, Glint and Fuzz have no on or off word of their own in their header: the **Features** tick says it. Subsurface also shows its type, like "Standard", in its header while the group is closed. A feature that is on but blocked gives the reason in amber, like "on, blocked by hair". <!-- D:JR6 --> Hover a plain-named key ("SSS width") to see its JSON key.

## Your textures turn features on

You rarely tick features by hand. Tessalith reads the set's files:

| File in the set | Turns on |
|---|---|
| `_cnr` | Multilayer and Coat normal |
| `_f` | Fuzz |
| `_p` | Parallax |
| `_g` | Emissive |
| `_s` | Subsurface: Foliage for Tree Anim meshes (or, with no scan, under `textures\trees\`, `landscape\trees\` or a `plants` folder), Coat diffuse while Multilayer is on, Standard otherwise |

These read "(auto)", with the reason on hover, and go into the JSON. Untick one to store an explicit off, which wins over the file; ↺ removes your choice again. Remove the texture and its auto value goes with it.

On a set that writes a JSON entry, a link to a local map counts as the kind of its destination row (Coat or Fuzz on slot 7). With **Path**, enter the map’s planned DDS path from `textures\` down. You can leave off the leading `textures\`. Letter case for A to Z makes no difference. For example, `pbr\arch\wall_n.dds` matches `textures\pbr\arch\wall_n.dds`. A mod folder before `textures` makes it a different path. If two sets write that game path, the first in the Sets column supplies the file. An external path can fill the JSON slot without turning a feature on. Your explicit off wins. On PBR grass only Subsurface can turn on automatically. <!-- D:JR8,JR14 --> Clearing a slot removes its file’s automatic setting. A value such as emissive scale stays in the project and goes back into the JSON when the feature is active again. <!-- D:JR9 -->

## Features that can't go together

These are greyed out, with the reason on hover. A switch that's already on stays clickable so you can turn it off.

- Hair excludes multilayer, glint, fuzz, emissive, parallax and subsurface.
- Multilayer excludes subsurface.
- Multilayer, glint and fuzz exclude each other. (Coat normal needs Multilayer, so it can't go with fuzz either.)

A feature that's on without its texture blocks export, so add the texture or turn the feature off.

## Values you turned off are kept

Turn Coat, Subsurface, Emissive, Glint or Fuzz off and its values stay. While it has values to keep, the group stays, with "kept, not used" inside it, and you can still edit or reset them; with nothing kept it goes. They aren't written to the JSON until you turn the feature back on. Displacement scale works the same way with Parallax.

## Numbers and colours

- Numbers can't go below 0, and strengths, weights and opacities stay within 0–1. A value outside that is clamped, and the box tells you.
- Colour swatches take a `#RRGGBB` (the `#` is optional). Beside each TruePBR colour (unless it uses the mesh's) are three boxes, one per channel, from 0 to 10. <!-- D:AG133 --> Values above 1.0 are real: a fuzz colour of 1.25 is common, and opening the swatch won't clamp a stored 1.25.
- While Subsurface or Multilayer is on, a subsurface or coat colour, opacity, strength or roughness you haven't set is written as white or 1, and coat specular level as 0.04; the card shows it greyed. Left out, PGPatcher would take the mesh's specular colour, soft lighting and multilayer values, which the mesh stores for other jobs. <!-- D:NA5 -->
- While Emissive is on, an emissive colour or scale you haven't set is written as white (with alpha 1) and 1. PBR emissive works differently from vanilla, and many meshes store a black emissive colour because their vanilla shader can't use one. **Use the mesh's** beside either leaves that key out of the JSON so PGPatcher keeps the mesh's value; the row then reads "the mesh's own colour", and ↺ brings the default back. <!-- D:NA6 --> Ticking **Subsurface**, **Emissive** or **Multilayer**, or picking a Subsurface **Type**, also stores those defaults where the value is unset or zero; a coat roughness or coat specular level of 0 stays. <!-- D:NS13 --> A number with no default of its own that you haven't set reads "not set" and moves from its start value. <!-- D:NA2,NA4 --> A number added from **+ key** starts where it does something, not at 0: **Emissive scale**, **Subsurface opacity**, **Coat strength**, **Coat roughness**, **UV scale**, **Inner UV scale** and **Auto UV** at 1, **Coat specular level** at 0.04, **Smooth angle** at 75. <!-- D:NA1 -->
- ↺ resets one field. There's no whole-set reset. The defaults themselves are fixed ([why](#quick-qa)).

## Subsurface

Tick **Subsurface** under Features. It starts as Foliage for Tree Anim meshes (or, with no scan, under those trees and plants folders), else Standard, and **Type** in the group changes it: Standard writes `subsurface`, Foliage writes `subsurface_foliage`. Unticked, neither is written. <!-- D:TA2 --> Both types need an `_s`. Export asks first if you pick Foliage for meshes that aren't Tree Anim, or Standard for meshes that are (that check needs a scan).

## A PBR set with no PBR albedo

A set with PBR maps (a lone `_f`, an `_rmaos`) but no `pbr_albedo` diffuse still gets a JSON entry under Community Shaders, as long as it has a filled slot (a set of only released DDS files gets none). Use it when your mesh keeps a vanilla diffuse and only adds PBR maps. <!-- D:HL5 -->

- **The match key** comes from the first of these that exists: the mapping's base, the mapped record's slot 1, the set's diffuse (under its input name, when it has one), the set id's own path.
- **Slot 1 is written**, as the mapping's slot 1 or else `textures\<that path>.dds`, so the mesh keeps its texture: PGPatcher skips a shape whose slot 1 points at a `textures\pbr` copy that doesn't exist.
- **Its files go under `textures\pbr\`**, as for every PBR set. A mesh you edited by hand to name files outside that folder reads only those: to write there, give the set that path with *Whole path* ([Rename](#rename)). <!-- D:RL1 -->
- **Every filled slot names its output path.** An empty slot 2 or 6 takes the mapped path, or else `lock_normal` / `lock_rmaos` is written. A `slotN` or lock you set yourself wins.
- A vanilla diffuse isn't sRGB, so the mesh can look washed out; the set's info row in [Problems](GUI-Problems.md) says so. It works with PGPatcher 2.3.1 and Community Shaders (confirmed by the owner). <!-- D:HL7 -->
- On another target the set stays "PBR, no JSON", and its badge says "PBR set (no JSON on this target)".

## Matching

The entry applies when any of its matches fits. The **Match** row, under the set's name box while **Preview** is off, has a path box for each matched slot. The set's diffuse path is on by default and follows the set's name. <!-- D:PZ1 -->

- **+**, beside the name box, adds a match on any slot that has none. A row with no path matches nothing and isn't written. <!-- D:PZ2 -->
- **▾** lists the textures your scan found in that slot. A pick or a typed path here never renames the set. To name the set after the texture too, pick it in the [name box's list](GUI-Bulk-and-Rename.md#input-name-box).
- **×** stops matching on that slot.
- **IMPORTANT** A set that matches nothing is left out of the JSON. The line at the top of the editor says so, and Export asks first. If you want it left out, click **That's intended**: the set reads ready, and **Undo mark** takes it back. <!-- D:PZ7 -->

## Rename

**Rename** (Advanced TruePBR settings) takes a new file name or a whole path. A file name keeps the matched texture's folder under `textures\pbr\`. A path such as `armor\steel\plate` is relative to `Data` (`textures\` is added when it's missing), so the outputs land at `textures\armor\steel\plate.dds`, `plate_n.dds` and so on, wherever your source folder is. The path can't leave `Data` (`..`, a drive) or end in a map suffix. <!-- D:HJ5 -->

The entry keeps its matches and names each renamed file in a slot command (`slot1`, `slot2`, `slot6` …). A slot you set yourself wins, and a locked slot stays unnamed. <!-- D:HJ3 --> Tessalith never writes PGPatcher's `rename` or `match_diffuse`: next to a `match1`, PGPatcher's `rename` replaces the whole path, and `match_diffuse` is deprecated. <!-- D:IZ1 -->

If your matches point at different textures, you get a warning: PGPatcher looks up every slot without a slot command next to whichever match hits first. Point them at the same texture.

## NiAlphaProperty

These keys set the shape's alpha blending and testing in the NIF. A key that's off isn't written.

- **Override flags** writes `alphaprop_flags`. Build it with the checkboxes the way NifSkope does, or type the number. Turning it on starts at 4844: testing on, Greater, Src Alpha / Inv Src Alpha, blending off.
- **Alpha test threshold** writes `alphaprop_thresh` (0–255, starts at 128).
- **Create NiAlphaProperty if missing** adds one to shapes that have none. Without it, the flags and threshold only change shapes that already have one, and Export warns you.
- **Delete NiAlphaProperty** removes it and wins over the other alpha keys.
- **No sorter** does nothing in Skyrim SE: a RenderDoc capture showed the game draws blended shapes in their stored order either way. I keep the switch only so a stored value survives a round trip; Tessalith never sets it.

## Where the JSON goes

After a complete export, Tessalith writes `<export folder>\PBRNIFPatcher\<name>.json`. `<name>` is the **JSON name:** field in the JSON editor, which defaults to the folder name.

- Only sets that exported fully go in. Advanced skin sets have no entry ([Advanced skin](PBR-Landscape.md#advanced-skin)).
- On a partial or excluding run ([Exporting part of the project](GUI-Review-and-Export.md#exporting-part-of-the-project)), a set the run left out keeps its entry while its DDS files are in the export folder. One whose files aren't there (never exported, or the folder was emptied) is left out, with a "not exported yet" note in the Files tab. <!-- D:HF12 -->
- **IMPORTANT** A JSON there that isn't the one Tessalith wrote, edited by you or by another tool, is never overwritten unless you tick it in the [Not written](GUI-Review-and-Export.md#not-written) list. An identical file is left as it is.

## The JSON editor

Open it from **Tools ▾** → **PGPatcher JSON editor…**, from the button beside the Material tab, or from the command palette. The editor shows the whole JSON in one tab. Only set entries that will be written get a row and a **Show** button. Click **Show** to open that set in the main window. Your delete sections follow the set entries. **Pop out** gives it its own window.

![The JSON editor.](../img/gui/GUI-PGPatcher-JSON/json-editor.png)

Each entry has the same controls as the Material tab; **+ key** adds any schema key, and keys Tessalith doesn't know show in amber and are kept as you wrote them.

### Deleting vanilla shapes

**+ Add a delete section** makes PGPatcher delete the shapes it matches, for example a vanilla glow shape your PBR base shape replaces. Delete sections belong to no set, are saved in `sdc-project.toml` and are written with `delete: true` after the set entries.

If a delete section would hit one of your own sets, that set is struck through and outlined amber, and its set editor warns you too.

## Quick Q/A

**Why is my set missing from the JSON?** It matches nothing, it didn't export fully, it's an Advanced skin set, or the project isn't in `cs` mode.

**Why does my coat value do nothing?** Multilayer is off. The value is kept ("kept, not used") and goes into the JSON when you turn Multilayer back on.

**Can I change PGPatcher's defaults?** No. Every JSON Tessalith writes starts with the same `default` block:

```json
"default": {
  "emissive": false,
  "parallax": false,
  "displacement_scale": 1.0,
  "specular_level": 0.04,
  "roughness_scale": 1.0,
  "subsurface": false
}
```

Most mod authors never touch the `default` block, so I fixed it. That buys three things:

- `emissive`, `parallax` and `subsurface` become plain switches. An entry writes `true` when the feature is on and leaves the key out otherwise.
- The common values are written once. A set that uses specular 0.04, roughness scale 1.0 or displacement scale 1.0 doesn't repeat them; an entry only lists what differs.
- The file is a little smaller and much easier to read: each entry shows only what makes that set different.

To use another value, set it on the set (**Material** tab) and that entry carries it.
