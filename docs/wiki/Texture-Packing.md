# Packing PBR maps and helpers

For modders whose sources come as separate maps (Substance or Blender exports): what packs into which file and channel under each target, and how helper textures fill another output's channel. The names these maps are recognised by are on [Texture types](Texture-Types.md#exporter-names).

## Packing loose maps

- **Raw maps are never their own DDS.** They pack into the layout the target reads.
- **A raw map is read from its red channel.** For a map that keeps its value elsewhere, set [`channels.grayscale_source`](Project-Config-Fields.md#channels).
- **An `_orm`** gives the maps it contains.

### The name of a packed file

A packed file goes beside the set's diffuse, under its name: `armor/iron.png` gives `armor/iron_rmaos.dds`, wherever the raw maps come from. A set without a diffuse uses the name of its first raw map. Renaming the set in the GUI doesn't change it. If `[inputs]` names or moved maps make two packed files read the same `[files]` entry, one fails with [`IN-DUPLICATE`](Diagnostic-Codes.md). Without that entry, both can use the same settings name and keep their own output paths. <!-- D:PY7,TV1 -->

### Community Shaders

`_rmaos` or `_rfaos` is built when the set has a roughness, glossiness, AO or metallic map:

| Channel | Source | Default when missing |
|---|---|---|
| R | roughness, or inverted glossiness | `packing.roughness_default` |
| G | metallic (`_rfaos`: fuzz mask) | 0 |
| B | AO | 1 |
| A | specular | 1 |

`_rfaos` replaces it when you picked **Advanced Skin** as the set's shader, or when a skin fuzz mask fills G: a `_fuzz` or `_sheen` map in a set its other maps or types make skin ([which sets are skin](Texture-Types.md#suffixes)). Under a picked **Advanced Skin** the fuzz map fills G too. In a PBR set the same map is written as the PBR fuzz texture (`<base>_f.dds`), and the set keeps `_rmaos`. <!-- D:JQ1,JQ2 --> The recipe key is [`packing.recipe`](Project-Config-Fields.md#packing).

### Vanilla

A set whose shader is complex material (picked in the GUI, or automatic because the set already has a complex `_m`) builds the complex `_m` from a roughness, glossiness, metallic, height or `_orm` map. An existing `_m` file still wins unless `packing.prefer = "raw"`.

| Channel | Source | Default when missing |
|---|---|---|
| R | environment: metallic, else specular | 0 |
| G | glossiness, or inverted roughness | 128 |
| B | metallic | 0 |
| A | height | 0 |

Any other set gets a BC4 environment `_m`, built from metallic (else specular) only when one exists. Its other raw maps are not used (`PACK-UNUSED-INPUT`).

## Fills, conflicts and sizes

A channel with no source gets the neutral default and a `PACK-DEFAULTED` warning that names the output and the channel. To pick the value yourself, set a fill (0 to 255) on the packed output:

```toml
[files."textures/armor/iron/iron_rmaos"]
packing.fill.metallic = 255     # fully metallic
packing.fill.specular = 128
```

Use the packed output's card in the [set editor](GUI-Set-Editor.md#packed-channel-sources).

- **Packed file and raw maps both present:** the packed file (`iron_rmaos.png`) wins and the raw maps are reported (`PACK-CONFLICT`). `packing.prefer = "raw"` builds from the raw maps instead.
- **Sizes:** sources of one recipe may differ if they share an aspect ratio; each smaller one is enlarged to the largest (`PACK-SOURCE-RESIZED` names it). Different aspect ratios fail the recipe (`PACK-SIZE-MISMATCH`).
- **`packing.enabled = false`** turns that packed output off ([key](Project-Config-Fields.md#packing)).

## Pack a hair flow into its normal

One `foo_n.dds` can hold a hair normal in red and green and its flow in blue and alpha. It needs a Community Shaders version with PR 3538 and a PGPatcher version with PR 905. Neither is released yet.

1. Open a `cs` project with `foo_n.png` and `foo_flow.png` in one set. The set's shader must be **Hair**; the `_flow` usually [picks it](Set-Shaders.md#how-the-shader-is-picked).
2. Select the `_flow`, tick **Helper** and pick the role **Hair flow**. It reads "fills N blue + alpha", and the `_n`'s **Texture type** reads **Hair normal + flow**.
3. Export from the GUI or with [`sdc export`](CLI-Reference.md#sdc-export). You get `foo_n.dds` and `foo_n.json`, and the `_flow` gets no DDS of its own. <!-- D:PP1 -->
4. Delete the `foo_flow.dds` of an earlier export. Tessalith leaves it, and PGPatcher finds it by name when it doesn't have the PR or can't apply the JSON's marker.
5. Install both files and run PGPatcher again.

To go back, untick **Helper** on the `_flow` and export. Install the normal, its JSON and the new `foo_flow.dds`, then run PGPatcher again.

**IMPORTANT** A packed normal needs a mesh marked for it, by the mesh's author or by PGPatcher: any other mesh reads the flow as the normal's blue. After switching either way, install the JSON and run PGPatcher again.

### What the JSON says

It describes the `foo_n.dds` on disk after the export, also when you cancelled or a file failed. <!-- D:PP9,PP10 -->

| `foo_n.dds` | `foo_n.json` |
|---|---|
| Packed | `{"normal_flow": true}` |
| Ordinary, with a separate `foo_flow.dds` | `{"flow_map": "textures\\hair\\foo_flow.dds"}` |
| Ordinary, without a flow, where Tessalith wrote a JSON before | `{"normal_flow": false}` |

- **Tessalith must have exported the DDS files, and nothing may have changed them since.** A normal it didn't write gets no JSON. A `foo_flow.dds` you kept or replaced isn't named: the normal is then treated as one without a flow.
- **Slot 7 and Back Lighting.** When PGPatcher applies `normal_flow: true`, it takes a `_flow` map out of slot 7 and turns Back Lighting off. A mesh whose author already marked it gets no flow map at all. When PGPatcher uses a `flow_map`, it puts that file in slot 7 and turns Back Lighting on, so hair with a back light map there loses it. If PGPatcher can't apply `normal_flow: true`, it falls back to `flow_map` and the `_flow` name match. <!-- D:PP11 -->
- **The flow's path must be plain ASCII.** Otherwise the JSON doesn't name it, and **Export details** says so.
- **You removed the flow?** Delete the old `foo_flow.dds` too: with `false`, PGPatcher still matches it by name. <!-- D:PP11 -->
- **You moved or renamed the export folder?** Delete the old `foo_n.json` before you export without the flow. Tessalith recorded the file under the old folder, so it leaves the JSON as it is and `true` can stay beside an ordinary normal. <!-- D:PP10 -->
- **`false` doesn't remove a flow marker** the mesh's author set.
- **`sdc.exe` packs the flow but writes no JSON** ([CLI reference](CLI-Reference.md#does-the-cli-use-my-gui-edits)).

### What changes in the panels

- **Hair flow** is in the role list only in a `cs` set with the **Hair** shader, or on a file that already has the role. It has no **Read from** and no **Invert**, because it fills two channels. <!-- D:PP4 -->
- On the packed `_n`, **Texture type**, **Alpha**, **Straight alpha** and Channel guard **A** are off, with "Set by foo_flow.png, packed into this texture." on hover. Your own values apply again when you untick. **Normal base level** is fixed. <!-- D:PP6,PP7 -->
- A specular mask in the `_n`'s alpha is replaced (`PACK-ALPHA-REPLACED`), and no other helper can fill that alpha.
- The set preview shows only the normal. A DDS you keep shows as stored. <!-- D:PP8 -->
- **Your `_n` already holds a flow?** Leave **Helper** off and set its type to **Hair normal + flow**.

## Helper textures

A **helper** is a source file that fills a channel of another output in its own set and is never written as its own DDS: the raw maps above, an opacity map, and fuzz or subsurface weight maps you mark by hand.

| Role (`helper.role`) | Suggested target | Also offered |
|---|---|---|
| Opacity (`opacity`) | the colour texture's alpha (`diffuse.a`) | packed channels |
| Specular (`specular`) | `n.a` on a texture of type `normal`, plus the [packed channel for the target](#packing-loose-maps) | other packed channels |
| Fuzz weight, PBR (`fuzzweight`) | the PBR `_f` alpha (`f.a`) | packed channels |
| Subsurface weight, PBR (`subsurfaceweight`) | the PBR `_s` alpha (`s.a`) | packed channels |
| Hair flow (`hairflow`) | blue and alpha of a hair `_n` (`n.ba`): [steps](#pack-a-hair-flow-into-its-normal) | nothing |
| Roughness, glossiness, metallic, AO, height, fuzz mask (skin), `_orm`, curvature, cavity | the packed channels of the tables above | any planned alpha target; the `_cnr` alpha (`cnr.a`, coat roughness) is offered, never suggested |

Fuzz weight, subsurface weight and hair flow have no file-name term: a file is one only when you set its role.

A `_fuzz` or `_sheen` map is a helper only in an Advanced skin set ([Texture types](Texture-Types.md#exporter-names)).

### Which data wins

- A **suggested** helper (role and targets from its name) fills an alpha only when that alpha is empty in the source: none, fully opaque, or one flat value. A colour PNG with a real alpha keeps it, and the helper reads "not used: x.png already has alpha".
- An **assigned** helper (you set its role or targets) always replaces what the channel holds, a PNG's own alpha included.
- Two helpers on one channel: a hair flow wins, then an assigned one beats a suggested one; otherwise the first by path wins and the other reads "`<target>` is filled by `<winner>`".
- A value fill (`packing.fill.*`) applies only when no helper fills the channel.

A `_fuzz` or `_sheen` map that no set reads is not converted. [Problems](GUI-Problems.md#problems-and-notes) lists it under **Notes** as *{file} isn't used: {reason}. Nothing else changes.* <!-- D:JQ28 --> The reasons and their fixes:

| Reason | Fix |
|---|---|
| `the <shader> shader reads no fuzz map` | Pick **Advanced Skin** or a PBR shader for the set, or leave the map out. <!-- D:JQ3 --> |
| `<f file> is the set's PBR fuzz texture (_f)` | Remove one of the two fuzz files: both would be `<base>_f.dds`. The `_f` can be an image or a kept `_f.dds`, but not the file the map itself wrote when you export into the source folder: the map keeps converting to it. <!-- D:JQ4,JQ53 --> |
| `<f file> (<type>) is written at the set's _f path` | Check the file's type, preset rules included, or rename it: a height map called `iron_f.png` writes `iron_f.dds`. A PBR fuzz texture or a kept `_f.dds` in the set is named first. <!-- D:JQ53 --> |
| `the <shader> shader of set <id> reads no fuzz map, and set <id> (<shader> shader) would read it as its fuzz texture, which only the file's own set can convert` | The map is shared between sets. Pick **Advanced Skin** or a PBR shader for the set that holds the file. <!-- D:JQ51 --> |

If a PBR set converts a shared fuzz map, an Advanced Skin set that borrows it gets the default G in `_rfaos` unless it has another mask. If the lending set packs the map, the borrower gets no separate `<base>_f.dds` from it. Check the borrower's note before adding a separate map. It names the lender and the shared file. A filled Fuzz slot needs no extra map. <!-- D:JQ51,TF1 -->

### Alpha targets and sizes

- **Valid alpha targets:** the colour texture's alpha (a `diffuse`, `pbr_albedo` or `skin_albedo` file, never complex grass, UI/sky or landscape), the alpha of a plain `normal` (`n.a`), `pbr_fuzz` (`f.a`), `pbr_subsurface` (`s.a`) and `coat_normal` (`cnr.a`). A target must be planned under the active target: vanilla has no `_f`, `_s`, `_cnr` or `_rmaos`, so a fuzz-weight helper reads "not used: no _f planned under vanilla". Cubemaps and Also export outputs never take a fill.
- **Sizes:** a suggested fill whose helper isn't the target's size is skipped ("512x512, target 1024x1024: sizes differ"). An assigned one with the same aspect ratio is resized like a packed source, so a helper larger than its colour texture makes that texture larger, with a warning (`FILL-COLOUR-UPSCALED`) <!-- D:NS18 -->; another aspect ratio fails the target with `PACK-SIZE-MISMATCH`.

The fill happens before analysis, so alpha policy, format choice and coverage mips see the filled alpha. A diffuse that would be BC1 can move to an alpha format.

### Helper settings

Every control writes the helper file's own `[files]` entry in `sdc.toml` as one undo step and plans the folder again.

| GUI control | Key | Effect |
|---|---|---|
| **Role** | `helper.role` | What the file is. Unticking **Helper** (`"none"`) makes it an ordinary texture again. Any other role makes it a helper even when its name says otherwise. Picking the guessed role also writes it, so it counts as set by hand. **Reset** goes back to the name's guess. |
| **Fills** and **Add target** | `helper.fills` | One line per channel the helper fills, each with a **✕**. **Add target** lists what the engine would accept in this set. If adding a target would cost a fuzz map its automatic green channel, Tessalith picks `_rfaos` to keep both. Undo takes both edits back. <!-- D:TJ3 --> Once you edit the list it is yours; removing the last target reads "not used: no targets chosen". **Reset** returns to the suggestion. So does a **Role** change to or from **Hair flow**, unless the list stands in a `[files]` entry that another file shares: that list stays, and the new role may not fit it. <!-- D:PP7 --> |
| **Read from** | `helper.read` | `r`, `g`, `b`, `a` or `luma` (Rec. 709). **Auto (R)** removes the key. For a mask stored in another channel. |
| **Invert** | `helper.invert` | One minus the value. In a packed channel it flips on top of the recipe's own conversion. |

- **Gloss maps:** give the file the role *Glossiness* and leave **Invert** off, because packing already turns gloss into roughness. An alpha fill converts nothing, so there Invert is the only flip.
- **`_cnr` alpha:** add it yourself if your roughness map is meant for the coat.
- **A file with a role and no known suffix** (`iron_mask.png`) joins the set `iron`, its name without the last `_part`, when that set exists.
- **Without the GUI:** `helper.role = "opacity"` on the file's `[files]` entry ([keys](Project-Config.md#files)). On the command line: [CLI reference](CLI-Reference.md#packing-and-helpers-from-the-command-line).

### In the GUI

Under the tiles, the Textures column has a **Helpers (n)** group, one compact row per helper. <!-- D:FB12 --> A row shows **→ targets** or **not used**; hover for the reason. A role you set shows as an amber **✎** chip. Tick **Helper** under any tile's **Texture type** and pick a role to turn that texture into a helper. The set card's channel rows edit the same `helper.fills` ([Set editor](GUI-Set-Editor.md#packed-channel-sources)).

![The panel of a helper texture.](../img/gui/Texture-Packing/helper-panel.png)

A helper that fills nothing is reported (`PACK-UNUSED-INPUT`, or `IN-PACKING-INPUT` with packing off), never a failure. The next re-run re-encodes an output when its helper, or the helper's read or invert, changes.

## Variance and gloss bake

On `cs`, the red channel of an `_rmaos` or `_rfaos` can gain roughness where normal directions vary across a smaller mip. Tessalith uses each texel's direction after resizing, before fitting the normal to the roughness map, so short normals that all point the same way add none. Mip 0 keeps its authored roughness. A `_cnr` bakes its own directions into its coat roughness (alpha), whose mips [average like `_rmaos` red](Texture-Types.md#how-grey-channels-shrink). <!-- D:HD1,LA3 -->

### Turning it on or off

Select the texture that is baked into, open its **Normal map** group and set **Variance bake** (`mips.variance_bake`). It is on for `_rmaos`, `_rfaos` and `_cnr`, and off for a complex `_m`. No other type has it. To bake an `_m`'s gloss without the GUI: <!-- D:PU1 -->

```toml
[files."textures/clutter/wall_m.png"]
mips.variance_bake = true
```

Notice: the key goes on the `_m`, not on the `_n`. One `_n` can feed several textures, so each has its own switch. A shared roughness map follows the switch on the map itself, not on the sets that use it. <!-- D:PU1 -->

**Bake limit** (`mips.bake_clamp`), the row below, sets how strongly the bake can raise roughness: lower it to keep bumpy areas shinier. It sits on the same texture ([values](Project-Config-Fields.md#mipmaps)). <!-- D:PS4 --> On a very bumpy texture you can try 0.5; higher does almost nothing more. <!-- D:PU10 --> The row says why when the bake is off or finds no normal map.

### Which normal it reads

Tessalith looks for a `pbr_normal` first under any shader. A chosen or automatic PBR, PBR Grass or PBR Landscape shader can then use a plain `normal`, followed by a `landscape_normal`. Advanced Skin can use a plain normal too. It flags a landscape normal as an extra map and leaves the roughness unbaked if that is its only normal. Ties within a type go to the first source path in sort order. <!-- D:JS2 -->

When you borrow a Normal slot, the bake takes the highest-priority normal in the other set that your set’s shader accepts. So the slot can show that set’s landscape normal while your PBR roughness bakes from its plain normal. If the other set borrows its Normal slot too, the bake reads the set that one borrows from. <!-- D:JS2,NS15 -->

- **Include both inputs in the batch.** A decided normal and a writable linear roughness map with smaller mips can bake. DDS inputs skip the bake, except a re-encoded `_cnr`, which reads its own directions. A shared roughness map bakes once if every set uses the same eligible normal, including a borrowed one. Otherwise its mips skip the bake and **Problems** explains why. <!-- D:LE1 --> With `mips.levels = "none"` the roughness has no smaller mips to bake. Different sizes or shapes work. See [companion diagnostics](Diagnostic-Codes.md#sets-and-suggestions) for a missing input. <!-- D:HD2,HD5 -->
- **Complex `_m` gloss.** This bake works on either target and reads only the set's own plain `_n`, never a borrowed one. In each smaller mip, the `_m`'s green falls where the normal map is bumpy, as in the roughness bake. Elsewhere it keeps its [average without a bake](Texture-Types.md#how-grey-channels-shrink). There, a chain cut short by `mips.levels` keeps the plain gloss average in its last level, since that is its smallest mip. Mip 0 keeps its gloss. <!-- D:CL40 -->
