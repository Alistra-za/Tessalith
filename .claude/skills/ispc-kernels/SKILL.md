---
name: ispc-kernels
description: Use when editing Tessalith's vendored ISPC kernels (`bc7e.ispc`, `kernel.ispc`), regenerating the ISPC objects, adding an ISPC export, or chasing a byte-parity or timing failure on an ISPC path.
---

# ISPC kernels

`crates/encoders-sys/vendor/bc7e/bc7e.ispc` (BC7) includes `ispctc/kernel.ispc` (BC6H) at its end: one compile unit, built by one ISPC 1.32.0 call into four objects and one header under `vendor/ispc-objs/combined/` (Note NM2). A kernel change is judged by its encoded bytes on SSE2, AVX2 and AVX-512, and most ways to break them are invisible in the source: a fused multiply-add, an approximate reciprocal, a different summation order. `vendor/README-VENDOR.md` is the vendor record; this skill is the procedure and the measured rules around it.

## Steps: one kernel change

1. **Read first.** `.claude/mistakes/engine.md`, Notes NM and NN in `.claude/DECISIONS.md` (Grep it; it is too big to Read), and the README-VENDOR section of the kernel you touch ("BC7 patch history" or "BC6H patch history"). A BC7 edit keeps the compile unit's macro and assertion boundary ("Regeneration and checks"). Done when you can name the Rust reference your change must equal, or know there is none.
2. **Settle the reference.** An unchanged Rust reference serves as it is. When the change alters what the ported code computes, specify it in the Rust reference first, as the exact pre-select was in `crates/rrefine` (`docs/research/encoder-benchmark.md`, "How the speed-up was reached"). Write the parity test and see it go red on the kernel.
3. **Edit the source with a byte script:** one asserted match per hunk, CRLF kept, so the diff holds only your lines. Both sources are CRLF. Edit nothing under `vendor/` while a gate on the previous commit is still running; `vendor_manifest` fails mid-run (`.claude/mistakes/engine.md`).
4. **Regenerate.** `tools/regen-ispc.ps1 -Ispc <ISPC 1.32.0 ispc.exe> -Update`, then the same call without `-Update`: exit 0 and five MATCH. The script checks the version banner for `1.32.0`. A source change can leave the dispatcher object and the header byte-identical; verify all five and commit the ones that changed. After a change to the script itself, run `tools/regen-ispc.tests.ps1` by hand (NM8).
5. **Record it in `vendor/README-VENDOR.md`:** the change in its patch-history section (what it changes, its proof test, whether bytes move) and a new "Object hash history" table with the five files' bytes and SHA-256.
6. **Hash last.** `tools/hash-vendor.ps1` rewrites `vendor/SHA256SUMS`, which lists README-VENDOR.md too, so it runs after step 5. `cargo test -p encoders-sys -p sdc --test vendor_manifest` passes.
7. **Audit the assembly** with `tools/ispc-asm-audit.py` (`references/assembly-audit.md`). Done when it exits 0 with your new exact code in its scope: every matcher hit its positive control and reads 0 there.
8. **Test and judge the bytes** (Tests, below), on every path you can reach. Done when every pin, golden, `level_identity` and `encode_versions` test passes unchanged and the fixture files show no diff in `git status`. A moved pin or golden is a stop: report it to the controller with the path and the pins that moved. Output bytes move only under a DECISIONS note that names the affected paths, records the timing and decoded-quality results, specifies CPU-independent arithmetic, and names the `encode_version` arms or approved format tag it sets (CLAUDE.md, hard rules). The kernel tags are narrow: `bc7e-rN-<route>` names BC7 outputs (NM9), and `fork-bc6h-rN-ir|hdr` is written and read only on BC6H records encoded at Max (NN5), so a byte change outside Max BC6H needs what the note names for it. README-VENDOR "Frozen identities" names the tests that hold the tag literals.
9. **Time it** if the change is for speed, by `references/speed-model.md`.
10. **One commit, explicit paths:** the source, the changed objects, `SHA256SUMS`, README-VENDOR.md, and the shim, Rust and test changes that go with them. `build.rs` refuses objects that lack an export the Rust side calls, so a split commit does not build.

## Adding an export

Every layer names the export, and each must agree:
1. The `export` function in the `.ispc` source; give it a `uniform int64 fp_barrier` parameter when it does float work open to contraction or reassociation (Exactness).
2. `crates/encoders-sys/build.rs`: the name in `per_target`, which checks the dispatcher object and each target object for it.
3. `crates/encoders-sys/shim/sdc_shim.cpp`: the per-target declarations (the `_sse2` and `_avx2` names), a C function whose `switch (target)` sends 0 to SSE2, 3 to AVX2 and anything else to ISPC's dispatcher (`IspcTarget` numbers, JB3), and a `static_assert` of each struct the Rust side mirrors (size and offsets, as for `bc6h_refine_probe`).
4. `crates/encoders-sys/src/ffi.rs` and the safe wrapper beside the format's code (`src/bc6h.rs` for BC6H). The wrapper refuses bad buffer shapes before the call (`a_width_not_a_multiple_of_4_is_refused`, `a_short_band_is_refused` in `tests/bc6h_refine.rs`).
5. A test that calls it on each path, and a stack check with the production items when the export keeps large arrays per lane: the refine's deepest AVX-512 chain is 281,632 bytes (limit 393,216; PC1, PC2) inside a Rayon worker's 2 MiB stack (NN1), and `a_repick_band_runs_on_a_rayon_worker` runs the production re-pick on both routes.

## Exactness

