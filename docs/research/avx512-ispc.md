# The AVX-512 ISPC path for BC7 and BC6H (2026-11-13)

The `BC7 fast` and `BC6H fast` configurations below measured levels removed in 3.6; the numbers stay as measured, and `ispc_speed` now runs `bc7_basic_lin` and `bc6h_basic` in their place.

Whether bc7e (BC7) and the ISPC Texture Compressor (BC6H) should run on ISPC's AVX-512 target on CPUs that have it, what that does to encode time and to the bytes, and which ISPC compiler builds it. Measured on one AMD Ryzen 7 9800X3D on 2026-11-13, from the sources of `main` a10cf405. The ruling is DECISIONS [Note HZ](../../.claude/DECISIONS.md).

Short answer:
- **About 1.5 times as fast.** The `avx512skx-x16` path takes 0.613 to 0.809 of the AVX2 time over 24 configurations, geometric mean 0.673, on one thread. With all 16 logical CPUs busy (measured with the ISPC 1.31.0 build of the path) the ratio was 0.595 to 0.719, mean 0.662.
- **Different bytes, equal quality.** 0.3% to 8.7% of the blocks differ, PSNR moves by at most 0.002 dB, and neither path is better.
- **One compiler.** ISPC 1.32.0 builds all ten files, because it fixes an AVX-512 miscompile in 1.31.0. The swap moved no output byte on any path ([measurement](#ispc-1320-for-every-object-2026-11-26)).
- **Not measured:** an Intel CPU with AVX-512. The tables ran under load; a later run with no build running, but one unrelated single-thread job, gave the same picture ([Re-checked on the branch](#re-checked-on-the-branch)).

## Method

- **Machine.** AMD Ryzen 7 9800X3D (Zen 5, 8 cores, 16 logical CPUs), Windows. It reports `avx512f`, `avx512dq`, `avx512cd`, `avx512bw` and `avx512vl`, the five extensions ISPC's `avx512skx` target needs, and ISPC's dispatcher picked that target on it. The owner's long test run and other builds ran during every round, so the microseconds below are under load. Read the ratios.
- **Input.** 16 PNGs of 1024×1024 (1,048,576 blocks per configuration), textures of installed mods that can't be shared: `actors\dlc01\shadowmere\shadowmere.png`, `architecture\Markarth\mrkrockdesigns01.png`, `architecture\windhelm\whwoodboards02.png`, `armor\iron\m\bootsplate.png`, `clothes\barkeeper\m\barkeepmaleshoes.png`, `clothes\yarl\m\yarlmaleoutfit_var1.png`, `clutter\common\pickaxe01.png`, `clutter\nightingalecircle01.png`, `creationclub\bgssse001\clutter\books\fishmapthereach01.png`, `dlc01\armor\dwarven\dwarvenshieldcrystal.png`, `dlc02\architecture\telvannitower\telinsideblob01.png`, `dlc02\dungeons\apocrypha\darkmatwall02.png`, `dungeons\ridgedstone08.png`, `landscape\roads\road01snow01.png`, `smim\clutter\imperial\smim_imperial_chains_gray.png`, `weapons\glass\glassarrow.png`.
- **Calls.** The engine's calls: bc7e takes 64 blocks per call, one block row at a time; BC6H takes one 4-row strip per call. Only the encode calls are timed.
- **Timing.** One thread at High priority, pinned to one logical CPU. The two builds alternate per round; the result is the median time and the median of the per-round ratios. Single rounds differ by 1% to 5%.
- **Configurations.** 24 BC7 and BC6H levels and settings; the tables show eight of them, and the ranges cover all 24.
- **Hash.** 64-bit FNV-1a (offset `cbf29ce484222325`, prime `100000001b3`) over every file's output bytes, files in the order above.
  - BC7 input: `image::open(p).to_rgba8()` with alpha set to 255, gathered with `encoders_sys::gather_blocks`. After encoding, `force_opaque_rotated` runs on every block whose 16 source alphas are 255.
  - BC6H input: each 8-bit value k becomes `half::f16::from_f32(srgb_to_linear(k / 255))`, with `srgb_to_linear(c) = c / 12.92` for `c <= 0.04045` and `((c + 0.055) / 1.055).powf(2.4)` above; alpha is `f16::ONE`.

## Speed

Three alternating rounds in one run. The AVX2 column is the ISPC 1.31.0 build in the repository; the AVX-512 column is the shipped ISPC 1.32.0 `avx512skx-x16` build. The last column is the first measurement, with ISPC 1.31.0's own AVX-512 objects and five rounds.

| Configuration | AVX2 µs/block | AVX-512 µs/block | AVX-512 / AVX2 | ISPC 1.31.0 AVX-512 / AVX2 |
|---|---:|---:|---:|---:|
| BC7 veryslow, linear | 28.798 | 18.857 | 0.657 | 0.652 |
| BC7 veryslow, linear, exact_opaque | 27.274 | 17.579 | 0.646 | 0.645 |
| BC7 veryslow, perceptual | 21.459 | 13.138 | 0.613 | 0.614 |
| BC7 fast, linear | 2.691 | 1.769 | 0.658 | 0.669 |
| BC7 max, linear | 76.063 | 49.776 | 0.655 | 0.654 |
| BC6H veryslow + peak (built-in default) | 43.464 | 32.206 | 0.745 | 0.742 |
| BC6H veryslow | 37.269 | 26.128 | 0.701 | 0.705 |
| BC6H fast | 1.437 | 0.951 | 0.664 | 0.659 |
| Geometric mean of all 24 | | | 0.673 | 0.673 |

- Over all 24 configurations the shipped objects take 0.613 to 0.809 of the AVX2 time (1.24 to 1.63 times as fast). ISPC 1.31.0's AVX-512 objects took 0.614 to 0.800; the smallest gains were BC6H veryfast (0.800) and BC7 ultrafast (0.761).
- The machine was busier than in the first measurement: this measurement's own hash passes ran on the other logical CPUs during all three rounds.
- All 16 logical CPUs busy (16 workers, 8 files, ISPC 1.31.0 AVX-512 objects): 0.595 to 0.719, geometric mean 0.662 (1.51 times as fast).

## Bytes and quality

The AVX-512 columns come from the first measurement, with ISPC 1.31.0's own `avx512skx-x16` objects. The shipped ISPC 1.32.0 objects write the same bytes in all 24 configurations ([Which compiler builds the AVX-512 objects](#which-compiler-builds-the-avx-512-objects)), so every figure here holds for them too.

| Configuration | Blocks differing | PSNR AVX2 | PSNR AVX-512 | AVX2 hash | AVX-512 hash |
|---|---:|---:|---:|---|---|
| BC7 veryslow, linear | 69,386 (6.6%) | 44.952 | 44.951 | `94dc2ead09e25c3f` | `e8bdf22de32ceb68` |
| BC7 veryslow, linear, exact_opaque | 72,340 (6.9%) | 44.906 | 44.905 | `f0d943b6f376b66d` | `f2a3db21e7389a30` |
| BC7 veryslow, perceptual | 81,131 (7.7%) | 43.436 | 43.434 | `39bab5573a8c1f25` | `375e1001980289ac` |
| BC7 fast, linear | 8,623 (0.8%) | 43.421 | 43.421 | `7f9901ade6e710a4` | `2ba0443f7b57e193` |
| BC7 max, linear | 76,662 (7.3%) | 45.107 | 45.106 | `79cf3ad2e905fdb0` | `9e08f3458e5668a6` |
| BC6H veryslow + peak (built-in default) | 4,467 (0.4%) | 26.628 | 26.628 | `a3b13499088c3753` | `c78b7e2d6efdd56a` |
| BC6H veryslow | 5,051 (0.5%) | 33.944 | 33.943 | `e78f6e59f5da3f3c` | `22cc3bb8ffad708d` |
| BC6H fast | 13,157 (1.3%) | 33.843 | 33.843 | `77207028ec618567` | `6603d2be59466311` |

- BC7 PSNR is RGB on 8-bit values. BC6H PSNR is on the linear values with peak 1.0. The peak mode's 26.6 dB on this 8-bit-derived input is the same on both paths and was not looked into.
- Bytes differ in all 24 configurations, 0.3% to 8.7% of the blocks. Among the differing blocks the lower error splits about evenly: for BC7 veryslow linear, AVX2 is lower in 32,750, AVX-512 in 30,314, and 6,322 are equal.
- The AVX2 path forced inside the AVX-512 build gave the AVX2 hash in 19 of 19 BC7 and 5 of 5 BC6H configurations, so the AVX2 path writes the same bytes as before. The SSE2, SSE4 and AVX objects are the vendored files themselves.
- Why the bytes differ, inferred from the disassembly and not isolated by a test: the AVX2 objects use `vrcpps` (41 sites in `bc7e_avx2.obj`, 95 in `kernel_avx2.obj`) and the AVX-512 objects use `vrcp14ps` (28 and 81). Both are approximate reciprocals of different precision.

## Other AVX-512 targets tried

ISPC 1.31.0, same input and method as the tables above.

| Target | Bytes against `avx512skx-x16` | Speed |
|---|---|---|
| `avx512icl-x16` | the same | the same within 1% |
| `avx512skx-x8` | the same | 1.11 to 1.18 times as fast as AVX2 for BC7, no faster for BC6H |

Neither is built: they write no other bytes, and neither is faster than `avx512skx-x16`.

## Which compiler builds the AVX-512 objects

ISPC 1.32.0's release notes list a fix for an AVX-512 miscompile in 1.31.0 (ISPC issue 3891): a masked load was moved below an aliasing masked store at `-O1` and `-O2`, which breaks element swaps. The objects are built at `-O2`, and both sources swap under a mask. So the measurement was repeated with ISPC 1.32.0 (LLVM 23.1.2) against ISPC 1.31.0 (LLVM 23.0.0), on the same machine, input and hash.

### Object files

ISPC 1.32.0 against the vendored files (ISPC 1.31.0), the four targets that were vendored before. The SSE4 and AVX rows describe the objects of that time; Note JB dropped them.

| File under `vendor/ispc-objs/` | ISPC 1.31.0 bytes | ISPC 1.32.0 bytes | Same file? |
|---|---:|---:|---|
| `bc7e/bc7e.obj` (dispatcher) | 8,772 | 8,788 | no |
| `bc7e/bc7e_sse2.obj` | 392,989 | 392,877 | no |
| `bc7e/bc7e_sse4.obj` | 351,032 | 351,032 | no |
| `bc7e/bc7e_avx.obj` | 401,468 | 401,468 | yes |
| `bc7e/bc7e_avx2.obj` | 323,870 | 323,854 | no |
| `bc7e/bc7e_ispc.h` | 5,490 | 5,490 | yes |
| `ispctc/kernel.obj` (dispatcher) | 5,451 | 5,467 | no |
| `ispctc/kernel_sse2.obj` | 358,215 | 358,215 | no |
| `ispctc/kernel_sse4.obj` | 353,376 | 353,376 | no |
| `ispctc/kernel_avx.obj` | 419,719 | 419,703 | no |
| `ispctc/kernel_avx2.obj` | 334,607 | 334,591 | no |
| `ispctc/kernel_ispc.h` | 4,629 | 4,629 | yes |

- 9 of the 12 files differ, so `tools\regen-ispc.ps1` run with ISPC 1.32.0 alone cannot report `MATCH` for the vendored objects.
- With five targets, the two generated headers are the same file from both compilers. The two AVX-512 objects and the two dispatcher objects differ between them.
- The dispatchers: ISPC 1.31.0's five-target dispatcher has the same CPU-detection function as the vendored four-target one; only the per-function stubs gain a comparison for the new target. ISPC 1.32.0's detection function differs (one more `cpuid` query).

### Output bytes

Hashes that are the same, out of 24 configurations.

| Compared | Compilers | Same hash |
|---|---|---:|
| Forced SSE2, SSE4 and AVX, each against the vendored objects | 1.32.0 against 1.31.0 | 24 of 24 each |
| Forced AVX2 against the vendored objects | 1.32.0 against 1.31.0 | 24 of 24 |
| Dispatched AVX-512 against dispatched AVX-512 | 1.32.0 against 1.31.0 | 24 of 24 |
| Dispatched AVX-512 against the vendored AVX2 path | 1.32.0 against 1.31.0 | 0 of 24 |
| The shipped mix: forced AVX2 against the vendored objects | mixed against 1.31.0 | 24 of 24 |
| The shipped mix: dispatched against all-1.32.0 and all-1.31.0 AVX-512 | mixed against 1.32.0 and 1.31.0 | 24 of 24 |

- ISPC 1.32.0 changed no output byte on any path, although it changed most object files.
- The repository's pin tests (`level_identity`, `bc6h`, `bc7`, `bc7_fixup`) pass on ISPC 1.32.0's four-target objects.
- The mixed build links without warnings. Every per-target object exports its functions with the target's suffix (`bc7e_compress_blocks_avx512skx`), the dispatcher imports exactly those names, and both compilers use the same names. The AVX-512 objects of both compilers import the same outside symbols.

### Did issue 3891 touch the ISPC 1.31.0 figures?

No sign of it. This is an inference, not a proof:
- The fixed compiler's AVX-512 objects write the same bytes in 24 of 24 configurations. A swap that went wrong would change the output wherever it ran.
- Among the instruction lines that differ between the two compilers' AVX-512 objects, no masked load or masked store changes its order. The only masked moves among them are four masked stores in `bc7e_avx512skx.obj`, which keep their order, address and mask.

Limits: 16 textures; one scalar stack load sits at another place in `kernel_avx512skx.obj`, and its order against the stores around it was not analysed; the difference was counted by instruction name, not read hunk by hunk in `bc7e`; ISPC's issue text was not available offline.

### Why two compilers build the objects

Superseded on 2026-11-26: one compiler now builds every file ([measurement](#ispc-1320-for-every-object-2026-11-26)). What follows is the reasoning of 2026-11-13.

Every file of the four old targets and both dispatcher objects come from ISPC 1.31.0; only `bc7e_avx512skx.obj` and `kernel_avx512skx.obj` come from ISPC 1.32.0. The eight SSE2, SSE4, AVX and AVX2 objects then stay the vendored files byte for byte, so "nothing changed below AVX-512" rests on the files being equal, not on 16 textures hashing equal. The dispatchers keep the CPU-detection code shipped before, instruction for instruction, which matters because a CPU without AVX-512 can't be tested here. The only new code, the AVX-512 path, comes from the compiler without the known AVX-512 bug, and it costs nothing: both compilers' AVX-512 objects write the same bytes at the same speed. `encoders_sys::versions().ispc` stays `"1.31.0"`: it names the compiler of the objects behind every output written before, and a changed value would mark every output stale on every machine.

### The vendored files that are new or changed

Headers after line-2 normalisation (the output path becomes the bare file name).

| File under `vendor/ispc-objs/` | Compiler | Bytes | SHA-256 |
|---|---|---:|---|
| `bc7e/bc7e.obj` (dispatcher, was 8,772 B) | ISPC 1.31.0 | 9,784 | `99d463cbd83924fb4e9bab5af55af859bb3cab832c65fb76ffe3296191faae87` |
| `bc7e/bc7e_ispc.h` (was 5,490 B) | ISPC 1.31.0 | 6,568 | `bea21f0d715221e1ef175aec5dda6c582be4bd939d7a7e1cbea81ec1ec655449` |
| `bc7e/bc7e_avx512skx.obj` (added) | ISPC 1.32.0 | 187,958 | `3e2538006f78c22dc3e020a382633bfda2c98b5e5f2789565c44a33617fee212` |
| `ispctc/kernel.obj` (dispatcher, was 5,451 B) | ISPC 1.31.0 | 5,990 | `d81f7e4d248646d9ee723a8c6dcbf3f6a8a21badd60c697361d3f4f490f88fb3` |
| `ispctc/kernel_ispc.h` (was 4,629 B) | ISPC 1.31.0 | 5,707 | `178e0bd498bbb42a2e94dd285eb7a426c9651a277178a39ca5338b474b9ff51f` |
| `ispctc/kernel_avx512skx.obj` (added) | ISPC 1.32.0 | 247,076 | `13734a9bbf893ee48ed9a55c11f6ce1e113416309b3fb8a8688f41059737c844` |

- The two headers gain one more copy of ISPC's alignment-macro block (26 lines) and no declaration.
- Total object size grows from 2,949,499 to 3,386,084 bytes (+436,585).

## Re-checked on the branch

The branch that added the path ran `ispc_speed` (below) on the same 16 PNGs after vendoring the objects (commit `1e5865dd`) and again after the CLI tests (commit `9c0b09f1`). Another session was building and measuring during both runs, so those ratios are rougher than the tables'. The last column is one run with `--all --rounds 3` on the finished branch, with no build or test running, but with another session's single-thread timing job busy on one core for at least the first part of the run. The two paths alternate in each round, so the job slowed both, but the example's thread is not pinned: read these ratios with that caveat. A run on a machine with nothing else running is still to be done.

| Configuration | `1e5865dd` | `9c0b09f1` | finished branch, one other job running |
|---|---:|---:|---:|
| BC7 veryslow, linear | 0.602 | 0.655 | 0.640 |
| BC7 veryslow, linear, exact_opaque | | | 0.629 |
| BC7 veryslow, perceptual | | | 0.596 |
| BC7 fast, linear | 0.669 | | 0.668 |
| BC7 max, linear | | | 0.623 |
| BC6H veryslow + peak | 0.758 | | 0.717 |
| BC6H veryslow | | | 0.725 |
| BC6H fast | 0.717 | | 0.693 |

- In that last run the eight ratios have a geometric mean of 0.660; the same eight rows of the [Speed](#speed) table give 0.666. BC7 takes 0.60 to 0.67 of the AVX2 time (1.5 to 1.7 times as fast), BC6H 0.69 to 0.73 (1.4 times).

- Every printed hash equalled the [Bytes and quality](#bytes-and-quality) table: the AVX2 path gave the AVX2 hash and the dispatched path the AVX-512 hash.
- `level_identity`'s AVX-512 row differs from its AVX2 row in all 32 cells (8 levels × 4 parameter combinations).

## Without AVX2: the SSE2 path

Note JB dropped the SSE4 and AVX objects, so a CPU without AVX2 now runs ISPC's SSE2 path. This section measures what that costs, on the same Ryzen 7 9800X3D with forced paths, on 2026-11-14. No old CPU was measured.

- **Method.** The same 16 PNGs and calls as [Method](#method), one thread, a quiet machine, median of three rounds, run before the objects were dropped.
- **Result.** SSE2 against AVX takes 1.50 to 1.76 times as long, and against SSE4 1.07 to 1.29 times. The wiki and the changelog give each format's larger line: 1.76 and 1.50 against AVX, 1.29 and 1.09 against SSE4.

| Configuration | AVX2 µs/block | AVX µs/block | SSE4 µs/block | SSE2 µs/block | SSE2 / AVX | SSE2 / SSE4 | SSE2 hash |
|---|---:|---:|---:|---:|---:|---:|---|
| BC7 veryslow, linear | 20.673 | 25.816 | 34.742 | 44.664 | 1.730 | 1.286 | `e6bb93527f4caee8` |
| BC7 fast, linear | 2.100 | 2.419 | 3.568 | 4.251 | 1.758 | 1.191 | `3a64fd256737a629` |
| BC6H veryslow + peak | 32.242 | 43.350 | 60.964 | 65.210 | 1.504 | 1.070 | `496ea7470785432c` |
| BC6H fast | 1.066 | 1.592 | 2.197 | 2.393 | 1.503 | 1.089 | `b3a8f77bd129ac40` |

- **Bytes.** The SSE2, SSE4 and AVX paths gave the same hash in all four configurations, so a CPU that ran SSE4 or AVX writes the same bytes on SSE2. The AVX2 path gives other hashes, as in [Bytes and quality](#bytes-and-quality).
- **Not measured.** An old CPU. On a Zen 5 the forced SSE2, SSE4 and AVX paths run on cores that also have AVX2, so the ratios may differ on a CPU that has only SSE.
- **Repeat it.** Follow [How to repeat it](#how-to-repeat-it), with `--targets avx,sse2,sse4,avx2 --rounds 3` in place of `--all --rounds 3`. SSE4 and AVX are gone, so that run needs the objects of commit bc032e22 or earlier. The SSE2 hashes above must come out exactly. On a current build, `--targets sse2` gives those SSE2 hashes (the SSE2 objects are unchanged).

## ISPC 1.32.0 for every object (2026-11-26)

The 2026-11-13 measurement built the two AVX-512 objects with ISPC 1.32.0 and every other file with 1.31.0. For release 3.2 the owner chose one compiler, so all ten files are now ISPC 1.32.0 builds (Note LU3). This section records what that did to the bytes, to the time and to the dispatcher. The answer: **no output byte moved on any path**, encode time shows no measurable change, and the dispatcher's conditions for `avx2` and `avx512skx` are the same as in 1.31.0. The figures of 2026-11-13 above stay as that day's record. The kernels have changed since (patches 0004 to 0007 for BC6H, 0005 for bc7e), so their hashes are not repeated here; this section shows only that the compiler swap moved no byte.

### Method

- Base: the committed mix (1.31.0 objects, the two AVX-512 objects 1.32.0) on the kernels of today (patches 0004 to 0007 for BC6H, 0005 for bc7e). New: the same tree with the ten files rebuilt by ISPC 1.32.0 (`tools/regen-ispc.ps1 -Update`). Same machine, same commands, one object set at a time.
- Machine: AMD Ryzen 7 9800X3D for every byte and time figure; the Linux test VM (an Intel i9-13900K guest, AVX2, no AVX-512, under Wine) for the Intel runs.
- Pins and witnesses, with the test AVX2 cap and with it lifted: `level_identity`, `bc6h`, `bc7`, `bc7_fixup`, `target`, `init`, the engine's `golden`, `encode_versions`, `encode` and `events_manifest`, the GUI's `target_mod::` tests and the CLI's `cli_inspect_validate` and `cli_convert`.
- Random strips: `random_strip_hashes`, capped (48 lines) and lifted (72).
- Corpus runs (release, all three targets): `bc6h_quality` on the bench's 22 HDR images at six levels (132 encodes per path), `bc7_quality` on 60 opaque images at fast, veryslow and max with and without perceptual weighting (360 per path), and `ispc_speed` on the 16 textures of [Method](#method) (8 configurations per path).
- Time: the two `ispc_speed` builds run alternately, three pairs, `--all --rounds 3 --targets sse2,avx2,avx512`, High priority, pinned to one logical CPU, nothing else building; the ratio is the median of the three 1.32 runs over the median of the three 1.31 runs, the spread is the min to max of the three per-pair ratios.

### The ten files

| File under `vendor/ispc-objs/` | Bytes | SHA-256 | Against the 1.31.0 mix |
|---|---:|---|---|
| `bc7e/bc7e.obj` (dispatcher) | 7,897 | `96D965F22250A7BBA96866F88E66D1C2A164214003B4B67F3F7143C67742A160` | changed (was 7,881) |
| `bc7e/bc7e_sse2.obj` | 438,381 | `FF5930FDBCAA668F29314EA90C7CC344F7FD0A899D5E3C7ABA1842386EDA91B3` | changed (was 438,445) |
| `bc7e/bc7e_avx2.obj` | 363,134 | `67BECAFD3256C6F4065B3DB4243CDC97A3DB36C7A89D0BC27B76935204A9429F` | same file |
| `bc7e/bc7e_avx512skx.obj` | 213,966 | `6F5E47D06E3F792E6036C21E938A4E39909877F2F33647DA14E647D3819A8C44` | same file |
| `bc7e/bc7e_ispc.h` | 6,625 | `5FDC21E0CC1E479C865E5504D0D58FEB6DB1B8A788916BBE3BA58E3D56BEFD72` | same file |
| `ispctc/kernel.obj` (dispatcher) | 2,137 | `DB3CE6816ACD0EB2413F75E5A2F38CFE7D140E01795031B0DCB2941BAA629879` | changed (was 2,121) |
| `ispctc/kernel_sse2.obj` | 223,410 | `DB9A192D187575AF780393B1F7A6FB099FC62A9D33BE777F0C8FFF610F7097DD` | same file |
| `ispctc/kernel_avx2.obj` | 192,274 | `04A4614FD6722042DF4D7D4B0C69271801FDEB8696F0F2FC0B0B073CF2B3AA8B` | same file |
| `ispctc/kernel_avx512skx.obj` | 112,012 | `4FB314690A4BDE5BE5EC2C29798A3EADF495E019E317F823129AD11CCD72BDBC` | same file |
| `ispctc/kernel_ispc.h` | 4,567 | `A3629998BE013E0EC1BB908EAF5AD204A205AE39B5204FF78BC7CE4D2208A19D` | same file |

- Three files changed: both dispatcher objects and the bc7e SSE2 object. The bc7e SSE2 object differs in code (register allocation, stack frame sizes, a few instruction choices), not only in metadata: the masked disassembly differs in 2,824 lines. The other seven files (the BC6H SSE2 object, both AVX2 objects, both AVX-512 objects and both headers) are byte-identical to the files they replace, so those paths run the same machine code as before.
- A second rebuild of all ten files gave the same bytes.

### Output bytes

Differences between the base and the 1.32.0 objects, per path. Every pinned row is asserted by its test, so a pass is no row moved.

| Check | SSE2 | AVX2 | AVX-512 |
|---|---:|---:|---:|
| `level_identity` hashes (`RECORDED` 32, `RECORDED_S1` 16, `X16_RECORDED` 64 per path) moved | 0 | 0 | 0 |
| `tests/bc6h.rs` rows moved (5 per path, and the peak pin) | 0 | 0 | 0 |
| Random strip hashes moved (48 lines capped, 72 with AVX-512) | 0 | 0 | 0 |
| `bc6h_quality`, 132 encodes per path, not byte-identical | 0 | 0 | 0 |
| `bc7_quality`, 360 encodes per path, not byte-identical | 0 | 0 | 0 |
| `ispc_speed` hashes, 8 per path, different | 0 | 0 | 0 |

- No `identity.json` key, no witness in `tests/bc7.rs` or `tests/bc6h.rs`, no golden, no GUI pin and no CLI alpha-254 percentage moved. The bc6h quality deltas (mPSNR, RMSLE, peak ratio) and the bc7 RGB PSNR delta are +0.000 at every level, with a half-width of 0.000.
- Limit: both BC7 corpus runs force alpha to 255, so BC7 with alpha on the changed SSE2 object rests on the pins and witnesses (`level_identity`, `bc7`, `bc7_fixup`, the goldens), which all pass.
- New against 2026-11-13: every file rebuilt together, on today's kernels, with the pins, witnesses and corpus runs above on all three paths. On the Ryzen the bytes equal those the replaced objects write on every path; the Intel VM runs show pass or fail only (the dispatcher test, the witnesses, the GUI pin), because the Intel byte pins skip.

### The dispatcher

One detection function (`__get_system_best_isa`) sits in each of `bc7e.obj` and `kernel.obj`; the two are identical within each compiler. The exported stubs (`bc7e_compress_blocks`, `CompressBlocksBC6H_ispc` and the `*_init` stubs) are the same in 1.31.0 and 1.32.0: rank 8 or more goes to the AVX-512 object, 5 or more to the AVX2 object, 0 or more to the SSE2 object, below 0 to `__terminate_now`.

| Target | `IspcTarget::supported()` | ISPC 1.31.0 dispatcher | ISPC 1.32.0 dispatcher |
|---|---|---|---|
| `avx2` | AVX2, FMA, F16C, BMI1, BMI2 | OSXSAVE, AVX, OS YMM state, then AVX-VNNI (rank 6) or F16C, RDRAND and AVX2 (rank 5); no FMA or BMI test | same |
| `avx512skx` | `avx2`'s (AVX2, FMA, F16C, BMI1, BMI2) and AVX-512 F, DQ, CD, BW, VL | OSXSAVE, AVX2, AVX-512 F, OS ZMM state, DQ, CD, BW, VL (ranks 8 to 13: SKX, Ice Lake, Sapphire Rapids and AVX10 all map to this object); no AVX, FMA, F16C or BMI test | same |

- 1.32.0 changed no condition for these two targets. Its changes are in ranks that land on the same AVX-512 object: the CPUID leaf 0 guard of the AVX10 query (1.31.0 guarded it on the CPU signature), the Ice Lake feature mask (0x5F40 became 0x5840) and the leaf 7 subleaf 1 bits of the AVX10.2 test.
- `supported()` differs from the dispatcher in both compilers (Note LU7): on a CPU with AVX2 but neither RDRAND nor AVX-VNNI, `best()` reports `avx2` while the dispatcher runs the SSE2 object.
- New test: `the_dispatcher_runs_the_best_target` encodes a BC7 and a BC6H fixture through the dispatcher, the SSE2 object and the AVX2 object and checks the dispatcher against `best()`. On the Ryzen (`best = avx512`) the differing blocks of 1024 are BC7 28 / 62 / 59 and BC6H 19 / 26 / 15 (SSE2 against AVX2, dispatcher against SSE2, dispatcher against AVX2), the same with both compilers: the dispatcher's bytes equal neither direct object's.

### The Intel run

On the Linux test VM, from the same objects, under Wine:
- `target`: 4 passed; `best = avx2`, and the dispatcher wrote the AVX2 object's bytes for bc7e and for BC6H. Differing blocks of 1024: BC7 24 / 24 / 0, BC6H 20 / 20 / 0.
- `bc6h` whole: 25 passed, 9 ignored. C22 (`a_wide_channel_block_takes_the_doubled_window`) wrote mode 18, the mode 6 family, at Fast and Basic on SSE2 and AVX2, so its mode-1 assertion held on Intel; Basic's family check skips there (Note JC).
- `bc7` whole: 39 passed, 2 ignored; every witness passes.
- The GUI's `target_mod::`: 36 passed and 11 failed with the same message, `No glyph for "⏵" (U+23F5)`: Wine's only font has no such glyph. The 1.31.0 build fails the same 11. The GUI pin `a_skyrim_shaped_project_keeps_its_output` passes.
- Not measured: whether the Intel/AMD byte split of Note JC persists under 1.32.0. The Intel byte pins still skip.

### Time

| Path | Geometric mean of 1.32.0 over 1.31.0, 8 configurations | Spread of the three pairs |
|---|---:|---|
| SSE2 | 1.0030 | 1.0014 to 1.0037 |
| AVX2 | 1.0012 | 0.9988 to 1.0063 |
| AVX-512 | 1.0050 | 1.0010 to 1.0049 |

- The AVX2 and AVX-512 encoder objects and every BC6H encoder object (the BC6H dispatcher differs, but it holds no encoder code) are byte-identical in both builds, so their ratios measure the method's own floor, and that floor is not centred on 1.00: the AVX-512 line reads +0.5 % on identical code, probably from run order (the 1.32.0 build always ran second in a pair) or the executable's layout. The SSE2 line (+0.3 %) lies inside that floor, and its five BC7 rows, the only changed code, sit in the same range as the AVX2 BC7 rows. So the change is not measurable on any path.
- The ratio is of the medians over the three runs, not of the pair ratios, so it can lie just outside the pair range: the AVX-512 geometric mean is 1.00498 of the medians against a pair maximum of 1.0049.
- A run took about 28 minutes; the three pairs ran from 23:09 to 01:58.

## Not measured

- **An Intel CPU with AVX-512.** The AVX-512 pins were recorded on this AMD Zen 5 CPU only. Whether `vrcp14ps` gives the same bits on Intel is not known, so an Intel CPU may write other AVX-512 bytes (Note HW suspects the same of `vrcpps` on the AVX2 path).
- **A machine with nothing else running.** The tables' rounds (one thread pinned at High priority) all ran under load. The two pinned measurements agree within 0.011 per configuration in the [Speed](#speed) table. The branch's last run had no build beside it but one other single-thread job, and used the example's unpinned thread.
- **The dispatcher's choice on a CPU without AVX-512.** Shown since 2026-11-26 on an Intel CPU with AVX2: the test `the_dispatcher_runs_the_best_target` printed `best = avx2` and the dispatcher's bytes equalled the AVX2 object's, under Wine on the Linux test VM ([the section](#ispc-1320-for-every-object-2026-11-26)). On an AMD CI runner whose CPU lacks AVX-512, `level_identity` also encodes through the dispatcher and compares with the AVX2 row; on an Intel runner it skips whole (Note JC).

## How to repeat it

1. Write a list file with one PNG path per line, the 16 files of [Method](#method) in that order.
2. Run, from the repository root:

   ```powershell
   cargo run --offline --release -p encoders-sys --example ispc_speed -- files.txt --all --rounds 3
   ```

3. Each configuration prints one line: `ISPC <name> blocks=<n> avx2=<µs per block> <hash> best=<target> <µs per block> <hash> ratio=<best / avx2>`. Without `--all` it runs four configurations (BC7 veryslow and fast linear, BC6H veryslow + peak and fast); `--all` adds the other four of the tables.

The example runs on one unpinned thread at normal priority and takes the ratio of the median times, so its ratios scatter more than the tables'. The hashes must match exactly. On a CPU without AVX-512, `best` is `avx2` and the ratio is about 1.
