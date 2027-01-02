# Diagnostic codes

For anyone who saw a code in the Problems list or a conversion log: what it means and what to do, for every code. A symptom with no code is on [Troubleshooting](Troubleshooting.md).

## Severities

| Severity | Effect |
|---|---|
| info | Recorded. |
| warning | Shown; the file is converted. |
| blocking | Fix the setting or, where the code allows it, acknowledge it in the GUI or the project’s `allow` list. On the command line: [CLI reference](CLI-Reference.md#acknowledging-blocking-codes). |
| error | The file fails. |

## Input

| Code | Severity | Meaning | Fix |
|---|---|---|---|
| `IN-DUPLICATE` | blocking | Two inputs would write one output (two raw maps of one name write nothing, so they don't count), or two outputs land on one path (for example two packed outputs after a raw map moved to another set). The first keeps the path. Or two packed files read the settings under one `[files]` name. In a project whose sets you changed, one name is enough. | Exclude or rename one, or change an output path. For one `[files]` name, give one of the two another name with **Rename inputs** (`[inputs]`). |
| `IN-DDS-SKIPPED` | info | A DDS input isn't re-encoded by default. | Use the source, or set `reencode = true`. |
| `IN-PACKING-INPUT` | warning | A raw map isn't packed because its recipe is off (`packing.enabled = false`). | Enable packing, or give the file a type. |
| `IN-GREEN-UNSTATED` | info | A plain `_normal`/`_nrm`/`_norm` doesn't state its green convention; it was converted as DirectX. | Set `channels.green_convention = "opengl"` if it is an OpenGL map. |
| `IN-DECODE` | error | The source can't be read. | Fix or re-save the file. |
| `IN-NONFINITE` | warning | NaN or infinite samples were replaced. | Fix the source. |
| `IN-NESTED-TEXTURES` | warning | A nested `textures` folder leaves files outside it without the export prefix shown in the warning. | Check the export paths or convert the folders separately. | <!-- D:TI2 -->
| `IN-UNREADABLE` | warning | A file or folder under an input folder couldn't be read (access denied, broken junction, cloud placeholder) and was skipped. | Fix permissions, or ignore. |
| `IN-ALIAS-INVALID` | warning | An `[inputs]` alias that breaks the [rules](Project-Config.md#inputs) is ignored. | Fix the `as` path. |
| `IN-ALIAS-STALE` | info | An `[inputs]` key matches no file. | Remove the entry. |

## Loss

| Code | Severity | Meaning | Fix |
|---|---|---|---|
| `LOSS-ALPHA-DATA` | blocking | Alpha that isn't fully opaque would be discarded by `remove` or a format without alpha. With a `channels.swizzle`, the alpha it makes is the one judged, here and in the `FMT-…` alpha codes below, unless the policy is `remove`. Not raised for an explicit `alpha.policy = "remove"`, nor for a `pbr_normal` unless it is BC5 or RG8 with `alpha.policy = "data"` and varying alpha. | Keep the alpha, choose `remove` explicitly, or acknowledge. | <!-- D:PB1 -->
| `LOSS-ALPHA-SWIZZLE` | warning | The alpha that `channels.swizzle` makes is not written, because the alpha policy resolves to `remove` without you setting it (a source with no alpha channel, say). Not raised for an all-white alpha or for a `pbr_normal`. | Set `alpha.policy = "data"` to write it, or `"remove"` to drop it without the warning. | <!-- D:SD4 -->
| `LOSS-CLAMP-HDR` | warning | Float values outside 0 to 1 written to an LDR format are clamped. | Use an HDR format under `cs`, or accept. |
| `LOSS-REENCODE` | warning | A compressed DDS is being re-encoded. | Use the source image. |

## Channels

| Code | Severity | Meaning | Fix |
|---|---|---|---|
| `CHAN-NOT-GRAY` | warning | A grayscale type's or raw map's R, G and B differ by more than 4/255 under the default `r` or `luma`; only the channel `channels.grayscale_source` picks is kept. The channels are the ones `channels.swizzle` leaves. With a literal channel (`0gg1`), all three together may span 4/255. A mix of source channels is compared per pixel (`rgg1` checks R against G). A `g`, `b` or `a` pick is yours, so it's reported only when that channel holds one value (an `a` pick on a source with no alpha reads 255). The message names the pick and, when the picked channel is flat while another varies, suggests the first varying one. | Pick the channel or the type. |
| `CHAN-NORMAL-LENGTH` | warning | A normal source is far from unit length, or has no Z. A `hair_normal_flow` picked by hand never gets it: its blue is flow, and both vectors are made unit length. One packed from a `_flow` keeps its source normal's warning. <!-- D:PQ3,PP6 --> | **Rebuild Z** on its Problems row (sets `channels.reconstruct_z`), or check the type. On a file already exported, the row then waits as a queued note until you export again ([Problems](GUI-Problems.md#rows-and-their-fixes)). |

## Format and tag

| Code | Severity | Meaning | Fix |
|---|---|---|---|
| `FMT-TARGET-FORBIDS` | blocking | The target can’t use this format or header. `--allow` can’t lift this block. | Change the setting named in the message. Pick a listed format or use `header = "auto"`. For an existing DDS, export it again with those settings. | <!-- D:XE7 -->
| `FMT-TARGET-REPLACED` | info | The target replaces a format, for example BC7 with BC3 on maps that keep alpha. You get one message for each pair of formats per run. | — | <!-- D:XE6 -->
| `FMT-BC5-NORMAL` | blocking | BC4, BC5, R8, L16 or RG8 on a normal map, except a `hair_normal_flow` (refused as `CFG-INVALID`: BC7 or RGBA8 only), BC5 on `skin_detail`, and BC5 or RG8 on a PBR/Advanced Skin `pbr_normal` under `cs` that no borrower whose shader reads Z directly shares and no XPMF profile or coat slot reads ([why](Texture-Types.md#formats-and-mips)). | Use BC7. | <!-- D:IP2,NP3,IR2,NZ1,PQ3 -->
| `FMT-LANDSCAPE-BC1` | blocking | A direct BC1 request on `landscape_diffuse` that keeps its alpha would discard the snow mask. A removed alpha (or a source with none) passes. | Set Alpha to Remove, or use BC7 or BC3. | <!-- D:NH2 -->
| `FMT-BC3-AS-BC1` | info | BC3 with removed alpha is stored as BC1, halving the payload. | — | <!-- D:NH5 -->
| `FMT-CS-SKIN-LOADER` | blocking | Community Shaders' loader reads only RGBA8, BGRA8, BC1, BC2, BC3 and BC7 on a skin map (BC5 on `skin_detail`); any other format loads as nothing. Acknowledging it doesn't lift it. | Pick a format the loader reads. |
| `FMT-BC1-ALPHA` | blocking | BC1 with alpha kept, without `encoder.bc1_alpha` or with `data` alpha that isn't empty ([BC1 alpha](Texture-Types.md#alpha)). | Turn on `encoder.bc1_alpha`, use BC7 or BC3, or `remove`. |
| `FMT-RGB8-ALPHA` | blocking | RGB8 with alpha kept. | Use BC7 or RGBA8, or `remove` the alpha. |
| `FMT-BC6H-SOURCE` | blocking | BC6H on a colour map from an 8-bit source, or one whose alpha varies ([the rule](Texture-Types.md#when-to-use-bc6h-for-colour)). | Use BC7, or a 16-bit source without varying alpha. |
| `FMT-PERCEPTUAL-DATA` | error | Perceptual encoding on a data map. | Turn `encoder.perceptual` off. |
| `FMT-HDR-SOURCE` | info | Why a `pbr_emissive` uses BC6H (float source above 1.0) or an SDR format (BC7 sRGB by default). | Set `format` on the file to choose. |
| `TAG-SRGB-VANILLA` | error | `_SRGB` under `vanilla`. | UNORM ([rule](Texture-Types.md#srgb-or-unorm)). |
| `TAG-SRGB-NONPBR` | blocking | `_SRGB` on a non-PBR type under `cs`; renders darker. | Remove the `color.tag = "srgb"` override, or set the PBR type ([rule](Texture-Types.md#srgb-or-unorm)). |
| `TAG-UNORM-PBR` | blocking | UNORM on PBR colour; looks washed out with linear lighting off. | Remove the `color.tag = "unorm"` override ([rule](Texture-Types.md#srgb-or-unorm)). |
| `TAG-SRGB-LOD` | blocking | `_SRGB` under a `lod` folder; LOD shaders reject it. | UNORM. |
| `TAG-CONTENT-MISMATCH` | warning | Content and tag disagree: linear content tagged `_SRGB`, a colour type with linear content, or a roughness member with sRGB content (then not variance-baked). | Check `color.content` and `color.tag`. |

## Alpha

| Code | Severity | Meaning | Fix |
|---|---|---|---|
| `ALPHA-EXACT-OFF-M` | blocking | Channel guard A (`alpha.exact_opaque`) turned off on a BC7 `_m`; alpha 0 and 255 may not stay exact, which can trip PGPatcher's 50% rule or ENB checks. An `_m` whose alpha is 0 throughout is exempt. | Keep it on, or acknowledge. |
| `ALPHA-PARALLAX-NO-ALPHA` | warning | A complex `_m` has [`alpha.parallax`](Project-Config-Fields.md#alpha) on and no source alpha. It's written with alpha 0: complex material on, parallax off. | Give the source a height alpha, or set `alpha.parallax = false`. |
| `ALPHA-BC1-ONE-BIT` | warning | BC1 1-bit alpha on a source whose soft alpha would turn hard ([BC1 alpha](Texture-Types.md#alpha)). | Use BC7 or BC3 to keep the soft edges, or accept. |

## Configuration

| Code | Severity | Meaning | Fix |
|---|---|---|---|
| `CFG-UNAVAILABLE` | blocking | The type or format isn't available under the target. | Accept the fallback, or change the type or target. |
| `CFG-INVALID` | error | A value is outside its range or settings conflict (legacy header on BC7 or `_SRGB`, bad swizzle or filter scope). Only the files it reaches fail. A value the key can't hold at all isn't this code: `sdc.toml` and presets skip it (`CFG-SKIPPED`). On `normal`, `landscape_normal` or `pbr_normal`, `mips.normal_base = "keep"` conflicts with BC5, RG8, BC4, R8 or L16, even where the format is allowed (BC5 or RG8 on a `pbr_normal`) or `FMT-BC5-NORMAL` is acknowledged. <!-- D:LA1 --> | Fix the invalid value. For Keep, choose XYZ storage such as BC7, or set `mips.normal_base = "renormalize"`. |
| `CFG-FILE-UNMATCHED` | info | A `[files]` key matches no file. | Fix or remove the entry. For a pattern use [`[[rules]]`](Project-Config.md#rules). |
| `CFG-FILTER-IGNORED` | info | An unscoped [`mips.filter`](Project-Config-Fields.md#mipmaps), or one from any table or rule of a preset, that this texture can't use; it uses box. | Set the filter for colour maps only, or ignore. |
| `CFG-INHERIT-DROPPED` | info | A derived (Vanilla) texture did not take the `format` or `color.tag` set for its source file, because its own type cannot use it; the preset's value is used. Or a normal map with a packed hair flow ignored a setting its type cannot use. One line per dropped key. | Set the value on the derived texture's own path, or ignore. |
| `CFG-FILTER-RANGE` | info | Kaiser on a BC6H or RGBA16F colour output whose source has a colour value above 1 (or a NaN or infinite one); it uses tent. The message gives the peak. | Ignore, or pick tent for that file. |
| `CFG-KEY-IGNORED` | info | `mips.anti_ringing` is ignored for the whole run, or `mips.coverage_target` has no effect on this file. | Delete `mips.anti_ringing`. For sampled coverage, check whether the file uses alpha coverage and has a level to fit. |
| `RDO-NO-LEVEL` | info | [Archive size](Project-Config-Fields.md#encoder) (`encoder.rdo`) is on, and some textures get no RDO: Perceptual BC7 and BC3 outputs, and a texture type with no measured level. The message names the reasons. Shown once per run; the field's hover names the reason for one texture. | Ignore, or turn `encoder.perceptual` off for those textures. |
| `CFG-SKIPPED` | warning | A setting in `sdc.toml`, the user config or a preset that Tessalith doesn't know or can't use was left out; one line for each, with the reason. | Fix or remove it. Some [need your choice](CLI-Reference.md#settings-that-need-your-choice) before anything is written. |
| `CFG-PRESET-SKIPPED` | warning | A user preset file can't be used and wasn't loaded ([presets](Presets-and-Targets.md#checking-and-installing)). | Fix the file. When another preset already declares its suffix aliases, the Problems row has **Remove aliases from {id}**. |
| `CFG-GREEN-CONFLICT` | warning | An explicit `flip_green` contradicts the [green convention](Project-Config-Fields.md#channels). | Remove one. |

## Sizes

| Code | Severity | Meaning | Fix |
|---|---|---|---|
| `DIM-NPOT` | warning | A texture with `mips.levels = "none"` is written with a side that isn't a power of two (textures with mips are [resized to one](Project-Config-Fields.md#format-and-size)). | |
| `DIM-SMALL` | blocking | A side is under 4 pixels. A cube face under 4 is also `CFG-INVALID`, which can't be acknowledged. | Resize, or acknowledge (not for a cube). |
| `DIM-FLOW-SMALL` | warning | A `_flow` map is 32 px or smaller; Community Shaders ignores it. | Use 64 px or more. |
| `DIM-RESIZED` | info | The input was resized, for example `1000x600 → 1024x512`. | |
| `DIM-TOO-LARGE` | error | A side is over the [limit](Texture-Types.md#which-files-tessalith-reads). | Downscale the source. |
| `RESIZE-NO-REFERENCE` | info | [`resize_relative_to`](Project-Config-Fields.md#format-and-size) names a slot the set has no map in, or more than one, so `resize` was applied to the texture's own size. The message names the slot. | Add the map, pick a slot the set fills, or set `self`. |

## Cubemaps

| Code | Severity | Meaning | Fix |
|---|---|---|---|
| `CUBE-FACES` | error | A cube can't be built; the message names the fault and nothing is written ([causes](Cubemaps.md#ways-to-make-one)). | Fix the files or the layout. |
| `CUBE-NO-MIPS` | warning | A cube without mips ([why](Cubemaps.md#checks)). | Leave `mips.levels` at `full`. |

## Sets and suggestions

| Code | Severity | Meaning | Fix |
|---|---|---|---|
| `SET-MISSING-COMPANION` | info | A roughness bake lacks a usable normal, or its normal lacks a roughness companion. A lender skips the missing-roughness Info when its normal supplies a borrower with an eligible roughness member. Also raised for an `_msn` without `_s` (except Eye) or a `_flow` without `_n`. A roughness map whose [Variance bake](Texture-Packing.md#turning-it-on-or-off) is off raises neither this code nor the next two. <!-- D:R8,JS2,PU5 --> | Add the companion or ignore the Info. See [Variance and gloss bake](Texture-Packing.md#variance-and-gloss-bake). |
| `SET-COMPANION-DDS` | warning | The companion exists only as DDS, so there is no bake. | Supply the companion's original image. |
| `SET-SHARED-ROUGHNESS-NORMAL` | warning | The sets sharing this roughness map use different normals, or a set has no eligible normal Tessalith can verify. The roughness mips skip the variance bake. | Use the same normal in each set, or give each its own roughness map. |
| `SET-BAKE-RATIO` | warning | Tessalith no longer raises it. A size difference from the `_n` does not by itself prevent the variance bake. An `allow` list may still name it, so an older config keeps loading. | Nothing to fix; delete it from the list when you like. |
| `SET-EDIT-STALE` | info | A set edit or `set:` override names a set or file that doesn't exist. | Fix or remove it. |
| `SET-SLOT-BORROWED-UNUSED` | warning | A set borrows a slot and still has its own file for it. The file is written, but the set's PGPatcher entry or skin material uses the borrowed one. | See [Slot rows](GUI-Set-Editor.md#slot-rows) for what to change or mark as intended. |
| `SUG-LOW-CONFIDENCE` | blocking | A type or alpha meaning is unconfirmed. | Confirm it; High ones can be accepted in bulk. A lone file with an unknown suffix has no suggestion: [assign a type](Texture-Types.md#how-files-form-a-set). Acknowledging the code converts nothing that has no suggestion. On the command line: [CLI reference](CLI-Reference.md#why-you-usually-want---accept-suggestions-high). |
| `SUG-CONTRADICTION` | warning | The content contradicts the suffix. | Confirm or change the type. |

## Validation

The rules and thresholds are on [Validation and output](Validation-and-Output.md#what-is-checked).

| Code | Severity | Meaning | Fix |
|---|---|---|---|
| `VAL-HEADER` | error | The written header fails the header rules. Checking an existing cube DDS raises it too: [CLI reference](CLI-Reference.md#checking-cube-files). | Report it as a bug, or fix the cube. |
| `VAL-MIP-ERROR` | warning | A mip's PSNR is below 30 dB. | Check the source, raise the effort, or accept. |
| `VAL-ALPHA-GUARANTEE` | error | Decoded opaque alpha is below the encoder's guarantee. | Report it as a bug. |
| `VAL-COVERAGE` | warning | Cutout coverage drifted more than 2 points on a mip. | Adjust the threshold. |
| `VAL-M-COMPLEX-MARGIN` | warning | A complex `_m`'s smallest-mip alpha is 247/255 or more: within the margin below Community Shaders' 251/255 gate, or past it (complex off). | Adjust the height range. |
| `VAL-M-GRAYSCALE` | warning | A complex `_m`'s smallest mip is grey, so it reads as a plain env mask. | Check the channels. |
| `VAL-M-HEIGHT-CLIP` | warning | Large `_m` alpha areas with no parallax. | Remap the height. |
| `VAL-PGPATCHER-50` | warning | A plain `_m` with alpha is 50% or more non-white; PGPatcher would treat it as complex. | Use BC4, or turn channel guard A (`alpha.exact_opaque`) on. |
| `VAL-BC6H-PEAK` | warning | A BC6H texture's peak ratio is below 0.8. | Choose **Default** or **Max** for [BC6H peak preservation](Project-Config-Fields.md#encoder). |
| `VAL-GRASS-DETECT` | error | The decoded bottom-left texel fails the complex-grass corner check. During conversion, a failed BC7 corner gets a level 6 retry before validation. | Fix the source corner. |

## Encoders and output

| Code | Severity | Meaning | Fix |
|---|---|---|---|
| `ENC-WEIGHTS-IGNORED` | warning | `encoder.bc7_weights` has no effect: the format isn't BC7, or `encoder.perceptual` is on. | Remove `encoder.bc7_weights`, or turn perceptual off. |
| `ENC-BC1-WEIGHTS-IGNORED` | warning | `encoder.bc1_weights = "channel"` has no effect: the texture isn't a packed map of three or more channels (`_rmaos`, `_rfaos`, complex `_m`, generic data), the format isn't BC1 or BC3, `encoder.bc1_alpha` is on (BC1), or `encoder.perceptual` is on. The message names the first of these. Only `channel` raises it. The file is encoded without it. | Set `encoder.bc1_weights = "linear"` on the file, or turn off what the message names. |
| `OUT-UNKNOWN-EXISTING` | warning | An existing output with no manifest record was kept ([why](Validation-and-Output.md#files-tessalith-didnt-write)). | Overwrite it from the **Not written** list ([GUI](GUI-Review-and-Export.md#not-written)) or with `--overwrite-foreign` ([CLI](CLI-Reference.md#not-written)). |
| `OUT-CHANGED-EXISTING` | warning | An output with a manifest record was kept: its bytes are not the ones Tessalith recorded writing, it could not be read, or its record is older than the hash and does not hold the file's current size and date. The message gives the reason, such as "changed since Tessalith wrote it". <!-- D:LY6 --> | Overwrite it from the **Not written** list ([GUI](GUI-Review-and-Export.md#not-written)) or with `--overwrite-foreign` ([CLI](CLI-Reference.md#not-written)). If the reason is that it could not be read, restore read access and run again: Overwrite cannot write it. |
| `OUT-KEPT-OLDER-ENCODE` | info | Outputs written by an older encode version were kept. One line per run, with counts per format and texture type. | Add `--ev` to re-encode them, or `--ev --property <words>` for only some: [CLI reference](CLI-Reference.md#re-runs-and-if-changed). |
| `OUT-KEPT-LOWER-TARGET` | info | Outputs encoded at a higher quality target than the settings now ask for were kept. One line per run. | To use the lower target, run `sdc export` with `--on-existing reencode`. <!-- D:XA2 --> |

## Packing

| Code | Severity | Meaning | Fix |
|---|---|---|---|
| `PACK-DEFAULTED` | warning | A packed channel has no source and uses the neutral default. | Supply the map, set a fill, or accept. |
| `PACK-MISSING-SOURCE` | error | A group has some of the images for a packed map, but a channel has no source. | Add the named image or correct `from` in the type file. A scalar channel can also use a `neutral` byte. |
| `PACK-ALPHA-IGNORED` | info | A loose image for a group has varying alpha. Packing reads only its RGB channels. | To keep the alpha data, supply it as a separate greyscale image for a scalar channel. |
| `PACK-SIZE-MISMATCH` | error | Sources of one recipe, or an assigned helper and its target, have different aspect ratios. | Crop or resize the sources to one aspect ratio. |
| `PACK-SOURCE-RESIZED` | info | Sources of one aspect ratio and different sizes: each smaller one was enlarged to the largest. | Nothing; supply maps of one size for exact control. |
| `FILL-COLOUR-UPSCALED` | warning | A helper you assigned is larger than its colour map, so the colour map is enlarged to match. It gains no detail and the file grows. <!-- D:NS18 --> | Use a helper of the colour map's size. |
| `PACK-ALPHA-REPLACED` | warning | A hair flow is packed into a normal map whose alpha held a specular mask. The flow's green takes the mask's place in the written file. | Untick **Helper** on the `_flow` to keep the mask, or accept. |
| `PACK-CONFLICT` | warning | A pre-packed file and raw maps target one output; the pre-packed file wins by default. | Remove one side, or set `packing.prefer`. |
| `PACK-UNUSED-INPUT` | warning | A packing input isn't used by this set, for example when no recipe under the target reads it, or when the set's own `_f` is its PBR fuzz texture in place of a fuzz map. | Remove it, or change the set's shader, the file's type or the target. |
| `PACK-RECIPE-CONFLICT` | warning | The `_rfaos` and `_rmaos` keys of one set disagree on `packing.recipe`; the `_rfaos` entry wins. | Keep the recipe on one key. |
| `PACK-RECIPE-UNBUILDABLE` | warning | An `rfaos` recipe the set can't build; `_rmaos` was built ([recipes](Texture-Packing.md#packing-loose-maps)). | Add roughness, glossiness or AO, or drop the setting. |

## Shaders, skin and grass

| Code | Severity | Meaning | Fix |
|---|---|---|---|
| `SHADER-AUTO` | info | The set's shader was picked automatically, with the rule. | |
| `SHADER-UNAVAILABLE` | warning | The shader isn't available under the target; it fell back. | Change the shader or target. |
| `SHADER-EXTRA-MAP` | warning | A member the shader doesn't use; it still converts ([set shaders](Set-Shaders.md)). | |
| `SHADER-MISSING-MAP` | warning | A map the shader requires is missing. | Add it. |
| `SKIN-WET-GREY` | warning | A `skin_wet` source is grey. Community Shaders ignores a grey wet map, so that file isn't written; the set's other files are. | Supply a tangent normal with the wet mask in alpha. |
| `GRASS-SHAPE` | error | A `complex_grass` source isn't a power-of-two 1:2 image. | Supply e.g. 2048x4096. |
| `GRASS-TOP-OPAQUE` | warning | The top half is fully opaque: no cutout. | Check the alpha. |
| `GRASS-NORMALS` | warning | Under 99% of the bottom half is unit-length normals. | Check the bottom half is a normal map. |
| `GRASS-DETECT-SOURCE` | warning | A complex-grass source's bottom-left normal isn't unit length, so Community Shaders' detection test fails on the source. Tessalith renormalises the written file, so Community Shaders still reads it as grass, unless `mips.normal_base = keep`: then the file is written as it is and isn't read as grass. | Nothing, unless `mips.normal_base = keep`: then fix the corner texel. In the GUI it is a note while Tessalith renormalises the written file. With `keep` it is a problem with no fix button; **Mark as intended** clears it. <!-- D:JO15,JP6 --> |
| `PBR-GRASS-DETECT` | warning | A PBR grass albedo's bottom-left texel looks like a complex-grass normal, so Community Shaders' grass shadow pass would read it as complex grass and shadows won't match. | Change that texel. |

## Also export

Raised only by [Also export](Set-Shaders.md#also-export-as-vanilla-and-cm), from the GUI or `[export] also`.

| Code | Severity | Meaning | Fix |
|---|---|---|---|
| `DERIVE-DDS-SOURCE` | warning | A source the Vanilla or CM folder needs is a DDS, which is never re-encoded, so the set is skipped. | Supply the source image. |
| `DERIVE-NO-ALBEDO` | warning | The set has no albedo, so it gets no Vanilla diffuse and no CM diffuse. | Add the albedo. |
| `DERIVE-PATH-CONFLICT` | error | A derived output lands on another job's output. The other job is kept. | Rename or exclude one of the two. |
| `DERIVE-NOT-CONVERTED` | info | A set member has no role in the Vanilla or CM recipe, so it isn't converted there. | Nothing, if the file feeds no map. Otherwise fix the set's own skip or error row (`DERIVE-DDS-SOURCE`, `DERIVE-NO-ALBEDO`, a recipe error) or put the set back in the export. |
| `DERIVE-NIF-SUGGEST` | info | Suggested NIF glossiness, specular strength and whether to use the Environment Map shader. | Enter them in the NIF if you want them. |
| `ALSO-PHASE-FAILED` | error | The PBR, Vanilla or CM phase of an Also export stopped with an engine error. The phases after it did not run. | Read the message; fix and re-run. |

## Artist checks

The GUI raises these ([what each flags](Texture-Types.md#artist-checks)). They only warn.

| Code | Severity | Meaning | Fix |
|---|---|---|---|
| `CHK-GREEN-GUESS` | info | The normal map's slopes look like OpenGL green. | Set **Green direction** to OpenGL, or ignore. |
| `CHK-Z-SIGN` | warning | A normal map's blue channel points the wrong way. | Check the source. |
| `CHK-PARALLAX` | warning | A height map, judged against the set's neutral height (0.5, or 1.0 with a multilayer coat), uses little range, clips, is mostly white or is too steep. | Check the height map. |
| `CHK-PARALLAX-SCALE` | warning | A landscape set's displacement scale is more than 2x from the others. | Make the scales match. |
| `CHK-LOW-DETAIL` | warning | Full size adds little detail. | Set `resize = "half"` on the texture, or ignore. |

## Generated maps

These concern `*_generated.png` files you supply; Tessalith reads them as ordinary sources ([rules](Texture-Types.md#files-named-_generated)).

| Code | Severity | Meaning | Fix |
|---|---|---|---|
| `GEN-REPLACED` | info | A generated file was skipped on purpose because a real map for the same slot is in the set. | Nothing; the real map wins. Remove the generated file if you no longer want it. |
| `GEN-AO` | info | A packed `_rmaos` takes its blue channel from an `_ao_generated` file (replaces `PACK-DEFAULTED`). | Nothing; a baked AO is better if you have one. |
