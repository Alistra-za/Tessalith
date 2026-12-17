# Assembly audit

Run `tools/ispc-asm-audit.py`. Its header holds the options, the matcher table (regex, what the stub emits, which targets each control must hit) and the exit codes; this page says how to use it.

## Run

```
py -3.13 -I tools/ispc-asm-audit.py --ispc <ispc 1.32.0 exe> --out .claude/scratch/<name> --scope <regex> [--scope ...] [--base <parent rev>] [--source <copy of bc7e.ispc>] [--allow-indirect]
```

The BC6H refine's scope: `--scope ^bc6r_ --scope ^RefineBlocksBC6H_ispc --scope ^ProbeMetricBC6H_ispc`. Its `bc6r_` helpers are `inline` except the `noinline` passes (`bc6r_seed_pass`, `bc6r_hdr_seed_pass`, `bc6r_sort`, `bc6r_value_sweeps`, `bc6r_hdr_sweeps`, `bc6r_pick_pass` and `bc6r_block_pass`, which `^bc6r_` matches); the rest of the count lands on the two exports' mangled bodies and C entry points; `^bc6r_` also stays for a helper that stops being inlined. A run builds the unit once and the stub, in parallel, in about 3 minutes; `--base` adds a second unit build beside them. Each run writes a new `run-*` folder under `--out` (about 40 MB, 80 MB with `--base`) and deletes nothing, so delete old runs yourself.

## Steps

1. **Select the scope.** Name the functions holding your new exact code and the exports their inlined helpers land in. The tool adds whatever those reach by `call` or `jmp`, lists what it pulled in and what it calls outside the file, and fails on an empty selection or on an indirect call it cannot follow (`--allow-indirect` reports it instead; say why in your report).
2. **Controls.** `tools/ispc-asm-audit-stub.ispc` holds one export per instruction form, and the tool fails when a matcher misses one on a target where that form compiles, or counts a 32-bit conversion as `cvt64`. A removed `fp_barrier` tests only the FMA matcher, so a mutation run is a check of your barriers, not of the matchers. `--self-test` checks the parser and the gates on in-memory assembly in under a second, without ISPC.
3. **Counts.** Every class must read 0 in scope on every target. Inherited upstream code is outside the zero gate: pass `--base <parent rev>` and the tool reports the inherited functions' counts in both builds and every function whose count rose.

## Reading the result

A float `/` in exact code can show up as a reciprocal or as a division (the tool's header says which forms do what): grep the source for `/`, `sqrt`, `rcp` and `rsqrt` in your scope as well. The approximate reciprocals differ in precision per path (`docs/research/avx512-ispc.md`) and are the inferred, unverified cause of the Intel and AMD split (Note JC1). List each integer division site in your report.

## Known counts

On `7f7aee92a` the refine scope reads 0 in every class on SSE2, AVX2 and AVX-512. With the `bc6r_bar` of `bc6r_hdr_texel`'s sum removed (a scratch copy via `--source`, `--base HEAD`), AVX2 and AVX-512 read 144 FMAs and SSE2 stays 0: 12 in each `ProbeMetricBC6H_ispc` body (mangled and C entry) and 60 in each `RefineBlocksBC6H_ispc` body. Note NN2's per-site figures are 12 for that sum and 4 for the luminance. No inherited count rose.