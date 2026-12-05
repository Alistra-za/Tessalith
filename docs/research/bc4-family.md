# BC4-family block search: BC3 alpha, BC4 and BC5 (2026-10-31)

Why Tessalith's BC3 alpha trailed NVTT and Compressonator by about 2 dB on cutouts, and whether a better BC4 block search fixes that and also helps BC4 and BC5. The cross-encoder rows for these formats are in [BCn encoders by format](encoder-benchmark.md#bc4-and-bc5); the luma-weighted BC1 experiment run alongside this study is in [Luma-weighted BC1 error](encoder-benchmark.md#luma-weighted-bc1-error-2026-10-31).

Short answer:
- The cause is in rgbcx's BC4 block search, not in the engine. rgbcx anchors both BC4 modes on the block's overall minimum and maximum. In the 6-value mode that pins the endpoints next to 0 and 255, so the mode's free 0 and 255 entries are wasted.
- A search that also anchors the 6-value mode on the block's inner range, plus least-squares refits and a small local search, gains **+3.40 dB** on cutout alpha (NVTT −highest: +2.01 dB). It also gains **+0.99 dB** on smooth alpha, **+0.15 dB** on BC4 masks and **+0.10 dB** on BC5 normals. No block gets worse under the round-to-nearest decoder, and the BC4 search takes about **2×** as long.
- A coverage guard on BC3 alpha costs 0.22 dB of that gain and **halves** the cutouts' alpha-test errors at 128.

## Method

- **Corpus and decoder.** The bench sets the BC3/BC4/BC5 rows use (F:\ai\dds\bench). Round 3 (n = 91 to 98 per set): `cutout_real`, `alpha_real`, `packed_real` and `stray_real` as BC3 alpha, `mask_real` as BC4 (R), and `normal_real` as BC5 (R, G). Rounds 1 and 2 (n = 2 to 7) are a cross-check. Every block is decoded with bcdec's round-to-nearest BC4 weights, which the vendored rgbcx searches with since DECISIONS T13. The metrics are the runners' own: `a_psnr`, `coverage_err_pct` (alpha ≥ 128 mismatch, in percent of texels), `c0_psnr`, `rg_psnr` and `ang_mean` (Z rebuilt from XY). For the upstream bytes and for NVTT and Compressonator, the probe reproduces `results_rounded_dec.csv`: for example cutout `a_psnr` 47.120 / 49.128 dB, and mask 48.947 / 49.021 dB.
- **Upstream** below is the unpatched upstream rgbcx search (pre-1.2.0, round-to-nearest only), the encoder Tessalith used before this change.
- **Probe.** `crates/bench/examples/bc4_family.rs` (on branch `bench` since Note FM8) reads each source PNG and the DDS files the bench already wrote (`sdc_*_rounded`, `*_nvtt_highest`, `bc3_cmp_q1` / `bc*_cmp`). It encodes every block with the upstream FFI encoder (`encoders_sys::bc4_encode_block`, radius 5) and with these variants. Each starts from the upstream result and replaces it only on a strictly lower SSE, so ties keep the upstream bytes:
  - `v0`: a Rust port of `rgbcx::encode_bc4_hq`. It is **byte-identical to the FFI encoder on all 43,206,656 block-channels** of the corpus.
  - `v1`: v0 plus a 6-value-mode search anchored on the inner range, for blocks that contain 0 or 255. The inner range is the values other than 0 and 255, ±5, and e0 = e1 is allowed.
  - `v2`: v1 plus least-squares endpoint refits, on the best block of each mode, 3 rounds each, over a ±1 rounding neighbourhood.
  - `v4`: v2 plus a 6-value search on trimmed inner ranges, where texels within 2, 6, 12, 24 or 48 of 0 or 255 are left to the palette's fixed entries. That search is anchored ±2 and refitted. Last comes an exhaustive ±3 search around the best pair in its mode.
  - `v5`: v4, except that a block keeps v0's bytes when v4 would flip more of its texels across the alpha-test value 128.
  - `v3` (`--oracle`): v2 plus an exhaustive search over every pair in [min − 16, max + 16] in both modes. It is a near-ceiling for this bitstream, at 7 to 40× the time.
