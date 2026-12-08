# Speed model of an ISPC kernel port

Measured on the BC6H MaxValue refine port. The method, the figures and the tables are in `docs/research/encoder-benchmark.md` ("How the speed-up was reached", under "Refine in the ISPC kernel"); the timing rule is Note NN4.

## What made the first port slow

Two causes, which multiply:
- **Arithmetic.** With one block in every AVX2 lane the kernel was barely faster than scalar Rust. The assembly of one square site (inferred, not timed apart) puts the cost in ISPC's emulated 64-bit compares and carries for the u128 metric, the mask-width conversions and the spills; the multiplies were already one `vpmuludq` per four lanes, so a 32-bit split gains nothing.
- **Divergence.** A gang runs until its slowest lane's last sweep, mixed one- and two-region lanes run every move and all 16 palette entries, and lanes with different partitions score the union of their texels.

The host inputs and missing scalar early-outs were measured and ruled out for that path; another path needs its own measurement.

## What shipped

- **The exact double pre-select** (SKILL.md, Exactness): it attacks the arithmetic.
- **Band grouping:** the Rust wrapper orders each band's blocks by region count and partition before the call and restores raster order after it.

Sweep compaction, re-ganging only the lanes still sweeping, was a candidate and was not built. Production Max with the re-pick is NN8.

## Method for a new path

Time the same-block arm (one block in every lane) against the natural arm (production bands) first, on the same precomputed inputs, and check every arm writes the reference payloads. The ratio splits arithmetic from divergence before you pick a fix. Derive the gang work from the kernel's control flow (gangs of consecutive blocks) and compare it with the measured natural / same-block ratio: on the refine it agreed within 2 to 6 %, so the kernel needed no counters of its own. Then time candidate block orders as arrangements before building one.

## Timing rule

On the Linux test VM under Wine (i9-13900K), forced AVX2, one worker, median of 3 per image summed over the set, base and new run in both orders, ratios only (NN4). Run an ISPC-only control arm beside it; in NN4's run it timed within 1 % between the two builds. The controller arranges the VM.
