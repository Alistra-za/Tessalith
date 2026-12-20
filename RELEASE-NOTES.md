## 3.6.0

- **Big projects edit much faster.** On 10,000 textures a **Format** pick takes about half a second instead of 34 to 50 seconds, and a type change to PBR under a second instead of minutes. The plan that follows takes its usual time.
- **BC6H at Max encodes about 30 % faster**, and the files are the same, so nothing is encoded again.
- **BC7 at Max is closer to the source on `_rmaos`, `_rfaos`, `_m` and generic data.** Maps with opaque alpha gain up to 0.22 dB, and maps that carry data in alpha gain up to 0.17 dB, at about the same speed. Your older Max files stay until you run `sdc convert <project> --recursive --on-existing if-changed --ev --property rmaos --property skin_rfaos --property complex_material --property generic_data` (or **Re-encode every output** in the GUI).
- **Tidier set rows.** The **Format** lists are sorted by bits per pixel and leave out formats a texture can't use, the **Size** list shows the texture's own steps, and slot names drop the file ending ("Normal", not "Normal _n").
- **Safer alpha and Also export.** A swizzle that makes alpha now counts, so RGB8 or BC5 is blocked instead of dropping it silently. A helper that would turn its target into a cubemap fails with the reason. Also export keeps an up-to-date Vanilla file instead of copying the PBR file over it, and stops before copying when the Vanilla manifest can't be read.
- **Fewer surprises when you edit.** Weightings you pick stay set, undo steps are one click each, and edits that touch a shared slot wait for the running plan. **Review** notices a changed helper, cube face or baked normal and asks you to press **Export** again.

Source: https://github.com/Alistra-za/Tessalith/tree/v3.6.0

Full changelog: https://github.com/Alistra-za/Tessalith/blob/main/CHANGELOG.md