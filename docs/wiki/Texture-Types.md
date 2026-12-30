# Texture types and naming

For anyone naming source files: this page says what each file becomes (set, type, format, colour tag, alpha), how normal maps are read, and what the artist checks are telling you. Packing raw maps is on [Texture packing](Texture-Packing.md); shaders and the extra exports are on [Set shaders](Set-Shaders.md).

## Which files Tessalith reads

| Extension | How it is read |
|---|---|
| `.png`, `.tga`, `.tif`, `.tiff`, `.bmp`, `.jpg`, `.jpeg`, `.webp` | As stored, except that the orientation tag of a TIFF or JPEG is applied (a normal map's vectors do not turn with its pixels). A TIFF alpha marked associated (premultiplied) is turned into straight alpha. |
| `.exr`, `.hdr` | Float. A TruePBR emissive becomes BC6H on its own only from a float source whose RGB peaks above 1.0 (an explicit format or `cs-max` can pick BC6H for other sources); `hdr_sky` is BC6H whatever the source. An `.exr` alpha is read as premultiplied. For straight alpha set `alpha.exr_straight = true` (GUI: the Problems row's **Straight alpha**, or the tick box in the texture's Alpha group). With straight alpha an emissive becomes BC6H on its own only when its stored colour goes above 1.0, and `LOSS-CLAMP-HDR` reports the stored range when any type but a cubemap goes to a non-HDR format. <!-- D:NC16 --> |
| `.psd`, `.psb` | The merged image only, never layers. RGB or Grayscale, 8, 16 or 32 bits. Save with Maximize Compatibility on, or the file is refused. Colour Photoshop matted against white is un-matted. |
| `.kra`, `.ora` | Refused with `IN-DECODE`: export the image as PNG. |
| `.dds` | Skipped (`IN-DDS-SKIPPED`). Set `reencode = true` on the file to convert it anyway, at a quality cost (`LOSS-REENCODE`). |

Other extensions in a folder (`.xcf`, `.pdn`) are ignored: export to PNG or TGA first. Images over 16384 px on a side fail with `DIM-TOO-LARGE`. Any smaller size is accepted; [Format and size](Project-Config-Fields.md#format-and-size) says what size gets written.

## How files form a set

Files in the same output folder with the same base name (the file name minus its suffix) form a set:

```text
textures\armor\iron\
  iron.png          set "iron", colour map (no suffix)
  iron_n.png        set "iron", suffix _n
  iron_m.png        set "iron", suffix _m
  iron_trim.png     set "iron_trim", colour map (_trim is not a suffix)
  iron_trim_n.png   set "iron_trim", suffix _n
```

A file **waits for a type** instead of becoming a colour map when all three hold: no `[files]` entry or rule gives it a type, its name has an underscore but no known suffix (aliases count), and it is alone in its set. `rock_bump.png` alone waits, because nothing says whether it is a bump map or a colour map. `iron.png` has no underscore, so it stays a colour map, and `iron_ore.png` stays one while `iron_ore_n.png` sits beside it.

Never waiting: files under `textures\cubemaps`, `landscape`, `sky` and `interface`, a kept `.dds`, and (in the GUI) a file that a scanned mesh or a GRAS model uses as its diffuse, because the mesh says what it is. A set's shader doesn't give the type. <!-- D:GY1 -->

To give the type, set `subtype` in the file's `[files]` entry, keyed by the path under the input folder, or pick it in the GUI:

```toml
[files."textures/x/rock_bump.png"]
subtype = "diffuse"
```

- **GUI:** a waiting file is Undecided, with a Problems row and a Review row, and no set card until you pick a type. High-confidence suggestions are applied for you; Medium and Low always need you.
- **Command line:** [CLI reference](CLI-Reference.md#why-you-usually-want---accept-suggestions-high).

## Suffixes

Matched case-insensitively, longest first, so `_msn` wins over `_n` and `_envmask` over `_m`.

| Suffix | Suggested type | Confidence |
|---|---|---|
| none, or `_d` | `diffuse`; `pbr_albedo` in a PBR set; `skin_albedo` in an Advanced skin set; `landscape_diffuse` when a folder in the path is named `landscape`; `ui_sky` under `interface` or `sky` folders; `hdr_sky` for a float source under `sky` | High (`hdr_sky` Medium) |
| `_n` | `normal`, `pbr_normal` in a PBR set (a PBR Landscape set too), or `landscape_normal` under a `landscape` folder. See [Picking a shader for a normal](Set-Shaders.md#picking-a-shader-for-a-normal). | High |
| `_msn` | `msn` (model-space normal) | High |
| `_s` | `msn_specular` when the set has `_msn`; `pbr_subsurface` in a PBR set; otherwise `subsurface_tint` | High, High, Low |
| `_m`, `_em`, `_envmask` | `envmask`; `complex_material` when the alpha minimum is below 251 | High for both |
| `_g` | `glow`; `pbr_emissive` in a PBR set | High |
| `_p` | `height` (parallax) | High |
| `_rmaos` | `rmaos` | High |
| `_rfaos` | `skin_rfaos` (Advanced skin) | High |
| `_cnr`, `_crn` | `coat_normal` | High |
| `_f` | `pbr_fuzz` | High |
| `_flow` | `flow` (hair flow) | High |
| `_noise` | `projected_noise` (a landscape set decides it itself; elsewhere you confirm it) | Medium |
| `_b`, `_bl` | `backlight_tint` | High |
| `_sk` | `skin_sk` in an Advanced skin set; otherwise `backlight_tint` | High, Low |
| `_i` | `diffuse` (multilayer inner layer) | Medium |
| `_wet` | `skin_wet`, only in a `cs` Advanced skin set; elsewhere `_wet` is part of the base name | High |
| `_detail`, `_detailnorm`, `_detail_n` | `detail_normal` or `skin_detail`, by the set: see [Detail names](#detail-names) | High in a skin set; in a landscape set the shader decides |
| `_e`, or a file under `textures\cubemaps\` | `cubemap`; the face suffixes `_posx` to `_negz` (or `_px` to `_nz`) are cut off first | High |

- **A PBR set** (under `cs`) has a `pbr` folder in its path, or an `_rmaos`, `_rfaos`, `_cnr` or `_f` member, or a raw roughness, glossiness, metallic or AO map. A set whose own `_fuzz` or `_sheen` map is the only thing that gives it a shader is PBR too ([how the shader is picked](Set-Shaders.md#how-the-shader-is-picked)).
- **An Advanced skin set** has or builds an `_rfaos`. Setting the set's shader to Advanced Skin builds one (unless `packing.recipe` says otherwise or only a metallic map exists), and its diffuse is `skin_albedo` either way. A pinned Diffuse slot turns it off ([Advanced skin](PBR-Landscape.md#advanced-skin)). A set that opened as PBR works the same way: the `pbr_albedo` and `pbr_fuzz` types Tessalith recorded on its own switch when you pick Advanced Skin, and come back when you leave it; a type you picked yourself stays. <!-- D:JE1 -->
- **A `_fuzz` or `_sheen` map** in an Advanced skin set is the skin fuzz mask: greyscale, packed into the `_rfaos` G channel, not converted on its own. A plain `_f` is the mask too when the set has no `_fuzz` or `_sheen` map; beside one, the `_f` stays the PBR fuzz texture (`pbr_fuzz`). <!-- D:JQ2 -->
- **No `_fuzz`, `_sheen` or `_f` map makes a set Advanced skin by itself**, because PBR and skin texture sets both use the `_fuzz` name, so it says nothing about the shader. To make a set skin, pick **Advanced Skin** as its shader. A set with a `_fuzz` or `_sheen` map is also skin when it has an `_rfaos` file, a member typed a skin type, a written `packing.recipe = "rfaos"`, or a file whose `helper.role` is `"fuzz"`. <!-- D:JQ1,JQ2,JQ5,JQ25,JQ48 -->
- **A name that fits none of the above** is read as a colour map when the set has other files (`rock_nm.png` becomes a diffuse); alone, it [waits for a type](#how-files-form-a-set). Rename it, add an `[inputs]` alias, or set `subtype`.

### Exporter names

Names that texturing tools commonly export are understood too:

| Term | Read as | Written as |
|---|---|---|
| `_colormap`, `_basecolor`, `_base_color`, `_albedo`, `_diffuse`, `_color`, `_col` | Colour map | `<base>.dds` |
| `_normal`, `_nrm`, `_norm` | Normal map, green direction not stated | `<base>_n.dds` |
| `_normalgl` | Normal map, OpenGL green (flipped on output) | `<base>_n.dds` |
| `_normaldx` | Normal map, DirectX green | `<base>_n.dds` |
| `_emissive`, `_emission` | Emissive | `<base>_g.dds` |
| `_coat` | PBR coat colour (RGB) and strength (A) | `<base>_s.dds` |
| `_roughness`, `_rough` | Raw roughness | packed |
| `_metallic`, `_metalness`, `_metal` | Raw metallic | packed |
| `_ao`, `_ambientocclusion`, `_occlusion` | Raw AO | packed |
| `_orm` | AO in R, roughness in G, metallic in B ([how it packs](Texture-Packing.md#packing-loose-maps)) | packed |
| `_specular`, `_spec` | Raw specular | packed |
| `_glossiness`, `_gloss` | Raw glossiness | packed (inverted into roughness) |
| `_height`, `_displacement`, `_disp` | Raw height | packed |
| `_opacity` | Raw opacity | the colour texture's alpha ([helper](Texture-Packing.md#helper-textures)) |
| `_fuzz`, `_sheen` | Fuzz: the skin fuzz mask in an Advanced skin set, the PBR fuzz texture in a PBR set, unused under other shaders | packed in a skin set; `<base>_f.dds` in a PBR set <!-- D:JQ2,JQ3,JQ10 --> |
| `_curves`, `_curvature` | Raw curvature (0.5 is flat) | read only by [Also export](Set-Shaders.md#also-export-as-vanilla-and-cm) |
| `_cavity` | Raw cavity | read only by Also export |

Your own suffixes go in a preset's `suffix_aliases`: see [Suffix aliases](Presets-and-Targets.md#suffix-aliases).

<a id="sub-types-what-each-file-becomes"></a>
## Types: what each file becomes

One row per type: the first column is the id `sdc.toml` and the command line use, **In the window** is the name Tessalith's window shows ([the picker](GUI-Texture-Panel.md#changing-a-setting) adds a description to each). **vanilla** says whether the type exists under the Vanilla target; when it doesn't, the file is blocked with `CFG-UNAVAILABLE`, and the GUI's acknowledge button converts it as the fallback named there (on the command line: [CLI reference](CLI-Reference.md#acknowledging-blocking-codes)). With no fallback, change the type or the target.

| Type | In the window | Category | Default format | Tag (`cs`) | Default alpha | vanilla | Notes |
|---|---|---|---|---|---|---|---|
| `diffuse` | Diffuse | Color | BC7 | UNORM | remove | yes | The mesh decides the alpha. |
| `landscape_diffuse` | Landscape diffuse | Color | BC7 | UNORM | data | yes | Alpha is the snow/height mask. BC1 is accepted once its alpha is removed (or the source has none, or its alpha is 255 everywhere under `data`; the picker offers BC1 in these cases too), and with `encoder.bc1_alpha` off it writes four-colour blocks only; with the mask kept, a direct BC1 request is refused. A BC3 request with removed alpha stores BC1 too ([format settings](Project-Config-Fields.md#format-and-size)). <!-- D:NR5 --> |
| `pbr_albedo` | PBR albedo | Color | BC7 | sRGB | remove | `diffuse` | `cs` only. |
| `pbr_emissive` | PBR emissive | Color | BC6H for a float source above 1.0, else BC7 | n/a or sRGB | remove | `glow` | `cs` only. `FMT-HDR-SOURCE`. A 16-bit source can take BC6H by choice: [When to use BC6H for colour](#when-to-use-bc6h-for-colour). |
| `glow` | Glow | Color | BC7 | UNORM | remove | yes | |
| `pbr_subsurface` | PBR subsurface or coat colour | Color | BC7 | sRGB | data, guard A | no | `cs` only. Also the coat colour map. |
| `pbr_fuzz` | PBR fuzz | Color | BC7 | sRGB | data, guard A | no | `cs` only. |
| `subsurface_tint` | Subsurface tint | Color | BC7 | UNORM | remove | yes | |
| `backlight_tint` | Backlight tint | Color | BC7 | UNORM | remove | yes | |
| `ui_sky` | Interface or sky | Color | BC7 | UNORM | remove | yes | No mips. |
| `skin_albedo` | Skin albedo | Color | BC7 | UNORM | remove | no | Advanced skin. UNORM because the CS skin shader reads it that way. |
| `cubemap` | Cubemap | Color | BC7 (BC1 for `vanilla_metal` and `room`) | UNORM | remove | yes | See [Cubemaps](Cubemaps.md). BC1, BC3, BC7, RGBA8 or RGB8 only. |
| `normal` | Normal map | Normal | BC7 | UNORM | data | yes | Alpha often holds specular. See [Variance and gloss bake](Texture-Packing.md#variance-and-gloss-bake). |
| `hair_normal_flow` | Hair normal + flow | Normal | BC7 | UNORM | data | no | `cs` only. BC7 or RGBA8. Two vectors in one map. <!-- D:PQ1 --> [Pack a `_flow`](Texture-Packing.md#pack-a-hair-flow-into-its-normal) into it, or pick the type for an image that is already packed (Tessalith never suggests it). An EXR is read as stored. <!-- D:PP2 --> |
| `landscape_normal` | Landscape normal | Normal | BC7 | UNORM | data | yes | |
| `pbr_normal` | PBR normal | Normal | BC5 in an Advanced Skin set, and in a PBR set under `textures\pbr\`; else BC7 | UNORM | remove | `normal` | `cs` only. The default drops specular alpha silently. Any other Alpha choice keeps it (the default is then BC7 if it varies); with **Data** a chosen BC5 or RG8 is then blocked ([`LOSS-ALPHA-DATA`](Diagnostic-Codes.md)). For shared normals, see [Sharing specular alpha](GUI-Sets-Column.md#sharing-specular-alpha). <!-- D:JS8 --> |
| `detail_normal` | Detail normal | Normal | BC7 | UNORM | data | yes | A landscape set's detail normal ([Detail names](#detail-names)). |
| `msn` | Model-space normal | Normal | BC7 | UNORM | remove | yes | Pick the baker with [`channels.msn_source`](Project-Config-Fields.md#channels) (*Baked in* in the GUI). |
| `coat_normal` | PBR coat normal | Normal | BC7 | UNORM | data | no | `cs` only. Coat roughness in alpha. |
| `skin_wet` | Skin wet | Normal | BC7 | UNORM | data | no | A grey source isn't written (`SKIN-WET-GREY`). CS reads only some formats here: see `FMT-CS-SKIN-LOADER`. <!-- D:HB3,HB4 --> |
| `skin_detail` | Skin detail | Normal | BC5 when the source is opaque, else BC7 | UNORM | data | no | A tangent normal with a strength mask in alpha. BC5 is allowed on it. <!-- D:HB4 --> |
| `envmask` | Environment mask | Grayscale | BC4 | UNORM | remove, guard A | yes | `_m`. |
| `height` | Height (parallax) | Grayscale | BC4 | UNORM | remove | yes | `_p`. |
| `projected_noise` | Projected noise | Grayscale | BC4 | UNORM | remove | yes | `_noise`, for an XPMF profile. |
| `msn_specular` | Model-space specular | Grayscale | BC4 | UNORM | remove | yes | `_s` beside an `_msn`. |
| `skin_sk` | Skin subsurface mask | Grayscale | BC4 | UNORM | remove | no | Red channel only. |
| `gray` | Grey map | Grayscale | BC4 | UNORM | remove | yes | A plain grey map you pick on the file. BC4, R8 or L16 only. Reads red unless [`channels.grayscale_source`](Project-Config-Fields.md#channels) says otherwise. <!-- D:FM37 --> |
| `complex_material` | Complex material | MixedPacked | BC7 | UNORM | data, guard A | yes | Complex `_m`. |
| `rmaos` | PBR RMAOS | MixedPacked | BC7 | UNORM | data | no | `cs` only. |
| `skin_rfaos` | Skin RFAOS | MixedPacked | BC7 | UNORM | data | no | |
| `flow` | Hair flow | MixedPacked | BC5 | UNORM | remove | no | At 32 px or less CS ignores it (`DIM-FLOW-SMALL`). |
| `generic_two_channel` | Two-channel data | MixedPacked | BC5 | UNORM | remove | yes | |
| `generic_data` | Other data | MixedPacked | BC7 | UNORM | data | yes | Any data map Tessalith has no type for. |
| `complex_grass` | Complex grass | MixedPacked | BC7 only | UNORM only | cutout (when alpha varies) | yes | Own size. Both targets accept it; only CS and ENB read it. See [Complex grass](PBR-Landscape.md#complex-grass). |
| `hdr_sky` | HDR sky | Hdr | BC6H | n/a | | no | `cs` only. |

- **Default alpha is a start.** Analysis decides: no alpha channel resolves to `remove`; alpha is opaque when its minimum is 251 or more, or when fewer than 0.1 % of texels are below 251 and no connected group of them is larger than 16 texels (stray noise from a re-encode). <!-- D:FM34 --> A colour map whose alpha really varies is undecided unless scanned meshes answer.
- **Guard A** (`alpha.exact_opaque`, the **A** tick of [Channel guard](GUI-Texture-Panel.md#channel-guard)) keeps BC7 alpha at exactly 255 on fully opaque blocks and exactly 0 on blocks whose alpha is 0 throughout ([details](Project-Config-Fields.md#alpha)). PGPatcher and ENB read the alpha of `_m`, so it is on for those, and turning it off on a BC7 `_m` is blocked (`ALPHA-EXACT-OFF-M`). A complex `_m` whose alpha is 0 throughout is encoded with A whatever the setting. <!-- D:LR18 -->
- **HDR formats** (BC6H, RGBA16F) exist only under `cs`: see [When to use BC6H for colour](#when-to-use-bc6h-for-colour).

### sRGB or UNORM

Under `cs`, PBR colour maps (`pbr_albedo`, `pbr_emissive` as BC7, `pbr_subsurface`, `pbr_fuzz`) are tagged `_SRGB` (`TAG-UNORM-PBR` if not) and everything else is UNORM, `diffuse` and `skin_albedo` included (`TAG-SRGB-NONPBR`). Vanilla tags nothing `_SRGB` (`TAG-SRGB-VANILLA`), and neither does anything under a `lod` folder, because LOD shaders reject it (`TAG-SRGB-LOD`). A wrong tag makes the texture look too dark or washed out.

A BC6H or RGBA16F colour map has no tag (`n/a`), so what it stores decides how bright CS shows it. <!-- D:NC3 -->
- PBR colour stores linear values.
- Every other colour type, with the default `color.content = "srgb"`, stores sRGB-encoded values, as BC7 UNORM does.
- An explicit `color.content = "linear"` stores the raw values, as its BC7 form does.
- Mips are filtered in linear light in every case.

### When to use BC6H for colour

Set **Format** to BC6H (or `format = "bc6h_uf16"`) on a smooth 16-bit colour bake such as skin, cloth or clay, stored sRGB-encoded (non-PBR colour with the default `color.content = "srgb"`) and in range (no value above 1.0): it lands closer to the source than BC7 at the same file size. The `cs-max` preset picks BC6H on its own for 16-bit colour, with stricter alpha rules for `_s`, `_f` and landscape diffuse maps: see its row in [Presets and targets](Presets-and-Targets.md#built-in-presets). <!-- D:NC4 -->

**What it needs.** This is the one rule for the picker, `sdc.toml` and the command line. A colour type other than the cubemap takes BC6H when both of these hold:
- The target is Community Shaders (`cs`). Under Vanilla BC6H is refused with `CFG-UNAVAILABLE`, which acknowledging doesn't lift.
- The source is a float, or a non-float source of 16 bits per channel or more without varying alpha. Alpha counts as none when it is at or near 255 everywhere, or 255 apart from isolated specks ([the stray-noise rule](#types-what-each-file-becomes)). BC6H stores no alpha, so picking it by hand drops those specks; `cs-max` keeps `_s`, `_f` and landscape diffuse maps on BC7 then ([its row](Presets-and-Targets.md#built-in-presets)). <!-- D:NC2,NC14 -->

A source that fails the second test greys BC6H in the picker and blocks it with `FMT-BC6H-SOURCE`; `--allow FMT-BC6H-SOURCE` lets that file through. The cubemap refuses BC6H outright.

**When it helps.** Smooth bakes of non-PBR colour with encoded storage. On 15 16-bit skin bakes, BC6H at Default scores 63.4 dB RGB and 66.5 dB luma, where BC7 at Default scores 56.9 and 59.1: 6.4 dB and 7.4 dB closer to the source. These figures don't cover PBR colour or an explicit `color.content = "linear"`, which store other values.

**When it doesn't.**
- Detailed textures are close to a toss-up: on 100 blurred photos BC6H beat BC7 on 54, tied on 1 and lost on 45.
- 8-bit sources, normals and packed maps are not offered BC6H.

**How it was measured.** Per-image PSNR against the source on the sRGB 0 to 255 scale, using Default's stored-value search for BC6H and level 5 for BC7. [Encoder settings](Project-Config-Fields.md#encoder) <!-- D:NC10 -->

### BC7 per-type settings

Packed data and normal maps hold flat values that BC7 should keep, so `sdc-base` sets two encoder keys for them ([what each does](Project-Config-Fields.md#encoder)): <!-- D:LR8 -->
- `rmaos`, `skin_rfaos` and `complex_material` guard G, their metal or mask channel, and take `encoder.bc7_flat_tolerance = "data"`.
- Every [normal type](#normal-maps) takes `data` alone.
- Every other type sets neither, and other formats ignore both.

`pbr_subsurface` and `pbr_fuzz` turn on guard A instead: their alpha is a weight, so in BC7 a block whose alpha is 0 or 255 throughout keeps it exactly. <!-- D:NC7 -->

### How grey channels shrink

What a channel holds decides how the smaller mips average it, before any [variance or gloss bake](Texture-Packing.md#variance-and-gloss-bake) ([why](../research/pbr-channel-mips.md)):

| The channel holds | Where | Smaller mips |
|---|---|---|
| Roughness | `_rmaos` and `_rfaos` R, `_cnr` A when alpha is `data` | The square root of the average of roughness squared, so mixes stay rougher than a plain mean. <!-- D:PR7 --> |
| Glossiness | complex `_m` G (`linear` content) | Like roughness (1 − gloss), but the last mip is a plain average, weighted by any cutout or blend alpha: CS tells a complex `_m` by it. <!-- D:PS3 --> |
| Opacity | a colour texture's alpha | Set by the [alpha policy](#alpha). |
| Metallic, height, AO, specular, masks, weights, noise | every other grey channel | Plain average. |

## Normal maps

What each normal type stores. Formats and default alpha are in [the type table](#types-what-each-file-becomes). <!-- D:PR1 -->

| Family and RGB | Type | Alpha |
|---|---|---|
| Tangent-space: X, Y, Z | `normal`, `landscape_normal` | specular |
| | `pbr_normal` | nothing, or specular if you keep it |
| | `coat_normal` | coat roughness |
| | `skin_wet` | wetness mask |
| | `skin_detail` | detail strength |
| | `detail_normal` | data |
| [Model-space](#model-space-normals-msn): X, Z, Y | `msn` | nothing |
| Two vectors: normal X and Y, flow X | `hair_normal_flow` | flow Y |

### Green direction

Skyrim reads DirectX normals. A file named only `_normal`, `_nrm` or `_norm` doesn't say which way its green points, so Tessalith assumes DirectX, doesn't flip, and notes `IN-GREEN-UNSTATED`. <!-- D:AW1 --> A map from Substance or Blender is often OpenGL: name it `_normalgl`, or set `channels.green_convention = "opengl"` on the file (the GUI's [**Green direction**](GUI-Texture-Panel.md#changing-a-setting) row). A file named `_n` is taken as DirectX. The **Green direction** check flags a map that looks OpenGL: [Artist checks](#artist-checks).

### Formats and mips

Use L16 for Community Shaders terrain heightmaps that need 16-bit precision. For other grey maps, BC4 uses a quarter of the space per texel. <!-- D:VW2 -->

- **Use XYZ storage for a base normal.** Skyrim reads Z from blue. A format with one or two channels has no room for Z or alpha, so `FMT-BC5-NORMAL` blocks conversion until acknowledged. The Advanced Skin loader accepts BC5 for [`skin_detail`](#detail-names). Under `cs` a `pbr_normal` in an Advanced Skin set (CS PR 3404), and in a PBR set (PR 3385) when its file is under `textures\pbr\`, is BC5 by default; RG8 works too. This needs Community Shaders 2.1.0 or newer; an older one shows them almost black, so there set **Format** to BC7 for the type in the project or a preset. The default stays BC7 where the set, or one that borrows its normal, has a shader that reads Z directly, where an XPMF profile or a coat slot reads the normal, where a varying alpha is kept (any Alpha choice but **Remove**), and with Keep as the Normal base level. <!-- D:IP1,IR2,NZ1,SG1,SG2 -->
- **Normal mips default to unit length.** For deliberately short normals, see [Normal length by output](Project-Config-Fields.md#normal-length-by-output).
- **A `hair_normal_flow` averages its two halves separately**, each back to unit length, with box mips only. Where the flow has no direction, a mip holds 128, 255 in blue and alpha. <!-- D:PP3 -->

### Model-space normals (MSN)

An `_msn` stores each normal in the model's own frame instead of relative to the surface. Vanilla skin and eyes use it. It only fits the mesh and UVs it was baked for, and it handles deformation badly, so I'd pick a tangent-space `_n` for anything morphed (RaceMenu bodies and faces) and keep `_msn` for meshes that never deform.

- **Axis layout.** Skyrim reads R as X, G as Z and B as Y. A bake from another tool [needs a swap or an invert](#baking-an-msn-for-skyrim).
- **Naming.** `_msn` is typed `msn` and wins over `_n`. The Eye shader re-types an eye's `_n` to `msn`. It goes in texture-set slot 2 (normal).
- **The `_s` companion.** An `_s` in a set with `_msn` is `msn_specular`: BC4, red only, in slot 8. The game multiplies the highlight by it: a specular mask, not a gloss map. <!-- D:PR8 --> An `_msn` without an `_s` gives `SET-MISSING-COMPANION` (info), except under Eye.
- **The NIF flag.** The mesh needs the `Model_Space_Normals` flag (except for eye envmap), or the game reads the map as tangent space.
- **Encoding.** No green flip and no Z rebuild: Tessalith keeps the vectors as you baked them.

#### Baking an MSN for Skyrim

Tell Tessalith which baker made the map and it makes the change when it encodes. The **Baked in** row appears on an `_msn` file and is saved per file (key `channels.msn_source`, see [Project config](Project-Config-Fields.md#channels)). Unset means the map is already Skyrim MSN and is stored as it is, the list is non exhaustive, I do not have access to every baking program, these are the ones I've looked at. <!-- D:IA2 -->

| Source | Change to reach Skyrim MSN | **Baked in** |
|---|---|---|
| Blender object-space bake | Swap G and B | Blender object-space (swap G and B) |
| Marmoset default (right-handed) | Invert B | Marmoset right-handed or Substance (invert B) |
| Substance (DirectX and OpenGL give the same MSN) | Invert B | Marmoset right-handed or Substance (invert B) |
| Marmoset left-handed | Invert G and B | Marmoset left-handed (invert G and B) |
| Already Skyrim MSN | None | Skyrim MSN (no change) |

Tessalith doesn't detect the baker or warn about a wrong choice: a wrong guess would silently ruin the map, so it applies exactly what you pick.

### Detail names

The three detail spellings all mean the set's detail normal. What the file becomes depends on the set:

| Set | The detail file becomes |
|---|---|
| Landscape or PBR Landscape (a `landscape` folder in the path, or the set's shader) | `detail_normal` |
| Advanced skin (`cs` only) | `skin_detail` |

- **The output keeps your spelling:** `iron_detailnorm.png` writes `iron_detailnorm.dds`, because the shader or [XPMF profile](PBR-Landscape.md#projected-noise-and-detail-normal) looks for that name.
- **Any other set** leaves `iron_detail.png` and `iron_detailnorm.png` as undecided members of set `iron`: pick a type on the file. `iron_detail_n.png` there keeps its own set stem, as a normal in set `iron_detail`.

## Alpha

| Policy | Meaning | Mips |
|---|---|---|
| `remove` | No alpha; stored opaque. | |
| `cutout` | Alpha test against `alpha.threshold` with `alpha.compare`. | Coverage preserved per mip (unless `mips.coverage = "off"`), so distant foliage doesn't thin out. |
| `blend` | Alpha blending. | Box-averaged opacity. |
| `cutout_blend` | Both. | Coverage preserved. |
| `data` | Data (specular, height, mask). | Plain average, except [`_cnr`](#how-grey-channels-shrink) and `hair_normal_flow`, whose blue and alpha are [a direction](#formats-and-mips). |

Throwing away varying alpha by accident is blocked ([`LOSS-ALPHA-DATA`](Diagnostic-Codes.md)), unless you chose `remove` yourself or the file is a `pbr_normal` (still blocked as BC5 or RG8 set to **Data**).

### BC1 and 1-bit alpha

- BC1 is opaque unless you turn on `encoder.bc1_alpha` (GUI: **1-bit alpha**); nothing turns it on for you. Without it, BC1 with alpha is `FMT-BC1-ALPHA` (blocking), and so is `data` alpha, unless that alpha is empty (no channel, or 255 everywhere). A `complex_material` stays refused: its empty alpha becomes 0 by default, which BC1 can't hold with colour (`alpha.parallax = true` keeps an all-255 source). <!-- D:FM20,FM39 -->
- With it on, a `cutout`, `blend` or `cutout_blend` texture keeps 1-bit alpha: texels below the cutoff become transparent black, the rest opaque. The cutoff is `alpha.threshold` + 1 with `gt` and `alpha.threshold` with `ge` (128 by default). `ALPHA-BC1-ONE-BIT` warns when more than 1 % of the source texels have alpha between 1 and 254.

## Artist checks

Three checks warn about maps that will probably look wrong in game. None blocks an export, asks you anything, changes "ready" or reaches Review or the Files rows. [Problems](GUI-Problems.md) lists them with a grey **check** dot and a **Checks** pill. Each has a switch in the [Settings tab](GUI-Main-Window.md#settings-tab) under Checks (all on); a switch hides its results at once.

| Check | What it flags | Code |
|---|---|---|
| **Low detail** | A top mip that adds almost nothing over mip 1 (an upscale, a 2K made from a 1K). | `CHK-LOW-DETAIL` |
| **Green direction** | A normal that curls like OpenGL when read as DirectX (an Info hint; it never flips by itself, and setting **Green direction** to OpenGL is one undo step). A blue channel that points the wrong way. | `CHK-GREEN-GUESS`, `CHK-Z-SIGN` |
| **Parallax** | A height map or complex `_m` alpha that uses too little range, clips, is mostly white, or is steep enough to tear. Landscape sets whose `displacementScale` differs by more than 2×. | `CHK-PARALLAX`, `CHK-PARALLAX-SCALE` |

The green-direction test is weak on straight ridges: look at the map. A **Hair normal + flow** you picked by hand gets no green-direction check, because its blue is the flow. One packed from a `_flow` is checked as its own `_n`. <!-- D:PQ5 -->

### Low detail

With **Low detail** on, Export measures each texture it writes and writes it at its planned size; a texture that adds little detail gets the warning in Problems. Nothing is asked and nothing is held back. To write it at half size, set the texture's **Resize** (Size group) to *Half* ([`resize`](Project-Config-Fields.md#format-and-size)). Only textures that *Half* would shrink, with no resize set yet, are measured. <!-- D:FM29 --> A `hair_normal_flow` is never measured. <!-- D:PQ3 -->

## Height maps

The Parallax check judges a height map against the neutral height (the value that shifts nothing) for the set's shader. White is raised and black is deepest on every path.

| Path | Neutral | Where the height lives |
|---|---|---|
| Vanilla parallax | 0.5 | `_p`, red |
| Complex material | 0.5 | `_m` alpha. Parallax is on only where alpha is strictly between 4/255 and 251/255; 4/255 or less keeps complex material on with no parallax |
| PBR parallax | 0.5 | `_p`, red |
| PBR multilayer with inner-layer (coat) parallax | 1.0 (white); black is the deepest recess and nothing is raised | `_p`, red |
| Landscape, vanilla and PBR | 0.5 per layer | The layer alpha or displacement map |
| Vanilla multilayer | Not a height map: the layer texture's alpha is a depth, so the height checks are skipped | The layer texture's alpha |

A mostly white `_p` is normal on the coat path and a warning on the 0.5 paths.

## Files named _generated

A file named `<base>_<role>_generated.png` is read as an ordinary source. Make them in any tool.

| File | Used as |
|---|---|
| `<base>_p_generated.png` | The set's `_p` |
| `<base>_height_generated.png` | The raw height packed into a complex material `_m` alpha (vanilla target) |
| `<base>_ao_generated.png` | The AO packed into the `_rmaos` blue channel (PBR sets, `cs` only) |
| `<base>_curves_generated.png` | The set's `_curves` (read only by Also export) |

- `_generated` after one of those roles is stripped when grouping, so the file joins its set by base name. A real map for the same slot wins and the generated file is skipped (`GEN-REPLACED`, Info).
- `_ao_generated` is read as visibility (1 = open). It fills B of a pre-packed `_rmaos`/`_rfaos` whose blue is flat white, keeping R, G and A (`GEN-AO`, Info).
- `_curves_generated` is read only by Also export's soft light, as a 0.5-centred map with peaks bright. A plain export doesn't use it.

## Where next

Pack raw maps and helper textures: [Texture packing](Texture-Packing.md).
