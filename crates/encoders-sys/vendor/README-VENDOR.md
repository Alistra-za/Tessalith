# Tessalith BC7 and BC6H kernel forks

Tessalith maintains its own forks of two ISPC kernels, at the paths the compiler reads: bc7e for BC7, and the BC6H
encoder of Intel's ISPC Texture Compressor. Each source holds Tessalith's changes directly, with the fork notice at
the top and the upstream notices kept verbatim; edit them in place. The two are one ISPC compile unit: `bc7e/bc7e.ispc`
includes `ispctc/kernel.ispc` at its end. The live patch series and the pristine bc7e copy were retired on
2026-12-05; "Retired patch files" below keeps an immutable copy of each patch. The licences and attributions are in
[THIRD_PARTY_NOTICES.md](../../../THIRD_PARTY_NOTICES.md) and `LICENSES/`.

| Path | What it is | Upstream | Licence |
|---|---|---|---|
| bc7e/bc7e.ispc | The BC7 fork: Binomial LLC's bc7e with Tessalith's changes ("BC7 patch history") | [richgel999/bc7enc_rdo](https://github.com/richgel999/bc7enc_rdo/tree/b9438627eef73a1157e84201b6fa6eb2ffd6d9f0) at b9438627eef73a1157e84201b6fa6eb2ffd6d9f0 | Apache-2.0 for the original (`LICENSES/Apache-2.0-bc7e.txt`); Tessalith's modifications GPL-3.0-or-later |
| bc7enc_rdo/LICENSE | bc7enc_rdo's licence, which also covers rgbcx (the Rust `bcenc` crate ports it, and `crates/bcenc/src/lib.rs` cites this file) | same | bc7e.ispc: Apache-2.0; rgbcx: MIT or Unlicense |
| ispctc/kernel.ispc | The BC6H fork: Intel's ISPC kernel with Tessalith's changes, holding the BC6H encoder and its unguarded helpers; `block_quant` and `opt_endpoints` are retained but no BC6H path calls them ("BC6H patch history") | [GameTechDev/ISPCTextureCompressor](https://github.com/GameTechDev/ISPCTextureCompressor/tree/79ddbc9) at 79ddbc9 | MIT for the original (`LICENSES/ISPCTextureCompressor-license.txt`); Tessalith's modifications GPL-3.0-or-later |
| ispctc/ispc_texcomp.h | Intel's host header, trimmed to `rgba_surface`, `bc6h_enc_settings` and six functions; the shim defines four, and the declarations of `GetProfile_bc6h_fast` and `GetProfile_bc6h_slow` have no definition since 3.6 (those BC6H levels were removed) | same | as kernel.ispc |
| ispctc/license.txt | The ISPC Texture Compressor licence | same | MIT |
| `../shim/sdc_shim.cpp` (outside `vendor/`) | Tessalith's C ABI over both kernels. It holds three of Intel's BC6H profile builders (Fast and Slow were removed in 3.6) and `CompressBlocksBC6H`, moved unchanged from `ispc_texcomp.cpp` under Intel's notice on 2026-12-05; the rest of that file was removed | same | as kernel.ispc |
| ispc-objs/combined/ | Built from bc7e/bc7e.ispc and the ispctc/kernel.ispc it includes, in one call: `-O2 --target=sse2,avx2,avx512skx-x16 --opt=fast-math`, assertions on (bc7e's asserts are no-ops inside its own file, as its former `--opt=disable-assertions` build had them; Intel's stay live). `encoders.obj` (the dispatcher), `encoders_sse2.obj`, `encoders_avx2.obj`, `encoders_avx512skx.obj` and the header `encoders_ispc.h` | none | as the sources |

## Regeneration and checks

`tools/regen-ispc.ps1` builds every object for the three ISPC targets in one call with one compiler, ISPC 1.32.0
(`-Ispc`; Note LU3), which also fixes an AVX-512 miscompile of 1.31.0 (ISPC issue 3891). The script refuses any other
ISPC version and the removed `-Ispc512`, `-Bc7eSource` and `-Bc7eOnly`, passes `--arch=x86-64 --target-os=windows`,
runs with the repo root as working directory and the repo-relative path of `bc7e/bc7e.ispc`, and normalises line 2 of
the generated header, so a rebuild on any machine is byte-identical. Run `tools/regen-ispc.ps1 -Ispc <1.32.0>` to check
(exit 0 = all MATCH, 5/5). The script names the five files; a build that does not produce all of them fails before any
comparison or copy. A vendored file of the five that is absent is reported as `MISSING`, and any other file under
`ispc-objs/` as `EXTRA`; both count as differences, and `-Update` never deletes a file and refuses while an `EXTRA`
file exists. After `-Update`, run `tools/hash-vendor.ps1` to refresh [SHA256SUMS](SHA256SUMS).

In the compile unit, `bc7e.ispc` saves the state of `assert` (an ISPC macro) and of `UINT_MAX` (which ISPC 1.32.0
leaves undefined and bc7e defines) with `#pragma push_macro`, makes `assert` a no-op for its own code and restores
both, then undefines every other macro it defined before its last line includes `kernel.ispc`, so the Intel kernel
compiles with its asserts live and sees no bc7e macro. Being included last, the
kernel's names (its `clamp(float, int, int)` overload of ISPC's `clamp` among them) are declared after every bc7e use,
and the kernel uses no bc7e name.

`SHA256SUMS` lists every file under this folder, hidden ones included, except itself. `tools/hash-vendor.ps1` writes
it and `crates/encoders-sys/tests/vendor_manifest.rs` checks it both ways: a listed file missing or changed, an
unlisted file, a path listed twice, a `patches/` path, a `.patch` file or a pristine `bc7enc_rdo/bc7e.ispc` fails, and
so does any file under `ispc-objs/` other than the five. `build.rs` checks the header for the four bc7e ABI markers and
each object for the entry points the shim and the dispatcher call, and the shim checks that Intel's C++ structs
(`ispctc/ispc_texcomp.h`) have ISPC's layout.
A kernel change is judged by its encoded output on SSE2, AVX2 and AVX-512 (`SDC_TEST_AVX512=1`): the `encoders-sys`
pins (`bc6h`, `bc7`, `level_identity`), the engine goldens and `encode_versions`.

## Frozen identities

The manifest's bc7e tags are bare names from `encoders_sys::versions()`, compared by name (Note NL4): `bc7e_patch` on
every format, `bc7e_fixes` on BC7 only (Note LR). `bc7e_fixes` names the output's route and the kernel revision that
last changed that route's bytes: `nm`, `pdm` and `std` at `bc7e-r1`, and `bc7e-r2-pdm` for an `rmaos`, `skin_rfaos`,
complex `_m` or generic data map at Max whose alpha is opaque for certain or holds data, which takes the signed
partition estimate (Notes PC4, PC6). `bc6h_max` is written and read only on a BC6H
record encoded at Max (Note NN5, NN7): the names of the BC6H refine routes the output's mips took, `+`-joined in-range
first, each route named on its own (`bc6h_max_ir`, `bc6h_max_hdr`) so that a later change to one route ages only the
outputs that took it.

```text
bc7e_patch = 0001-exact-opaque-alpha
bc7e_fixes = bc7e-r1-nm | bc7e-r1-pdm | bc7e-r1-std | bc7e-r2-pdm
bc6h_max   = fork-bc6h-r1-ir | fork-bc6h-r1-hdr | fork-bc6h-r1-ir+fork-bc6h-r1-hdr
```

Records written before 3.4 carry `<name>@sha256:<digest>`, the digest being the SHA-256 of the raw patch file at the
cut: `a15f9db48ec502a0fefb0d93a40b7e9e704f099fc2a0e94fb1d136c57b3809d4` for 0001 and
`09482c99b3e37e7f06b6565f7932bf21042a68fdf0ce135db07e8bab09b0740d` for `0005-bc7e-fixes`. Currency ignores the digest; a
BC7 record whose `bc7e_fixes` name is of no known revision (`bc7e-r1-…`, `bc7e-r2-…`) reads as an older encode, and so
do a Max record with the `bc7e-r1` name of a map that takes `bc7e-r2-pdm` now and a Max BC6H record without `bc6h_max`
or with another route name. A known revision with a route it never had is stale. `engine`
`api::tests::records_compare_encoder_names_only` (the verdicts) and `tests/events_manifest.rs`
`encoder_versions_come_from_the_encoders_crate` (the written object) hold them as literals.

## Object hash history

The cut is `13260c12353224a5efdcf635975a06dc033b0ed6` (3.4.0 with the live patch series). The standalone fork, the `crates/encoders-sys/vendor/ispc-objs` Git tree `495017fe1845cea3a56085127cefe8ffc3e970a0` (the content that survives a rebase; it was first tested at commit `81f9f6b64964d1245c6dac46752397c374e7c351`), regenerated the objects from the pruned Intel kernel (BC6H patch history, "Fork prune"): the three Intel target objects changed, the Intel
dispatcher object, both generated headers and every bc7e file did not, and every output pin, golden,
`level_identity` and `encode_versions` test passed unchanged where it applies: on AVX2 and AVX-512, and on SSE2 as 118
forced-SSE2 goldens, the explicit SSE2 encoder rows and paired fixture comparisons. The `encode_versions` identity
payload check returns early on AVX-512, so the paired comparisons cover the payloads it does not pin there.

| File under `ispc-objs/` | Cut SHA-256 | Standalone fork SHA-256 |
| --- | --- | --- |
| bc7e/bc7e.obj | 96d965f22250a7bba96866f88e66d1c2a164214003b4b67f3f7143c67742a160 | unchanged |
| bc7e/bc7e_sse2.obj | ff5930fdbcaa668f29314ea90c7cc344f7fd0a899d5e3c7aba1842386eda91b3 | unchanged |
| bc7e/bc7e_avx2.obj | 67becafd3256c6f4065b3db4243cdc97a3db36c7a89d0bc27b76935204a9429f | unchanged |
| bc7e/bc7e_avx512skx.obj | 6f5e47d06e3f792e6036c21e938a4e39909877f2f33647da14e647d3819a8c44 | unchanged |
| bc7e/bc7e_ispc.h | 5fdc21e0cc1e479c865e5504d0d58feb6db1b8a788916bbe3ba58e3d56befd72 | unchanged |
| ispctc/kernel.obj | db3ce6816acd0eb2413f75e5a2f38cfe7d140e01795031b0dcb2941baa629879 | unchanged |
| ispctc/kernel_sse2.obj | 0a4a0dd5a6cea438347774b81dbc4c4eced2a6cbc4bdded183c19a47da6d0541 | 72b3b9f5ed4d96e36c7c425aee030ad47e94fd446a6aaeb24a4f977cea06a41b |
| ispctc/kernel_avx2.obj | 777a32978269a858827afa7842ffc845e0b3c7d9c04d2b4a3ccb3fddc5672e81 | 259ea1ee8e5228ef8a84f6aa926a3f20f0091f7fb1fd44624e54b31699783e07 |
| ispctc/kernel_avx512skx.obj | 93e85d27fea4b169fa6e2b139e177c98a65c5346cb93cde385873ad7ab9ca478 | fa3088e393aeb1a0f4ce700666b1983105b0ffa34ce160d50b98cac67fda1483 |
| ispctc/kernel_ispc.h | a3629998be013e0ec1bb908eaf5ad204a205ae39b5204ff78bc7ce4d2208a19d | unchanged |

The combined compile unit (owner ruling O4, 2026-12-05; the `ispc-objs` Git tree
`5c98083dcfd2b6ede9221f66be93842b3279344f`) replaced those ten files with the five below, built from the standalone
fork's two sources with bc7e's macro scope and the include added. The object bytes changed. Every applicable pin, golden,
`level_identity` and `encode_versions` test passed unchanged on AVX2 and on AVX-512 (the explicit SSE2 rows of the
encoder suites ran inside both), and on a forced SSE2 route the 118 goldens passed. `encode_versions` ran on AVX2 and
AVX-512 only, and `identity.json` has no AVX-512 pins. The paired comparison covers the routes without pins: 105 engine
fixtures per path (94 identity outputs and 11 RDO outputs, full DDS and payload SHA-256) matched the cut and the
standalone fork on SSE2, AVX2 and AVX-512.

| File under `ispc-objs/combined/` | Bytes | SHA-256 |
| --- | ---: | --- |
| encoders.obj | 8,411 | 6dfd6ec117b61cd066d19305268a25e7bd67d073f093da60154ceca7ffb6ee4f |
| encoders_sse2.obj | 686,386 | 12766ded5fb6159aa681e2f922ec1098a7c480c0c123fdb27fe6f5519337e6d7 |
| encoders_avx2.obj | 576,734 | db2ccbc63197eaea9ef4890bcae0515ce4b13af5ef8cad1d35e24585be62b110 |
| encoders_avx512skx.obj | 335,755 | 1710ef305f6081a627817d4aea003e3d329c926de246bd1c9c8d4cbd160d94a0 |
| encoders_ispc.h | 7,214 | 0e93f1e09c5ee31b6c9e8fdd61157a3c7656b0fc99ade5485e5ec229f7662e16 |

bc7e-r1 ("BC7 patch history") rebuilt the same five files from the edited `bc7e/bc7e.ispc` (SHA-256
`821005db7035bff42d999cc05f7a289687011665726b71fde44ef37afbc3b22a` when they were built; provenance only, `SHA256SUMS`
holds the live value) in a disposable worktree, and a verify run in the candidate gave five MATCH. Every `level_identity`,
`bc7`, `bc6h`, `bc7_fixup`, `forced_first_use` and `target` test passed unchanged on SSE2 (the explicit rows), AVX2 and
AVX-512, as did the engine goldens and `encode_versions` on AVX2 and AVX-512 (`encode_versions` returns early on
AVX-512).

| File under `ispc-objs/combined/` | Bytes (bc7e-r1) | SHA-256 (bc7e-r1) |
| --- | ---: | --- |
| encoders.obj | 8,947 | 90317b42d2987f91cb982a994ab5101376a2c2440bcc55eccfaf2832aa46f800 |
| encoders_sse2.obj | 733,350 | c1c7ee1d5500709451af24e35b33d44efbc80776191439efefd907b70a7e74a2 |
| encoders_avx2.obj | 606,167 | ccacbd056207893f47998283939f5720ea10d637797dac68937b59d665288fc4 |
| encoders_avx512skx.obj | 374,078 | b649bb94c11d3fbbbf7cb777d21b066b1c03ae7f6516990060e2209a996851b2 |
| encoders_ispc.h | 7,421 | 698c768b75e3421e73956fa15a5f8d1ecc46507d16be95089440c8c9cdbae949 |

The BC6H Max refine's metric probe ("BC6H patch history", "Refine") rebuilt the same five files from the edited
`ispctc/kernel.ispc`, and a verify run gave five MATCH. It adds an export and changes no existing function: every
`bc6h`, `bc7`, `level_identity` and `target` test passed unchanged on SSE2 (the explicit rows), AVX2 and AVX-512, as did
the engine goldens and `encode_versions` on AVX2 and AVX-512 (`encode_versions` returns early on AVX-512).

| File under `ispc-objs/combined/` | Bytes (refine probe) | SHA-256 (refine probe) |
| --- | ---: | --- |
| encoders.obj | 9,465 | 106239a0f0eb51cd4fdd51afe465921a3c8bbc8e76ed370d21b9b2ac051e7346 |
| encoders_sse2.obj | 759,220 | 4e009d6cacff96f573a2f6a24f1d51b57f2482604649291d2ed98a229ce48b3a |
| encoders_avx2.obj | 632,679 | fcdb8511cb958f2a7d2c3e1e572909d8d47106b100c23a24686f3df62e0ffaa1 |
| encoders_avx512skx.obj | 399,361 | 5bef4face779d0c59745334605c651585ce99757165814902e1bc46d96c8a622 |
| encoders_ispc.h | 7,918 | c90f4c0a76cf6bc31d858968e956ed4592980322c98e14d098e160dda9dd4094 |

The refine's block model and export (`RefineBlocksBC6H_ispc`, "BC6H patch history", "Refine") rebuilt the same five
files the same way, with a verify run giving five MATCH and every test above passing unchanged on the same paths.

| File under `ispc-objs/combined/` | Bytes (refine export) | SHA-256 (refine export) |
| --- | ---: | --- |
| encoders.obj | 9,969 | a9d49b962c283b9067ef79b4259a85dc037dcf63e52b52a24d5618ed06536334 |
| encoders_sse2.obj | 858,015 | 48df2b94870c532dd1dd98c3874dfba2a6aa7204d65e17c63b3825fe97bf7b5a |
| encoders_avx2.obj | 709,309 | 56a0cb2b6df74bba135b375b213c957d2a8248520b48357f7c9564bd5cc73a0e |
| encoders_avx512skx.obj | 467,035 | 8b31e563545728eb49d0103f263886884771e1d28fd3c1b8e5e1c2a67259f4fe |
| encoders_ispc.h | 8,193 | 3462e8913697f2d5fb11bcd1d950f6d163fc3490fdfdb15fb2f2a94061e6fb3e |

The refine's MaxValue joint search ("BC6H patch history", "Refine") rebuilt the same five files the same way, with a
verify run giving five MATCH and every test above passing unchanged on the same paths; `encoders.obj` and the header
did not change.

| File under `ispc-objs/combined/` | Bytes (refine joint) | SHA-256 (refine joint) |
| --- | ---: | --- |
| encoders.obj | 9,969 | a9d49b962c283b9067ef79b4259a85dc037dcf63e52b52a24d5618ed06536334 |
| encoders_sse2.obj | 1,090,432 | 6118b47c0f1cbac50c5173e23af23a95a682144b664e311e1ed1da7c11a14786 |
| encoders_avx2.obj | 871,863 | 4b686f63acf6b9b0b358f2cd54cd4062357f5e2741abc89efa117e7fb174c508 |
| encoders_avx512skx.obj | 605,672 | 8b882c442e391b75cb14e77ca84565162f35dd14f2e0908ff99d4761dd86980a |
| encoders_ispc.h | 8,193 | 3462e8913697f2d5fb11bcd1d950f6d163fc3490fdfdb15fb2f2a94061e6fb3e |

The refine's double pre-select in the value re-index ("BC6H patch history", "Refine") rebuilt the same five files the
same way, with a verify run giving five MATCH and every test above passing unchanged on the same paths; `encoders.obj`
and the header did not change.

| File under `ispc-objs/combined/` | Bytes (refine pre-select) | SHA-256 (refine pre-select) |
| --- | ---: | --- |
| encoders.obj | 9,969 | a9d49b962c283b9067ef79b4259a85dc037dcf63e52b52a24d5618ed06536334 |
| encoders_sse2.obj | 1,139,876 | 50821318769e5ad7bacd00d31c3fa20cf60c0ae830e489eeb6c7d6e2cc470007 |
| encoders_avx2.obj | 912,324 | c9ce2fef0d6db75f9ae9755e69078e319165157fd2d6e5face93f35861a364e5 |
| encoders_avx512skx.obj | 630,202 | a5c0144f93bc9fd0d721470b2ff9d129f3019f2c405b5d26d91f75deb078f448 |
| encoders_ispc.h | 8,193 | 3462e8913697f2d5fb11bcd1d950f6d163fc3490fdfdb15fb2f2a94061e6fb3e |

The refine's MaxPeak neighbour and joint search ("BC6H patch history", "Refine") rebuilt the same five files the same
way, with a verify run giving five MATCH and every test above passing unchanged on the same paths; `encoders.obj` and
the header did not change.

| File under `ispc-objs/combined/` | Bytes (refine peak) | SHA-256 (refine peak) |
| --- | ---: | --- |
| encoders.obj | 9,969 | a9d49b962c283b9067ef79b4259a85dc037dcf63e52b52a24d5618ed06536334 |
| encoders_sse2.obj | 1,370,005 | a2172a1145bd3b1f9d3473f8bba35788925895bc60c046b8eb70a64343012d27 |
| encoders_avx2.obj | 1,074,497 | 37168389197cef1bbe56b926de07185e3bad6afa7c4fabcd7b7778bbf8f48efa |
| encoders_avx512skx.obj | 777,550 | 0bda5df9378eccd3aca306644b8342c441bfab8671bf3c38d1329f964a52746f |
| encoders_ispc.h | 8,193 | 3462e8913697f2d5fb11bcd1d950f6d163fc3490fdfdb15fb2f2a94061e6fb3e |

The refine's re-pick ("BC6H patch history", "Refine") rebuilt the same five files the same way, with a verify run giving
five MATCH and every test above passing unchanged on the same paths; `encoders.obj` and the header did not change.

| File under `ispc-objs/combined/` | Bytes (refine re-pick) | SHA-256 (refine re-pick) |
| --- | ---: | --- |
| encoders.obj | 9,969 | a9d49b962c283b9067ef79b4259a85dc037dcf63e52b52a24d5618ed06536334 |
| encoders_sse2.obj | 2,426,769 | 5b2b5868c23967fe9acfe48f538d096570f5b1a2c7e5dceb2b4fd958ec67d4af |
| encoders_avx2.obj | 1,933,990 | c825d07b0108373ff8e93ac127f9aa01b6a4bd5f62660e6f08c9bbc5583f54cf |
| encoders_avx512skx.obj | 1,529,307 | 340eb94e2257331159136fee1e26f9ef794fe0bf9d22a0af86c238eedc9a8f10 |
| encoders_ispc.h | 8,193 | 3462e8913697f2d5fb11bcd1d950f6d163fc3490fdfdb15fb2f2a94061e6fb3e |

The finite sentinels (sdc patch 0007, S4 guard, Note NR7: `block_segment_core`'s extents and `bc6h_enc_2p_list`'s
`best_err` start at +/-1e30f instead of `1e99`, which ISPC folds to infinity in a float) rebuilt the same five files
with ISPC 1.32.0 the same way; `encoders.obj` and the header did not change.

| File under `ispc-objs/combined/` | Bytes (finite sentinels) | SHA-256 (finite sentinels) |
| --- | ---: | --- |
| encoders.obj | 9,969 | a9d49b962c283b9067ef79b4259a85dc037dcf63e52b52a24d5618ed06536334 |
| encoders_sse2.obj | 2,426,769 | a50bc4998f5c3bdb27bad4321daad961421e7a5b0b368dc0812cf998ed4c3866 |
| encoders_avx2.obj | 1,933,990 | 704f67035d7f6020b40eb605f7fa19616d8b77faba051b3e345ab4de9a713458 |
| encoders_avx512skx.obj | 1,529,307 | e880b3c19250b53fcfeb119ca04496b758e686dcf62dcc69783702fdceb8c3e9 |
| encoders_ispc.h | 8,193 | 3462e8913697f2d5fb11bcd1d950f6d163fc3490fdfdb15fb2f2a94061e6fb3e |

bc7e-r2 ("BC7 patch history") rebuilt the same five files with ISPC 1.32.0 the same way, with a verify run giving five
MATCH; `encoders.obj` did not change. Every `encoders-sys` pin passed unchanged on SSE2 (the explicit rows) and AVX2, and
`level_identity`, `bc6h`, `bc6h_refine`, `bc7` and `target` on AVX-512 too; the engine goldens, `encode_versions`, `rdo`
and `cs_max` passed on AVX2.

| File under `ispc-objs/combined/` | Bytes (bc7e-r2) | SHA-256 (bc7e-r2) |
| --- | ---: | --- |
| encoders.obj | 9,969 | a9d49b962c283b9067ef79b4259a85dc037dcf63e52b52a24d5618ed06536334 |
| encoders_sse2.obj | 2,433,610 | 50a4fc5bbd748b0925a8008d20169080b89136b750010821c7684d4fa37e1b47 |
| encoders_avx2.obj | 1,939,141 | ac5705397a0ec9d247ca26ca5f67fe157b97bd2b302969f807a686c0c1b73dc0 |
| encoders_avx512skx.obj | 1,532,397 | 5c22661a6295d5b848ca02a90b78d174241b57f00ca7c4c2d56f2c13fbce8110 |
| encoders_ispc.h | 8,203 | dfc36dd01acdd3709e5eb28b8c1b4c04b1e2266a41fa2f91628006545a2e99f8 |

The value route's polish pool ("BC6H patch history", "Polish pool") rebuilt the same five files with ISPC 1.32.0 the same
way, with a verify run giving five MATCH; `encoders.obj` did not change. No function outside the refine changed an
instruction. Every `encoders-sys` pin passed unchanged on SSE2 (the explicit rows) and AVX2, and `level_identity`,
`bc6h`, `bc6h_refine`, `bc7` and `target` on AVX-512 too; the engine goldens, `encode_versions`, `rdo` and `cs_max`
passed on AVX2.

| File under `ispc-objs/combined/` | Bytes (polish pool) | SHA-256 (polish pool) |
| --- | ---: | --- |
| encoders.obj | 9,969 | a9d49b962c283b9067ef79b4259a85dc037dcf63e52b52a24d5618ed06536334 |
| encoders_sse2.obj | 2,197,235 | 82a4b53bfb035f8d7246aa6a37ca191a0cd0177511a057d804d946984af9bf22 |
| encoders_avx2.obj | 1,744,687 | 24f110cb8abbd8e05ab732fa662512845f452e1a1d5af21678cc63fadf3ef40d |
| encoders_avx512skx.obj | 971,597 | b7bcf47e7b07630417594c19076ca650b71f9898cd4dc01ab350a65091d65e1c |
| encoders_ispc.h | 8,223 | 5019aaf66bb0e541a200427d7de3380485a8eaddad52fe9368855f62cec6a801 |

The peak route's polish pool rebuilt the same five files the same way (five MATCH; `encoders.obj` and the header did not
change, and no function outside the refine changed an instruction). The pins and `bc6h_refine` passed as for the value
route's pool.

