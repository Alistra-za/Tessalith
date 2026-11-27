# Task 7 report: C5, `mips.anti_ringing`

Status: **NEEDS_CONTEXT** (one docs conflict in the brief; every other step is done and committed).
Commit: `480efc0f engine: opt-in anti-ringing clamp for Mitchell and Kaiser mips (mips.anti_ringing)`, on `feat/mip-quality-phase1` (base dc1bcf83).

## Open question first: doc-lint fails on the Project-Config.md budget

The brief's verbatim row is in `docs/wiki/Project-Config.md` after `mips.edge`, but `tools/doc-lint.py` now fails:
`docs/wiki/Project-Config.md:1: budget: 32510 bytes; a lookup-table page holds at most about 30 KB (32256 bytes)`.
At HEAD (dc1bcf83) the page is 32,255 bytes as doc-lint counts it, one byte under the 32,256 limit, so **any** new row fails, and the row the brief gives is about 255 bytes. `docs/DOCUMENTATION.md` §4 says to split such a page "by command or section group". Splitting the page or cutting other rows is a docs decision outside this brief. Tasks 8 (`mips.edge = auto`) and 9 (`mips.coverage_rank`) will probably hit the same table, so one decision covers all three. I kept the row verbatim and did not touch the rest of the page. Everything else in doc-lint is unchanged: the 15 warnings are older, on other pages.

## What was implemented

- `crates/engine/src/config.rs`: `MipSpec::anti_ringing: bool`, `#[serde(default, skip_serializing_if = "std::ops::Not::not")]`, with the brief's doc text (split over two `///` lines at the sentence break, so the schema description holds a `\n`, the same as the other multi-line fields).
- `crates/engine/src/overrides.rs`: `"mips.anti_ringing"` in `FIELD_PATHS` after `"mips.edge"`. `parse_value` turns a TOML `true` into a JSON bool, so `--set mips.anti_ringing=true` works.
- `crates/engine/src/mips.rs`:
  - `pub(crate) fn anti_ringing(p, filt)` = `p.mips.anti_ringing && matches!(filt, Mitchell | Kaiser)`.
  - `pub(crate) fn footprint_bounds(src, to) -> (Rgba32F, Rgba32F)`: per-channel RGB min and max over `axis_footprint` (through a small `footprint_span` helper that takes the first and last texel `axis_footprint` yields). It is separable: a row pass to `to.0 x src.height`, then a column pass, both with rayon over rows. Alpha is 0.
  - `pub(crate) fn clamp_to_footprint(px, lo, hi)` does `max` then `min`, so a NaN or reversed bound cannot panic the way `f32::clamp` can.
  - `build_chain_for_output` evaluates `anti_ringing(p, filt)` once per chain. In the non-box branch it computes `footprint_bounds(&out[0], size)` once per level when the key is on, then clamps each texel after the RGB copy and before `clamp_rgb`.
  - The module doc gains an "Anti-ringing" bullet.
- `crates/engine/src/resize.rs`: inside the `filt != Box` down path, when `anti_ringing(p, filt)`, it computes `footprint_bounds(&work.img, to)` on the grown, pre-downsample image (before `work.img = out`) and clamps right after the RGB copy. The existing loop's `clamp_rgb` still runs last. The module doc gains one sentence.
- `crates/engine/src/api.rs`: private `anti_ringing_bytes(src, dst) = 32·dst.w·src.h + 32·dst.w·dst.h`. `job_bytes` adds, when `anti_ringing(p, p.mips.filter)`, the larger of `anti_ringing_bytes(to, level1)` (each axis halved, at least 1) and, on the down path, `anti_ringing_bytes(grown, to)`. The doc comment says so.
- `crates/engine/src/filter.rs`: `mod tests` is now `pub(crate) mod tests`, so the `mips` and `resize` tests reach:
  - `FrozenEdge { Wrap, Clamp }` and `EDGE_PAIRS` (an explicit pairing, no conversion function);
  - `frozen_axis_taps`, `frozen_resample_rgb` and `frozen_resample_rgb_weighted`, plus a private `frozen_resample_core::<N>`. These are verbatim copies of today's code, profile-capture branches included, with `MipEdge` replaced by `FrozenEdge`. They call the production `kernel` and `radius`, as the brief lists only the three functions.
  - `guard_image` (see "Fixture change" below).
