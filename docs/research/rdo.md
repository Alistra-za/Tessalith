# What Archive size saves

For mod and modlist authors packing textures into a BSA, this page shows what Tessalith's **Archive size** setting can save and where texture quality can suffer. To try it, choose **Balanced** in [Settings](../wiki/GUI-Main-Window.md#this-project) and compare your packed BSA with **Off**.

The measurements ran from 2026-11-30 to 2026-12-03. The initial sweep used `rdoproto-0b` (tree `e8f58f45`, baseline `b5d02196`). The alpha reruns used `rdoproto-1c` (tree `f915d224`). Production confirmation used release `sdc` builds `45193c6d` and `7b922d37`.

## What changes in the texture?

Rate-distortion optimisation (RDO) rewrites block symbols so the BSA's lossless LZ4 compressor can reuse more byte sequences. The DDS takes the same space on disk and in GPU memory. RDO can change what you see, including fine colour detail and the way light falls on a normal map. The shipped levels were not checked in game. The owner accepts visible artefacts at these levels.

Phase 1 compared archive compressors and tested ERT with linked LZ4 blocks across full mip chains. HC12 saved 0.1 to 0.4 % over HC9, and pricing ERT for LZ4 improved size at equal loss on most tested types. Phase 2 re-measured the levels against Tessalith's Pack rules, since the 1024 px corpus entries were all above the 256 KiB cutoff for independent blocks. The Phase 1 report and the Phase 2 CSVs live in the owner's rdo-research folder outside this repository.

The shipped pass uses the LZ4-native search from the Phase 2 trial. It prices the literals and matches in the original bytes as well as in each candidate. It restarts for every mip, so a preview that encodes a subset of mips can reproduce the exported bytes. For independent blocks, the search follows the 64 KiB grid at the mip's offset in the full DDS. For linked blocks, a mip is one stream unit. Matches can reach back up to 65,535 bytes within a unit. Tiny mips below four pixels on either side keep the encoded baseline.

## How were the levels picked?

The reference is the encoder input at every mip. Each loss is relative to the ordinary encode (lambda 0). Colour uses PSNR from squared error pooled over the mip chain. BC1 uses the worse of the NVIDIA and AMD decoder scores. Cutout uses RGBA. In the guarded reruns, colour with data alpha uses RGB because alpha is locked. The normal-map curve uses pooled mean-angle loss in angle-dB, `20 log10(sum angle at lambda / sum angle at Off)`. Pooling lets a tiny baseline angle contribute in proportion to its size.

The sweep priced each record with Tessalith's BSA sizer. `R` is the size of the HC9 LZ4 frame with 64 KiB blocks, plus the four-byte original length and the embedded name with its length byte. Independent blocks apply above the Pack cutoff. The sweep keeps each file's measured record size and loss after the per-mip guard, including records that are as large as Off or larger. Class saving `S = 1 - exp(mean(log(R / R(Off))))` gives each texture equal weight. Archive saving `A = 1 - sum(R) / sum(R(Off))` weights textures by their record sizes. The GUI table uses the class statistic `S`.

On the running maxima of loss and saving, interpolate `S(d)` at 0.01 dB steps from zero through `D = 3 dB`. The knee maximises `S(d)/S(D) - d/D`. The maximum has to reach 0.10. Extend the lambda sweep in four quarter-octave steps if its top loss is below 3.5 dB, up to lambda 64. A sweep that ends below `D` uses its actual maximum loss. The initial thinning check put every sampled knee within 0.98 quarter-octave steps of the full-grid result. The remainder of the BC7 sweep used even steps and the window within three steps of the knee.

For colour, Light takes half the knee's saving and Balanced takes the knee. Strong searches from 0.25 dB past the knee to 0.25 dB before the endpoint for the first point whose centred 0.5 dB slope is at most a quarter of the mean slope to the knee. It uses the end of the curve if the slope never gets that low. BC7 data uses pooled normal-angle increases of 2.5, 5 and 10 % for Light, Balanced and Strong. The sweep inverts the loss curve in log2(lambda), then confirms at the exact `f32` lambda. Intervals are 95 % percentile intervals from 1,000 texture bootstrap draws with seed 1.

## Where did the original curves bend?