| File under `ispc-objs/combined/` | Bytes (peak pool) | SHA-256 (peak pool) |
| --- | ---: | --- |
| encoders.obj | 9,969 | a9d49b962c283b9067ef79b4259a85dc037dcf63e52b52a24d5618ed06536334 |
| encoders_sse2.obj | 2,071,710 | 0076ef86e41b32cc2a23630cbebf09387b5167452ed9785f0de72989b3af8de7 |
| encoders_avx2.obj | 1,635,962 | 384c0fa2313981e366e1fb49f60f5afeb89357aa3c760c3b1ecf3675519bd803 |
| encoders_avx512skx.obj | 949,186 | 2fa8432fda5c4af6daa40b16c25c286f14c6e58119269b6495b38d76f1e5d1c4 |
| encoders_ispc.h | 8,223 | 5019aaf66bb0e541a200427d7de3380485a8eaddad52fe9368855f62cec6a801 |

The final sweeps' pool rebuilt the same five files the same way (five MATCH; `encoders.obj` and the header did not
change, and no function outside the refine changed an instruction).

| File under `ispc-objs/combined/` | Bytes (final sweeps) | SHA-256 (final sweeps) |
| --- | ---: | --- |
| encoders.obj | 9,969 | a9d49b962c283b9067ef79b4259a85dc037dcf63e52b52a24d5618ed06536334 |
| encoders_sse2.obj | 1,718,019 | 97464d1dd4a8915e597615f765b03ff5d45731ba317a16a2cea9a9b6f07988c1 |
| encoders_avx2.obj | 1,395,828 | 8c2cb5932a26ac0d410c4536052dba4c2327145a7eb4375415733c106cc9b922 |
| encoders_avx512skx.obj | 844,591 | 608e0bb2476f352dfa041ee040d58bcc3a7cd9246548bcfd7e2008d03d0c2109 |
| encoders_ispc.h | 8,223 | 5019aaf66bb0e541a200427d7de3380485a8eaddad52fe9368855f62cec6a801 |

Removing the BC7 levels Veryfast, Fast and Slow (3.6, Note PD1) deleted their three `bc7e_compress_block_params_init_*` exports, so the five files changed (`encoders.obj` and the header too). Verify gave five MATCH; every pin of the remaining levels (`level_identity`, `bc7`, `bc6h`, `bc7_fixup`) passed unchanged on SSE2, AVX2 and AVX-512, as did the engine goldens and `encode_versions`, and the assembly audit of the BC6H refine scope read 0 in every class. The BC6H level removal (Note PD2) changed no object. The levels that exist: BC7 Ultrafast (0), Basic (3), Veryslow (5), Slowest (6) and Max (7); BC6H Veryfast (0), Basic (2), Veryslow (4), VeryslowPeak (5), VeryslowValue (6) and MaxValue (7). The numbers of the removed levels stay unused.

