# Speed model of an ISPC kernel port

Measured on the BC6H MaxValue refine port. The historical figures and tables are in `docs/research/encoder-benchmark.md` ("How the speed-up was reached") and Note NN4; the diagnosis is the untracked refine ledger's `s2-diagnostic.md`.

## What made the first port slow

The first port took 1.92x the 3.3 Max encode time; its refine phase took 1.95x and 2.40x the Rust refine on two diagnostic image lists. Two causes, which multiply:
- **Arithmetic.** With one block copied into all eight AVX2 lanes, the kernel took 0.90 to 0.92 of scalar Rust's time per block. The assembly points at ISPC's emulated 64-bit compares and carries for the u128 metric, the mask-width conversions and the spills (inferred; the derived cost is about 7x the scalar work per lane). The multiplies were already one `vpmuludq` per four lanes, so a 32-bit split gains nothing.
- **Divergence**, x2.1 to x2.65: a gang runs until its slowest lane's last sweep, mixed one- and two-region lanes run every move and all 16 palette entries, and lanes with different partitions score the union of their texels.

In that diagnostic the host inputs were 0.08 % of the refine and no scalar early-out was missing; another path needs its own measurement.

## What shipped

- **The exact double pre-select** (SKILL.md, Exactness).
- **Band grouping:** the Rust wrapper orders each band's blocks by region count and partition before the call and restores raster order after it, for 0.034 % of the refine time.

The port without the re-pick then took 0.8263 (MaxValue) and 0.6904 (MaxPeak) of 3.3's Max time (NN4); production Max with the re-pick is NN8. Sweep compaction, re-ganging only the lanes still sweeping, was a candidate and was not built.

## Method for a new path

Time the same-block arm (one block in every lane) against the natural arm (production bands) first. The ratio splits arithmetic from divergence before you pick a fix, and the derived gang work tracked the measured ratio within 2 to 6 %.

## Timing rule

On the Linux test VM under Wine (i9-13900K), forced AVX2, one worker, median of 3 per image summed over the set, base and new run in both orders, ratios only (NN4). Run an ISPC-only control arm beside it; in NN4's run it timed within 1 % between the two builds. The controller arranges the VM.
