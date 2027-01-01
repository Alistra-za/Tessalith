# Contributing

Bug reports and pull requests are welcome. For a large change, open an issue first.

## Build and gates

For the Rust toolchain and MSVC Build Tools, see [Build from source](#build-from-source). No ISPC install is needed.

```
cargo build --release -p sdc -p sdc-gui
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace -- -D warnings
cargo test --workspace
```

CI runs the same on Windows. Tests that need owner data or a GPU are `#[ignore]`d or skip themselves.

## Build from source

Most people should use the [release zip](docs/wiki/Installation.md). Build from source to change the code.

### Requirements

| Requirement | Detail |
|---|---|
| Operating system | Windows, x86-64. The build target is fixed to `x86_64-pc-windows-msvc`. Other platforms are not supported. |
| Rust | Installed through `rustup`. The repository's `rust-toolchain.toml` pins Rust 1.100.1, the MSVC target, and the `clippy` and `rustfmt` components. |
| Minimum Rust version | 1.100 for every workspace crate. |
| C++ compiler | Microsoft Visual C++ Build Tools (MSVC) with C++17 support. The `encoders-sys` crate compiles a small C++ shim, which also holds the ISPC Texture Compressor's BC6H host code. |
| ISPC | Not needed for a normal build. See [ISPC objects](#ispc-objects). |

### Build steps

1. Install the Visual Studio Build Tools with the "Desktop development with C++" workload.
2. Install Rust with `rustup`; `rust-toolchain.toml` in the repository root makes `cargo` fetch the right toolchain, target and components.
3. Clone the repository and build in release mode:

```powershell
git clone https://github.com/Alistra-za/Tessalith.git Tessalith
cd Tessalith
cargo build --release
```

`.cargo/config.toml` sets the build target to `x86_64-pc-windows-msvc` and links the C runtime statically (`+crt-static`), so the programs need no separate Visual C++ redistributable.

The binaries land in the target-specific folder:

```text
target\x86_64-pc-windows-msvc\release\sdc.exe
target\x86_64-pc-windows-msvc\release\tessalith.exe
```

To build only one of them, use `cargo build --release -p sdc` or `cargo build --release -p sdc-gui`. `sdc --version` lists the encoder libraries that were linked in.

`cargo build --release -p sdc-gui --features physics` builds a `tessalith.exe` that also shows SMP hair and cloth in motion in the Meshes view (**Physics** under the 3D frame). It compiles about 80 more C++ files as C++20, needs a processor with AVX2 and FMA to run the physics, and is not in the released program.

### Trying a custom target

Create a `targets` folder beside the executable you run and copy `targets\classic-skyrim.toml` from the repository into it. For `cargo run -p sdc`, look beside the `sdc.exe` Cargo prints, usually in `target\x86_64-pc-windows-msvc\debug\`. Use the same layout beside a test executable or a separate development build. Cargo doesn't install the file and the program only looks beside its own executable.

Engine tests can pass the repository's `targets` folder in `BatchRequest.targets_dir`, as `crates/engine/tests/classic_skyrim.rs` does.

### Workspace layout

| Crate | Role |
|---|---|
| `crates/engine` | The conversion engine: discovery, grouping, config, packing, mips, encoding, validation. |
| `crates/texcore` | The encoder-free base: DDS reader and writer, pixel decoders, colour curves, cube maths, image loading. `engine` and `render3d` build on it. |
| `crates/bcenc` | rgbcx's block encoders in Rust (BC1, BC3, BC4 and BC5); the engine encodes those formats with it. No dependencies; its tests check pinned hashes of rgbcx's output ([Encoder pins](#encoder-pins)). |
| `crates/encoders-sys` | Native encoders: bc7e and the ISPC Texture Compressor (BC6H). |
| `crates/cli` | The `sdc` program. |
| `crates/gui` | The GUI, `tessalith.exe` (Cargo package `sdc-gui`). |
| `crates/render3d` | Direct3D 11 renderer for the GUI's 3D set preview and mesh view. |
| `crates/modscan`, `crates/nif`, `crates/esp`, `crates/vfs`, `crates/pgpsim` | Mod scanning: MO2 resolution, BSA archives, NIF meshes, ESP plugins, PGPatcher simulation. |
| `crates/smp-sim` | SMP hair and cloth physics (Bullet and Faster HDT-SMP), for the feature `physics` of `sdc-gui`. Empty without it. |

### Encoder pins

`bcenc` once compared its output with the C++ rgbcx; that C++ left the build after commit e2423519 (the `bench` branch keeps a copy). Its tests now check FNV-1a hashes of the output, kept as one JSON file per test function under `crates/bcenc/tests/pins/<test file>/` (`crates/bcenc/src/pins/` and `crates/engine/src/pins/` for unit tests, `crates/engine/tests/pins/` and `crates/cli/tests/pins/` for those crates' tests).

- A plain `cargo test -p bcenc -p sdc` (or `-p engine -p sdc`) checks the pins and fails on a changed hash, block count or byte count, a missing key or an unused one, naming the key.
- After a change that alters bytes on purpose, re-pin the tests it changed: set `SDC_ACCEPT_PINS=1` and `SDC_BCENC_PATHS=base,avx2`, leave `SDC_TEST_AVX512` unset, run those tests, and commit the changed files. CI refuses accept mode. The commit message and DECISIONS name the pins that changed ([Note NE](.claude/DECISIONS.md)).
- The long runs are `#[ignore]` (`cargo test --release -p bcenc -p sdc --test bc1 -- --ignored`, likewise `bc1_alpha`, `bc3`, `bc4` and, in the engine, `dds_read`); they check the same pins.
- The corpus suites of `crates/bcenc/tests/corpus.rs` need your own PNGs: set `SDC_BCENC_CORPUS` and, per suite, `SDC_BCENC_CORPUS_HASHES` to a folder of its own, then run each test by `--exact` name (`-- --ignored --exact corpus_bc1_equals_rgbcx --show-output`). A baseline is written with `SDC_ACCEPT_PINS=1` and `SDC_BCENC_CORPUS_COMMIT=<text>`.

### ISPC objects

The bc7e BC7 encoder and the ISPC Texture Compressor are written in ISPC. Building them from source needs the ISPC compiler, so the repository ships them precompiled in `crates/encoders-sys/vendor/ispc-objs/combined`. A normal `cargo build` links those objects and never runs ISPC.

Every vendored file is listed with its SHA-256 hash in `crates/encoders-sys/vendor/SHA256SUMS`. The two ISPC sources are Tessalith's forks of bc7e and of the ISPC Texture Compressor's BC6H encoder, and they are one compile unit: `crates/encoders-sys/vendor/bc7e/bc7e.ispc` includes `crates/encoders-sys/vendor/ispctc/kernel.ispc` at its end. To change either kernel, edit that file in place and rebuild with `tools\regen-ispc.ps1 -Update`. `crates/encoders-sys/vendor/README-VENDOR.md` says where each piece comes from and keeps the history of the retired patch files.

#### Which ISPC path tests run on

The objects hold three ISPC targets: SSE2, AVX2 and AVX-512 (`avx512skx-x16`). ISPC's dispatcher picks the highest one the CPU has; a CPU without AVX2 runs SSE2. BC7 and BC6H bytes differ between the AVX-512 path, the AVX2 path and the SSE2 path.

- Test builds encode on the AVX2 path at most, so tests and pinned hashes give the same result on every machine. `encoders-sys`'s `test-hooks` feature sets this cap, and a plain `cargo build` never turns it on. `cargo build` with `--tests`, `--examples` or `--all-targets` (and `cargo test --release`) does, and leaves a capped `sdc.exe` in the release folder that `tools\package-release.ps1 -NoBuild` would ship. Two CLI tests deliberately spawn a lifted `sdc convert`, so on an AVX-512 machine a default `cargo test` does encode that fixture on the AVX-512 path.
- Set `SDC_TEST_AVX512=1` to lift the cap. Only then are the AVX-512 pins (`level_identity` and `bc6h` in `crates/encoders-sys/tests`) checked, and only on a CPU with AVX-512. `tools\gate.ps1` does this in its `avx512` step.

#### tools\regen-ispc.ps1

Use this script only to check the vendored objects or to change the ISPC sources. It needs one compiler, ISPC 1.32.0, and refuses any other version: that compiler builds every vendored object, and it fixes an AVX-512 miscompile of 1.31.0 (ISPC issue 3891).

```powershell
# Rebuild into a temporary folder and compare with the vendored objects
.\tools\regen-ispc.ps1 -Ispc C:\tools\ispc-1.32.0\bin\ispc.exe

# Rebuild and replace the vendored objects and header
.\tools\regen-ispc.ps1 -Ispc C:\tools\ispc-1.32.0\bin\ispc.exe -Update
```

| Parameter | Default | Meaning |
|---|---|---|
| `-Ispc` | `ispc.exe` (from `PATH`) | Path to the ISPC 1.32.0 compiler. |
| `-Update` | off | Copy the rebuilt objects and header into `vendor\ispc-objs\combined`. |
| `-Ispc512`, `-Bc7eSource`, `-Bc7eOnly` | none | Removed: passing any of them is an error. |

The script compiles `bc7e.ispc`, and with it the included `kernel.ispc`, in one ISPC call for x86-64 Windows with the three targets, from the repository root with a repository-relative path so the output is reproducible. Assertions stay on: the Intel kernel's asserts are live, and `bc7e.ispc` turns its own into no-ops up to the include. The script names the five files it expects (`encoders.obj`, the dispatcher; `encoders_sse2.obj`, `encoders_avx2.obj` and `encoders_avx512skx.obj`, one per target; and the generated header `encoders_ispc.h`) and fails before comparing or copying anything when the build does not produce all five. It reports `MATCH`, `DIFF` or `MISSING` (no vendored copy) for each of them and `EXTRA` for any other file under `vendor\ispc-objs`, and, in verify mode, exits with 0 only when all five report `MATCH` and nothing is extra. `-Update` also exits 0 after it reports `DIFF` or installs a `MISSING` file, once the generated set is complete and nothing is extra; it never deletes a file and refuses while an `EXTRA` file exists (an `ispc-objs` folder spelled in another case counts as one).

#### tools\hash-vendor.ps1

After you change anything under `crates\encoders-sys\vendor`, run `.\tools\hash-vendor.ps1` to rewrite `SHA256SUMS`. It takes no parameters and hashes every file under that folder, hidden ones included, except `SHA256SUMS` itself, so remove stray or untracked files first. The `vendor_manifest` test checks the list both ways, fails on a retired patch path and requires `vendor\ispc-objs` to hold exactly the five files above.

## Conventions

- Licence: GPL-3.0-or-later. By contributing you agree your change is under it. Do not copy code from projects without a compatible licence.
- Design decisions are recorded in [.claude/DECISIONS.md](.claude/DECISIONS.md) as numbered notes. A change that alters behaviour adds or amends a note, and updates the wiki pages it touches.
- Line endings: on Windows, keep git's `core.autocrlf=true` (the Git for Windows default), so the working copy is CRLF. `rustfmt.toml` sets `newline_style = "Native"`, and with an LF working copy `cargo fmt --check` fails.
- Output changes: a change that alters written bytes needs a line in [CHANGELOG.md](CHANGELOG.md) (and [docs/presets-changelog.md](docs/presets-changelog.md) for presets).
- A pub item in `sdc-gui` (or a counter it reads) that only tests use goes behind `#[cfg(feature = "test-hooks")]`; the crate's own dev-dependency turns the feature on for tests, and a release build never does. `encoders-sys` has the same feature: in a test build it keeps BC7 and BC6H on the AVX2 path at most, and `SDC_TEST_AVX512=1` lifts that.
- A new GUI test file, `crates/gui/tests/<name>.rs`, gets its `#[path]` and `mod` lines in `crates/gui/tests/it/main.rs`. That file's header says when a test file needs a `[[test]]` entry in `crates/gui/Cargo.toml` instead.
- No game assets in PRs: no `.dds`, `.nif`, `.bsa`, `.esp` or textures from Skyrim or from mods you do not own. Make small test fixtures yourself.

## Design records

- [.claude/DECISIONS.md](.claude/DECISIONS.md) holds the numbered rulings, [docs/presets-changelog.md](docs/presets-changelog.md) the preset changes, and [docs/research/](docs/research/README.md) the measurements behind the encoder, mip-filter and coverage choices.

## Host plugins

Optional plugins for Photoshop, GIMP 3, Paint.NET and chaiNNer that open and save DDS live on the [`host-plugins` branch](https://github.com/Alistra-za/Tessalith/tree/host-plugins). It gets bug fixes but is not kept in step with the engine.