Task 1 swept the Phase 1 sample, with some textures encoded in multiple formats. The CPU texconv reference (`-nogpu -bc x`) uses the same 136 BC7 textures and the same score reference. Its loss is in the knee's units. The later data-alpha reruns change the shipped knees and levels.

| Task 1 class | n | Knee dB [95 % CI] | Prominence [95 % CI] | S at knee [95 % CI] | texconv loss [95 % CI], S |
| --- | ---: | --- | --- | --- | --- |
| Bc7Colour | 46 | 0.71 [0.48, 0.84] | 0.204 [0.134, 0.268] | 6.45 % [4.32, 8.35] | 1.150 [1.026, 1.275], -0.09 % |
| Bc7ColourAlpha | 42 | 1.12 [0.76, 1.60] | 0.163 [0.067, 0.272] | 13.72 % [10.80, 17.89] | 3.135 [2.331, 4.054], 0.60 % |
| Bc7Data (normals) | 48 | 0.72 [0.55, 0.89] | 0.297 [0.223, 0.351] | 12.46 % [8.17, 16.65] | 4.027 [3.560, 4.624], 0.20 % |
| Bc1Colour | 42 | 0.55 [0.48, 0.70] | 0.271 [0.215, 0.321] | 9.76 % [7.45, 12.85] | |
| Bc3ColourAlpha | 34 | 0.48 [0.30, 0.83] | 0.405 [0.326, 0.468] | 20.58 % [17.33, 24.24] | |
| BC5 normal proxy | 48 | 0.78 [0.63, 1.15] | 0.235 [0.177, 0.297] | 11.73 % [8.44, 15.97] | |

The original BC7 colour-alpha prominence cleared 0.10, and 115 of its 1,000 bootstrap draws had no knee. The spread is a readout. The `enough` test compares the Balanced p90 with the smaller of twice the knee and the curve endpoint. Normal maps use per-file angle ratios and angle increases because a ratio can be large on a small starting angle.

| Task 1 class | Own knee p10 / median / p90 | Files with no knee | Balanced loss p10 / median / p90 | Above twice the knee | Enough |
| --- | --- | ---: | --- | ---: | --- |
| Bc7Colour | 0.48 / 0.76 / 0.96 | 23.9 % | 0.07 / 0.41 / 1.98 | 15.2 % | No |
| Bc7ColourAlpha | 0.34 / 0.65 / 0.98 | 9.5 % | 0.03 / 0.11 / 2.67 | 11.9 % | No |
| Bc1Colour | 0.43 / 0.66 / 0.81 | 11.9 % | 0.26 / 0.37 / 1.12 | 11.9 % | No |
| Bc3ColourAlpha | 0.15 / 0.41 / 0.70 | 5.9 % | 0.03 / 0.15 / 0.80 | 5.9 % | Yes |

For BC7 normals at Balanced, the original angle ratios at p10 / median / p90 were 1.0009 / 1.0305 / 1.4867 (increases of 0.002 / 0.017 / 0.129 degrees). The guarded rerun measured 1.0009 / 1.0212 / 1.4855 (increases of 0.002 / 0.013 / 0.129 degrees). With the mixed RGB/RGBA colour-alpha readout, the Balanced p90 was 2.86 dB against a 1.90 dB bound for BC7 and 0.75 against 0.62 for BC3. BC5 had no qualifying Balanced level.

The alternative knee is the first point where the marginal saving drops below one third of its mean for the first 0.5 dB. The last column shows the marginal saving over the quarter dB on each side of the original knee.

| Task 1 class | Knee at D = 2 / 3 / 4 | Alternative knee | Before / after, pp per 0.1 dB |
| --- | --- | ---: | --- |
| Bc7Colour | 0.42 / 0.71 / 0.91 | 1.85 | 0.52 / 0.45 |
| Bc7ColourAlpha | 0.97 / 1.12 / 1.60 | 2.78 | 1.00 / 0.83 |
| Bc7Data | 0.53 / 0.72 / 0.87 | 0.73 | 0.88 / 0.66 |
| Bc1Colour | 0.41 / 0.55 / 0.72 | 0.72 | 0.88 / 0.65 |
| Bc3ColourAlpha | 0.41 / 0.48 / 0.66 | 0.47 | 1.86 / 1.09 |
| BC5 normal proxy | 0.67 / 0.78 / 1.11 | 1.11 | 0.99 / 0.73 |

