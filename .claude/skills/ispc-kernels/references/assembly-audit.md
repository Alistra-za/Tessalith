# Assembly audit

Run `tools/ispc-asm-audit.py`. Its header holds the options, the matcher table (regex, what the stub emits, which targets each control must hit) and the exit codes; this page says how to use it.

## Run

```
py -3.13 -I tools/ispc-asm-audit.py --ispc <ispc 1.32.0 exe> --out .claude/scratch/<name> --scope <regex> [--scope ...] [--base <parent rev>] [--source <copy of bc7e.ispc>]
```

The BC6H refine's scope: `--scope ^bc6r_ --scope ^RefineBlocksBC6H_ispc --scope ^ProbeMetricBC6H_ispc`. Its `bc6r_` helpers are all `inline`, so the count lands on the two exports' mangled bodies and C entry points; `^bc6r_` matches nothing today and stays for a helper that stops being inlined. A run builds the unit once and the stub, in parallel, in about 3 minutes; `--base` adds a second unit build beside them.

## Steps

1. **Select the scope.** Name the functions holding your new exact code and the exports their inlined helpers land in. The tool adds whatever those reach by `call` or `jmp`, lists what it pulled in and what it calls outside the file, and fails on an empty selection.
2. **Controls.** `tools/ispc-asm-audit-stub.ispc` holds one instance of each class (a float and a double `/`, `sqrt`, `rcp`, `rsqrt`, a multiply feeding an add, an `(int64)` cast of a double, a varying integer `/`). The tool fails when a matcher misses its control on a target where that class compiles. A removed `fp_barrier` tests only the FMA matcher, so a mutation run is a check of your barriers, not of the matchers.
3. **Counts.** Every class must read 0 in scope on every target. Inherited upstream code is outside the zero gate: pass `--base <parent rev>` and the tool reports the inherited functions' counts in both builds and every function whose count rose.

## Reading the result

A float `/` in exact code can show up as a reciprocal or as a division (the tool's header says which forms do what): grep the source for `/`, `sqrt`, `rcp` and `rsqrt` in your scope as well. The approximate reciprocals differ in precision per path (`docs/research/avx512-ispc.md`) and are the inferred, unverified cause of the Intel and AMD split (Note JC1). List each integer division site in your report.

## Known counts

On `7f7aee92a` the refine scope reads 0 in every class on SSE2, AVX2 and AVX-512. With the `bc6r_bar` of `bc6r_hdr_texel`'s sum removed (a scratch copy via `--source`, `--base HEAD`), AVX2 and AVX-512 read 144 FMAs and SSE2 stays 0: 12 in each `ProbeMetricBC6H_ispc` body (mangled and C entry) and 60 in each `RefineBlocksBC6H_ispc` body. Note NN2's per-site figures are 12 for that sum and 4 for the luminance. No inherited count rose. The inherited code holds `divps` (8, 8 and 4 on SSE2, AVX2 and AVX-512), so the fdiv matcher matches real code although the stub gives it no control.
