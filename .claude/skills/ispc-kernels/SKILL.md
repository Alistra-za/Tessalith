---
name: ispc-kernels
description: Use when editing Tessalith's vendored ISPC kernels (`bc7e.ispc`, `kernel.ispc`), regenerating the ISPC objects, adding an ISPC export, or chasing a byte-parity or timing failure on an ISPC path.
---

# ISPC kernels

`crates/encoders-sys/vendor/bc7e/bc7e.ispc` (BC7) includes `ispctc/kernel.ispc` (BC6H) at its end: one compile unit, built by one ISPC 1.32.0 call into the five files under `vendor/ispc-objs/combined/` (Note NM2). A kernel change is judged by its encoded bytes on SSE2, AVX2 and AVX-512, and most ways to break them are invisible in the source: a fused multiply-add, an approximate reciprocal, a different summation order. `vendor/README-VENDOR.md` is the vendor record; this skill is the procedure and the measured rules around it.

## Steps: one kernel change

1. **Read first.** `.claude/mistakes/engine.md`, Notes NM and NN in `.claude/DECISIONS.md` (Grep it; it is too big to Read), and the README-VENDOR section of the kernel you touch ("BC7 patch history" or "BC6H patch history"). Done when you can name the Rust reference your change must equal, or know there is none.
2. **Change the Rust reference first** when the kernel ports one (`crates/rrefine` is the oracle of the BC6H Max refine). The exact pre-select was specified in the Rust refine before the kernel (`docs/research/encoder-benchmark.md`, "How the speed-up was reached"). Write the parity test and see it go red on the kernel.
3. **Edit the source with a byte script:** one asserted match per hunk, CRLF kept, so the diff holds only your lines. Both sources are CRLF. Edit nothing under `vendor/` while a gate on the previous commit is still running; `vendor_manifest` fails mid-run (`.claude/mistakes/engine.md`).
4. **Regenerate.** `tools/regen-ispc.ps1 -Ispc <ISPC 1.32.0 ispc.exe> -Update`, then the same call without `-Update`: exit 0 and five MATCH. The script refuses any other ISPC version. After a change to the script itself, run `tools/regen-ispc.tests.ps1` by hand (NM8).
5. **Record it in `vendor/README-VENDOR.md`:** the change in its patch-history section (what it changes, its proof test, whether bytes move) and a new "Object hash history" table with the five files' bytes and SHA-256.
6. **Hash last.** `tools/hash-vendor.ps1` rewrites `vendor/SHA256SUMS`, which lists README-VENDOR.md too, so it runs after step 5. `cargo test -p encoders-sys -p sdc --test vendor_manifest` passes.
7. **Audit the assembly** (below). Done when every banned class reads 0 in the functions you added or changed.
8. **Test** (below), on every path you can reach. Done when every pin, golden, `level_identity` and `encode_versions` test passes unchanged, or a moved one is reported to the controller. When a ruling lets output bytes move, the kernel revision name moves with them: `bc7e-rN-<route>` (NM9) or `fork-bc6h-rN-ir|hdr` (NN5), in `encoders_sys::versions()`; README-VENDOR "Frozen identities" names the tests that hold the literals.
9. **Time it** if the change is for speed (see "Speed").
10. **One commit, explicit paths:** the source, the five objects, `SHA256SUMS`, README-VENDOR.md, and the shim, Rust and test changes that go with them. `build.rs` refuses objects that lack an export the Rust side calls, so a split commit does not build.

## Adding an export

Every layer names the export, and each must agree:
1. The `export` function in the `.ispc` source; `uniform int64 fp_barrier` among its parameters when it does float work (Exactness).
2. `crates/encoders-sys/build.rs`: the name in `per_target`, which checks the dispatcher object and each target object for it.
3. `crates/encoders-sys/shim/sdc_shim.cpp`: the per-target declarations (the `_sse2` and `_avx2` names) and a C function whose `switch (target)` sends 0 to SSE2, 3 to AVX2 and anything else to ISPC's dispatcher (`IspcTarget` numbers, JB3).
4. `crates/encoders-sys/src/ffi.rs` and the safe wrapper beside the format's code (`src/bc6h.rs` for BC6H).
5. A test that calls it on each path, and an AVX-512 stack check if the export keeps large arrays per lane: the refine's AVX-512 frame is 354,104 bytes inside a Rayon worker's 2 MiB stack (`a_peak_band_runs_on_a_rayon_worker`, NN1).

