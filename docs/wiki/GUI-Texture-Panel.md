# Texture settings

For anyone with one texture selected who wants to change how it encodes, or to answer the question it is waiting on. Several textures selected: [Bulk editing](GUI-Bulk-and-Rename.md#editing-them-together). A set selected: [Set editor](GUI-Set-Editor.md).

## Reading the panel

The top shows the name, type, output format and size, the meshes that use it, and the problems. The other settings sit in groups: **Alpha**, **Mipmaps**, **Normal map**, **Size**, **Compression**, then **Cubemap** or **Channels** where they apply. A closed group sums up its rows (**Mipmaps** reads "Box, full chain"); open, it shows their values. A group shows **● changed** when you set a value in it, open or closed. With **Preview** off, selecting a texture with a problem opens the group that holds it. **Go to** in Problems turns **Preview** off and opens the group at the setting. <!-- D:RA9 --> Open groups are remembered for every texture and project. <!-- D:JI3,LQ -->

Each value says where it came from ("from sdc.toml", "suggested"). A line under **Format** (and a normal map's **Green direction**) gives the output format, size, mip count and VRAM; a greyed option gives its reason on hover.

![The settings of a fern texture.](../img/gui/GUI-Texture-Panel/texture-panel.png)

## Changing a setting

Every row writes keys of the texture's `[files]` entry; their values are in [Project config](Project-Config-Fields.md#fields). Hover a row's label or its **?** for what it does, also while it is greyed out.

| Row | Key |
|---|---|
| Texture type | `subtype` |
| Helper (images only) | `helper.role`: [Texture packing](Texture-Packing.md#helper-settings) |
| Alpha, Threshold, Comparison | `alpha.policy`, `alpha.threshold`, `alpha.compare` |
| Enable parallax (complex `_m` only) | `alpha.parallax`: ticked keeps the `_m` alpha as parallax height, unticked writes alpha 0 |
| Keep hidden colour | Only for `cutout`, `blend` and `cutout_blend`, except on cubemaps. Tick [`alpha.keep_hidden_color`](Project-Config-Fields.md#alpha) if another mesh or shape uses the area without transparency. Pale or dark edges can show at a distance. With 1-bit BC1 the row explains why the setting has no effect. <!-- D:XB2 --> |
| Coverage, 1-bit alpha | `mips.coverage`, `encoder.bc1_alpha` |
| Variance bake, Bake limit (`_rmaos`, `_rfaos`, `_cnr`, complex `_m`) | `mips.variance_bake`, `mips.bake_clamp`: [Turning the bake on or off](Texture-Packing.md#turning-it-on-or-off) |
| Normal base level | `mips.normal_base` |
| Baked in (`msn` only) | `channels.msn_source`: [Texture types](Texture-Types.md#model-space-normals-msn) |
| Mipmaps: Levels, Filter, Edge | `mips.levels`, `mips.filter`, `mips.edge` |
| Size: Resize, Relative to, Size floor | `resize`, `resize_relative_to`, `resize_floor`: [below](#resize-and-size-floor) |
| Format | `format` |
| Green direction (normal maps, not `msn`) | `channels.green_convention`: **DirectX**, or **OpenGL (flip green)** for a map made for OpenGL. A pick wins over the convention of a preset or rule. The row is off where one sets `channels.flip_green`, which decides by itself. "Looks OpenGL (curl test)" under it is a [check](Texture-Types.md#artist-checks) that never flips by itself. <!-- D:RJ18 --> |
| Input content, DDS tag (under Compression) | `color.content`, `color.tag` |
| Effort | The search setting of the texture's format: [below](#effort) |
| **Compression** / **Archive size** | Per-texture [`encoder.rdo`](Project-Config-Fields.md#encoder) override. If the level has no effect, the row shows why. <!-- D:LP8 --> |
| BC7 or BC1/BC3 weighting | `encoder.perceptual`, `encoder.bc7_weights`, `encoder.bc1_weights` |
| Channel guard (BC7) | `encoder.channel_guard.r`, `.g`, `.b` and `alpha.exact_opaque`: [below](#channel-guard) |
| DDS header | `header` |

- **Normal base level**: **Keep as authored** carries deliberately short normals into the smaller mips of an XYZ base or coat normal; other normal types: [Normal length by output](Project-Config-Fields.md#normal-length-by-output).
- On a texture with **Variance bake**, the closed **Normal map** group reads "Variance bake on, Bake limit 0.25" or "Variance bake off". You can still edit **Bake limit** while the bake is off. <!-- D:PU7 -->
- The **Texture type** picker is also what Problems' **Set type…** opens. Hover a type for the file ending that gives it. **Search types** matches name, description and id. Every type, with the name the window shows: [Texture types](Texture-Types.md#types-what-each-file-becomes). On a packed output (`_rmaos` and the like) the row is off: what is packed decides the type. <!-- D:LM1,PU11 -->
- An emissive's reason for BC6H or BC7 sRGB shows under Compression (`FMT-HDR-SOURCE`).
- On a colour map, **Format** greys BC6H when the source can't take it ([the rule](Texture-Types.md#when-to-use-bc6h-for-colour)); the hover gives the source's depth or alpha, or says Tessalith hasn't read the file yet (`FMT-BC6H-SOURCE`). <!-- D:NC5 --> On a landscape diffuse with an alpha channel, BC1 is greyed or left out until you set Alpha to Remove, or to Data with an alpha that is all white. <!-- D:NR5 -->

A BC3 texture whose alpha you remove shows **BC1 (from BC3)**: the picker keeps BC3, **Blend** uses it again, and the 1-bit alpha control is hidden meanwhile. <!-- D:NH6 -->

### Which formats are listed

**Format** here and on the [set editor's rows](GUI-Set-Editor.md#slot-rows) lists what the texture's type takes ([formats and mips](Texture-Types.md#formats-and-mips)), less what doesn't fit this texture. The format it has now always stays listed. The open list shows each format's bits per pixel on the right, lowest first. <!-- D:NZ7,PA3 -->

- **BC1, BC3 or both.** BC1 alone with Alpha on Remove, where BC3 is stored as BC1 anyway, and for an empty *Data* alpha, where BC3 is twice the size for nothing. BC3 alone when *Data* alpha is kept, since BC1 can't hold it. Both for Cutout and Blend, for a file Tessalith hasn't read yet under Remove, and where a landscape diffuse greys BC1. An alpha filled by a swizzle or a helper counts as kept. <!-- D:PA1 -->
- **No BC4, BC5, R8, L16 or RG8 on a colour map.** They keep one or two of its channels. <!-- D:PA5 -->
- **RGB8 or RGBA8, whichever fits.** RGB8 when the alpha is dropped or empty: the same picture in three quarters of the size. RGBA8 when it is kept, or the file is tagged sRGB or has a DX10 header, which RGB8 can't store. <!-- D:NZ2 -->
- **BC5 and RG8 on a *Normal map*.** Listed in a PBR or Advanced Skin set; picking one also changes the type to *PBR normal*, in the same undo step. Not listed while the normal keeps an alpha that varies or is filled (neither stores it), while its **Normal base level** as a *PBR normal* is Keep, while a set whose shader reads Z directly shares it, or while its `[files]` entry also covers another texture (that one would change type too). Greyed until a plan has finished. Both need [Community Shaders 2.1.0 or newer](Texture-Types.md#formats-and-mips). <!-- D:NZ1 -->

Bulk edits and Presets list every format the type takes, and never change the type.

### BC7 weighting against BC3

*BC7 weighting* (BC7) weighs alpha against colour; *BC1/BC3 weighting* has **Channel weighted** instead of alpha weights, for packed maps of three or more channels (`_rmaos`, `_rfaos`, complex `_m`, generic data; greyed on any other texture; [trade-off](Project-Config-Fields.md#encoder)). Switching away from BC1/BC3 clears the texture's own `encoder.bc1_weights` (Channel weighted or a Linear override), so an inherited Channel weighted comes back on a return to BC1/BC3; turning on 1-bit alpha keeps **Channel weighted** shown, with a Note that it is ignored. <!-- D:NF4 -->

| Option | Use | Writes |
|---|---|---|
| **Linear** (default) | Every channel weighs the same. The exception is a `pbr_normal`, `coat_normal` or `normal` with its alpha removed, at Fast, Default or Max, on either target: BC7 weighs each block's RGB by its [normal directions](../research/bc7e-tuning.md#direction-aware-weights-for-normal-maps-a1-2026-12-06-note-nl), whatever you pick here. Files under `textures/terrain/`, a `normal` under `textures/landscape/` and outputs where [Archive size](Project-Config-Fields.md#encoder) takes effect keep stock BC7. <!-- D:NL1,NL2,NR3b,NR12 --> | Clears `encoder.perceptual` and `encoder.bc7_weights`. Over an inherited value, or another weighting of the texture's own, it writes `perceptual = false` and `bc7_weights = "linear"`, which stay until you click **↺**. <!-- D:PB6 --> |
| **Perceptual** | bc7e's own weights. Greyed on anything but colour without data alpha. | `perceptual = true` |
| **Alpha ×2**, **×4**, **×8**, **×16**, **×32**, **×64** | Alpha error counts 2, 4, 8, 16, 32 or 64 times. On those normal-map routes the RGB weights still follow the block's directions, and this sets the alpha weight. | `bc7_weights` |

I'd reach for ×8 as the alternative to BC3 on delicate alpha, because it keeps more RGB than BC3 does. ×16 suits a `_n` with specular in its alpha. ×32 and ×64 trade more colour for a little more alpha: on colour with smooth alpha they gain +0.45 and +0.75 dB of alpha over ×16, for 0.45 and 0.8 dB of RGB ([measurements](../research/bc7e-tuning.md#x16-on-colour-and-the-alpha-weights-again-2026-11-24-note-lr)).

### Channel guard

*Channel guard* keeps a flat 0 or 255 exact in BC7 where the encoder can: four ticks, **R**, **G**, **B** and **A**, in the **Compression** group, BC7 only. Tick the one channel your map needs exact, such as G on an `_rmaos`. <!-- D:LR8 -->

- **A** is `alpha.exact_opaque`, also written `encoder.channel_guard.a`. What each tick keeps, and which wins: [Project config](Project-Config-Fields.md#encoder).
- A complex `_m` and a BC7 env mask keep **A** on, greyed (`ALPHA-EXACT-OFF-M`), because PGPatcher and ENB read their alpha.

### Effort

**Effort** sets how long the encoder searches. Each format's encoder reads its own key, so the row writes the key of the texture's format: <!-- D:JI4 -->

| Texture's format | The row offers, and writes |
|---|---|
| BC7, BC6H | **Fast**, **Default** or **Max**, as `encoder.effort`. A loaded **Ultra fast** setting appears in the closed row. |
| BC1 | **Fast** or **Default**, as `encoder.bc1_search`. |
| BC3 | **Fast** sets both searches to `fast`. **Default** sets both to `default`. **Max** sets radius to `max` and BC1 search to `default`. |
| BC4, BC5 | **Fast**, **Default** or **Max** set the [endpoint search](Project-Config-Fields.md#encoder). |
| Any other | Nothing: the row is greyed with "this format has no search setting". |

The texture, bulk and preset panels use the same choices. For the searches and their costs, see [Encoder settings](Project-Config-Fields.md#encoder). <!-- D:NK5,JI4 -->

A BC3 pair outside these choices reads **Custom: search fast, radius max**, with its own values. Pick a choice to set both.

### Resize and size floor

**Resize** is `resize` (None, Half, Quarter, Eighth), **Relative to** is `resize_relative_to` (the texture's own size or one of the set's slots) and **Size floor** is `resize_floor`: the longer side a halving never goes below. When the floor stops the first halving, the row says so with the numbers ("no effect: 128 px is under the 512 px size floor"), and in a bulk edit when that holds for every texture. <!-- D:RJ16 --> A resized texture shows a `DIM-RESIZED` note. Values: [Project config](Project-Config-Fields.md#fields).

## Deciding

A texture named by the conventions ([Texture types](Texture-Types.md)) decides itself: a High-confidence suggestion is written to the project ([what the GUI writes on its own](GUI-Problems.md#what-the-gui-writes-on-its-own)), and until then its type reads **(auto)**.

An **amber border** means the texture still needs an answer (a Medium or Low type suggestion, the meaning of its alpha, or a blocking warning), asked in an *Undecided* box in the centre column.

| Question | Controls |
|---|---|
| What kind of texture is this? | Likely-type buttons, a type dropdown and **Confirm** ([below](#picking-the-type)). |
| What does the alpha channel mean? | An **Alpha** row with its dropdown set to the proposal, which the rows below already follow, and **Confirm**. Pick another, or Confirm the proposal. <!-- D:FM35 --> |
| A blocking warning | **Acknowledge for this texture**, or **Drop the alpha anyway** when the format discards a varying alpha you confirmed: the export writes it without alpha. When a setting fixes it, **Go to {setting}** opens that row, and its group has a red dot. <!-- D:NS7 --> |
| A type the mode doesn't have | A type dropdown and **Confirm**. No **Acknowledge**: it couldn't lift this one. <!-- D:JF3 --> |

Each answer is a field value or an `allow` code on the file's `[files]` entry, and always wins over a suggestion. A field the target or the type fixes is greyed with the reason (a field lock, not a pin or a PGPatcher lock).

### Picking the type

The box asks **What kind of texture is this?** with up to three likely-type buttons, then the **Type for this texture** dropdown. The buttons come from, in order (a button's hover says why it is offered): <!-- D:LM9 -->

1. Tessalith's own suggestion for the file.
2. The type other files with the same name ending (the part after the last `_`) have in `sdc.toml`: "{file} has this type."
3. The pixels: "The pixels look like a normal map." or "The pixels are grey."

A button shows only a type the mode offers for this texture. A button, like the dropdown and **Confirm**, sets the type and opens the next undecided texture the Textures column shows below this one. <!-- D:LM10 --> Several selected textures are asked once: [Bulk editing](GUI-Bulk-and-Rename.md#editing-them-together).

### When a choice makes a new set

When a type you choose makes its own set for a lone file, the status line reads "New set {id}: see Messages." and **Messages** gets one line once the plan settles. Its **Show** selects the first new set's card, clearing a Sets filter that hides it and unfolding its group. <!-- D:LM6 -->

### Alpha from the meshes

After a [mod scan](Mod-Scanning.md), a colour map with varying alpha takes its alpha meaning from the meshes that use it, without asking:

| Meshes using the texture | Result |
|---|---|
| Any mesh with alpha blending | Blend |
| Alpha testing | Cutout, at the strictest mesh threshold |
| Both | Cutout + Blend |
| No mesh with alpha | Remove |

The Alpha row then reads *from the meshes that use this texture*; your own choice still wins.

## Used by meshes

After a [scan](Mod-Scanning.md), **Used by {n} meshes** (**Used by 1 mesh**), under the heading above **Texture type** and closed until you open it, counts the scan database's NIF copies that use the texture, so the number matches what a click can open. <!-- D:LM13 -->

- **A row** is one NIF in one mod: its path (whole on hover), then one line per copy, such as "{mod} · MO2 priority {p}" or "{mod} · BSA load rank {p}". A copy another mod's overrides reads "(overridden by {mod})", plus "at {root}" when the winner's mod has the same name in another root. <!-- D:LM13 -->
- **An amber "decided the alpha" tag** marks a copy whose alpha settings decided this texture's alpha ([Alpha from the meshes](#alpha-from-the-meshes)), judged over every copy, listed or not. <!-- D:LM13 -->
- **A shape link** per shape using the texture ("Shape {block}" when unnamed) opens that copy in Meshes with the shape selected. <!-- D:LM14 -->
- **Show all in Meshes** opens the Meshes view filtered to the texture: [Mod scanning](Mod-Scanning.md).

The list shows 200 copies, then "and {m} more meshes, not listed"; the compact strip beside the preview has none. <!-- D:LM13 -->

A greyed link says why on hover: a scan is running or didn't finish, the list is still being read, or Meshes shows another scan database than the list's. <!-- D:LM13,LM14 -->

When a link opens nothing, the Meshes status line says why. After "The scan database could not be read" the list stays empty until the next scan.

[NIF edits](GUI-NIF-Edit.md) are saved as a draft as you go, so a link to another mesh closes the edit and opens the shape; an edit that can't be saved stays open and the link opens nothing. A link into the copy you are editing, or its PGPatcher pair, keeps the edit. <!-- D:LM14 -->

## DDS files in the folder

A DDS input is left as it is and not written. **Re-encode this file** writes `reencode = true` for it as one undo step, and **Stop re-encoding** takes it back. Which DDS files Tessalith reads, and why it skips the rest: [Texture types](Texture-Types.md#which-files-tessalith-reads).

## Where these settings come from

**Where these settings come from**, the panel's last group (closed until you open it), lists every field with its value and its source (a built-in default, a preset, a rule, `sdc.toml`, the image analysis), values that differ from the `sdc-base` preset in bold. **Show only what differs from sdc-base** hides the rest and stays ticked from texture to texture. It is read-only: change values in the rows. <!-- D:JI3,LQ --> How presets and rules stack: [Presets and targets](Presets-and-Targets.md).

## How edits are saved

Each edit becomes a `[files."<path>"]` entry in `sdc.toml`, keyed by the path relative to the folder (a packed output without its extension, like `landscape/rock01_rmaos`). The GUI writes only `target`, `preset`, `[export]`, `[files.*]` and `[inputs.*]`; comments, ordering, rules and other tables stay byte for byte ([Project config](Project-Config.md#files)).

Unsaved edits put a dot in the window title until **Save** (**Ctrl+S**); Export saves first. If a project file changed on disk while you have unsaved edits in it, saving asks for **Reload from disk** or **Overwrite with my changes**. If the unsaved edits include a rename that both `sdc.toml` and `sdc-project.toml` are part of, it asks about the two together: **Reload both files** or **Overwrite both files**. <!-- D:PZ9,RP1 -->

**Encoding follows type.** A format or tag the texture's type doesn't allow is fixed on a type change and on an open, in a pinned slot too. Your format is reset so the type's default applies; if that default isn't allowed either (a preset or rule gives it), the best format the type allows is set, usually BC7. An Info row in Problems says which, with **Undo this change** when your edit caused it. A project that needed it opens unsaved, so **Save** writes the fix. Ctrl+Z takes such a fix back, and it stays undone until you change the texture's type, format or DDS tag, or open the project again. <!-- D:NS12 -->

**Grey maps use BC4, R8 or L16.** This applies to every Grayscale type, including bulk edits and Copy settings. The Format row and slot menu offer L16 when the source has more than 8 bits per channel or L16 is already selected. A packed or swizzled output uses its deepest source. In a selection, at least one texture must meet that condition and have a type that allows L16. Presets always offer L16 for grey maps. An explicit `format = "l16"` works even on an 8-bit source. <!-- D:VW3 -->