- `schema/{config,event,manifest,preset,profile}.schema.json`: regenerated with `sdc presets schema all --out <wt>\schema`. The diff adds only the `anti_ringing` property: 28 lines, under `MipSpec` and `PartialMipSpec`.
- `docs/wiki/Project-Config.md`: the brief's row, verbatim, after `mips.edge`.
- `.claude/DECISIONS.md`: `LX4 Opt-in anti-ringing (C5).` appended to Note LX. LX is already on the "Mips and resize" and "Presets and config" index lines.

Cost: `footprint_bounds` runs once per level of a Mitchell or Kaiser chain, and once per polyphase down resize, only with the key on. It reads every source texel once per call, and holds two row-pass images (dst.w x src.h) and two bounds images (dst.w x dst.h) at 16 B a texel. Per texel the clamp is three `max`/`min` pairs. With the key off, the only additions are a predictable branch on a `None` per texel and one `enumerate`; the keyless arithmetic is unchanged (the guards below prove bit-identity).

## Fixture change in Step 0 (contract step 5)

The brief's Step 0 fixture is "seeded 37x23 random". On plain noise, Mitchell and Kaiser outputs stay inside their footprints: a 37->18 footprint holds 3x3 uniform texels, whose range is nearly [0.1, 0.9]. I measured `worst_outside = 0` for every filter and edge. A mutation that ignored the key (`anti_ringing = matches!(filt, Mitchell | Kaiser)`) therefore passed all three guards. `guard_image` keeps the seeded noise, but puts RGB in [0, 0.25) left of the middle column and in [0.75, 1) from it, with alpha still in [0, 1). With that step, the same mutation fails both the chain and the resize guards (output below). I made the change after the production edit. The guards compare production with the frozen copy of the HEAD algorithm, so passing on the final code with the key off shows the keyless bytes match the pre-task algorithm. `t7-pin.txt` records the noise-fixture run on untouched code.

## Beyond the brief's test list

`mips::tests::the_chain_domain_clamp_runs_after_the_footprint_clamp` is the chain's twin of the MQ-C2 resize order test: an all-2.0 linear-light 16x8 image, Kaiser plus the key, every level from 1 down exactly 1.0. Reversing the clamp order in `mips.rs` survived every brief test, because each chain fixture's bounds lie inside [0, 1], and only this twin caught it.

## TDD evidence

