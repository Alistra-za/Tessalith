## 3.5.0

- **Re-encode when you're ready.** Outputs from older versions still work, and most are kept as they are. To encode them all with 3.5, run `sdc convert <project> --recursive --on-existing if-changed --ev`. A normal export only writes again what its new settings change, such as newly weighted normals, PBR landscape normals and `cs-max` cutouts.
- **Better mips.** Kaiser no longer leaves halos at hard edges, and it now works on cutouts and blended textures. `cs-max` uses it there. `mips.anti_ringing` does nothing now, so you can delete it. With `mips.alpha_filter` you can pick a filter per alpha type, for example tent on cutouts.
- **Cubemap blur like Community Shaders.** Blur now has the same shape as CS's dynamic cubemaps: about the same contrast as before, with a wider, fainter glow around lights. All four cubemap styles use it.
- **More normal maps get the better BC7.** Vanilla opaque normals and PBR landscape normals now use the direction-aware weights that came in 3.4. PBR landscape normals drop their alpha unless your project keeps it.
- **Smaller archives.** **Archive size** now works on opaque colour BC1 (about 20 % smaller) and opaque BC1 `_rmaos` (about 16 %). Strong saves more on BC7 data maps (6.1 %, was 4.5 %) and normal maps (14.3 %, was 8.6 %), and loses more quality there too. Light and Balanced are unchanged on BC7.
- **Safer exports and easier editing.** If something changed while **Review** was open, **Export** writes nothing and asks you to check the list again. Copy and paste works with other programs, **Copy image** in the 3D view included. **Problems** can mark everything in the filtered list as intended at once, and the bulk **Effort** row works on mixed formats. The set editor's slot rows now have a **Size** dropdown, and offer BC5 and RG8 on the normals of PBR and Advanced Skin sets, unless the normal keeps an alpha, has a Keep base level or is shared with another kind of shader (both need Community Shaders' `dev` build).

Source: https://github.com/Alistra-za/Tessalith/tree/v3.5.0

Full changelog: https://github.com/Alistra-za/Tessalith/blob/main/CHANGELOG.md