At the same endpoints the guarded knees were 0.64 / 0.95 / 1.10 for BC7 colour-alpha, 0.19 / 0.31 / 0.31 for BC3 colour-alpha and 0.51 / 0.70 / 0.84 for BC7 data. Their alternative knees were 1.28, 0.19 and 0.70. The guarded prominences were 0.2838 for BC7 colour-alpha and 0.4138 for BC3 colour-alpha. The prototype had a small LZ4 match-reach pricing bias. The production confirmation below uses the corrected core.

## What happens to alpha?

The first sweep flagged all six data-alpha groups (two colour classes at three levels). Their alpha-loss p90 was 3.57 to 9.07 dB above the class RGB loss, clearing the 1 dB flag threshold. At Balanced, BC7 data alpha lost 2.12 dB on average with a p90 of 6.52 dB, beside 0.61 dB RGB loss across that class. BC3 lost 5.99 dB on average with a p90 of 7.61 dB, beside 0.15 dB RGB loss.

Tessalith locks alpha when `alpha.policy = data` in `Bc7ColourAlpha`, `Bc3ColourAlpha`, `Bc7Data` and `Bc7Normal`. BC7 candidates keep every texel's decoded alpha equal to the original encoded block. BC3 keeps the encoded alpha half. The colour-alpha confirmation measured zero data-alpha loss at every level, across 22 BC7 and 14 BC3 files. The BC7 data confirmation matched decoded alpha against Off at every mip on all 20 data-alpha files. The pre-guard Balanced control differed on 15 of those files.

Cutout and cutout-blend guard the count of texels on the wrong side of the alpha threshold, even with coverage off. Pure blend can trade alpha. The Balanced blend proxies measured 0.597 dB RGBA loss in BC7 and 0.277 dB in BC3 (20 files each). Their alpha-only p90 is unmeasured. The BC7 channel guard also kept every previously exact guarded G endpoint in the original production check. On the original `_rmaos` sweep, Strong moved 44,486 more mid-value G texels to 0 or 255 than Off (0.49 % of 9,048,951). The owner accepted this clipping. That endpoint readout was taken at the original data lambdas.

## Where does the pre-filter help?

The initial bilateral trial measured BD-rate over the loss range shared by both arms. BC1 colour was the only class to meet the trial's threshold of a 2 % improvement with a CI below zero. It measured -3.20 % [-4.34, -2.10]. BC7 colour measured +2.75 % [1.50, 3.63], BC7 colour-alpha +1.77 % [0.69, 3.21] and BC3 colour-alpha +2.60 % [1.36, 7.52]. The two colour-alpha results predate the data-alpha guard. The cutout-only subsets measured +2.73 % [2.09, 4.06] for BC7 and +1.19 % [0.49, 2.12] for BC3.

The follow-up measured the three levels on 42 BC1 colour textures. Strong uses a radius-2 bilateral pass with spatial sigma 1.5 and range sigma 4 on every mip before BC1 encoding. The filtered pixels are the scoring reference for the search, and the encode of those pixels is the guard's fallback. The other levels and classes use unfiltered input.

At BC1 Strong the prototype's selected filter arm saved 5.86 % at equal loss. Its archive saving against Off was 19.16 %, compared with 15.04 % for the original unfiltered Strong. SSIMULACRA2 improved by 1.03 points [0.28, 1.80] on the top mip and 1.46 [0.79, 2.17] across mips of at least 8 px. Four top mips lost more than two points. The painting frame `framelc0105` dropped from 83.88 to 78.43. The owner accepted the filter on the mean.

## What did the shipped levels measure?

Each tuple is Light / Balanced / Strong. Loss is dB for colour and pooled angle-dB for BC7 data. The loss check passes inside its predicted 95 % interval or within 0.15 dB of its point prediction. The class saving `S` must also fall inside its predicted 95 % interval or within 1.0 percentage point of its point prediction. The table uses the later guarded BC7 data run.