Logs are in `<wt>\.claude\scratch\mipq1\`.

**Step 0 pin** (`t7-pin.txt`, untouched production code, noise fixture): `cargo test -p engine -p sdc --offline --lib -- frozen polyphase_`
`test result: ok. 4 passed; 0 failed` (`the_resample_matches_its_frozen_copy`, `polyphase_chains_keep_their_bits`, `polyphase_resizes_keep_their_bits`, plus the existing `mip_compare::a_polyphase_down_resize_changes_mip_0`).

**RED** (`t7-red.txt`; the field, the `FIELD_PATHS` entry and stubs in place: `anti_ringing` returns false, `footprint_bounds` returns 0.0 and 1.0): `cargo test -p engine -p sdc --offline --lib -- mips:: resize:: filter:: manifest:: api::tests::job_bytes`
`test result: FAILED. 111 passed; 6 failed`. All 6 are assertion failures:
- `a_constant_footprint_keeps_its_value_exactly`: `texel 0 left: [0.23415378, 0.76584625, 0.5] right: [0.2, 0.8, 0.5]`
- `job_bytes_counts_anti_ringing`: `Kaiser left: 0 right: 98304`
- `footprint_bounds_agree_with_the_harness_on_odd_sizes`: `(6, 3) texel 0`
- `anti_ringing_keeps_kaiser_inside_each_footprint`: `level 1: 0.04624128341674805 outside its footprint`
- `the_halo_guard_sees_the_ringing_and_reads_zero_once_clamped`: `keyed halo 0.011383769058045888 over 28`
- `resize::anti_ringing_clamps_a_kaiser_resize`: `texel 6 channel 2: 0.2854491174221039 outside [0.0876.., 0.2501..]`

These tests passed at RED, as expected: the three Step 0 guards, `anti_ringing_is_off_by_default_and_a_no_op_for_box_and_tent`, `profile_hash_is_unchanged_by_the_mip_quality_fields` and `the_domain_clamp_runs_after_the_footprint_clamp` (MQ-C2). The chain twin was added after RED; it would also pass there.

**GREEN, final tree** (`t7-green.txt`, after fmt and clippy edits): same command, `test result: ok. 118 passed; 0 failed; 0 ignored; 502 filtered out`.

**Pins** (`t7-pins.txt`): `cargo test -p engine -p sdc --offline --test golden --test encode_versions --test overrides --test schemas`
- encode_versions `ok. 4 passed`, golden `ok. 116 passed`, overrides `ok. 13 passed`, schemas `ok. 10 passed`.
- `git status --short crates/engine/tests/encode_versions` prints nothing, and no pin was edited.

**GUI** (`t7-gui.txt`): `cargo test -p sdc-gui -p sdc --offline --test it -- fields:: texture_groups:: bulk_apply::`: `ok. 202 passed; 0 failed; 1 ignored`. No GUI file changed.

**Whole engine lib, unfiltered** (`t7-lib-all.txt`): `cargo test -p engine -p sdc --offline --lib` gives `test result: ok. 615 passed; 0 failed; 5 ignored; 0 filtered out`. This covers the tests in `config`, `presets`, `overrides` and `policy` that list fields.

**Allocation budgets** (hot-paths skill): `alloc_budget` `ok. 5 passed`; `alloc_frame` `ok. 2 passed`. No budget changed. The new code is not on a plan or frame path.

**Checks**: `cargo fmt --all --check` clean. `cargo clippy --offline --workspace --all-targets -- -D warnings` exit 0, and `cargo clippy --offline --workspace -- -D warnings` exit 0. Two `needless_range_loop` hits in my test helpers were fixed with iterators.

## Mutations

Each mutation was made with Edit, run, and restored with Edit. The diff hash taken before the mutations (`77D043C6..`) cannot be matched again, because the guard fixture, the chain twin and LX4 changed after it. Instead:
- a grep of `crates/engine/src` for `MUTATION|DEBUG` finds nothing;
- I read the committed production hunks (`git show HEAD`). Both files clamp to the footprint and then to the domain; the resize's final loop still reads `if down && filt != MipFilter::Box`; the gate is `p.mips.anti_ringing && matches!(filt, Mitchell | Kaiser)`; the serde attribute has `skip_serializing_if = "std::ops::Not::not"`; and the only non-test line changed in `filter.rs` is `mod tests` -> `pub(crate) mod tests`;
- fmt, clippy, GREEN, the pins and the unfiltered lib run all ran on the restored tree.

| Behaviour without its own RED | Mutation | Result |
|---|---|---|
| Chain clamp order | `clamp_rgb` before `clamp_to_footprint` in `mips.rs` | `the_chain_domain_clamp_runs_after_the_footprint_clamp` FAILED (`level 1: [2.0, 2.0, 2.0, 1.0]`); no brief test caught it (`t7-mutA.txt`) |
| Resize clamp order (MQ-C2) | `clamp_rgb` in the copy loop, final `clamp_rgb` skipped when keyed | `the_domain_clamp_runs_after_the_footprint_clamp` FAILED (`left: [2.0, 2.0, 2.0]`) (`t7-mutB.txt`) |
| Mitchell/Kaiser gate | `p.mips.anti_ringing && filt != Box` | `anti_ringing_is_off_by_default_and_a_no_op_for_box_and_tent` and `job_bytes_counts_anti_ringing` (`Tent`) FAILED (`t7-mutC.txt`) |
| Key off changes nothing | `matches!(filt, Mitchell \| Kaiser)` (key ignored) | Noise fixture: the two guards that run the chain and the resize passed, which is why the fixture changed (the filter-level guard never runs the chain, so it cannot see this mutation); 6 other tests failed (`t7-mutD.txt`). Step fixture: `polyphase_chains_keep_their_bits` and `polyphase_resizes_keep_their_bits` FAILED, e.g. `Mitchell Wrap level 1: [.., 0.21957748, ..] vs [.., 0.22670563, ..]` (`t7-mutD2.txt`) |
| Serialised only when on | `#[serde(default)]` without `skip_serializing_if` (run as `--lib -- manifest::` only) | `profile_hash_is_unchanged_by_the_mip_quality_fields` FAILED at the "serialised without" assert (`t7-mutE.txt`) |