- **Per block** the probe records the class (`const`; `bin` = only 0 and 255; `both+inner` = 0, 255 and other values; `one+inner` = exactly one of 0 or 255 plus others; `noext` = neither), the mode (8-value when e0 > e1), whether a 6-value block's endpoints sit more than 5 away from the block's min and max (which rgbcx cannot produce), and the SSE. The attribution table replaces one class of the upstream blocks with another encoder's blocks and reports the PSNR change.
- **Statistics.** Paired Δ per image, + = better (coverage and angle sign-flipped). The interval is a 95 % Student-t CI, and images at the 99 dB clamp are dropped. `F:\ai\dds\bench\scripts\analyze_bc4_family.py` does this; the CSVs and the generated summary are in `F:\ai\dds\bench\results\bc4_family\`.
- **Timing.** One thread on an otherwise idle machine (`RAYON_NUM_THREADS=1`), rounds 1 and 2, BC4 block search only. For BC3 that excludes the BC1 colour half, which dominates the BC3 encode time.

Reproduce: `$env:SDC_BENCH_ROOT='F:\ai\dds\bench'; cargo run --release --offline -p sdc-bench --example bc4_family -- --out <dir> [--oracle] [--rounds 1,2,3] [--sets cutout_real]` (round 3 with `--oracle`: 10 min on 16 threads), then `py -3.13 -X utf8 -I analyze_bc4_family.py <dir>...`.

## Diagnosis: the cutout gap

### Hypotheses

| Hypothesis | Result |
|---|---|
| The engine changes the alpha before encoding (premultiply, dilation, `exact_opaque`) | **No, 0 dB.** The engine's DDS files (`sdc_bc3_rounded`, `sdc_bc4_rounded`, `sdc_bc5_rounded`, from `encode_level`) equal the FFI encoder's bytes on the raw PNG channel on every block-channel: 0 of 43.2 M differ (the 2026-10-31 rows, written before the search patch). |
| rgbcx never uses the 6-value mode with exact 0 and 255 | **Half true.** It does use the 6-value mode (17.8 % of `both+inner` cutout blocks), but always with its endpoints within ±5 of the block's min and max, which are 0 and 255 in those blocks. Its 0/255 palette entries then duplicate the endpoints. NVTT puts 86 % of those blocks in the 6-value mode, 85.5 % with inner endpoints. |
| The search radius is too narrow | **Not the radius, the anchor.** Radius 10 does not help under rounding (rgbcx `-hr10` − rgbcx: −0.06 [±0.16] dB on mask_real). A wider radius around the same anchors cannot reach endpoints around the inner range. The anchor fix alone (v1) closes 78 % of NVTT's gap. |
| No endpoint refinement | **True, and worth about 0.8 dB** on cutouts (v1 → v2), plus about 1.05 dB more from the trimmed-range and local searches (v2 → v4). |

### Where the gap is (round 3, `cutout_real`, 95 images, alpha channel)

| Class | Blocks | Share of upstream SSE | Upstream: 6-value | Upstream: 6-value with inner endpoints | NVTT: 6-value | NVTT: inner |
|---|---|---|---|---|---|---|
| const | 4,897,593 | 0 % | – | – | – | – |
| both+inner | 233,241 | 54.2 % | 17.8 % | 0 | 86.0 % | 199,525 |
| one+inner | 572,878 | 42.3 % | 25.5 % | 0 | 46.9 % | 196,397 |
| noext | 49,120 | 3.5 % | 2.3 % | 0 | 9.0 % | 2,706 |

Attribution: the mean PSNR change from replacing one class of the upstream blocks (dB):

| From | All | both+inner | one+inner | noext |
|---|---|---|---|---|
| NVTT −highest | +2.008 | +1.426 | +0.364 | +0.007 |
| Compressonator | +2.192 | +1.481 | +0.432 | +0.030 |
| v1 (anchor fix) | +1.567 | +1.152 | +0.264 | 0 |
| v4 | +3.403 | +2.213 | +0.672 | +0.025 |
| v3 (near-ceiling) | +3.656 | +2.348 | +0.717 | +0.039 |

About 71 % of NVTT's 2.0 dB lead comes from blocks that contain both 0 and 255 plus anti-aliased values, and about 18 % from blocks with one extreme: that is the 6-value mode with inner endpoints. The rest is endpoint refinement. The `bin` class (only 0 and 255) is empty on this set, and constant blocks are exact for every encoder.

## Results (round 3, round-to-nearest decoder; Δ against the upstream encoder)

| Set, metric | n | Upstream | v1 | v2 | **v4** | **v5** | v3 near-ceiling | NVTT −highest | Compressonator |
|---|---|---|---|---|---|---|---|---|---|
| cutout_real `a_psnr` | 95 | 47.120 | +1.567 [±0.455] 95/0 | +2.349 [±0.451] 95/0 | **+3.403 [±0.476] 95/0** | **+3.183 [±0.474] 95/0** | +3.656 [±0.478] | +2.008 [±0.459] 92/3 | +2.192 [±0.455] 95/0 |
| cutout_real `coverage_err_pct` | 95 | 0.037 | −0.006 21/67 | −0.005 21/68 | −0.000 [±0.005] 32/58 | **+0.018 [±0.006] 89/0** (0.019) | +0.001 | −0.009 14/75 | −0.007 19/71 |
| alpha_real `a_psnr` | 96 | 47.242 | +0.277 [±0.105] | +0.759 [±0.232] | **+0.987 [±0.297] 96/0** | +0.925 [±0.283] 96/0 | +1.082 | +0.138 [±0.250] 34/62 | +0.490 [±0.210] |
| alpha_real `coverage_err_pct` | 96 | 0.185 | −0.001 | +0.001 | +0.003 49/33 | **+0.019 [±0.009] 80/0** | +0.006 | −0.021 10/81 | +0.004 |
| packed_real `a_psnr` | 95 | 50.198 | +0.055 | +0.114 | **+0.120 [±0.138] 92/0** | +0.104 [±0.112] 92/0 | +0.198 | −0.866 [±0.161] 1/94 | −0.426 |
| mask_real BC4 `c0_psnr` | 93 | 48.947 | +0.058 [±0.067] 35/0 | +0.118 [±0.073] 90/0 | **+0.154 [±0.093] 90/0** | +0.150 | +0.230 [±0.102] | +0.074 [±0.089] 65/28 | −0.299 |
| normal_real BC5 `rg_psnr` | 91 | 45.915 | +0.020 | +0.089 [±0.031] 88/0 | **+0.105 [±0.038] 89/0** | +0.100 | +0.180 [±0.046] | +0.103 [±0.047] 84/7 | −0.196 |
| normal_real BC5 `ang_mean` (°) | 93 | 1.891 | +0.000 | +0.001 | −0.001 [±0.003] 60/29 | −0.000 | +0.005 | −0.005 [±0.004] 18/73 | −0.010 |

`stray_real` alpha is exact for every variant (99 dB; coverage 0). Rounds 1 and 2 point the same way: cutout v4 +3.96 dB (n 4), alpha v4 +0.98 dB (n 4), mask v4 +0.38 dB (n 6, NVTT +0.39), and BC5 rg v4 +0.029 dB (n 6, NVTT −0.011).

In terms of NVTT: with v4, Tessalith's BC3 cutout alpha is about **1.4 dB ahead** of NVTT −highest instead of 2.0 dB behind. BC4 goes from 0.07 dB behind to about 0.08 dB ahead, and BC5 ties on `rg_psnr` and is slightly ahead on angle.

### Never-worse

Across every variant, round and set (43.2 M block-channels, rounds 1 to 3), **0 blocks** have a higher bcdec SSE than the upstream encoder's block. That holds by construction (each variant searches a superset of the upstream candidates and replaces the result only on a strictly lower SSE), and the probe checks it with `bcdec_rs::bc4`. v5 is also never worse per block on alpha-test flips at 128, by construction. So the T13 bench gates (never-worse per block under bcdec) keep holding.

### Encode time (BC4 block search, one thread, s per megapixel)

| Set | Upstream (FFI) | v0 (port) | v1 | v2 | v4 | v5 as measured |
|---|---|---|---|---|---|---|
| cutout_real (BC3 alpha) | 0.074 | 0.045 | 0.058 | 0.099 | 0.153 (2.06×) | 0.180 |
| alpha_real (BC3 alpha) | 0.558 | 0.457 | 0.503 | 0.860 | 1.044 (1.87×) | 1.280 |
| mask_real (BC4) | 0.568 | 0.484 | 0.486 | 0.876 | 1.022 (1.80×) | 1.278 |
| normal_real (BC5) | 1.253 | 1.039 | 1.036 | 1.874 | 2.153 (1.72×) | 2.713 |

v4 roughly doubles the BC4 search time: 1.7 to 2.1× the upstream FFI and 2.1 to 3.4× the Rust port. The measured v5 re-runs v0 for its guard; a real guard reuses the upstream candidate, so it costs about the same as v4 plus a 16-texel comparison. For BC3 the alpha search is a small part of the encode, since BC1 at level 18 dominates, so the whole BC3 encode slows by much less than 2× ([end to end](#shipped-end-to-end-and-bench-re-run-2026-11-01)). The near-ceiling v3 costs 7 to 40×.

### Limits of the probe

- The coverage metric and v5's guard use a single alpha-test value, 128. Skyrim's per-mesh alpha threshold varies; the shipped guard uses each texture's own cutoff (Note FM19).
- The probe did not compute `premul_psnr` for alpha_real (only alpha changes, but premultiplied scores combine both halves). The bench re-run below does, under both decoders.
- BC5 classes and attribution use channel 0's class for both channels.
- The time tables above measure the BC4 search in Rust. The C++ in rgbcx is measured in [Search radius](#search-radius-rounds-1-and-2) (2.2 to 2.5× the bare search) and end to end in [Shipped](#shipped-end-to-end-and-bench-re-run-2026-11-01) (1.7 to 1.9× for BC4 and BC5). Rounds 1 and 2 hold 2 to 7 images per set.

## Search radius (rounds 1 and 2)

The probe measured radius 5 only. `crates/bcenc/src/bc4.rs` holds the reference (`upstream`, `search`); the example takes `--radius`. Mean over rounds 1-2 images, v4 against the upstream search at the same radius (images at 99 dB excluded, as in the summary; radius 5 reproduces the summary's v4/v5 means). No block is worse than upstream at any radius.

| radius | set | upstream dB | v4 dB | v4 Δ | v5 Δ |
|---|---|---|---|---|---|
| 4 | alpha_real (BC3 alpha) | 47.808 | 48.862 | +1.054 | +0.967 |
| 4 | cutout_real | 45.027 | 49.087 | +4.060 | +3.889 |
| 4 | packed_real | 57.746 | 57.767 | +0.022 | +0.021 |
| 4 | mask_real (BC4) | 50.231 | 50.662 | +0.431 | +0.409 |
| 4 | normal_real (BC5 R/G) | 54.160 | 54.215 | +0.055 | +0.053 |
| 5 | alpha_real | 47.893 | 48.874 | +0.981 | +0.901 |
| 5 | cutout_real | 45.138 | 49.100 | +3.962 | +3.789 |
| 5 | packed_real | 57.770 | 57.782 | +0.013 | +0.013 |
| 5 | mask_real | 50.300 | 50.680 | +0.380 | +0.360 |
| 5 | normal_real | 54.203 | 54.232 | +0.029 | +0.028 |
| 10 | alpha_real | 48.137 | 48.903 | +0.766 | +0.706 |
| 10 | cutout_real | 45.602 | 49.129 | +3.526 | +3.399 |
| 10 | packed_real | 57.812 | 57.815 | +0.002 | +0.002 |
| 10 | mask_real | 50.444 | 50.731 | +0.287 | +0.271 |
| 10 | normal_real | 54.273 | 54.280 | +0.008 | +0.008 |

Time per image (Rust v4 against the FFI upstream encoder, 29 images, single thread, release build, ms; median / worst):

| radius | upstream (FFI) | v4 (Rust) |
|---|---|---|
| 4 | 157 / 2113 | 345 / 3354 |
| 5 | 284 / 2689 | 457 / 4573 |
| 10 | 1026 / 7887 | 1318 / 10685 |

The fast presets (radius 4) gain as much as the default (+1.05 dB BC3 alpha, +0.43 dB BC4) at about 2.2× the upstream time (v4 at radius 4 costs about what upstream costs at radius 5 plus 20 percent). Radius 10 gains less, since the upstream search already covers more.

C++ time per image (the vendored rgbcx with the search patch, `cxx` in the example, against the unpatched mode loop; 29 images, rounds 1-2, single thread, release build, ms; median / worst). The new C++ is byte-identical to v4 (v5 on BC3 alpha) on every block. This is the C++ cost the fast presets (radius 4) pay with the new search:

| radius | unpatched (C++) | new (C++) | ratio of medians |
|---|---|---|---|
| 4 | 153 / 2008 | 380 / 3905 | 2.48× |
| 5 | 223 / 2501 | 542 / 5455 | 2.43× |
| 10 | 788 / 7557 | 1704 / 12207 | 2.16× |

## max: near-exhaustive

`search_max(v, guard128)` (crates/bench/src/bc4ref.rs, on branch `bench`) is the radius-10 `search` without the guard, then the exhaustive pair search of v3 over [min-16, max+16] in both modes (strict `<`, so ties keep the earlier block), then the guard last: on BC3 alpha, if the result flips more texels at 128 than `upstream(v, 10)`, it returns `search(v, 10, true)`. It is never worse than plain radius 10 by construction. Run: `bc4_family --radius 10 --rounds 1,2,3 --time` (the engine maps `bc45_search_radius` in `crates/engine/src/encode.rs`, in `radius()`; that is where an `exhaustive` flag would be set).

Time per image, Rust reference (the C++ port ran about 1.1-1.3x slower than the Rust reference, so expect roughly 1.1-1.3x these `max` times in C++). Single thread, release build, ms, median / worst:

| set | upstream r10 | v4 r10 | max |
|---|---|---|---|
| rounds 1-2, 29 images, `--serial` | 918 / 6865 | 1743 / 11600 | 4233 / 41895 |
| rounds 1-3, 600 images, 14 threads (contended, so slower per image) | 1330 / 10028 | 2603 / 16519 | 9154 / 100370 |

`max` costs about 2.4x v4 and 4.6x upstream at the median on the uncontended run, and the worst image takes 42 s (Rust) on one thread. The serial run was about 1.3x slower than the 29-image table above (v4 r10 1743 against 1318 ms), so compare ratios, not absolute ms, across tables.

Quality, rounds 1-3 at radius 10 (600 images; mean per-image dB; the BC3 columns are alpha PSNR):

| set | fmt | max over v4 r10 | max over v5 (guarded) | max over upstream (FFI) |
|---|---|---|---|---|
| cutout_real | BC3 alpha | +0.034 | +0.211 | +2.996 |
| alpha_real | BC3 alpha | +0.024 | +0.061 | +0.683 |
| packed_real | BC3 alpha | +0.021 | +0.033 | +0.076 |
| stray_real | BC3 alpha | 0.000 | 0.000 | 0.000 |
| mask_real | BC4 | +0.033 | +0.033 | +0.110 |
| normal_real | BC5 | +0.020 | +0.020 | +0.062 |

BC3 as a whole: +0.020 dB over v4 r10, +0.076 over the guarded v5, +0.939 over upstream. "v4 r10" is the unguarded search and "v5" the guarded one; the BC3 path as shipped is guarded, so v5 is the fair BC3 baseline.

Alpha-test flips at 128 (BC3, percent of texels that cross 128, mean per image): cutout_real 0.0428 upstream, 0.0213 guarded v5, 0.0196 max; alpha_real 0.177, 0.166, 0.162; packed_real 0.454, 0.452, 0.449; stray_real 0 throughout. `max` flips no more than upstream on any block (guard last).

Never-worse check (`search_max_never_worse_than_v4` in crates/bench/tests/bc4ref.rs, 2000 synthetic blocks at radius 10): SSE(max, no guard) <= SSE(search r10, no guard) on all 2000, 103 strictly better; SSE(max, guard) <= SSE(search r10, guard) and flips(max, guard) <= flips(upstream r10) on all 2000; on 28 the exhaustive pass raised flips and the guard fell back to guarded v4.

The extra gain over the v4 search is 0.02-0.03 dB on BC4/BC5/BC3 masks and 0.2 dB at most on the guarded cutout set, for 2.4x the v4 time. Shipped as `max` (Note LI). On BC4, BC5 and BC3 at cut 128 the port in `bcenc` writes the bench's bytes (pinned against the bench code in `crates/bcenc/tests/bc4.rs`); at another alpha-test cut the BC3 guard tests that cut instead of 128, so those bytes can differ from the bench's.

Time in `bcenc` for the BC4 pair-search pruning (Note HY24), complete block encoders (BC3 includes its colour half). The run: the `max_speed` example (`max_speed 5`, the Windows release exe) on 20 PNGs picked at random from the owner's 10,000-texture test folder (1,310,720 blocks), on `Path::best()` (AVX2), at commits `fca6cb41` (before) and `f78c9a6b` (after), on the Linux test VM (13th Gen Intel Core i9-13900K host, 6 pinned vCPUs, Wine 11.0). Each commit ran 3 alternating rounds, each round the median of 5 passes; every round was clean (no other process busy at its start or end); recorded 2026-11-22 to 2026-11-23. Times are for whole passes. The first two columns are the median and the range over the rounds of Max over `slowest` (radius 10); the last two are `min(after) / min(before)`, the least time over the rounds after the change over the least time before it:

| format | max over `slowest`, before | max over `slowest`, after | `slowest` after/before | `max` after/before |
|---|---|---|---|---|
| BC3 (alpha at cut 128 and colour) | 1.182x (1.180-1.182) | 1.061x (1.059-1.062) | 0.923 | 0.831 |
| BC4 (channel 0) | 4.902x (4.848-4.913) | 2.652x (2.648-2.654) | 0.718 | 0.388 |
| BC5 (both channels) | 4.764x (4.754-4.774) | 2.606x (2.605-2.612) | 0.701 | 0.384 |

The pruning skips an endpoint pair when a lower bound on its error is at or above the best so far, so the bytes are the same (Note HY24; per block on the 20 PNGs at cut 128 for BC4 channel 0, BC5 and BC4 alpha Max, 0 mismatches on both paths). BC4 and BC5 Max now take about 0.39 of their old time; BC3 Max 0.83, because its colour half is untouched. An older figure, about 4 times `slowest` on BC4 and 5 on BC5 from a busy machine and the base SSE2 code, is replaced by these quiet ones. Earlier records of Max over `slowest` are from older commits and other builds; do not mix them with this table. The bench's 2.4x above is its Rust reference against v4, not `bcenc`. The synthetic blocks the example generates when it gets no PNG are not texture content and are not quoted.

The default radius, from `speed.exe` on the same VM and commits (radius 5 for BC3, BC4 and BC5, alpha cut 128, 5 runs per round, 3 alternating rounds, 16 PNGs, 1,048,576 blocks; every row `same_bytes yes`). Figure: after over before of the minimum bcenc time over the rounds:

| row | `--path=base` | `--path=avx2` |
|---|---|---|
| bc3 (radius 5, cut 128) | 0.948 | 0.942 |
| bc4 (radius 5) | 1.011 | 0.981 |
| bc5 (radius 5) | 1.006 | 0.973 |
| bc3-fast (fast colour search, alpha radius 5, cut 128) | 0.842 | 0.829 |
| bc1, bc1p, bc1-4, bc1a, bc1-fast (untouched) | 0.997 to 1.002 | 0.998 to 1.001 |

These rows compare two whole commits, so they do not isolate the bound: the bound's own cost at radius 5 is in the next section, where it slows BC4 and BC5 down, and the BC3 and bc3-fast gains above came from the rest of the commit. The base path is the code a CPU without AVX2 runs; it was timed here on the VM's AVX2-capable CPU with the path forced.

### The bound per radius (2026-11-24)

What the bound costs and saves at each radius, measured on its own. Run: the Linux test VM (13th Gen Intel Core i9-13900K host, 6 pinned vCPUs, the Windows exes under Wine 11.0), the 16 PNGs of the `speed.exe` set (1,048,576 blocks), quiet (no other process busy).

Direct probe (main `8f98807a` plus a throwaway probe, not committed): per-block time of the radius-r search with the bound as built before it was limited to radius 10, over the same search with no bound at all; median of 5 interleaved passes. Above 1 the bound costs more than it saves. 90% of the BC3 alpha blocks are solid:

| radius | path | BC4 / BC5 first channel | BC5 second channel | BC3 alpha |
|---|---|---|---|---|
| 4 (`fast`) | base | 1.115 | 1.108 | 1.120 |
| 4 | avx2 | 1.099 | 1.091 | 1.144 |
| 5 (`default`) | base | 1.077 | 1.070 | 1.115 |
| 5 | avx2 | 1.049 | 1.037 | 1.127 |
| 10 (`slowest`) | base | 0.911 | 0.908 | 1.051 |
| 10 | avx2 | 0.859 | 0.868 | 1.024 |

At radius 5, skipping the bound below radius 6 in two shapes, over the search with the bound: two calls of `searched` (the shipped shape; 6 was the probe's threshold and behaves the same at radius 4 and 5 as the shipped 10) 0.933 on base and 0.974 on avx2 for the first channel, 0.939 and 0.982 for the second; one call with the bound picked at run time 0.965 and 0.979, 0.973 and 0.985. A second quiet probe at radius 5: building one bound costs about 236 ns (59 table entries on average, 4.0 ns each), 8 to 9% of the search; the pruning saves 1.0 to 1.4% of it on base and 4.3 to 4.5% on avx2. Radii 6 to 9 were not measured; no engine setting uses them.

`speed.exe --no-ref --rows=bc3,bc4,bc5,bc1-fast,bc3-fast`, 5 runs per round, 3 interleaved rounds, all clean: the build that builds the bound only from radius 10 (`d6d179fc`) over the one before it (`8f98807a`), ratio of the minima over the rounds. The rows are those of the default-radius table above (radius 5, alpha cut 128; `bc3-fast` takes the fast colour search), and `bc1-fast` is untouched:

| `speed.exe` row | base | avx2 |
|---|---|---|
| `bc3` | 0.998 | 1.000 |
| `bc4` | 0.930 | 0.975 |
| `bc5` | 0.932 | 0.979 |
| `bc3-fast` | 0.984 | 1.013 |
| `bc1-fast` | 1.005 | 1.004 |

Every variant of the probe and every `speed.exe` row wrote the same bytes (every hash equal on both paths and both builds).

## Shipped: end to end and bench re-run (2026-11-01)

Build: branch `research/bc4-family` a3785aef (engine 1.2.0, the C++ search in the vendored rgbcx), against main 0d9a8221 (the unpatched search). Both run as `sdc-bench encode-one`, which calls `engine::encode::encode_level` with the default preset's profile; `--level max` (added on that branch) sets only `encoder.bc45_search_radius = "max"`. The 0d9a8221 build used here is that commit plus the same `--level max` arm; at `default` it writes the same bytes as the bench's `sdc-bench-0d9a8221.exe` (checked on 3 images per format).

End-to-end time per texture, seconds, first 20 images (sorted) of round 3 `cutout_real` (BC3), `mask_real` (BC4) and `normal_real` (BC5), one process per image with start-up and PNG/DDS I/O included, the engine's own thread pool, old and new run alternately per image:

| Format (set) | Radius | 0d9a8221 median / worst | new median / worst | Ratio of medians |
|---|---|---|---|---|
| BC3 (`cutout_real`) | `default` (5) | 0.145 / 0.199 | 0.159 / 0.265 | 1.09× |
| BC3 (`cutout_real`) | `max` (10) | 0.151 / 0.267 | 0.165 / 0.406 | 1.09× |
| BC4 (`mask_real`) | `default` (5) | 0.165 / 0.181 | 0.289 / 0.335 | 1.75× |
| BC4 (`mask_real`) | `max` (10) | 0.359 / 0.419 | 0.598 / 0.746 | 1.67× |
| BC5 (`normal_real`) | `default` (5) | 0.301 / 0.382 | 0.569 / 0.694 | 1.89× |
| BC5 (`normal_real`) | `max` (10) | 0.776 / 0.926 | 1.348 / 1.497 | 1.74× |

The machine was not idle: other sessions' cargo builds and tests ran throughout (CPU load 35 to 71 % around the run). Each time is therefore the minimum of 3 runs, old and new alternating, which drops most load spikes; a first single-run pass under heavier load (load 93 %) gave the same ratios within 0.04× (1.07, 0.98, 1.75, 1.65, 1.85, 1.71). Compare ratios, not absolute seconds. BC3 slows by under 10 % because its BC1 colour half dominates; BC4 and BC5 pay about 1.7 to 1.9× end to end, below the 2.2 to 2.5× of the bare C++ search, since start-up and I/O are included.

Bench re-run: the `sdc_bc3_rounded`, `sdc_bc4_rounded` and `sdc_bc5_rounded` rows of all three rounds were deleted and re-run with the new exe (F:\ai\dds\bench, `run_bench.py`, `run_bench2.py`, `run_bench3.py r1|r2`, then `rescore_rounded.py` and `analyze_engine_bytes.py`; previous CSVs in `results/backup-2026-11-01/`). No other encoder's rows changed. `rescore_rounded.py` scores through the runners' metric functions, so `premul_psnr` is recomputed under both decoders. Round 3, round-to-nearest decoder, paired per image (+ = new better, coverage sign-flipped), mean [95 % t], wins/losses:

| Set, metric | n | New against the 2026-10-31 rows | New against NVTT `-highest` |
|---|---|---|---|
| cutout_real `a_psnr` | 95 | +3.183 [±0.468] 95/0 | +1.175 [±0.096] 95/0 |
| cutout_real `coverage_err_pct` | 95 | +0.0175 [±0.0060] 89/0 | +0.0263 [±0.0077] 90/0 |
| cutout_real `vis_rgb_psnr` | 95 | 0 (colour unchanged) | −0.075 [±0.016] 3/92 |
| alpha_real `a_psnr` | 96 | +0.925 [±0.280] 96/0 | +0.787 [±0.085] 96/0 |
| alpha_real `premul_psnr` | 96 | +0.395 [±0.148] 71/25 | +0.214 [±0.048] 76/20 |
| packed_real `a_psnr` | 95 | +0.104 [±0.110] 92/0 | +0.970 [±0.140] 94/1 |
| mask_real BC4 `c0_psnr` | 93 | +0.154 [±0.092] 90/0 | +0.080 [±0.046] 46/47 |
| normal_real BC5 `rg_psnr` | 91 | +0.105 [±0.037] 89/0 | +0.002 [±0.025] 17/74 |
| normal_real BC5 `ang_mean` (°) | 93 | −0.001 [±0.003] 60/29 | +0.004 [±0.002] 77/14 |

The deltas against the old rows equal the probe's v5 (BC3) and v4 (BC4, BC5) predictions above to the third decimal, so the C++ in the engine does what the reference measured. `stray_real` alpha is exact before and after. Under the bench's floor decoder the gains are close (cutout +3.16 dB, BC4 +0.13 dB, BC5 RG +0.09 dB). Rounds 1 and 2 agree (cutout +3.79 dB n = 4, BC4 `mask_real` +0.38 dB n = 6). `alpha_real` `premul_psnr` loses on 25 images: premultiplied error mixes the unchanged colour error with the alpha change. Full tables: `results/summary_bc4_rerun.md`; the per-encoder rows are in [BC3, BC4 and BC5](encoder-benchmark.md#bc3-bc4-and-bc5-tessaliths-encoder-against-the-others).

## What Tessalith does because of this

- **Shipped (engine 1.2.0, DECISIONS Note FJ):** v4's search for BC4 and BC5's two channels, and v5 (v4 plus the coverage guard) for BC3 alpha, at every search radius (`fast` 4, `default` 5, `slowest` 10). It lives in the vendored rgbcx (`encode_bc4_hq`, flags `BC4_SDC_SEARCH` and `BC4_SDC_GUARD128`, set by the shim) and equals the Rust reference `search` byte for byte. The guard tests each texture's own alpha-test cutoff, 128 at the default (Note FM19). Existing BC3/BC4/BC5 outputs re-encoded once through the manifest's `rgbcx_patch` tag.
- Owner calls (2026-11-01): the coverage guard on BC3 alpha, yes; the fast presets take the new search; the radius-10 value stayed the new search without the near-exhaustive pass ("no exhaustive"). The 3.1 preset vocabulary called radius 10 `slowest`. The near-exhaustive pass ships as `max` (Note LI; see [max: near-exhaustive](#max-near-exhaustive)).
