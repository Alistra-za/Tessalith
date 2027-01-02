# Presets and targets

For anyone choosing which renderer the textures are for and which bundle of settings to use. Every conversion has exactly one target and one preset.

## Which target

| Target | Id | What it allows |
|---|---|---|
| Community Shaders | `cs` | Everything: TruePBR materials, Advanced skin, `_SRGB` tags on PBR colour maps, BC6H and RGBA16F for HDR data, every built-in set shader. The default. |
| Vanilla | `vanilla` | Bethesda shaders, plus the complex-material `_m` and complex grass. No `_SRGB`, no BC6H, no PBR. |

The project's `sdc.toml` (**Mode** in the window) takes priority over the [user config](Project-Config.md#where-the-files-are), then the preset's own target, then `cs`. On the [command line](CLI-Reference.md#target-and-preset-from-the-command-line), `--target` wins.

Your choice affects [types and colour tags](Texture-Types.md#types-what-each-file-becomes), [packing](Texture-Packing.md) and [shaders](Set-Shaders.md#which-maps-each-shader-needs).

## Custom targets

In **Settings**, pick **Classic Skyrim** under **Mode** and **vanilla-quality** under **Preset**, then **Save**. To keep that choice in `sdc.toml`, put these lines above the first table.

```toml
target = "classic-skyrim"
preset = "vanilla-quality"
```

Nobody has tried these exports in Classic Skyrim yet. <!-- D:XE16 -->

### Write a target for your game setup

In `targets` beside `tessalith.exe` and `sdc.exe`, copy `classic-skyrim.toml` to `my-game.toml`. Updates replace only `classic-skyrim.toml`. Edit your copy, reload the project and pick its name under **Mode**. <!-- D:XE16 -->

```toml
schema_version = 1
name = "Classic Skyrim"
based_on = "vanilla"
newest_format = "bc3"
```

Keep all four keys. Give `name` a display name and set `based_on` to `vanilla` or `cs`. Use a preset for that base. Choose the newest block format your game reads. <!-- D:XE3 -->

| `newest_format` | What the game can read |
|---|---|
| `"bc3"` | BC1, BC3, RGBA8, RGB8 and R8 as L8. Legacy headers only. |
| `"bc5"` | All of those plus BC4, BC5, L16 and RG8. DX10 headers are allowed. |
| `"bc7"` | Adds BC7. Choose this if the game reads BC7 but can't read HDR textures. |
| `"bc6h"` | Adds BC6H and RGBA16F, for `cs` only. |

Community Shaders needs at least `"bc5"` because PBR colour needs an sRGB tag in a DX10 header. Complex grass needs BC7. <!-- D:XE4 -->

Tessalith replaces unsupported preset formats. For Classic Skyrim, BC7 becomes BC1 when the export drops alpha and BC3 when it keeps alpha. For blocky normals try `format = "rgba8"`. <!-- D:XE6 -->

Below `"bc6h"`, an HDR preset uses BC7 where available, otherwise BC1, BC3 or RGBA8. Highlights above 1 clip to 1. Tessalith warns you with `LOSS-CLAMP-HDR` and writes the file. <!-- D:XE10 -->

A format or header you set by hand above the limit blocks that texture. Remove the setting or pick an allowed value. `--allow` can't lift this block. <!-- D:XE7 -->

Use a unique Windows file name (case ignored, `cs` and `vanilla` reserved). Limit the file to 1 MiB. Missing, extra or invalid settings break the file. A missing or broken target blocks export only if selected. Fix it and click **Reload** in **Problems** or rerun the command. <!-- D:XE17 -->

Both the window and `sdc export` skip **Also export** because its copies could use unsupported formats. Your settings apply again under `cs`. <!-- D:XE8,XE17 -->

### Add a shader group

Paste this at the end of `targets\my-game.toml` and reload the project. **Stone** pairs `rock.png` with `rock_detailp.png`. `rock_m.png` is optional.

```toml
[[group]]
id = "stone"
name = "Stone"
slots = [
    { suffix = "",         type = "diffuse", required = true },
    { suffix = "_detailp", type = "gray",    required = true },
    { suffix = "_m",       type = "gray" }
]
```

| Key | What to enter |
|---|---|
| `id` | 1 to 64 characters (`a-z`, `0-9`, `_`, `-`). Start with a lowercase letter. Use a unique id per target. Built-in shader ids are reserved. <!-- D:XG6 --> |
| `name` | A nonblank name for the **Shader** menu. <!-- D:XG6 --> |
| `slots` | Maps in card order. At least one needs `required = true`. <!-- D:XG6 --> |
| `suffix` | `""` for the bare file alone (`rock.png`), or `_` followed by one or more ASCII letters, digits or underscores. Unique within the group regardless of case. <!-- D:XG5 --> |
| `type` | Any [texture type](Texture-Types.md#types-what-each-file-becomes) the target allows. Slots can share a type. <!-- D:XG4,XG6 --> |
| `required` | `true` or `false` (default). <!-- D:XG6 --> |

**Auto** needs an ending no built-in rule knows, like `_detailp`. Exactly one group must fit every map, including kept DDS files, with all required slots filled. Tessalith only joins whole sets automatically. <!-- D:XG1,XG4 -->

You can pick a group for any set under **Shader**. Do this if two groups fit or two sets need the same file. A missing required map gives a warning and export continues. If two files fill one slot, move or exclude one to unblock the other. <!-- D:XG1,XG3,XG4 -->

Inside a group, the slot decides what an ending means. In **Stone**, `rock_m.png` is a plain grey map, not an environment mask. Tessalith uses the group's longest matching ending and keeps your spelling on export. A manual type or an `sdc.toml` rule takes priority. If a slot says "Grey map (_m) as Environment mask", the file still has an older type: select it and pick the group's type. <!-- D:XG2,XG5,XG7,XG13 -->

Groups use file endings instead of numbered Skyrim slots. There's no borrowing, mesh lookup, 3D preview or JSON export. You can still preview individual textures. Saved Skyrim settings stay in `sdc-project.toml` and apply again with a built-in shader. <!-- D:XG10 -->

### Add your own map types

To pack three images into `rock_detailp.dds`, create two files beside the programs.

**1.** Save this as `types\rock-detail.toml`. The file name supplies the id, `rock-detail`. Use 1 to 64 letters (`a-z`), digits, underscores or hyphens, starting with a letter. Avoid built-in names and reserved words. <!-- D:XI3,XI4 -->

```toml
schema_version = 1
name = "Rock detail"
layout = "normal_ag"
format = "bc7"
weights = [1, 4, 1, 4]
variance_bake = true

[normal]
from = "_detailnormal"

[r]
kind = "data"
from = "_colormult"

[b]
kind = "roughness"
from = "_roughnessmult"
neutral = 128
```

**2.** Save this as `targets\layers.toml`.

```toml
schema_version = 1
name = "Layers"
based_on = "vanilla"
newest_format = "bc7"

[[group]]
id = "layers"
name = "Layers"
slots = [{ suffix = "_detailp", type = "rock-detail", required = true }]
```

**3.** Put `rock_colormult.png`, `rock_roughnessmult.png` and `rock_detailnormal.png` together. Export in **Layers** mode with the **vanilla-quality** preset. A ready-made `rock_detailp.png` or `rock_detailp.dds` takes priority over the loose images. Picking **Rock detail** under **Your types** on a single texture never gathers other files. <!-- D:XI14 -->

| `layout` | Tables to include |
|---|---|
| `values` | One or more of `[r]`, `[g]`, `[b]`, `[a]`. |
| `normal_rgb` | `[normal]` in RGB, optional `[a]`. |
| `normal_ag` | `[normal]` with X in A and Y in G, optional `[r]` and `[b]`. <!-- D:XI10 --> |
| `two_vectors` | `[rg]` and `[ba]`, each with `kind` set to `"normal"` or `"direction"`. <!-- D:XI11 --> |

Give each single channel a `kind`. Use `data`, `height` or `opacity` for plain values, `metallic` to protect black and white, or `roughness` or `gloss` to average roughness squared. All channels hold linear data from 0 to 1. Choose a `format` that stores every channel you use. <!-- D:XI7,XI12 -->

- `from` gives the file ending. Use greyscale for single channels (Tessalith reads red), RGB for normals and RG for directions. Loose images can differ in size but need the same proportions. Tessalith ignores their alpha. <!-- D:XI15 -->
- `neutral` fills a missing single channel with a byte from 0 to 255. Here a missing `rock_roughnessmult.png` gives blue 128 and a warning. Once packing starts, any missing input without a fallback blocks that output. <!-- D:XI19 -->
- `weights` gives BC7 the relative importance of R, G, B and A. Use whole numbers from 1 to 65535. The default is equal weights. <!-- D:XI8 -->
- `variance_bake` defaults to `false`. Turn it on to roughen small mips where normals vary. It needs a roughness or gloss channel and uses the map's own normal or the set's single normal. <!-- D:XI9 -->

Check **Problems** for the file, line and fix. A broken type blocks targets that name it and textures that need it. Fix the file and return to the window to reload. <!-- D:XI5,XI22 -->

### Add an extra map beside a built-in shader

Append this to `targets\my-game.toml`. With that mode selected, put `wall_coatpack.png` beside `wall.png`, or use `wall_colormult.png`, `wall_roughnessmult.png` and `wall_detailnormal.png`.

```toml
[[extra]]
suffix = "_coatpack"
type = "rock-detail"
```

Use a unique ending outside the built-in ones. Extras are optional and apply only to sets outside groups. Tessalith writes `wall_coatpack.dds`. Your mod has to make the game use it. The extra has no JSON entry and no 3D preview. <!-- D:XI16,XI17,XI18 -->

## Built-in presets

| Id | Target | What it does |
|---|---|---|
| `cs-quality` | `cs` | The default. Community Shaders including TruePBR; BC6H for HDR emissive. Adds nothing to the base defaults. |
| `cs-compact` | `cs` | Smaller files: BC1 for opaque colour maps at full size, other maps at half size, BC4/BC5 search radius `fast`. |
| `cs-standard` | `cs` | Between `cs-quality` and `cs-compact`. An opaque PBR albedo is perceptual BC1; opaque means what it means in `cs-compact` (no alpha, alpha at or near 255, or varying alpha that its meshes, or a file-level `alpha.policy = "remove"`, drop). An `_rmaos` with no alpha channel, or alpha 255 on every texel, is channel-weighted BC1; any other `_rmaos` stays BC7 and keeps its alpha as specular. `_rmaos`, `_s`, `_f` and `_cnr` shrink to half the albedo's size, but not below 512 on the larger side, and a smaller map is never enlarged. Every other map is as in `cs-quality`. <!-- D:NC8 --> |
| `cs-max` | `cs` | The highest [encoder searches](Project-Config-Fields.md#encoder). On 16-bit and float colour, compares BC7 with BC6H on a sample and keeps the closer one. [Which maps qualify](Texture-Types.md#when-to-use-bc6h-for-colour). Cubemaps and 8-bit maps keep their `cs-quality` formats. Kaiser mips where allowed, including cutouts and blends, box elsewhere, tent for BC6H above 1. <!-- D:NC9,XJ1 --> |
| `vanilla-quality` | `vanilla` | Bethesda shaders. No `_SRGB`, no BC6H. `diffuse` and `glow` use perceptual encoding in BC1, BC3 and BC7. <!-- D:FM43 --> |
| `vanilla-compact` | `vanilla` | The vanilla version of `cs-compact`, with perceptual BC1. |
| `fast-preview` | none (uses the batch target) | Fast on all three [encoder settings](Project-Config-Fields.md#encoder), with PSNR validation on the smallest mip only. <!-- D:HY17 --> |

The preset is chosen from the first of these that is set:

1. `preset` in the project `sdc.toml` (the header's **Preset** menu writes this; it lists the presets of the current Mode).
2. `preset` in the user config.
3. The default for the target: `cs-quality` or `vanilla-quality`.

The first **Preset** row shows the target default once, for example **cs-quality · default**. Pick it to clear the project's override. <!-- D:JY16 -->

Every built-in preset inherits the `interface` and `sky` mip exclusions: any file under an `interface` or `sky` folder of its path in the game gets `mips.levels = "none"`; a folder of that name above `textures` does not count.

## Making your own preset in the GUI

**Presets…** (the last entry of the header's **Preset** menu) opens the creator in the current view on the project's preset or the target default. If you already have a draft, it stays open. <!-- D:JY15,JY16 --> It edits the files in `%APPDATA%\sdc\presets\`, so you never write TOML by hand unless you want to. **TOML preview** shows exactly what **Save preset** writes.

![The Presets tab.](../img/gui/Presets-and-Targets/presets-tab.png)

- **Built-in presets are read-only.** **Duplicate** makes an editable copy.
- **All colour maps**, **All normal maps** and **All data maps** come first. Each has the mipmap settings with an effect on its types; hover over a row to see which types those are. A type's own setting wins, also one that a base preset has for the type, and a type's hint names the row its value comes from: "All colour maps: 3 levels". Under **All colour maps**, **Cutout filter**, **Blend filter** and **Cutout + blend filter** give see-through maps a filter of their own; "As Mip filter" means they have none. <!-- D:RC6 -->
- **One row per type**, in two families: **PBR / Community Shaders** and **Vanilla**. Open a row for its Compression, Resize & mips, Alpha, Channel remap and Packing fills. Each field hints the base's value; **↺** drops your change. When a type's files use another mip filter than the one set, **Mip filter** shows both and the hover gives the reason: "Kaiser (uses Box)" for a filter the type can't take (`CFG-FILTER-IGNORED`), "Kaiser (uses Tent)" where the preset has a filter for the type's alpha policy. Where a rule of the preset may reach the type and set the mip filter itself, or another format, colour or alpha (whatever else it matches on: a path, set, alpha or bit depth, such as `cs-max`'s BC6H rules), it reads "Kaiser (Box unless a rule applies)": the files that rule matches may keep Kaiser or use the rule's filter. Compression has the texture panel's [BC1/BC3 weighting](GUI-Texture-Panel.md#bc7-weighting-against-bc3) dropdown on a BC1 or BC3 type and a **Perceptual** tick on BC7. <!-- D:NF4 --> **DDS tag** sits under **Format**; while the preset sets the Format here, the Format's **↺** resets both. <!-- D:NS11 -->
- **A format a type can't use is fixed when the preset opens.** A user preset that gives `skin_sk` BC7 opens with BC4 set and a note in the editor saying so; **Save preset** writes the fix. Grey maps use BC4, R8 or L16 in the GUI: [texture panel](GUI-Texture-Panel.md).
- **A setting Tessalith can't use stays in the file.** The editor lists it above the rows with the reason, and **Save preset** writes it back as it was. <!-- D:PV13 -->
- **A preset that wouldn't load is never written.** The creator loads it through the same loader as the presets folder before saving, edits your file in place (comments kept), and re-reads the folder, so the preset appears in the **Preset** menu without a restart.
- **A preset that `sdc.toml` names but is gone** blocks the export: Problems shows "Preset <id> is not installed" with **Choose preset…**. On the command line that is an error: [CLI reference](CLI-Reference.md#target-and-preset-from-the-command-line).

### Suffix branches

Open a suffix under a type to change settings only for files with that suffix:

- A branch is saved as one `[[rules]]` entry, and branches apply after your other rules. An alias's branch adds to its canonical suffix's branch.
- A `[files]` value still beats a branch.
- **Add alias** adds a suffix alias and opens its empty branch; **Remove alias** removes it with its branch. The creator refuses a bad alias with the engine's message as you type.
- Rules the creator didn't write are listed under **Other rules**, read-only, and kept as they are.

## Writing a preset by hand

A preset is a TOML file. Put it in `%APPDATA%\sdc\presets\` and Tessalith loads it on every run. To load one for a single run, see the [CLI reference](CLI-Reference.md#target-and-preset-from-the-command-line).

```toml
schema_version = 1
id = "my-armor"
version = "1.0.0"
base = "cs-quality"
target = "cs"
description = "Armour textures with Max effort, cutout diffuse with coverage and Kaiser mips on colour."

[defaults]
encoder = { effort = "max" }

[subtypes.diffuse]
alpha = { policy = "cutout", threshold = 128 }
mips = { coverage = "on", filter = "kaiser" }

[subtypes.pbr_albedo]
mips = { filter = "kaiser" }

[[rules]]
match = { glob = "**/cloth/**", subtypes = ["diffuse"] }
overrides = { alpha = { policy = "blend" } }

[suffix_aliases]
rmaosultrahigh = "rmaos"
```

To use tent on alpha-tested cutouts and keep `cs-max`'s Kaiser elsewhere, set `mips.alpha_filter`:

```toml
schema_version = 1
id = "my-max"
version = "1.0.0"
base = "cs-max"
target = "cs"
description = "CS Max with tent on alpha-tested cutouts."

[categories.color]
mips = { alpha_filter = { cutout = "tent" } }
```

Notice: blended and hair textures keep cs-max's Kaiser.

| Key | Required | Meaning |
|---|---|---|
| `schema_version` | yes | 1. |
| `id` | yes | The preset's id. Must not clash with one already loaded, built-in or user. |
| `version` | yes | Your version string. |
| `base` | in practice | The preset this one inherits from, such as `cs-quality`. Every type's profile must resolve completely, so a preset without a `base` must supply every field itself, except `mips`; the load names what is missing. A cycle is an error. |
| `target` | no | `cs` or `vanilla`, used when nothing else sets a target. Leave it out for a target-neutral preset like `fast-preview`. |
| `hidden` | no | `true` keeps the preset out of the preset lists. |
| `description` | no | A one-line description, shown with the preset in lists. |
| `[defaults]` | no | Partial profile for every type, without `mips`: colour, normal and data maps need different mipmaps. <!-- D:RC2 --> |
| `[categories.<id>]` | no | Partial profile for every colour (`color`), normal (`normal`) or data (`data`) map, `mips` included. HDR skies and cubemaps are colour, complex grass is data. <!-- D:RC1 --> |
| `[subtypes.<id>]` | no | Partial profile for one type, keyed by its type id. |
| `[[rules]]` | no | Same format as in `sdc.toml`: [rules](Project-Config.md#rules). |
| `[suffix_aliases]` | no | Extra file-name suffixes, as `alias = "canonical suffix"`. |

The tables take the same fields as `sdc.toml` ([fields](Project-Config-Fields.md#fields)); inheritance and rule order follow [How settings layer](Project-Config.md#how-settings-layer).

Only a preset can ask for the comparison. Tessalith rejects this condition in `sdc.toml` and `config.toml`. In a preset rule, add `bc6h_closer = true` to `match` to apply the rule only when BC6H wins. Use `false` for BC7. The comparison runs only for 16-bit or deeper colour that meets the other conditions. Keep your `source_alpha` check because BC6H drops alpha. <!-- D:XJ2 -->

### Suffix aliases

A suffix alias makes Tessalith read another suffix as a canonical one. With `rmaosultrahigh = "rmaos"`, `iron_rmaosultrahigh.png` joins the `iron` set as its `_rmaos`.

- The alias is lower-case ASCII letters and digits, no underscore.
- It can't be a canonical suffix (`n`, `rmaos`) or an exporter term (`albedo`, `roughness`), and it must map to a canonical suffix.
- Two loaded presets can't declare the same alias.
- A file named with an alias resolves with the declaring preset's settings chain, so that preset can carry settings for those files.

### Checking and installing

To see what a preset resolves to, use `presets show`: [CLI reference](CLI-Reference.md#sdc-presets).

A setting that Tessalith can't use is left out of the preset and listed ([which ones](CLI-Reference.md#settings-sdc-cant-use)). A file in the user presets folder that can't be used at all is skipped with `CFG-PRESET-SKIPPED` (a warning naming the file and the reason), and the run continues unless it uses that preset.

After you change a preset, the next `if-changed` run re-encodes only the textures whose resolved settings changed; a quality target set lower keeps the existing files ([re-runs](Validation-and-Output.md#re-runs-and-if-changed)).