| Class | n | Production loss | Production S | Archive saving A | Result |
| --- | ---: | --- | --- | --- | --- |
| Bc7Colour | 46 | 0.171 / 0.710 / 2.993 | 3.26 / 6.45 / 14.63 % | 2.17 / 4.68 / 11.63 % | All pass |
| Bc7ColourAlpha | 42 | 0.274 / 0.949 / 2.217 | 5.94 / 11.98 / 17.70 % | 4.18 / 9.37 / 15.51 % | All pass |
| Bc7Data | 48 | 0.2119 / 0.4137 / 0.8260 | 6.43 / 9.40 / 12.80 % | 4.55 / 6.50 / 9.12 % | All pass |
| Bc1Colour | 42 | 0.108 / 0.550 / 2.014 | 4.93 / 9.76 / 23.26 % | 3.94 / 8.20 / 20.39 % | Light and Balanced pass. Strong loss passes. Strong S accepted. |
| Bc3ColourAlpha | 34 | 0.030 / 0.309 / 0.550 | 9.59 / 15.88 / 17.75 % | 10.23 / 16.60 / 18.58 % | All pass |

At Balanced, BC7 opaque colour saved 4.68 % of archive bytes [3.10, 6.41], with mean RGB PSNR loss of 0.710 dB [0.503, 0.939]. The 15 % archive target was a readout. BC7 opaque colour reached 11.63 % [8.65, 14.89] at Strong. BC1 Strong reached 20.39 % [16.61, 24.34]. Its class statistic `S` came in 1.35 percentage points over the prototype prediction of 21.91 %. The owner accepted the difference and the table uses the production `S` of 23.26 % [18.51, 27.57]. Its loss prediction remains 1.915 dB [1.633, 2.219]. Production filters each mip individually. The prototype filtered the source before making lower mips.

The full intervals and pass marks are in `phase2/confirm/step3.csv`. Use `phase2/confirm/step3-bc7data-r30.csv` for the guarded BC7 data confirmation. It matched all 80 prototype data payloads at each level. The linked-block readout used 12 resized files per class with the same Balanced lambdas. BC7 opaque colour saved 7.03 % of archive bytes on that subset. See `phase2/confirm/readouts-linked.csv`. The crop index in `phase2/confirm/crops/index.csv` includes the worst Balanced block from each class.

## How much size does the guard leave on the table?

Each changed mip has its own measured LZ4 comparison. Tessalith keeps the candidate only if that mip's frame shrinks. The full BSA entry can compress across mips, so a per-level choice approximates its effect on the whole file.

At Balanced the best of Off, all candidates, single-level flips and shipped bytes beat the shipped pool by 301 B on the 244 independent-block files (0.0001 %) and 40 B on the 60 linked-block files (0.0009 %). Those gaps are lower bounds on the best combination's savings. Exact enumeration on 20 files found a 12 B gap in 14,755,460 B (0.00008 %). No file in this check grew above Off. These measurements predate the BC7 data-alpha rerun. The whole-file prices are in `phase2/confirm/step4-gap.csv` and `step4-exact.csv`.