| File under `ispc-objs/combined/` | Bytes (levels removed) | SHA-256 (levels removed) |
| --- | ---: | --- |
| encoders.obj | 8,321 | 668b4695abb9464782bc9cad26ec3f90a15d3c5cb57a7f675f30d9263cef7bbf |
| encoders_sse2.obj | 1,715,598 | b41c0c77bebd8cf515c02e0095364b15f5f12ac82e9c4c3aefc951065b9ef6d6 |
| encoders_avx2.obj | 1,393,499 | 28944b887e140d3c00063ea1831791da32d521ccb2a71dbdf03421e2af0b4d16 |
| encoders_avx512skx.obj | 842,346 | a82e219ad243aa7d211c715b88e770921d5851fed6c35b91adc4bbe869337c27 |
| encoders_ispc.h | 7,886 | 0c70bb04b559af28d354981ca9bd30528869a8872bb1a673056e41acd84cb072 |

bc7e-r2's mode 7 estimate ("BC7 patch history": `color_cell_compression_est_mode7_signed`, read under the same flag) rebuilt the same five files with ISPC 1.32.0 the same way, with a verify run giving five MATCH; `encoders.obj` and `encoders_ispc.h` did not change. Every `encoders-sys` pin passed unchanged on SSE2, AVX2 and AVX-512 (AMD), as did the engine goldens, `encode_versions`, `rdo` and `cs_max`. With the flag on, the 60 opaque tuning images of the 3.6 trial write the same mip 0 payloads as the objects before (SSE2, AVX2 and AVX-512, AMD), and on the Intel VM (i9-13900K, Wine, AVX2) all 60 equal the frozen payloads of the 3.6 trial; the mode 7 witness tests of `tests/bc7.rs` pass there too. On the 154 planned images of the 3.6 alpha trial (`rmaos_spec`, `m_height`, `dataa_real`, both halves, 9,404,416 blocks) the objects write the trial build's bytes with the flag on and with it off on every block, on the same three paths.

| File under `ispc-objs/combined/` | Bytes (mode 7 signed) | SHA-256 (mode 7 signed) |
| --- | ---: | --- |
| encoders.obj | 8,321 | 668b4695abb9464782bc9cad26ec3f90a15d3c5cb57a7f675f30d9263cef7bbf |
| encoders_sse2.obj | 1,723,597 | a740a7b6c887a85c166f201d9535f7e538bcad5ba5c24e24a893b7d86c2a9043 |
| encoders_avx2.obj | 1,400,646 | 0636129ba8222a9a5e8cbc093b43d8b940a9eb7a12328bae722143409d0eb3fc |
| encoders_avx512skx.obj | 845,634 | 99b322bcf4d8816901fd8ed35a50fc4e17466d20e5ab97ca719547f421b96d1e |
| encoders_ispc.h | 7,886 | 0c70bb04b559af28d354981ca9bd30528869a8872bb1a673056e41acd84cb072 |

