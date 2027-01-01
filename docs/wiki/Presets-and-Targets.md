# Presets and targets

For anyone choosing which renderer the textures are for and which bundle of settings to use. Every conversion has exactly one target and one preset.

## Which target

| Target | Id | What it allows |
|---|---|---|
| Community Shaders | `cs` | Everything: TruePBR materials, Advanced skin, `_SRGB` tags on PBR colour maps, BC6H and RGBA16F for HDR data, every set shader. The default. |
| Vanilla | `vanilla` | Bethesda shaders, plus the complex-material `_m` and complex grass. No `_SRGB`, no BC6H, no PBR. |

The project's `sdc.toml` (**Mode** in the window) takes priority over the [user config](Project-Config.md#where-the-files-are), then the preset's own target, then `cs`. On the [command line](CLI-Reference.md#target-and-preset-from-the-command-line), `--target` wins.

Your choice affects [types and colour tags](Texture-Types.md#types-what-each-file-becomes), [packing](Texture-Packing.md) and [shaders](Set-Shaders.md#which-maps-each-shader-needs).

## Custom targets

For **Classic Skyrim**, run `sdc export OakBeam -o OakBeam-out --target classic-skyrim --preset vanilla-quality`.

To keep that choice, put `target = "classic-skyrim"` and `preset = "vanilla-quality"` on separate lines above the first table in `sdc.toml`.

Nobody has tried these exports in Classic Skyrim yet. <!-- D:XE16 -->

### Write a target for your game setup

Open the `targets` folder beside `sdc.exe`. Copy `classic-skyrim.toml` to `my-game.toml`, edit the copy and use `--target my-game`. When you unpack a release over your installation, only `classic-skyrim.toml` gets replaced in that folder. <!-- D:XE16 -->

```toml
schema_version = 1
name = "Classic Skyrim"
based_on = "vanilla"
dx10_header = false

[formats]
allow = ["bc1", "bc3", "rgba8", "rgb8", "r8"]

[formats.replace]
bc7 = { opaque = "bc1", alpha = "bc3" }
bc5 = "bc1"
bc4 = "r8"
```

- Keep `schema_version = 1`. Give `name` some text to show in reports. The file name without `.toml` is the id. Use a plain Windows name. Case doesn't count, so `My-Game` clashes with `my-game`. Both `cs` and `vanilla` are reserved.
- `based_on` picks the types, shaders and presets of `vanilla` or `cs`. A preset that names a target must name that base.
- `dx10_header = false` asks for legacy headers only. Use `vanilla` and leave out `bc7`, `bc6h_uf16`, `rgba16f` and `rg8`. With `true`, DX10 headers are allowed. Community Shaders needs them for sRGB.

### Choose formats and replacements

- Under `[formats]`, list the [formats](Project-Config-Fields.md#format-and-size) the game can read in `allow`. At least one type must have a usable format left. A type with none left is unavailable. Classic Skyrim rules out complex grass because it needs BC7.
- Under `[formats.replace]`, give each excluded format that a built-in preset can pick for an available type a replacement from `allow`. It must work for every such type. Here BC4 becomes L8, which keeps all eight bits of a grey map. BC5 becomes BC1.
- To split the choice by alpha, give both `opaque` and `alpha`. Here BC7 becomes BC1 when the export drops alpha and BC3 when it keeps it, even for data like gloss. The `alpha` choice must keep full alpha. A single replacement must do that too if the type can use the original format with full alpha. One bit in BC1 won't do. <!-- D:XE3,XE4 -->

If you see blocks on a smooth normal map, try `format = "rgba8"` just for that file.

Leave out `[formats.replace]` if nothing needs replacing. A missing required key, an unknown key or a bad value makes the whole file unusable. If you select a missing or broken target, `sdc` stops before writing anything.

Replacements also apply to your own presets. If one asks for a forbidden format with no replacement, that texture fails. A forbidden format or DX10 header you picked by hand in either config, on a texture or with `--set` also stops that texture. Remove the setting to use the preset or pick an allowed value. `--allow` can't lift the restriction. <!-- D:XE6,XE7 -->

Use `sdc` for custom targets. The window can't plan or export them. You can't use **Also export** or define groups or texture types in a target file. A cubemap marker needs `rgba8`. <!-- D:XE8,XE14 -->

## Built-in presets

| Id | Target | What it does |
|---|---|---|
| `cs-quality` | `cs` | The default. Community Shaders including TruePBR; BC6H for HDR emissive. Adds nothing to the base defaults. |
| `cs-compact` | `cs` | Smaller files: BC1 for opaque colour maps at full size, other maps at half size, BC4/BC5 search radius `fast`. |
| `cs-standard` | `cs` | Between `cs-quality` and `cs-compact`. An opaque PBR albedo is perceptual BC1; opaque means what it means in `cs-compact` (no alpha, alpha at or near 255, or varying alpha that its meshes, or a file-level `alpha.policy = "remove"`, drop). An `_rmaos` with no alpha channel, or alpha 255 on every texel, is channel-weighted BC1; any other `_rmaos` stays BC7 and keeps its alpha as specular. `_rmaos`, `_s`, `_f` and `_cnr` shrink to half the albedo's size, but not below 512 on the larger side, and a smaller map is never enlarged. Every other map is as in `cs-quality`. <!-- D:NC8 --> |
| `cs-max` | `cs` | The highest [encoder searches](Project-Config-Fields.md#encoder). A colour map from a 16-bit or float source with no alpha (no alpha channel, or alpha at or near 255) is BC6H. `_s`, `_f` and a landscape diffuse keep their alpha as data, so they go BC6H only with no alpha channel or alpha 255 on every texel. Cubemaps and 8-bit maps keep the format `cs-quality` gives them. Mips use Kaiser wherever a map allows it, alpha-tested and blended colour included, box elsewhere, and tent on a BC6H map whose float source goes above 1.0. <!-- D:NC9 --> |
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
