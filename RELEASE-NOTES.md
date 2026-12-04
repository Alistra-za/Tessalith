## Unreleased

- **Writing BC3 without alpha is now illegal.** A BC3 texture with its alpha removed is written as BC1, at half the DDS payload size. To pick this up from the original source, run `sdc convert <project> --recursive --on-existing if-changed`.
- **Skyrim SE BSAs and LZ4-optimised RDO.**
  - Open a BSA in **Archives** to see what's inside and extract the files you select, or use `sdc bsa list` and `sdc bsa extract`. Pack a whole mod folder with **Archives > Create** or `sdc bsa create`, with rules for files you want to keep loose and an optional blank loader plugin. For just your exported textures, use **Pack…** or `sdc pack`.
  - Compressed archives are filled up to the size cap by their compressed size, not their source size.
  - Large entries use independent LZ4 blocks. That makes them about 3 % larger, but native decompression is about 10 % faster, and more with any mod that adds multithreaded decompression.
  - **Archive size** in **Settings** (RDO, off by default) makes textures compress about 5-30 % smaller with LZ4. Don't turn it on if you don't write a compressed archive: it is a lot slower and by nature lowers quality. The DDS files stay the same size and use the same GPU memory.
- **Community Shaders presets.** **Standard** uses BC1 for opaque PBR albedo and opaque `_rmaos`, and shrinks several companion maps. **Max** uses the highest encoder searches and can pick BC6H for smooth 16-bit colour. **Quality** stays the default.
- **BC6H Max.** Against the default, MaxValue gains 0.44 dB RGB PSNR (+0.11 and +0.61 SSIMULACRA2 on the two sRGB sets) for 5.5x the encode time, and MaxPeak gains 0.36 dB mPSNR on HDR and cuts peak-texel failures from 22 to 16 for 21.3x (16-thread Ryzen 7 9800X3D).

Full changelog: https://github.com/Alistra-za/Tessalith/blob/main/CHANGELOG.md
