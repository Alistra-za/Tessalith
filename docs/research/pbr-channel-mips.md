# Mips of PBR channels

How each channel of a PBR or complex-material texture should be averaged into its smaller mips, what published sources and engine code say about it, and what Tessalith does. Sources read 2026-12-21 and 2026-12-22. The render test ran on 2026-12-22 on a port of the variance bake of commit a14033d25, with the constant varied. What Tessalith does is described as of commit c3701e567.

Each claim carries its confidence:
- **Consensus:** several independent sources agree.
- **One source:** a single paper, engine or page says it.
- **Ours:** our own derivation or computation. No publication backs it.

Notation: r is the stored perceptual roughness, α = r² is the GGX width the shader uses, and gloss is 1 − r.

## Why one rule doesn't fit every channel

A mip texel stands for a patch of the full-size texture. The right stored value is the one that makes the shader return the patch's average light. If the light depends linearly on the stored value, the plain average is exact. If it doesn't, the plain average is biased.

So the rule is: **average in the space the shader is linear in** (ours). Most PBR channels pass that test well enough for a plain average. Three kinds don't: roughness, cutout alpha and directions. [Mipmap filters, normal maps and alpha coverage](mipmaps-and-alpha.md) covers the filters, cutout coverage and the steps every texture shares.

## Channels that take a plain average

No source we read gives a mip rule for any of these, so the reasons are ours unless marked.