Builds before the cut: the bc7e objects were rebuilt on Windows on 2026-10-18 (patch 0002), for each kernel change of
patch 0005 (2026-11-23 to 2026-11-25) and for ISPC 1.32.0 on 2026-11-26; the fifth target was added on 2026-11-13 and
SSE4 and AVX were dropped on 2026-11-14. The Intel objects were rebuilt on Windows on 2026-10-31 (patch 0001), trimmed
to BC6H on 2026-11-14 (patch 0003) and rebuilt for patches 0004, 0006, 0007, 0008 and 0009 (2026-11-22 to 2026-12-03,
the last for 0009's L7-only revision) and for ISPC 1.32.0 on 2026-11-26.

Provenance of the first objects: the bc7e objects are byte-identical to the ones the bench measured
(`<bench>/build/bc7enc_rdo`). The ISPC TC objects were rebuilt from `ispctc/kernel.ispc`
because the bench's copies embed the bench's absolute source path; same source and flags,
but the files differ from the bench's.

## Retired patch files

Each patch is readable at the cut through its link; "Base" is the commit whose kernel the patch was made against.

| Patch file at the cut | Change | Base | Blob | Raw SHA-256 |
| --- | --- | --- | --- | --- |
| [`bc7e/patches/0001-exact-opaque-alpha.patch`](https://github.com/Alistra-za/Tessalith/blob/13260c12353224a5efdcf635975a06dc033b0ed6/crates/encoders-sys/vendor/bc7e/patches/0001-exact-opaque-alpha.patch) | BC7 0001: exact opaque mode-6 alpha through the reused ABI field. | `855e44cb23f6a87f84035d7bf0ab1e55372d76a9` | `02d046c8b6bc8298e2a6b694a518078e176ce232` | `a15f9db48ec502a0fefb0d93a40b7e9e704f099fc2a0e94fb1d136c57b3809d4` |
| [`bc7e/patches/0002-sdc-max-level.patch`](https://github.com/Alistra-za/Tessalith/blob/13260c12353224a5efdcf635975a06dc033b0ed6/crates/encoders-sys/vendor/bc7e/patches/0002-sdc-max-level.patch) | BC7 0002: the Max level, greedy endpoint search and refined partition ranking. | `838e2c9805a45145c9fced1dea595a6d81ea65ae` | `304edb37624d369b4fd18963f39b524d8c237e45` | `6b98369aaaf2b1ae334dfe4b0c21504143e4c31a0d7c5d679ff7fa1c92a16f54` |
| [`bc7e/patches/0005-bc7e-fixes.patch`](https://github.com/Alistra-za/Tessalith/blob/13260c12353224a5efdcf635975a06dc033b0ed6/crates/encoders-sys/vendor/bc7e/patches/0005-bc7e-fixes.patch) | BC7 0005: scoring, constants, weighted selection, rotated and solid cases, linear scaling and equivalent shortcuts (Note LR). | `c10c569311c666fcce53b65f40346bbc3b423aae` | `0e92f31d7fe5ebe390757df572c29fa53e9c63d6` | `09482c99b3e37e7f06b6565f7932bf21042a68fdf0ce135db07e8bab09b0740d` |
| [`ispctc/patches/0001-bc6h-peak-mode.patch`](https://github.com/Alistra-za/Tessalith/blob/13260c12353224a5efdcf635975a06dc033b0ed6/crates/encoders-sys/vendor/ispctc/patches/0001-bc6h-peak-mode.patch) | BC6H 0001: highlight qualification, peak-preserving ranking and lifted-channel retry (Notes FE, FF). | `239c6913f8a70a3fb4f01edc70ad9409caaf85e5` | `a5b55606d114602c1a4b533f1a7abe1500dc44f7` | `724efef22e81c7165692f521470bc5cb4e2325f4d495883aab390ee9c084085d` |
| [`ispctc/patches/0003-bc6h-only.patch`](https://github.com/Alistra-za/Tessalith/blob/13260c12353224a5efdcf635975a06dc033b0ed6/crates/encoders-sys/vendor/ispctc/patches/0003-bc6h-only.patch) | BC6H 0003: `SDC_BC6H_ONLY` guards around the other kernels and host wrappers. | `8bc0cc474da4e21d7d93b9dbd7ff02059708b2be` | `f583a4cacf82fbb63127155717d5d43e233a0c8e` | `74f88e7d08c214a96f53062d5758ff5fdd0c647170df00ff9f1d10c5a77af91b` |
| [`ispctc/patches/0004-bc6h-kernel-fixes.patch`](https://github.com/Alistra-za/Tessalith/blob/13260c12353224a5efdcf635975a06dc033b0ed6/crates/encoders-sys/vendor/ispctc/patches/0004-bc6h-kernel-fixes.patch) | BC6H 0004: bounds, partitions, float span and error, best one-region candidate and nearest endpoint code (Note LO). | `fca6cb41a6703aaad61461700e083670cbcc3bd6` | `16f624bf89feb6f0af68d25a5d4f17f11db08b0a` | `933d6daffbc165522a091eea7b9654a8e3c2af31e1c88baa45ee70a08eee7398` |
| [`ispctc/patches/0006-bc6h-speed.patch`](https://github.com/Alistra-za/Tessalith/blob/13260c12353224a5efdcf635975a06dc033b0ed6/crates/encoders-sys/vendor/ispctc/patches/0006-bc6h-speed.patch) | BC6H 0006: byte-preserving speed phase (Note LT3-LT11). | `6a5d39c4acf71a75f5a33bd63aff62237c2c618d` | `ae2036c563b4a39176013d4b5dd16a209e39c3fd` | `460b38036c183ea33bf88b98697e25ffccbd3bcb9523295a3e7db6d8ce228211` |
| [`ispctc/patches/0007-bc6h-quality.patch`](https://github.com/Alistra-za/Tessalith/blob/13260c12353224a5efdcf635975a06dc033b0ed6/crates/encoders-sys/vendor/ispctc/patches/0007-bc6h-quality.patch) | BC6H 0007: PCA re-seed, half-code centre and the other accepted quality items (Note LT12 on). | `f60ec92c69307d580bcfa3fdf03e893729cc7358` | `b4b8bfb3a941fdf688ecb986f97697b1b5ff3b99` | `4be8677b5ef4c6ea0f39d0375763eae9d39581a0604f82aeb339c2c887593ff0` |
| [`ispctc/patches/0008-bc6h-value-metric.patch`](https://github.com/Alistra-za/Tessalith/blob/13260c12353224a5efdcf635975a06dc033b0ed6/crates/encoders-sys/vendor/ispctc/patches/0008-bc6h-value-metric.patch) | BC6H 0008: value-domain search for sRGB-domain inputs bounded by 1.0 (Note NC). | `8b9c497404605ed22017c2847b4ec8ede48d090b` | `d91c79edf7720b285328e127a862daf79ae22407` | `657ce6643137ac4a07c42e9c375fad96c96039c7a297e37e52c85b567b71b303` |
| [`ispctc/patches/0009-bc6h-max.patch`](https://github.com/Alistra-za/Tessalith/blob/13260c12353224a5efdcf635975a06dc033b0ed6/crates/encoders-sys/vendor/ispctc/patches/0009-bc6h-max.patch) | BC6H 0009: the MaxValue L7 NEIGH endpoint search (its L7-only revision). | `d9d2a07040ff9b41ccf23ee30d962f003493fb7a` | `116914936a7c41bf5fa939a70edd96cc59fd9970` | `0d0558fd79cf4f48511551e38e32ea3a9376a5945d7ad56a29d4bda6c1975fc3` |

The history sections below are kept as written while the series was live: their present tense ("is produced with",
"applies on top of") describes the patch files at the cut. The rgbcx patches were edits in place, not patch files;
their history is the last section.

## BC7 patch history

Until 2026-12-05 lines 1-9 of `bc7e/bc7e.ispc` held these notes (verbatim); the fork notice holds those lines now:

```text
// MODIFIED by the sdc project (patch 0001-exact-opaque-alpha, 2026-10-09), per Apache-2.0 section 4(b).
// bc7e_compress_block_params::m_exact_opaque_alpha (formerly m_unused0) makes mode-6 encodes of opaque
// blocks use p-bits = 1, so alpha decodes to exactly 255. With the flag false the output is bit-identical
// to bc7enc_rdo b943862.
// MODIFIED by the sdc project (patch 0002-sdc-max-level, 2026-10-18), per Apache-2.0 section 4(b): adds the trailing
// fields bc7e_compress_block_params::m_endpoint_search (a greedy +-1 search over the quantised endpoints after the
// least-squares and uber stages) and m_refine_partitions (full refinement while ranking partitions), plus the level
// bc7e_compress_block_params_init_sdc_max that turns them on. With both flags false every level is bit-identical to
// the patch-0001 source.
```

Patch 0001 "exact opaque alpha" ([`bc7e/patches/0001-exact-opaque-alpha.patch`](https://github.com/Alistra-za/Tessalith/blob/13260c12353224a5efdcf635975a06dc033b0ed6/crates/encoders-sys/vendor/bc7e/patches/0001-exact-opaque-alpha.patch)) changes bc7e. `bc7e/bc7e.ispc` is the pristine `bc7enc_rdo/bc7e.ispc` with that patch applied:
it renames the unused `bc7e_compress_block_params::m_unused0` to `m_exact_opaque_alpha` (same struct
layout) and, when that flag is set, restricts the mode-6 encodes of opaque blocks to p-bits = 1 so bc7e
optimises RGB under the constraint and alpha decodes to exactly 255. With the flag false the output was
bit-identical to upstream until patch 0005 (the `exact-opaque-native` gate of the bench tool, which lives on branch `bench`). The patch file is produced with
`git diff --no-index --text crates/encoders-sys/vendor/bc7enc_rdo/bc7e.ispc crates/encoders-sys/vendor/bc7e/bc7e.ispc`.
Since patch 0001 the bc7e objects are built from the patched source and no longer match the bench's.

Patch 0002 "sdc_max level" ([`bc7e/patches/0002-sdc-max-level.patch`](https://github.com/Alistra-za/Tessalith/blob/13260c12353224a5efdcf635975a06dc033b0ed6/crates/encoders-sys/vendor/bc7e/patches/0002-sdc-max-level.patch), 2026-10-18) applies on top of patch 0001. It adds
four trailing `bool` fields to `bc7e_compress_block_params` (`m_endpoint_search`, `m_refine_partitions`, two unused), so
the struct grows and the generated header changes; `bc7e_compress_block_params_init` clears them. `m_endpoint_search` runs
a greedy +-1 search over the quantised endpoints (one channel of one endpoint at a time, selectors re-assigned) at the end
of `color_cell_compression`; `m_refine_partitions` makes the mode 1/3/7 partition ranking refine every candidate instead of
only the winner once more than two are tried. The new export `bc7e_compress_block_params_init_sdc_max` is veryslow plus
4 partitions tried, uber 4, 2 least-squares passes and both flags; sdc maps `encoder.effort = "max"` to it. With both flags
false every existing level was bit-identical to the patch-0001 source until patch 0005: `encoders-sys`
`tests/level_identity.rs` pinned the output of every shipped level for both perceptual and both exact-opaque settings,
and passed against Linux objects built from the patched source. The patch file is `git diff --no-index --text <patch-0001 bc7e.ispc> crates/encoders-sys/vendor/bc7e/bc7e.ispc`.
Measurements: docs/research/bc7e-tuning.md.

**Objects.** The vendored `ispc-objs/bc7e/*.obj` and `bc7e_ispc.h` were rebuilt from the patch-0002 source on Windows
(2026-10-18) and again from the patch-0005 source at each of its kernel changes (2026-11-23 to 2026-11-25) with `tools/regen-ispc.ps1 -Update -Bc7eOnly` and `tools/hash-vendor.ps1`; a second `regen-ispc.ps1` run
matches every file it writes (10/10 since SSE4 and AVX were dropped). `build.rs` requires both `m_exact_opaque_alpha` (patch 0001) and `m_endpoint_search` in the header and stops the
build without either (Note FM), so `effort = "max"` and `alpha.exact_opaque` always work. Levels 0 to 6 encoded byte-identically to the patch-0001 objects on each of the four ISPC
targets of the time until patch 0005 (`tests/level_identity.rs`, which pins every level per target because ISPC's sse2 path (and the sse4 and avx paths of the time),
its avx2 path and its avx512skx path encode differently; engine goldens 95/95). The fifth target's row was recorded
when it was added and re-recorded with every row from the patch 0005 objects; a test build reads it only with the AVX2
cap lifted (`SDC_TEST_AVX512=1`).

bc7e patch 0005 "bc7e fixes" ([`bc7e/patches/0005-bc7e-fixes.patch`](https://github.com/Alistra-za/Tessalith/blob/13260c12353224a5efdcf635975a06dc033b0ed6/crates/encoders-sys/vendor/bc7e/patches/0005-bc7e-fixes.patch), 2026-11-23) applies on top of 0001 and 0002. The patch
file is produced with `git diff --output=<patch file> <base> -- crates/encoders-sys/vendor/bc7e/bc7e.ispc`, where `<base>`
is the commit the fixes branch was cut from, and the objects are built with ISPC 1.32.0 as above. One sentence per
change follows. S1: `handle_alpha_block_mode4` writes the end state of an alpha slot that is 255 on every texel (the
state its passes reach) without running them; BC7 bytes unchanged: every `level_identity` hash, `identity.json` and every
measured image's hash on three paths equal; `tests/level_identity.rs` `s1_fixture_is_pinned` pins it on blocks that reach
it. Q2t: `fixDegenerateEndpoints` spreads a channel only when its float endpoints differ by more than the new trailing
params field `m_flat_tolerance` (0.5/255 at every level, set per call through the shim's tuning slot 14), not by any
amount, so the refit's float noise no longer spreads a constant channel (an opaque block's rotated alpha slot decoded
239); proof test `tests/bc7.rs` `opaque_noise_never_double_nudges_the_rotated_slot`; changes bytes. Q1 and Q4: mode 7's
one-colour candidate (`pack_mode7_to_one_color`) is scored on its endpoints expanded to 8 bits as the decoder reads them,
not on the 6-bit codes (Q1), and its table resets its best endpoints per p-bit pair (Q4), so mode 7 no longer loses a
solid subset of an alpha block to a worse fit on a wrong score; proof tests `tests/bc7.rs` `mode7_takes_its_solid_subset`
(Q1) and `mode7_table_keeps_each_p_bit_pairs_own_best` (Q4); changes bytes (alpha blocks only: opaque blocks never try
mode 7, and ultrafast turns it off). XC: exact constants, the trailing params field `m_exact_mask` (R, G and B bits, and
A's under XC (A) below; 0 at every level's init and 8 in the shim's exact-opaque tables, set per call through the shim's
tuning slot 15): when a subset's masked channel is 0 on every texel, or 255 on every texel, a solution that does not
decode it exactly pays a penalty above any real error and a one-colour candidate takes the p-bit choice whose entries
lose the least, except that with exact opaque on mode 6's one-colour choice stays in its forced p-bits (alpha 255 wins);
proof test `tests/bc7.rs` `exact_constants_keep_a_flat_channel`; changes bytes only with the mask set (mask 0, every
level's init with exact opaque off, writes the bytes it wrote before). The two fields change the generated header (Note
LR). Q3 (all sixteen indices): with linear weights that are not all equal, `evaluate_solution` scores every palette
entry of a mode-6 alpha block with the weighted error, where it projected each texel in the unweighted metric and scored
the two indices around the projection; equal weights run the unchanged code; proof test `tests/bc7.rs`
`mode6_alpha_selectors_follow_the_weights`; changes bytes only for linear weights that are not all equal (a user's
`encoder.bc7_weights = "alphaN"`). DG: four float divisions are guarded: `evaluate_solution`'s linear projection factor,
opaque and alpha, whose denominator is 0 whenever the trial's decoded endpoints coincide (a flat subset, and some
subsets of low spread), and the two estimators' `scale`, whose denominator is 0 on a flat subset; the numerator is then
0 too, so the guard gives the index the clamp gave; unit check `tests/bc7.rs` `flat_subsets_decode_sane`; no byte
change. XC priority: when guarded channels cannot all be kept, a solution keeps the higher one, G before B before R,
across every subset (penalties of 2^58, 2^56 and 2^54 per lost channel and subset, added to the solution's real error,
so the closest solution wins within a tier: solutions that lose each channel in the same number of subsets), and a
one-colour candidate charges only the channels its subset's source holds at 0 or 255, not a mean that rounds there;
proof tests `tests/bc7.rs` `guarded_channels_conflict_by_priority`, `a_lost_channel_keeps_the_closest_solution`,
`a1_witnesses_pick_the_closest_loser` and `one_colour_packers_key_on_source_constants`; changes bytes only with the mask
set. XC (A): exact opaque is the mask's bit 3 (the shim's exact-opaque tables set it, and tuning slot 15 adds R, G and B
without clearing it), so `m_exact_opaque_alpha` is read nowhere and the generated header does not change; opaque blocks
keep the forced mode-6 p-bits (alpha 255, their bytes unchanged); in alpha blocks a subset whose alpha is 0 or 255 on
every texel keeps it exactly where the kernel finds such a solution, above G, B and R (penalty 2^60), and a rotated mode
4/5 trial charges source alpha at A's tier in the colour slot that holds it; proof test `tests/bc7.rs`
`channel_guard_a_keeps_flat_alpha`; changes bytes with exact opaque on, in alpha blocks; with A off, an RGB guard no
longer flags source alpha in a rotated mode 4/5 slot (the slot's bit was the RGB channel's before), which can change
only blocks whose alpha is 0 throughout. WP: with linear weights that are not all equal (perceptual off), the mode 6 and
mode 7 one-colour packers choose their p-bit pair by the weighted sum of the table entries' errors, where they chose it
by the unweighted sum and weighed only the chosen pair (with alpha at 64 times the colour, mode 7's packer picked for a
solid subset at (0, 0, 0, 1) the pair that decodes (0, 0, 0, 0), weighted error 64 per texel, where the pair that
decodes (1, 1, 1, 1) costs 3; the test's witness 37, solid (0, 1, 0, 1), decoded (0, 0, 0, 0) at weighted error 65
against a best pair's 2); equal weights and perceptual run the unchanged sum, and the mode 0 and mode 1 one-colour
packers keep the unweighted choice, which ranks as the weighted one only while the R, G and B weights are equal (every
shipped tuning); proof test `tests/bc7.rs` `one_colour_p_bits_follow_the_weights` (mode 7: no block was found where mode
6's change shows); changes bytes only for linear weights that are not all equal (a user's `encoder.bc7_weights =
"alphaN"`), where a mode 6 or 7 candidate packs a solid subset or a subset's mean colour as one colour. KS: a mode-4
scalar that is one value v across the block started the scalar search at la = ha = min((v + 2) >> 2, 63), which the
refit cannot move (every selector 0), so where no uber grid runs (ultrafast, veryfast and fast) a constant alpha of 252
decoded 255; mode 4 now also scores the closest 6-bit code pair and selector for v from two 256-entry tables (2-bit and
3-bit indices, built once at init), kept only under a strict `<`, so 0 keeps its start (exact) and 255 keeps S1's
shortcut (the pair is exact for every v at 3 bits and for all but 2, 6, 10, 249 and 253 at 2 bits, which it decodes 1
off); proof tests `tests/bc7.rs` `a_constant_alpha_decodes_exactly` and `every_constant_alpha_value_decodes_exactly`;
changes bytes of blocks whose mode-4 scalar is one value other than 0 and 255 (a constant alpha, or a constant colour
channel in a rotated trial), at every level, linear and perceptual: at uber 1 and above the grid then searches around
the new pair. M5: mode 5 was at neither one-colour site and the one-colour test compared alpha even where the colour
part does not score it, so a flat colour beside a varying scalar could decode a flat channel 1 off where its value is no
7-bit end's decode (an alpha block's flat R, G and B at mode 5, rotation 0); mode 5 now packs a one-colour part from
`g_bc7_mode_5_optimal_endpoints` (7-bit ends at the 2-bit optimal index, exact for every value, no p-bits) at the solid
start and as the mean-colour candidate, scored like the other packers (its weighted error plus, with a guard mask, the
penalty of the flagged constants it loses), and the one-colour test compares alpha only where it is scored, so mode 4's
one-colour shortcut is live for such blocks too; proof test `tests/bc7.rs`
`a_flat_colour_beside_a_varying_scalar_stays_exact` (the packer at the mean-colour site; the alpha-agnostic test has no
witness, since with it reverted alone the test still passes, and is held by the byte match to the measured reference
arm); changes bytes of blocks with a flat colour part beside a varying scalar: alpha blocks at every level, linear and
perceptual (mode 4's shortcut at every level, mode 5 at every level but veryfast and fast, which run no mode 5 for alpha
blocks), and opaque blocks whose rotated mode 5 holds two flat channels (linear, basic and above), and of any mode 5
colour part whose mean colour beats its fit. SF: `handle_alpha_block_mode4` and `handle_alpha_block_mode5` (alpha and
opaque calls) run the scalar search before the colour compress and skip the colour work when every active lane's scalar
error alone is already at or above the best so far, which the callers pass in; a trial scores colour plus scalar plus
any guard penalty, never below the scalar alone, so the callers' strict `<` could not have taken a skipped trial, and
the scalar search is integer and reads nothing of the colour result; BC7 bytes unchanged: every `level_identity` hash on
SSE2, AVX2 and AVX-512, `identity.json`, and every measured image's hash on AVX2 and AVX-512 equal; no test holds the
skip on its own. Made unsafe (taken when the scalar error exceeds half the best): at mode 4's site alone it moves every
linear `tests/level_identity.rs` row from veryfast to max on three paths; at mode 5's site alone, returning the larger
of the scalar error and the best so that no half-written result is taken, no pin or `tests/bc7.rs` test fails, so the
pins do not hold mode 5's skip; at both sites, with mode 5 returning the scalar error alone, `tests/bc7.rs` fails four
tests and `tests/level_identity.rs` crashes (the return contract broken: the caller can then accept a trial whose colour
part was never written). L16: a linear (non-perceptual) call ranks errors as the same call with every weight x16 would:
the uber threshold is compared at 1/16 and the two partition estimators (`color_cell_compression_est` and `_est_mode7`)
cast 16 times their float error, which writes exactly the bytes of the weights x16 (scaling integer weights by 16
commutes with every float step, so those two sites are the only ones where x16 changes bytes; the measured
decomposition); the weights passed and perceptual calls are unchanged, so callers pass x1-form weights (`[1, 1, 1, N]`
for Alpha xN) and weights x16 would rank at x256; proof test `tests/level_identity.rs`
`linear_calls_write_the_x16_bytes` (the plain call and `[1, 1, 1, N]` write the bytes recorded from the x16 calls before
L16); changes bytes of linear outputs from veryfast up (ultrafast runs neither site). The other changes alter BC7 bytes
(the pins in `tests/level_identity.rs`, `identity.json` and the measured images). The engine's BC7-only tag `bc7e_fixes`
was this patch's name with the patch file's SHA-256, its `index` line included, until bc7e-r1 ("Frozen identities"). Dropped findings, with no kernel line, notice line or marker: Q5 (rotated opaque modes 4 and 5 pay for the
alpha the engine rewrites; under 0.005 dB everywhere in the spike, dropped by the owner); Q6 (opaque mode 6's average
candidate is charged alpha; 314 of 23.6 million blocks, dropped by the owner); PA (perceptual one-colour packers sum each
texel's error as a float; dropped by the third measurement's keep rule under one reading of its rule (2): no decode
change at the witness's setting, perceptual basic, while at veryslow 55 synthetic blocks decoded closer and 8 farther;
owner ruling BC7-O29 (g)). The audits' other items are left for a later plan (docs/research/bc7e-tuning.md, "Kernel
fixes").

bc7e-r1 "per-block weights" (2026-12-05, release 3.4.0, the A1 normal-map plan) is an edit of `bc7e/bc7e.ispc` in place,
marked `bc7e-r1`, after the fork. It adds the export `bc7e_compress_blocks_weighted(num_blocks, pBlocks, pPixelsRGBA,
pComp_params, pBlockWeights)`: `pBlockWeights` holds four linear weights per block (R, G, B and A, in block order), which
replace `pComp_params->m_weights` for that block, so one call encodes blocks whose weights differ, where each weight
tuple needed its own call before. It is linear only; the shim's `sdc_bc7e_compress_weighted` sends perceptual off.
Path: the single path. `color_cell_compressor_params::m_weights` is per lane (`varying`), and both exports share one
body: `bc7e_compress_blocks` gives every lane the call's weights, and the weighted export has each lane load its block's
four weights once, before the block is encoded. The partition estimators (`estimate_partition` and `_list`) copy the
lane's weights, not `pComp_params->m_weights`; the weight tests of patch 0005's WP (modes 6 and 7), Q3 and the two
estimators branch per lane (`cif`, so a gang whose lanes agree, as in every `bc7e_compress_blocks` call, runs each
branch unmasked), and the rotation trials' swaps and the mode 6/7 multipliers act per lane. The per-texel distances
and the per-candidate float weights convert a weight through `int32`, which gives the float the `uint32` conversion
gave (a weight is at most 65,535, and the mode 6/7 multipliers are 1) in one instruction. L16's x16 ranking, the
LR25 bounds, the exact masks and every patch 0005 constant are unchanged. The single path was tried first, as the plan
asked, and no existing byte moved (the checks under "Object hash history"), so the dual path (every existing function
unchanged, with per-lane copies for the weighted export only) was not needed. `build.rs` requires the export as a
third header marker and in every object. Proof test: `tests/bc7.rs` `weighted_blocks_equal_singleton_tuned_calls`
(every block of a 1-, 37- and 64-block weighted call equals the tuned call of that block alone with its tuple, at every
level, with the Data tolerance, the RGB guard and exact opaque each on and off, on every path); it failed when the shim
passed block 0's tuple to every block, and when the estimators read the call's weights. Changes no
existing output: `bc7e_compress_blocks` and the tuned call write the bytes they wrote before.

bc7e-r2 "signed partition estimate" (2026-12-16, release 3.6.0) is an edit of `bc7e/bc7e.ispc` in place, marked
`bc7e-r2`. `color_cell_compression_est` scores a subset on the line from the low to the high corner of its colour box,
so where one channel rises as another falls it runs along the wrong diagonal and the right partition can miss the
shortlist. The new `color_cell_compression_est_signed` is the same function except for the corners: it sums the channel
covariances of the subset in `int32` (exact: at most 16 x 16 x 65,025), takes the channel with the widest range as the
leader (ties to R, then G), and swaps the two endpoints of each channel whose covariance with the leader is below zero.
With no such channel it is today's line. `bc7e_compress_block_params::m_unused4` became `m_signed_partitions` (the
layout is unchanged); `estimate_partition_list` reads it for modes 0 to 3 of an opaque block and, since 2026-12-17, for
mode 7, which only a block with a texel below 255 ranks (`handle_alpha_block`); modes 0 to 3 of a level that tries one partition per
mode (`estimate_partition`) never read it, but mode 7 always ranks through the list, so Basic reads it there. Mode 7's line is `color_cell_compression_est_mode7_signed`, a copy of
`color_cell_compression_est_mode7` with the covariance block inserted before its `N`: it sums the six covariances of the
four channels in `int32` (at most 16 x 16 x 65,025, the same bound), takes the widest channel as leader (ties to R, G,
B, then A) and swaps the endpoints of each channel whose covariance with the leader is below zero. The plain function is
not edited. Every level clears the flag, and the shim sets it from tune slot 13 (`Bc7Tune::signed_partitions`), which
the Rust wrapper refuses with perceptual on, with unequal R, G and B weights and through the weighted entry. The engine
sets it on the route named `bc7e-r2-pdm` only (Note PC4), so the `bc7e-r1` names stand. `build.rs` requires the field as
a fourth header marker. Proof tests, in `tests/bc7.rs`: `a_signed_estimate_finds_the_opposed_partition` and the
hand-scored cases after it for modes 0 to 3; for mode 7 `only_the_flag_finds_mode7`,
`the_mode7_witnesses_hold_their_hand_values`, `mode7_a_zero_covariance_flips_nothing`,
`alpha_blocks_the_flag_does_not_change`, `blocks_with_alpha_in_a_gang_write_what_they_write_alone` and
`opaque_blocks_with_the_flag_keep_their_bytes`; and `the_flag_off_writes_the_plain_bytes`. With the flag the objects
write the mip 0 payloads of the 3.6 trial on its 60 tuning images (Intel, AVX2). With it off, no output changes. With it
on, a block whose alpha is 255 on every texel writes the bytes it wrote before: it never reaches mode 7's estimate.

## BC6H patch history

Until 2026-12-05 lines 15-21 of `ispctc/kernel.ispc` held these notes (verbatim); the fork notice holds those lines
now, and the kernel's notes for patches 0004 to 0009 name this section in place of their patch files:

```text
// Modified for Tessalith (sdc patch 0001, 2026-10-31, patches/0001-bc6h-peak-mode.patch): BC6H peak-preserving mode,
// on when a bc6h_enc_settings has both slow_mode and fast_mode set (no upstream profile does). Every upstream
// profile encoded as before (until patch 0004). Changes are marked "sdc patch 0001".
///////////////////////////////////////////////////////////////////////////////////////////////////////////////////////
// Modified for Tessalith (sdc patch 0003, 2026-11-14, patches/0003-bc6h-only.patch): with SDC_BC6H_ONLY defined, only
// the BC6H encoder and the helpers it uses are compiled; every other encoder sits inside `#ifndef SDC_BC6H_ONLY` blocks
// marked "sdc patch 0003". Without the define the file compiles as before.
```

ISPC TC patch 0001 "BC6H peak mode" ([`ispctc/patches/0001-bc6h-peak-mode.patch`](https://github.com/Alistra-za/Tessalith/blob/13260c12353224a5efdcf635975a06dc033b0ed6/crates/encoders-sys/vendor/ispctc/patches/0001-bc6h-peak-mode.patch), 2026-10-31) changes
`ispctc/kernel.ispc` (`git diff main -- crates/encoders-sys/vendor/ispctc/kernel.ispc` at the time). It adds a
peak-preserving BC6H mode that is on when a `bc6h_enc_settings` has both `slow_mode` and `fast_mode` set, a combination
no upstream profile uses (`fast_mode` is read only when `slow_mode` is off), so the settings struct,
`ispc_texcomp.h/.cpp` and the generated header do not change. In that mode the encoder finds each block's brightest
texel and guards only highlight blocks, where that texel is at least 32 times the block's geometric-mean luminance;
other blocks encode exactly as veryslow. In a guarded block every candidate is ranked by its squared error against the
block, and one that decodes the brightest texel below 0.9 of its source luminance ranks after every candidate that
keeps it. A second search then runs on a copy with every channel lifted to at least 2^-12 of its texel's largest
channel; it is ranked against the unlifted block too, and the better of the two results is kept. The shim builds the
profile as veryslow plus `fast_mode` (`g_bc6[5]`, `Bc6hLevel::VeryslowPeak`). The five upstream profiles encoded
byte-identically to the pre-patch objects until patch 0004: `encoders-sys` `tests/bc6h.rs` pins their output per
path, in three lists, all re-recorded from the patch 0004 objects: `RECORDED` the AVX2 path, `RECORDED_PRE_AVX2` the
SSE2 path (the SSE4 and AVX paths of the time wrote the same bytes before patch 0004), and `RECORDED_AVX512` the
AVX-512 path, read only with the test builds' AVX2 cap lifted (`SDC_TEST_AVX512=1`). Rebuilt with
`tools/regen-ispc.ps1 -Update` and `tools/hash-vendor.ps1`; the bc7e objects did not change and a second `regen-ispc.ps1` run matched every file (12 then; 10 since SSE4 and AVX were dropped). Why and
measurements: .claude/DECISIONS.md (Note FE, "BC6H peak-preserving mode") and docs/research/encoder-benchmark.md
("BC6H (HDR)").

ISPC TC patch 0003 "BC6H only" ([`ispctc/patches/0003-bc6h-only.patch`](https://github.com/Alistra-za/Tessalith/blob/13260c12353224a5efdcf635975a06dc033b0ed6/crates/encoders-sys/vendor/ispctc/patches/0003-bc6h-only.patch), 2026-11-14) applies on top of patch 0001. It is
numbered 0003 because 0001 and 0002 are bc7e's and 0001 is also ISPC TC's: 0003 is the next number not used anywhere
under `vendor/`. It puts `#ifndef SDC_BC6H_ONLY` around the BC1-BC5, BC7 and ETC1 kernels and the helpers only they use
in `ispctc/kernel.ispc`, and around their wrappers in `ispctc/ispc_texcomp.cpp` (marked "sdc patch 0003"); no line is
moved or edited. Since patch 0007 `block_quant` and `opt_endpoints` are outside every BC6H path (BC6H calls its forks
`bc6h_block_quant` and `bc6h_opt_endpoints`), so they are unused in the shipped build though not guarded. Without the
define the source behaves as upstream plus patches 0001, 0004, 0006 and 0007. The BC7 kernels
call the same `block_quant`, so 0004's fix #1 would also reach them there (0007's S3 does not: BC7 keeps upstream's
`block_quant`, and BC6H calls the fork `bc6h_block_quant`). 0006's R2 helper changes (`block_pca_axis`
and `get_pca_bound` leave the unwritten covariance entries alone) reach BC7's three-channel calls, and its zero-div
guard in `block_quant` reaches them too; by reading the code both are value-neutral there (R2 because the skipped
covariance entries are never read with three channels, the guard because BC7's endpoints are integers), but that build
is neither compiled nor shipped, so the claim is not tested. 0007's `compute_axis` re-seed is also shared: BC7's PCA
calls reach it without the define, but it acts only on a block whose power-iteration vector has an exactly zero norm,
the same degenerate inputs as in BC6H (by reading; not compiled). No other 0007 item edits a helper BC7 calls:
astra #4's refit is the BC6H-only fork `bc6h_opt_endpoints` (upstream's `opt_endpoints` is unchanged), and R1, which
would have changed `compute_stats_masked` and `compute_covar_dc_masked`, was dropped. `channel_opt_quant` keeps its own
`int best_err`, as upstream. `tools/regen-ispc.ps1` passes `-DSDC_BC6H_ONLY` to ISPC for `kernel.ispc` only (ISPC
1.32.0); `build.rs` defined it for the C++ build until the BC6H host code moved into the shim. At the time (before patch 0004), BC6H bytes were checked equal
on every path (SSE2, AVX2, AVX-512): the five-level and peak-mode pins of `tests/bc6h.rs` on one synthetic 64x64 HDR
image, and 18 Poly Haven HDR files (1024x512) at all six levels. Object sizes before and after
(KB of 1,024 bytes): `kernel.obj` 4.9 to 2.0, `kernel_sse2.obj` 349.8 to 156.5, `kernel_avx2.obj` 326.8 to 145.1,
`kernel_avx512skx.obj` 241.3 to 93.2. The file's own `clamp` must stay unguarded (guarded, ISPC's standard-library
`clamp` takes its place): only the regeneration check (10 MATCH) and the real-file hashes catch that, not the synthetic
pins (Note JB5).

ISPC TC patch 0004 "BC6H kernel fixes" ([`ispctc/patches/0004-bc6h-kernel-fixes.patch`](https://github.com/Alistra-za/Tessalith/blob/13260c12353224a5efdcf635975a06dc033b0ed6/crates/encoders-sys/vendor/ispctc/patches/0004-bc6h-kernel-fixes.patch), 2026-11-22) applies on top of
patches 0001 and 0003. It is produced with
`git diff --output=<patch> <base> -- crates/encoders-sys/vendor/ispctc/kernel.ispc` against the post-0003 kernel at
`fca6cb41a6703aaad61461700e083670cbcc3bd6` (the patch file is always regenerated whole, never edited by hand), and it
is built with ISPC 1.32.0 like every object (Note LU3; flags: LO1). Fix #6: `bc6h_bounds` declared
`float rgb_span[0]` and wrote and read three elements; it is now `rgb_span[3]`. ISPC 1.31.0 printed no diagnostic for
it. BC6H bytes unchanged: every pin and every measured image hash equal (Note LO2). Fix #7: `bc6h_enc_2p` clamps the
partition count to the 32 entries of `part_list`; no profile in Tessalith asks for more than 32, so it is unreachable
here and guards other callers. BC6H bytes unchanged (Note LO3). Fix #5: `get_span` returned a float through an `int`,
which truncated mode 2's 204.8 to 204, so a block whose widest channel spans 99 half codes (204.39 UF16 units) was kept
out of mode 2 at Fast and Basic; it now returns the float span. Proof test:
`mode_2_takes_a_span_inside_its_fractional_limit`. Fix #5 changes BC6H bytes (Note LO4). Fix #1:
`block_quant` stored each texel's float error in an `int`, which overflows above 2^31 (a black
texel beside one brighter than about 1344.0), and the overflowed value beat every honest candidate;
it now keeps the float. Proof test: `black_beside_bright_keeps_both` (on the pre-fix objects it failed at Slow and
Veryslow, and at VeryslowPeak on the one-black block). Fix #3: `bc6h_enc_1p` submitted its last refinement pass, which
can be worse than its first quantisation or an earlier pass; it still refines in upstream's order but submits the best.
Proof test: `refinement_never_ends_worse_than_veryfast` (on the pre-fix objects Basic and Veryslow ended certainly worse
than Veryfast on seeded blocks). Veryfast and Fast do not refine a one-region encode, so their bytes did not change.
Fix #2: `ep_quant_bc6h` rounded an endpoint by `ep * (2^bits - 1) / 65535`, but the decoder rebuilds an interior code q
at (q + 0.5) * 65536 / 2^bits, so the code could be one too high near 0 and one too low near the top; below 15 bits it
now takes the code the decoder rebuilds nearest to the endpoint (16-bit mode 13 keeps upstream's rule, already nearest).
Proof test: `one_region_endpoints_take_the_nearest_code` (mode 10 at Veryfast; on the pre-fix objects every block's G
and B fields missed the nearest code). The code comes from one multiply (the interior code
`ceil(ep * 2^bits / 65536) - 1`, plus one compare with an end code beside it) in place of a first three-candidate
search, with the same bytes, because an interior code rebuilds at the centre of its cell and only the uncentred end
codes need a compare (Note LO9). Finding #4 (negative and non-finite halves read as large values) is not fixed:
`quantize.rs` `clamp_half` clamps every BC6H input first, so the kernel never receives them (Note LO). Fixes #5, #1, #3
and #2 change BC6H bytes (Note LO4, LO7, LO8, LO9); #6 and #7 change none. Base against final, on AVX2, each of the six
levels changed all 22 measured images (18 `hdr_real` and 4 `hdr_grad`: 0 identical at every level), and the pins of
`tests/bc6h.rs` moved at #5 (15 of 18), #3 (12) and #2 (18), not at #1 (Note LO6). Quality and counts: Note LO10 and
docs/research/encoder-benchmark.md ("Kernel fixes (patch 0004, 2026-11-22, Note LO)").

ISPC TC patch 0006 "BC6H speed" ([`ispctc/patches/0006-bc6h-speed.patch`](https://github.com/Alistra-za/Tessalith/blob/13260c12353224a5efdcf635975a06dc033b0ed6/crates/encoders-sys/vendor/ispctc/patches/0006-bc6h-speed.patch), 2026-11-24) applies on top of patches 0001,
0003 and 0004. It is produced with `git diff --output=<patch> 8f98807a -- crates/encoders-sys/vendor/ispctc/kernel.ispc`
(the patch file is always regenerated whole, never edited by hand), and it is built with ISPC 1.32.0 like every object. BC6H
bytes do not change: after each item below, every pin, the random strips and the 22 measured images on SSE2, AVX2 and
AVX-512 hash equal. R2: `ep_quant_bc6h` and `ep_dequant_bc6h` loop over the three channels of each endpoint (index
`i * 4 + p`) and no longer read or write slots 3 and 7 (11 and 15 with two pairs); `block_pca_axis` scales only the
covariance entries `covar_from_stats` wrote and adds its epsilon to `covar[9]` only for four channels; `get_pca_bound`
scales only those entries (Note LT). S2's cache copy and `best_qep` still copy the unused slots, which changes no output
value. Zero-div guard: `block_quant` forms `div = max(div, 1.0f)` before `proj /= div`. Every BC6H endpoint is an
integer UF16 value, so `div` is 0 only for a region whose endpoints are equal in every channel, where 0/0 gave NaN and
`(int)` turned it into INT_MIN and the clamp into index 1; with `div >= 1` the numerator is still exactly 0, so the
index is the same, without the NaN. Q6 skip-retry: `bc6h_peak_retry` sets a per-lane `lifted` flag when the lift raises
any channel of a guarded block and runs the second search only for a lane that set it. An unlifted block would repeat
the identical search from the same reset `best_err` (1e99 here; patch 0007 makes it the finite 1e30f), and the retry
keeps its own result on a tie, which is the same data.
VeryslowPeak only (the retry runs once per guarded block). S1 rank-once: the two-region partition ranking (now part of
`bc6h_block_cache`, which S2 renamed from `bc6h_rank_partitions`; the body `bc6h_enc_2p` had, writing the new
`state->part_list`) runs once per block at the end of `bc6h_setup` and once more in `bc6h_peak_retry` for a lifted lane,
when `fastSkipTreshold > 0`; `bc6h_enc_2p` only searches the stored list. The ranking depends on the block alone, so
each two-region mode ranked the same list before (six times at Slow, Veryslow and VeryslowPeak, twice at Basic, once at
Fast). The `(bound, partition id)` order and `partial_sort_list` are unchanged. S2 pca-once: `bc6h_block_cache` also
fills `state->pca_ep_1p[8]` (the one-region `block_segment_core` fit, at every level, in `bc6h_setup` and again for a
lifted lane in `bc6h_peak_retry`) and, for each of the `n = bc6h_2p_depth(state) = min(fastSkipTreshold, 32)` ranked
partitions k, `state->pca_ep_2p[k * 16 ..]` (both regions' fits, when `fastSkipTreshold > 0`); the one helper gives the
fill and `bc6h_enc_2p` the same depth. `bc6h_enc_2p_part_fast` (given the rank) and `bc6h_enc_1p` copy those floats into
their local `ep` before `ep_quant_dequant_bc6h`, which overwrites it, so the cache stays immutable. The fit depends on
the block alone, so each mode computed the same endpoints before: 2n fits per two-region mode (six modes at Slow and
above, two at Basic, one at Fast, and only gangs that entered a mode paid at Fast and Basic) and one one-region fit per
mode (1 at Veryfast to Basic, 4 at the slow levels). Now `block_segment_core` runs 2n + 1 times per block (once more
after a lift), and every gang pays the fill. Cost: about 32.5 KiB of state per gang on AVX-512 (520 floats x 16 lanes x
4 bytes = 33,280 bytes). 7a qbounds-once: at Veryfast, Fast and Basic each admitted `enc = false` selector in
`bc6h_test_mode` built the endpoint bounds (`compute_qbounds` or `compute_qbounds2`, an 8-value `ep_quant_bc6h`) that
the next admitted selector overwrote, and only the last reached `bc6h_enc_2p` or `bc6h_enc_1p`. Now each branch records
its span and widened channel in `state->q_span` and `state->q_wide` (-1 when no channel is doubled) and sets `epb` and
`mode` as before; `bc6h_build_qbounds` builds the bounds from them (`compute_qbounds` when `q_wide` is -1,
`compute_qbounds2` otherwise), in `bc6h_test_mode` when `enc` is set and in `CompressBlockBC6H_core` right before
`bc6h_enc_2p` and before `bc6h_enc_1p`. The slow levels (all `enc = true`) build once per mode as before. S3 (a BC6H
`block_quant` that loads each region's endpoints once) was tried twice and dropped, because both attempts changed BC6H
bytes, so it is not in this patch (patch 0007 keeps it, below; Note LT). Both attempts changed the `hdr_sky.dds` entry
of `encode_versions`. The first (a hoisted reciprocal) left the pins and the random strips equal. The second (a
per-texel division) changed some of the 22 measured images at every level, from the one-region path at Veryfast on, on
AVX2. S4 prune: at Slow, Veryslow and VeryslowPeak, `bc6h_test_mode` computes `bc6h_window_bound` after
`bc6h_build_qbounds` and before the encode: the sum over the 16
texels and 3 channels of each texel channel's squared distance to the window
`[unpack_to_uf16(qbounds[p], epb), unpack_to_uf16(qbounds[4 + p], epb)]`, unpacked at the mode's endpoint bits. Every
endpoint a candidate uses is clamped to `qbounds` before it is unpacked and each decoded value lies between its two
endpoints, so the bound is below every candidate's error. A lane skips the mode's encode when the bound exceeds
`best_err * (1 + 1e-4) + 1` (a candidate replaces the best only on a strictly lower error; the slack covers float
summation order), never in a guarded block (peak mode with `peak_k >= 0`, scored against the unlifted block); the gang
skips the call only when every lane skips. A scratch build that asserted the bound against each encoded mode's best
error fired no assert, on the 22 measured images at the three slow levels and in
`random_blocks_encode_at_every_level_on_every_path` on SSE2, AVX2 and AVX-512 (counts:
docs/research/encoder-benchmark.md, "Mutations and proofs").

ISPC TC patch 0007 "BC6H quality" ([`ispctc/patches/0007-bc6h-quality.patch`](https://github.com/Alistra-za/Tessalith/blob/13260c12353224a5efdcf635975a06dc033b0ed6/crates/encoders-sys/vendor/ispctc/patches/0007-bc6h-quality.patch), 2026-11-25) applies on top of patches
0001, 0003, 0004 and 0006. It is produced with
`git diff --output=<patch> 9c452929 -- crates/encoders-sys/vendor/ispctc/kernel.ispc` (9c452929 is the speed phase's
last kernel; the patch file is always regenerated whole, never edited by hand), and it is built with ISPC 1.32.0 like
every object. It changes BC6H bytes: against the kernel of patches 0004 and 0006 (which write the same bytes) every one of
the 22 measured images (18 `hdr_real` and 4 `hdr_grad`) differs at all six levels on SSE2, AVX2 and AVX-512 (Q5 alone
does that), and the pins of `tests/bc6h.rs` and `identity.json` `hdr_sky` moved as each item says; quality and time
per level are in docs/research/encoder-benchmark.md ("Audit follow-up, quality phase"). Kept: the PCA re-seed, Q5,
astra #4, Q2 (first quantisation only), Q1, Q4, Q6, astra #6, astra #5, Q3 (N = 2), S3 (dropped in the speed phase
above, kept here as a byte-changing speed item) and the S4 guard, which changes no byte. Not kept: R1 (dropped) and
astra #2 (skipped). Each item's counts are against the kernel before it.
PCA re-seed: `compute_axis` renormalises the power-iteration vector every second iteration; when its squared norm is
exactly 0 (a covariance whose rows sum to 0 with the epsilon absorbed) it now restarts from the unit vector of the
channel with the largest covariance diagonal (the first on a tie) instead of multiplying by `RSQRT(0)`, which was NaN.
A non-zero norm takes the old path, so only such blocks change bytes. Test: `pca_survives_a_zero_covariance_row_sum`.
It changes BC6H bytes only on a path where the zero vector was reached (the AVX-512 object, seen on the Ryzen: Veryfast
to Basic), and no pin, `identity.json` entry or measured image moved. Both helpers `block_pca_axis` and `get_pca_bound`
share it (Note LT).
Q5: `bc6h_setup` converts each half code h to the UF16 target `(h + 0.5) / 31 * 64`, the centre of its decode range
`[64h/31, 64(h+1)/31)`, instead of the bottom edge `h / 31 * 64`, so a constant block's code decodes to h and not h - 1
(the peak gate above it still reads the source half bits; `orig` and the lift in `bc6h_peak_retry` follow the new
targets). Test: `constant_blocks_decode_to_their_half_code`. It changes BC6H bytes at all six levels on SSE2, AVX2 and
AVX-512 (the 18 pins, `identity.json` `hdr_sky` and every measured image).
astra #4: the least-squares refit of `bc6h_enc_1p` and `bc6h_refine_2p` (`bc6h_enc_2p_list`'s refine passes before Q3
moved them there) calls a BC6H-only fork, `bc6h_opt_endpoints`, that fits index q at the decoder's weight
`table[q] / 64` (`get_unquant_table`) instead of `q / (levels - 1)`, with the determinant from the exact integer form
`n * Sww - Sw * Sw` (a zero determinant flattens to the mean, as before); upstream's `opt_endpoints` is unchanged and
only BC7 calls it, so in this build it is no longer called. Test: `refit_uses_the_decoder_weights`. It changes BC6H
bytes at Fast, Basic, Slow, Veryslow and VeryslowPeak on SSE2, AVX2 and AVX-512 (15 of the 18 pins, `identity.json`
`hdr_sky` and every measured image at those levels); Veryfast, which has no refit, keeps its bytes.
Q2: `bc6h_enc_1p` (its first quantisation) and `bc6h_refine_2p` (in `bc6h_enc_2p_list`, for each kept candidate since
Q3: the chosen partition's first quantisation before it) hand the candidate to `bc6h_bracket_collapsed`; the refine
passes then refit from the indices it kept and are not bracketed themselves. For a region whose two endpoints share one
code in every channel, it gives each channel that varies in the region the largest code that rebuilds at or below the
region's minimum and the smallest at or above its maximum (in the other order for a channel whose covariance with the
region's widest channel is negative), clamped to `qbounds`, and keeps the pair when the whole block's error, peak guard
included, is lower. Test: `collapsed_regions_take_a_bracketing_pair`. It changes BC6H bytes at all six levels on SSE2,
AVX2 and AVX-512: of the pins only SSE2 Fast's, and `identity.json` `hdr_sky` not; every measured image at Fast and
slower but one at Basic; at Veryfast 11 or 12 of the 18 `hdr_real` images and 2 or 3 of the 4 `hdr_grad` ones, by path.
Bracketing every refine pass as well was measured and not kept: the same quality at 1.049 of the time against 1.018 in
total.
Q1: `bc6h_refine_2p` (`bc6h_enc_2p_list`'s refine passes before Q3) keeps a working index block `cur_qblock`, which
starts as the ranked partition's indices (after Q2's bracket) and becomes each refine pass's indices whether or not the
pass won, so the next pass refits from the last pass, as `bc6h_enc_1p` does since patch 0004, and no longer from the
best's indices again (a failed pass repeated exactly); the best `(qep, qblock, err)` is updated only on a lower error,
and the block is packed once after the loop. Test: `two_region_refine_keeps_its_best_pass`. It changes BC6H bytes at
Basic, Slow, Veryslow and VeryslowPeak on SSE2, AVX2 and AVX-512 (none of the 18 pins; `identity.json` `hdr_sky`, all 18
`hdr_real` images and 3 of the 4 `hdr_grad` ones at those levels); Veryfast has no two-region refine pass and Fast has
one, with no earlier pass to refit from, so both keep their bytes (profiles: 2 passes at Basic and slower).
Q4: `bc6h_test_mode` gates mode 2 and 6 (the modes that double the widest channel's window) on
`max_span * margin > 2 * span` for the widest channel and `second_span * margin > span` for the next widest, instead of
on the widest against `span`, so a block with R span 6000 and G, B 2000 reaches mode 6 (window 7372.6) at Fast and
Basic where it fell to mode 1; it only admits more blocks, and the later admitted mode replaces the earlier one without
a comparison. Modes 0, 1, 5, 9 and 10 to 13 keep the old test. The slow levels pass margin 0 and never return from
either test, and Veryfast has no two-region search (its `fastSkipTreshold` is 0, so the gate is never run). Test:
`a_wide_channel_block_takes_the_doubled_window`. It changes BC6H bytes at Fast and Basic on SSE2, AVX2 and AVX-512 (6 of
the 18 pins; `identity.json` `hdr_sky` and the Veryfast, Slow, Veryslow and VeryslowPeak levels keep their bytes).
Q6: `bc6h_setup` floors each texel's luminance at `max(peak * 2^-12, 1e-6)`, not `1e-6` alone, in the geometric mean of
the peak gate, so exact-black texels (each pulled the mean down by 13.8 / 16) no longer guard a block with no
highlight: four to six of them did at luminance 0.5 to 20, and seven or more still guard by darkness alone. An
all-black block keeps the `1e-6` floor and stays unguarded. Test: `exact_black_alone_does_not_guard_a_block`. It
changes BC6H bytes only at VeryslowPeak (the other levels run no peak mode), and only for blocks the old floor guarded
wrongly: none of the 18 pins, `identity.json` `hdr_sky`, the 18 `hdr_real` or the 4 `hdr_grad` images (0 of 256 guarded
blocks change gate).
astra #6: at the slow levels (Slow, Veryslow, VeryslowPeak) `bc6h_test_mode` no longer widens only the widest channel
for mode 2's and mode 6's families. After that variant's search it builds the other two channels' `qbounds` and their
S4 window bounds (`bc6h_window_bound`); on lanes where the lower of them is below the widest variant's bound, that
channel's variant (`mode + alt`, `q_wide = alt` and its bounds rebuilt by `bc6h_build_qbounds`) runs one extra
two-region search and competes through `best_err` (S4's prune test applies to it, with its own bound). Trying all three
variants was measured too (about +0.004 dB mPSNR at Veryslow); this one-extra-search form keeps about a third of that
gain. Test: `asymmetric_modes_try_the_better_wide_channel`. It changes BC6H bytes at Slow, Veryslow and VeryslowPeak on
SSE2, AVX2 and AVX-512 (none of the 18 pins; `identity.json` `hdr_sky`, all 18 `hdr_real` images and 3 of the 4
`hdr_grad` ones at those levels); Veryfast, Fast and Basic keep their bytes.
astra #5: the lift in `bc6h_peak_retry` (a guarded block's second search) raised each channel to 12 half exponent steps
below its texel's largest, which leaves the normal range under half 0.25: the lift fell short there and, under 0.125,
changed nothing. For a texel whose largest channel's half code `hm` is below `0x3400` the lift now takes `2^-12` of the
value as a subnormal half code (`hm - hlo` codes below, `hlo = round(half(hm) * 4096)`); at or above `0x3400` the old
expression is kept, so blocks whose lifted texels are all that bright keep their bytes. Test:
`peak_mode_keeps_a_dim_blue_zero_sun`. It changes BC6H bytes only at VeryslowPeak and only for guarded blocks with such
a texel: none of the 18 pins, `identity.json` `hdr_sky`, the 18 `hdr_real` or the 4 `hdr_grad` images.
Q3: `bc6h_enc_2p_list` keeps the `Q3_N` = 2 lowest-error first quantisations of the ranked partitions (a lower error
takes a slot and the old one moves down, an equal one stays behind) instead of only the lowest, and runs each through
`bc6h_refine_2p`, the bracket and refine passes moved out of the function unchanged; a later candidate replaces the best
only on a strictly lower error, so the lowest one's result is never lost. Only `state->slow_mode` keeps more than one
(Slow, Veryslow and VeryslowPeak); Veryfast, Fast and Basic keep their bytes. Test:
`two_region_refine_tries_more_partitions`. It changes BC6H bytes at Slow, Veryslow and VeryslowPeak on SSE2, AVX2 and
AVX-512 (the 9 pins of those levels; `identity.json` `hdr_sky`, all 18 `hdr_real` and all 4 `hdr_grad` images at those
levels, except that AVX-512 keeps 1 of the 4 `hdr_grad` images at Veryslow and VeryslowPeak). `Q3_N` = 4 was measured
too and costs 1.26 times the previous kernel's VM time at Veryslow and VeryslowPeak (over the 10 % limit); it is not
built.
S4 guard (changes no byte): `bc6h_mode_cannot_win` prunes only when `state->best_err < 1e30f`, and the state's two
`best_err` initialisers (`CompressBlockBC6H` and the reset in `bc6h_peak_retry`) are the finite `1e30f` instead of
`1e99`, which is +inf in float, so the state's `best_err`, the value the S4 prune reads, is never an infinity. Every
scored error is far below 1e30f (the largest, `bc6h_peak_guard`'s `(terr + 1) * 1e13f`, is about 2e24), so the first
candidate still always wins. Q3's own `cand_err` sentinels in `bc6h_enc_2p_list` are `1e30f` too, so a folded compare
cannot leave a kept partition at -1. Only that function's local `best_err = 1e99` stays as upstream wrote it: it is
only compared with `<` against finite errors and never feeds the prune. Proof that no byte moved (for the state
sentinels and again for `cand_err`): the 22 measured images on SSE2, AVX2 and AVX-512 equal the previous kernel's in
every column but the time (132 of 132 rows each), the random strips (48 hashes, 72 with AVX-512), the pins and
`identity.json` unchanged, and the scratch assert build of S4 (above) fired on none of the lane encodes of the 22
images on AVX2 (about 15.97 million) or of `random_blocks_encode_at_every_level_on_every_path` (212,686; 319,029 with
AVX-512).
S3: every BC6H quantisation (`bc6h_enc_1p`, `bc6h_enc_2p_part_fast`, `bc6h_refine_2p`, `bc6h_bracket_collapsed`) calls
`bc6h_block_quant`, which loads each region's endpoints once and multiplies by each region's reciprocal distance, formed
once after the zero-div guard, instead of gathering 12 endpoint values and dividing per texel; the tie rule and the
per-texel error sum are `block_quant`'s, and the BC7 kernels keep upstream's `block_quant` (no longer called in this
build). It changes BC6H bytes in some of the 22 measured images at every level on SSE2, AVX2 and AVX-512 (every
quality mean delta +0.000), but no pin, random strip or `identity.json` entry; Veryslow and VeryslowPeak take about
5.5 % less time, Slow 5 % more. No test fails without it, so its evidence is a mutation: swapping the region select in
`bc6h_block_quant` fails 8 `bc6h` tests and moves 45 of the 72 strip hashes (Note LT).
R1 (dropped): centring the covariance sums of the PCA (`compute_stats_masked`, `compute_covar_dc_masked`) would have
kept the covariance of bright smooth coloured blocks, which float32 raw second moments lose (test
`a_brighter_copy_is_not_worse`: without it the bright copy is certainly worse on all 8 witnesses on AVX2, with it all 8
decode as the dim copy shifted). `hdr_grad` sky_sun lost 0.074 dB mPSNR at Veryslow and VeryslowPeak, against gains of
1.375 dB at Veryfast and 0.902 dB at Fast, and the owner dropped it. The kernel keeps the uncentred sums; the test and
its witness search stay in the reverted commit 8fca6e78 only.
astra #2 (skipped by the owner): giving a guarded block's peak texel a palette entry that decodes at 0.9 of its source
luminance or more was not built; the bench holds 2 blocks whose peak texel decodes below that (both in satara_night),
and no other index reaches 0.9 for either, so no byte and no test come from it.

ISPC TC patch 0008 "BC6H value metric" ([`ispctc/patches/0008-bc6h-value-metric.patch`](https://github.com/Alistra-za/Tessalith/blob/13260c12353224a5efdcf635975a06dc033b0ed6/crates/encoders-sys/vendor/ispctc/patches/0008-bc6h-value-metric.patch), 2026-11-30) applies on top of
patches 0001, 0003, 0004, 0006 and 0007. It is produced with
`git diff --output=<patch> 8b9c4974 -- crates/encoders-sys/vendor/ispctc/kernel.ispc` (8b9c4974 is the commit before
the kernel edit; the patch file is always regenerated whole, never edited by hand), and it is built with ISPC 1.32.0
like every object. It ports the BC6H value-domain metric of the spike branch `spike/bc6h-metric` (commit 7ffe4d91;
not 75952853, whose luma weights were rejected) for colour stored sRGB-encoded in BC6H (Note NC3), and is marked
"sdc patch 0008". Two flag bits in `bc6h_enc_settings.fastSkipTreshold`, which no upstream profile sets and
`bc6h_enc_copy_settings` masks off before the threshold is read, so `kernel_ispc.h` and every header keep their bytes:
bit 16 (v1) ranks candidates by squared error in the stored half value (per texel channel weight
`2^(2(e - emax))` from the source half's exponent, normalised to the block's largest) at every candidate-scoring site
and in the S4 prune bound; bit 17 (v2) adds a weighted projection seed and a per-channel weighted least-squares refit.
The shim's level 6 (`Bc6hLevel::VeryslowValue`) is the veryslow profile with bit 17; peak mode stays off there. No
shim level sets bit 16 alone.
BC6H bytes of every existing level do not change: the pins of `tests/bc6h.rs` (the five shipped levels and
VeryslowPeak, on SSE2, AVX2 and AVX-512) and `identity.json` pass unchanged.
Witness that the port is the spike's v2 kernel: with the spike's kernel diff applied verbatim, regen-ispc wrote the
three `kernel_*.obj` byte-identical to the spike's at 7ffe4d91. The comment edits that followed (the "spike" comments
renamed to "sdc patch 0008" and this patch's paragraph in the header, which shifts every later line by 10; the kernel is
built with its asserts on) changed those objects but not their sizes, and not the encoded bytes: the spike, built on its
own, encoded `tests/bc6h.rs`'s `srgb_image()` on AVX2 to `d3991427…` at its level 7 (bit 17) and `54d66971…` at its
level 6 (bit 16), and the product's AVX2 VeryslowValue pin is `d3991427…`
(`the_value_level_is_byte_identical_to_the_recorded_objects`). Measurements and the engine's use: [`.claude/DECISIONS.md`](../../../.claude/DECISIONS.md)
Note NC (NC4).

ISPC TC patch 0009 adds L7 NEIGH, the ISPC base of the engine's MaxValue route. It applies on top of patches 0001,
0003, 0004, 0006, 0007 and 0008. Regenerate it with
`git diff --output=<patch> d9d2a070 -- crates/encoders-sys/vendor/ispctc/kernel.ispc` and build with ISPC 1.32.0.
The shim copies `VeryslowValue` for `Bc6hLevel::MaxValue` and sets bit 23 of `fastSkipTreshold`.
After the final pick, `bc6h_neigh` steps the winner's quantised endpoint channels by -1, +1, -2 and +2 and re-indexes
through `bc6h_quant` for up to four sweeps. A step must lower error strictly and fit the mode after anchor swaps.
The first 0009 (`31b5b5585fbbd061e9baaa383305b6edfd2d95fd`) also held a temporary HDR L8 search; the Rust HDR
integration (`be908ecf88a9093305fc7b47c823fcb9a744803c`) retired it, and the cut's patch is the L7-only revision, made
against `d9d2a07040ff9b41ccf23ee30d962f003493fb7a`.

The engine uses L5 `VeryslowPeak` as its MaxPeak base and refines it after ISPC ("Refine", below).
`tests/bc6h.rs` retains the AMD level pins, including `RECORDED_PEAK` and `RECORDED_MAX_VALUE`,
and the L7 and narrow-span L6 witness blocks.

Fork prune (2026-12-05, owner ruling O3). The fourteen `#ifndef SDC_BC6H_ONLY` ... `#endif // SDC_BC6H_ONLY` spans
that patch 0003 had put around Intel's BC1-BC5, BC7 and ETC1 kernels and the helpers only they use were deleted
whole, guard lines included (1966 lines; at the notice-only revision lines 82-89, 108-118, 181-210, 231-266, 277-284,
301-324, 368-849, 1076-1087, 1124-1135, 1161-1315, 1624-1722, 1745-2050, 2168-2400 and 4476-5025). The spans were
derived by scanning the preprocessor directives (flat, branch-free, none nested), every other byte and line ending
was kept, and the separate `ISPC_UINT_IS_DEFINED` block, every BC6H line and the shared helpers (among them the
file's own `clamp`, and `block_quant` and `opt_endpoints`, which no BC6H path calls since patch 0007) stay. ISPC
1.32.0 `-E` with the regen options and `-DSDC_BC6H_ONLY` gave the same text for the guarded and the pruned file on
SSE2, AVX2 and AVX-512 once line markers and blank lines were stripped (deleting one active BC6H line made that check
fail). The three Intel target objects changed bytes; see "Object hash history".

Refine (plan 3.4-bc6h-ispc-refine, Note NN): one section after `CompressBlocksBC6H_ispc`, every name in it starting with
`bc6r_` apart from the exports, ports `crates/rrefine`'s BC6H Max metric bit for bit on every target. The value metric is
integer arithmetic on the f32 difference's bits, the HDR and luminance sums keep Rust's order and association, and every
inexact product feeding an add or subtract has a runtime zero (`fp_barrier`, always 0 from the host) ORed into its bits,
which stops the backend fusing it into an FMA on AVX2 and AVX-512; the assembly of the section holds no FMA, `rcp`,
`rsqrt` or `cvttsd2si` on any target. It exports the metric probe `ProbeMetricBC6H_ispc` (tests;
`encoders_sys::bc6h_metric_probe_on`), which `tests/bc6h_refine.rs` checks against `rrefine` on SSE2, AVX2 and AVX-512,
and the refine `RefineBlocksBC6H_ispc` (`encoders_sys::bc6h_refine_band`) over `rrefine`'s block model: unpack, pack
and decode of all 14 modes from one layout table generated from `block.rs`, checked against `bcdec_rs` on every path.
On the value route (item 0x08) the refine runs `rrefine`'s MaxValue joint search: re-index with the lower-half
fallback, the four joint move families from the current model, up to 8 sweeps, the final re-score; a move that takes a
code out of the mode's range is refused, never clamped. The re-index ranks each texel's palette entries by a double
sum of exact squares in a pinned order (`(R + G) + B`, barriers on the squares and the partial sum), scores the winner
exactly, and scores exactly in index order only the entries within 8 doubles of it (bar a later entry with its
decode), so it picks what the exhaustive exact score picks (Note NN2). `tests/bc6h_refine.rs` measures its blocks equal
to `rrefine`'s on SSE2, AVX2 and AVX-512. On the peak route (items 0x02 and 0x08) the refine runs `rrefine`'s MaxPeak
search: per sweep the neighbour moves (one endpoint channel by -1, +1, -2, +2), then the joint moves, each re-indexing
the moved regions by the first least HDR error (no pre-select: that metric is f64, summed in Rust's order with the
products barred), accepting a candidate that beats the current error by the 2^-40 relative margin, keeps every
qualifying texel and the block peak at or above the guard floors of the base's decode, and packs; then the final
re-score. `tests/bc6h_refine.rs` measures its blocks equal to `rrefine`'s on SSE2, AVX2 and AVX-512 too. With item 0x10
a block whose flag bit 1 is clear first runs `rrefine`'s re-pick (plan D8) on either route: every partition is ranked
on D3D mode 10 by each texel's least error over the region's 8 entries (on the value route through the pre-select),
the 8 best partitions seed the ten two-region modes and each one-region mode at its best diagonal (84 compact seed records), the
8 seeds of least error are polished by up to 3 sweeps of single-endpoint moves of -1 and +1, and the first seed of
least error that beats the block's error (on the peak route by the margin and through the guard) replaces the block
before the sweeps. It seeds from the band's halves, on the value route the stored values' halves. `tests/bc6h_refine.rs`
measures its blocks equal to `rrefine`'s on SSE2, AVX2 and AVX-512. The engine refines in-range Grid MaxValue blocks
through the value route and MaxPeak blocks through the peak route, both with the re-pick (items 0x18 and 0x1A, Note
NN6), and writes the blocks `rrefine` writes from the same base; without the re-pick (0x08 and 0x0A) no BC6H output
byte changed, and the re-pick changes only Max BC6H payloads (Note NN9). The wrapper hands the kernel each band's blocks
grouped by region count and partition and puts them back in raster order. On the Max corpora (133 images, 3,121,152
blocks) the refine wrote `rrefine`'s blocks from the same base on forced SSE2, AVX2 and AVX-512 on an AMD CPU and on
forced SSE2 and AVX2 on an Intel CPU. Without the re-pick (items 0x08 and 0x0A, the port alone), the 106 identity and
RDO fixtures kept their bytes on all three paths, and on the test VM a Max encode takes 0.83 (MaxValue) and 0.69
(MaxPeak) of the time it took with the Rust refine (Note NN3, NN4). Those figures are for the port without the re-pick.
Shipping Max, with the re-pick, measured 3.11x (in-range) and 1.40x (HDR) of 3.3's Max time on the VM and changed two
fixtures, `max_value` and `max_peak` (Note NN).

Polish pool (plan 3.6-encoders, Note PC1): with item 0x10 the refine runs as three passes over a band, on both routes.
`bc6r_seed_pass` (peak route: `bc6r_hdr_seed_pass`) ranks, seeds and records each block's 8 chosen seeds;
`bc6r_polish_pass` (`bc6r_hdr_polish_pass`) polishes all of them as one list, sorted by region count and partition, so a
gang re-indexes one shape, and drops a seed from the list after its first sweep without an accepted move;
`bc6r_block_pass` takes each block's winner, the least (error, slot) among its records that beat the block, and runs the
final sweeps and the probe. On the peak route a record is admitted on its own: it beats the block's error by `Hdr::better`'s
margin and its decode passes the guard with the base's floors, which pass 1 leaves in the scratch (17 floats a block, after
the two job lists), and a ninth record, the reserve, holds the first least unchosen seed that passes both. A polish job
loads its block's halves, floors and mask and rebuilds the block's 624 source tones each time. `RefineBlocksBC6H_ispc`
gains a `scratch` argument, 80 `uint64` per block, which the host gives exactly when items has 0x10; the calls without it
get null and run the block pass alone. No output byte changes: `tests/bc6h_refine.rs` compares the blocks with `rrefine`'s
on every path, for every item mask, and `the_polish_jobs_are_grouped_by_shape` and its peak twin read the job list. The
passes are `noinline`; the deepest stack chain from the export is 114,688 bytes on SSE2, 230,200 on AVX2 and 281,472 on
AVX-512 (`bc6r_hdr_seed_pass`).

Final sweeps in the pool (Note PC2). This note renames the passes of PC1: `bc6r_value_sweeps` (`bc6r_hdr_sweeps`) is the
polish pass, which the final sweeps share, and `bc6r_pick_pass` takes each block's winner. The pass after the polish
puts every live block's state (the winner's record, else the base's model) into its record 8, which held the reserve, with
a changed flag set when a record won, and the base's error into record 0; the states of the blocks that are not kept or
reserved (`no_repick` blocks included, which the polish pool does not hold) are sorted by the shape of that state into the
list `last`, one `uint32` a block after the floors, which with the records, the two lists and the floors fills the 80
words. `bc6r_value_sweeps` and `bc6r_hdr_sweeps` run up to 8 sweeps over that list: the joint moves with item 0x08 (on the
peak route the neighbour moves first, with 0x02), a job leaving after its first sweep without an accepted move and an
accepted move marking its state changed. The host gives the scratch exactly when items has a bit the route reads (0x18 on
the value route, 0x1A on the peak route; other calls get null and only probe their blocks). `bc6r_block_pass` then writes each changed state whose bytes differ from the base's and whose fresh score beats
the base's error, and reports the probe. The block pass no longer searches. No output byte changes. The deepest stack
chain from the export is 117,120 bytes on SSE2 (`bc6r_hdr_sweeps`), 234,040 on AVX2 (`bc6r_hdr_sweeps`) and 281,632 on
AVX-512 (`bc6r_hdr_seed_pass`).

## rgbcx patch history

The rgbcx patches below are a record. The patched C++ (`bc7enc_rdo/rgbcx.h`, `rgbcx.cpp`, `rgbcx_table4.h`) and the
shim and Rust wrappers over it left the build after commit e2423519; the `bench` branch keeps a copy. `bcenc` ports
the patched code, and its tests compare with pinned hashes of the C++'s bytes, written while each test also compared
with the C++. The manifest's `rgbcx_patch` tag keeps the patch names, compared by name (Note NL4); records written
before 3.4 also carry the SHA-256 of the patched `rgbcx.h` followed by `rgbcx.cpp`. The files, tests and functions named below are those of
that commit.

Patch "rgbcx BC4 round-to-nearest" (M6 Track D, 2026-10-12) edits `bc7enc_rdo/rgbcx.h` in place, marked
`sdc patch (M6 Track D): round to nearest to match hardware/bcdec`. `bc4_block::get_block_values6/8`, the BC4 palette
that `encode_bc4_hq` (BC4, both BC5 halves, BC3 alpha) and `unpack_bc4` use, floored the interpolants (`(6l+h)/7`);
they now use bcdec_rs 0.2.0's `bc4_block` fixed-point weights verbatim (`(w0*l + w1*h + 32768) >> 16`), so the
endpoint search minimises the error a rounding decoder sees (docs/research/encoder-benchmark.md, "BC4/BC5 search radius"). Nothing else in
rgbcx changes; BC1 is untouched. Test: `encoders-sys` `bc4_search_model_matches_bcdec_for_every_endpoint_pair`.
Upstream `rgbcx.h` at b943862 has SHA-256 `bd51b3d07a2a6e158cf9761ac3bd76b9f761c0f770c317e15ed7609e74e092fa`.

Patch "rgbcx BC4 search" (2026-11-01) applies on top of round-to-nearest, marked `sdc patch (bc4 search, see
README-VENDOR.md)`. `rgbcx.h` gains two `mode_flag` bits, `BC4_SDC_SEARCH = 4` and `BC4_SDC_GUARD128 = 8`; `rgbcx.cpp`
gains `namespace sdc_bc4` (helpers) and a block at the end of `encode_bc4_hq`. With `BC4_SDC_SEARCH` (and no forced
selectors), after the unchanged mode loop the block it chose is the start, and further endpoint pairs replace it only on
a strictly lower error: a 6-value search around the inner range (values other than 0 and 255), least-squares endpoint
refits of the best and of a fresh other-mode search, 6-value searches on trimmed inner ranges, and an exhaustive +-3
around the best pair. `BC4_SDC_GUARD128` keeps the mode-loop block when the result would flip more texels across 128.
The search equals `search` in `crates/encoders-sys/tests/support/bc4ref.rs` byte for byte (proved by `crates/encoders-sys/tests/bc4ref.rs`; the engine path by `engine_bc4_bytes_equal_reference` in `crates/engine/tests/encode.rs`); its least-squares step is f64, so `build.rs` compiles with `/fp:precise`; do not add `/arch:AVX2` (or enable FP contraction) without re-running
`ffi_equals_reference`. `BC4_SDC_SEARCH` requires `BC4_USE_ALL_MODES`. Without the new
bits `encode_bc4_hq` is unchanged. The shim sets `BC4_SDC_SEARCH` for BC4 and both BC5 halves, plus `BC4_SDC_GUARD128`
for BC3 alpha (`encode_bc3_hq` passes its flags through). Measurements: docs/research/bc4-family.md.
Before this patch (round-to-nearest only) `rgbcx.cpp` had SHA-256 `6f4d4664daa957a9d49f9fe881eab4a04c3d7c58a381280da0ecea1cf354c51c`
(the upstream b943862 file; round-to-nearest did not touch it) and `rgbcx.h` `38f1bd4551dab3700552d9a9d726946a527bb9072dc3337dc58794f3d9fef87e`.

`bc7enc_rdo/rgbcx_table4_small.h` was removed: `rgbcx.cpp` includes it only when `RGBCX_USE_SMALLER_TABLES` is 1, so that macro must stay 0.

Patch "rgbcx BC1 dual" (2026-11-02) applies on top of BC4 search, marked
`sdc patch (bc1 dual, see README-VENDOR.md)`. `rgbcx.h` gains `bc1_approx_mode::cBC1Dual = 4`, an encode-only target
that `encoders_sys::init` selects for every BC1 and BC3 colour block: under it every BC1 candidate is scored against both the NVidia and the AMD palette, each texel's selector minimises
err_nv + err_amd (squared RGB error), and the block error is that sum. `rgbcx.cpp` adds the single-colour table builder
for it (`init`; error = squared NVidia + squared AMD error of the interpolant, no 3% term), `bc1_get_dual_palette`,
`bc1_find_sels4_dual` and `bc1_find_sels3_dual` (3-colour black costs its error twice), and a leading
`if (cBC1Dual)` dispatch in `bc1_find_sels4_noerr`, `bc1_find_sels4` and `bc1_find_sels3_fullerr`. Under cBC1Dual every
4-colour selector search is the full per-texel search whatever the level's MSE flags. Endpoint fits (least squares,
total orderings, endpoint search) are unchanged. `unpack_bc1_block_colors` asserts the mode is not cBC1Dual (decoding
uses mode 1 or 2). BC4 and BC5 take no new code path. Before this patch `rgbcx.cpp` had SHA-256
`cf4d034b3277c9f942814896d7ce70eeaeb5d33c2011a897f784389b1858da95` and `rgbcx.h`
`e49b480432cb4de1985295999a9c9397b969ee701bb5638cda3a1db259202845`. Measurements: the bc1-dual research report (`reports/bc1-dual/REPORT-dual-mode.md`, outside the repo).

Patch "rgbcx BC4 guard cut" (2026-11-02) applies on top of BC1 dual, marked `sdc patch (bc4 guard cut)`. `BC4_SDC_GUARD128`
keeps the mode-loop block when the search would flip more texels across the alpha-test cutoff; the cutoff was the
constant 128 and is now bits 8..15 of `mode_flag` (a texel passes when alpha >= cutoff; 0 means 128, so every caller
that sets no bits there is unchanged). `rgbcx.h` documents the bits; in `rgbcx.cpp` `sdc_bc4::flips` takes the cutoff and
`encode_bc4_hq` reads it from `mode_flag` before the guard compare. The shim's `sdc_bc3_encode` takes the cutoff and
ORs `cut << 8` into the flags; `encoders_sys::bc3_encode_block` passes it on (the engine's `alpha_cut`, Note FM). The
reference is `search(v, radius, Some(cut))` in `crates/encoders-sys/tests/support/bc4ref.rs`; with cutoff 128 the output
is byte-identical to the BC1 dual patch. Before this patch `rgbcx.cpp` had SHA-256
`9e5245dcbbfbde3fbbc0472545a5dbe64ef76df9759c08feadc7a660749bd99f` and `rgbcx.h`
`204c7d75e361fc22e700467b97f0f09c17fd6efebc527dbff1f1519036219ffd`.

Patch "rgbcx BC1 alpha" (2026-11-02) applies on top of BC4 guard cut, marked `sdc patch (bc1 alpha, see README-VENDOR.md)`.
`rgbcx.h` declares and `rgbcx.cpp` adds `encode_bc1_alpha(level, pDst, pPixels, transparent_mask)`, with its helper
`bc1_alpha_find_sels`; no existing function changes. Bit i of the mask marks texel i transparent. Mask 0 calls
`encode_bc1(level, pDst, pPixels, true, false)`, so the bytes equal the plain BC1 encode; mask 0xFFFF writes both
endpoints 0 and every selector 3. Any other mask gives a 3-colour block (color0 <= color1). Its endpoints come from the
fit of `try_3color_block_useblack` (principal axis, extreme texels, least-squares refits) run over the opaque texels
instead of the non-black ones, then a greedy +-1 search over the six endpoint channels (at most 64 rounds). Opaque texels
pick selector 0, 1 or 2 on the cBC1Dual error (`bc1_get_dual_palette`, `bc1_dual_err`), masked texels get selector 3,
and the least-squares solve skips selector 3, so masked texels never steer the fit and an opaque texel never decodes
transparent (opaque black is reached through an endpoint). The shim adds `sdc_bc1_encode_alpha`;
`encoders_sys::bc1_encode_block_alpha` calls it at level 18. Before this patch `rgbcx.cpp` had SHA-256
`d5d785fd7a8ad61cee47a8a7bc6c4ffc235bd98ff0dc59d80480ff8ca5c6933a` and `rgbcx.h`
`c5defdaa3daf151116517a386cfb38145010b2490000976f524baf6a6dc97592`.
The principal-axis and extreme-texel setup is a copy of the one in `try_3color_block_useblack`; on an upstream update,
keep the two in sync.

Patch "rgbcx BC1 perceptual" (2026-11-03) applies on top of BC1 alpha, marked `sdc patch (bc1 perceptual, see
README-VENDOR.md)`. `rgbcx.h` declares and `rgbcx.cpp` adds `set_bc1_perceptual(bool)`, which sets per-thread
(`thread_local`) weights of the R, G and B terms of the BC1 colour error: 54, 183, 19 (Rec.709 luma scaled to 256) when
on, 1, 1, 1 when off. They multiply the 14 error sums of `bc1_find_sels4_fasterr`, `_check2_err`, `_fullerr`, the
forced-selector path of `bc1_find_sels4` and `bc1_find_sels3_fullerr`, and both palettes of `bc1_dual_err` (the
cBC1Dual scoring that `bc1_find_sels4_dual`, `bc1_find_sels3_dual` and `bc1_alpha_find_sels` use; `bc1_dual_palette`
carries the weights). The PCA axis, the least-squares fits, the orderings, the single-colour tables and the BC4 code are
unweighted. Off, every sum is the old integer times 1, so the bytes are unchanged (`encoders-sys`
`tests/bc1_perceptual.rs` pins the pre-patch output of BC1, BC1 alpha and BC3; `tests/bc1_dual.rs` keeps its pinned
error). The shim's `sdc_bc1_encode`, `sdc_bc1_encode_alpha` and `sdc_bc3_encode` take a `perceptual` flag and set the
weights for that call only (reset on return), so encodes on other threads keep their own (`perceptual_is_per_thread`).
Before this patch `rgbcx.cpp` had SHA-256 `04073b629c49abd8c17347e5d01c0036fedb39567d90e4e36c3157630aa4c189` and
`rgbcx.h` `863b8e8e1100fbc0695cc65fea10399c345020530b06911dd6ad17312d2ab72d`. Measurements:
docs/research/encoder-benchmark.md ("Luma-weighted BC1 error").