## Exactness

- **Inherited splits.** Each ISPC target writes its own bytes, so the pins are per target (`level_identity.rs` header). On top of that the bytes depend on the CPU: AVX-512 against AVX2 (HZ2) and Intel against AMD on the same path (JC1), the only allowed CPU splits (CLAUDE.md, hard rules). New kernel code adds no split: it computes what its Rust reference computes, bit for bit, on every target (NN2).
- **Cross-path differences are reported, not refused.** Byte equality across ISPC paths is report-only (owner, BI-C8 in Note NN): report a difference with its quality effect and let the controller decide. Quality holding up is the stop.
- **Integer where Rust is integer.** Block coding, palettes and the BC6H value metric are integer. Never cast a double to `int64`: ISPC compiles it to a scalar `cvttsd2si` per lane on SSE2 and AVX2 (NN2).
- **The FMA barrier.** ISPC 1.32.0 with the regen flags fuses a multiply and an add into an FMA on AVX2 and AVX-512, never on SSE2, and the dispatcher's AVX2 test does not check for FMA (LU6). So every inexact product that feeds an add or a subtract gets the export's `fp_barrier` (always 0 from the host) ORed into its bits: `bc6r_bar` and `bc6r_barf` in `kernel.ispc`. The compiler cannot see through it. Exact products carry one too, so the audit reads zero. `--opt=disable-fma` is unit-wide and would risk moving existing BC7 and BC6H payloads (NN2).
- **Pinned order.** Sums keep the Rust reference's order and association, written out with brackets: `(q_R + q_G) + q_B`, with the squares and the partial sum barred.
- **Double pre-select with an exact fallback** (NN2). To speed up an exact integer metric, rank the candidates by a double sum, score the double winner exactly, then score exactly, in index order, every candidate within twice the proven error bound of it (8 doubles for the value metric); the first least exact score wins. That is the exhaustive pick on every input, whatever the rounding or fusion of the doubles. Prove the bound for your metric before you copy the window.
- **No float division, square root, reciprocal, `log`, `exp` or `pow` in exact code.** The refine has none (NN2). The vendored objects use the approximate reciprocals `vrcpps` (AVX2) and `vrcp14ps` (AVX-512), of different precision (`docs/research/avx512-ispc.md`); `rcpps` is the inferred, unverified cause of the Intel and AMD split (JC1). Under `--opt=fast-math` a division may compile to a reciprocal multiply (a guess, `docs/research/encoder-benchmark.md`).
- **Upstream code keeps its arithmetic.** The rules above bind new code. Changing the arithmetic of existing bc7e or Intel code moves bytes, so it is a planned task under CLAUDE.md's "A measured speed change may alter bytes" rule.

## Assembly audit

No audit script is tracked; the BC6H refine's lived in a gitignored scratch folder. Rebuild it from this recipe (the refine ledger, `docs/superpowers/audits/bc6h-ispc-refine-ledger/plan/`, untracked and present only in the main checkout if at all: `task-2-report.md` and `task-4-report.md`):
1. From the repo root: `ispc -O2 --arch=x86-64 --target-os=windows --target=sse2,avx2,avx512skx-x16 --opt=fast-math crates/encoders-sys/vendor/bc7e/bc7e.ispc --emit-asm`, with `-o` into a scratch folder (the regen flags plus `--emit-asm`).
2. Select the functions you added or changed and everything they reach by `call` or `jmp`, on each target. Fail when the selection is empty. The refine selected names starting `bc6r_` plus its two exports; ISPC inlines most helpers, so the count lands on the exports' mangled bodies and C entry points.
3. Count each class in the selection, per target:

| Class | Mnemonics, matched as whole opcodes | Why |
|---|---|---|
| FMA | prefixes `vfmadd`, `vfmsub`, `vfnmadd`, `vfnmsub` | fusion differs from Rust's separate multiply and add |
| Approximate reciprocal | `rcpps`, `rcpss`, `vrcp14ps` and the other `rcp` forms; `rsqrtps`, `rsqrtss` and `v` forms | precision differs per path, likely per vendor |
| Float-to-int conversion | `cvttsd2si` | the scalar per-lane `int64` cast |
| Float division | `divps`, `divpd`, `divss`, `divsd` and `v` forms | exact code has none (NN2) |
| Square root | `sqrtps`, `sqrtpd`, `sqrtss`, `sqrtsd` and `v` forms, kept apart from `rsqrt` | exact code has none (NN2) |
| Integer division | `div`, `idiv` as whole opcodes, kept apart from the float forms | list each site in your report |

