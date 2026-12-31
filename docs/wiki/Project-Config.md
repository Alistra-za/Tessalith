# Project config (sdc.toml)

For anyone writing `sdc.toml` by hand or checking what the GUI saved: every key and every field, with its values and default. What Also export's folders hold is on [Set shaders](Set-Shaders.md#also-export-as-vanilla-and-cm); what each texture type is, on [Texture types](Texture-Types.md).

## Where the files are

- **Project config:** `sdc.toml` in the folder you open. The GUI reads and writes it. See [another config for export or status](CLI-Reference.md#try-another-config) and [config for convert or inspect](CLI-Reference.md#flags-shared-by-convert-and-inspect).
- **Target mod:** the GUI keeps `[project] target_mod` in `sdc-project.toml`: the mod folder you're working on ([Mapping to a target](GUI-Set-Editor.md#mapping-to-a-target)). `sdc export` reads it and never exports into that folder.
- **User config:** `%APPDATA%\sdc\config.toml`, for personal defaults such as a preferred target. Same format, but `[files]`, `[inputs]` and `[export]` belong to one project and don't work here.
- **Errors:** a setting Tessalith doesn't know or can't use is skipped, and the rest of the file counts. <!-- D:PV1 --> The text stays in the file until you change that setting. A few settings decide what is written or where, such as `target` and `[export]`; nothing is written until you fix one of those ([which ones](CLI-Reference.md#settings-that-need-your-choice)). The GUI has a row for each in [Problems](GUI-Problems.md). `sdc convert` lists them, and exits 2 for one that needs your choice.
- **Checking a file:** the repository has the JSON Schema as `schema/config.schema.json`, for editor completion. To check a file without the GUI: [CLI reference](CLI-Reference.md#checking-a-config-file).

## A complete example

```toml
schema_version = 1
preset = "cs-quality"
target = "cs"

# Applies to every texture, before type tables
[defaults]
encoder.effort = "default"
mips.filter = "box"

# Applies to one type
[subtypes.diffuse]
mips.filter = "kaiser"

[subtypes.normal]
channels.green_convention = "directx"

# Rules: every rule that matches applies, in order; a later rule overrides only the fields it sets
[[rules]]
match = { glob = "**/interface/**" }
overrides = { mips = { levels = "none" } }

[[rules]]
match = { glob = "**/foliage/**", suffix = "" , alpha = "varying" }
overrides = { alpha = { policy = "cutout", threshold = 100 }, mips = { coverage = "on" } }

[[rules]]
match = { glob = "**/*_mask.png" }
subtype = "generic_data"

# Per-file settings, keyed by path relative to this file's folder
[files."textures/armor/iron/iron.png"]
alpha.policy = "blend"

[files."textures/armor/iron/iron_rmaos"]
packing.fill.metallic = 255

[files."textures/armor/iron/iron_d.png"]
resize = "half"

# Read a misnamed file under another name; the file on disk is not renamed
[inputs."textures/armor/iron/iron_normalmap.png"]
as = "textures/armor/iron/iron_n.png"
```

## Top-level keys

| Key | Type | Default | Meaning |
|---|---|---|---|
| `schema_version` | integer, 1 or more | 1 | Format version of this file. A newer version than the build supports is an error. |
| `preset` | string | the target's default | The preset, by id: built-in or a user preset ([Presets and targets](Presets-and-Targets.md)). |
| `target` | string | from the preset, else `"cs"` | Use `"cs"`, `"vanilla"` or a file name without `.toml` from `targets` beside `sdc.exe`. Names ignore case. A missing or broken target stops planning. Use [sdc](CLI-Reference.md#target-and-preset-from-the-command-line) for custom targets for now. <!-- D:XE14 --> |
| `[defaults]` | partial profile | none | Field values for every texture. |
| `[subtypes.<id>]` | partial profile | none | Field values for one type. |
| `[[rules]]` | array of tables | none | Conditional settings. |
| `[files."<path>"]` | partial profile plus extra keys | none | Settings for one file. Project config only. |
| `[inputs."<path>"]` | table with `as` | none | Read a file under another name. Project config only. |
| `[export]` | table | none | Also export as Vanilla / CM. Project config only. |

## How settings layer

A texture's final settings (its profile) are built from layers. Later layers override earlier ones:

1. Built-in defaults, from the hidden `sdc-base` preset.
2. The selected preset and its base chain: all `[defaults]` tables from base to child, then all `[categories]` tables ([presets only](Presets-and-Targets.md#writing-a-preset-by-hand)), then all `[subtypes]` tables, each from base to child.
3. The user config: `[defaults]`, then `[subtypes.<id>]`.
4. The project config: `[defaults]`, then `[subtypes.<id>]`.
5. Rules: from the preset chain, then the user config, then the project config. In each source, every rule that matches the file applies, in file order: a later rule overrides only the fields it sets, and the earlier rules' other fields stay. A field's provenance names the rule that last set it.
6. Facts from analysing the image, such as a High-confidence alpha policy (no alpha channel means `remove`).
7. The set shader's member settings, and alpha from scanned meshes (not in `sdc convert`).
8. Facts from the file's suffix.
9. Accepted suggestions. The GUI takes sure suggestions automatically. See [which commands take them](CLI-Reference.md#why-you-usually-want---accept-suggestions-high). A suggestion only picks the type, never a field value. In that choice it ranks below command-line overrides, `[files]`, rules and a shader you chose for the set.
10. The file's `[files]` entry.
11. Command-line overrides: unscoped first, then `subtype:` scoped, then `file:` scoped ([CLI reference](CLI-Reference.md#--set-syntax)).

The GUI shows each field's provenance, so you can see which layer set it.

## [defaults] and [subtypes]

Both take a partial profile: any of the [fields](Project-Config-Fields.md#fields), as nested tables or dotted keys (`alpha = { policy = "cutout" }` is the same as `alpha.policy = "cutout"`). Type ids are on [Texture types](Texture-Types.md#types-what-each-file-becomes); the type itself is set per file by `[files]` or a rule's `subtype`, not a field here. `subtype`, `target`, `category` and `resize_reference` don't work in either, nor `packing.fill` in `[defaults]`: the command line [skips them](CLI-Reference.md#settings-sdc-cant-use) and the message says what to do.

## [[rules]]

```toml
[[rules]]
match = { glob = "...", suffix = "...", set_has = "...", alpha = "...", source_alpha = "...", min_bit_depth = 16, subtypes = ["..."] }
subtype = "<type id>"         # optional
overrides = { ... }           # optional partial profile
```

| Match key | Meaning |
|---|---|
| `glob` | Glob over the file's path, case-insensitive: the game path (from the last `textures` folder), the path relative to the input folder, or, for a glob without `/`, the file name. `*` doesn't cross `/`; `**` does. |
| `suffix` | The file's recognised suffix without the underscore, such as `"n"` or `"rmaos"`. `""` means no suffix (the colour map). |
| `set_has` | The file's texture set contains a member with this suffix. |
| `alpha` | The source's alpha content: `"none"` (no alpha channel, or varying alpha that scanned meshes decided to remove), `"constant255"`, `"varying"`. |
| `source_alpha` | The source file's own alpha; meshes and `alpha.policy` never change it. `"absent"`: no alpha channel. `"opaque"`: alpha exactly 255 on every texel. `"not_varying"`: no alpha channel, or `"constant255"` above. A packed map matches only once its image is built. <!-- D:NC8 --> |
| `min_bit_depth` | The source has at least this many bits per channel. `16` matches a 16-bit PNG or TIFF and every float source; a float counts as 16 or 32 bits, so `32` matches 32-bit float only. A packed map counts its deepest source, and matches only once its image is built. <!-- D:NC9 --> |
| `subtypes` | The file's type is one of these. A rule with this key never decides a type; it only adds settings once the type is known. |

- All given match keys must match. A rule with no match keys matches everything.
- `subtype` names the type for matching files. It decides the file's type ahead of suggestions, but below a `[files]` entry or a command-line override. When something else decided the file's type, a rule naming a different `subtype` doesn't apply to it.
- `overrides` is a partial profile applied to matching files.

```toml
# Files ending _ids.png are data
[[rules]]
match = { glob = "*_ids.png" }
subtype = "generic_data"

# In sets that have a parallax map, keep the diffuse at full effort
[[rules]]
match = { set_has = "p", suffix = "" }
overrides = { encoder = { effort = "max" } }
```

## [files]

Each key is a path relative to the folder that holds `sdc.toml`, with forward slashes. Matching ignores case and works with or without the file extension. A packed output has no source file of its own, so it's keyed by [its own name](Texture-Packing.md#the-name-of-a-packed-file), without an extension: `c/slab_rmaos` beside the diffuse `c/slab.png`. An output path or a new output name doesn't change the key. <!-- D:HS2 -->

```toml
[files."landscape/rock01_rmaos"]
packing.fill.specular = 64
```

An entry takes any [field](Project-Config-Fields.md#fields), `subtype` included, plus:

| Key | Meaning |
|---|---|
| `allow` | Blocking codes to acknowledge for this file only: `allow = ["DIM-SMALL", "TAG-UNORM-PBR"]`. The command line [skips](CLI-Reference.md#settings-sdc-cant-use) an unknown code. |
| `reencode` | `true` converts a DDS input instead of skipping it (`IN-DDS-SKIPPED`). Per file only. Re-encoding a DDS loses quality (`LOSS-REENCODE`). |
| `helper.role` | For an image: what it is as a [helper texture](Texture-Packing.md#helper-textures). `"none"` (not a helper: convert it on its own), `"roughness"`, `"metallic"`, `"ao"`, `"specular"`, `"glossiness"`, `"height"`, `"opacity"`, `"fuzz"` (skin fuzz mask), `"orm"`, `"curves"`, `"cavity"`, `"fuzzweight"` (PBR `_f` weight), `"subsurfaceweight"` (PBR `_s` weight), `"hairflow"` ([a flow packed into its hair `_n`](Texture-Packing.md#pack-a-hair-flow-into-its-normal)). Overrides the name and any `subtype`. Ignored on a DDS. A role you set keeps its meaning under every shader: `"fuzz"` is the skin fuzz mask ([which sets it makes skin](Texture-Types.md#suffixes)). <!-- D:JQ25,JQ38 --> |
| `helper.fills` | The channels the helper fills, replacing the suggestion. Alpha: `"diffuse.a"`, `"n.a"`, `"f.a"`, `"s.a"`, `"cnr.a"`. Packed: `"rmaos.r"` to `"rmaos.a"`, `"rfaos.r"` to `"rfaos.a"`, `"m.r"` to `"m.a"`, `"p.r"`. Hair flow only: `"n.ba"`, blue and alpha of the `_n`. `[]` = not used. For R, B and A, `rmaos` and `rfaos` name the same target: it fills the one the set packs. <!-- D:PY1 --> |
| `helper.read` | The helper's channel to read: `"r"`, `"g"`, `"b"`, `"a"` or `"luma"`. Unset reads R (or luminance where the recipe does). |
| `helper.invert` | `true` flips what the helper feeds (one minus the value), for an inverted mask. It flips on top of the recipe's own reading, so leave it off for a [gloss map](Texture-Packing.md#helper-settings). `"hairflow"` ignores this key and `helper.read`. |

The `helper.*` keys go on the helper file's own entry, never on the output it fills.

```toml
# A mask whose name says nothing: it is the diffuse's opacity, stored in green
[files."textures/armor/iron/iron_mask.png"]
helper.role = "opacity"
helper.read = "g"

# A roughness map that is also the coat roughness (the _cnr alpha), beside its usual _rmaos channel
[files."textures/armor/iron/iron_roughness.png"]
helper.fills = ["rmaos.r", "cnr.a"]

# Convert this specular map on its own instead
[files."textures/armor/iron/iron_specular.png"]
helper.role = "none"
```

Setting `helper.role` or `helper.fills` makes the helper *assigned*: it replaces what its channels already hold. Without them a helper fills only empty channels ([which data wins](Texture-Packing.md#helper-textures)).

An entry that names no file under the current target is reported as `CFG-FILE-UNMATCHED` (info), and the GUI lists it in a Problems row so you can remove it ([Problems](GUI-Problems.md#unmatched-files-entries)).

## [inputs]

```toml
[inputs."textures/armor/iron/iron_normalmap.png"]
as = "textures/armor/iron/iron_n.png"
```

- The file is grouped, typed, named and written as if it were at the `as` path. The file on disk isn't renamed, and it keeps its own `[files]` entry under its real name.
- `as` is relative to the folder holding `sdc.toml`, and keeps the file's extension (you can leave it out).
- An alias must stay under the project folder (no absolute path, no `..`), keep the extension, not be empty, and not equal another file's real or aliased path (compared case-insensitively). One that breaks these is ignored and reported as `IN-ALIAS-INVALID`; the file is planned under its real name.
- A key that matches no file is reported as `IN-ALIAS-STALE`.
- The rename dialog's Inputs mode writes these entries ([Bulk editing and renaming](GUI-Bulk-and-Rename.md)).

## [export]

```toml
[export]
also = ["vanilla", "cm"]
skip = ["textures/pbr/armor/iron/iron"]

[export.names]
vanilla = "Iron Armour SE"

[export.legacy]
brightness = 0.9
```

Also export needs the `cs` target. A value out of range is an error only when an Also export runs, and it names the key (`export.legacy.brightness = 2: must be between 0 and 1.5`). An unknown key or a value of the wrong kind: [what the command line does](CLI-Reference.md#settings-that-need-your-choice).

| Key | Default | Meaning |
|---|---|---|
| `also` | `[]` | `"vanilla"`, `"cm"` or both. Empty is a plain export. `"cm"` alone writes Vanilla too: CM installs on top of it. |
| `skip` | `[]` | Set ids left out of Vanilla and CM. |
| `names.pbr`, `names.vanilla`, `names.cm` | `<project> PBR`, `<project> Vanilla`, `<project> CM` | The folder names. `<project>` is the opened folder's name. They must be usable folder names, not a Windows device name, and all three different. |

`[export.legacy]` is the recipe. All numbers are fractions of the stored value, and gloss is 1 − roughness.

| Key | Default | Range | Meaning |
|---|---|---|---|
| `brightness` | 0.9 | 0–1.5 | Diffuse = brightness × albedo × lerp(1, AO, AO strength). |
| `ao_strength` | 0.5 | 0–1 | How much AO darkens an object's diffuse. |
| `ao_strength_landscape` | 0.3 | 0–1 | The same for a PBR Landscape set. |
| `curves_opacity` | 0.4 | 0–1 | Opacity of a `_curves` map's soft light and a `_cavity` map's multiply on the diffuse. |
| `metal_darken` | 0.3 | 0–1 | The vanilla diffuse's factor at full metal (lerp(1, this, metal)). Landscape has no metal. |
| `spec_scale` | 0.66 | 0–2 | `_n` alpha = spec_scale × gloss × AO × the metal boost, clamped to 1. |
| `spec_metal_boost` | 2.0 | 1–3 | The `_n` alpha boost at full metal. |
| `landscape_spec` | 2.5 | 0–5 | A landscape `_n` alpha is multiplied by this before the clamp (no metal boost). |
| `cm_dielectric_env` | 0 | 0–1 | CM `_m` R = gloss × max(metal, this). 0 = no env on non-metals; 0.35 is the spec's option. |
| `keep_metal_brightness` | `false` | | The CM folder gets its own diffuses without the metal darkening. |
| `keep_metal_strength` | 1.0 | 0–1 | How much of the metal darkening **Keep metal brightness** undoes. |

See [Project config fields](Project-Config-Fields.md) for every profile field, including [`encoder.rdo` for Archive size](Project-Config-Fields.md#encoder).
