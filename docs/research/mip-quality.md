# Mip filters and coverage ranking, measured on the decoded output

For modders and contributors weighing `mips.filter`, `mips.anti_ringing`, `mips.edge`, `mips.kaiser_width` and `mips.coverage_rank` on colour textures: how each one scores against box on the decoded DDS, on 252 colour textures and 500 cutouts. Measured 2026-11-27 with the release build of commit f971f99c (engine 3.2.0, BC7 on the AVX-512 path). Three later sections have their own date and build: [Kaiser speed](#kaiser-speed) (2026-11-28), [Kaiser on BC6H and RGBA16F](#kaiser-on-bc6h-and-rgba16f) (2026-11-29) and [Kaiser on alpha-weighted colour](#kaiser-on-alpha-weighted-colour) (2026-12-09, measured on an experiment branch and shipped in 3.5.0, Note NQ). The background reading on mip filters is in [Mipmap filters, normal maps and alpha coverage](mipmaps-and-alpha.md); the rulings are DECISIONS [Note LX](../../.claude/DECISIONS.md).

## The verdict

**No configuration won under the rule fixed before the run, on colour or on cutouts. No default changed:** box stays the mip filter for every texture type, the edge stays `wrap`, anti-ringing stays off and coverage ranking stays `box`.

The labels C1 to C7 are the candidate changes of the mip quality survey: C1 a sharper default filter for plain sRGB colour, C2 a better alpha ranking before the coverage fit, C3 tent by default on alpha-weighted colour, C4 the automatic edge, C5 the anti-ringing clamp, C6 and C7 two normal and gloss changes this run does not measure.

- **Sharper colour mips (C1).** `kaiser` with `mips.anti_ringing = true` is the only configuration that beat box in every view under both pixel filters (median Δ SSIMULACRA2 0.2424 to 1.112, every interval above 0, n 248). It still fails the guards: its frame-to-frame change (shimmer excess) is above box's in views 1 to 3, and its overshoot share is Kaiser's own, because that guard is taken before the clamp. Plain `kaiser` wins on most textures, but five of its eight intervals reach 0 or below. `tent` and `mitchell` fall behind box whenever pixels are box-filtered.
- **Anti-ringing (C5)** cuts the halo energy next to edges to about a third (`kaiser` 0.0007347 to `kaiser-ar` 0.0002329 at level 1, n 208). Against plain Kaiser its render-test cost sits in view 0, with gains in views 2 and 3 ([paired table](#what-anti-ringing-and-width-6-cost-in-the-render-test)). Against box, all 8 of `kaiser-ar`'s intervals lie above 0, against 3 of 8 for `kaiser`.
- **Automatic edge (C4)** keeps most of `clamp`'s border gain on atlases and `wrap`'s on tiling textures (border band, A). The render test shows nothing of it in views 0 and 1, which never reach an edge; in views 2 and 3 it changes the score of 108 and 126 of 248 textures against plain Kaiser (box pixel filter), but the median change against box stays within 0.01 of plain Kaiser's, so the rule's test does not decide it.
- **Tent coverage ranking (C2)** is worse than box ranking on cutouts: mask IoU drops at levels 1 and 2 and the alpha-tested render loses in views 1 to 3 (n 500), for box and tent RGB alike.

To reproduce the `kaiser-ar` comparison on your own textures, add this to your project's `sdc.toml`:

```toml
[defaults]
mips.filter = "kaiser"
```

Since 3.5 Kaiser is always clamped to its source footprint, so this is `kaiser-ar`; `mips.anti_ringing` does nothing.

Notice: under `[defaults]` a texture that can't use Kaiser (normals, data maps) keeps box and reports `CFG-FILTER-IGNORED`. This is data, not a recommendation: it fails the rule's shimmer guard (see [C: overshoot, halo and shimmer](#c-overshoot-halo-and-shimmer)).

## How it was measured

### The corpora

Two corpora were drawn once, with a fixed seed, and copied to a bench folder outside the repo. Each has its own `sdc.toml` that pins every file's sub-type (and, for cutouts, its alpha policy), and the copies were planned again with no `--set`: an entry that changed sub-type or stopped being ready would have been dropped (0 on colour, 0 on cutouts).

- **Colour (252 textures, all from the 10,000-image corpus, T10K).** Ready sRGB colour that Kaiser is allowed on: not alpha-weighted, not HDR, not packed, derived, cube, filled, baked or complex grass, and a power of two on both axes (so no resize runs and mip 0 does not depend on the filter). At most 40 per sub-type, picked by seed. Classes come from path tokens: `tiling` (a token is `landscape`), `atlas` (a token starts with `armor`, `armour`, `clothes`, `actors` or `weapons`), else `other`.
- **Cutouts (500 textures, four sources).** Colour sub-types whose alpha comes from the mesh, sRGB, with near-binary alpha (at least 90 % of texels at 5 or below, or 250 or above) that passes 2 % to 98 % of texels at the threshold, and a power of two. Classes: `hair` (a token ends with `hair` and not `chair`), `foliage` (a token starts with plant, tree, grass, leaf, leaves, bush, shrub, fern, vine, ivy, flora, foliage or branch), else `other`. T10K and the MO2 fill take at most 200 per class; the two hair sources add to `hair` under their own caps of 300 and 150.

Colour corpus:

| class | sub-type | source | n |
|---|---|---|---|
| atlas | `diffuse` | t10k | 26 |
| atlas | `glow` | t10k | 6 |
| atlas | `pbr_albedo` | t10k | 18 |
| atlas | `pbr_emissive` | t10k | 11 |
| atlas | `pbr_fuzz` | t10k | 38 |
| atlas | `pbr_subsurface` | t10k | 11 |
| other | `diffuse` | t10k | 14 |
| other | `glow` | t10k | 2 |
| other | `pbr_albedo` | t10k | 22 |
| other | `pbr_emissive` | t10k | 29 |
| other | `pbr_fuzz` | t10k | 2 |
| other | `pbr_subsurface` | t10k | 27 |
| other | `ui_sky` | t10k | 4 |
| tiling | `landscape_diffuse` | t10k | 40 |
| tiling | `pbr_subsurface` | t10k | 2 |
| **all** | | | **252** (atlas 110, other 100, tiling 42) |

The cutout corpus has four sources, because T10K alone had too few hair and foliage candidates (before the cap: foliage 14, other 347; no hair at all). The MO2 source was used for `hair` and `foliage` only, and the two hair sources for `hair` only, so a class mixes sub-types by source: every hair entry is `diffuse`, foliage is mostly `pbr_albedo` from MO2 meshes.

| class | sub-type | source | n |
|---|---|---|---|
| foliage | `diffuse` | mo2 | 5 |
| foliage | `diffuse` | t10k | 1 |
| foliage | `pbr_albedo` | mo2 | 42 |
| foliage | `pbr_albedo` | t10k | 13 |
| hair | `diffuse` | hair-atlas | 36 |
| hair | `diffuse` | hair-lib | 151 |
| hair | `diffuse` | mo2 | 52 |
| other | `diffuse` | t10k | 25 |
| other | `pbr_albedo` | t10k | 175 |
| **all** | | | **500** (foliage 61, hair 239, other 200) |

| source | what it is | entries | dropped, by reason |
|---|---|---|---|
| t10k | the 10,000-image corpus, cutout candidates by their own alpha | 214 | none |
| mo2 | loose textures whose meshes in the owner's MO2 instance alpha-test them (policy and threshold from the mesh) | 99 | not a power of two 782, alpha not a near-binary cutout 174, not a mesh-alpha colour sub-type 94, not ready 52 |
| hair-lib | a library of hair DDS textures, at most 300, spread over its sub-folders | 151 | alpha not a near-binary cutout 6204, not ready 2 |
| hair-atlas | the owner's hair-card atlases (lossless PNG), at most 150, spread over their sub-folders | 36 | alpha not a near-binary cutout 2076, not ready 108, not a power of two 77, not a mesh-alpha colour sub-type 72 |

Notice: most hair textures in the two hair sources have soft alpha, so the near-binary rule kept only the cutout-like ones (2 of the hair-lib source's 6 sub-folders gave any; 12 of the hair-atlas source's 32 sub-folders gave any). Hair here means near-binary hair, not hair in general. The MO2 walk also hit 1 mesh it could not parse.

### The configurations

Every configuration converted the whole corpus with `sdc convert --recursive --accept-suggestions high` and its own `--set` values, under an empty user folder (no user config or preset read; three help and version calls ran under the real user folder and wrote nothing).

| Corpus | Name | `--set` |
|---|---|---|
| Colour | `box` (reference) | `mips.filter=box` |
| Colour | `tent` | `mips.filter=tent` |
| Colour | `mitchell` | `mips.filter=mitchell` |
| Colour | `kaiser` | `mips.filter=kaiser` (width 3, NVTT's taps) |
| Colour | `mitchell-ar` | `mips.filter=mitchell`, `mips.anti_ringing=true` |
| Colour | `kaiser-ar` | `mips.filter=kaiser`, `mips.anti_ringing=true` |
| Colour | `kaiser-clamp` | `mips.filter=kaiser`, `mips.edge=clamp` |
| Colour | `kaiser-auto` | `mips.filter=kaiser`, `mips.edge=auto` |
| Colour | `kaiser-w6` | `mips.filter=kaiser`, `mips.kaiser_width=6` |
| Colour | `kaiser-w6-ar` | `mips.filter=kaiser`, `mips.kaiser_width=6`, `mips.anti_ringing=true` |
| Cutout | `box` (reference) | `mips.filter=box` |
| Cutout | `box-rank` | `mips.filter=box`, `mips.coverage_rank=tent` |
| Cutout | `tent` (reference for `tent-rank`) | `mips.filter=tent` |
| Cutout | `tent-rank` | `mips.filter=tent`, `mips.coverage_rank=tent` |

The cutout runs pass no `alpha.policy`: a command-line `--set` ranks above the `[files]` pins and would override each MO2 entry's own policy. Mitchell and Kaiser are not cutout cells, because on alpha-weighted colour they fall back to box.

Controls, all passed:
- `tent` with `mips.anti_ringing=true` wrote the same bytes as `tent` on all 252 colour files (anti-ringing reads only Mitchell and Kaiser).
- Each opt-in changed the DDS bytes of scored textures: `kaiser-ar` against `kaiser` on 231 of 252; `kaiser-clamp` against `kaiser` on 228 of 252; `kaiser-w6` against `kaiser` on 231 of 252; `kaiser-w6-ar` against `kaiser-w6` on 231 of 252; `kaiser-auto` against `kaiser` on 130 of 252; `mitchell-ar` against `mitchell` on 231 of 252; `box-rank` against `box` on 500 of 500; `tent-rank` against `tent` on 500 of 500. The colour outputs that never changed include the four one-level `ui_sky` textures.
- No texture was skipped (0 colour and 0 cutout skips), so there was no rebuild mismatch and no mip 0 that differs between configurations, and every BC7 rebuild check ran (0 ISA skips). SSIMULACRA2 scored every pair it was given: 29760 of 29760 colour pairs and 16000 of 16000 cutout pairs.

### The metrics

Each texture's decoded DDS levels 1 to 4 are scored. SSIMULACRA2 needs at least 8x8, so a smaller image gets PSNR only.

- **B, the render test (decides).** Four views map screen pixels to texture coordinates, each centred on the texture. The candidate is GPU-style trilinear sampling of the decoded chain with wrap addressing (decoded to linear first on an `_SRGB` DDS, filtered as stored on a UNORM one). The reference is mip 0 before quantisation, 16x16 bilinear supersamples per pixel, under two pixel filters: a box over the pixel and a Gaussian (σ 0.5 px, cut at 1.5 px). The box pixel filter mildly favours box mips, so both are reported. The screen is 16 to 128 px. Scores: SSIMULACRA2 and PSNR per view and pixel filter. On cutouts both images are alpha-tested per sample at the texture's threshold over a linear 0.18 grey background, so one image holds silhouette and colour (the "composite").
- **A, distance to a Lanczos-8 resample.** Each level against an f64 Lanczos-8 resample of mip 0 in linear light, made once with wrap edges and once with clamp edges: PSNR against the wrap reference, SSIMULACRA2 of the same pair, and PSNR on the border band (texels within 3 of an edge) against each reference. It favours windowed-sinc filters by construction, so it cannot decide alone. Colour corpus only.
- **C, guards with no reference.** Overshoot share: the share of texels whose float resample of mip 0, with the configuration's filter and edge, leaves [0, 1] (box and tent are 0 by construction; measured without the anti-ringing clamp). Halo energy: next to edges (within 3 texels of a texel whose footprint spans more than 0.1), the mean amount by which the decoded level leaves the min and max of its own footprint in mip 0, in linear light; this includes the encoder's error, and tent's taps reach past the footprint. Shimmer excess: frame-to-frame flicker over four sub-pixel offsets, candidate minus the box-pixel reference.
- **Alpha (cutouts).** Mask IoU of each level's pass mask against mip 0's mask area-averaged to that level; the absolute bilinear coverage error (4x4 bilinear samples per texel against mip 0's coverage); the per-tile coverage error (8x8 tiles against the same region of mip 0).

| View (report index) | Scale across, down | Rotation | LOD λ | Screen size at 1024² |
|---|---|---|---|---|
| 0 | 2^1.25, 2^1.25 | 0.31 rad | 1.25 | 128 px |
| 1 | 2^2.5, 2^2.5 | 0.31 rad | 2.5 | 128 px |
| 2 | 2^1.5, 2^3.5 | 0.31 rad | 3.5 (4:1 anisotropic) | 90 px |
| 3 | 2^3.75, 2^3.75 | 0.77 rad | 3.75 | 76 px |

Notice: views 0 and 1 cover only the middle of a 1024² texture, so they never reach its edges. The edge mode can only show in views 2 and 3 and in A's border band.

### The decision rule, fixed before the run

The rule was written to the run folder before the first conversion, as data the summary reads (SHA-256 of the colour rule `fb8cc0402b40179b984fcd3243520c07ac8e7a1fc6cd0c2b76417d90b45279ab`, of the cutout rule `990b6949c9a58c1a6ba13d9b43357a2e5569598e3c6216af970bb3431e1318fc`), and nothing edited it after. Δ is configuration minus the named reference per texture; the interval is the 95 % t-interval of the mean Δ; a comparison uses only the textures both sides scored (n), and fewer than 2 gives "insufficient", which is not a pass.

- **Guards (colour).** At each of levels 1 to 4, the median halo energy and the median overshoot share are at most `mitchell`'s + 1e-6; in each view, the median shimmer excess is at most `box`'s + 1e-6.
- **Win on colour (against `box`).** B: in every view, for both pixel filters, the median Δ SSIMULACRA2 is above 0.005 and the interval lies wholly above 0. A: at levels 1 and 2, the interval of Δ PSNR does not lie wholly below 0. And the guards pass.
- **Win on cutouts (`box-rank` against `box`, `tent-rank` against `tent`).** At levels 1 and 2, the median Δ IoU is above 1e-4 with the interval wholly above 0; and in every view, for both pixel filters, the composite SSIMULACRA2 interval does not lie wholly below 0.

`mitchell` passes its own halo and overshoot guards by definition, so the rule holds no such comparison for it.

### What the render does not model

- Real shaders: no lighting, normal maps, specular or fog; the render samples one texture flat on screen.
- Mesh UVs: the views are affine maps of the whole texture, so atlas islands, UV seams and padding are not seen as the game sees them.
- Anisotropic filtering: view 2 is 4:1 anisotropic and is sampled trilinear at the larger scale, as with anisotropic filtering off.

## Results on colour

### B: the render test

Median Δ SSIMULACRA2 against `box` per view and pixel filter (positive is better than box; n is the number of textures in each pair):

| configuration | n | box px, view 0 | view 1 | view 2 | view 3 | Gaussian px, view 0 | view 1 | view 2 | view 3 |
|---|---|---|---|---|---|---|---|---|---|
| `tent` | 248 | -2.543 | -2.575 | -2.627 | -1.225 | 0.2468 | 0 | -2.176 | 0.191 |
| `mitchell` | 248 | -1.081 | -1.295 | -1.732 | -0.6431 | 1.002 | 0.4 | -1.261 | 0.4575 |
| `kaiser` | 248 | 0.5895 | 1.127 | 0.7569 | 0.4976 | 0.4503 | 0.2294 | 0.7616 | 0.06365 |
| `mitchell-ar` | 248 | -1.023 | -1.387 | -1.634 | -0.6387 | 0.269 | 0.0627 | -1.243 | 0.3002 |
| `kaiser-ar` | 248 | 0.4304 | 1.112 | 0.8441 | 0.6565 | 0.2531 | 0.3868 | 0.8556 | 0.2424 |
| `kaiser-clamp` | 248 | 0.5895 | 1.127 | 0.7638 | 0.5146 | 0.4503 | 0.2294 | 0.7117 | 0.03075 |
| `kaiser-auto` | 248 | 0.5895 | 1.127 | 0.7662 | 0.4952 | 0.4503 | 0.2294 | 0.7104 | 0.0313 |
| `kaiser-w6` | 248 | 0.7414 | 0.9756 | 0.9326 | 0.2921 | 0 | -0.02575 | 0.7747 | -0.341 |
| `kaiser-w6-ar` | 248 | 0.6276 | 1.344 | 1.113 | 0.7028 | 0.084 | 0.1615 | 1.003 | 0 |

- **Kaiser at width 3 wins on most textures.** Its median is positive in all 8 cells and it wins on 131 to 169 of 248 textures, but a tail of losses pulls the mean down, so the interval reaches 0 or below in views 2 and 3 (box pixel filter) and views 1 to 3 (Gaussian). With anti-ringing (`kaiser-ar`) every interval lies above 0.
- **Width 6 sharpens the wins and the losses.** `kaiser-w6` (anti-ringing off) has positive medians in 5 of 8 cells, but its means are negative in all 8 and its intervals reach well below 0. `kaiser-w6-ar` has a positive mean against box in 7 of 8 cells (the exception is Gaussian view 3). It passes all four views under the box pixel filter, and three of its four Gaussian intervals reach 0 or below.
- **Tent and Mitchell (with or without anti-ringing) depend on the pixel filter.** Under the box pixel filter their medians are negative in every view. Under the Gaussian their intervals lie above 0 in views 0, 1 and 3 (tent's view 1 median is 0) and below 0 in view 2, the 4:1 anisotropic one. Read the two pixel filters together.
- **The edge settings change only views 2 and 3.** `kaiser-clamp` and `kaiser-auto` are identical to `kaiser` in views 0 and 1, which never reach the edges of a 1024² texture.

Box pixel filter, every view:

| configuration | view | n | mean change | 95 % interval | median change | wins | losses | ties | median score | box median score |
|---|---|---|---|---|---|---|---|---|---|---|
| `tent` | 0 | 248 | -1.944 | -2.634 to -1.254 | -2.543 | 24 | 196 | 28 | 83.57 | 86.82 |
| `tent` | 1 | 248 | -2.394 | -2.751 to -2.036 | -2.575 | 12 | 219 | 17 | 78.68 | 82.11 |
| `tent` | 2 | 248 | -3.202 | -3.567 to -2.836 | -2.627 | 5 | 221 | 22 | 67.13 | 71.28 |
| `tent` | 3 | 248 | -1.599 | -1.846 to -1.352 | -1.225 | 18 | 212 | 18 | 84.01 | 85.81 |
| `mitchell` | 0 | 248 | -0.607 | -1.29 to 0.07624 | -1.081 | 38 | 181 | 29 | 84.92 | 86.82 |
| `mitchell` | 1 | 248 | -1.311 | -1.651 to -0.9714 | -1.295 | 25 | 206 | 17 | 79.97 | 82.11 |
| `mitchell` | 2 | 248 | -2.383 | -2.722 to -2.045 | -1.732 | 8 | 217 | 23 | 68.44 | 71.28 |
| `mitchell` | 3 | 248 | -1.064 | -1.289 to -0.8377 | -0.6431 | 38 | 192 | 18 | 84.59 | 85.81 |
| `kaiser` | 0 | 248 | 0.9447 | 0.1839 to 1.706 | 0.5895 | 169 | 50 | 29 | 87.82 | 86.82 |
| `kaiser` | 1 | 248 | 0.6941 | 0.274 to 1.114 | 1.127 | 165 | 64 | 19 | 83.82 | 82.11 |
| `kaiser` | 2 | 248 | 0.06588 | -0.3671 to 0.4989 | 0.7569 | 163 | 64 | 21 | 72.73 | 71.28 |
| `kaiser` | 3 | 248 | 0.1007 | -0.1893 to 0.3908 | 0.4976 | 160 | 70 | 18 | 85.97 | 85.81 |
| `mitchell-ar` | 0 | 248 | -1.53 | -1.841 to -1.218 | -1.023 | 23 | 198 | 27 | 85.27 | 86.82 |
| `mitchell-ar` | 1 | 248 | -1.581 | -1.775 to -1.387 | -1.387 | 15 | 216 | 17 | 80.21 | 82.11 |
| `mitchell-ar` | 2 | 248 | -2.045 | -2.308 to -1.783 | -1.634 | 6 | 219 | 23 | 68.84 | 71.28 |
| `mitchell-ar` | 3 | 248 | -1.031 | -1.228 to -0.8337 | -0.6387 | 33 | 196 | 19 | 84.8 | 85.81 |
| `kaiser-ar` | 0 | 248 | 0.3576 | 0.1289 to 0.5862 | 0.4304 | 166 | 55 | 27 | 87.9 | 86.82 |
| `kaiser-ar` | 1 | 248 | 1.023 | 0.8157 to 1.231 | 1.112 | 184 | 46 | 18 | 83.64 | 82.11 |
| `kaiser-ar` | 2 | 248 | 0.7336 | 0.4857 to 0.9815 | 0.8441 | 181 | 44 | 23 | 73.16 | 71.28 |
| `kaiser-ar` | 3 | 248 | 0.5314 | 0.3394 to 0.7235 | 0.6565 | 185 | 42 | 21 | 86.36 | 85.81 |
| `kaiser-clamp` | 0 | 248 | 0.9447 | 0.1839 to 1.706 | 0.5895 | 169 | 50 | 29 | 87.82 | 86.82 |
| `kaiser-clamp` | 1 | 248 | 0.6941 | 0.274 to 1.114 | 1.127 | 165 | 64 | 19 | 83.82 | 82.11 |
| `kaiser-clamp` | 2 | 248 | 0.1729 | -0.2406 to 0.5865 | 0.7638 | 167 | 60 | 21 | 73.04 | 71.28 |
| `kaiser-clamp` | 3 | 248 | 0.1428 | -0.1426 to 0.4282 | 0.5146 | 162 | 67 | 19 | 85.8 | 85.81 |
| `kaiser-auto` | 0 | 248 | 0.9447 | 0.1839 to 1.706 | 0.5895 | 169 | 50 | 29 | 87.82 | 86.82 |
| `kaiser-auto` | 1 | 248 | 0.6941 | 0.274 to 1.114 | 1.127 | 165 | 64 | 19 | 83.82 | 82.11 |
| `kaiser-auto` | 2 | 248 | 0.1668 | -0.2532 to 0.5868 | 0.7662 | 168 | 59 | 21 | 73.04 | 71.28 |
| `kaiser-auto` | 3 | 248 | 0.1448 | -0.1411 to 0.4308 | 0.4952 | 161 | 68 | 19 | 85.8 | 85.81 |
| `kaiser-w6` | 0 | 248 | -0.09314 | -1.033 to 0.847 | 0.7414 | 163 | 59 | 26 | 88.26 | 86.82 |
| `kaiser-w6` | 1 | 248 | -0.4244 | -1.122 to 0.2736 | 0.9756 | 154 | 76 | 18 | 83.51 | 82.11 |
| `kaiser-w6` | 2 | 248 | -0.628 | -1.398 to 0.1422 | 0.9326 | 158 | 70 | 20 | 72.72 | 71.28 |
| `kaiser-w6` | 3 | 248 | -0.8357 | -1.411 to -0.2602 | 0.2921 | 140 | 90 | 18 | 85.52 | 85.81 |
| `kaiser-w6-ar` | 0 | 248 | 0.5393 | 0.3034 to 0.7752 | 0.6276 | 169 | 53 | 26 | 88.38 | 86.82 |
| `kaiser-w6-ar` | 1 | 248 | 1.203 | 0.9628 to 1.443 | 1.344 | 187 | 43 | 18 | 83.8 | 82.11 |
| `kaiser-w6-ar` | 2 | 248 | 0.9602 | 0.6552 to 1.265 | 1.113 | 186 | 39 | 23 | 73.24 | 71.28 |
| `kaiser-w6-ar` | 3 | 248 | 0.4126 | 0.1665 to 0.6588 | 0.7028 | 179 | 51 | 18 | 86.28 | 85.81 |

Gaussian pixel filter, every view:

| configuration | view | n | mean change | 95 % interval | median change | wins | losses | ties | median score | box median score |
|---|---|---|---|---|---|---|---|---|---|---|
| `tent` | 0 | 248 | 2.097 | 1.268 to 2.926 | 0.2468 | 137 | 83 | 28 | 91.84 | 91.65 |
| `tent` | 1 | 248 | 0.7204 | 0.2359 to 1.205 | 0 | 116 | 115 | 17 | 89.79 | 89.6 |
| `tent` | 2 | 248 | -2.597 | -2.937 to -2.257 | -2.176 | 14 | 211 | 23 | 73.81 | 76.84 |
| `tent` | 3 | 248 | 0.6484 | 0.3666 to 0.9302 | 0.191 | 143 | 86 | 19 | 91.22 | 91.2 |
| `mitchell` | 0 | 248 | 2.756 | 1.924 to 3.589 | 1.002 | 169 | 52 | 27 | 92.83 | 91.65 |
| `mitchell` | 1 | 248 | 1.405 | 0.9265 to 1.883 | 0.4 | 146 | 84 | 18 | 90.8 | 89.6 |
| `mitchell` | 2 | 248 | -1.829 | -2.145 to -1.513 | -1.261 | 24 | 202 | 22 | 74.71 | 76.84 |
| `mitchell` | 3 | 248 | 0.9864 | 0.7275 to 1.245 | 0.4575 | 169 | 60 | 19 | 91.56 | 91.2 |
| `kaiser` | 0 | 248 | 1.592 | 0.7043 to 2.481 | 0.4503 | 168 | 53 | 27 | 92.55 | 91.65 |
| `kaiser` | 1 | 248 | 0.2652 | -0.2375 to 0.7679 | 0.2294 | 141 | 89 | 18 | 90.84 | 89.6 |
| `kaiser` | 2 | 248 | 0.0614 | -0.3776 to 0.5004 | 0.7616 | 167 | 60 | 21 | 78.27 | 76.84 |
| `kaiser` | 3 | 248 | -0.3221 | -0.6416 to -0.002568 | 0.06365 | 131 | 98 | 19 | 90.8 | 91.2 |
| `mitchell-ar` | 0 | 248 | 0.5776 | 0.1849 to 0.9703 | 0.269 | 151 | 70 | 27 | 92.64 | 91.65 |
| `mitchell-ar` | 1 | 248 | 0.5533 | 0.2602 to 0.8463 | 0.0627 | 129 | 101 | 18 | 90.69 | 89.6 |
| `mitchell-ar` | 2 | 248 | -1.702 | -1.968 to -1.436 | -1.243 | 17 | 208 | 23 | 74.84 | 76.84 |
| `mitchell-ar` | 3 | 248 | 0.5109 | 0.317 to 0.7048 | 0.3002 | 150 | 79 | 19 | 91.46 | 91.2 |
| `kaiser-ar` | 0 | 248 | 0.5565 | 0.2875 to 0.8256 | 0.2531 | 166 | 54 | 28 | 92.6 | 91.65 |
| `kaiser-ar` | 1 | 248 | 0.7133 | 0.4914 to 0.9352 | 0.3868 | 163 | 66 | 19 | 90.98 | 89.6 |
| `kaiser-ar` | 2 | 248 | 0.6998 | 0.4486 to 0.9511 | 0.8556 | 185 | 41 | 22 | 78.06 | 76.84 |
| `kaiser-ar` | 3 | 248 | 0.1997 | 0.007192 to 0.3923 | 0.2424 | 153 | 76 | 19 | 91.69 | 91.2 |
| `kaiser-clamp` | 0 | 248 | 1.592 | 0.7043 to 2.481 | 0.4503 | 168 | 53 | 27 | 92.55 | 91.65 |
| `kaiser-clamp` | 1 | 248 | 0.2652 | -0.2375 to 0.7679 | 0.2294 | 141 | 89 | 18 | 90.84 | 89.6 |
| `kaiser-clamp` | 2 | 248 | 0.06316 | -0.3684 to 0.4947 | 0.7117 | 168 | 59 | 21 | 78.27 | 76.84 |
| `kaiser-clamp` | 3 | 248 | -0.4249 | -0.7399 to -0.11 | 0.03075 | 128 | 101 | 19 | 90.85 | 91.2 |
| `kaiser-auto` | 0 | 248 | 1.592 | 0.7043 to 2.481 | 0.4503 | 168 | 53 | 27 | 92.55 | 91.65 |
| `kaiser-auto` | 1 | 248 | 0.2652 | -0.2375 to 0.7679 | 0.2294 | 141 | 89 | 18 | 90.84 | 89.6 |
| `kaiser-auto` | 2 | 248 | 0.05379 | -0.3854 to 0.4929 | 0.7104 | 168 | 59 | 21 | 78.27 | 76.84 |
| `kaiser-auto` | 3 | 248 | -0.4234 | -0.7391 to -0.1076 | 0.0313 | 128 | 101 | 19 | 90.85 | 91.2 |
| `kaiser-w6` | 0 | 248 | -0.6121 | -1.681 to 0.4568 | 0 | 113 | 108 | 27 | 91.66 | 91.65 |
| `kaiser-w6` | 1 | 248 | -2.163 | -2.962 to -1.363 | -0.02575 | 104 | 125 | 19 | 89.17 | 89.6 |
| `kaiser-w6` | 2 | 248 | -0.9185 | -1.724 to -0.1128 | 0.7747 | 156 | 72 | 20 | 78.4 | 76.84 |
| `kaiser-w6` | 3 | 248 | -2.133 | -2.78 to -1.486 | -0.341 | 88 | 142 | 18 | 89.76 | 91.2 |
| `kaiser-w6-ar` | 0 | 248 | 0.06764 | -0.1735 to 0.3088 | 0.084 | 132 | 90 | 26 | 92.04 | 91.65 |
| `kaiser-w6-ar` | 1 | 248 | 0.09332 | -0.1322 to 0.3189 | 0.1615 | 143 | 87 | 18 | 90.08 | 89.6 |
| `kaiser-w6-ar` | 2 | 248 | 0.7856 | 0.4756 to 1.096 | 1.003 | 182 | 44 | 22 | 78.55 | 76.84 |
| `kaiser-w6-ar` | 3 | 248 | -0.4253 | -0.6857 to -0.1649 | 0 | 115 | 111 | 22 | 91.09 | 91.2 |

### A: distance to the Lanczos-8 reference

| configuration | level | n | mean change (dB) | 95 % interval | median change | wins | losses | ties |
|---|---|---|---|---|---|---|---|---|
| `tent` | 1 | 248 | -1.399 | -1.648 to -1.149 | -1.376 | 45 | 186 | 17 |
| `tent` | 2 | 248 | -0.7247 | -0.8995 to -0.55 | -0.8158 | 53 | 177 | 18 |
| `tent` | 3 | 248 | -0.3877 | -1.141 to 0.3654 | -0.6463 | 40 | 191 | 17 |
| `tent` | 4 | 248 | -0.6688 | -0.7959 to -0.5416 | -0.6709 | 42 | 187 | 19 |
| `mitchell` | 1 | 248 | -0.4385 | -0.6471 to -0.2299 | -0.3371 | 77 | 152 | 19 |
| `mitchell` | 2 | 248 | -0.03916 | -0.2011 to 0.1228 | -0.08105 | 97 | 133 | 18 |
| `mitchell` | 3 | 248 | 0.2271 | -0.5188 to 0.973 | -0.04709 | 101 | 129 | 18 |
| `mitchell` | 4 | 248 | -0.07845 | -0.196 to 0.03906 | -0.0871 | 94 | 136 | 18 |
| `kaiser` | 1 | 248 | 3.028 | 2.808 to 3.248 | 3.281 | 231 | 0 | 17 |
| `kaiser` | 2 | 248 | 3.847 | 3.62 to 4.074 | 4.208 | 231 | 0 | 17 |
| `kaiser` | 3 | 248 | 4.418 | 3.682 to 5.154 | 4.417 | 231 | 0 | 17 |
| `kaiser` | 4 | 248 | 4.132 | 3.897 to 4.366 | 4.445 | 230 | 0 | 18 |
| `mitchell-ar` | 1 | 248 | -0.5134 | -0.6704 to -0.3564 | -0.1064 | 85 | 144 | 19 |
| `mitchell-ar` | 2 | 248 | -0.2618 | -0.3746 to -0.149 | -0.139 | 95 | 135 | 18 |
| `mitchell-ar` | 3 | 248 | 0.105 | -0.6368 to 0.8469 | -0.1175 | 84 | 146 | 18 |
| `mitchell-ar` | 4 | 248 | -0.1446 | -0.2469 to -0.04238 | -0.1886 | 83 | 146 | 19 |
| `kaiser-ar` | 1 | 248 | 1.567 | 1.403 to 1.732 | 1.273 | 231 | 0 | 17 |
| `kaiser-ar` | 2 | 248 | 2.327 | 2.123 to 2.531 | 2.048 | 231 | 0 | 17 |
| `kaiser-ar` | 3 | 248 | 3.064 | 2.32 to 3.808 | 2.808 | 231 | 0 | 17 |
| `kaiser-ar` | 4 | 248 | 2.957 | 2.721 to 3.192 | 2.923 | 230 | 0 | 18 |
| `kaiser-clamp` | 1 | 248 | 2.839 | 2.627 to 3.052 | 3.15 | 231 | 0 | 17 |
| `kaiser-clamp` | 2 | 248 | 3.505 | 3.293 to 3.718 | 3.863 | 231 | 0 | 17 |
| `kaiser-clamp` | 3 | 248 | 3.908 | 3.173 to 4.643 | 3.906 | 231 | 0 | 17 |
| `kaiser-clamp` | 4 | 248 | 3.57 | 3.357 to 3.783 | 3.729 | 230 | 0 | 18 |
| `kaiser-auto` | 1 | 248 | 2.845 | 2.632 to 3.057 | 3.15 | 231 | 0 | 17 |
| `kaiser-auto` | 2 | 248 | 3.522 | 3.307 to 3.736 | 3.893 | 231 | 0 | 17 |
| `kaiser-auto` | 3 | 248 | 3.942 | 3.206 to 4.678 | 3.983 | 231 | 0 | 17 |
| `kaiser-auto` | 4 | 248 | 3.635 | 3.417 to 3.852 | 3.81 | 230 | 0 | 18 |
| `kaiser-w6` | 1 | 248 | 5.975 | 5.551 to 6.4 | 6.523 | 229 | 2 | 17 |
| `kaiser-w6` | 2 | 248 | 7.226 | 6.753 to 7.699 | 7.847 | 231 | 0 | 17 |
| `kaiser-w6` | 3 | 248 | 7.903 | 7.075 to 8.731 | 7.985 | 231 | 0 | 17 |
| `kaiser-w6` | 4 | 248 | 7.832 | 7.317 to 8.347 | 8.275 | 230 | 0 | 18 |
| `kaiser-w6-ar` | 1 | 248 | 2.418 | 2.178 to 2.658 | 2.18 | 230 | 1 | 17 |
| `kaiser-w6-ar` | 2 | 248 | 3.424 | 3.101 to 3.748 | 2.92 | 231 | 0 | 17 |
| `kaiser-w6-ar` | 3 | 248 | 4.378 | 3.59 to 5.166 | 3.864 | 231 | 0 | 17 |
| `kaiser-w6-ar` | 4 | 248 | 4.531 | 4.126 to 4.937 | 4.078 | 230 | 0 | 18 |

Every Kaiser setting is closer to the Lanczos-8 reference than box at every level, and `tent` is further from it; `mitchell` is within about half a dB of box. This is expected: A's reference is itself a windowed sinc, so it rewards Kaiser by construction and punishes the anti-ringing clamp (`kaiser-ar` gains less than `kaiser`). It is a sanity check here, not a deciding metric.

Border band (texels within 3 of an edge), by class, for the three Kaiser edge settings:

| configuration | class | level | reference edge | n | mean change (dB) | 95 % interval | median change |
|---|---|---|---|---|---|---|---|
| `kaiser` | atlas | 1 | wrap | 110 | 4.916 | 3.723 to 6.11 | 4.14 |
| `kaiser` | atlas | 1 | clamp | 110 | -1.502 | -3.022 to 0.0184 | 0 |
| `kaiser` | atlas | 2 | wrap | 110 | 5.194 | 4.337 to 6.052 | 4.579 |
| `kaiser` | atlas | 2 | clamp | 110 | -1.356 | -2.382 to -0.3305 | 0 |
| `kaiser` | other | 1 | wrap | 96 | 2.92 | 2.4 to 3.44 | 2.55 |
| `kaiser` | other | 1 | clamp | 96 | -0.8704 | -1.879 to 0.1384 | 0.002844 |
| `kaiser` | other | 2 | wrap | 96 | 3.873 | 3.291 to 4.456 | 4.073 |
| `kaiser` | other | 2 | clamp | 96 | 0.7413 | -0.08843 to 1.571 | 1.016 |
| `kaiser` | tiling | 1 | wrap | 42 | 3.737 | 3.29 to 4.184 | 3.558 |
| `kaiser` | tiling | 1 | clamp | 42 | 2.882 | 2.217 to 3.546 | 3.131 |
| `kaiser` | tiling | 2 | wrap | 42 | 4.11 | 3.555 to 4.665 | 4.101 |
| `kaiser` | tiling | 2 | clamp | 42 | 3.336 | 2.76 to 3.912 | 3.113 |
| `kaiser-clamp` | atlas | 1 | wrap | 110 | 1.835 | 0.7912 to 2.879 | 1.042 |
| `kaiser-clamp` | atlas | 1 | clamp | 110 | 3.488 | 2.414 to 4.563 | 3.168 |
| `kaiser-clamp` | atlas | 2 | wrap | 110 | 1.483 | 1.203 to 1.764 | 0.9174 |
| `kaiser-clamp` | atlas | 2 | clamp | 110 | 3.265 | 2.822 to 3.708 | 3.835 |
| `kaiser-clamp` | other | 1 | wrap | 96 | 1.418 | 1.111 to 1.725 | 1.031 |
| `kaiser-clamp` | other | 1 | clamp | 96 | 2.062 | 1.695 to 2.429 | 1.875 |
| `kaiser-clamp` | other | 2 | wrap | 96 | 1.951 | 1.584 to 2.319 | 1.575 |
| `kaiser-clamp` | other | 2 | clamp | 96 | 3.153 | 2.679 to 3.627 | 3.276 |
| `kaiser-clamp` | tiling | 1 | wrap | 42 | 3.075 | 2.689 to 3.462 | 3.015 |
| `kaiser-clamp` | tiling | 1 | clamp | 42 | 3.691 | 3.164 to 4.219 | 3.534 |
| `kaiser-clamp` | tiling | 2 | wrap | 42 | 3.29 | 2.85 to 3.73 | 3.13 |
| `kaiser-clamp` | tiling | 2 | clamp | 42 | 4.075 | 3.451 to 4.7 | 3.789 |
| `kaiser-auto` | atlas | 1 | wrap | 110 | 2.032 | 0.975 to 3.089 | 1.067 |
| `kaiser-auto` | atlas | 1 | clamp | 110 | 3.223 | 2.154 to 4.292 | 2.752 |
| `kaiser-auto` | atlas | 2 | wrap | 110 | 1.732 | 1.383 to 2.08 | 0.9835 |
| `kaiser-auto` | atlas | 2 | clamp | 110 | 2.964 | 2.549 to 3.379 | 3.253 |
| `kaiser-auto` | other | 1 | wrap | 96 | 1.533 | 1.193 to 1.874 | 1.031 |
| `kaiser-auto` | other | 1 | clamp | 96 | 1.933 | 1.591 to 2.275 | 1.853 |
| `kaiser-auto` | other | 2 | wrap | 96 | 2.156 | 1.741 to 2.571 | 1.575 |
| `kaiser-auto` | other | 2 | clamp | 96 | 2.997 | 2.546 to 3.448 | 3.143 |
| `kaiser-auto` | tiling | 1 | wrap | 42 | 3.65 | 3.167 to 4.133 | 3.493 |
| `kaiser-auto` | tiling | 1 | clamp | 42 | 3.062 | 2.627 to 3.498 | 3.131 |
| `kaiser-auto` | tiling | 2 | wrap | 42 | 4.046 | 3.466 to 4.627 | 4.101 |
| `kaiser-auto` | tiling | 2 | clamp | 42 | 3.427 | 2.922 to 3.931 | 3.113 |

Read each row against the reference edge that fits the class: clamp for `atlas` (islands never wrap), wrap for `tiling`. On atlases, plain `kaiser` (wrap) is worse than box at the border against the clamp reference at level 1 (mean -1.502 dB, n 110), `kaiser-clamp` is better (+3.488) and `kaiser-auto` gets most of that (+3.223). On tiling textures `kaiser-auto` stays with wrap (+3.65 against the wrap reference at level 1, n 42, where `kaiser` has +3.737), while `kaiser-clamp` drops to +3.075. Most `tiling` entries are `landscape_diffuse`, which auto always wraps.

### C: overshoot, halo and shimmer

The guard medians, each over the textures the configuration and its reference both scored. Halo counts only textures with texels next to an edge, so its n is lower and differs by level (208, 220, 222 and 223 at levels 1 to 4); the overshoot n is 248 at every level, `mitchell`'s reference values included:

| configuration | halo L1 (n 208) | halo L2 (n 220) | halo L3 (n 222) | halo L4 (n 223) | overshoot L1 (n 248) | overshoot L2 (n 248) | overshoot L3 (n 248) | overshoot L4 (n 248) |
|---|---|---|---|---|---|---|---|---|
| `tent` | 0.001004 | 0.0001543 | 7.684e-05 | 5.835e-05 | 0 | 0 | 0 | 0 |
| `mitchell` | 0.0007315 | 0.000111 | 7.315e-05 | 5.146e-05 | 0.001698 | 0.001816 | 0.0007629 | 0.0003662 |
| `kaiser` | 0.0007347 | 0.0002691 | 0.0001294 | 0.0001177 | 0.005159 | 0.008514 | 0.01096 | 0.01086 |
| `mitchell-ar` | 0.0002378 | 3.728e-05 | 1.471e-05 | 8.518e-06 | 0.001698 | 0.001816 | 0.0007629 | 0.0003662 |
| `kaiser-ar` | 0.0002329 | 5.369e-05 | 2.405e-05 | 1.248e-05 | 0.005159 | 0.008514 | 0.01096 | 0.01086 |
| `kaiser-clamp` | 0.0007342 | 0.0002404 | 0.0001174 | 9.714e-05 | 0.004999 | 0.008018 | 0.0108 | 0.01074 |
| `kaiser-auto` | 0.0007342 | 0.0002404 | 0.0001175 | 9.802e-05 | 0.004999 | 0.008072 | 0.01096 | 0.01074 |
| `kaiser-w6` | 0.001048 | 0.0004222 | 0.0002364 | 0.0001941 | 0.0105 | 0.01727 | 0.01837 | 0.01953 |
| `kaiser-w6-ar` | 0.0002655 | 7.678e-05 | 3.689e-05 | 1.908e-05 | 0.0105 | 0.01727 | 0.01837 | 0.01953 |

`mitchell`'s own row is the reference median of the others' comparisons (each over the jobs both scored).

| configuration | n | shimmer excess, view 0 | view 1 | view 2 | view 3 |
|---|---|---|---|---|---|
| `tent` | 248 | -0.0009483 | -0.001353 | -0.002021 | -0.001861 |
| `mitchell` | 248 | -0.0008416 | -0.001297 | -0.001981 | -0.001718 |
| `kaiser` | 248 | -0.0005608 | -0.0009259 | -0.001741 | -0.001196 |
| `mitchell-ar` | 248 | -0.0008163 | -0.001294 | -0.001981 | -0.001719 |
| `kaiser-ar` | 248 | -0.0005713 | -0.0009481 | -0.001741 | -0.001202 |
| `kaiser-clamp` | 248 | -0.0005608 | -0.0009259 | -0.00174 | -0.00119 |
| `kaiser-auto` | 248 | -0.0005608 | -0.0009259 | -0.00174 | -0.001188 |
| `kaiser-w6` | 248 | -0.0004682 | -0.0008307 | -0.001616 | -0.001029 |
| `kaiser-w6-ar` | 248 | -0.0004957 | -0.0008489 | -0.001644 | -0.001108 |
| `box` | 248 | -0.0004988 | -0.001017 | -0.001804 | -0.001416 |

- **Halo:** anti-ringing cuts the halo energy of Mitchell and Kaiser to about a third at level 1 and further at levels 2 to 4, below `mitchell`'s, so `mitchell-ar`, `kaiser-ar` and `kaiser-w6-ar` pass the halo guard. Plain Kaiser and `tent` sit above `mitchell` (tent's taps reach past the area footprint the halo bounds come from, and halo includes the encoder's error, so no filter scores 0).
- **Overshoot:** taken on the filter before the anti-ringing clamp, so each `-ar` row repeats its filter's value. Kaiser overshoots on more texels than Mitchell at every level, and width 6 on roughly twice as many as width 3, so every Kaiser row fails this guard. Each `-ar` row inherits its base filter's overshoot: `mitchell-ar` passes at all four levels, `kaiser-ar` and `kaiser-w6-ar` fail by construction.
- **Shimmer:** every median is negative, box's included, so the typical mip chain changes less between sub-pixel frames than the supersampled reference does. That is not true of every texture: in view 0, 15 of the 248 plain-`kaiser` textures have a positive excess. Every Kaiser setting changes more than box (a higher shimmer excess, closer to the reference) in views 1 to 3, and both width-6 settings in all four views; `tent` and `mitchell` change less than box in every view. Anti-ringing changes it little. The guard counts any rise above box's as a fail, so it may penalise retained detail as well as aliasing; it is the guard `kaiser-ar` fails on the rendered output.

### What anti-ringing and width 6 cost in the render test

The same summary tool, run with each base configuration as the reference, pairs every configuration with its own base on the same textures:

| configuration | against | pixel filter | view | n | mean change | 95 % interval | median change | wins | losses | ties |
|---|---|---|---|---|---|---|---|---|---|---|
| `mitchell-ar` | `mitchell` | box | 0 | 248 | -0.9226 | -1.839 to -0.005894 | 0.0281 | 139 | 69 | 40 |
| `mitchell-ar` | `mitchell` | box | 1 | 248 | -0.2701 | -0.6381 to 0.0979 | 0.0034 | 116 | 69 | 63 |
| `mitchell-ar` | `mitchell` | box | 2 | 248 | 0.3381 | 0.171 to 0.5052 | 0 | 108 | 41 | 99 |
| `mitchell-ar` | `mitchell` | box | 3 | 248 | 0.0328 | -0.06503 to 0.1306 | 0 | 107 | 56 | 85 |
| `mitchell-ar` | `mitchell` | Gaussian | 0 | 248 | -2.179 | -3.272 to -1.085 | -0.09755 | 55 | 158 | 35 |
| `mitchell-ar` | `mitchell` | Gaussian | 1 | 248 | -0.8514 | -1.358 to -0.3451 | 0 | 82 | 109 | 57 |
| `mitchell-ar` | `mitchell` | Gaussian | 2 | 248 | 0.1273 | 0.02292 to 0.2316 | 0 | 91 | 59 | 98 |
| `mitchell-ar` | `mitchell` | Gaussian | 3 | 248 | -0.4755 | -0.6571 to -0.2939 | 0 | 60 | 115 | 73 |
| `kaiser-ar` | `kaiser` | box | 0 | 248 | -0.5871 | -1.473 to 0.2984 | 0 | 94 | 117 | 37 |
| `kaiser-ar` | `kaiser` | box | 1 | 248 | 0.3293 | -0.0229 to 0.6814 | 0.0196 | 132 | 80 | 36 |
| `kaiser-ar` | `kaiser` | box | 2 | 248 | 0.6677 | 0.4203 to 0.9151 | 0 | 113 | 79 | 56 |
| `kaiser-ar` | `kaiser` | box | 3 | 248 | 0.4307 | 0.2891 to 0.5724 | 0.00715 | 126 | 81 | 41 |
| `kaiser-ar` | `kaiser` | Gaussian | 0 | 248 | -1.036 | -2.065 to -0.006725 | 0 | 118 | 93 | 37 |
| `kaiser-ar` | `kaiser` | Gaussian | 1 | 248 | 0.4481 | -0.01508 to 0.9112 | 0.05685 | 150 | 60 | 38 |
| `kaiser-ar` | `kaiser` | Gaussian | 2 | 248 | 0.6384 | 0.3818 to 0.8951 | 0.0003 | 116 | 73 | 59 |
| `kaiser-ar` | `kaiser` | Gaussian | 3 | 248 | 0.5218 | 0.3286 to 0.715 | 0.03345 | 143 | 59 | 46 |
| `kaiser-w6-ar` | `kaiser-w6` | box | 0 | 248 | 0.6324 | -0.3469 to 1.612 | 0.0003 | 118 | 94 | 36 |
| `kaiser-w6-ar` | `kaiser-w6` | box | 1 | 248 | 1.627 | 1.065 to 2.19 | 0.05435 | 145 | 73 | 30 |
| `kaiser-w6-ar` | `kaiser-w6` | box | 2 | 248 | 1.588 | 1.051 to 2.125 | 0.00595 | 124 | 80 | 44 |
| `kaiser-w6-ar` | `kaiser-w6` | box | 3 | 248 | 1.248 | 0.874 to 1.623 | 0.03685 | 139 | 62 | 47 |
| `kaiser-w6-ar` | `kaiser-w6` | Gaussian | 0 | 248 | 0.6798 | -0.4497 to 1.809 | 0.08505 | 151 | 61 | 36 |
| `kaiser-w6-ar` | `kaiser-w6` | Gaussian | 1 | 248 | 2.256 | 1.553 to 2.959 | 0.243 | 180 | 39 | 29 |
| `kaiser-w6-ar` | `kaiser-w6` | Gaussian | 2 | 248 | 1.704 | 1.131 to 2.277 | 0.02 | 139 | 68 | 41 |
| `kaiser-w6-ar` | `kaiser-w6` | Gaussian | 3 | 248 | 1.708 | 1.259 to 2.157 | 0.1996 | 170 | 39 | 39 |

The medians sit near 0, but that does not mean most textures are unchanged: for `kaiser-ar` against `kaiser` under the Gaussian in view 0, the median is 0 with 118 wins, 93 losses and 37 ties of 248. The wins and losses are balanced, and the means move. On Kaiser at width 3 it costs in view 0 (mean -0.5871 under the box pixel filter, -1.036 under the Gaussian) and gains in views 2 and 3, where both intervals lie above 0. On Mitchell it costs in views 0 and 1 and in Gaussian view 3, and gains a little in view 2. At width 6 its mean is positive in every view, with the interval above 0 in views 1 to 3: it removes the large losses width 6 has on its own.

| configuration | against | pixel filter | view | n | mean change | 95 % interval | median change | wins | losses | ties |
|---|---|---|---|---|---|---|---|---|---|---|
| `kaiser-w6` | `kaiser` | box | 0 | 248 | -1.038 | -1.421 to -0.6549 | 0.04295 | 127 | 93 | 28 |
| `kaiser-w6` | `kaiser` | box | 1 | 248 | -1.119 | -1.466 to -0.7715 | 0 | 113 | 114 | 21 |
| `kaiser-w6` | `kaiser` | box | 2 | 248 | -0.6939 | -1.066 to -0.3214 | 0.1281 | 141 | 87 | 20 |
| `kaiser-w6` | `kaiser` | box | 3 | 248 | -0.9365 | -1.246 to -0.6272 | -0.1034 | 87 | 142 | 19 |
| `kaiser-w6` | `kaiser` | Gaussian | 0 | 248 | -2.205 | -2.661 to -1.749 | -0.936 | 20 | 201 | 27 |
| `kaiser-w6` | `kaiser` | Gaussian | 1 | 248 | -2.428 | -2.84 to -2.015 | -1.297 | 15 | 214 | 19 |
| `kaiser-w6` | `kaiser` | Gaussian | 2 | 248 | -0.9799 | -1.379 to -0.5808 | 0 | 118 | 110 | 20 |
| `kaiser-w6` | `kaiser` | Gaussian | 3 | 248 | -1.811 | -2.187 to -1.435 | -0.9233 | 13 | 215 | 20 |
| `kaiser-w6-ar` | `kaiser-ar` | box | 0 | 248 | 0.1817 | 0.1316 to 0.2318 | 0.1776 | 173 | 46 | 29 |
| `kaiser-w6-ar` | `kaiser-ar` | box | 1 | 248 | 0.1795 | 0.1248 to 0.2341 | 0.2557 | 169 | 58 | 21 |
| `kaiser-w6-ar` | `kaiser-ar` | box | 2 | 248 | 0.2266 | 0.1374 to 0.3158 | 0.2576 | 173 | 51 | 24 |
| `kaiser-w6-ar` | `kaiser-ar` | box | 3 | 248 | -0.1188 | -0.2052 to -0.03246 | 0.02595 | 132 | 95 | 21 |
| `kaiser-w6-ar` | `kaiser-ar` | Gaussian | 0 | 248 | -0.4889 | -0.5633 to -0.4145 | -0.4208 | 28 | 193 | 27 |
| `kaiser-w6-ar` | `kaiser-ar` | Gaussian | 1 | 248 | -0.62 | -0.7108 to -0.5291 | -0.4707 | 38 | 190 | 20 |
| `kaiser-w6-ar` | `kaiser-ar` | Gaussian | 2 | 248 | 0.08572 | -0.008586 to 0.18 | 0.1087 | 141 | 83 | 24 |
| `kaiser-w6-ar` | `kaiser-ar` | Gaussian | 3 | 248 | -0.625 | -0.7382 to -0.5118 | -0.3639 | 36 | 191 | 21 |

Width 6 against width 3: without anti-ringing it loses on average in every view, every interval below 0. With anti-ringing on both sides (`kaiser-w6-ar` against `kaiser-ar`), counted over the 8 view and pixel filter combinations, 3 intervals lie above 0 (box views 0 to 2), 4 below (box view 3, Gaussian views 0, 1 and 3) and 1 crosses 0 (Gaussian view 2).

### Verdicts on colour

| configuration | guards | A (PSNR, levels 1 and 2) | B (SSIMULACRA2, 4 views x 2 pixel filters) | win on colour |
|---|---|---|---|---|
| `tent` | fail | fail | fail | no |
| `mitchell` | pass | fail | fail | no |
| `kaiser` | fail | pass | fail | no |
| `mitchell-ar` | pass | fail | fail | no |
| `kaiser-ar` | fail | pass | pass | no |
| `kaiser-clamp` | fail | pass | fail | no |
| `kaiser-auto` | fail | pass | fail | no |
| `kaiser-w6` | fail | pass | fail | no |
| `kaiser-w6-ar` | fail | pass | fail | no |

The verdicts stand as the rule fixed them. Two flaws in the guards showed in the results, and phase 2 changes both:
- **Overshoot is measured before the clamp.** Each `-ar` configuration inherits its base filter's overshoot, so `mitchell-ar` passes and the Kaiser `-ar` rows fail whatever the clamp does. Phase 2 measures overshoot on the final output.
- **A negative shimmer median does not mean every chain is softer.** Every median is negative, box's included, and "at most box's" then penalises kept detail, while some textures do flicker beyond the reference (count in the shimmer notes above). Phase 2 counts only positive shimmer excess (flicker beyond the reference).

The comparisons that did not pass, by the level or view numbers that failed (`-`: all passed; `mitchell` has no halo or overshoot comparison):

| configuration | halo (levels) | overshoot (levels) | shimmer (views) | A PSNR (levels) | B box px (views) | B Gaussian px (views) |
|---|---|---|---|---|---|---|
| `tent` | 1, 2, 3, 4 | - | - | 1, 2 | 0, 1, 2, 3 | 1, 2 |
| `mitchell` | - | - | - | 1 | 0, 1, 2, 3 | 2 |
| `kaiser` | 1, 2, 3, 4 | 1, 2, 3, 4 | 1, 2, 3 | - | 2, 3 | 1, 2, 3 |
| `mitchell-ar` | - | - | - | 1, 2 | 0, 1, 2, 3 | 2 |
| `kaiser-ar` | - | 1, 2, 3, 4 | 1, 2, 3 | - | - | - |
| `kaiser-clamp` | 1, 2, 3, 4 | 1, 2, 3, 4 | 1, 2, 3 | - | 2, 3 | 1, 2, 3 |
| `kaiser-auto` | 1, 2, 3, 4 | 1, 2, 3, 4 | 1, 2, 3 | - | 2, 3 | 1, 2, 3 |
| `kaiser-w6` | 1, 2, 3, 4 | 1, 2, 3, 4 | 0, 1, 2, 3 | - | 0, 1, 2, 3 | 0, 1, 2, 3 |
| `kaiser-w6-ar` | - | 1, 2, 3, 4 | 0, 1, 2, 3 | - | - | 0, 1, 3 |

## Results on cutouts

### Verdicts on cutouts

| configuration | against | IoU, levels 1 and 2 | composite SSIMULACRA2, 4 views x 2 pixel filters | win on cutouts |
|---|---|---|---|---|
| `box-rank` | `box` | fail | fail | no |
| `tent-rank` | `tent` | fail | fail | no |

The IoU comparisons of the rule (the composite ones are the last column of the composite table below):

| configuration | comparison | n | median change | 95 % interval | verdict |
|---|---|---|---|---|---|
| `box-rank` | iou L1 | 500 | -0.0003538 | -0.002637 to -0.001434 | fail |
| `box-rank` | iou L2 | 500 | -0.0008633 | -0.005964 to -0.003816 | fail |
| `tent-rank` | iou L1 | 500 | -0.000325 | -0.002649 to -0.001445 | fail |
| `tent-rank` | iou L2 | 500 | -0.0009036 | -0.005951 to -0.003827 | fail |

`tent` is the reference for `tent-rank` here, not a candidate. The rule names no comparison for it, so its verdict reads "insufficient" (a missing candidate), which carries no meaning.

### Alpha by class

| configuration | against | class | level | metric | n | mean change | 95 % interval | median change | wins | losses | ties |
|---|---|---|---|---|---|---|---|---|---|---|---|
| `box-rank` | `box` | hair | 1 | iou | 239 | -0.003723 | -0.004931 to -0.002515 | -0.001257 | 10 | 205 | 24 |
| `box-rank` | `box` | hair | 1 | bilinear_error_abs | 239 | -0.0002473 | -0.0004782 to -1.645e-05 | -0.0001031 | 155 | 82 | 2 |
| `box-rank` | `box` | hair | 1 | tile_error | 239 | 0.0009125 | 0.0007811 to 0.001044 | 0.0006108 | 20 | 215 | 4 |
| `box-rank` | `box` | hair | 2 | iou | 239 | -0.00846 | -0.01049 to -0.006428 | -0.002592 | 17 | 213 | 9 |
| `box-rank` | `box` | hair | 2 | bilinear_error_abs | 239 | -0.0006356 | -0.001046 to -0.0002257 | -0.0003033 | 166 | 71 | 2 |
| `box-rank` | `box` | hair | 2 | tile_error | 239 | 0.001335 | 0.001141 to 0.001528 | 0.000968 | 27 | 211 | 1 |
| `box-rank` | `box` | foliage | 1 | iou | 61 | -0.001383 | -0.002138 to -0.0006271 | -4.622e-05 | 5 | 26 | 30 |
| `box-rank` | `box` | foliage | 1 | bilinear_error_abs | 61 | -4.973e-05 | -0.0003969 to 0.0002974 | -1.431e-06 | 31 | 29 | 1 |
| `box-rank` | `box` | foliage | 1 | tile_error | 61 | 0.0003054 | 0.000138 to 0.0004728 | -2.861e-06 | 31 | 29 | 1 |
| `box-rank` | `box` | foliage | 2 | iou | 61 | -0.005173 | -0.007868 to -0.002477 | -0.0002096 | 5 | 36 | 20 |
| `box-rank` | `box` | foliage | 2 | bilinear_error_abs | 61 | 0.0002682 | -0.0002024 to 0.0007388 | 5.722e-06 | 28 | 33 | 0 |
| `box-rank` | `box` | foliage | 2 | tile_error | 61 | 0.0004011 | 0.0001995 to 0.0006028 | 5.15e-05 | 19 | 40 | 2 |
| `box-rank` | `box` | other | 1 | iou | 200 | -0.0002182 | -0.000318 to -0.0001185 | -5.35e-05 | 24 | 89 | 87 |
| `box-rank` | `box` | other | 1 | bilinear_error_abs | 200 | -5.485e-05 | -0.000106 to -3.705e-06 | -1.669e-05 | 118 | 77 | 5 |
| `box-rank` | `box` | other | 1 | tile_error | 200 | 0.0001434 | 8.851e-05 to 0.0001983 | 6.676e-06 | 87 | 108 | 5 |
| `box-rank` | `box` | other | 2 | iou | 200 | -0.0005388 | -0.0007683 to -0.0003094 | -0.0001558 | 33 | 110 | 57 |
| `box-rank` | `box` | other | 2 | bilinear_error_abs | 200 | -1.573e-05 | -0.0001702 to 0.0001388 | 3.338e-06 | 96 | 100 | 4 |
| `box-rank` | `box` | other | 2 | tile_error | 200 | 0.0001609 | 8.042e-05 to 0.0002413 | 1.907e-05 | 87 | 109 | 4 |
| `box-rank` | `box` | all | 1 | iou | 500 | -0.002036 | -0.002637 to -0.001434 | -0.0003538 | 39 | 320 | 141 |
| `box-rank` | `box` | all | 1 | bilinear_error_abs | 500 | -0.0001462 | -0.0002657 to -2.673e-05 | -2.944e-05 | 304 | 188 | 8 |
| `box-rank` | `box` | all | 1 | tile_error | 500 | 0.0005308 | 0.0004544 to 0.0006072 | 0.0001717 | 138 | 352 | 10 |
| `box-rank` | `box` | all | 2 | iou | 500 | -0.00489 | -0.005964 to -0.003816 | -0.0008633 | 55 | 359 | 86 |
| `box-rank` | `box` | all | 2 | bilinear_error_abs | 500 | -0.0002774 | -0.0004919 to -6.294e-05 | -5.245e-05 | 290 | 204 | 6 |
| `box-rank` | `box` | all | 2 | tile_error | 500 | 0.0007513 | 0.0006392 to 0.0008634 | 0.0002217 | 133 | 360 | 7 |
| `tent-rank` | `tent` | hair | 1 | iou | 239 | -0.003701 | -0.00491 to -0.002491 | -0.00127 | 11 | 205 | 23 |
| `tent-rank` | `tent` | hair | 1 | bilinear_error_abs | 239 | -0.0002509 | -0.0004812 to -2.055e-05 | -0.0001049 | 155 | 84 | 0 |
| `tent-rank` | `tent` | hair | 1 | tile_error | 239 | 0.0009135 | 0.0007822 to 0.001045 | 0.0006275 | 20 | 217 | 2 |
| `tent-rank` | `tent` | hair | 2 | iou | 239 | -0.008401 | -0.01041 to -0.006391 | -0.002673 | 14 | 212 | 13 |
| `tent-rank` | `tent` | hair | 2 | bilinear_error_abs | 239 | -0.0006288 | -0.001041 to -0.000217 | -0.0002906 | 168 | 70 | 1 |
| `tent-rank` | `tent` | hair | 2 | tile_error | 239 | 0.001346 | 0.001154 to 0.001537 | 0.0009813 | 25 | 210 | 4 |
| `tent-rank` | `tent` | foliage | 1 | iou | 61 | -0.001459 | -0.002231 to -0.0006869 | -7.178e-05 | 4 | 28 | 29 |
| `tent-rank` | `tent` | foliage | 1 | bilinear_error_abs | 61 | -5.049e-05 | -0.0004062 to 0.0003053 | 0 | 30 | 29 | 2 |
| `tent-rank` | `tent` | foliage | 1 | tile_error | 61 | 0.0003137 | 0.0001442 to 0.0004832 | -4.292e-06 | 31 | 29 | 1 |
| `tent-rank` | `tent` | foliage | 2 | iou | 61 | -0.005163 | -0.007819 to -0.002508 | -0.0003053 | 6 | 37 | 18 |
| `tent-rank` | `tent` | foliage | 2 | bilinear_error_abs | 61 | 0.0002588 | -0.0002101 to 0.0007278 | 5.722e-06 | 27 | 32 | 2 |
| `tent-rank` | `tent` | foliage | 2 | tile_error | 61 | 0.0004185 | 0.0002101 to 0.0006269 | 5.341e-05 | 21 | 40 | 0 |
| `tent-rank` | `tent` | other | 1 | iou | 200 | -0.0002491 | -0.0003498 to -0.0001485 | -7.494e-05 | 17 | 91 | 92 |
| `tent-rank` | `tent` | other | 1 | bilinear_error_abs | 200 | -4.904e-05 | -0.0001003 to 2.177e-06 | -1.24e-05 | 112 | 83 | 5 |
| `tent-rank` | `tent` | other | 1 | tile_error | 200 | 0.0001541 | 9.691e-05 to 0.0002113 | 1.335e-05 | 80 | 117 | 3 |
| `tent-rank` | `tent` | other | 2 | iou | 200 | -0.0006086 | -0.0008365 to -0.0003807 | -0.0002181 | 23 | 124 | 53 |
| `tent-rank` | `tent` | other | 2 | bilinear_error_abs | 200 | -5.412e-06 | -0.0001627 to 0.0001519 | 5.245e-06 | 87 | 106 | 7 |
| `tent-rank` | `tent` | other | 2 | tile_error | 200 | 0.0001892 | 0.000107 to 0.0002714 | 2.384e-05 | 84 | 109 | 7 |
| `tent-rank` | `tent` | all | 1 | iou | 500 | -0.002047 | -0.002649 to -0.001445 | -0.000325 | 32 | 324 | 144 |
| `tent-rank` | `tent` | all | 1 | bilinear_error_abs | 500 | -0.0001457 | -0.0002653 to -2.605e-05 | -2.503e-05 | 297 | 196 | 7 |
| `tent-rank` | `tent` | all | 1 | tile_error | 500 | 0.0005366 | 0.00046 to 0.0006131 | 0.0001976 | 131 | 363 | 6 |
| `tent-rank` | `tent` | all | 2 | iou | 500 | -0.004889 | -0.005951 to -0.003827 | -0.0009036 | 43 | 373 | 84 |
| `tent-rank` | `tent` | all | 2 | bilinear_error_abs | 500 | -0.0002711 | -0.0004867 to -5.563e-05 | -4.792e-05 | 282 | 208 | 10 |
| `tent-rank` | `tent` | all | 2 | tile_error | 500 | 0.0007701 | 0.0006587 to 0.0008814 | 0.0002508 | 130 | 359 | 11 |

Tent ranking lowers the mean mask IoU and raises the mean per-tile error in every class at levels 1 and 2, most on hair (IoU median -0.001257 at level 1 for `box-rank`, n 239), least on `other`. It lowers the absolute bilinear coverage error a little on hair and over all classes (`box-rank` wins on 304 of 500 at level 1). The changes are small in absolute terms: under a hundredth of IoU on average in every class. The IoU's reference mask is mip 0's mask area-averaged to the level, the same footprint box ranking works from, so this metric leans toward box ranking; the composite render below does not, and it agrees.

### Composite colour

| configuration | against | pixel filter | view | n | mean change | 95 % interval | median change | wins | losses | ties | rule |
|---|---|---|---|---|---|---|---|---|---|---|---|
| `box-rank` | `box` | box | 0 | 500 | -0.0978 | -0.2919 to 0.09627 | -0.01595 | 159 | 267 | 74 | pass |
| `box-rank` | `box` | box | 1 | 500 | -0.7993 | -0.9797 to -0.619 | -0.1684 | 149 | 335 | 16 | fail |
| `box-rank` | `box` | box | 2 | 500 | -1.318 | -1.658 to -0.9773 | -0.1377 | 152 | 311 | 37 | fail |
| `box-rank` | `box` | box | 3 | 500 | -1.924 | -2.342 to -1.506 | -0.4304 | 146 | 345 | 9 | fail |
| `box-rank` | `box` | Gaussian | 0 | 500 | -0.09003 | -0.2634 to 0.08335 | -0.0113 | 167 | 254 | 79 | pass |
| `box-rank` | `box` | Gaussian | 1 | 500 | -0.8149 | -0.9866 to -0.6431 | -0.2249 | 148 | 328 | 24 | fail |
| `box-rank` | `box` | Gaussian | 2 | 500 | -1.352 | -1.7 to -1.003 | -0.1539 | 151 | 317 | 32 | fail |
| `box-rank` | `box` | Gaussian | 3 | 500 | -1.86 | -2.277 to -1.444 | -0.341 | 155 | 336 | 9 | fail |
| `tent` | `box` | box | 0 | 500 | -1.647 | -1.882 to -1.411 | -1.38 | 93 | 381 | 26 | no cell |
| `tent` | `box` | box | 1 | 500 | -0.8088 | -1.002 to -0.6157 | -0.6442 | 152 | 338 | 10 | no cell |
| `tent` | `box` | box | 2 | 500 | -1.24 | -1.478 to -1.001 | -0.9829 | 133 | 354 | 13 | no cell |
| `tent` | `box` | box | 3 | 500 | 0.3331 | 0.0802 to 0.5859 | -0.03545 | 238 | 254 | 8 | no cell |
| `tent` | `box` | Gaussian | 0 | 500 | 0.9051 | 0.6715 to 1.139 | 0.3199 | 315 | 159 | 26 | no cell |
| `tent` | `box` | Gaussian | 1 | 500 | 0.7724 | 0.5703 to 0.9745 | 0.3804 | 328 | 163 | 9 | no cell |
| `tent` | `box` | Gaussian | 2 | 500 | -0.8507 | -1.088 to -0.6137 | -0.6882 | 166 | 324 | 10 | no cell |
| `tent` | `box` | Gaussian | 3 | 500 | 0.9264 | 0.671 to 1.182 | 0.4112 | 317 | 176 | 7 | no cell |
| `tent-rank` | `tent` | box | 0 | 500 | -0.07939 | -0.2649 to 0.1061 | -0.0039 | 174 | 248 | 78 | pass |
| `tent-rank` | `tent` | box | 1 | 500 | -0.8211 | -1.005 to -0.6372 | -0.1511 | 149 | 327 | 24 | fail |
| `tent-rank` | `tent` | box | 2 | 500 | -1.334 | -1.691 to -0.9771 | -0.1636 | 147 | 318 | 35 | fail |
| `tent-rank` | `tent` | box | 3 | 500 | -2.107 | -2.536 to -1.677 | -0.4618 | 120 | 365 | 15 | fail |
| `tent-rank` | `tent` | Gaussian | 0 | 500 | -0.09168 | -0.2582 to 0.07487 | -0.00365 | 181 | 248 | 71 | pass |
| `tent-rank` | `tent` | Gaussian | 1 | 500 | -0.8694 | -1.047 to -0.6913 | -0.2388 | 136 | 339 | 25 | fail |
| `tent-rank` | `tent` | Gaussian | 2 | 500 | -1.374 | -1.741 to -1.007 | -0.1741 | 143 | 324 | 33 | fail |
| `tent-rank` | `tent` | Gaussian | 3 | 500 | -2.037 | -2.466 to -1.608 | -0.3194 | 131 | 358 | 11 | fail |

- **Tent ranking (C2):** about even in view 0 and worse in views 1 to 3 under both pixel filters, with box or tent RGB (intervals wholly below 0; medians -0.1377 to -0.4618).
- **Tent RGB on cutouts (C3, `tent` against `box`):** worse under the box pixel filter in views 0 to 2 and mixed in view 3 (mean above 0, median below); under the Gaussian, better in views 0, 1 and 3 and worse in view 2. That is close to the split on colour. The rule has no cell for it; it is data for C3.

## Does the 2.0 seam cut fit?

`mips.edge = auto` wraps an axis when its seam ratio (the step across the opposite edges over the steps just inside them) is at most 2.0, else clamps; an infinite ratio (a step across the seam between two flat insides) clamps. The table counts each colour texture's two axes once. `landscape_diffuse` always wraps, so auto never reads its axes and they are left out of this table:

| class | axes | finite | finite at most 2.0 (wrap) | finite above 2.0 (clamp) | `inf` (clamp) | missing | p25 | median | p75 | p90 |
|---|---|---|---|---|---|---|---|---|---|---|
| tiling | 4 | 4 | 2 | 2 | 0 | 0 | 1.302 | 1.931 | 18.32 | 47.46 |
| atlas | 220 | 212 | 111 | 101 | 8 | 0 | 0 | 1.891 | 8.723 | 60.53 |
| other | 200 | 194 | 74 | 120 | 6 | 0 | 1.09 | 3.234 | 16.66 | 42.51 |

For description only, the 80 `landscape_diffuse` axes (all wrap): 71 at most 2.0, 9 above, 0 `inf`, median 1.116.

- **Tiling textures: the cut is not tested.** The 4 tiling axes auto reads (2 wrap, 2 clamp) are too few to say anything. The 80 `landscape_diffuse` axes, which really tile, have a median ratio of 1.116 and 71 of 80 at most 2.0, which is consistent with the cut, but auto never decides those axes.
- **Atlases split almost in half.** 111 of 212 finite atlas axes are at most 2.0 and would wrap; the median is 1.891, right at the cut. A ratio of 0 (identical edge columns, such as a flat padding colour) counts as wrap. Whether the atlas axes that wrap would look better clamped is not measured here; in the border band (A, above) `kaiser-auto` stays close to `kaiser-clamp` on atlases.
- **`inf` is rare:** 8 atlas and 6 `other` axes; auto clamps them.

This table only describes the distribution; the next section tests the cut against what the meshes say. Whether a lower cut would serve atlases better is untested.

### The seam cut against the meshes' clamp modes (NR6b)

Question for 3.5: does a cut other than 2.0 predict the sampler's clamp mode better? The label is the clamp mode of the meshes that use the texture (the NIF `texture_clamp_mode`, read with the scan's `clamp_evidence_many`, Note IT); an axis whose meshes disagree is dropped.

Corpus: a copy of the owner's `scan.db` (read from the copy only), every slot-0 texture of a lighting shape that is a `.dds` outside `textures/landscape/` (10,789 with evidence), source images read from the loose files in the mod folders (4,276 resolved; the rest live in BSAs or the Stock Game and were not read). Axes under 4 texels are skipped (auto wraps them without a ratio). The ratio is the engine's own `mips::seam_ratio` on mip 0, U along x and V along y. LX7's 252-colour set cannot be rebuilt exactly, so 815 of the 4,276 textures that also sit in the T10K manifest are reported as a subset.

| Set | Textures | Axes | Wrap | Clamp |
|---|---|---|---|---|
| all, pooled | 4,276 | 8,450 | 8,378 | 72 |
| U | | 4,226 | 4,190 | 36 |
| V | | 4,224 | 4,188 | 36 |
| T10K subset | 815 | 1,627 | 1,623 | 4 |

Statistic: balanced accuracy of `ratio <= c => wrap`, c over every distinct finite ratio, ties to the lowest; the bootstrap resamples textures (2,000, both axes of a texture together) with c fixed at the best value.

| Set | BA at 2.0 | Best c | BA at best c | Gain | Bootstrap 95 % of the gain | Split-half held-out gain |
|---|---|---|---|---|---|---|
| all, pooled | 0.5795 | 2.07 (plateau 2.005 to 2.224) | 0.5862 | +0.0066 | 0.0054 to 0.0079 | mean -0.027 |
| U | 0.6259 | 3.56 | 0.6492 | +0.0233 | -0.041 to 0.077 | mean -0.012 |
| V | 0.5332 | 1.28 | 0.5686 | +0.0355 | -0.023 to 0.103 | mean -0.011 |
| T10K subset | 0.4860 | 1.28 | 0.6383 | +0.152 | 0.141 to 0.163 | not run (4 clamp axes) |

The gate was a gain of at least 0.05 with a bootstrap interval above 0. The pooled gain is 0.007, eight times under the margin; the per-axis gains have intervals across 0 and the held-out check is negative; the T10K row rests on 4 clamp axes. The ratio barely separates the classes (BA 0.58, near chance), and 2.0 is within 0.007 of the pooled optimum (2.07, on a plateau from 2.005 to 2.224), so it stays. 99.1 % of labelled axes wrap, because nearly every mesh sets mode 3 (wrap both), so the label says little about what a texture needs; that is why a mesh's clamp mode beats the ratio where the scan has it (Note NR9).

`VERDICT: NR6 cut 2.07 0.586 +0.007 vs 2.0 (0.580)`; gate not met, 2.0 stays.
## What the numbers say

No default changed. These are data for the owner's call on the mip defaults.

### C1, a sharper colour default (with C4 and C5)

- Only `kaiser-ar` passes the render test (B) and A. It fails the guards on overshoot, which the clamp cannot change because that guard is measured before it (`mitchell-ar` passes it, Kaiser's `-ar` rows inherit Kaiser's), and on shimmer in views 1 to 3, which is measured on the output.
- Plain `kaiser` wins on 131 to 169 of 248 textures per view and pixel filter, but loses enough on the rest that five of its eight intervals reach 0 or below, and its halo, overshoot and shimmer guards fail.
- Width 6 alone loses to width 3 in every view. With anti-ringing on both sides the result is split (counts in the paired table above), and width 6 has roughly twice the overshoot share.
- `tent` and `mitchell` score below box in the render test under the box pixel filter, and change less than box between frames.
- C5 removes about two thirds of the halo energy. Against plain Kaiser it costs render score in view 0 and gains in views 2 and 3; against Mitchell it mostly costs. C4 (`auto`) helps atlas borders in A; the render test sees it only in views 2 and 3 (108 and 126 of 248 textures change against plain Kaiser, box pixel filter), not at all in views 0 and 1.

### C3, tent for weighted colour

- Measured on cutouts only: `tent` against `box` in the alpha-tested render, close to the colour split (worse under the box pixel filter, better under the Gaussian except in the anisotropic view).
- Blend colour and `cutout_blend` hair are measured in [Kaiser on alpha-weighted colour](#kaiser-on-alpha-weighted-colour), where `tent` against `box` shows the same pixel-filter split.

### C2, tent coverage ranking

- Worse than box ranking on 500 cutouts, by IoU and by the alpha-tested render, with box and with tent RGB.
- For the follow-up that chooses the passing count from bilinear samples see [Sampled alpha coverage](#sampled-alpha-coverage).

### Not measured

- C6 and C7 have no shading metric in this run, so these numbers cannot decide C6; it also needs the meshes' glossiness.

## Sampled alpha coverage

**The sampled target lost the render test.** It brought the median visible area error down. Mean tile error rose at every measured level and mean excess shimmer rose in views 1 to 3. Keep `texels` as the default.

On 2026-12-31, before conversion, we fixed the rule and chose 60 each of hair, foliage and other from the phase 1 cutout list, in SHA-256 order of the lowercase path without extension within each class. We recovered the paths from the archived box preflight and read 74 T10K PNGs, 60 hair library textures and 46 loose MO2 winners. Two foliage paths had identical source bytes. Dropping either in a sensitivity check left both view 1 intervals crossing zero and four negative class medians. The archived list lacked the original mesh thresholds. Both runs used `cutout` with alpha > 127, wrap, box filtering and box ranking. The existing harness scored all 180 decoded BC7 pairs on grey (release `5132b8bcd42c` with XD, AVX-512). Both coverage errors use the same bilinear reference from mip 0 before encoding.

Paired SSIMULACRA2 differences, sampled minus texels. Brackets give the 95% t interval for the mean. The rule needed positive medians and intervals above zero in views 1 to 3 for both filters, and no negative class median in any view.

| View | Box median [interval] | Gaussian median [interval] | Negative class medians |
|---|---|---|---|
| 0 | 0 [−0.036, 0.142] | 0 [−0.067, 0.065] | None |
| 1 | 0.0004 [−0.028, 0.496] | −0.0057 [−0.137, 0.344] | Hair box −0.0031, hair Gaussian −0.0078, foliage Gaussian −0.00825 |
| 2 | 0 [0.330, 1.808] | 0.0053 [0.209, 1.678] | None |
| 3 | 0.07755 [0.566, 2.467] | 0.00915 [0.371, 2.219] | Foliage Gaussian −0.00695, other Gaussian −0.0363 |

Hair gained at the smallest scale (view 3). The median rose by 0.85 with the box pixel filter and 0.73 with the Gaussian, with 38 and 36 of 60 better respectively. That makes distant hair worth trying. Foliage in the same view gained 0.03455 with box and lost 0.00695 with Gaussian. Both foliage intervals crossed zero.

Both the mask and coverage tests passed. At levels 1 through 4 the median IoU changes were −0.000066, −0.000350, −0.000667 and −0.001983 (floor −0.005). The mean loss reached 0.01473 at level 4. Median absolute bilinear error fell from 0.06696 to 0.00497 percentage points over 720 pairs, though 54 got worse. Mean foliage PSNR fell in all eight comparisons.

We timed `leaf005.dds` (4096 × 4096, source `soulcairntreebark01`) with four workers on a Ryzen 7 9800X3D. Over four runs per setting the median coverage stage took 68.56 ms for `texels` and 440.76 ms for `sampled`. Median whole conversion times were 7.506 s and 7.695 s respectively. The sampled fit adds a 56 MiB scratch allowance here.

## Kaiser speed

For anyone who uses `mips.filter = kaiser` on a big set and wants to know what got faster and whether any pixel moved: the mip step builds about 2.2 times as fast on one thread and 3.8 times as fast across six, and no output byte changed. Measured 2026-11-28 on the Linux test VM (Wine, 6 vCPUs, on an Intel Core i9-13900K host). Only ratios between two builds timed in one block mean anything on that VM; the seconds are not comparable with other pages.

### The builds

- **Base:** commit 0188f3de, the build before this work. T1's base side is its test harness (`bin\t1-4c9ebaf3`; its production code equals the base's, the diff holds only test code). T2 and T3's base side is the 0188f3de `sdc.exe`.
- **Candidate:** `bin\a-4acbe510`, the branch head 4acbe510 (the tree of ee7dbd68: Task 3 and the BC6H work below; the reverted Task 5 is not in it).

### What changed

- **Kaiser taps at an integer stretch (Task 3, 826ebcc1).** Each tap is the kernel's mean over its source texel, which costs 32 kernel calls (Note LX8). When the source size is a whole multiple of the output size (every level of a power-of-two texture), every row of the tap table is row 0's weights shifted by whole texels, bit for bit. The table now computes row 0 once and every row reads it. A fractional stretch (a resize to a size that is not a divisor) keeps the per-row computation. Bytes unchanged.
- **Box step: skipped.** The decision table runs a task only when its part is a big enough share of the Kaiser chain (taps 10 %, box step 10 %, passes 25 %). After Task 3 the box step was 6.2 % at 1024² and 8.9 % at 8192², under 10 %.
- **Row and column passes (Task 5, 723e772f): tried and reverted (4acbe510).** It kept every byte. In one same-block A/B on the VM the passes took 1.044 s with Task 3 and 1.355 s with Task 5 on one thread (0.203 against 0.297 s over all threads), and the whole Kaiser chain 1.466 against 1.782 s (0.649 against 0.732 s). A byte-identical speed change that measures slower does not stay.
- **Footprint bounds: not touched.** Only the anti-ringing path runs it (on every Kaiser job since 3.5). See the profile below.
- **Stage B, f32 accumulation: not run.** T1 passed with the byte-identical changes alone, so the precision change the plan kept in reserve was not needed. Tent and Mitchell are unchanged.

### How it was judged

The pass marks were written as data before any number was seen: `criteria.json` (SHA-256 e9d2c248b1f8df96b8540680aef0555d23399e0de244706494c1fbb575baae28). The checker that reads the timing files went through four versions while a Codex review found ways an honest mistake could pass; the final inventory is hashed in `criteria-v4.sha256` (SHA-256 ce87eb4abddcea574acbc6b6b4c5d0e78c77bb2a0fa3895069899539e410c9da), and v4 only added mechanical checks. All files live in the run root `kaiser-fast\` under the bench folder, outside the repo.

- **A1:** every output byte equal, base against candidate. 4,608 files in 30 reports (24 comparisons, the tiled ones as 4096² and 8192²), 0 unequal. **PASS.**
- **T1:** the candidate's Kaiser mip step takes at most 0.50 of the base's, on one thread and on the global pool. The in-process harness times the whole Kaiser chain over the 252 corpus textures, profiling off. **PASS on both.**
- **T2:** a box convert is no slower than the base by more than max(3 %, the base's own spread). **PASS on both measures.**
- **T3:** reported, no threshold.

Every block was clean on its first attempts: T1 and T2 5 clean pairs of 5 each, T3 one clean pair each, one warm-up pair per block not counted, no repeat rejected.

### Timing

| Test | Base median | Candidate median | Ratio |
|---|---|---|---|
| T1, one thread (5 pairs) | 34.147 s | 15.238 s | **0.4463** |
| T1, global pool, 6 threads (5 pairs) | 25.658 s | 6.712 s | **0.2616** |

| Test (box rgba8 convert, 252 textures, 5 pairs) | Base median | Candidate median | Base spread | Limit |
|---|---|---|---|---|
| T2 wall | 4686.7 ms | 4656.8 ms | 3.54 % | 4852.5 ms |
| T2 summed `mips` spans | 2.3881 s | 2.3866 s | 5.47 % | 2.519 s |

Both T2 spreads are above the 3 % floor, so the limit widened to the spread. The candidate sits below the base on both, so it would pass at 3 % too.

| T3, one clean pair each | Measure | Candidate / base |
|---|---|---|
| Kaiser, `mips` spans summed | 40.29 s / 64.96 s | 0.620 |
| Kaiser with anti-ringing, wall | 14.80 s / 23.11 s | 0.641 |
| Kaiser, width 6, wall | 14.72 s / 24.25 s | 0.607 |
| BC7 convert, wall | 76.16 s / 82.54 s | 0.923 |
| Tiled 4096², wall | 3.11 s / 3.57 s | 0.871 |
| Tiled 8192², wall | 23.08 s / 25.37 s | 0.910 |

T1 is the mip step alone. A whole Kaiser convert spends 0.62 of its summed mips time; with BC7 encoding in the same run the wall time falls to 0.92.

### Where the Kaiser time goes

The in-process profile of the Kaiser chain on one thread, as shares of `chain_kaiser` (VM, clean blocks). The footprint bounds row is a separate measurement: plain Kaiser (anti-ringing off) never called it (every Kaiser job does since 3.5), so its share is the cost of computing the bounds alone, given relative to the plain chain's time. The parts overlap, so the shares add to more than 1. The base and after-Task-3 rows are separate blocks, so their `chain_kaiser` times are indicative; T1 is the judged ratio.

| Part | Base 1024² (24 textures) | After Task 3, 1024² | Base 8192² (2 tiled) | After Task 3, 8192² |
|---|---|---|---|---|
| Taps (x and y) | 0.611 | 0.143 | 0.158 | 0.015 |
| Row and column passes | 0.321 | 0.713 | 0.729 | 0.848 |
| Box step | 0.028 | 0.062 | 0.076 | 0.089 |
| Footprint bounds (anti-ringing path only) | 0.211 | 0.470 | 0.424 | 0.486 |
| `chain_kaiser` time | 3.282 s | 1.465 s | 11.021 s | 9.297 s |

On a whole base convert of the 252 textures the summed `mips` spans were 3.65 s for box and 86.52 s for Kaiser (wall 5.05 s and 18.73 s). Footprint bounds, the work of finding which source texels each output texel covers, runs only with anti-ringing (on every Kaiser job since 3.5); timing the bounds computation alone gives 47 to 49 % of the plain chain's time after Task 3 (production also clamps every output texel to the bounds, which this does not time). No task targeted it. The plain chain's remaining time is the passes (71 % and 85 %).

## Kaiser on BC6H and RGBA16F

For anyone who sets `mips.filter = kaiser` and has colour textures going to BC6H or RGBA16F: Kaiser is allowed there when the image stays within 0 to 1. Measured 2026-11-29 with build `bin\k-26936db9` (branch head 26936db9, engine 3.2.0), untimed, on the PC. The rulings are DECISIONS [Note LZ](../../.claude/DECISIONS.md), LZ2.

### The rule

- **Who:** colour and HDR sub-types without alpha weighting, in BC6H or RGBA16F. The cubemap is left out: its mips are built in direction space, so Kaiser would never run.
- **Per image:** Kaiser when every RGB value the conversion reads is within 0 to 1; otherwise tent, with the Info note `CFG-FILTER-RANGE` that names the peak. A NaN or infinite value counts as out of range.
- **Clamp (owner decision 2026-11-29, "Ship, clamp at 1"):** an HDR Kaiser result is clamped to 0 to 1 at every level, as sRGB Kaiser is. HDR box and tent keep values above 1.
- **Anti-ringing and width:** Kaiser's footprint clamp (always on since 3.5) and `mips.kaiser_width` apply as on sRGB colour.

### What was measured

56 corpus PNGs promoted to 16-bit (all within 0 to 1), each converted to BC6H with box, tent and Kaiser. With every value within 0 to 1 the image is display-referred colour in a half-float container, so SSIMULACRA2 applies once the decoded BC6H is clamped to 0 to 1 and encoded to sRGB, as metric B does on sRGB colour (the clamped values are counted in K5). Lower ends below are the lower end of the 95 % interval of the mean difference over the 56 textures, n 56 in every row.

- **K1:** SSIMULACRA2 in the render test (views 0 to 3, box and Gaussian pixel filter), Kaiser against tent. Pass: median difference at least -0.005 and interval lower end at least -0.02.
- **K2:** PSNR and SSIMULACRA2 against the Lanczos-8 reference at levels 1 to 4, Kaiser against tent, the same limits.
- **K3:** the HDR path's Kaiser levels equal the sRGB path's Kaiser levels from the same linear source, texel for texel. After the clamp this is exact equality.
- **K4, K5:** reported. K4 is K1 and K2 against box. K5 counts the decoded BC6H RGB channel values (not texels) outside 0 to 1 that the scorer clamps.
- **K0, K6, K_filter:** K0 the set is complete (56 jobs, 16 gated rows); K6 the box and tent outputs of BC6H and RGBA16F and the above-1 sources are byte-equal to the base, and an above-1 source asked for Kaiser writes the tent bytes with one `CFG-FILTER-RANGE` per file; K_filter the three trees hold the filter they were asked for.

### K0, K3, K6 and K_filter

All four **PASS**. K1, K2, K4 and K5 are reported and gate nothing after the owner's decision. K3: 56 pairs, 0 differing texels, none above 1. K6: every box and tent file equal (56 of 56 in each BC6H and RGBA16F tree, 2 of 2 on the above-1 sources `bright-exr` and `bright-hdr`), and both above-1 sources write tent bytes with their note (peak 100). K_filter: 56 records per tree, none with another filter. No sRGB byte moved: base against this build, 252 corpus textures, box and Kaiser, rgba8 and BC7, 4 reports, 252 of 252 equal each.

### K1 and K2: Kaiser against tent

Kaiser misses K1 on 5 of 8 view rows and K2 on SSIMULACRA2 at level 4, with or without the clamp. The owner accepted that with the clamp (2026-11-29). Median and interval lower end, plain Kaiser (the run on build a-4acbe510, no clamp at 1) against clamped (this build):

| Row | Plain median / lower end | Clamped median / lower end | Limit met |
|---|---|---|---|
| View 0, Gaussian | 0.075 / -1.484 | 0.018 / -1.507 | no |
| View 1, Gaussian | 0.157 / -1.590 | 0.157 / -1.612 | no |
| View 2, Gaussian | 1.846 / -0.097 | 1.846 / -0.054 | no |
| View 3, Gaussian | -1.348 / -5.290 | -1.640 / -5.388 | no |
| View 0, box | 2.413 / 1.616 | 2.321 / 1.594 | yes |
| View 1, box | 3.446 / 1.887 | 3.446 / 1.867 | yes |
| View 2, box | 2.551 / 0.912 | 2.551 / 0.952 | yes |
| View 3, box | 0.184 / -1.735 | 0.184 / -1.821 | no |
| Level 1, PSNR | 4.317 / 3.659 | 4.317 / 3.658 | yes |
| Level 2, PSNR | 4.533 / 3.606 | 4.524 / 3.600 | yes |
| Level 3, PSNR | 4.675 / 3.856 | 4.676 / 3.849 | yes |
| Level 4, PSNR | 4.587 / 3.838 | 4.583 / 3.831 | yes |
| Level 1, SSIMULACRA2 | 4.424 / 3.781 | 4.425 / 3.772 | yes |
| Level 2, SSIMULACRA2 | 4.710 / 4.017 | 4.726 / 3.994 | yes |
| Level 3, SSIMULACRA2 | 5.802 / 5.048 | 5.799 / 5.035 | yes |
| Level 4, SSIMULACRA2 | 1.037 / -0.655 | 0.947 / -0.828 | no |

The clamp is not uniformly worse: the lower end fell on 14 rows and rose on 2 (view 2, both pixel filters). The biggest move is Gaussian view 3, median -1.348 to -1.640.

### K4, K5 and the reported rows

Kaiser against box (clamped build): PSNR to the reference is higher at every level, median +2.57 dB (level 1) to +3.94 dB (level 4), lower ends +1.91 to +3.27. SSIMULACRA2 to the reference is higher by a median of +2.71, +4.44, +5.12 and +0.71 at levels 1 to 4 (the level 4 lower end is -0.74). In the render test the medians range from -0.49 to +0.57 and the lowest lower end is -4.67 (Gaussian view 3).

Against tent, the reported guard rows (median difference, Kaiser minus tent): halo energy -0.00014 at level 1 (n 47) and +0.00008, +0.00006, +0.00005 at levels 2 to 4; shimmer excess +0.00032, +0.00049, +0.00044, +0.00070 in views 0 to 3. The overshoot share (counted before the clamp) is 0.0031, 0.0060, 0.0066 and 0.0059 at levels 1 to 4, where tent's is 0.

K5, decoded BC6H RGB channel values clamped per mip level (a texel with two such channels counts twice) (levels 0 to 7; levels 8 to 10 are 0 in every row):

| Build | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 |
|---|---|---|---|---|---|---|---|---|
| Box | 155070 | 36181 | 9912 | 3047 | 467 | 103 | 15 | 0 |
| Tent | 155070 | 32381 | 7403 | 1933 | 257 | 19 | 9 | 0 |
| Kaiser, plain | 155070 | 49433 | 18940 | 6050 | 828 | 170 | 16 | 1 |
| Kaiser, clamped at 1 | 155070 | 36154 | 11641 | 3633 | 461 | 101 | 16 | 1 |

The clamp took Kaiser's clamped channel-value counts at level 1 from 49,433 to 36,154, close to box's 36,181.

## Kaiser on alpha-weighted colour

For anyone who wants Kaiser on `cutout`, `blend` or `cutout_blend` colour, which took box or tent until 3.5 (Note FM28): whether Kaiser can be made safe there, and whether it beats box and tent. Measured 2026-12-09 on an experiment branch (commit 2af7e080, engine 3.4.1, BC7 on the AVX2 path, on the PC, not timed), and shipped in 3.5.0 (Note NQ; [what shipped](#what-shipped)). The rule below was fixed before the run and says reject; the owner chose to offer Kaiser anyway.

### What was tried

- **K-split.** RGB comes from an alpha-weighted Kaiser (width 3) of mip 0 at each level: each tap is multiplied by the source alpha and RGB is divided by the weighted sum. Alpha stays today's box chain and coverage fit. The encoder's alpha input matched box's at every level of all 482 textures.
- **Guard.** Next to transparent texels Kaiser's negative lobes can leave the weight sum tiny or negative. A texel keeps the weighted Kaiser colour only where that sum is at least max(1/255, half the weighted tent's sum). Otherwise it takes the weighted tent colour, or the plain tent colour where the tent's sum is 0 too. In the cutout classes the guard sent no texel that passes the alpha test to the tent. In blend it sent 0.06 % (level 1) to 1.2 % (level 4) of the texels at 8 alpha codes or more (3.9 % at level 7). Its other hits, 15 % to 66 % of all level-1 texels by class, fall below those limits; whether they are fully transparent was not measured. Render test B scores their net effect.
- **`ksplit`** adds the footprint clamp (`mips.anti_ringing`, Note LX4). **`ksplit-raw`** clamps only to [0, 1].
- `box` (the default) and weighted `tent` are today's two options and are the references.

### Corpus and metrics

| class | source | n | size |
|---|---|---|---|
| `cutout` | hair atlases (PNG), hair library (DDS, decoded to PNG) | 57 (28, 29) | 1024x4096, 2048x2048 |
| `cutout_blend` | hair atlases, hair library | 367 (96, 271) | mostly 2048x2048 and 1024x4096 |
| `blend` | T10K | 58 | 1024x1024 |

- **Picks.** Seeded and spread over each source's top folders: at most 150 from the atlases, 300 from the library and 150 from T10K. Only power-of-two sizes of at most 4 Mi texels were kept, and only `diffuse`, `pbr_albedo`, `ui_sky` or `skin_albedo` jobs ready under their pinned policy.
- **Classes**, from the 8-bit alpha:
  - `cutout`: near-binary (at least 90 % of texels at 5 or below or 250 or above) with 2 % to 98 % passing at 127.
  - `cutout_blend` (hair only): soft alpha with the same pass share and at least 2 % transparent.
  - `blend` (T10K only): soft alpha with at least 5 % transparent, 20 % in between, and a mean step of at most 6 codes between neighbours.
- **Shortfalls.** T10K ran out at 58 blends, and the atlases gave 124 of 150. All atlas picks came from the `HairCards_*` folders: they are thickness and density variants of 12 generated sets and make up 28 of the 57 cutouts, and the intervals treat them as independent. On the hair library alone the counts below keep their shape. Against box, `ksplit` wins 10 of 24 cells on 29 cutouts and 23 of 24 on 271 `cutout_blend`, with 0 cells below. Against tent it has 3 and 8 cells below.
- **Thresholds.** No mesh was read, so every threshold is the default 127 with `>`, about 0.5. The texture's own threshold and 0.5 are therefore the same test.
- **B, the render test.** Phase 1's four views and two pixel filters. The composite runs on every sample over three linear backgrounds: grey 0.18, black and white, 24 cells in all. `cutout` uses the alpha test. `blend` uses a straight-alpha blend. `cutout_blend` uses the test, then the blend.
- **A'.** Each level (8x8 and up) against the same composite of a Lanczos-8 alpha-weighted colour. Like A, it favours windowed-sinc filters by construction.
- **C and alpha:**
  - halo of the visible texels;
  - spike share: visible texels with a channel more than 0.05 (linear) outside their mip-0 footprint, both decoded and on the encoder input;
  - alpha-test flips against box's decoded output;
  - coverage error.
- **The rule.** Fixed before the run, SHA-256 `bd5c3d8232ca508c2176c61700131394cc3477cb9ccb064d64955a4a8aaf2df9`. A candidate PASSes when all of these hold:
  - it wins against box in all 24 B cells (median above 0.005 and the interval above 0);
  - no B cell against tent lies wholly below 0;
  - A' at levels 1 and 2 is not wholly below 0 against box or tent;
  - at levels 1 to 4, its median halo is at most tent's + 1e-6, its mean decoded spike share at most box's + 1e-4, and its mean flips against box at most 0.001.

  The class verdict is "adopt" when `ksplit-raw` passes, "adopt with guard" when only `ksplit` passes, and "reject" when neither does.

### Verdicts

| class | `ksplit` | `ksplit-raw` | verdict |
|---|---|---|---|
| `cutout` | FAIL: B against box in 9 of 24 cells; 3 cells below tent; halo at level 4 | FAIL: B against box in 15 cells; 4 below tent; spike and halo at levels 1 to 4 | reject |
| `cutout_blend` | FAIL: B against box in 2 cells (view 3, black); 8 cells below tent; flips at levels 3 and 4 | FAIL: 3 cells against box; 10 below tent; spike, halo and flips | reject |
| `blend` | FAIL: 9 cells below tent; decoded spike at levels 1 to 3; halo at level 4 | FAIL: 1 cell against box; 9 below tent; spike and halo | reject |

### What the numbers say

B cells by interval:
- "above 0": the interval lies wholly above 0;
- "below": the interval lies wholly below 0;
- "win": above 0 with a median over 0.005.

| class | `ksplit` against `box` | `ksplit` against `tent` | `tent` against `box` |
|---|---|---|---|
| `cutout` | 15 win, 0 below | 8 above 0, 3 below (Gaussian, white) | 5 above 0, 4 below |
| `cutout_blend` | 22 win, 0 below | 13 above 0, 8 below (Gaussian, views 0, 1, 3) | 13 above 0, 10 below |
| `blend` | 24 win, 0 below | 13 above 0, 9 below (Gaussian, views 0, 1, 3) | 12 above 0, 4 below |

- **K-split never scores below box.** `ksplit` has no B cell below box in any class. It wins every cell on `blend`. On `cutout_blend` it wins 22 of 24, the exceptions being the two black-background cells of view 3. Median gains on `blend` are 0.04 to 1.7 SSIMULACRA2 and on `cutout_blend` 0.02 to 1.9.
- **K-split against tent depends on the pixel filter.** `ksplit` lies above tent in 8 (`cutout`) to 13 of 24 cells, every one of them with the box pixel filter or in the anisotropic view 2. It lies below tent only with the Gaussian, in views 0, 1 and 3. Tent against box shows the same split, mirrored. This is the colour result of phase 1 again: the pixel filter decides between tent and a sharp filter. That makes the "not worse than tent" part of the rule the binding one.
- **On `cutout`, the gain is small and uneven.** 15 of 24 cells win against box. The black-background frames score below 0 for 18 to 42 of the 57 textures, where the silhouette dominates the score.
- **Alpha is safe by construction.** The encoder input's alpha is box's, bit for bit. After BC7, `ksplit` flips fewer alpha-test results against box than tent does. Means of flips against box at levels 1 to 4:

  | class | `ksplit` | `tent` |
  |---|---|---|
  | `cutout_blend` | 0.00058, 0.00092, 0.0012, 0.0016 | 0.00086, 0.0011, 0.0013, 0.0017 |
  | `cutout` | 0.00017, 0.00031, 0.00041, 0.00057 | 0.00034, 0.00053, 0.0006, 0.00085 |

  The flips guard (0.001) fails on `cutout_blend` for `ksplit` at levels 3 and 4 and for tent at levels 2 to 4. The coverage error is within 0.0001 of box's. Against mip 0's area-averaged mask (phase 1's IoU reference), all four configurations flip the same share to within 0.0001 (level 1: 0.0099 on `cutout`, 0.0225 on `cutout_blend`).
- **The clamp removes the overshoot; the guard alone does not.**
  - `ksplit` has no texel outside its footprint on the encoder input.
  - `ksplit-raw` has 5 % to 12 % of visible texels at level 1 outside it by more than 1/255. Its spike share on the encoder input is 0.0004 to 0.0018 at level 1.
  - `ksplit`'s decoded spike share sits a little above box's (blend level 1: 0.0017 against 0.0013). It is 0 before encoding, so the gap is BC7's.
  - Tent fails the same spike guard on every class (blend level 1: 0.0054).
- **Halo.** `ksplit`'s median halo at level 1 is about 1.6 times box's and a quarter to a half of tent's (`cutout_blend`: 0.00073, against 0.00044 for box and 0.0032 for tent). Its level-4 fails are at a few 1e-6.
- **A'**, the Lanczos-8 check, puts both K-splits above box and tent at levels 1 to 4 in every class (every interval above 0), and `ksplit-raw` above `ksplit` at levels 1 to 3, as it must by construction.

So Kaiser on alpha-weighted colour can be made safe: alpha untouched, the guard on transparent texels, and the footprint clamp for overshoot. Under the rule it does not replace box or tent, because it loses to tent wherever the Gaussian pixel filter is the judge. Without the clamp it fails every class on spikes. A production change would offer only the clamped form. The owner took that route: 3.5 offers Kaiser there as the user's choice.

Not measured:
- the resize path (every pick was a power of two);
- Mitchell;
- Kaiser widths other than 3;
- edge modes other than wrap;
- mesh thresholds other than 127;
- non-hair cutouts such as foliage;
- the AVX-512 BC7 path;
- in-game rendering;
- speed.

### Shimmer

Added at the owner's request: phase 1's shimmer guard, the one that keeps Kaiser opt-in on opaque colour, was not part of the rule above. Same 482 textures, commit 81ac5984. The rule was fixed and hashed before the run (SHA-256 `3c64a331dd43d27708e7754833c10ab02b8bf64e1fbc98390889bc9dcadd647d`); a six-texture probe of the harness ran after the hash, and the rule did not change.

- **Metric.** Phase 1's shimmer excess, unchanged, on each class's composite: the mean frame-to-frame change over the four sub-pixel offsets, minus the same for the supersampled mip-0 reference (box pixel filter). Four views and three backgrounds make 12 cells per class.
- **Guard.** Phase 1's, applied in all 12 cells: a candidate fails a cell where its median sits more than 1e-6 above box's. The same test against tent is reported. With shimmer added as one more guard, the class verdict follows the rule above.

Median shimmer excess on the grey background, in units of 1e-3 (`box` / `tent` / `ksplit`):

| class | view 0 | view 1 | view 2 | view 3 |
|---|---|---|---|---|
| `cutout` (n 57) | -0.321 / -0.553 / -0.344 | -1.826 / -2.131 / -1.708 | -3.614 / -3.821 / -3.662 | -1.299 / -1.572 / -1.249 |
| `cutout_blend` (n 367) | -1.584 / -2.854 / -1.800 | -3.749 / -4.827 / -3.871 | -4.046 / -4.337 / -4.074 | -1.750 / -2.162 / -1.815 |
| `blend` (n 58) | -0.613 / -1.131 / -0.657 | -1.036 / -1.325 / -0.977 | -1.511 / -1.713 / -1.463 | -1.251 / -1.524 / -1.200 |

| class | `ksplit` against box | `ksplit-raw` against box | against tent | class verdict with shimmer |
|---|---|---|---|---|
| `cutout` | FAIL: view 1 grey (+0.00012), view 3 grey (+0.00005) | FAIL: views 0 and 1, grey | both FAIL in all 12 cells | reject |
| `cutout_blend` | PASS: at or below box in all 12 cells | PASS | both FAIL in all 12 cells | reject |
| `blend` | FAIL: 8 cells in views 1 to 3, by 0.00003 to 0.00011 | FAIL: 8 cells in views 1 to 3 | both FAIL in all 12 cells | reject |

- **No flicker beyond the reference.** Every median is negative in every cell, so every chain changes less between frames than the reference. The number of textures with a positive excess is within 2 of box's for `ksplit` in every cell, and `ksplit`'s mean positive part is never more than 0.000011 above box's (largest: 0.00068 on `cutout`, view 0, white, where box has 0.00074). The fails are `ksplit` keeping more of the reference's change than box does: phase 1's caveat that this guard penalises kept detail applies.
- **Paired with box.** On `cutout_blend`, `ksplit` changes less than box: in all 12 cells the interval of the paired difference lies wholly below 0. On `blend` it changes less in view 0 and more in views 2 and 3 (intervals above 0), with view 1 straddling 0. On `cutout` the guard's fails come from the median of each configuration taken separately, on 57 textures: paired, no interval lies above 0, and 5 lie below.
- **The `cutout_blend` pass is thin.** It does not hold within either source alone. The hair library (271) fails one cell (view 2, white, +0.0000095). The atlases (96) fail five cells in views 2 and 3, by up to +0.00015.
- **Size.** The `blend` margins are of the same order as phase 1's `kaiser-ar` on opaque colour (+0.00007, +0.00006 and +0.00021 in views 1 to 3), the fail that keeps Kaiser an opt-in there.
- **Tent shimmers least** in every cell of every class. `ksplit` lies 0.00002 to 0.0012 above it.

The class verdicts stay "reject", since both candidates had already failed. Reading "against box" as only the rule's box-referenced parts (wins in B, decoded spike, flips, shimmer):
- On `cutout_blend`, `ksplit` wins 22 of 24 B cells with none below, passes shimmer, and fails flips at levels 3 and 4 (0.0012 and 0.0016, where tent has 0.0013 and 0.0017).
- On `blend`, it wins all 24 B cells and fails shimmer in views 1 to 3. Its decoded spike share is above box's at levels 1 to 3, a gap that comes from BC7, since the spike share before encoding is 0.

### What shipped

Tessalith 3.5.0 (Note NQ) allows `kaiser` beside `box` and `tent` on `cutout`, `blend` and `cutout_blend` sRGB colour. Mitchell stays box-only there, and HDR with alpha weighting stays box only.
- **Weighted Kaiser with the guard as measured:** the 1/255 floor and half the weighted tent's sum, the weighted tent as the fallback and the plain tent below that. The alpha is box's, bit for bit.
- **The clamp is on every Kaiser level and resize** (owner, 2026-12-10), HDR Kaiser included, and it is no longer a setting: `mips.anti_ringing` is read and ignored. So the shipped form is `ksplit`, never `ksplit-raw`. The cost is the one measured on opaque colour above, and it falls in view 0.
- **`mips.kaiser_width` is free but measured at 3 only.** The resize path is unmeasured. So are widths other than 3, edges other than wrap, thresholds other than 127, non-hair cutouts, AVX-512 and in-game rendering.
- **cs-max** has an unscoped Kaiser, so it now reaches these textures.
- **Speed**, as ratios of whole-convert wall time (VM, BC7, 12 PNGs of 2048², five runs each, medians), so they include the BC7 encode:
  - opaque Kaiser, 3.5 against 3.4.1: 1.02; against 3.4.1 with anti-ringing on: 1.01;
  - cutout: Kaiser against tent 1.10, against box 1.09;
  - blend: Kaiser against tent 1.07, against box 1.09.
  
  The cutout and blend inputs carry different alpha than the opaque ones, so their ratios to opaque Kaiser (0.87 and 0.86) are not a filter cost. Differences under about 2 % are noise.

## Cubemap blur calibration (Note NU6)

`cubemap.blur` is a GGX lobe at roughness `sqrt(0.12 x amount)`. The constant was fitted so that a blurred cubemap keeps about the contrast and highlights it kept under the Gaussian cone Tessalith used up to 3.4.

**Method.** Twelve vanilla-path cubemaps from a 1024 px pack, scaled to each style's face size and blurred in linear light by both. The first table compares sRGB luma over all six faces, GGX against the Gaussian: contrast is the ratio of standard deviations, highlights the ratio of the 99.9th percentiles, and the difference is RMS in 8-bit codes.

| Constant | Contrast | Highlights | Difference |
|---|---|---|---|
| 0.08 | 1.06 | 1.14 | 10.2 |
| 0.10 | 0.99 | 1.08 | 8.2 |
| **0.12** | **0.93** | **1.03** | **7.4** |
| 0.14 | 0.88 | 0.99 | 7.6 |
| 0.22 | 0.72 | 0.88 | 11.6 |

0.12 has the smallest difference. Single cubemaps range from 0.88 to 1.06 in contrast; small lights on black (the eye cubemap) peak 26 % brighter than under the Gaussian, with a wider faint glow.

**Why not the width.** Matching the half-width of one bright texel gave 0.22. That number ignores the tails, which hold much of a GGX lobe's light, so whole cubemaps came out flat. The lobe also takes 16 importance samples a texel, and the far ones read coarser source mips, which widens it further.

On a cube of small lights over a dark gradient, the contrast kept against the unblurred cube is below. Contrast here is the sum over the faces of the linear RGB standard deviation, so these numbers do not compare with the first table's:

| Style | Amount | Face | Old Gaussian | GGX at 0.12 | GGX at 0.22 |
|---|---|---|---|---|---|
| `vanilla_metal` | 0.6 | 32 | 0.298 | 0.298 | 0.200 |
| `room` | 0.35 | 128 | 0.434 | 0.408 | 0.281 |
| `eye` | 0.35 | 256 | 0.434 | 0.408 | 0.281 |
| `hd` | 0.1 | 512 | 0.785 | 0.698 | 0.563 |

The test `the_blur_keeps_the_contrast_of_the_old_gaussian` pins the GGX values within 12 % of the Gaussian ones.

## Next step

The owner rules on C1, C3 and a C2 default with these numbers. To try a setting yourself, put it under `[defaults]` in your project's `sdc.toml` (the example in [The verdict](#the-verdict)), convert, and compare the result in game; every mip key is listed in [Project config fields](../wiki/Project-Config-Fields.md#mipmaps).
