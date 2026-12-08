# Assembly audit

No audit script is tracked. The BC6H refine's `asm_audit.py` lived in a gitignored scratch folder; its recipe is in the refine ledger (`docs/superpowers/audits/bc6h-ispc-refine-ledger/plan/`, untracked and present only in the main checkout if at all: `task-2-report.md`, `task-4-report.md`). Rebuild it from the steps below.

## Steps

1. **Emit the assembly** with the same ISPC 1.32.0 executable as the regeneration, from the repo root, in AT&T syntax (ISPC's default; pass it explicitly so the matchers below hold):
   `ispc -O2 --arch=x86-64 --target-os=windows --target=sse2,avx2,avx512skx-x16 --opt=fast-math --emit-asm --x86-asm-syntax=att crates/encoders-sys/vendor/bc7e/bc7e.ispc -o <scratch>/unit.s`
   ISPC writes one file per target (`unit_sse2.s`, `unit_avx2.s`, `unit_avx512skx.s`).
2. **Select the scope.** The functions holding your new exact code, plus the functions its inlined helpers land in (ISPC inlines most helpers, so the count usually lands on the exports' mangled bodies and C entry points), plus whatever they reach by `call` or `jmp`. Fail when the selection is empty. The refine selected names starting `bc6r_` and its two exports.
3. **Prove each matcher sees its class.** Compile a stub `.ispc` with the same flags holding one instance of each class (a float `/`, `sqrt`, `rcp`, `rsqrt`, a multiply feeding an add, a `(int64)` cast of a double, a varying integer `/`), and require every matcher to count at least one hit on every target where the class compiles. A removed `fp_barrier` tests only the FMA matcher.
4. **Count per target.** Zero is required in the scope of step 2. Inherited upstream code is outside the zero gate: its counts are compared with the parent commit's build of the same functions, and a rise is reported.

## Matchers (AT&T, whole mnemonic at the start of an instruction line)

| Class | Regex | Seen in the stub (ISPC 1.32.0, regen flags) |
|---|---|---|
| FMA | `vf(n)?m(add\|sub)` | `vfmadd213ps`, `vfmadd231pd`, `vfnmadd213ps`; none on SSE2 |
| Approximate reciprocal | `v?rcp(14\|28)?[ps][sd]`, `v?rsqrt(14\|28)?[ps][sd]` | `rcpps`, `vrcpps`, `vrcp14ps`, `vrcp14pd`, `vrsqrt14ps` |
| Float-to-int64 conversion | `v?cvttsd2si[lq]?`, `v?cvtt[ps][sd]2u?qq` | `cvttsd2si`, `vcvttsd2si` (SSE2, AVX2); `vcvttpd2qq` (AVX-512) |
| Float division | `v?div[ps][sd]` | none: under `--opt=fast-math` a float `/` compiled to `rcp` plus a Newton step (FMA on AVX2 and AVX-512) |
| Square root | `v?sqrt[ps][sd]` (kept apart from `rsqrt`) | `sqrtps`, `vsqrtps`, `vsqrtpd` |
| Integer division | `i?div[bwlq]` | `idivl` |

So a float `/` in exact code shows up as a reciprocal, not a division: grep the source for `/`, `sqrt`, `rcp` and `rsqrt` in your scope as well. The approximate reciprocals differ in precision per path (`docs/research/avx512-ispc.md`) and are the inferred, unverified cause of the Intel and AMD split (Note JC1). The BC6H refine audit counted only FMA, `rcp`, `rsqrt` and `cvttsd2si`; division, square root, integer division and the AVX-512 `vcvttpd2qq` spelling were added by the backlog row `ispc-kernel-skill`. List each integer division site in your report.

## Known counts

With one barrier removed, the refine's AVX2 and AVX-512 counts rose to 12 FMAs (the HDR sum) or 4 (the luminance), and SSE2 stayed 0 (Note NN2).