- **Metallic.** [OpenPBR](https://academysoftwarefoundation.github.io/OpenPBR/) defines metalness as the fraction of the surface that is metal (one source), and a fraction averages exactly. A threshold would flip whole distant regions between metal and non-metal. In-between values are still an approximation, because shading isn't linear in metallic: one paper calls them potentially meaningless and filters after shading instead ([Stochastic Texture Filtering](https://arxiv.org/abs/2305.05810)), which a stored mip chain can't do.
- **AO and cavity.** Shadowing factors, stored linear.
- **Fuzz, coat, subsurface and wetness weights, thickness.** Mix amounts. A plain average is exact for a linear mix.
- **Emissive colour.** Averaged as light, so sRGB is decoded first.
- **Height.** Plain parallax samples ordinary averaged mips. Max mips serve only a ray march that walks the mip pyramid (consensus on that use: [Tevs et al. 2008](https://hgpu.org/?p=1125), abstract only, and [Ki and Oh](https://faculty.digipen.edu/~gherron/references/References/SurfaceDetail/KiH-TA07-IPDM.pdf), who keep both chains).
- **Blended opacity.** A plain average is already the right opacity. Cutout alpha needs [its coverage kept](mipmaps-and-alpha.md#result-5-alpha-tested-mips-lose-coverage-unless-rescaled) instead.

## Specular level

Engines store the dielectric reflectance F0 in two ways:

| Engine | F0 from the stored value s | A plain average of s is | Confidence |
|---|---|---|---|
| Unreal | 0.08 × s | exact | One source for 0.08 ([forum reading of the shader](https://forums.unrealengine.com/t/correct-value-of-specular-for-pbr-materials/487741.md)); Epic's docs only say 0.5 is about 4 % |
| [Filament](https://google.github.io/filament/main/filament.html), [Frostbite](https://seblagarde.wordpress.com/wp-content/uploads/2015/07/course_notes_moving_frostbite_to_pbr_v32.pdf) | 0.16 × s² | too low: 3 % for a mix of 0.5 and 0.35, half for a mix with 0 (ours) | Consensus on the formula |
| Community Shaders PBR, `_rmaos` A | s × the material's specular level | exact | One source, read in the code ([Lighting.hlsl](https://github.com/community-shaders/skyrim-community-shaders/blob/51e9f492c2aca9c31a0bc26c279894f152c21c32/package/Shaders/Lighting.hlsl#L2424)) |

Every Skyrim and Community Shaders path we read that uses a value as specular multiplies by it: `_n` alpha, the red of a model-space `_s`, `_rmaos` A and the alpha of the skin shader's extra map (read at Community Shaders commit 51e9f49). The vanilla shader variable is called glossiness, but it scales the highlight. The highlight's width comes from the mesh.

**What Tessalith does:** a plain average of the stored value. Decoding with 0.16 × s² first would push mixed mips up by as much as 64 codes, where a quarter of the texels hold 1 and the rest 0; an equal mix of the two goes up by 53 (ours).

Two limits:
- **The same alpha can mean something else.** Skin shading without the extra map turns `_n` alpha into roughness through per-material constants, which a texture converter can't see.
- **Specular and roughness are averaged apart.** Where shiny texels are also the smooth ones, the mip keeps the total energy but loses the peak. In one worked GGX case (r 0.3 at F0 0.04 beside r 0.8 at F0 0, viewed head on, averaged with Tessalith's rule) the peak comes out about 16 times too dim; with the F0 values swapped it is about 3 times too bright (ours). No source filters the two together.

## Roughness and gloss: what to average

Three candidates, always in this order from glossiest to roughest: the mean of r, the mean of α = r², and the root mean square of α (averaging α² = r⁴). For half r 0.2 and half r 0.8 they give 0.50, 0.58 and 0.67.

**Averaging α² is derived for Beckmann, not for GGX** (consensus). [LEAN](https://userpages.cs.umbc.edu/olano/papers/lean/lean.pdf) and [LEADR](https://perso.liris.cnrs.fr/victor.ostromoukhov/publications/pdf/SAsia2013-LEADR.pdf) average the variance of the surface slopes, which for Beckmann is α²/2. GGX slopes have no finite variance ([Dupuy et al. 2015](https://perso.liris.cnrs.fr/victor.ostromoukhov/publications/pdf/EGSR2015_BRDF.pdf)). Papers that use the Beckmann sum on GGX anyway call it a proxy ([Kaplanyan et al. 2016](https://research.nvidia.com/sites/default/files/pubs/2016-06_Filtering-Distributions-of/NDFFiltering.pdf)) or say it can blur highlights too much ([Tokuyoshi and Kaplanyan 2019](https://doi.org/10.1145/3306131.3317026), [2021](https://jcgt.org/published/0010/02/02/), [Weier and Belcour 2020](https://jcgt.org/published/0009/02/03/paper.pdf)).

**For GGX the evidence favours averaging α** (medium confidence):
- Dupuy et al. recover GGX α from the mean absolute slope. That mean is linear over a mixture, so it gives exactly the mean of α. The estimator is theirs, the step to mixtures is ours.
- The spread of the projected half-vectors stays finite for GGX. Matching it lands within 7 % of the mean of α, in r, on six test mixtures (ours).

**It isn't settled.** We fitted one GGX lobe to each of six mixtures by several criteria (ours, computed on the lobes, not on textured surfaces):

| What the fit keeps | Best r for the 0.2 / 0.8 mix | Closest rule over the six mixtures |
|---|---|---|
| Projected spread | 0.575 | mean α, 5 of 6 |
| 90 % of the lobe's mass | 0.654 | α², 6 of 6 |
| Slope variance cut at 80° | 0.636 | α², 5 of 6 |
| Shape of the log lobe | 0.637 | α², 4 of 6 |
| Peak height | 0.238 | none: every rule is too rough, the mean of r least |
| Shading under a point light, squared error | 0.258 | none, the same way |

Energy reflected head on splits too: over five mixtures α² is closer in three, α in one and r in one, with worst errors of 24 % for α² and 10 % for α (ours).

**Engines average the stored value.** We found no engine that averages α², and none that averages α. The [Filament prefilter tool](https://raw.githubusercontent.com/google/filament/main/tools/roughness-prefilter/src/main.cpp) and [Godot](https://raw.githubusercontent.com/godotengine/godot/master/core/io/image.cpp) use ordinary mips of the roughness map, and [Valve](https://media.steampowered.com/apps/valve/2015/Alex_Vlachos_Advanced_VR_Rendering_GDC2015.pdf) box-filters gloss. [Call of Duty: WWII](https://advances.realtimerendering.com/s2018/MaterialAdvancesInWWII-course_notes.pdf) averages normals whose length encodes gloss, which its notes show equals averaging the lobes themselves. So Tessalith's rule rests on the GGX statistics above, not on common practice.

**What Tessalith does:**
- **`_rmaos` and `_rfaos` red, and `_cnr` alpha kept as data:** each smaller mip stores the square root of the mean r², with the normal variance of the next section added where the bake is on. Mip 0 keeps its value. When the texture is resized, the red is averaged the same way and the `_cnr` alpha plainly. ([DECISIONS](../../.claude/DECISIONS.md) Note PR7)
- **Complex `_m` green (gloss):** the same rule on r = 1 − g, in every mip except the smallest one written. That one keeps the plain average, weighted by alpha when `alpha.policy` is `cutout`, `blend` or `cutout_blend`. Community Shaders decides from that mip alone whether the map is complex: with the rule there too, 3 of 200 generated maps changed to plain, because the mip came too close to grey (ours). The opt-in gloss bake works from the mean of (1 − g)², which is an α, and adds the normal variance of the next section to its square. In the smallest mip it changes only the texels where the normal map has variance. An `_m` with `color.content = srgb` is averaged in linear light in every mip, and never baked. A resize averages gloss in linear light there too, and as stored with linear content. (Note PS3)

A gloss map also has to name its convention. HDRP and Frostbite use 1 − r, as Tessalith does. Call of Duty: WWII stores an exponent, and averaging that as if it were 1 − r is wrong.

## Normal variance: how much roughness to add

Averaged normals come out shorter where they point different ways. [The normal map section](mipmaps-and-alpha.md#result-3-normal-maps-need-renormalising-and-a-roughness-bake) shows how that length gives κ, the concentration of the normals (a high κ is a flat surface). The engines below turn κ into extra roughness as c/κ. They disagree on c:

| Source | c | Added to |
|---|---|---|
| [Unity HDRP](https://raw.githubusercontent.com/Unity-Technologies/Graphics/master/Packages/com.unity.render-pipelines.core/ShaderLibrary/CommonMaterial.hlsl) | 0.5 | α² |
| [Frostbite](https://seblagarde.wordpress.com/wp-content/uploads/2015/07/course_notes_moving_frostbite_to_pbr_v32.pdf), after The Order | 0.5 | α² (our reading of its variable) |
| [The Order: 1886](https://blog.selfshadow.com/publications/s2013-shading-course/rad/s2013_pbs_rad_notes.pdf), equation 37 | 0.5 | α² |
| The Order: 1886, code listing in the same notes | 1 | α² (our reading of its variable) |
| [Filament prefilter tool](https://raw.githubusercontent.com/google/filament/main/tools/roughness-prefilter/src/main.cpp) | 0.5 | the stored value squared: r² = α for a perceptual map (our reading) |
| [Godot](https://raw.githubusercontent.com/godotengine/godot/master/core/io/image.cpp) | 0.75 | the same |
| [Karis, Epic](https://graphicrants.blogspot.com/2018/05/normal-map-filtering-using-vmf-part-3.html) | 2 | α² |
| **Tessalith** | **1** | **α²** |

**Tessalith uses 1/κ, twice HDRP's term** (Note PS1). `variance_add` in [`bake/mod.rs`](../../crates/engine/src/bake/mod.rs) adds min(1/κ, t²) to α², where t is `mips.bake_clamp` (0.25 by default). The clamp limits the added variance, not the roughness: at 0.25 a mirror-smooth texel can still reach r = 0.5, the fourth root of 0.0625. The noise floor that skips nearly flat footprints is our own addition. One level adds min(0.5/κ, t²) instead: the smallest written mip of a baked complex `_m`, which Community Shaders reads to decide whether the map is complex. That mip is the same as if every level used 0.5/κ. Turning the bake on can still change it, and so the decision.

**1 is our choice; the render test below doesn't settle it.** With the clamp at 0.25, going from 0.5 to 1 lowers the error in linear light from 0.156 to 0.136 and raises the L* error from 5.11 to 5.37. Going on to 2 gains less in linear light (0.131) and costs more in L* (5.79).

**The number of sources at 0.5 overstates the support.** They form one line: Frostbite, HDRP and the Filament tool all cite The Order, whose equation follows equation 21 of [Han et al. 2007](https://cs.columbia.edu/cg/pdfs/123-normalmap.pdf). Han's roughness isn't GGX α. Matching his lobe to a Beckmann one turns the same rule into c = 2, but that depends on which angle his source measures, and we couldn't check it (ours).

**The case for 2 is a Beckmann case.** Karis gives 2 and calls The Order's values an error (one source). Converting the rules of Kaplanyan et al. and [Toksvig](https://developer.download.nvidia.com/whitepapers/2006/Mipmapping_Normal_Maps.pdf) also gives about 2 (ours). For GGX, matching the projected spread wants anything from 0.54 on smooth, mildly bumpy texels to 2.35 on rough, very bumpy ones (ours), so no single constant fits.

The Order reports that its bake matched ground truth slightly better than Toksvig's, which came out rougher (one source). Nobody we found published numbers for the choice, so we rendered it.

### Render test: the two metrics disagree

We shaded every full-size texel and averaged the light, then compared that with one shaded texel per mip that used the averaged normal and the baked roughness. Everything here is ours.

- **Material:** GGX, five constant roughnesses from r 0.1 to 0.7, metal (F0 0.6) and dielectric (F0 0.04).
- **Bumps:** noise, ridges in two directions and round bumps, at five strengths. Mips 1 to 5 of a 256 px tile on a gently curved dome.
- **Light:** a sun disc, a wide area light, a smooth environment, and sun plus environment.
- **Scores:** relative RMS error in linear light (L2), and the error in CIE L* after tone mapping. About 1 L* is a just-visible step.

Views at 0 and 45 degrees; lower error is better, and a peak of 1 is right:

| Variant | Linear L2 | L* error | Highlight peak |
|---|---|---|---|
| No bake | 0.264 | 5.36 | 1.44 |
| c = 0.5, no clamp | 0.155 | 5.09 | 0.94 |
| c = 1, no clamp | 0.129 | 5.32 | 0.84 |
| c = 2, no clamp | 0.120 | 5.79 | 0.74 |
| c = 0.5, clamp 0.25 | 0.156 | 5.11 | 0.95 |
| **c = 1, clamp 0.25 (Tessalith's default)** | 0.136 | 5.37 | 0.88 |
| c = 2, clamp 0.25 | 0.131 | 5.79 | 0.82 |

- **Linear light prefers 2, tone-mapped light prefers 0.5.** GGX has a long tail: a lobe wide enough to match the highlight's core is too bright around it. A Beckmann lobe on the same kind of bumps wants 2 by both scores, as the theory says.
- **Baking beats not baking** by a wide margin in linear light at every c. In L* a still image shows little difference, and c = 2 scores worse than no bake.
- **The best c moves** with the light (a smooth environment wants about half of what the sun wants), base roughness and material, and hardly with bump strength. Picking c separately for every roughness, material and bump type gains 4.7 % in L2 and 13 % in L*.
- **The clamp decides strong bumps, c decides mild ones.** At c = 0.5 the clamp hardly acts; at c = 1 it raises L2 from 0.129 to 0.136. It removes 63 to 75 % of the difference between constants at the strongest bumps (slope 0.6, all views) and none at slope 0.1.

**Limits of the test:**
- It says nothing about [what to average](#roughness-and-gloss-what-to-average): roughness was constant over each tile.
- It isn't Community Shaders' renderer. It has no shadowing between bumps, multiple scattering, split-sum environment, trilinear or anisotropic filtering, or TAA.
- Still images only. Shimmer in motion, a main reason to bake, wasn't measured.
- The bumps are synthetic, with few steep slopes. Rare steep slopes would favour a larger c. The normals weren't quantised or block-compressed.
- L* after one tone map is a simple score and weights dark areas around metal highlights heavily.
- At 75 degrees the best c depends on how the reference treats texels facing away from the camera, so those rows decide nothing and are left out above.
- Every case counts equally. Another mix of lights and materials would shift the averages.

So the test doesn't prove 1 right. It shows that a larger constant trades one kind of error for another.

## Coat, fuzz and sheen roughness

- **Coat:** its variance should come from the normal that shades the coat (ours). At runtime Filament widens coat roughness from the geometric normal ([surface_shading_lit.fs](https://raw.githubusercontent.com/google/filament/main/shaders/src/surface_shading_lit.fs), one source). Tessalith bakes a `_cnr`'s own directions into its own alpha.
- **Sheen and fuzz:** Filament applies the same runtime filter to sheen (one source). The variance sum has no derivation for the microfibre lobe of [Estevez and Kulla](https://blog.selfshadow.com/publications/s2017-shading-course/imageworks/s2017_pbs_imageworks_sheen.pdf) or for OpenPBR's fuzz (ours). Tessalith's fuzz channels are weights, so the question doesn't arise.

## Normals and directions

- **Tangent normals:** average X, Y and Z, read the length for the roughness bake, renormalise, and only then drop Z for BC5. The parts are well sourced ([Toksvig](https://developer.download.nvidia.com/whitepapers/2006/Mipmapping_Normal_Maps.pdf), [van Waveren and Castaño 2008](https://developer.download.nvidia.com/whitepapers/2008/real-time-normal-map-dxt-compression.pdf)); the order is ours. It is what Tessalith does by default.
- **Flow whose length means speed:** average and don't renormalise, because a new length is a new speed. The format is consensus ([Grimes 2011](https://www.hlportal.de/files/GDC2011_BronwenGrimes_NonstandardTextures.pdf), [Vlachos 2010](https://alex.vlachos.com/graphics/Vlachos-SIGGRAPH10-WaterFlow.pdf)), the mip rule ours. Tessalith treats a hair `_flow` this way.
- **Hair flow packed beside a normal:** Tessalith averages the two halves apart and brings each back to unit length (Note PP3).
- **Hair and anisotropy tangents** can point either way along the strand, and opposite texels cancel in a plain average. Averaging doubled angles avoids that ([structure tensor](https://en.wikipedia.org/wiki/Structure_tensor), one source; using it for mips is ours). Tessalith doesn't do it.

## OpenPBR has no mip rule

[OpenPBR 1.1.2](https://academysoftwarefoundation.github.io/OpenPBR/) says nothing about mips, texture packing or specular anti-aliasing (one source, read through a summarising tool). It sets α = r², as [Unreal](https://blog.selfshadow.com/publications/s2013-shading-course/karis/s2013_pbs_epic_notes_v2.pdf) and [Filament](https://google.github.io/filament/Filament.md.html) do (consensus), so a roughness map means the same in all three.

## Lookup: what Tessalith does per channel

"Plain" is an average of the stored values. Confidence is for the rule, not for the code.

| Channel | Use for | Smaller mips | Confidence |
|---|---|---|---|
| Roughness | `_rmaos` R, `_rfaos` R, `_cnr` A | mean r², stored as its root, plus normal variance at 1/κ up to the clamp | Medium for the average; the constant is unsettled |
| Gloss | complex `_m` G | mean (1 − g)², stored as 1 minus its root, plus opt-in variance. The smallest written mip keeps its plain average wherever the bake adds nothing | As roughness; the smallest mip is kept for the complex-material check |
| Specular | `_n` A, `_s` R beside an `_msn`, `_rmaos` A, `_rfaos` A | plain | High: every shader path read is linear |
| Metallic | `_rmaos` G, complex `_m` B | plain | Ours |
| AO, masks, weights | `_rmaos` B, `_rfaos` G and B, `_f` A, `_s` A | plain | Ours |
| Height | `_p`, complex `_m` A | plain | Ours; max mips only for pyramid ray marching |
| Emissive | `_g` | in linear light | Ours |
| Cutout alpha | colour alpha | coverage kept at the threshold | Consensus |
| Tangent normal | `_n`, `_cnr` RGB | average XYZ, renormalise | Consensus for the parts |

## What we couldn't check

- Unreal's composite-texture formula and its 0.08 factor in the source: both need an Epic account.
- Belcour 2018, Pixar's "Geometry into Shading" and the paper behind Han's lobe angle: not available to us.
- Any published comparison of roughness averaging rules against a rendered reference: we found none, and our render test doesn't cover it.
- Real Skyrim textures. Every number marked ours comes from generated data.
