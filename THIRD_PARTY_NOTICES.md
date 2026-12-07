# Third-party notices

Tessalith (`tessalith.exe`, the GUI, and `sdc.exe`, the command line) is GPL-3.0-or-later (see `LICENSE`).

The licences of the Rust crates compiled into the two executables, with their texts, are in `THIRD_PARTY_LICENSES.md` (generated). Regenerate with
`cargo about generate --frozen --workspace -c about.toml about.hbs -o THIRD_PARTY_LICENSES.md` (needs `cargo install cargo-about --locked --features cli`).
Where a crate offers a choice of licences, `about.toml` records the choice: MIT where offered; Apache-2.0 for `self_cell`, `moxcms` and `pxfm`. `self_cell`'s other option, GPL-2.0-only, is not compatible with GPL-3.0-or-later and is not used. The embedded fonts' licences (Ubuntu Font Licence 1.0; the crate also names SIL OFL 1.1, for a font not compiled in) are font licences; the owner ruled on shipping them in Note JM.

## Shipped in the executables (non-crate components)

- **BC7 encoder (bc7e fork).** Derived from Binomial LLC's bc7e in bc7enc_rdo at `b9438627eef73a1157e84201b6fa6eb2ffd6d9f0`. The original material is under Apache License 2.0 (`LICENSES/Apache-2.0-bc7e.txt`). Tessalith distributes its modified fork under GPL-3.0-or-later (fork notice at the top of `crates/encoders-sys/vendor/bc7e/bc7e.ispc`; history in `crates/encoders-sys/vendor/README-VENDOR.md`).
  - Source: Copyright (C) 2018-2020 Binomial LLC, All rights reserved. Apache 2.0 license - see LICENSE.
  - Distribution: bc7e.ispc uses the Apache 2.0 license and is Copyright (C) 2018-2021 Binomial LLC.
  - Thanks to ArasP for the determinism fix.
- **rgbcx** (bc7enc_rdo commit b943862), Richard Geldreich, Jr., MIT or Public Domain (Unlicense); Tessalith uses MIT (`LICENSES/bc7enc_rdo-LICENSE.txt`).
  The `bcenc` crate (BC1, BC3, BC4 and BC5 encoders) and `texcore` (the BC1 decoder) are Rust ports of it, with the patches recorded in `crates/encoders-sys/vendor/README-VENDOR.md`. The C++ source is no longer built or shipped.
- **BC6H encoder (Intel ISPC Texture Compressor fork).** Derived from `79ddbc9`. The original material is under MIT (`LICENSES/ISPCTextureCompressor-license.txt`). Tessalith distributes its modified fork under GPL-3.0-or-later (fork notices in `crates/encoders-sys/vendor/ispctc/kernel.ispc` and `ispc_texcomp.h`, and above the host code moved into `crates/encoders-sys/shim/sdc_shim.cpp`).
  - ISPC kernel: Copyright (c) 2016, Intel Corporation
  - Retained host header: Copyright (c) 2016-2019, Intel Corporation
  - Host implementation moved into the Tessalith shim: Copyright (c) 2016-2019, Intel Corporation
  - Distribution licence: Copyright 2017 Intel Corporation