- **Inherited splits.** Each ISPC target writes its own bytes, so the pins are per target (`level_identity.rs` header). On top of that the bytes depend on the CPU: AVX-512 against AVX2 (HZ2) and Intel against AMD on the same path (JC1), the only allowed CPU splits (CLAUDE.md, hard rules).
- **New code equals its reference.** On the same base, host and target, the kernel writes what its Rust reference writes, bit for bit (NN2, NN3); a new mismatch there is a regression. A difference across ISAs or paths is report-only (owner, 2026-12-06, BI-C8: quality holding up is the stop): compare the ISPC bases first, since HZ2 and JC1 explain a difference whose bases already differ, then report its quality effect.
- **Integer where Rust is integer.** Block coding, palettes and the BC6H value metric are integer. Never cast a double to `int64`: ISPC compiles it to a scalar `cvttsd2si` per lane on SSE2 and AVX2 (NN2).
- **The FMA barrier.** ISPC 1.32.0 with the regen flags fuses a multiply and an add into an FMA on AVX2 and AVX-512, never on SSE2, and the dispatcher's AVX2 test does not check for FMA (LU6). So every inexact product that feeds an add or a subtract gets the export's `fp_barrier` (always 0 from the host) ORed into its bits: `bc6r_bar` and `bc6r_barf` in `kernel.ispc`. The compiler cannot see through it. Exact products carry one too, so the audit reads zero. `--opt=disable-fma` is unit-wide and would risk moving existing BC7 and BC6H payloads (NN2).
- **Pinned order.** Sums keep the Rust reference's order and association, written out with brackets: `(q_R + q_G) + q_B`, with the squares and the partial sum barred.
- **Double pre-select with an exact fallback** (NN2, `crates/rrefine/src/bc6h/metric.rs`). Its domain is the Grid MaxValue metric: a Wide MaxValue block stays in Rust and MaxPeak scores its ordered `f64` metric with no pre-select. Each palette entry gets a double sum; the first least sum is the winner w. Every other entry within 8 representable doubles of w's sum (twice the proven bound) is a candidate, except a later entry whose decode equals w's in all three channels; an earlier equal decode stays. With candidates, w and the candidates are scored exactly in index order and the first least exact score wins; texel 0's lower-half fallback runs the same steps. That is the exhaustive pick on every input. Prove the bound for your own metric before you copy the window.
- **No float division, square root, reciprocal, `log`, `exp` or `pow` in exact code.** The refine has none (NN2). Under `--opt=fast-math` a float `/` compiles to an approximate reciprocal (`references/assembly-audit.md`).
- **Upstream code keeps its arithmetic.** The rules above bind new code. Changing the arithmetic of existing bc7e or Intel code moves bytes, so it is a planned task under CLAUDE.md's "A measured speed change may alter bytes" rule.

## Tests

Verification runs with `SDC_ACCEPT_PINS` and `SDC_RECORD_LEVEL_HASHES` unset: any value, even 0, changes what the tests do. Check `git status` on the fixture files afterwards. A re-pin is the controller's call, made through a DECISIONS note.
- **Parity against the Rust reference.** `crates/encoders-sys/tests/bc6h_refine.rs` is the pattern: the kernel against `rrefine` on SSE2, AVX2 and AVX-512, never against recorded bytes, so it runs on Intel CPUs too. Witness blocks are built where fusion, association or a shift would change the bits, and each check prints `PARITY` or `REFINE` lines with the mismatch count (read with `--nocapture`).
- **Corpus parity.** `crates/engine/tests/bc6h_corpus.rs` with `SDC_BC6H_CORPUS=refine-parity`, `SDC_BC6H_ARM=max-repick` (production Max; the default `max` skips the re-pick) and `SDC_BC6H_TARGET=sse2|avx2|avx512` encodes each image with the kernel and with the Rust refine from the same ISPC base. Its header lists the other variables; it needs the bench images. Limits: it records the first differing block per image and fails after the last image; it passes when neither arm captured observations, and `control` with `refine-parity` encodes at Max under a control label (backlog `bc6h-parity-no-observations`); the Rust MaxPeak oracle computes its qualification mask twice (backlog `bc6h-peak-oracle-mask-twice`).
- **Pins.** `crates/encoders-sys/tests/level_identity.rs`, `bc6h.rs`, `bc7.rs`, `target.rs`, the engine goldens and `crates/engine/tests/encode_versions.rs`. Test builds encode on AVX2 at most; lift the cap in a scoped block as `tools/gate.ps1` does, so the next run is capped again:
  ```powershell
  $env:SDC_TEST_AVX512 = '1'
  try { cargo test --offline -p encoders-sys -p sdc --test level_identity --test bc6h --test bc7 --test target --test bc6h_refine }
  finally { Remove-Item Env:SDC_TEST_AVX512 }
  ```
  On AVX-512, `encode_versions`' identity check returns early while its RDO and profile-hash tests still run. On an Intel CPU the byte pins skip (JC2) and `identity.json`'s per-ISA payload hashes are not compared, the other fields are. A `cargo test --release` leaves capped release exes behind (HZ3); rebuild before packaging.
- **Paired outputs.** For a change meant to keep every output, encode every identity and RDO fixture with the parent and with the candidate on the same forced ISA (SSE2, AVX2, AVX-512) and compare full-DDS and payload SHA-256 (NM4, NN3). That covers the payloads `identity.json` does not pin. No tool for it is tracked.
- **Mutation where no behavioural red exists** (CODING_STANDARDS.md, "A RED comes from real behaviour"). A barrier, a pre-select window or a tie rule can pass every test unmutated. Mutate the new code (drop a barrier, narrow the window) and show a parity test or the audit fails.

## Comments

A `shortcut:` comment marks a known limit and says when to upgrade it (CLAUDE.md). The backlog row `bc6h-kernel-shortcut-comment` is a `shortcut:` in `kernel.ispc` with no upgrade condition, due at the next vendor edit: fold it into yours, since any source edit pays for the regeneration above.
