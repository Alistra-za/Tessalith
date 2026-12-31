# Project config fields

For anyone setting a profile field by hand in `sdc.toml`, in a `--set` or in a preset: every field with its values and default. The file layout, `[files]`, `[inputs]` and `[export]` are on [Project config](Project-Config.md).

## Fields

Every field works in `[defaults]`, `[subtypes.<id>]`, a rule's `overrides` and a `[files]` entry, except `subtype`, `target`, `category` and `resize_reference`: the type is decided per file, and the planner alone writes the other three. `packing.fill` doesn't work in `[defaults]`; set it for one type or file. `mips.alpha_filter` doesn't work in a rule or a `[files]` entry; set `mips.filter` there. A preset's `[defaults]` takes no `mips` either; [its category tables](Presets-and-Targets.md#writing-a-preset-by-hand) do. Defaults are the base preset's; a type or preset may change them, as noted.

### Type and colour

| Field | Values | Default | Notes |
|---|---|---|---|
| `subtype` | a type id | from the file name | Per file: `[files]` or a rule's `subtype`. |
| `color.content` | `srgb`, `linear` | `linear`; `srgb` for colour types | What the pixels mean. Affects mip filtering. On a `cubemap` it stays `srgb` but means the game's `pow(c, 1.6)` curve, not the sRGB curve. |
| `color.tag` | `srgb`, `unorm`, `n/a` | `unorm`; `srgb` for PBR colour under `cs`; `n/a` for HDR | The DDS format's `_SRGB` flag. `n/a` for BC6H and RGBA16F. Which types take which tag: [sRGB or UNORM](Texture-Types.md#srgb-or-unorm). |

### Alpha

| Field | Values | Default | Notes |
|---|---|---|---|
| `alpha.policy` | `remove`, `cutout`, `blend`, `cutout_blend`, `data` | `remove`; `data` for packed and data maps | `remove` stores opaque alpha. `cutout` is alpha testing, `blend` alpha blending, `cutout_blend` both. `data` keeps alpha as numbers with no visual meaning. |
| `alpha.keep_hidden_color` | `true`, `false` | `false` | On `cutout`, `blend` and `cutout_blend`, set this to `true` to keep the paint under alpha 0 instead of filling it with nearby colour. Cubemaps still use the fill, while normal and data maps with a forced cutout or blend keep the hidden values and use plain averages without alpha weighting. For colour mipmaps and resizes, Kaiser limits ringing to the visible colours in the footprint when it has any. With no visible sample in tent range, it averages the hidden colours with the tent filter. BC1 with 1-bit alpha stores transparent pixels as black. <!-- D:XB1 --> |
| `alpha.threshold` | 1 to 254 | 127 | The alpha-test threshold the mesh uses. Used for coverage preservation. |
| `alpha.compare` | `gt`, `ge` | `gt` | Greater than, or greater than or equal, as the mesh tests. |
| `alpha.exact_opaque` | `true`, `false` | `false`; `true` for `envmask`, `complex_material`, `pbr_subsurface` and `pbr_fuzz` | The BC7 channel guard's **A**, also written `encoder.channel_guard.a`. Fully opaque 4x4 blocks decode alpha as exactly 255, and blocks whose alpha is 0 throughout as exactly 0; where only part of a block is 0 or 255, the encoder keeps it when it can, ahead of R, G and B. Avoid turning it off on a BC7 `_m`: `ALPHA-EXACT-OFF-M`. <!-- D:LR8,LR17,NC7 --> |
| `alpha.parallax` | `true`, `false` | unset | `complex_material` only (GUI: **Enable parallax**). `true` keeps the source alpha as the height map. `false` writes alpha 0: complex material on, parallax off. Unset is decided from the source: on only when its alpha varies, off for a constant alpha or none. `true` with no source alpha writes alpha 0, kept exactly 0 at every mip, and raises `ALPHA-PARALLAX-NO-ALPHA`. <!-- D:LR18,NU2 --> |
| `alpha.exr_straight` | `true`, `false` | `false` | An OpenEXR source with alpha is read as premultiplied (the OpenEXR standard) and its colour divided by alpha on load. `true` reads it as straight alpha, as stored. |

### Channels

| Field | Values | Default | Notes |
|---|---|---|---|
| `channels.swizzle` | four characters from `r g b a 0 1` | none | Reorder channels before encoding, for example `"bgra"` or `"rrr1"`. Anything else is `CFG-INVALID`. |
| `channels.flip_green` | `true`, `false` | `false` | Invert the green channel of a normal map. |
| `channels.green_convention` | `directx`, `opengl` | unset | Which way the source normal map's green points. `opengl` turns on `flip_green`. A plain `_normal` file with this unset is converted as DirectX and notes `IN-GREEN-UNSTATED`. An explicit `flip_green` that contradicts the convention gives `CFG-GREEN-CONFLICT`, and `flip_green` wins. |
| `channels.msn_source` | `skyrim`, `swap_gb`, `invert_b`, `invert_gb` | `skyrim` | `msn` only; other types ignore it. The baker a model-space normal came from, which Tessalith changes to Skyrim's layout when it encodes. `swap_gb` for a Blender object-space bake, `invert_b` for Marmoset right-handed or Substance, `invert_gb` for Marmoset left-handed. The GUI row is **Baked in** ([its choices](Texture-Types.md#baking-an-msn-for-skyrim)). <!-- D:IA1 --> |
| `channels.reconstruct_z` | `true`, `false` | `false` | Rebuild the normal's blue channel from red and green. |
| `channels.grayscale_source` | `r`, `g`, `b`, `a`, `luma` | `r` | The channel a grayscale value is read from in a colour source: red, green, blue, alpha or Rec. 709 luminance. It applies to grayscale types and to the raw maps that [pack](Texture-Packing.md#packing-loose-maps) into a recipe. With `a` the alpha is the data, so it isn't reported as discarded; a source with no alpha channel reads 255 (`CHAN-NOT-GRAY`). To pick for one raw map only, set `helper.read` on that file; it beats this value. |

### Mipmaps

| Field | Values | Default | Notes |
|---|---|---|---|
| `mips.levels` | `full`, `none`, or a count | `full`; `none` for `ui_sky` and under `interface` and `sky` folders | Number of mip levels. |
| `mips.filter` | `box`, `tent`, `mitchell`, `kaiser` | `box` | Downsampling filter. Tent, Mitchell and Kaiser are for sRGB colour content. With `cutout`, `blend` or `cutout_blend`, `tent` and `kaiser` are allowed: both weight each tap by alpha. Kaiser beat box on most blended and hair textures measured; on hard alpha-tested cutouts the gain is small, and tent shimmers least in motion ([numbers](../research/mip-quality.md#kaiser-on-alpha-weighted-colour)). Mitchell stays box-only there. Kaiser levels and resizes are always kept within the range of the source texels they cover; Mitchell's are not. <!-- D:NQ1 --> <!-- D:NQ3 --> On a BC6H or RGBA16F colour texture without alpha weighting, `tent` and `kaiser` are allowed (`kaiser` not on a cubemap): `kaiser` needs every colour value within 0 to 1, clamps its mips to that range, and falls back to `tent` with `CFG-FILTER-RANGE` for an image that goes above it ([numbers](../research/mip-quality.md#kaiser-on-bc6h-and-rgba16f)). With alpha weighting they take `box` only. An unscoped filter a texture can't use falls back to box with `CFG-FILTER-IGNORED`, and so does any filter from a preset; one that you set for a type or a file is `CFG-INVALID`. <!-- D:RC3 --> |
| `mips.edge` | `wrap`, `clamp`, `auto` | `wrap` | How tent, Mitchell and Kaiser read past the texture edge. Box downsampling ignores it; enlarging to a power of two always follows it, whatever the filter. With `mips.coverage_rank = tent` it also sets the edge of the tent that ranks the alpha. `auto` picks per axis: wrap when the texture's opposite edges continue each other (it tiles), clamp when they do not; `landscape_diffuse` always wraps. Where the mod scan knows the clamp mode of the meshes that use the texture and both axes agree, that mode decides instead. The GUI writes the result into the file's own `[files]` entry as `mips.edge` (not into a shared table, not in a read-only project), and **Save** puts it in `sdc.toml`; `sdc convert` never reads the scan, so it follows only that saved value, and a file with none uses the ratio. A recorded edge stays until you set the file's edge back to `auto`. Only a hand-set `auto` does any of this; the default is `wrap`. <!-- D:LX5,NR9,NS17 --> |
| `mips.anti_ringing` | `true`, `false` | `false` | Does nothing: Kaiser is always clamped and Mitchell never is (see `mips.filter`). A project that sets it still loads, and Messages notes it once (`CFG-KEY-IGNORED`); delete it. <!-- D:NQ9 --> |
| `mips.kaiser_width` | `3` to `8` | `3` | How far the Kaiser filter reaches, in mip texels. `3` matches NVTT. In our 1-D tests wider kept more fine detail and showed less false pattern on repeating detail, but halos at hard edges reach further, and the clamp keeps the wider halo within the source range. Other filters ignore it. |
| `mips.alpha_filter` | `{ cutout, blend, cutout_blend }`, each a filter | none | Picks the mip filter by the texture's alpha policy, in a preset's `[categories.<id>]`, a config's `[defaults]`, or a `[subtypes.<type>]` table of either. A later `mips.filter` (a rule, `[files]`, the **Filter** menu) still wins. Only colour maps can use another filter than box. <!-- D:NQ5 --> |
| `mips.normal` | `renormalize`, `renormalize_bake` | `renormalize` | Does nothing: `mips.variance_bake` is the bake's switch. A project that sets it still loads; delete it. <!-- D:PU2 --> |
| `mips.normal_base` | `renormalize`, `keep` | `renormalize` | Normal length after resizing. See [Normal length by output](#normal-length-by-output). |
| `mips.variance_bake` | `true`, `false` | `true` for `rmaos`, `skin_rfaos` and `coat_normal`; `false` for `complex_material` | GUI: **Variance bake**. Turns the [variance and gloss bake](Texture-Packing.md#turning-it-on-or-off) on or off for the texture that is baked into. No effect on other types. A value in `[defaults]` beats all four defaults, so `true` there also turns on the gloss bake of every complex `_m`. <!-- D:PU1 --> |
| `mips.bake_clamp` | greater than 0, up to 1 | 0.25 | GUI: **Bake limit**. Limits what the [variance and gloss bake](Texture-Packing.md#variance-and-gloss-bake) adds to an `_rmaos`, `_rfaos`, `_cnr` or complex `_m`. The cap, this value squared, is on the added variance, so roughness can still rise by more than this value ([example](../research/pbr-channel-mips.md#normal-variance-how-much-roughness-to-add)). 1 is no limit. <!-- D:PS1 --> |
| `mips.coverage` | `auto`, `on`, `off` | `auto` | Alpha-coverage preservation. Applies to `cutout`, `cutout_blend`, and `blend` with `encoder.bc1_alpha`; there `auto` and `on` both enable it. A resized texture is matched to its source's coverage, the largest mip included. |
| `mips.coverage_rank` | `box`, `tent` | `box` | Which texels a coverage-preserving mip lets pass the alpha test. Fully opaque texels go first either way; `box` ranks the rest by the mip's own alpha, `tent` by a tent filter of the full-size alpha. With the default coverage target, both keep the same number before compression. |
| `mips.coverage_target` | `texels`, `sampled` | `texels` | `texels` keeps the share of texels that pass the alpha test. If hair thins out at a distance, try `mips.coverage_target = "sampled"` in `sdc.toml`. Leave foliage on `texels`. The two pixel filters gave mixed results for distant foliage. `sampled` tries to keep the same visible area after bilinear filtering. It tests 16 points per texel with `mips.edge` even on box mips. It takes longer, can change the outline and can miss the target on tiny mips. With just one level and no resize, it leaves alpha alone and [validation](Validation-and-Output.md) still measures coverage. In a preset, put it under `[categories.color]` for colour maps. The GUI keeps the setting when you save. <!-- D:XD1,XD2,XD3 --> |

#### Normal length by output

These rules apply to normal-map filtering. HDR outputs use the mip rules for their format.

| Output | `renormalize` (default) | `keep` |
|---|---|---|
| `normal`, `landscape_normal`, `pbr_normal` | Unit vectors at every level. | Mip 0 keeps its authored vectors. Each lower mip takes the direction of the average vector and scales it to the average authored length of the texels it covers, up to what XYZ can hold. Use a format that stores XYZ, such as BC7. <!-- D:LA1,LA2 --> |
| `coat_normal` (`_cnr`) | Unit vectors at every level. | With XYZ storage, the same length rule applies even when the coat roughness bake is off. <!-- D:LA3 --> |
| Advanced Skin detail normal (`skin_detail`) | Unit vectors at every level. | Unit vectors at every level, including mip 0. BC5 is valid with Keep. <!-- D:LA6 --> |
| Other XYZ normal maps, model-space normals and the normal half of complex grass | Renormalises each normal mip. | Keeps the full-size normal vectors only. Smaller normal mips still renormalise. <!-- D:LA2 --> |
| Baked `_rmaos`, `_rfaos`, complex `_m` gloss and coat roughness | The bake reads the source normal's directions. | The bake reads unit directions regardless of the normal's base mode. See [Variance and gloss bake](Texture-Packing.md#variance-and-gloss-bake). |

The first row includes a standalone PBR Grass normal and a derived legacy normal whose own profile selects Keep. A copied twin follows the output it copies. A size-capped preview can start at a lower mip.

BC5, RG8, BC4, R8 and L16 discard Z. Tangent normal outputs using these formats start from unit length under either base mode. The three base normals in the first row require XYZ storage with Keep. <!-- D:LA1,LA7 -->

Community Shaders renormalises tangent-space normals (`normal`, `landscape_normal`, `pbr_normal` and coat normals) and skinned model-space normals before lighting, so Keep as authored leaves their lighting unchanged and authored length matters only for non-skinned model-space normals, LOD land, and tools or shaders that read the vector as-is. <!-- D:LA8 -->

### Format and size

With `format = "bc3"` and `alpha.policy = "remove"`, Tessalith stores the four-colour blocks as BC1, including on landscape diffuse (which also takes `format = "bc1"` directly once its alpha is removed). Complex grass and grey maps keep their format restrictions. The manifest records `format = "bc1"` and `format_requested = "bc3"`. Use `format` in project and preset settings. <!-- D:NH1,NH2 -->

| Field | Values | Default | Notes |
|---|---|---|---|
| `format` | `bc1`, `bc3`, `bc4`, `bc5`, `bc6h_uf16`, `bc7`, `rgba8`, `rgb8`, `r8`, `l16`, `rg8`, `rgba16f` | `bc7` (per type: [Texture types](Texture-Types.md#types-what-each-file-becomes)) | `bc6h_uf16` and `rgba16f` only under `cs`. On a colour type, `bc6h_uf16` also needs an eligible source (`FMT-BC6H-SOURCE`): [the rule](Texture-Types.md#when-to-use-bc6h-for-colour). BC1 keeps alpha only with `encoder.bc1_alpha`. `rgb8` is 24-bit colour (`FMT-RGB8-ALPHA`). `l16` is uncompressed 16-bit grey. Both store no alpha and require a linear tag and a legacy header. Older releases skip `format = "l16"` with a non-blocking `CFG-SKIPPED` warning and still export in the format set by a lower layer or the preset, usually BC4 for a grey map. <!-- D:FM38,VW2 --> Which encoder each format uses: [Research](Research.md). |
| `header` | `auto`, `dx10`, `legacy` | `auto` | `auto` writes a legacy header for BC1, BC3 and RGBA8 without `_SRGB`, and for RGB8 and L16. It writes DX10 for the rest. BC4 and BC5 also accept `legacy`. To write L8, set `format = "r8"` and `header = "legacy"`. An unsupported choice gives `CFG-INVALID`. <!-- D:VW2,XE1 --> |
| `resize` | `none`, `half`, `quarter`, `eighth` | `none` | Halves both sides once, twice or three times. Each halving happens only while the longer side stays at or above `resize_floor`: with the 512 floor, 2048x1024 under `quarter` becomes 512x256, and 1024x1024 under `eighth` stops at 512x512. A changed size is noted as `DIM-RESIZED`. A `cubemap` ignores it (its size is [`cubemap.face_size`](#cubemap)). Textures with mips are first rounded to a power of two (below the table). <!-- D:FM29 --> |
| `resize_relative_to` | `self`, `slot1` to `slot8` | `self` | What `resize` is measured from. `self` halves the texture's own size. A slot measures from the source size of the set's map in that texture-set slot (1 diffuse, 2 normal, 3 glow or skin, 4 height, 5 environment, 6 environment mask, complex material or RMAOS, 7 multilayer or coat, 8 back-light, specular or PBR subsurface): the texture halves while its longer side is above that map's size after the same `resize` and power-of-two step, and is never enlarged. With a 2048 diffuse and `half`, a 2048 normal becomes 1024 and a 1024 or 512 normal keeps its size. It does nothing under `resize = "none"`, and the texture's own slot works as `self`. When the set has no map in the slot, or more than one, `resize` applies to the texture's own size and the texture gets `RESIZE-NO-REFERENCE`. For slot 1, a `.dds` diffuse Tessalith keeps counts as the set's map when the set has no slot 1 image to convert; two kept `.dds` files, or one Tessalith cannot read, give `RESIZE-NO-REFERENCE`. <!-- D:FM44,NS19 --> |
| `resize_floor` | pixels, 1 to 16384 | 512; 256 for `height` | The longer side `resize` never halves below. Outside 1 to 16384 it is `CFG-INVALID`. <!-- D:FM29 --> |

Every texture with mips is written at a power-of-two size, before `resize` applies. The longer side rounds up to the next power of two when it is at least 95 % of it, otherwise down: 1000 becomes 1024, 900 becomes 512. The shorter side is first scaled by the same factor, then rounds up when it is at least 85 % of the next power of two, so 1024x768 becomes 1024x512 and 1000x600 becomes 1024x512. A side that grows is enlarged with linear interpolation that follows `mips.edge`: with `wrap`, the default, the far edge blends into the near one, which suits a texture that tiles; `clamp` repeats the edge texel instead. A texture with `mips.levels = "none"` keeps its own size, gets the `DIM-NPOT` warning when a side isn't a power of two, and still takes `resize`. In a block-compressed format (BC1 to BC7, BC6H) each of its sides is rounded up to a multiple of 4, because Direct3D 11 doesn't load it otherwise; `format = "rgba8"` keeps the exact size. A `cubemap` ignores `resize` and `resize_floor`. <!-- D:FM29 -->

### Encoder

| Field | Values | Default | Notes |
|---|---|---|---|
| `encoder.effort` | `ultrafast`, `fast`, `default`, `max` | `default` | BC7 uses levels 0, 3, 5 and 7. BC6H uses levels 0 and 2 for Ultra fast and Fast. At Default, each BC6H mip uses the peak-preserving L5 search or the L6 stored-value search if it stores sRGB and all stored RGB half-floats are at most 1.0. At Max, each 4x4 block first tries other modes and partitions (a re-pick), then eligible mips refine L7 endpoints and other mips refine the L5 search under a peak guard. A float glow can use both routes in one chain. [BC6H Max benchmarks](../research/encoder-benchmark.md#bc6h-max-levels-2026-12-01-note-ng) <!-- D:NK1,NC4,NG1,NG3,NN6 --> |
| `encoder.perceptual` | `true`, `false` | `false` | Perceptual error metric for BC1, BC3 and BC7: BC7 uses bc7e's own weights; BC1 and BC3's colour block weight red, green and blue error by Rec.709 luma (54, 183, 19 of 256). It keeps luma detail at some cost in colour ([measurements](Research.md)). Other formats ignore it. Colour types whose alpha policy isn't `data` only: anywhere else it is `FMT-PERCEPTUAL-DATA`. Which presets turn it on: [Presets and targets](Presets-and-Targets.md). <!-- D:FM43 --> |
| `encoder.bc7_weights` | `linear`, `alpha2`, `alpha4`, `alpha8`, `alpha16`, `alpha32`, `alpha64` | unset | BC7 linear error weights for bc7e (R, G, B, A): `linear` 1,1,1,1 (as unset; overrides an inherited weighting), `alphaN` 1,1,1,N ([which to pick](GUI-Texture-Panel.md#bc7-weighting-against-bc3)). BC7 ranks linear encodes at 16 times these weights (finer steps), so `alphaN` still counts alpha N times RGB. The normal-map routes listed under [BC7 weighting](GUI-Texture-Panel.md#bc7-weighting-against-bc3) keep per-block direction weights for RGB whatever this says; `alphaN` still sets alpha there. On another format or under `encoder.perceptual = true` it does nothing and raises `ENC-WEIGHTS-IGNORED`. <!-- D:LR15,NL1 --> |
| `encoder.bc7_flat_tolerance` | `default`, `data` | `default`; `data` for [some types](Texture-Types.md#bc7-per-type-settings) | BC7 only, perceptual too: a channel stays flat in a block while its fitted endpoints differ by at most `default` 0.5/255 or `data` 2/255. <!-- D:LR3,LR8 --> |
| `encoder.channel_guard.r`, `.g`, `.b` | `true`, `false` | `false`; `g` for [some types](Texture-Types.md#bc7-per-type-settings) | BC7 only, perceptual too: where that channel is 0 or 255 in part of a block, BC7 keeps it exact if it can. In a clash A (`alpha.exact_opaque`) wins, then G, B, R, and a channel guarded at 255 can stop another reaching an exact 0. <!-- D:LR8,LR12,LR14 --> |
| `encoder.bc1_alpha` | `true`, `false` | `false` | BC1 with 1-bit alpha for `cutout`, `blend` and `cutout_blend` ([BC1 alpha](Texture-Types.md#alpha)). Ignored by other formats. |
| `encoder.bc45_search_radius` | `fast`, `default`, `max` | `default` | BC4, both BC5 channels and BC3 alpha. Fast searches radius 4 and Default searches radius 5. Max starts at radius 10 and tries endpoint pairs within 16 of the block's lowest and highest values. [Quality and timings](../research/bc4-family.md#max-near-exhaustive) <!-- D:NK1,LI2 --> |
| `encoder.bc1_search` | `default`, `fast` | `default` | BC1 search depth. `fast` runs rgbcx level 12 instead of 18 on BC1, the colour half of BC3 and fully opaque blocks of 1-bit-alpha BC1; other formats and blocks with a transparent texel ignore it. It encodes BC1 and BC3 colour in about a third of the time and costs about 0.1 dB of colour PSNR ([measurements](../research/encoder-benchmark.md#fast-bc1-search-2026-11-14)). <!-- D:HY17 --> |
| `encoder.bc1_weights` | `linear`, `channel` | unset | Plain BC1 and BC3's colour block. `channel` weights each 4x4 block's colour error by that block's own red, green and blue ranges, for packed maps of three or more channels: `_rmaos`, `_rfaos`, complex `_m` and generic data. On `_rmaos` maps this usually keeps more roughness and AO detail, at the cost of metallic accuracy ([measurements](../research/bc1-packed-channels.md#channel-weighted-bc1-2026-11-29), BC1 only; BC3's alpha block is unchanged). `linear` writes the same bytes as unset and overrides an inherited `channel`. Any other texture type, BC1 with `encoder.bc1_alpha` and other formats ignore it, and `encoder.perceptual = true` wins over it; there `channel` raises [`ENC-BC1-WEIGHTS-IGNORED`](Diagnostic-Codes.md#encoders-and-output). <!-- D:NF2,NF5,NR4 --> |
| `encoder.rdo` | `off`, `light`, `balanced`, `strong` | `off` | **Archive size** trades texture quality for smaller BSAs on [eligible BC1, BC3 and BC7 textures](../research/rdo.md#which-textures-share-a-lambda): opaque colour BC1 (perceptual too) and an opaque BC1 `_rmaos` are covered; other BC1 data maps are not. A direction-weighted normal map (BC7) that takes a level is encoded without the direction weights, so its archive saving does not cost it more angle error than the level measured. BC7 data maps (`_rmaos`, `_rfaos`, flow, generic and two-channel data) and BC7 normal maps have their own levels; a `hair_normal_flow` takes none: **Strong** costs a data map about 2.5 dB RGBA PSNR and a normal map about 33 % more mean angle, [measured here](../research/rdo.md#strong-for-bc7-data-and-normal-maps-note-ns22). It sits outside the quality targets, so `if-changed` picks up a level change in either direction. <!-- D:LP4,NS22 --> |

### Validation

| Field | Values | Default | Notes |
|---|---|---|---|
| `validation.mips` | `all`, `smallest` | `all` | `smallest` runs the PSNR check on the smallest mip only (`fast-preview` uses it). Coverage is always checked on every level. |

### Packing

| Field | Values | Default | Notes |
|---|---|---|---|
| `packing.enabled` | `true`, `false` | `true` | Build this packed output. `false` leaves its raw maps as packing inputs (`IN-PACKING-INPUT`). |
| `packing.roughness_default` | 0 to 1 | 0.5 | Roughness used when there is no roughness or glossiness source. |
| `packing.prefer` | `prepacked`, `raw` | `prepacked` | When a set has both a packed file (such as `_rmaos.png`) and raw maps: keep the packed file, or build from the raw maps (`PACK-CONFLICT`). A lone specular beside a packed image with a flat alpha fills that alpha under either value. |
| `packing.recipe` | `auto`, `rmaos`, `rfaos` | `auto` | Which `cs` recipe a set packs. `auto` builds `_rfaos` when you picked **Advanced Skin** as the set's shader (with a roughness, glossiness or AO source), or when a skin fuzz mask fills G: a `_fuzz`, `_sheen` or plain `_f` map in a set that is [Advanced skin](Texture-Types.md#suffixes) for another reason, or a file with `helper.role = "fuzz"`. Otherwise `auto` builds `_rmaos`. A written `rfaos` or `rmaos` wins over the shader. <!-- D:JQ1,JQ23 --> |
| `packing.fill.<role>` | 0 to 255 | unset | Value for a channel with no source map. Roles: `roughness`, `metallic`, `ao`, `specular`, `glossiness`, `height`, `opacity`, `fuzz`. Unset means the neutral default (AO 1, metallic 0, specular 1, roughness `roughness_default`, height 0). `[defaults]` takes no fills: set them per file or type. |

Packing fields go on the packed output's key, for example `[files."textures/armor/iron/iron_rmaos"]`.

### Cubemap

These apply to the `cubemap` type (`_e` files and files under a `cubemaps` folder) and are ignored by every other. A cube's formats are on [Cubemaps](Cubemaps.md#checks): any other `format`, or an sRGB tag, is `CFG-INVALID`; `mips.levels = "none"` raises `CUBE-NO-MIPS`.

| Field | Values | Default | Notes |
|---|---|---|---|
| `cubemap.style` | `vanilla_metal`, `room`, `eye`, `hd` | unset | Fills the keys below that nothing else set: `vanilla_metal` 32 px, BC1, blur 0.6, saturation 0.8; `room` 128 px, BC1, blur 0.35; `eye` 256 px, BC7, blur 0.35; `hd` 512 px, BC7, blur 0.1. |
| `cubemap.layout` | `faces`, `hcross`, `vcross`, `hstrip`, `vstrip` | from the image shape | `faces` is six separate files. A cube DDS must leave it unset. How each is detected: [Ways to make one](Cubemaps.md#ways-to-make-one). |
| `cubemap.face_size` | a power of two, 4 to 4096 | by layout | Face edge in pixels ([source cell per layout](Cubemaps.md#settings)). |
| `cubemap.yaw` | −360 to 360 | 0 | Turns the cube about world up, in degrees. Positive is clockwise seen from above, the way Skyrim headings turn: 90 moves east to south. A multiple of 90 moves every texel exactly; any other angle blends neighbouring texels. |
| `cubemap.mirror` | `true`, `false` | `false` | Swaps world east and west. Every texel moves exactly. |
| `cubemap.face_rotate` | six of 0, 90, 180, 270 | `[0, 0, 0, 0, 0, 0]` | Clockwise turn per face, in the order +X, −X, +Y, −Y, +Z, −Z. Applied before the flip. Works on every layout. |
| `cubemap.face_flip` | six of `"none"`, `"h"`, `"v"` | all `"none"` | `h` mirrors left-right, `v` flips top-bottom. |
| `cubemap.vcross_negz_rotate` | `true`, `false` | `true` | Turn a vertical cross's bottom cell (−Z) by 180°. Other layouts ignore it. |
| `cubemap.blur` | 0 to 1 | none (0) or the style's | GGX blur across the faces, at roughness `sqrt(0.12 x amount)`. |
| `cubemap.exposure` | −10 to 10 | 0 | Stops, in linear light. 1 doubles the light. |
| `cubemap.brightness` | −1 to 1 | 0 | Added to each channel, on the game curve. |
| `cubemap.contrast` | −1 to 1 | 0 | Scales around mid-grey by (1 + contrast), on the game curve. |
| `cubemap.midtones` | 0.1 to 10 | 1 | A power curve on the game curve: above 1 brightens the mid-tones, below 1 darkens them, 1 is off. |
| `cubemap.saturation` | 0 to 2 | 1 | 0 is grey. |
| `cubemap.tint` | `[R, G, B]`, each 0 to 255 | unset | Each channel is multiplied by its value / 255, on the game curve (255, 255, 255 changes nothing). |
| `cubemap.highlight_clamp` | 1 or more | unset | Soft-compresses brightness so that this linear level becomes full white; lower values are also pulled down a little, and hue is kept. For HDR sources. |