The search uses LZ4 token costs to propose changes. The early design proposed the fast `lz4_flex` compressor for the keep decision. The guard and Pack both use vendored liblz4 1.11.1: at HC9 through 3.6 (the measurements on this page that name HC9), and at level 10 with `favorDecSpeed` from 3.7 ([LZ4 level 10 with favorDecSpeed](#lz4-level-10-with-favordecspeed)). The measured cost above is the cost of per-mip pricing against whole-entry pricing.

## Which textures share a lambda?

Tessalith resolves the format, sub-type and alpha policy first. A class shares one lambda per level, including the sub-types that only inherited a level. PSNR and normal-angle budgets were used to pick these class settings. A texture can land well above or below the class result.

| Class | Shipped knee [95 % CI] | Light / Balanced / Strong lambda bits | Sub-types and policies |
| --- | --- | --- | --- |
| Bc7Colour | 0.71 [0.48, 0.84] | `0x3d9660c6` / `0x3e356070` / `0x3f062570` | BC7 colour with `remove` alpha |
| Bc7ColourAlpha | 0.95 [0.61, 1.20] | `0x3da1ef92` / `0x3e973737` / `0x3f47bcd9` | BC7 colour with cutout, cutout-blend, blend or data alpha |
| Bc1Colour | 0.55 [0.48, 0.70] | `0x3f2829bd` / `0x3fd8c575` / `0x404787ed` | BC1 colour with `remove` alpha |
| Bc1Perceptual | 0.67 dB, no interval | `0x3f2767cf` / `0x3ffe3308` / `0x40858656` | BC1 colour with `remove` alpha under `encoder.perceptual` |
| Bc1Data | 0.26 dB, no interval | `0x3f00e7cc` / `0x3f8046d0` / `0x400c9562` | BC1 `rmaos` with `remove` alpha, plain or `channel` |
| Bc3ColourAlpha | 0.31 [0.21, 0.38] | `0x3e7ae4d5` / `0x3fb6cf75` / `0x400d9cb2` | BC3 colour with cutout, cutout-blend, blend or data alpha |
| Bc7Data | 0.63 dB RGBA, no interval | `0x3d927136` / `0x3e05aac3` / `0x3ecccccd` | BC7 `rmaos`, `skin_rfaos`, `flow`, `generic_two_channel`, `generic_data` |
| Bc7Normal | 0.70 [0.53, 0.88] angle-dB | `0x3d927136` / `0x3e05aac3` / `0x3f316b0c` | the eight BC7 normal sub-types, `normal` to `skin_detail` |

The colour types are `diffuse`, `landscape_diffuse`, `pbr_albedo`, `skin_albedo`, `glow`, `pbr_subsurface`, `pbr_fuzz`, `pbr_emissive`, `subsurface_tint`, `backlight_tint` and `ui_sky`. The curves use opaque colour, cutouts and data alpha. The original data-alpha samples were `landscape_diffuse` (BC7), `pbr_subsurface` and `pbr_fuzz`. The BC7 normals curve uses 10 `normal`, 8 `landscape_normal` and 30 `pbr_normal` files.

At the guarded data lambdas, `_rmaos` (30 files) lost 0.174 / 0.459 / 1.601 dB RGBA PSNR and saved 1.51 / 2.52 / 5.02 % of archive bytes. `coat_normal` (2 files) measured 0.6852 / 0.6956 / 0.7227 degrees mean angle from a 0.7012 degree baseline and saved 2.90 / 3.60 / 4.59 %. These are prototype readouts at the confirmed lambdas. The small coat-normal sample has no confidence interval.

| Inherited group at Balanced | Evidence | Loss [95 % CI] | Archive saving |
| --- | --- | --- | ---: |
| `pbr_emissive` | 11 sampled maps | 2.447 [1.646, 3.590] dB RGB | 13.95 % |
| `ui_sky` | 4 sampled maps | 1.707 [0.272, 3.143] dB RGB | 6.73 % |
| `subsurface_tint`, `backlight_tint` | 45 colour proxies each | 0.654 [0.456, 0.884] dB RGB | 4.16 % |
| `msn` | 48 normal-map proxies, scored as RGB before the BC7 data-alpha rerun | 0.533 [0.285, 0.849] dB RGB | 8.35 % |
| `skin_rfaos` | 30 `rmaos` proxies | 0.458 [0.301, 0.628] dB RGBA | 2.52 % |
| `generic_data` | 30 proxies | 0.467 [0.307, 0.640] dB RGBA | 2.57 % |

The other inherited combinations are unmeasured. For example, the `Bc7Normal` curve gives BC7 `detail_normal`, `skin_wet` and `skin_detail` a level without a dedicated sample, and the `Bc7Data` curve gives `flow` and `generic_two_channel` one. `skin_albedo` follows the colour classes. BC5 normals were tested as a proxy. They saved a median 4.14 % [1.45, 7.85] within the 10 % pooled angle budget, below the 10 % median saving required to qualify. BC5 therefore has no shipped RDO level.

RDO skips BC1 one-bit alpha, BC3 with `remove` alpha, complex material, complex grass, cubemaps, and grayscale or HDR sub-types. Perceptual BC7 and BC3 profiles are excluded because the sweep used linear error; perceptual opaque BC1 is its own class, measured below. `skin_rfaos` and `generic_data` get no BC1 class: only an `rmaos` was measured. BC7 also requires absent or linear BC7 weighting. Perceptual scoring beyond the BC1 filter check is outside the level fit.

## Perceptual BC1 and BC1 data (Note NR2)

Measured for 3.5 on a build of `0273179f5` with a bench-only lambda override (not committed), with the production encoders, the real RDO pass and size guard (`sdc convert` with the real presets), bytes sized with the Pack sizer and scored against an rgba8 reference of the same profile. A class passes when its median per-file record saving is at least 10 % within its loss budget, the BC5 rule's statistic. Colour classes budget a 3 dB mean colour PSNR drop (the knee rule's cap), read by interpolation between measured lambdas; the worst-channel loss is a check.

| Class | Files | Median saving at 3 dB | Geometric-mean S | Worst-channel check |
|---|---|---|---|---|
| Bc1Perceptual | 42 (30 `pbr_albedo` on cs-standard, 12 `diffuse` on vanilla-compact) | 20.19 % | 22.99 % | 15.4 % |
| Bc1Data | 60 (30 `rmaos`, plain and `channel`) | 16.48 % | 17.05 % | 13.48 % |

Per subset: `cs-standard` alone 22.27 %, `vanilla-compact` alone 14.20 % (worst-channel check 10.54 %, the thinnest margin); `rmaos` plain 14.62 %, `channel` 18.81 % (worst-channel 13.51 %). The levels use the colour knee rule on the pooled envelope (unfiltered arm): Bc1Perceptual's knee is 0.67 dB (Light 0.110 dB, Balanced 0.670, Strong 1.890) and Bc1Data's 0.26 dB (Light 0.000, Balanced 0.260, Strong 1.520); their lambda bits are in the class table above. The filtered Strong arm reaches 3.00 dB at lambda `0x40ae399e` (Bc1Perceptual, S 29.42 %) and `0x4068dce8` (Bc1Data, S 20.04 %), but only `Bc1Colour`'s Strong keeps the prefilter.

Two flags. BC1 data has no stated budget, so colour PSNR stands in (angle means nothing for an `rmaos`). On `channel` BC1 the mean loss misleads: the RDO error is plain MSE, so it undoes part of the channel weighting. The mean drop is negative at low lambda (-0.12 dB at lambda 0.25) while red and blue lose 0.27 dB, and at lambda 4 the mean is 2.75 dB with red at 3.94 and blue at 3.08 while green stays flat.

NL outputs (`nm`, the direction-weighted BC7 route) were measured against their angle budget: the pooled renormalised-angle ratio against the RDO-off `nm` baseline (n = 40: 30 `pbr_normal`, 10 `normal` with alpha removed), at the three BC7 data lambdas shipped then (`Bc7Normal` has the same Light and Balanced bits today).

| Level | Limit | Uniform RDO error | Weighted RDO error |
|---|---|---|---|
| Light | 1.025 | 1.0514 | 1.0387 |
| Balanced | 1.050 | 1.0981 | 1.0804 |
| Strong | 1.100 | 1.1997 | 1.1626 |

Every cell is over its budget, and the best point inside +10 % (Balanced) saves a median 4.12 % uniform or 3.57 % weighted, under the 10 % rule. The two `coat_normal` files alone stayed inside (Strong ratio 1.052 uniform, 1.033 weighted), too few to decide. So an NL job whose RDO runs takes the `std` route and `Bc7Normal`'s own angle budget holds.

- `VERDICT: NR2 Bc1Perceptual PASS 20.2 3.00 dB`
- `VERDICT: NR2 Bc1Data PASS 16.5 3.00 dB`
- `VERDICT: NR2 nm neither`
## Strong for BC7 data and normal maps (Note NS22)

The first BC7 levels treated every BC7 data sub-type as one class, scored in pooled normal angle. Strong cost an `rmaos` 1.6 dB RGBA PSNR and a normal map 12 % more mean angle, less than the 2.5 to 3 dB the other classes spend, so the owner asked on 2026-12-13 for a stronger Strong. 3.5 splits the class: `Bc7Data` (`rmaos`, `skin_rfaos`, `flow`, `generic_two_channel`, `generic_data`) is scored in PSNR and `Bc7Normal` (every BC7 normal sub-type) in mean angle. Light and Balanced keep their shipped lambdas for both.

The NIF team ran the trial on 2026-12-13 with a build of `feat/encoder-fixes` (`eb39b7fea`) and a local-only lambda override, on the sweep's corpus: 30 `rmaos` scored as RGB and RGBA PSNR, 48 normal proxies scored as pooled mean angle against the RDO-off encode. Sizes use the Pack sizer (HC9, 64 KB linked blocks). S is the geometric mean saving over textures and A is the archive saving defined above. Each target is one confirmation run with no bootstrap interval.

| Class | Target | Lambda (bits) | Loss | S | A |
| --- | --- | --- | --- | ---: | ---: |
| `Bc7Data` | before: shipped Strong | 0.292 (`0x3e957dbb`) | 1.601 dB RGBA, 1.756 dB RGB | 5.12 % | 4.53 % |
| `Bc7Data` | **2.5 dB RGBA (shipped Strong)** | 0.4 (`0x3ecccccd`) | 2.507 dB RGBA, 2.701 dB RGB | 6.87 % | 6.14 % |
| `Bc7Data` | 3.0 dB RGB | 0.434 (`0x3ede374a`) | 2.795 dB RGBA, 2.999 dB RGB | 7.42 % | 6.64 % |
| `Bc7Normal` | before: shipped Strong | 0.292 (`0x3e957dbb`) | +11.96 % mean angle (0.981 angle-dB) | 12.12 % | 8.55 % |
| `Bc7Normal` | +25 % mean angle | 0.556 (`0x3f0e5f5e`) | 1.933 angle-dB | 16.74 % | 12.41 % |
| `Bc7Normal` | **+33 % mean angle (shipped Strong)** | 0.693 (`0x3f316b0c`) | 2.466 angle-dB (mean angle 0.920 to 1.223 degrees) | 18.88 % | 14.25 % |
| `Bc7Normal` | +41 % mean angle | 0.820 (`0x3f51eeef`) | 2.966 angle-dB | 20.69 % | 15.85 % |

Why these picks. A data map's RGBA loss is smaller than its RGB loss because the `rmaos` alpha carries data and barely moves, so the pick is the point where the RGBA loss reads 2.5 dB (`0x3ecccccd` is a measured grid point, 2.507 dB). Light and Balanced stay as shipped. Normals have no knee in the range: the curve keeps rising (the ratio is 2.20 at lambda 2), so the pick is a budget, +33 % in the middle of the three tested. Lambda is sensitive on `rmaos` past Strong (a 2 % change moves loss by about 0.07 dB), so treat 2.5 dB as 2.5 plus or minus 0.1.

The raw runs (every grid point, the scripts and `analysis.md`) are in the NIF team's bench folder `bench/rdo-trial-2026-12-13`, outside this repository. Production changes: `RDO_ENCODE_ID` is `t5`, and `rdo.json` pins a Strong output for each class.
## How much longer does conversion take?

These are release `sdc` ratios over **Off** on the Linux test VM under Wine, six cores. Both runs include loading, mips, encoding and writing. The figures are ratios of minimum wall times over three rounds, eight textures per class. They are presented as measured (RDO-C-R32).

| Class and level | 1 job | 16 jobs | 1 job with Wine startup removed |
| --- | ---: | ---: | ---: |
| Bc7Colour Balanced | 8.39x | 4.42x | 12.82x |
| Bc7ColourAlpha Balanced | 11.89x | 7.70x | 14.37x |
| Bc7Data Balanced | 12.95x | 7.85x | 15.99x |
| Bc1Colour Balanced | 11.13x | 4.01x | 24.98x |
| Bc1Colour Strong | 10.37x | 3.77x | 23.20x |
| Bc3ColourAlpha Balanced | 6.62x | 2.61x | 14.52x |

Across the three BC7 classes the combined Balanced ratio was 11.03x at one job and 6.36x at 16 jobs. The compiled bilateral filter took about 0.75 % of the BC1 Strong RDO pass's time at one thread. See `phase2/scratch/t8/results/ratios.csv` for the VM runs. Live encode and the 3D set preview bypass RDO to keep editing responsive. To see RDO in the preview, use [Encode now](../wiki/GUI-Texture-Panel.md#reading-the-panel).

## LZ4 level 10 with favorDecSpeed

In 3.7 Pack moves from liblz4 HC level 9 to level 10 with `favorDecSpeed` (owner, 2026-12-20, after a benchmark of compressed archive entries outside this repository, read from RAM on one thread: decode 1.10x as fast for 0.83 % more frame bytes). The guard prices each changed mip with Pack's compressor, so it can follow Pack or keep level 9 as a proxy of its own. Measured on 2026-12-20 at `462709886`, built twice: arm A as shipped, arm B with the shim's `compressionLevel = 10` and `favorDecSpeed = 1` (a local build, not committed).

**Decisions.** The engine's own pass (the `rdo_probe` test) ran each class at Light, Balanced and Strong at its shipped lambda, on the Phase 2 corpus and the NR2 sets: 1,038 textures-at-a-level per arm, 11,418 mips. The search never calls the compressor, and both arms made byte-identical candidates. The guard priced 6,842 changed mips. Level 10 gave 4,408 of them other frame sizes, and 14 decisions changed, in 14 textures-at-a-level. The other five classes changed none.

| Class | Files | Priced mips L / B / S | Kept, now rejected | Rejected, now kept |
| --- | ---: | --- | ---: | ---: |
| Bc7Colour | 46 | 265 / 281 / 313 | 1 | 0 |
| Bc7ColourAlpha | 42 | 236 / 263 / 278 | 1 | 3 |
| Bc3ColourAlpha | 34 | 216 / 228 / 231 | 7 | 2 |
| Bc7Data, Bc7Normal, Bc1Colour (Strong filtered), Bc1Perceptual, Bc1Data | 30, 50, 42, 42, 60 | 4,531 in all | 0 | 0 |

**Time.** Linux VM under Wine, six threads, three interleaved rounds, best round per arm and cell, ratios B / A. `crates/bcrdo/examples/rdo_pass_speed.rs` times the search and the guard as the engine runs them, on four files per class at all three levels. Its candidates, frame sizes and decisions match the probe's on every mip of 17 of the 24 cells (Bc7Colour, Bc7ColourAlpha, Bc7Data, Bc1Colour Light and Balanced, Bc1Data, Bc3ColourAlpha), on the VM as on the PC. The other 7 time near-production inputs: Bc1Colour Strong starts from the unfiltered encode; three of the four Bc7Normal files have alpha removed, and their Off encode takes the direction-weighted route the pass does not use; and the timed Bc1Perceptual rows read a BC1 decode as their reference (with the 8-bit export instead, every mip matched on the PC).

| Class | Guard share of the level 9 pass | Guard B / A | Pass B / A |
| --- | ---: | ---: | ---: |
| Bc7Colour | 0.56 % | 1.165x | 0.9917x |
| Bc7ColourAlpha | 0.39 % | 1.160x | 0.9960x |
| Bc7Data | 0.71 % | 1.354x | 1.0031x |
| Bc7Normal | 0.53 % | 1.288x | 1.0035x |
| Bc1Colour | 0.54 % | 1.265x | 1.0047x |
| Bc1Perceptual | 0.56 % | 1.256x | 0.9977x |
| Bc1Data | 0.62 % | 1.403x | 1.0063x |
| Bc3ColourAlpha | 2.86 % | 1.494x | 1.0161x |
| All 24 cells | 0.64 % (3.00 s of 468.4 s) | 1.310x | 1.0005x |

The pass column is measured, and its search times vary between runs. With the search time held constant, the pass ratio is 1 + share x (guard ratio - 1): about 1.002x for all 24 cells. On that assumption, at a guard ratio of 1.310x, the guard would have to be about 97 % of the pass to reach 1.30x. `sdc convert` of two files per class and level (24 cells, Wine start included) took 1.0011x as long. `sdc pack` of a 114-file PBR texture mod (585 MB of DDS, which level 9 stores in 542 MB, 7.4 % smaller) took 1.047x as long and wrote 0.008 % more bytes. That folder barely compresses, so it shows little of the level's cost; the frames in the entry benchmark grew 0.83 %.

**Saving at equal loss.** Every output of both arms and Off was sized as a Pack record at level 10 + fds and scored as in the sections above (colour PSNR, RGBA for Bc7Data and cutouts, pooled angle-dB for Bc7Normal). Per class and level the two arms differ by at most 0.005 dB of loss and 0.0013 percentage points of S. Interpolated at equal loss and averaged over the loss range both reach, S is higher with the level 10 guard by a mean of 0.0073 percentage points in Bc7ColourAlpha (at most 0.0243) and 0.0006 in Bc3ColourAlpha (at most 0.0012); in the other six classes the mean difference is 0.0000.

The guard follows Pack: with level 10 + `favorDecSpeed` the whole RDO pass measured 1.0005x as long (about 1.002x with the search time held constant), well under the 1.30x limit, and keeps the guard's choice true to the archive.

- `VERDICT: LZ4L10 rdo-guard same-compressor 1.0005x whole pass (guard 1.310x, 0.64 % of the pass; 9 + 5 of 6,842 decisions change)`

