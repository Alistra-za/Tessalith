## 3.4.0

- **BC6H Max is better, and its search runs faster.** Each 4x4 block first tries other modes and partitions, so every test image decodes closer to its source than with 3.3's Max: on average +0.13 dB on 115 sRGB-encoded images and +0.08 dB on 18 HDR images. The search now runs in Tessalith's ISPC kernel, which cut the old search's time by 17-31 %, so the better Max takes about 3.1x 3.3's Max time on in-range colour and 1.4x on HDR. To re-encode your Max BC6H outputs, run `sdc convert <project> --recursive --on-existing if-changed --ev --property bc6h_uf16`.
- **Fewer effort levels.** BC7 and BC6H share Fast, Default and Max, and a project that uses Ultra fast keeps it. Old values still load: `veryslow`, `slowest` and `slow` as Default, `veryfast` and `basic` as Fast. Default outputs keep their bytes, except the normal maps below.
- **Archives page redesign.** One Extract button that says what it writes, a result band that doesn't lock the page, a sortable table with keyboard keys and your recent archives on the empty page. Create counts your folder before you run it and asks about existing archives in a clearer panel.
- **Better normal maps for Community Shaders.** BC7 normal maps without alpha weigh each block's channels by how much its directions disagree. Every test input decodes closer (by 0.19-0.39 dB per measured case), for at most 1.09x the time. To re-encode your older BC7 outputs, run `sdc convert . --recursive --on-existing if-changed --ev --property bc7`. You can also pick BC5 for PBR normals, but only Community Shaders builds with PR 3385 read it (older builds render it dark); the presets still write BC7.
- **PGPatcher 2.5.0 and XPMF 0.9.0.** PGPatcher 2.5.0 removed the `cubemap` and `lock_cubemap` keys: opening a project drops them, and the next Save writes it without them. XPMF landscape profiles get **Material UV scale** and **Detail UV scale** rows.

Source: https://github.com/Alistra-za/Tessalith/tree/v3.4.0

Full changelog: https://github.com/Alistra-za/Tessalith/blob/main/CHANGELOG.md
