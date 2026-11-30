## 3.2.0

- **Faster Kaiser mips:** about 2.2 times as fast on one thread and 3.8 times as fast across six.
- **Faster, better BC6H** (HDR sky and PBR emissive): about 1.8 times as fast at the default effort, and closer to the source on every real HDR image I tested.
- **Better BC7**, against 3.1 at the default effort: opaque colour +0.09 dB, `_rmaos` +0.13 dB (+0.34 with specular in alpha), complex `_m` +0.10 dB, normal maps +0.06 dB, PBR normals +0.66 dB, model-space normals +0.14 dB.
- **BC7 encode time:** colour takes about 5 % longer. Packed maps such as `_rmaos` take about 22 % longer, mostly from the channel guard that keeps their flat metal and mask areas at exactly 0 or 255.
- **Channel guard** (BC7, in the texture panel): tick a channel, and its areas of pure 0 or 255 stay exactly 0 or 255 after compression wherever BC7 can manage it. Without it BC7 can turn a 0 into 8, so a non-metal area picks up a little metal or a transparent area shows a faint ghost. `_rmaos` and `_rfaos` guard G (metal) by default, and complex `_m` guards A and G. The old **Exact opaque alpha** is now the guard's **A**, and its key `alpha.exact_opaque` still works.
- **New mip settings** that leave default output unchanged: anti-ringing, automatic edge mode, Kaiser width and cutout coverage ranking. Kaiser also works on in-range HDR (BC6H, RGBA16F); brighter images fall back to tent and say so with `CFG-FILTER-RANGE`.
- **3D preview:** load your own `.hdr` as background and light (the bundled studio HDRI is gone), the sun and point light cast shadows, and a new **Gradient** background has a floor that catches them.
- **GUI:** the texture panel opens on what you need and keeps the rest in groups it remembers. The bulk panel's **Green** row sets the convention of all selected normal maps at once.
- **Also:** BSA archives read about 30 % faster, and a new DDS at a path of 260 characters or more is written instead of failing.

Full changelog: https://github.com/Alistra-za/Tessalith/blob/main/CHANGELOG.md