The BC6H audit checked the first three classes only; the last three were added by the backlog row `ispc-kernel-skill`. Show the audit is not blind: with one barrier removed, the refine's AVX2 and AVX-512 counts rose to 12 FMAs (HDR sum) or 4 (luminance), and SSE2 stayed 0 (NN2).

## Tests

- **Parity against the Rust reference.** `crates/encoders-sys/tests/bc6h_refine.rs` is the pattern: the kernel against `rrefine` on SSE2, AVX2 and AVX-512, never against recorded bytes, so it runs on Intel CPUs too. Witness blocks are built where fusion, association or a shift would change the bits, and each check prints `PARITY` or `REFINE` lines with the mismatch count (read with `--nocapture`).
- **Corpus parity.** `crates/engine/tests/bc6h_corpus.rs` (`SDC_BC6H_CORPUS=refine-parity`, `SDC_BC6H_TARGET=sse2|avx2|avx512`) encodes each image with the kernel and with the Rust refine from the same ISPC base and fails on the first differing block. Its header lists the other variables. It needs the bench images.
- **Pins.** `crates/encoders-sys/tests/level_identity.rs`, `bc6h.rs`, `target.rs`, the engine goldens and `crates/engine/tests/encode_versions/identity.json`. Test builds encode on AVX2 at most; the gate's `avx512` step lifts the cap: `SDC_TEST_AVX512=1 cargo test --offline -p encoders-sys -p sdc --test level_identity --test bc6h --test target --test bc6h_refine` (`tools/gate.ps1`). `encode_versions` returns early on AVX-512, and on an Intel CPU the byte pins skip (JC2), so a pass there proves less.
- **A moved pin is a stop.** Report which pin moved, on which path, and why. A re-pin needs a DECISIONS note that names the keys, and the controller or owner decides it.
- **Mutation where no behavioural red exists** (CODING_STANDARDS.md, "A RED comes from real behaviour"). A barrier, a pre-select window or a tie rule can pass every test unmutated. Mutate the new code (drop a barrier, narrow the window) and show a parity test or the audit fails.

## Speed

The first ISPC port of the BC6H MaxValue refine took 1.92x the 3.3 Max encode time. Its refine phase took 1.95x to 2.40x the Rust refine on two diagnostic lists. Two causes, which multiply:
- **Arithmetic.** With one block copied into all eight AVX2 lanes, the kernel took 0.90 to 0.92 of scalar Rust's time per block. The assembly points at ISPC's emulated 64-bit compares and carries for the u128 metric, the mask-width conversions and the spills (inferred; the derived cost is about 7x the scalar work per lane). The multiplies were already one `vpmuludq` per four lanes, so a 32-bit split gains nothing.
- **Divergence**, x2.1 to x2.65: a gang runs until its slowest lane's last sweep, mixed one- and two-region lanes run every move and all 16 palette entries, and lanes with different partitions score the union of their texels.

What shipped: the exact double pre-select (Exactness) and **band grouping**, where the Rust wrapper orders each band's blocks by region count and partition before the call and restores raster order after it, for 0.034 % of the refine time. The port without the re-pick then took 0.8263 (MaxValue) and 0.6904 (MaxPeak) of 3.3's Max time (NN4); production Max with the re-pick is NN8. Sweep compaction, re-ganging only the lanes still sweeping, was a candidate and was not built. Moving work off the host gains nothing: host inputs were 0.08 % of the refine.

For a new kernel path, time the same-block arm against the natural arm first: that splits arithmetic from divergence before you pick a fix. Sources: `docs/research/encoder-benchmark.md` ("How the speed-up was reached") and the untracked refine ledger's `s2-diagnostic.md`.

**Timing rule.** On the Linux test VM under Wine (i9-13900K), forced AVX2, one worker, median of 3 per image summed over the set, base and new run in both orders, ratios only, with an ISPC-only control arm within 1 % (NN4). The controller arranges the VM.

## Comments

A `shortcut:` comment marks a known limit and says when to upgrade it (CLAUDE.md). The backlog row `bc6h-kernel-shortcut-comment` is the counter-example: a `shortcut:` in `kernel.ispc` with no upgrade condition. Fix it only when your task covers that line, since any source edit runs the full regeneration above.
