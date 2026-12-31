## 3.8.0

- **`sdc export` and the new `sdc status` replace `sdc convert` and `sdc inspect`.** They use your project's sets and your mod scan, as the window does. Export only some files, change settings for one run, or compress loose pictures with `--manual`. Status shows failed textures, open questions, clashes and which files need work. The two old commands still work and go in 4.0, so switch your scripts when you can. Keep `tessalith.exe` beside `sdc.exe`, because export and status need it.
- **Keep the paint in transparent areas.** Tessalith fills fully transparent pixels with nearby colour, so edges stay clean. Tick **Keep hidden colour** on a cutout or blend texture if another mesh uses that area without transparency.
- **New format L16** for 16-bit grey textures such as Community Shaders terrain heightmaps.
- **Large projects respond faster,** and new or changed textures are read in about a quarter less time.
- **More than a hundred fixes,** most of them in Undo, crash recovery, Review and what happens after a failed plan.
- **After you update:** the first open of a project analyses your sources once more.

Source: https://github.com/Alistra-za/Tessalith/tree/v3.8.0

Full changelog: https://github.com/Alistra-za/Tessalith/blob/main/CHANGELOG.md
