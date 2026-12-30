## 3.7.1

- **If you use both Pack and Create, update.** Since 3.3.0, packing and creating under one name into one folder could delete or silently replace each other's archives: `sdc pack` or **Pack…** removed the `<Name>.bsa` with your meshes and scripts, and Create could remove the textures archive. No copy was kept. Check that your archives are all there and build a missing one again from its source.
- **Now neither touches the other's archives without your consent.** `sdc pack` stops, and **Pack…** asks or refuses, before replacing an archive that Create wrote. Create still asks before it replaces anything, and `--overwrite` is your yes. A loader plugin stays while an archive needs it. Archives from an earlier version are never removed, and a warning names them. Pack still replaces an old one that holds only `.dds` files under `textures\`, and says so.
- **Don't go back to an older version in the same folder.** 3.7.0 and older can't read the new pack record in `_sdc`, so they refuse to pack or create under that name there. Your archives stay as they are.
- **Nothing else changed.** Your textures aren't analysed or exported again.

Source: https://github.com/Alistra-za/Tessalith/tree/v3.7.1

Full changelog: https://github.com/Alistra-za/Tessalith/blob/main/CHANGELOG.md