- The BC7 and BC6H objects were compiled with Intel ISPC 1.32.0 (a BSD-3-Clause compiler).
- **liblz4** 1.11.1 (vendored in `crates/lz4f`, compiled into `vfs` to read and write BSA archives), Copyright (c) 2011-2020 Yann Collet, BSD-2-Clause (`LICENSES/BSD-2-Clause-lz4.txt`). Only the library is compiled; upstream's programs directory (GPLv2) is not.
- **PGPatcher JSON schemas** `crates/gui/assets/pbr.schema.json` and `crates/gui/assets/complex_material.schema.json` (https://github.com/hakasapl/PGPatcher, (c) hakasapl and contributors, GPL-3.0), vendored unmodified and embedded in the GUI to validate exported JSON. `pbr.schema.json` is the file at release 2.5.0 (`c72cfc6`; its schema change is feature merge `cab98634b`); `complex_material.schema.json` is upstream commit 0176567 and is unchanged at 2.5.0.
- **XPMF profile schema** `crates/gui/assets/xpmf_profile.schema.json` (https://github.com/hakasapl/xpmf, (c) hakasapl, GPL-3.0 with modding exception), vendored unmodified and embedded in the GUI to validate exported XPMF profiles; upstream 0.9.0, commit 348df5b9a.
- **PBR landscape template values** in `crates/gui/assets/cs_pbr_templates.json`: values by Faultier (see `docs/CREDITS.md`). Used with Faultier's permission; no licence attached.
- **Community Shaders HLSL** `crates/render3d/shaders/cs/` (CS 1.9.0 (AIO build 2026-10-03), from jiayev's development fork https://github.com/jiayev/skyrim-community-shaders of https://github.com/community-shaders/skyrim-community-shaders), the 57 shader files in the include closure of `Lighting.hlsl`, `DeferredCompositeCS.hlsl` and `DynamicCubemaps/SpecularIrradianceCS.hlsl`, plus CS's `SettingsDefault.json`. Copied unchanged by `tools/cs-bundle.py` and embedded in the GUI for the 3D preview. Its licences, checked 2026-11-06, are compatible with GPL-3.0-or-later except where the Luma Framework row says otherwise:
  - Community Shaders, Copyright (c) 2022 Ilya Perapechka, MIT (`LICENSES/CommunityShaders-LICENSE-MIT.txt`).
  - `Common/Color.hlsli`: Copyright 2019 Google LLC, Apache-2.0 (the Apache-2.0 text is `LICENSES/Apache-2.0-bc7e.txt`).
  - `Common/Color.hlsli`: code adapted from Luma Framework (https://github.com/Filoppi/Luma-Framework), Copyright (c) 2024+ Filippo Tarpini, under Luma's "Custom MIT License": the MIT text below plus this addendum: "Any reuse of this code shall include the names of the authors or of the project. Commercial usage is possible but only after asking permission to the authors." The comment in `Color.hlsli` calls it MIT. Its compatibility with GPL-3.0-or-later has not been confirmed with the author.
  - `DynamicCubemaps/SpecularIrradianceCS.hlsl`: Copyright (c) 2017-2018 Michał Siejak, MIT, adapted from `data/shaders/hlsl/spmap.hlsl` in https://github.com/Nadrin/PBR (licence in that repository's `COPYING.txt`). The shader's header names no licence; it has the same copyright line and header as that file.
  - `WetnessEffects/WetnessEffects.hlsli`: BelmuTM, Noble (https://github.com/BelmuTM/Noble), GPL-3.0 (`LICENSE`, Tessalith's own licence text).
  - `WetnessEffects/optimized-ggx.hlsli`: John Hable, Unlicense (`LICENSES/Unlicense-optimized-ggx.txt`).
  - `Common/Spherical Harmonics/`: Copyright (c) 2018 SebH, MIT (`LICENSES/SphericalHarmonics-SebH-LICENSE-MIT.txt`).

  The MIT text for Siejak (Nadrin/PBR) and Tarpini (Luma Framework, with the addendum above), whose repositories' licence files are not in this repository:

  > Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:
  >
  > The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.
  >
  > THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
- The icons (`tessalith.ico`, `tessalith-256.png`, `sdc.ico`), the emblem (`docs/assets/tessalith-emblem.png`) and the shader `preview.wgsl` are Tessalith's own; the icon and emblem art was made by the project author.

Tessalith uses the system fonts at run time (on Windows: Segoe UI, Segoe UI Symbol, Segoe UI Emoji and Consolas, and whatever font Windows picks for characters they lack). When no usual font is found it uses fonts built into tessalith.exe from egui: Ubuntu Light (Ubuntu Font Licence 1.0, LICENSES/Ubuntu-Font-Licence-1.0.txt), Hack (MIT and the Bitstream Vera licence, LICENSES/Hack-Regular-LICENSE.txt) and egui-icons (MIT, LICENSES/egui-icons-emoji-icon-font-MIT.txt).

## Repository only (not in the executables)

- `crates/nif/tests/fixtures/*.nif`: test NIF files from nifly (https://github.com/ousnius/nifly, `tests/expected`), GPL-3.0 per `crates/nif/tests/fixtures/README.md`. Only tests read them; no shipped code embeds them.
- The `nif`, `pgpsim` and `render3d` sources cite nifly and PGPatcher source files and behaviour in comments as the reference they follow.
- The projects credited in `docs/CREDITS.md` for ideas only (AlphaBloom, TruePBR-Manager) contribute no code or files.