## A plausible wrong implementation each new test catches

- `the_resample_matches_its_frozen_copy`: a Task 8 refactor that changes tap order or the dedup merge moves bits (f64 sums are order-dependent). So does the weighted fallback filling a zero-weight texel with 0 instead of the plain tent (the clamp-edge case of the transparent-row fixture).
- `polyphase_chains_keep_their_bits`: a footprint clamp that runs with the key off (mutation D, caught), or alpha taken from the resample (which returns 0) instead of the box chain.
- `polyphase_resizes_keep_their_bits`: the same two for the resize, for example a footprint clamp that runs with the key off.
- `anti_ringing_keeps_kaiser_inside_each_footprint`: bounds taken over the kernel's support instead of the area footprint (wider, so values stay outside the harness's area bounds); and clamping only R (G is the inverse step, so it would still ring).
- `a_constant_footprint_keeps_its_value_exactly`: clamping after the f32 cast with an epsilon (`lo - 1e-6`), or bounds from the neighbouring texel (off by one in `footprint_span`), lets a ringing 0.2 through.
- `anti_ringing_is_off_by_default_and_a_no_op_for_box_and_tent`: a gate of `filt != Box` (mutation C, caught on tent's noise fixture).
- `the_chain_domain_clamp_runs_after_the_footprint_clamp`: a reversed order in the chain gives 2.0 (mutation A, caught).
- `footprint_bounds_agree_with_the_harness_on_odd_sizes`: `footprint_span` ending at `hi / m` instead of `ceil(hi / m)` drops the partial last texel of an odd footprint (13 -> 6 has partial texels). A copy of channel 0's bounds into every channel fails too, because the channels hold independent noise. A missing alpha zero fails the lane-3 assert.
- `the_halo_guard_sees_the_ringing_and_reads_zero_once_clamped`: a clamp that applies only from level 2 down leaves level 1's halo.
- `anti_ringing_clamps_a_kaiser_resize`: bounds of the output's own 8x8 values (always inside) fail the "differs from keyless" assert; bounds computed after `work.img = out` (from the 8x8 output, not the 12x12 source) fail the inside check against the source bounds.
- `the_domain_clamp_runs_after_the_footprint_clamp`: passes at RED; catches a reversed clamp order once footprint clamping exists (mutation B, caught).
- `job_bytes_counts_anti_ringing`:
  - a per-texel rate on halved axes, e.g. `to.w/2 * to.h/2 * k`, undercounts 1x64 (case b: level 1 is 1x32, not 0x32);
  - summing the two terms instead of taking the max gives `147456 + 49152 = 196608` in case c, not 147456;
  - charging under tent or box fails case a's zero.
- `profile_hash_is_unchanged_by_the_mip_quality_fields`: a field without `skip_serializing_if` (mutation E, caught), or a `default = true`.

## Self-review and concerns

- **Brief conflict:** the doc-lint budget, above.
- **Step 0 fixture:** changed from plain noise to noise with a step, for the reason above. The brief's "seeded random" fixture could not catch a key leak. It still catches arithmetic drift, which was its Task 8 purpose.
- **Untested brief requirement: grown-image bounds.** The resize takes its bounds from the grown image, as the brief says, but no test covers an axis that grows: the keyed resize fixtures go from 12x12 to 8x8, so nothing grows. A test that resizes a 31x20 image with Kaiser and the key, and checks the result against the bounds of the enlarged 32x20 image, would cover it. I did not reopen the commit for it.
- **`job_bytes` under `mips.levels = none`:** the level-1 term is charged even though no level 1 is built, because the brief words it unconditionally. It is an overestimate and harmless. Guarding it with `level_count > 1` is a one-line change if wanted.
- **`job_bytes` filter source:** it uses `p.mips.filter`, as the existing 8 B term does, not the effective filter. A Kaiser profile that falls back to box at run time is still charged. LX4 states this.
- **Frozen copy and the kernel:** the frozen copy calls the production `kernel` and `radius`, as the brief lists only `axis_taps`, `resample_core` and `resample_rgb_weighted`. A Task 8 change to `kernel` would not be caught by the guards. It would be caught by `kernel_values_at_known_points` and `kernel_literal_values_derived_by_hand`.
- **Tests deleted:** none.
- **Main checkout:** `git -C F:\ai\dds\converter status --short --untracked-files=no` prints nothing.
- **CHANGELOG:** not in the brief's file list, so not touched.

## Fix round 1

Items 1 to 6 of t7-fix-dispatch.md, one commit on top of e6f851d9.

- **I1:** `build_chain_for_output` and `resize_work` branch once per level or resize: key off runs the original copy loop (no `if let` per texel), key on runs a second loop that clamps. The frozen-copy guards stay green.
- **I4:** `footprint_bounds` row pass carries the boundary texel into the next span's accumulator (one read per source texel). The column pass folds each shared source row once, serially, into both neighbouring destination rows after the parallel pass over the rows each span owns. `footprint_bounds_agree_with_the_harness_on_odd_sizes` passes unchanged.
- **I3 (MQ-C14):** `job_bytes` charges the chain term only when `level_count(to) > 1`; the resize term is unchanged. `job_bytes_counts_anti_ringing` gains case (d): `mips.levels = none`, 64x64 Kaiser, key on, no resize, adds 0.
- **Minor 2:** I took the second way: `anti_ringing_bytes` now adds the two span tables, `size_of::<Range<usize>>() * (dw + dh)`, and the test's written-out arithmetic includes it (a: 16*(32+32), b: 16*(1+32), c: 16*(64+32)). LX4 in DECISIONS says so.
- **I2 tests:** `mips::tests::anti_ringing_keeps_alternating_columns_at_their_mean` and `resize::tests::anti_ringing_keeps_alternating_columns_at_their_mean_in_a_resize`, Mitchell and Kaiser, wrap, columns 0.25/0.75 with alpha 0/1, 2:1: every keyed level-1 (or resized) value is 0.5 within 1e-6. They are pins of the exact value (they pass without the key). Wrong implementations caught: a clamp that replaces RGB by its footprint minimum gives 0.25 (maximum 0.75); a clamp that reaches the fourth lane gives alpha 0 instead of 0.5.
- **Minor 1:** `resize::tests::anti_ringing_bounds_come_from_the_grown_image`: 31x20 written 32x16, expected from an independent clamped resample of the 32x20 intermediate (`enlarge`, `filter::resample_rgb`, harness bounds). R is a ramp in x with a y step, so the enlarged columns hold values the original columns lack. Mutation (bounds from the pre-enlarge image): the test FAILS; file restored (git diff shows only the intended change).

Commands: `cargo test -p engine -p sdc --offline --lib -- mips:: resize:: filter:: manifest:: api::tests::job_bytes` gives `ok. 121 passed; 0 failed`. `--test golden --test encode_versions --test overrides` gives `4 passed`, `116 passed`, `13 passed`, no pin edited. fmt and both clippys clean.

## Fix round 2 (MQ-C16)
- Reverted the serial boundary fold and the carried value in `footprint_bounds`: each destination row folds its whole span in the parallel pass; a shared boundary row or texel is read twice. The doc comment states it; LX4 in DECISIONS has no once-sentence, so unchanged.
- Odd-size test gains a 64x65 -> 64x64 case (2048x2049 not tried). Behaviour unchanged, so no new RED; the existing harness comparison is the pin.
- Commands: `cargo test -p engine -p sdc --offline --lib -- mips:: resize::` 99 passed; golden 4 passed; encode_versions 117 passed; fmt and both clippys clean.
