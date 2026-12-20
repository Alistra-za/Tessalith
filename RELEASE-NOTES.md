## 3.6.0

- **Bulk edits on big projects are much faster.** On 10,000 textures a **Format** pick takes about half a second instead of 34 to 50 seconds, and a type change to PBR under a second instead of minutes.
- **BC6H at Max takes about 30 % less time**, and the files are the same, so nothing is encoded again.
- **BC7 at Max is closer to the source on `_rmaos`, `_rfaos`, `_m` and generic data.** Opaque maps gain about 0.2 dB on average (0.22 on `_rmaos`, 0.17 on generic data), and maps with data in alpha gain 0.02 to 0.12 dB on held-out images, at about the same speed. I measured `_rfaos` on only 2 images. Older Max files stay until you run `sdc convert <project> --recursive --on-existing if-changed --ev --property rmaos --property skin_rfaos --property complex_material --property generic_data` (or **Re-encode every output** in the GUI).
- **Tidier set rows.** The **Format** lists are sorted by bits per pixel, a texture's own **Format** list leaves out formats it can't use, the **Size** list shows the texture's own steps, and slot names drop the file ending ("Normal", not "Normal _n").
- **Safer alpha and Also export.** A swizzle that makes alpha now counts, so RGB8 or BC5 is blocked instead of dropping it silently. A helper that would turn its target into a cubemap fails with the reason. Also export keeps a Vanilla file you encoded on its own instead of copying the PBR file over it, and stops before copying when the Vanilla manifest can't be read.
- **Fewer surprises when you edit.** BC7 and BC1/BC3 weightings you pick stay set, each on/off click on a set's settings is its own undo step, and edits that touch a shared slot wait for the running plan. **Review** notices a changed alpha helper, cube face or baked normal and asks you to press **Export** again.

Source: https://github.com/Alistra-za/Tessalith/tree/v3.6.0

Full changelog: https://github.com/Alistra-za/Tessalith/blob/main/CHANGELOG.md