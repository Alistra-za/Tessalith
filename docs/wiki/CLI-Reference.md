# CLI reference

For modders and authors scripting `sdc`, this page covers the commands, flags, output and exit codes. For automation, start with [For agents and scripts](#for-agents-and-scripts).

## Quick start

For a modder with a folder of source PNGs. It does the iron plate from [Getting started](Getting-Started.md#the-example-set) without the GUI.

### Look first

Check the project, then preview the files in your chosen export folder.

```powershell
sdc status C:\Work\IronPlate
sdc export C:\Work\IronPlate -o C:\Work\IronPlate-out --dry-run --verbose
```

Both commands read subfolders and accept High-confidence type suggestions. Check `Blocks` and `Questions for sdc export` first. The [dry run](#dry-run-of-an-export) lists the outputs. For the iron plate, three raw maps pack into one `_rmaos.dds`, so five images make three DDS files.

### Record decisions in sdc.toml

Anything you'd otherwise type as a `--set` flag every run belongs in `C:\Work\IronPlate\sdc.toml`:

```toml
schema_version = 1
target = "cs"

# This set has no specular map. Use 0.5 (128) instead of the default 1.0.
[files."textures/pbr/armor/ironplate/ironplate_rmaos"]
packing.fill.specular = 128
```

A packed output's key has no extension. Give `[files]` paths relative to the folder holding `sdc.toml`. See [Project config](Project-Config.md) for cutout, OpenGL normal and `subtype` examples.

### Export

```powershell
sdc export C:\Work\IronPlate -o C:\Work\IronPlate-out
```

Check the summary on stderr. [Exit code 0](#exit-codes) means the export finished without a failure or an open question.

### Run it again

Edit `ironplate_roughness.png` and run the same command. Only the `_rmaos` needs rebuilding. The default, `if-changed`, compares each DDS with its record in `C:\Work\IronPlate-out\_sdc\manifest.jsonl` ([what counts as changed](Validation-and-Output.md#re-runs-and-if-changed)).

## For agents and scripts

For a texture project, start with [`sdc status`](#sdc-status). Use [`sdc export`](#sdc-export) to try a change and to write the files. For meshes, see [`sdc nif`](#sdc-nif).

```powershell
sdc status OakBeam --json
sdc export OakBeam --dry-run --json
sdc export OakBeam --json
```

1. **Check the saved project.** Read `blocks` and `questions` even if nobody has picked an export folder yet. Check `loose` for images still waiting for a type.
2. **Preview the files.** Add the same settings and output folder you will use for the export. [`--save --dry-run`](#save-settings-in-the-project) also previews the edits to the project.
3. **Read the [last line](#json-event-stream) of the export.** Check the exit code and the files it left out. If you need one DDS per image, use [`--manual`](#compress-images-one-at-a-time).

### Paste names from the summary

- **A set** is shown by its id: `--set "set:textures/armor/iron/iron.shader=envmap"`. Keep a leading `/`, as in `/iron`: without it the id names every set called `iron`. <!-- D:PT10 -->
- **A file** is shown by its path below the input folder. A `file:` glob takes that path as it is, and so does `[files]` when `sdc.toml` is in the input folder. A file with an `[inputs]` entry is shown by its real path: `[files]` takes that one, but a `file:` glob takes the entry's `as` name, with the file's own extension if `as` has none (`textures/a/y.png` for `as = "textures/a/y"`).
- **A file with `([files] key: ...)` behind it** has another key in `sdc.toml`. Paste the key from the brackets into `[files."<key>"]`.
- **A packed output** has a key without an extension: `[files."textures/pbr/armor/ironplate/ironplate_rmaos"]`.

### What goes wrong most often

- **Few files or none are found by `convert` or `inspect`:** without `--recursive`, only the files directly in the folder are read.
- **A file still needs a type:** `export` and `status` accept only sure suggestions by default. The others, such as an unknown suffix, need an entry in `sdc.toml` or a `--set` ([why](#why-you-usually-want---accept-suggestions-high)).
- **A setting has no effect:** the output says `matches no file` or `matches no input file`. `[files]` keys are exact paths; a pattern goes in `[[rules]]` ([messages](#entries-that-match-nothing)).
- **A DDS file has no details:** the summary checks a DDS it finds in a folder by little more than its header ([what it reads](#sdc-inspect)). Name the file on the command line for the full report.
- **The set has no PGPatcher JSON:** Use a [project export](#sdc-export). Neither `--manual` nor `convert` writes PGPatcher JSON.

### Example: export a PBR set with its PGPatcher JSON

`sdc export` does the GUI's Export for a whole project, the PGPatcher JSON included. This project starts as three images and has never been open in the GUI:

```text
C:\Work\OakBeam\textures\pbr\architecture\oakbeam.png
C:\Work\OakBeam\textures\pbr\architecture\oakbeam_n.png
C:\Work\OakBeam\textures\pbr\architecture\oakbeam_rmaos.png
```

1. Write `sdc.toml` for the textures. The types come from the suffixes, so only the normal map's OpenGL green needs a line:

   ```toml
   # C:\Work\OakBeam\sdc.toml
   schema_version = 1
   target = "cs"

   [files."textures/pbr/architecture/oakbeam_n.png"]
   channels.green_convention = "opengl"
   ```

2. Write `sdc-project.toml` for the export folder and the set. The `id` is the diffuse's path without its extension:

   ```toml
   # C:\Work\OakBeam\sdc-project.toml
   [project]
   export_folder = 'C:\Work\OakBeam-out'
   json_name = "OakBeam"

   [[sets]]
   id = "textures/pbr/architecture/oakbeam"
   shader = "pbr"
   specular_level = 0.02
   ```

3. Look up any other key of the two files in their schemas:

   ```powershell
   sdc presets schema config
   sdc presets schema project
   ```

4. Do a dry run. It writes nothing, and `--verbose` lists each file and the JSON entry:

   ```powershell
   cd C:\Work
   sdc export OakBeam --dry-run --verbose
   ```

   ```text
   C:\Work\OakBeam: dry run, nothing was written

   To create (4):
     textures/pbr/architecture/oakbeam.dds
     textures/pbr/architecture/oakbeam_n.dds
     textures/pbr/architecture/oakbeam_rmaos.dds
     PBRNIFPatcher/OakBeam.json

   PGPatcher entries (1):
     textures/pbr/architecture/oakbeam: {"match1":"architecture\\oakbeam.dds","specular_level":0.02}

   Plan: DDS 3 to create; PGPatcher 1 to create; 1 PGPatcher entry

   Chosen for this run, not saved (3):
     textures/pbr/architecture/oakbeam.png: subtype = "pbr_albedo"
     textures/pbr/architecture/oakbeam_n.png: subtype = "pbr_normal"
     textures/pbr/architecture/oakbeam_rmaos.png: subtype = "rmaos"

   Mesh scan: none. The choices it helps with were made without it: shaders, alpha, Tree Anim subsurface, entries for statics
   Export folder: C:\Work\OakBeam-out
   ```

5. Export:

   ```powershell
   sdc export OakBeam
   ```

   ```text
   C:\Work\OakBeam: 3 files, 1 set (1 pbr)

   done: 3 converted, 0 up to date, 0 skipped (0 on purpose), 0 failed, validation off, 0 cancelled

   JSON files: PGPatcher 1 created

   Chosen for this run, not saved (3):
     textures/pbr/architecture/oakbeam.png: subtype = "pbr_albedo"
     textures/pbr/architecture/oakbeam_n.png: subtype = "pbr_normal"
     textures/pbr/architecture/oakbeam_rmaos.png: subtype = "rmaos"

   Mesh scan: none. The choices it helps with were made without it: shaders, alpha, Tree Anim subsurface, entries for statics
   Export folder: C:\Work\OakBeam-out
   Add --verbose for a line per file, or --json for every event.
   ```

Exit code 0 means nothing failed and no question is open. Run PGPatcher as usual with `C:\Work\OakBeam-out\PBRNIFPatcher\OakBeam.json`.

### Read the output from a program

- **Prefer the summary.** Use `--json` when your program needs every event: its output is long.
- **With `--json`, read stdout and stderr,** both while `sdc` runs. Some warnings are [on stderr only](#json-event-stream).
- **An error that stops a `--json` command** ends stdout with [one JSON object](#error-messages). A second Ctrl-C ends it without one, so check the exit code.
- **For one file's type, format and alpha policy**, add `--verbose` to `status` and search stdout for the file name.

`sdc presets schema config` prints the schema of `sdc.toml`, and `sdc export --help` lists the export flags.

## Commands

| Command | What it does |
|---|---|
| [`convert`](#sdc-convert) | Convert images or folders to DDS. |
| [`status`](#sdc-status) | Check a project, selected sets or DDS files. |
| [`export`](#sdc-export) | Export the project, pick sets by file, or compress images one at a time. |
| [`inspect`](#sdc-inspect) | Show what `convert` would do, and check DDS files. Writes nothing. |
| [`validate`](#sdc-validate) | Check existing DDS files against a target's rules. |
| [`presets`](#sdc-presets) | List and show presets; print JSON schemas. |
| [`cubemap-marker`](#sdc-cubemap-marker) | Write the 1×1 dynamic-cubemap marker DDS. |
| [`uv`](#sdc-uv) | Write an image of the UV islands of the meshes that use a texture. |
| [`dilate`](#sdc-dilate) | Fill the texels outside a `_matid` or `_uvmask` mask. |
| [`mip`](#sdc-mip) | Resize a DDS or build its smaller levels. |
| [`png`](#sdc-png) | Write the picture in a DDS as a PNG (EXR for HDR), to check it by eye. |
| [`pack`](#sdc-pack) | Pack exported textures into Skyrim SE BSA archives. |
| [`bsa`](#sdc-bsa) | List the files of a Skyrim SE BSA, extract them, or create archives from a folder. |
| [`nif`](#sdc-nif) | Read, check, change, convert and draw meshes. |

- `sdc --version` prints the Tessalith version and the version of each linked encoder. Paste it into bug reports.
- `sdc --help` and `sdc <command> --help` print the built-in help.
- `export` and `convert` print their summaries on stderr. `status` and `inspect` report on stdout. `--verbose` keeps the same streams. `validate` and `presets` print their results to stdout; `uv`, `dilate` and `png` print one stdout line per written file. `mip` prints one stdout line per file written, unchanged or previewed with `--dry-run`. All four send errors to stderr. `pack` prints one per archive and plugin written, and its warnings and errors go to stderr; `bsa list` prints one line per file and `bsa extract` prints a summary, with what it didn't write on stderr; `nif` prints what it read, wrote or refused on stdout, and the count of files on stderr. With `--json`, stdout carries only JSON.

## Flags shared by convert and inspect

| Flag | Default | Meaning |
|---|---|---|
| `<inputs>...` | required | Image files or folders. Several are allowed. |
| `--recursive` | off | Walk folders recursively; otherwise only the files directly inside each folder are read. Files you name are always included. |
| `--target <id>` | see [Target and preset](#target-and-preset-from-the-command-line) | The target game setup. |
| `--preset <id or file.toml>` | see [Target and preset](#target-and-preset-from-the-command-line) | Select a preset by id, or load a preset file and select the id it declares. |
| `--preset-file <file>` | none | Load a preset file without selecting it, for example one that declares suffix aliases. Repeatable. Loading an id that is already loaded is an error. |
| `--config <file>` | `sdc.toml` in the first input folder | The project config file. |
| `--set <override>` | none | Override a profile field. Repeatable. See [--set syntax](#--set-syntax). |
| `--accept-suggestions none\|high` | `none` | `high` accepts every High-confidence type suggestion. With `none`, a file whose type is only suggested isn't converted. High-confidence alpha suggestions apply either way. |
| `--allow <CODE>` | none | Acknowledge a blocking code for the whole batch. Repeatable. An unknown code is a usage error. See [Acknowledging blocking codes](#acknowledging-blocking-codes). |
| `--json` | off | Write every event to stdout as [JSON Lines](#json-event-stream): about 4 KB per file, meant for scripts. `convert` still prints its summary on stderr. |
| `--verbose` | off | Print a line per file, and all details, instead of the summary ([the lines](#the-lines-of---verbose)). |

The user config and the user presets always load ([where they are](Installation.md#where-tessalith-keeps-its-files)).

### Why you usually want `--accept-suggestions high`

A known suffix such as `_n` or `_rmaos`, a known exporter term such as `_albedo`, or no suffix at all (the colour map) gives a High-confidence type suggestion. [`export`](#sdc-export) and [`status`](#sdc-status) take these suggestions by default. With `convert` and `inspect`, add `--accept-suggestions high` or the file waits in the summary.

```text
Not converted (2):
  textures/rock/rock.png: SUG-LOW-CONFIDENCE type 'diffuse' is only suggested (colour member, non-PBR set). Accept it with --accept-suggestions high
  textures/rock/rock_n.png: SUG-LOW-CONFIDENCE type 'normal' is only suggested (_n, non-PBR set). Accept it with --accept-suggestions high
```

An unknown suffix like `rock_bump.png` can leave a file with no suggestion. `--allow SUG-LOW-CONFIDENCE` won't give it a type ([why it waits](Texture-Types.md#how-files-form-a-set)). <!-- D:GY5 --> Give the type with the file's path under the input folder.

```text
sdc export src -o out --set "file:textures/x/rock_bump.png.subtype=diffuse"
```

The GUI records accepted suggestions in `sdc.toml`. See [Does the CLI use my GUI edits?](#does-the-cli-use-my-gui-edits) for set edits and mesh scans.

### --set syntax

| Form | Applies to | Can't set |
|---|---|---|
| `field=value` | Every file. | `helper.*` |
| `subtype:<id>.field=value` | Every file of that type (`subtype` in `sdc.toml`). | `subtype`, `reencode`, `helper.*` |
| `file:<glob>.field=value` | Files matching the glob ([glob rules](Project-Config.md#rules)). One that matches no input file gets [a warning](#entries-that-match-nothing). | |
| `set:<set id>.shader=<shader>` | A texture set's shader ([shader ids](Set-Shaders.md)). Use the `id` from `sdc status --json`. An id with no `/` matches every set with that base name; `/iron` is only the `iron` directly in the input folder. A missing set stops `export` with exit 2. `convert` reports `SET-EDIT-STALE`. | Anything but `shader` |

- Every profile field works with `--set` ([the field list](Project-Config-Fields.md#fields)), except `target`, `category` and `resize_reference`, which the planner alone writes. Set `subtype` for all inputs or use `file:` to limit it to matching files. A `subtype:` scope can't set the type.
- `helper.role`, `helper.fills`, `helper.read` and `helper.invert` take only the `file:` form: an unscoped `helper.role=ao` would make every image a helper.
- Values are TOML literals (`true`, `127`, `0.5`); anything else is a string, so `format=bc1` needs no quotes.
- A misspelt field or type is an error, never ignored ([messages](#--set-and---allow)).
- A `--set` ranks above everything in `sdc.toml`, presets and suggestions ([layer order](Project-Config.md#how-settings-layer)).
- `reencode` takes `true` or `false` as `reencode=true` for every DDS input, or as `file:<glob>.reencode=true` for some. A `subtype:` scope is refused.

```powershell
# Every texture at fast effort
sdc export src -o out --set encoder.effort=fast

# Trade texture quality for smaller BSAs
sdc export src -o out --set encoder.rdo=balanced

# All diffuse maps as BC1 (a diffuse that keeps its alpha then raises FMT-BC1-ALPHA)
sdc export src -o out --set subtype:diffuse.format=bc1

# Let bumpy normals roughen the smaller _rmaos mips more (the GUI's Bake limit)
sdc export src -o out --set subtype:rmaos.mips.bake_clamp=0.4

# Bake bumpy normals into complex material gloss too (the GUI's Variance bake)
sdc export src -o out --set subtype:complex_material.mips.variance_bake=true

# One file is a cutout at threshold 100
sdc export src -o out --set "file:**/fence01.png.alpha.policy=cutout" --set "file:**/fence01.png.alpha.threshold=100"

# Pick a set's shader
sdc export src -o out --set "set:textures/armor/iron/iron.shader=envmap"
```

### Acknowledging blocking codes

A blocking code stops its file until you acknowledge it ([which codes](Diagnostic-Codes.md)). `--allow <CODE>` acknowledges it for the whole batch.

- `--allow CFG-UNAVAILABLE` converts a type or format the target lacks as the fallback the message names. With no fallback, change the type or the target ([which types the Vanilla target lacks](Texture-Types.md#types-what-each-file-becomes)).
- `--allow` can’t clear `FMT-CS-SKIN-LOADER` or `FMT-TARGET-FORBIDS`. Choose a format the game can read.
- `--allow SUG-LOW-CONFIDENCE` converts nothing that has no suggestion ([above](#why-you-usually-want---accept-suggestions-high)).

## Target and preset from the command line

Each flag is the first thing checked; `sdc.toml`, the user config and the defaults follow ([the chain](Presets-and-Targets.md#which-target)).

- `--target <id>` takes priority over `sdc.toml`, then the user config, then the preset. Use `cs`, `vanilla` or the file name without `.toml` from `targets` beside `sdc.exe`. Case doesn't matter. A missing or broken target stops the command with exit 2 before it writes anything. <!-- D:XE14 -->
- `--preset <id>` beats `preset` in `sdc.toml`, the user config and the target's default.
- `cpm` and `cpm-quality` are no longer built in ([why](Presets-and-Targets.md#which-target)).
- Install the preset named by `sdc.toml` before exporting. If Tessalith can't load it, the preset blocks the export.
- Load a preset file for one run with `--preset-file <file>` (load only) or `--preset <file.toml>` (load and select); copy it into `%APPDATA%\sdc\presets\` to keep it ([how to write one](Presets-and-Targets.md#writing-a-preset-by-hand)). A file given with `--preset-file` that fails to load is an error.
- `sdc presets list` shows each preset's suffix aliases, and keeps presets marked `hidden = true` out.
- `sdc presets --preset-file my-armor.toml show my-armor --subtype diffuse` shows what a preset resolves to for one type, before you convert with it.

## sdc convert

Tessalith 4.0 will remove `sdc convert`. <!-- D:XA1 --> Use [export](#sdc-export) for a project or [export --manual](#compress-images-one-at-a-time) for single images.

```text
sdc convert [OPTIONS] <INPUTS>...
```

Plans the batch, then encodes every file whose status is ready. The first input sets the [output prefix](Validation-and-Output.md#where-the-files-go), which is empty for a file. Every folder must match that prefix. If it’s nonempty, each file’s parent folder must match too. Run mismatched inputs one by one. <!-- D:TI1 -->

| Flag | Default | Meaning |
|---|---|---|
| `-o, --output <dir>` | `.\sdc-out` | Output root ([layout](Validation-and-Output.md#where-the-files-go)). With `[export] also` in the project `sdc.toml`, the folder the PBR, Vanilla and CM folders go in. |
| `--jobs <n>` | `0` (all cores) | Worker threads. |
| `--mem-budget <size>` | 50% of RAM | Memory budget for files in flight. Bytes, or a `G`/`M` suffix (binary): `8G`, `512M`. |
| `--on-existing if-changed\|skip\|overwrite` | `if-changed` | What to do when an output exists: `if-changed` encodes it again only when something changed, `skip` keeps it, `overwrite` encodes it again ([below](#re-runs-and-if-changed)). |
| `--overwrite-foreign` | off | Also write each output this run finds is not Tessalith's (changed since written, or never recorded), not only the ones the last run listed. Each is checked again right before it is written. Needs `--on-existing if-changed` ([Not written](#not-written)). |
| `--ev` (alias `--encoder-version`) | off | With `if-changed`, also encode again the outputs written by an older encode version ([after an update](#re-encoding-after-an-update)). |
| `--property <words>` | none | With `--ev`, only the outputs that have every word of the list. Repeatable: any list may match ([the words](#property-words)). |
| `--validate` | off | Decode each output again after encoding and check it ([what is checked](Validation-and-Output.md#what-is-checked)). Without the flag the `done` line says `validation off` ([unless a complex output failed](#reading-the-log)). With it and `--on-existing if-changed`, outputs an earlier run left unchecked are checked in place, without encoding them again. <!-- D:LG1,LG10 --> |
| `--dry-run` | off | Plan and report, write nothing. Both `convert` and `export` check for files in the way of folders and folders in the way of files, but can't tell whether a folder allows writing. For `convert`, `ready` also counts files a real run finds up to date or [keeps](#not-written). Only an [Also export](#also-export-as-vanilla--cm) reads the records of its PBR and Vanilla folders, to tell which files it would copy, and stops when it can't. |

The GUI always runs with the defaults (all cores, 50% of RAM). These two flags are the only way to change them.

### Also export as Vanilla / CM

- With `[export] also` in the project `sdc.toml` ([keys](Project-Config.md#export)), `sdc convert` makes `-o` the parent of `<project> PBR`, `<project> Vanilla` and `<project> CM`. `<project>` is the first input folder's name.
- It needs the `cs` target: `Also export needs the cs mode: the PBR folder is the cs export` (exit 2).
- An `[export.legacy]` value outside its range or a folder name it can't use is an error (exit 2) on this path only. A legacy value of the wrong kind, such as text for a number, is [skipped](#settings-sdc-cant-use).
- `sdc convert` reads no mesh scan, so it writes no vanilla environment `_m`.
- What each folder holds: [Set shaders and Also export](Set-Shaders.md#also-export-as-vanilla-and-cm). Skip sets with `[export] skip`, using the set ids the summary shows.

#### The summary of three folders

- One summary covers the three folders. Its totals are their sum, its sets are the PBR folder's, and a problem met in two folders counts twice. `copied:` counts the Vanilla files copied from the PBR folder. `--verbose` prints the lines and the totals of each folder instead.
- A set missing from Vanilla or CM is listed by its id with the reason: under `Sets left out of Vanilla and CM on purpose` when `[export] skip` names it, else under `Sets not made for Vanilla or CM`.
- Files in the three folders that this export didn't write come first on stderr, 20 at most without `--verbose`: `IronPlate PBR/textures/hand.dds: not written by this export; kept as it is`. A run that Ctrl-C or an error stopped lists none.
- When an error stops a folder, or Ctrl-C comes before the last folder starts, a `Stopped:` line names the folder it stopped in and the ones that didn't run, and the totals are partial. After Ctrl-C in the last folder there is only the `Cancelled` list.
- An error that stops a folder is in the summary, under `ALSO-PHASE-FAILED`. No `sdc:` line follows.

### Reading the log

`sdc convert` ends with a summary on stderr. `sdc inspect` prints the same one on stdout. <!-- D:PT1 --> From top to bottom:

| Part | What it holds |
|---|---|
| First line | The input folder, its number of files, and its sets by shader. |
| `<severity> <CODE> (<n>): <what to do>` | One group for each code, the worst first. Up to three files or sets follow. The first has the message, and in an `error` group each has. |
| Lists such as `Failed (<n>)` | Files that were not made ([which list means what](#the-lists-of-the-summary)). |
| `copied:`, `Stopped:` | Only with [`[export] also`](#also-export-as-vanilla--cm). |
| `done:` or `plan:` | The totals: `done:` after a real run, `plan:` for `inspect` and `--dry-run`. |
| `Not written (<n>)` | Files kept because they aren't Tessalith's ([Not written](#not-written)). |

This run has one image that can't be read:

```text
C:\Work\IronPlate: 8 files, 3 sets (2 default, 1 pbr)

error IN-DECODE (1): This image could not be read - replace the file
  textures/armor/iron/broken.png: C:\Work\IronPlate\textures\armor\iron\broken.png: unexpected end of file
warning SHADER-MISSING-MAP (2): This set lacks a map its shader needs - add it or change the shader
  textures/armor/iron/broken: the default shader needs diffuse; none is in the set (nothing is generated)
warning PACK-DEFAULTED (1): A packed channel had no input and got a default - add the missing map
  textures/pbr/armor/ironplate/ironplate_roughness.png: ironplate_rmaos.dds A: no specular source; neutral default 1

Failed (1):
  textures/armor/iron/broken.png -> textures/armor/iron/broken.dds: Load: C:\Work\IronPlate\textures\armor\iron\broken.png: unexpected end of file

done: 0 converted, 5 up to date, 0 skipped (0 on purpose), 1 failed, validation off, 0 cancelled
Add --verbose for a line per file, or --json for every event.
```

- A run that takes long prints a line on stderr about every 30 seconds, such as `still working: planning 10000 files, 30 s`.
- When an error stops the run, the lists still print, without totals, and the `sdc: <message>` line comes last ([an Also export](#the-summary-of-three-folders) ends otherwise).

#### The lists of the summary

Each list shows at most 20 files, shared out over its reasons, then `and <n> more`. The number in the brackets is the whole count. <!-- D:PT2 -->

| List | Its files |
|---|---|
| `Could not be read` | A folder or file `sdc` couldn't open while it looked for images. |
| `Failed` | Failed to load, resolve, encode or write; the stage and the error follow. |
| `Packed maps not made` | Packed outputs whose maps couldn't be combined. |
| `Not converted` | Wait for you: a type or alpha to confirm, or a blocking code. |
| `Left out` | No output on purpose: a DDS input, `--on-existing skip`, a raw map no recipe used. Raw maps of a failed recipe are here too. |
| `Not run` | Were ready when an error stopped the run. |
| `Failed validation` | Failed their check. |
| `Cancelled` | Not finished because you pressed Ctrl-C. |

The lists can hold more files than the totals: a raw map no recipe used is under `Left out`, but `skipped` doesn't count it.

#### The lines of --verbose

`sdc convert --verbose` prints these lines on stderr instead of the summary (`inspect --verbose` has [its own](#sdc-inspect)):

```text
ok    <input> -> <output>
ok    <input> -> <output>  [VALIDATION FAILED]
ok    <input> -> <output> (copied from <old output>)
skip  <input>: <CODE> <reason>
skip  <input>: up to date; checked in place: failed validation
FAIL  <input> -> <output> at <Stage>: <error>
warning <input>: <CODE> <message>
blocking <input>: <CODE> <message>
error <input>: <CODE> <message>
info  <input>: <CODE> <message>
done: N converted, N up to date, N skipped (N on purpose), N failed, N failed validation, N cancelled
done: N converted, N up to date, N skipped (N on purpose), N failed, validation off, N cancelled
done: N converted (N copied instead of encoded), N up to date, ...
done: ..., N failed, N failed validation (complex types only), N cancelled
done: ..., N failed, N failed validation, N checked in place (N failed), N cancelled
done: ..., N cancelled, N kept from an older encode version (--ev re-encodes), N kept at a higher target
done: ..., N cancelled, N kept at a higher target
```

- Codes of severity warning and above are printed, here and in the summary, plus the info codes that say a setting had no effect or an entry matches nothing: `CFG-FILTER-IGNORED`, `CFG-FILTER-RANGE`, `CFG-INHERIT-DROPPED`, `CFG-KEY-IGNORED`, `RDO-NO-LEVEL`, `FMT-BC3-AS-BC1`, `CFG-FILE-UNMATCHED`, `SET-EDIT-STALE` and `IN-ALIAS-STALE`. Other info codes are only in the `--json` events. A code about the whole run has no `<input>:`.
- Paths use forward slashes. The output in a `FAIL` line is relative to the output folder.
- The `done` line gains a kept count for each kind `if-changed` kept at least one output of, and names no count of 0 ([why](#re-runs-and-if-changed)). Kept outputs also count under "up to date".
- With `[export] also`, the summary counts the kept outputs of all three folders. Under `--verbose` only the PBR folder's `done` line shows them, even when the Vanilla and CM folders kept some.
- With `--json`, the `OUT-KEPT-OLDER-ENCODE` event splits its count by format and texture type.
- A set's warning is labelled with the set's path in the output folder, in lower case: `warning c:/work/ironplate-out/textures/armor/iron/broken: SHADER-MISSING-MAP …`. The id `--set` takes is in the summary.
- A BC3 request stored as BC1 prints an info line with [`FMT-BC3-AS-BC1`](Diagnostic-Codes.md#format-and-tag). With `--json` the job’s profile records the stored format and the BC3 request.
- Raw maps consumed by a packed output get no line of their own.
- A file is checked when the run has `--validate`, and always when it is a complex material `_m` or complex grass output. <!-- D:LG1,LG9 --> A failed check reads differently by kind, and either makes `sdc convert` exit 4 if nothing worse happened:
  - A file written this run is still written. The summary lists it under `Failed validation`, `--verbose` prints `ok ... [VALIDATION FAILED]`, and it counts under "failed validation". <!-- D:LG1 -->
  - An up to date file from an earlier run is not written. It is listed under `Failed validation` too, `--verbose` prints `skip ... up to date; checked in place: failed validation`, and it counts under "checked in place (M failed)"; the next `if-changed` run encodes it again. <!-- D:LG10 -->
  - Without `--validate`, the `done` line says `validation off`, or `N failed validation (complex types only)` when a complex material `_m` or complex grass output failed. It names "checked in place" only when N is above 0, as it does for kept counts. <!-- D:LG5,LG10 -->
- `sdc convert` skips the `CHK-` artist checks. `sdc export` measures `CHK-LOW-DETAIL` when the window's low detail check is on.

| `done` counter | Counts |
|---|---|
| converted | Files written in this run, copied ones included. |
| copied instead of encoded | Of converted: outputs that only got a new name ([when](Validation-and-Output.md#re-runs-and-if-changed)). Shown only when above 0. |
| up to date | Outputs left alone by `if-changed`. |
| skipped | Files not converted for any other reason: unresolved, blocked, duplicate output, DDS input, an existing output that isn't Tessalith's ([Not written](#not-written)), `--on-existing skip`, a pre-packed file replaced under `packing.prefer = "raw"` (`PACK-CONFLICT`), a generated file replaced by a real map (`GEN-REPLACED`). |
| on purpose | The part of skipped you asked for: DDS inputs not opted in (`IN-DDS-SKIPPED`), `--on-existing skip`, `PACK-CONFLICT` and `GEN-REPLACED`. |
| failed | Files that failed to load, resolve, encode or write. |
| failed validation | Files written this run whose validation reported an error. |
| checked in place | Of up to date: unchecked outputs that this run checked in place instead of encoding; M of them failed. Shown only when above 0. |
| cancelled | Files not started because you pressed Ctrl-C. |
| kept from an older encode version | Of up to date: the outputs kept as "older encode version" ([below](#re-runs-and-if-changed)). Shown only when above 0. |
| kept at a higher target | Of up to date: the outputs kept as "lower target" ([below](#re-runs-and-if-changed)). Shown only when above 0. |

### Re-runs and if-changed

For `sdc export`, see [Which files to replace](#which-files-to-replace). This table covers `sdc convert`. The rules that make an output "up to date" are on [Validation and output](Validation-and-Output.md#re-runs-and-if-changed).

| `--on-existing` | Current record | Changed record | Older encode version | Lower target | No record | Not Tessalith's bytes |
|---|---|---|---|---|---|---|
| `if-changed` (default) | kept (up to date) | re-encoded | kept: older encode version (re-encoded with `--ev`) | kept: lower target | kept, `OUT-UNKNOWN-EXISTING`, listed | kept, `OUT-CHANGED-EXISTING`, listed |
| `skip` | kept | kept | kept | kept | kept | kept |
| `overwrite` | re-encoded | re-encoded | re-encoded | re-encoded | re-encoded | re-encoded |

- `--validate` also reaches current outputs under `if-changed`: [which ones](Validation-and-Output.md#what-is-checked). Press Ctrl-C and the checks still waiting count as cancelled, so the run exits 1.
- "Not Tessalith's bytes" is a recorded output whose file isn't the one Tessalith wrote ([the rule](Validation-and-Output.md#files-tessalith-didnt-write)). A listed file makes the run exit 1; `--overwrite-foreign` writes it on the next run ([Not written](#not-written)). <!-- D:LY7 -->
- `overwrite` replaces a file that exists when the run starts. It still keeps and lists a link, a file it can't read, and a file that appears during the run. <!-- D:LY4,LY7 -->
- What "older encode version" and "lower target" mean, and why those outputs are kept: [Validation and output](Validation-and-Output.md#re-runs-and-if-changed). `overwrite` encodes a lower-target output at the lower target.
- `--ev` with `--on-existing skip` or `overwrite` exits 2: `--ev applies only with --on-existing if-changed`. <!-- D:JA7 -->

#### Re-encoding after an update

`if-changed` keeps the outputs of an older encode version ([what that is](Validation-and-Output.md#re-runs-and-if-changed)) and counts them on the `done` line. Add `--ev` to encode them again, and `--property` to encode only the outputs the update touched; the update's changelog entry gives the words.

```powershell
# A BC1 encoder change: only BC1 and BC3 outputs
sdc export src -o out --ev --property bc1 --property bc3

# A fix to alpha mipmaps: only cutout outputs that have mips
sdc export src -o out --ev --property cutout,mips

# An RDO table change: only outputs that use or used RDO
sdc export src -o out --ev --property rdo
```

Notice: a comma list means all of its words, so `cutout,mips` is a cutout output that also has mips. A second `--property` adds an alternative, so `--property bc1 --property bc3` is BC1 or BC3. `--ev` alone encodes every output of an older encode version. `--property` without `--ev` exits 2.

#### Property words

| Word | An output has it when |
|---|---|
| a format id (`bc1`, `bc7`, ...) | Its format is that one, spelled as `format=` takes it ([the ids](Project-Config-Fields.md#fields)). |
| `alpha` | It stores alpha: the alpha policy isn't `remove` and the format has an alpha channel (BC1 only with 1-bit alpha). A `data` alpha, such as a parallax height, counts. |
| `cutout` | It has `alpha` and the game alpha-tests it: a `cutout` or `cutout_blend` policy, or `blend` written as 1-bit-alpha BC1. |
| `mips` | The written file has more than one mip level, as its manifest record says. A record that doesn't say how many levels the file has counts as having mips, so `--ev` encodes it again rather than keep it by mistake. |
| `rdo` | Its resolved profile has a measured RDO level or its manifest records an RDO encode ID. <!-- D:LP6 --> |
| a texture type (`diffuse`, `normal`, ...) | Its texture type is that one, spelled as `--set subtype=` takes it ([the types](Texture-Types.md#types-what-each-file-becomes)). |

- Case doesn't matter and spaces around a word are trimmed: `" BC1 , Mips "` works.
- An unknown or empty word exits 2 and lists the valid words.
- A list with two formats or two texture types exits 2, because one output never has both: `bc1,bc3` is refused with `repeat --property for alternatives`. <!-- D:JA8 -->

### Not written

When a run keeps files that aren't Tessalith's ([the rule](Validation-and-Output.md#files-tessalith-didnt-write)), it ends with a section on stderr, below the summary (with `--verbose`, after the last `done` line):

```text
Not written (2):
  C:\Work\IronPlate-out\textures\pbr\armor\ironplate\ironplate.dds: changed since Tessalith wrote it
  C:\Work\IronPlate-out\textures\pbr\armor\ironplate\ironplate_n.dds: exists, and Tessalith has no record of writing it
run again with --overwrite-foreign
```

It stops at 20 files, then says `and <n> more`; `--verbose` lists them all. <!-- D:LY7 -->

1. Look at each file. One you want to keep can stay: every run leaves it alone, lists it again and exits 1.
2. To replace them with Tessalith's output, run the same command again with `--overwrite-foreign`.

The hint in `sdc convert` follows `--on-existing`. <!-- D:LY7 -->

| Run with | Last line |
|---|---|
| `if-changed` | `run again with --overwrite-foreign` |
| `skip` | `run again with --on-existing if-changed --overwrite-foreign` |
| `overwrite` | `run again; --on-existing overwrite replaces a file that exists when the run starts` |

- `--overwrite-foreign` writes every output the new run finds isn't Tessalith's, not only the ones listed, and checks each one again right before writing it. With `skip` or `overwrite` it exits 2: `--overwrite-foreign applies only with --on-existing if-changed`. <!-- D:LY7 -->
- The section goes to stderr, so `--json` keeps stdout to JSON Lines; `batch_done` carries them in `not_written` ([event stream](#json-event-stream)). With `[export] also`, each folder's `batch_done` lists its own files and stderr prints them combined.
- `sdc uv`, `sdc dilate`, `sdc mip`, `sdc png`, `sdc cubemap-marker` and `sdc presets schema` print the same section with every file, ending `run again with --overwrite`.
- The run never asks: `sdc` never reads stdin, so a script can't hang on it.

### Cancelling

- The first Ctrl-C prints `cancelling: finishing current bands... (Ctrl-C again to exit immediately)`. Running files stop at their next band boundary and no new file starts. Nothing half-written is left (outputs are written to a temporary file and renamed). The cancelled files are listed in the summary and in `batch_done`, and the exit code is 1. A Ctrl-C during planning counts too.
- A second Ctrl-C exits at once with code 3. That can leave `.sdc-*.tmp` files in the output folders (delete them by hand), no summary and, with `--json`, no `batch_done` event. A file renamed into place just before the abort may have no manifest record; the next run reports it as `OUT-UNKNOWN-EXISTING` and lists it under [Not written](#not-written), and `--overwrite-foreign` replaces it.

### Convert only the top folder

Use `convert` to leave out subfolders. Both project and manual exports always read them.

```powershell
sdc convert src --accept-suggestions high -o out
```

## sdc export

Use `sdc export` to make the DDS and JSON files for a mod. Give it the folder you open in the GUI to do the same job as **Export**. <!-- D:PX50 --> You can also [pick sets by file](#export-a-single-file), [save settings](#save-settings-in-the-project) or [compress loose images](#compress-images-one-at-a-time).

1. **Save** the project if it's open in the GUI: `sdc export` reads the files on the disk.
2. Run `sdc export OakBeam --dry-run` from the folder above the project. Each question or block says what to write in which file.
3. Run `sdc export OakBeam`.

For a project that has never been in the GUI, follow [the example](#example-export-a-pbr-set-with-its-pgpatcher-json).

Keep `tessalith.exe` from the same release beside `sdc.exe`: `sdc` runs it without a window. <!-- D:PX43 --> Use a folder that only you can write to, because `sdc` runs the `tessalith.exe` that lies there. The GUI can stay open meanwhile.

| Flag | Default | Meaning |
|---|---|---|
| `--target` | project setting | Pick a [target](#target-and-preset-from-the-command-line) for this run. |
| `--preset` | project setting | Pick a preset by name, or give the path to its TOML file. |
| `--preset-file <file>` | none | As in [`convert`](#flags-shared-by-convert-and-inspect). Repeat for more files. <!-- D:XA5 --> |
| `--config <file>` | project `sdc.toml` | Use [another config](#try-another-config) for this run. |
| `--allow <CODE>` | none | [Accept a blocking code](#acknowledging-blocking-codes) for this run. Repeat for more codes. |
| `--accept-suggestions` | `high` | Take sure [type suggestions](#why-you-usually-want---accept-suggestions-high). Choose `none` to leave those files waiting. Leave this flag off with `--manual`. |
| `--set` | none | Change one setting. Repeat for more. Uses the [same syntax as convert](#--set-syntax). |
| `--save` | off | [Keep the changes](#save-settings-in-the-project) in the project. |
| `--manual` | off | [Compress each image alone](#compress-images-one-at-a-time). Needs `-o`. |
| `--ignore-suffixes` | off | With `--manual`, take the type from your `--set` flags alone. |
| `--jobs`, `--mem-budget` | all cores, half the RAM | Limit workers and memory during planning and export, including Also export. |
| `--validate` | GUI setting | Turn on DDS checks for this run, including up-to-date textures that can be checked. Copies are skipped. |
| `-o, --output <dir>` | the folders saved in the project | Export folder for this run. With [Also export](Set-Shaders.md#also-export-as-vanilla-and-cm) on, it holds the three folders. Without `-o`, they go into `also_location`, or into `export_folder` if that isn't set. <!-- D:PX20 --> |
| `--dry-run` | off | Write nothing, and say what the export would do with each file ([below](#dry-run-of-an-export)). |
| `--accept-questions` | off | Export although questions are open ([below](#questions-and-blocks)). |
| `--on-existing` | `if-changed` | Choose [which files to replace](#which-files-to-replace). |
| `--overwrite-foreign` | off | With `if-changed` or `reencode`, also replace edited and unrecorded outputs, including JSON and borrowed copies. Refused with `skip`. |
| `--ev` (alias `--encoder-version`) | off | Re-encodes what an older Tessalith wrote ([after an update](#re-encoding-after-an-update)). Without it those files are kept, and the `done` line counts them. <!-- D:PX49 --> |
| `--property` | all | With `--ev`, narrow the older encodes to redo. `--property bc7,mips` requires both. Repeat the flag for alternatives. |
| `--verbose` | off | A line per file, and every list in full. |
| `--json` | off | [Events and the result](#json-event-stream) on stdout. Not together with `--verbose`. |

Try a separate folder while you adjust compression.

```powershell
# Limit the run to three workers and 2 GB
sdc export OakBeam -o TestBuild --jobs 3 --mem-budget 2G --set encoder.effort=fast

# Smaller Vanilla files
sdc export src -o Vanilla --target vanilla --preset vanilla-compact

# Preview the result while you work
sdc export src -o preview-out --preset fast-preview

# Faster BC1 and BC3 encodes
sdc export src -o out --set encoder.bc1_search=fast

# Acknowledge a texture under 4 pixels
sdc export src -o out --allow DIM-SMALL
```

With `--target`, `--preset` or `--set`, automatic types follow `convert` where the GUI would pick another type. Limits, validation and `--ev` alone keep the GUI choices. A short set id can change the shader on several sets. A missing set stops the export with exit 2. A file pattern that misses every input gives a warning. <!-- D:VZ2 -->

### Try another config

Use `--config` to try a copy of `sdc.toml` with different settings. Tessalith still reads the sets and export folder from `sdc-project.toml` and uses the project's mesh scan. Leave off `--save` and `--manual`. <!-- D:XA6 -->

```powershell
sdc export OakBeam --config OakBeam\trial.toml --dry-run
```

- Keep a config with `[files]` entries in the project folder. The paths in those entries and the project's sets must start at the same folder. Paths in `[inputs]` start at the folder holding the config.
- Keep config and preset files you name away from output paths. Even a link to the same file stops the command. <!-- D:XA7 -->

### Which files to replace

Check the list with `--dry-run` before you replace any files.

```powershell
sdc export OakBeam --on-existing skip --dry-run
sdc export OakBeam --on-existing reencode --dry-run
```

| `--on-existing` | What happens <!-- D:XA2 --> |
|---|---|
| `if-changed` | Make missing files and update Tessalith's own outputs as needed. Only this choice takes `--ev`. |
| `skip` | Make missing DDS files and keep existing ones, including copies made by Also export. JSON files and copies for borrowed slots still follow `if-changed`. |
| `reencode` | Encode Tessalith's own DDS files again, even current ones. An Also copy stays up to date if its PBR file hasn't changed. This matches **Re-encode every output** in the window. |

All three choices apply to `--manual` too. Tessalith keeps and lists files it didn't write or that someone edited. Check the list before adding `--overwrite-foreign`. It covers **every** such output the next run finds.

Files you ask to skip count as skipped and leave the exit code alone. A file Tessalith refuses to replace counts as kept. If a set needs blue from a normal map you keep, Tessalith checks the file on disk. A normal with only two channels, such as BC5, leaves that set out of the PGPatcher JSON. <!-- D:XA3,XA4 -->

### Export a single file

To redo a normal map after painting it, give the path to the image. Tessalith exports its whole set and any sets it borrows from. Naming any face of a cubemap selects the cube. <!-- D:VZ3 -->

```powershell
sdc export OakBeam\textures\pbr\architecture\oakbeam_n.png --set encoder.effort=fast
```

- Give one or more source files from the same project. Tessalith looks in the file's folder and then its parents for `sdc.toml` or `sdc-project.toml`. For a link inside the project, use the path shown in the project. If the folders above the file show no project, Tessalith checks where the folder leads, then falls back to the folder you named.
- Only the named images get texture settings from `--set`. A shader choice covers the whole set. Meshes in the scan still help decide how to use alpha and whether to clamp the edges. With **Also export**, a selection writes to the PBR folder alone.
- Other sets keep their PGPatcher entries. A temporary `--target`, `--preset` or `--config` leaves the shared JSON alone. To add a missing entry, export the project without these flags.

### Save settings in the project

Use `--save` to keep a change for the next export and for the GUI. Preview it first, then repeat the command without `--dry-run`. <!-- D:VZ4 -->

```powershell
sdc export OakBeam --save --set encoder.effort=fast --dry-run
sdc export OakBeam --save --set encoder.effort=fast
```

- `--target`, `--preset` by name and texture settings go in `sdc.toml`. Shader choices go in `sdc-project.toml`. File patterns save the matches they have today. Automatic choices, `-o`, limits, `--allow`, `--accept-suggestions`, `--preset-file` and `--on-existing` last for this run.
- With named images, a texture setting goes on those files. A saved target or preset still changes the whole project. Check the count of other textures that would need updating. A rule or file setting can win over a saved default or type setting. The command lists the affected images.
- If the opening plan fails, a pattern misses, or a setting has no place of its own, nothing is saved. **After the save, a question or block can still stop the export.** Reopen the project in the GUI to see the new settings. Tessalith saves the two files separately. If a write fails, check both before trying again.

### Compress images one at a time

Use `--manual` for a folder of pictures when you want one DDS per picture. Give any mix of files and folders. Tessalith reads subfolders too. It skips project settings, sets and mesh scans. It makes no packed maps or JSON for the game. <!-- D:VZ5 -->

```powershell
sdc export --manual Pictures -o DDS
sdc export --manual Masks -o MaskDDS --ignore-suffixes --set subtype=generic_data
```

- User settings and presets still count. Leave off `--save`, `--accept-questions` and set or helper settings. A sure name like `steel_n.png` gives the type. A raw map such as `steel_roughness.png` gets `generic_data`. If a type or the use of alpha is unclear, paste the suggested `--set` flag and run again. The other pictures finish and the command exits 1.
- With `--ignore-suffixes`, supply a type for every image. Without any type flag, the command exits 2. File patterns still use the real paths. A cube must be a single image such as a cross or strip, or a cube DDS. To compress DDS inputs again, add `--set reencode=true`.
- Paths start at `textures` if present. Otherwise they start below the folder you gave, or at the file name for a single file. Two images with the same output path clash.
- To put DDS files beside your pictures, give the same folder twice, as input and after `-o`. On the next walk Tessalith skips an unchanged DDS only if it would write it at that same path and `_sdc\manual.jsonl` records it there. A DDS you name yourself or link into the folder stays an input. If the output folder is inside the input folder, Tessalith skips that subfolder and warns about source images it finds there. <!-- D:VZ6 -->
- Keep these outputs apart from project exports. The two have separate records. `--overwrite-foreign` can replace a project's DDS and leave its JSON out of date. It gives no permission to replace a source DDS.

### What an export reads and writes

- **The textures and JSON files** go into `-o`, or into the folders saved in the project ([layout](Validation-and-Output.md#where-the-files-go)). Without `-o` the project needs an `export_folder`, even if Also export writes to `also_location`; `sdc` exits 2 if it has none. The Vanilla and CM files of a PBR set lie [where its sources do](Set-Shaders.md#also-export-as-vanilla-and-cm), or under the name you typed.
- **Without `--save`**, the only files that change in the project are `_sdc\generated.json` and its lock file. They hold the hashes of the JSON files. The project's two settings files stay as they are. <!-- D:PX19 -->

A project export uses **Validate exported DDS**, **Low detail** and the scan source under **MO2…** from the GUI. It also uses your user config and presets.

- **Automatic choices** appear under `Chosen for this run, not saved`. To keep one, write it into `sdc.toml` or give it explicitly with `--save` and `--set`.
- **The mod scan** is the last one the GUI made. The `Mesh scan:` line names its date, or says that there is none. Reading it can leave `scan.db-wal` and `scan.db-shm` in `%LOCALAPPDATA%\sdc`. They belong to the scan database, so leave them there.
- **A GUI that had the project open** doesn't know the new hashes. Open the project again before you export from it, or it can list the new JSON files under **Not written**. <!-- D:PX3 -->

### Questions and blocks

Both lists name the set or file, what is wrong, and a `Fix:` you can paste:

```text
Questions (1):
  landscape/odd.png: DIM-SMALL: base dimension below 4 px
    Fix: In sdc.toml, in [files."landscape/odd.png"], write allow = ["DIM-SMALL"] (sdc presets schema config lists the words); or pass --accept-questions, which leaves the texture out
```

- **A block** stops the export until you fix it. Two files on one path is one, or a set that borrows from a texture that is gone.
- **A question** stops it until you answer it or pass `--accept-questions`. That flag changes no setting, so the usual rules apply: each texture without a decision is left out (the exit code stays 1), a PGPatcher entry is written with the settings it has, and one that matches nothing is left out of the JSON. What you marked as intended in the GUI isn't asked.
- **A slot path without a file** is a question when the mod scan knows no such file and this project writes one of that name somewhere else. PGPatcher would skip every mesh that needs it. The `Fix:` has two answers: the right path for `slot8`, or a line for `intended` in `[project]` when yours is right. `--accept-questions` keeps your path. <!-- D:PX48 -->
- **A setting of `sdc-project.toml` that Tessalith can't use** is skipped and listed under `Settings skipped`. One that decides which files are written, where, or what belongs to a set stops the export with exit 2. <!-- D:PX27 -->

### Dry run of an export

`--dry-run` checks existing files against the export records, unlike [that of `convert`](#sdc-convert), and ends with the exit code the export would have, as far as it can tell. <!-- D:PX39 --> `--verbose` adds the files that are fine and each PGPatcher entry.

| List | It means |
|---|---|
| `To create`, `To replace`, `Up to date` | What happens to each file. With `if-changed`, an older encode counts as up to date unless you add `--ev`. |
| `Would be kept` | Made by another program, or changed after the last export ([Not written](#not-written)). |
| `Would not be made`, `Would fail` | With the reason. |
| `Decided by the run` | The dry run can't tell: a skin or hair JSON is made from the finished texture, and a file with the read-only flag is fine only if its bytes are already right. <!-- D:PX38 --> |

### Stopping an export

- **The first Ctrl-C** stops the textures in work, which leave no file, and exits 1. If the JSON files have begun, those of the kind in work (PGPatcher, say) are finished and no other kind is started. Hair JSON is the exception: a hair normal that is done still gets its file. What is written is recorded, and the next export does the rest. Once the export has finished and checked its folders, a Ctrl-C changes nothing. <!-- D:PX35 -->
- **A second Ctrl-C** ends everything at once with exit 3, and so does closing the console or ending `sdc.exe`, with another code. No file is left half-written under its own name, but the `--json` output can stop without its last object. <!-- D:PX52 -->
- **After such a hard stop** the export folder can hold `.sdc-*.tmp` files, which you can delete. A DDS that was finished in that moment can lack its record: the next export lists it under [Not written](#not-written) and leaves its set out of the PGPatcher JSON. Check the list, then run once with `--overwrite-foreign`.

### Limits of an export

- **Run one export of a project at a time,** in the GUI or here. Of two at once the last one's hashes count, so the next export can list a file under `Not written`.
- **`--overwrite-foreign` can replace a DDS another program puts there during export.** Tessalith keeps a JSON file or borrowed copy that changes after the check. <!-- D:PX23,PX51 -->
- **Don't edit sources or presets while an export starts.** One that is added in that moment is exported unchecked.
- **A link to another folder inside the export folder is followed.** Two paths that lead to one file through links aren't noticed. A DDS file of the project is never replaced that way: the export lists the output as failed and names the source. <!-- D:PX53 -->
- **Mesh edits aren't exported,** and crash backups are left for the GUI. Both are listed.

## sdc status

Check a project before exporting, even before you pick an export folder. `sdc status` uses the [same two programs as export](#sdc-export). It writes no settings or outputs. <!-- D:VZ7 -->

The report goes to stdout, including with `--verbose`. Errors, progress and the reason for a refused run go to stderr. <!-- D:XA12 -->

```powershell
sdc status OakBeam
sdc status OakBeam --verbose
sdc status OakBeam\textures\pbr\architecture\oakbeam_n.png --set encoder.effort=fast
sdc status OakBeam-out\textures\pbr\architecture\oakbeam_n.dds
```

- **One folder** shows the sets, loose textures, blocks and questions. The output list uses the same checks as a [dry run](#dry-run-of-an-export). Without an export folder, Tessalith checks Also export settings, competing DDS paths and detail maps competing for one slot. The notes say which checks need a folder.
- **Image files** [select whole sets](#export-a-single-file) and the sets they borrow from. To try settings on the folder or selection, use `--target`, `--preset`, `--preset-file`, `--set`, `--allow`, `--accept-suggestions` and `--config` as in [export](#sdc-export). <!-- D:XA8 -->
- **DDS files** in a folder get a count and a list of header problems and unreadable files. Name a DDS for the [full report](#sdc-inspect), including alpha by mip for formats with alpha. You can name several, even alongside image files. Each appears once in the order you gave them. With only DDS files, leave off the project flags. To see how the project would encode a DDS, give the folder. <!-- D:XA9 -->
- **`--verbose`** lists every problem, marks the ones you meant to keep and shows each texture's suggested and chosen type, format, colour tag, alpha policy, output path and warnings. It skips the texture line for a DDS the project keeps as it is. For scripts, use [`--json`](#json-event-stream) instead.

| Exit | Meaning <!-- D:XA10 --> |
|---|---|
| 0 | No blocks, failed textures, questions or unreadable DDS files. Files can still need exporting. DDS header warnings alone give 0. |
| 1 | A block, question, failed texture, unreadable DDS or cancelled check. |
| 2 | An invalid command, missing input or project Tessalith can't open. |
| 3 | A fatal error, such as a failure to start planning. |

### From convert and inspect to export and status

- To check settings, use [`status`](#sdc-status). To try another output folder too, use [a dry run](#dry-run-of-an-export) with `-o`.
- For [project exports](#sdc-export), run once per folder. For several folders of independent pictures, use [`--manual`](#compress-images-one-at-a-time). Neither has a switch to leave out subfolders. <!-- D:XA11 -->

## sdc inspect

Tessalith 4.0 will remove `sdc inspect`. <!-- D:XA1 --> Use [status](#sdc-status) to check files or [export --dry-run](#dry-run-of-an-export) to preview writes.

```text
sdc inspect [OPTIONS] <INPUTS>...
```

Takes the [shared flags](#flags-shared-by-convert-and-inspect), writes nothing, and treats a missing input as a usage error.

For images it prints the summary of `sdc convert --dry-run` ([its parts](#reading-the-log)), except that it ignores `[export] also` and doesn't know your `-o` folder: one inside the input folder is read like any other. <!-- D:PT12 -->

Inspect checks DDS files without encoding them, even with `reencode`. Name a DDS to see the format, size, header type, header problems and each mip's dimensions. For formats with alpha, each mip also shows alpha values.

```text
C:/Work/out/textures/armor/iron/iron.dds
  format Bc7 unorm  64x64  7 mips  Dx10 header  cubemap false
  mip 0 64x64  alpha min 255 =255 100.0% =254 0.0% <254 0.0%
  mip 1 32x32  alpha min 255 =255 100.0% =254 0.0% <254 0.0%
  ...
```

The DDS files found in a folder are counted, and only those with a problem are listed, 20 at most. The check reads the header and size, plus the +Y pixel for a 1×1 cubemap.

```text
DDS files: 7 (1 unreadable, 1 with header issues)
  textures/armor/iron/chrome_e.dds: header issue: 2D texture where a cubemap is expected (the game reads _e and textures\cubemaps\ files as cubes)
  textures/bad.dds: cannot be read: not a DDS file
```

`--verbose` and `--json` give the full report of every DDS file.

### Every file with --verbose

`sdc inspect --verbose` prints, per set:

```text
set <set id>  shader <shader> (<why>)
  <severity> <CODE> <message>
  pack <output> (<type>) run|conflict|failed|disabled[: reason]
    R <source>  G <source>  B <source>  A <source>
```

and per file:

```text
<input path>
  suggested <type> (<confidence> confidence: <reason>)
  type <id>  format <format>  tag <srgb|unorm|n/a>  alpha <policy>  output <relative output path>
  status <ready|unresolved|blocked|error|packing_input> <reasons or codes>
  <severity> <CODE> <message>
```

For the iron plate, abridged:

```text
set textures/pbr/armor/ironplate/ironplate  shader pbr (auto:pbr)
  info SHADER-AUTO shader pbr picked automatically (pbr)
  pack textures/pbr/armor/ironplate/ironplate_rmaos.dds (rmaos) run
    R source:ironplate_roughness.png:R  G source:ironplate_metallic.png:R  B source:ironplate_ao.png:R  A default:1
C:\Work\IronPlate\textures\pbr\armor\ironplate\ironplate.png
  suggested pbr_albedo (high confidence: colour member of a PBR set)
  type pbr_albedo  format bc7  tag srgb  alpha remove  output textures/pbr/armor/ironplate/ironplate.dds
  status ready
...
```

When a helper fills a normal map, `inspect`, `convert` and `export` with `--verbose` show a `pack` line for the ready file unless the conversion removes alpha or a swizzle changes the channels. The line names the alpha source for a normal or coat normal and both flow channels for a hair normal. `1-` means the channel is inverted. `B rebuilt` means Tessalith calculates blue from red and green.

Skipped and failed files are the ones `convert` would report: the path, then an indented `skipped <CODE> <reason>` or `cannot be read: <error>` line. With `--json`, each field's provenance (which layer set it) is in the `file_planned` events ([JSON event stream](#json-event-stream)).

Exit codes: 1 if an image or DDS file couldn't be read, or planning it failed (a refused helper fill, for example); 2 for a usage or config error; else 0, also when `Not converted` lists a file, or `Failed` does because of a value that isn't allowed.

### Checking a config file

`sdc inspect <folder> --recursive` checks `sdc.toml` and the presets without writing anything. It lists each [setting `sdc` can't use](#settings-sdc-cant-use), entry that names no file and value outside its range. `sdc presets schema config` prints the JSON Schema for `sdc.toml` (the repository has it as `schema/config.schema.json`, for editor completion).

## sdc validate

```text
sdc validate [OPTIONS] <DDS>...
```

Runs the post-encode checks that need no source on DDS files that already exist, including files made by other tools: `VAL-HEADER`, `VAL-ALPHA-GUARANTEE`, the `VAL-M-*` checks, `VAL-PGPATCHER-50` and `VAL-GRASS-DETECT` ([what each checks](Validation-and-Output.md#what-is-checked)). Mip quality, cutout coverage and the BC6H peak need the encoder input, so `validate` can't run them. Give `.dds` files: a folder is refused (`<path> is a folder; give .dds files`).

| Flag | Default | Meaning |
|---|---|---|
| `--target <id>` | `cs` | Whose rules apply. `validate`, `presets show` and `cubemap-marker` ignore `sdc.toml` and the user config. <!-- D:XE15 --> |
| `--subtype <id>` | inferred from the file's suffix, its game path and, for formats with alpha, its mip-0 alpha | What the files are meant to be. If an ending has several meanings across the target's built-in rules and [shader groups](Presets-and-Targets.md#add-a-shader-group), `validate` asks for `--subtype`. A type the target doesn't have is an error. <!-- D:XG11 --> |
| `--alpha-policy remove\|cutout\|blend\|cutout_blend\|data` | inferred | The alpha meaning to check against. Inferred as `remove` when every mip-0 alpha value is at least 254. Otherwise the type's default, except that a type whose default is `remove` is inferred as `data`. |
| `--exact-opaque` | off | Hold BC7 files under `remove` to Tessalith's own guarantee with channel guard A on: opaque alpha decodes as exactly 255. Off by default because other encoders don't promise it. |
| `--json` | off | One JSON object per file on stdout; the human report moves to stderr. |

Tessalith reads the format and `_SRGB` tag from the DDS and checks the header and alpha. For a format Tessalith doesn’t write, like BC2, it normally checks only the header and reports the file as not judged.

If your custom target limits the formats its base can read, a forbidden format or header fails validation with `FMT-TARGET-FORBIDS`. That includes BC2 and, for Classic Skyrim, any DX10 header. <!-- D:XE13 -->

```text
ok    C:/out/rock.dds (diffuse, alpha remove)
FAIL  C:/out/rock_n.dds (normal)
  error VAL-HEADER ...
skip  C:/out/old.dds (diffuse)
  note: not judged: format not produced by sdc export (Bc2)
validated 3: 1 ok, 1 failed validation, 0 unreadable, 1 not judged
```

Exit codes: 1 if any file couldn't be read, otherwise 4 if any failed, otherwise 0.

## sdc presets

```text
sdc presets [--preset-file <file>]... <COMMAND>
```

`--preset-file` loads extra preset files after the user presets folder. A user preset that can't be used is skipped with `CFG-PRESET-SKIPPED` on stderr, and so is each [setting left out](#settings-sdc-cant-use) of one that loads, with `CFG-SKIPPED`.

| Command | What it does |
|---|---|
| `list [--json]` | Lists selectable presets: id, version, target, description, suffix aliases, and the source file for user presets. |
| `show <id> [--subtype <id>] [--target <t>]` | Prints the resolved profile and the source of each field as JSON. Each object includes `target` (id) and, for a custom target, `target_name` (display name). Without `--target`, uses the preset's own target or `cs` if it names none. |
| `schema <which> [--out <dir>] [--overwrite]` | Prints a JSON Schema: `profile`, `preset`, `config`, `event`, `manifest`, `dds-info`, `dds-validation`, `project` (`sdc-project.toml`). `all` writes every schema into `--out`, which it requires. A file there that differs is kept and listed under [Not written](#not-written) (exit 1); `--overwrite` replaces it. An identical file is left as it is. After a write error the list still prints, then the error (exit 3). <!-- D:LY10 --> |

```powershell
sdc presets list
sdc presets show cs-quality --subtype diffuse
sdc presets schema all --out schemas --overwrite
```

`sdc presets schema manifest` lists every field of a manifest record ([the manifest](Validation-and-Output.md#the-manifest)).

## sdc uv

```text
sdc uv <PATTERN> [--recursive] (--s N | --w W --l L) [--meshes <folder>] [--scan <db>] [--out <dir>] [--overwrite]
```

Draws where the meshes put a texture, so you can lay out and pad a texture before you paint it. It writes one 8-bit grayscale PNG per texture, `<name>_uvmask.png`, at the size you give. Use it as a layer in your image editor, or hand it to a dilation tool.

| Pixel | Meaning |
|---|---|
| 255 | An island: a texel a mesh triangle covers, even in part. |
| 127 | The recommended padding: within the padding distance of one island. |
| 191 | Too close: within the padding distance of two or more different islands. Their padding overlaps, so mips will bleed one into the other. |
| 0 | Nothing nearby. |

The padding is 1/256 of the longer side, at least 2 texels: 2 at 512, 4 at 1024, 8 at 2048, 16 at 4096 and at 2048×4096, 32 at 8192. Islands are groups of touching texels (corners count). Touching meshes, or two meshes over the same texels, are one island. UVs outside 0 to 1 wrap. The padding stops at the image edge: it doesn't wrap to the other side of a tiling texture.

| Argument | Meaning |
|---|---|
| `<PATTERN>` | A texture path as you'd type it: `\` or `/`, `textures\` and `.dds` optional, any case. `*` and `?` match inside one folder or file name. A folder matches the textures directly in it; `--recursive` takes every texture below it. |
| `--recursive` | With a folder pattern, take every texture below it, not only those directly in it. |
| `--s N` (`--size`) | The texture is N×N. 1 to 16384. |
| `--w W --l L` (`--width`, `--length`) | The texture is W wide and L long. Give both; not with `--s`. |
| `--meshes <folder>` | Read every `.nif` below this folder (subfolders included) instead of the scan. |
| `--scan <db>` | Read this scan database. Default: the one the GUI's **Meshes** scan writes. Not with `--meshes`. |
| `--out <dir>` | Where the images go. Default: the current folder. |
| `--overwrite` | Replace an existing image. Otherwise it is kept and reported. |

A mesh uses a texture when the path is in any slot of its lighting shader's texture set, or is the source texture of an effect shader. All maps of one shape share its UVs.

Without `--meshes`, `sdc uv` reads the scan database and takes only the meshes the game loads (the winning copy of each path, loose or in a BSA). Run the Meshes scan in the GUI first; without a database `sdc uv` stops and says so. With `--meshes`, the folder is read as it is and the scan isn't touched. A mesh it can't read, and a Skyrim LE mesh, is listed on stderr and skipped.

The images mirror the matched path below the folders of the pattern that come before its first `*` or `?`. `sdc uv Harry2135\FantasySeries6\FS6_Arrow_IR --s 2048` writes `fs6_arrow_ir_uvmask.png`; `sdc uv Harry2135 --recursive --s 2048` writes `fantasyseries6\fs6_arrow_ir_uvmask.png`. Each written file prints one line: its path, the island count, the padding, the number of 191 texels and the number of meshes read. A texture whose meshes have no usable triangles writes nothing and says so. A texture whose path would leave `--out` (a `..`, a drive, a reserved name, or a folder under `--out` that is a link) is skipped with its reason.

```powershell
sdc uv Harry2135\FantasySeries6\FS6_Arrow_IR --s 2048 --out uvmasks
sdc uv armor\* --recursive --w 2048 --l 4096 --meshes .\meshes
```

Exit codes: 0 every image written; 1 a texture wrote nothing (no UV triangles, an unsafe texture path, the file exists and `--overwrite` is missing, or an earlier texture of the run wrote or kept the same mask file); 2 a usage error: a bad size, a pattern that matches no texture, a missing scan database; 3 a write failed.

## sdc dilate

```text
sdc dilate <PATTERN>... [--recursive] [--mask <file>] [--kind <colour|normal|data>] [--out <dir>] [--overwrite]
```

Fills the texels outside a mask with colour pulled in from the texels inside it, so mips and filtering don't bleed the empty background into your islands. The masked texels are written back exactly as they were. Use it with the `_uvmask.png` that `sdc uv` writes, or with a `_matid` image.

| Argument | Meaning |
|---|---|
| `<PATTERN>` | An image file, a folder or a glob on disk (`*` and `?` match inside one name). A folder takes the PNG, TGA and TIFF files directly in it. Give several. |
| `--recursive` | With a folder, take the images below it too. |
| `--mask <file>` | Use this mask for every input. Default: the mask beside each input (below). |
| `--kind <colour\|normal\|data>` | Fill every input as this kind, whatever its name says. Default: the kind its suffix gives (below). <!-- D:NS21 --> |
| `--out <dir>` | Where the images go. Default: a `dilated` folder beside each input. |
| `--overwrite` | Replace an existing image, but never an input of the run or the `--mask` file. Otherwise it is kept and reported. |

The mask for `rock_n.png` is `rock_matid.png` (or `.tga`, `.tif`, `.tiff`), then `rock_uvmask.png`, then the same two for the full name `rock_n`. `rock` is the name without its texture suffix, the way Tessalith groups a set. An input with no mask is skipped and says so; a mask of another size than its image is an error for that input. An output that is there is said first: without `--overwrite` such an input is listed as kept, and neither it nor its mask is read. In a `_uvmask` image only 255 counts as inside (127 and 191 are padding, and padding is what gets filled). In any other mask, a texel with red, green or blue above 0 is inside.

How the fill treats the map depends on the suffix, as Tessalith reads it, unless you pass `--kind`. Colour maps are filled in linear light, and so is a name with no suffix Tessalith knows (`rock`, `rock_x`). Normal maps with three or four channels are filled as stored and the filled texels renormalised to unit length. Everything else is filled as stored. The output line says which fill each file got. Alpha is always filled as data. <!-- D:IB9,NS21 -->

Files named `*_matid.*` or `*_uvmask.*`, and any file in a folder named `dilated` below the file, folder or glob you name, are never inputs; a `dilated` folder above what you name doesn't count. Inputs are 8- and 16-bit PNG, TGA and TIFF files; other files a pattern matches are ignored, and a pattern that matches no image is named on stderr: exit 2 if none of the patterns match, exit 1 (the others still run) if only some do. A 32-bit float TIFF is refused. Two inputs that would write the same output file (`rock.png` and `rock.tga`, or one name from two folders with `--out`) are not both written: the first is, and the later ones are refused by name, even with `--overwrite`. An output that would replace any input of the run, or a mask of the run (the `--mask` file or one found beside an input), is refused the same way. If a folder of the run can't be read, no file that is already there is replaced, even with `--overwrite`: fix the access and run again. <!-- D:RX3 --> The output is a PNG with the same name, bit depth and channels (grey, grey and alpha, RGB, RGBA), so `rock_n.png` stays `rock_n.png` and Tessalith still reads its suffix. Each written file prints one line: its path, the kind, the mask and the number of texels filled.

```powershell
sdc dilate textures\rock_n.png
sdc dilate textures\armor --recursive --mask uvmasks\armor_uvmask.png --out filled
```

Exit codes: 0 every image written; 1 an input wrote nothing (no mask, a mask of another size, a float image, a second input for the same output, an output that would replace an input, the file exists and `--overwrite` is missing) or a folder, or an entry in it, can't be read; 2 a usage error: no image matches; 3 a write failed. What can't be read is named on stderr, and the other images are still written; a `dilated` folder doesn't count. <!-- D:RX1 -->

## sdc mip

```powershell
sdc mip resize textures --recursive --max 1024 --out smaller
sdc mip add textures\leaves.dds --kind colour --alpha cutout
sdc mip replace textures\rock_n.dds --kind normal --effort fast
```

The first command writes `textures\armor\iron.dds` to `smaller\armor\iron.dds` if it needs resizing. `resize` drops whole levels, so you can only use sizes the file already holds. For block compression both sides of the new top level must be multiples of 4. Only `resize` supports cubemaps. All three commands refuse arrays. <!-- D:XC1 -->

Only `resize` accepts DXT2, DXT4 and DX10 files marked premultiplied. Tessalith can’t tell when a premultiplied file has no mark. New mips of such a file get wrong colours at transparent edges. <!-- D:XC2 -->

`add` builds the missing mips from the smallest level in the file. `replace` keeps level 0 and rebuilds everything below it. Both go down to 1×1. The format stays the same and every retained level is byte for byte identical. They refuse signed BC6H, A8L8 and RGBA32F because Tessalith has no encoder for them. <!-- D:XC2 -->

`--alpha data` averages colour even where alpha is zero and averages alpha separately. One-bit BC1 alpha rounds to opaque at 128 and transparent black below it. BC2 (DXT3) rounds to the nearest four-bit value. With `cutout`, BC2 stays on the same side of the threshold. <!-- D:XC2,XC3 -->

| Argument | Meaning |
|---|---|
| `<PATTERN>...` | Give DDS files, folders or globs. `*` and `?` match within one name. |
| `--recursive` | Include subfolders. Searches skip `resized` and `mips` below the pattern root. |
| `--max <pixels>` | Required for `resize`. Limit the longer side to this many pixels, at least 1. |
| `--kind` | Required for `add` and `replace`. Use `colour` for linear-light filtering, `normal` for tangent-space normals, `msn` for model-space normals or `data` to average stored values. |
| `--alpha` | Colour only. Choose `opaque` to discard transparency in new levels, `blend` for smooth transparency, `cutout` to preserve coverage or `data` for a mask or gloss. When building levels, you must choose if alpha is below 255 or NaN at level 0 or, for `add`, at the smallest existing level. Otherwise Tessalith assumes opaque. |
| `--effort` | For `add` and `replace`, choose `fast`, `default` or `max` for block compression. Omit the flag for `max`. Uncompressed formats ignore it. | <!-- D:XF2 -->
| `--threshold` | With `--alpha cutout` only. Alpha above this value passes. Default 127, range 0–255. |
| `--out <dir>` | Keep the tree below the folder you name. For a glob the tree starts at the last folder before the first `*` or `?`. A single file goes directly in `<dir>`. Without `--out`, copies go beside each input in `resized` for resize or `mips` for add and replace. |
| `--overwrite` | Replace existing outputs. No output can replace an input or another output of this run. |
| `--dry-run` | Print the same sizes and mip counts without writing. |

Tessalith can work on up to four files at once. It estimates memory use from the DDS headers and reports results in input order. <!-- D:XF3 -->

Searches starting outside `--out` skip that tree, even through folder links. A file link found outside `--out` still protects its target from `--overwrite`. To keep copies inside `--out`, Tessalith refuses `..` after a wildcard and links in the folders it mirrors below `--out`. <!-- D:XC4 -->

Exit 0 includes a DDS that already fits or needs no more levels. It gets a line and no copy. Exit 1 means a file was refused or kept, a folder couldn't be read or some patterns missed. Exit 2 means bad arguments or no DDS matches at all. A write failure gives exit 3. <!-- D:XC3 -->

## sdc png

```text
sdc png <PATTERN>... [--recursive] [--channels split] [--mip <N>] [--clip] [--out <dir>] [--overwrite]
```

Writes the picture inside a DDS as a PNG, so you can check a finished texture by eye. The files are for looking: what compression lost stays lost.

Look at an RMAOS by channel, then check mip 3 of a normal map:

```powershell
sdc png export\textures\pbr\armor\iron_rmaos.dds --channels split --out check
sdc png export\textures\pbr\armor\iron_n.dds --mip 3 --out check
```

The first writes `iron_rmaos.r.png`, `.g.png`, `.b.png` and `.a.png`, the second `iron_n.mip3.png`.

| Argument | Meaning |
|---|---|
| `<PATTERN>` | A DDS file, a folder or a glob on disk (`*` and `?` match inside one name). A folder takes the DDS files directly in it. Give several. |
| `--recursive` | With a folder, take the DDS files below it too. |
| `--channels split` | Write one grey image per channel the format stores, instead of one picture. |
| `--mip <N>` | Write this mip level. Default: 0, the full size. |
| `--clip` | Write a BC6H or float DDS as an 8-bit PNG, with everything outside 0 to 1 cut off. |
| `--out <dir>` | Where the images go. Default: a `png` folder beside each DDS. |
| `--overwrite` | Write over files that are already there. Without it they are kept and [listed](#not-written). |

**Give `--out` a folder outside your source folder.** An export reads every folder below its source, PNG and EXR alike, also where there is no `sdc.toml`. A DDS in a project (a folder with `sdc.toml`, or any folder below it) writes nothing without `--out`. With an `--out` inside a project you get the images and one line on stderr. An export folder without its own `sdc.toml` is fine, also inside a project: an export skips its own output. <!-- D:RK4 -->

What you see:

- **The stored values.** There is no curve, no rebuilt blue for a normal map and no colour profile. Colour under alpha 0 is there too. BC1 is decoded the way an NVIDIA card does it. <!-- D:RK1 -->
- **The channels of the format.** L16 gives a 16-bit grey PNG, even with `--clip`. BC4 and R8 give 8-bit grey PNGs. Two (BC5, RG8) give red and green, with blue 0. BC1 has alpha only when a pixel of that level is transparent. <!-- D:RK2,VW1 -->
- **HDR as EXR.** BC6H and float formats keep their real values. With `--clip`, linear HDR values look darker than in the game, since no curve is applied. <!-- D:RK3 -->
- **A cubemap as one strip** of six faces, in the order +X, −X, +Y, −Y, +Z, −Z. That is the [horizontal strip](Cubemaps.md#crosses-and-strips) Tessalith reads. <!-- D:RK2 -->

With `--out`, the images keep the folders below the folder you name, or below the folders before a glob's first `*` or `?`. A pattern with a `..` after its first `*` or `?`, or a folder below `--out` that is a link, is refused. A file that two patterns name is written once, where the first one puts it. When two inputs would write the same file, the first does and the others are refused by name, even with `--overwrite`. `--overwrite` also replaces nothing while a folder of the run can't be read. <!-- D:RX3 --> Each written file prints one line: its path, the format, the mip level, the size and the channels.

Exit codes: 0 every image written; 1 an image was not written (a pattern without a DDS beside others that have one, a folder or an entry in it that can't be read, a damaged file, a texture array or volume, a mip level the file doesn't have, a project without `--out`, a refused path, a file that is already there); 2 a usage error, such as no DDS file at all; 3 a write failed. The other files are still written.

## sdc pack

```text
sdc pack <FOLDER> --out <dir> [--name <name>] [--max-size <size>] [--keep-main-bsa-free] [--loader-plugin]
```

Packs the `.dds` files under `textures\` of a folder (normally your export folder) into Skyrim SE BSA archives, so a mod uploads as a few files instead of thousands. Everything else stays loose: files outside `textures\`, files that are not `.dds`, and any texture Pack can't store (a name that isn't plain ASCII, a path over 255 bytes, a file over 512 MiB). `sdc pack` lists each of those it scans with its reason <!-- D:IK6 -->, and when any texture couldn't be stored, a successful run prints one summary line on stderr for the whole run, `sdc: warning: <n> files could not be stored and were left loose` (`1 file ... was left loose` for one; exit 0); it skips any `_sdc` folder and a destination nested inside the folder, so files there are not listed. It never changes a loose source file. Archives and Pack's `_sdc` folder go to `--out`; if that is the folder you pack, they land inside it.

| Argument | Meaning |
|---|---|
| `<FOLDER>` | The folder to pack. |
| `--out <dir>` | Where the archives go. Required. |
| `--name <name>` | The base name of the archives. Default: the folder's name. Leave out `.bsa` or `.ba2`; a name ending in ` - Textures`, or longer than 240 characters, is refused. |
| `--max-size <size>` | The largest archive, in bytes or with `K`, `M` or `G`, and a decimal works with a suffix (`1.5G`, `1900M`). A value above the default and up to 2 GiB (`2G`) means the default; more is refused. Default: 2115271393 (1.97 GiB). The limit counts the archive's own bytes. <!-- D:IK4 --> |
| `--keep-main-bsa-free` | Never write `<Name>.bsa`, so you can keep it for meshes and scripts. |
| `--loader-plugin` | Also write a blank `<Name>.esp` (a light plugin) that loads the archives. |

Files go into the archives in the byte order of their lowercase path <!-- D:IK3 -->, and a new archive starts when the next file would push the current one past `--max-size`. <!-- D:IK4 --> The first archive is `<Name> - Textures.bsa`, then `<Name>.bsa`; more archives come in pairs, `<Name>1 - Textures.bsa` and `<Name>1.bsa` with `<Name>1.esp` to load them, then `<Name>2`, and so on. A small mod is one archive. The archives named after `<Name>` load only beside a plugin named `<Name>.esp`, `.esm` or `.esl`; if there is none in the folder or in `--out`, `sdc pack` warns you, and `--loader-plugin` writes one. <!-- D:IK2 --> A texture over 256 KiB is stored in independent blocks, so the [Faster Archives](https://github.com/1001Bits/Faster-Archives) mod can unpack large textures in parallel; the game reads them with or without it. The measured texture archives were about 3% larger. <!-- D:IK10 -->

Pack records what it wrote in `<out>\_sdc`. It replaces only files that record lists and that still match it, and removes only those it wrote itself: what `sdc bsa create` wrote under the same name stays, with a warning. If Pack would write an archive that Create wrote, it stops with exit 2; move or delete that file, or use another `--name`. An archive recorded by Tessalith 3.7.0 or older names no writer: it is never removed, and Pack replaces it only when it holds nothing but `.dds` files under `textures\`, saying so. <!-- D:OX --> A record that is damaged stops the run; before you move or delete it, move the archives to another folder, because without it Tessalith no longer knows which are Create's and a Pack under a name that overlaps can replace them. <!-- D:OX --> If a file at one of the names it is about to write or remove is there and Pack didn't write it, or you changed it since, `sdc pack` stops with exit 2 before publishing anything: move or delete that file, then pack again. An unrecorded `<Name>.esp` of your own is left alone unless `--loader-plugin` would write that name. A byte-identical copy at a recorded path counts as Pack's and can be removed on a later run. <!-- D:IK5 --> A read-only archive Pack would replace or remove, or one of its files that another program has open, stops the run before anything changes. <!-- D:QE --> A pack run again on the same folder rewrites the archives and removes the ones an earlier, larger run of Pack left over. Because files fill the archives in path order, adding or changing one texture can change every archive after it. An `--out` inside the `textures` folder being packed is refused. Two runs into one `--out` at once are refused.

```powershell
sdc pack export\MyMod --out release --max-size 1900M
sdc pack export\MyMod --out release --keep-main-bsa-free --loader-plugin
```

Exit codes: 0 written (even with a texture left loose that Pack could not store, which warns on stderr); 1 cancelled (no archive or plugin was published), or publishing stopped part way, either because a file at an output name changed or was in use, or because an I/O error hit during publishing (the message lists what was already replaced, installed or removed, which may be nothing; pack again to finish); 2 a usage error or a refusal before any output was published (nothing to pack, a size over the limit, a file Pack didn't write, a read-only archive or a link at a name it would replace, another Pack running); 3 a read, write or compress error before publishing started, or a file to replace or remove that another program has open, and a second Ctrl+C. Any run may leave `<out>\_sdc\pack.lock` behind; it is Pack's own file. <!-- D:IK8 -->

## sdc bsa

```text
sdc bsa list <ARCHIVE> [--sha256]
sdc bsa extract <ARCHIVE> --out <dir> [--folder <folder> | --file <name>...] [--overwrite]
sdc bsa create <FOLDER> --out <dir> [--name <name>] [--max-size <size>] [--uncompressed] [--loader-plugin] [--overwrite] [--exclude <rule>...] [--except <rule>...]
```

Looks into a Skyrim SE BSA (version 105) and takes files out of it, so you can check what a mod ships or pull one texture or mesh without opening a GUI. `list` and `extract` never change the archive. `create` packs a folder into new archives.

### sdc bsa list

Prints one header line, then one line per file. The header holds the archive's file name, version, archive flags and file flags in hex, the file and folder counts, and the archive's size, for example `Mod - Textures.bsa  v105  flags 0x7 (folder names, file names, compressed)  file flags 0x2 (textures)  412 files  38 folders  96.4 MiB`. Each file line has tab-separated columns: the size after decoding, the size in the archive, `lz4` or `stored`, and the stored `folder\name`. Lines are sorted by the lowercase stored name. A byte below 0x20 or 0x7F in a name prints as `\x09` and so on, so a name never breaks a line.

| Argument | Meaning |
|---|---|
| `<ARCHIVE>` | The `.bsa` to read. |
| `--sha256` | Put each file's SHA-256 in a first column. This reads and decodes every file, so a big archive takes a while. Without it, `list` reads only each file's sizes, so exit 0 does not prove the data decodes. |

A file whose data can't be read prints `-` in the columns it lacks, `sdc: warning: <name>: <reason>` goes to stderr, and the exit code is 1. The other files still print.

### sdc bsa extract

Writes the files below `--out`, in the same folders the archive stores them in, with the names as stored (case kept). Prints `extracted <n> files (<size>) to <dir>` (`148 B` below 1 KiB, then `KiB`, `MiB` or `GiB` with one decimal) (`extracted 1 file` for one), then `replaced: <n>` and `unchanged: <n>` when they aren't 0. On a terminal it also prints `extracting <done>/<total>` on stderr every 2 seconds.

| Argument | Meaning |
|---|---|
| `<ARCHIVE>` | The `.bsa` to read. |
| `--out <dir>` | The folder the files go into. Created when missing. Required. |
| `--folder <folder>` | Extract only this folder of the archive and everything below it; a `\` or `/` at the end is the same folder (`meshes\armor\`, `meshes/armor/`). Can't be combined with `--file`. |
| `--file <name>` | Extract only this file, by its stored name (`meshes\a.nif`; `/` and `\` are the same, and so are upper and lower case ASCII letters, but `CAFÉ` and `café` are different names). Give it more than once for more files. A name that several entries share takes all of them. |
| `--overwrite` | Replace files that are already there and differ. |

What it will not write, and why <!-- D:IL3 -->:

- **A name that isn't safe:** a `..` part, a drive or leading `\`, a Windows device name such as `NUL`, a control character, a name ending in a dot or a space. Writing it could land outside `--out` or on a device.
- **A path that clashes:** two entries that extract to the same path (the first one wins), or a name that needs a file where an earlier entry's folder is, or the reverse. An entry refused when Extract first looks at `--out` blocks no later entry.
- **A link or a folder at the target,** or a link among the folders below `--out`. Extract never follows a link below `--out`; the `--out` folder itself may be a link.
- **A file that isn't yours to replace:** one that appeared during the run (it wasn't there when Extract looked), and the archive you are reading. Neither is replaced, not even with `--overwrite`, with one gap: Extract recognises the archive by its open file when it first looks at `--out`, so if another program moves that archive onto a file in `--out` during the run, `--overwrite` can replace it.
- **A different file that is already there.** It stays as it is, unless you run again with `--overwrite`.

A file with the same bytes already there counts as `unchanged` and is left alone. Everything Extract refused is listed on stderr:

```text
Not written (2):
  ..\x: the name in the archive is not safe to write (a . or .. part)
  C:\work\out\meshes\a.nif: a different file is there
run again with --overwrite
```

The last line shows only when a row is a different file, because `--overwrite` can't help the others. A name that matches nothing (`--folder` or `--file`) is a usage error that names it, raised before `--out` is created.

```powershell
sdc bsa list "Data\Mod - Textures.bsa" --sha256
sdc bsa extract "Data\Mod - Meshes.bsa" --out unpacked --folder meshes\armor
sdc bsa extract "Data\Mod - Textures.bsa" --out unpacked --file textures\a_n.dds --file textures\a_d.dds --overwrite
```

Exit codes: 0 everything written or unchanged, and a `list` with no unreadable file; 1 cancelled, anything not written, or a `list` file that couldn't be read; 2 a usage error (the file is not a version-105 BSA, its header or tables are cut off or damaged, a folder given as the archive, `--out` is a file, a `--folder` or `--file` that matches nothing); 3 an I/O error (an archive that can't be opened, a listing that can't be written), and a second Ctrl+C. A first Ctrl+C stops `list` and `extract` with exit 1. Extract checks for it before each batch of up to 64 files or 256 MiB, so the batch it is writing finishes first; if that was the last batch, the run ends as if not cancelled (exit 0 when everything was written). After an earlier stop, `Not written` lists only the files refused before the stop, not the ones it never reached. A Ctrl+C before the archive is open and the `--file` names are matched ends sdc at once without exit 1; nothing has been written by then.

### sdc bsa create

Packs a folder of any files (meshes, textures, sounds, scripts, interface) into Skyrim SE archives, so a mod uploads as a few files. Prints one line per archive, `<file name>  <size>  <n> files (<a> LZ4, <b> stored)  flags 0x<archive flags>  file flags 0x<file flags>`, then `wrote <plugin>`, `replaced <archive>` and `removed <name>` for the plugins written, archives replaced and stale archives or plugins removed. `loose: <n> files` (`1 file` for one, as in the archive lines) follows, with one `  <path> (<reason>)` line per file left out. Files Create could not store (a name that isn't plain ASCII, a file over 512 MiB) get the same stderr summary line as in `sdc pack` on a successful run, and the exit code stays 0. On a terminal it also prints `packing <done>/<total>` on stderr every 2 seconds.

| Argument | Meaning |
|---|---|
| `<FOLDER>` | The folder to pack. Its sub-folders become the archives' folders, so put `meshes`, `textures` and the rest directly in it. |
| `--out <dir>` | Where the archives go. Required. |
| `--name <name>` | The base name of the archives, by the rules of [sdc pack](#sdc-pack). Default: the folder's name. |
| `--max-size <size>` | The largest archive, written as for `sdc pack` (`1.5G`, `1900M`, `2G` for the default). Default: 2115271393 (1.97 GiB). A file Create would pack that can't fit on its own in an empty archive (the archive's overhead counts) stops the run (exit 2); the message gives `--max-size <k>K`, a size in KiB that fits, or `--exclude` for the file. <!-- D:IM6 --> |
| `--uncompressed` | Store every file as it is instead of LZ4. |
| `--loader-plugin` | Also write a blank `<Name>.esp` (a light plugin) that loads the archives. |
| `--overwrite` | Allow Create to replace existing archives, and to remove the ones an earlier Create wrote that it no longer needs. |
| `--exclude <rule>` | Leave matching files out. Give it more than once. A rule is `*.psd` (a name, `*` and `?` as wildcards, matched on the file's name at any depth), `source\**` (a path below the folder; `**` stands for any number of folders) or one exact path. A rule that ends in `\` or `/` names that folder and everything below it: `scripts\` is `scripts\**`. Write it without quotes (`scripts\`) or with a forward slash (`scripts/`), because on Windows `"scripts\"` reaches the program as `scripts"`. Upper and lower case are the same. |
| `--except <rule>` | Pack matching files although an `--exclude` rule matches them. Give it more than once. |

An `--exclude` rule that matches no file prints a warning, and so does an `--except` rule that keeps no excluded file. When Tessalith recognizes a likely cause, the warning adds a hint, for example that a one-part rule such as `textures` names a file, so a folder is written `textures\` or `textures\**`. <!-- D:IM4 -->

Files fill the archives in this order: everything that is not a texture first, then the textures, each in the byte order of its lowercase path. The first archive is `<Name>.bsa`. A texture that doesn't fit the open `<Name>.bsa` goes into `<Name> - Textures.bsa`, and a file that doesn't fit what is open starts `<Name>1.bsa`, then `<Name>1 - Textures.bsa`, `<Name>2.bsa` and so on. The numbered archives need a plugin of their own name to load, so Create writes `<Name>1.esp`, `<Name>2.esp` and so on; `--loader-plugin` adds `<Name>.esp` for the first ones.

LZ4 archives store seven folders as they are: `interface`, `music`, `scripts`, `seq`, `shadersfx`, `sound` and `strings`. The 17 stock game archives keep every file in those folders uncompressed, so Create does the same. Everything else is LZ4. A texture over 256 KiB is stored in independent blocks, as in `sdc pack`.

What stays loose: a file directly in the folder (it has no folder to go in), a file `--exclude` leaves out (listed as `(excluded)`), and any file Create can't store (a name that isn't plain ASCII, a path over 255 bytes, a file over 512 MiB). Create never changes a loose file. An `--out` inside the input is refused unless it is the input folder itself. For a same-folder upload, remove only the loose copies of files that were packed, since they override the archives in game. Ship picked, excluded and unpackable files loose.

Create lists the archives it asks to replace or remove and requires `--overwrite`, which answers both questions in advance, including when packing finds another pre-existing archive to replace. With `--overwrite` each one is named on stderr as `planned to replace or remove: <archive> (...)` before it is moved; a run that fails after that line, for example on a file over `--max-size`, has not replaced anything unless its error says so. A read-only archive that Create would replace or remove stops the run with exit 2, with or without `--overwrite`, before anything is moved. A file that first appears during packing, a link or a folder blocks Create at an archive name the run will write. Create keeps these entries at stale archive names and prints a warning.

If an existing entry at a planned loader `.esp` name fails the record check, Create keeps it and prints a warning. Create replaces a matching recorded loader it still needs and may remove one that Create wrote when it becomes stale. A loader also stays while an archive of its name stays that the run does not write (`sdc pack` does the same). A stale loader stays, with a warning that says why, when it has changed, when another pack's record also lists it (by its name or by another name for the same file, such as a Windows short name), or when its ownership can't be checked. Other unrecorded plugins stay as they are. Give the `--exclude` and `--except` rules on each run.

Create packs any files, starts with `<Name>.bsa` and requires `--overwrite` to replace archives. Pack packs only `.dds` files under `textures\`, starts with `<Name> - Textures.bsa` and replaces without a flag the matching recorded archives it wrote itself, and those of Tessalith 3.7.0 or older that hold only `.dds` files under `textures\`; it stops at one that Create wrote. The two commands share one record per base name in `<out>\_sdc`, which names the writer of each file; neither removes or replaces what the other wrote without your consent (`--overwrite` for Create, **Replace** in the window). <!-- D:OX --> Two names can share an archive file name (`X1 - Textures.bsa` is `X1`'s and also the second textures archive of `X`). Once Create has written, or started to write, such a file under one name, Pack under the other stops every time a file is there, even one Pack wrote after you deleted Create's, unless it would write the very bytes its own record lists there. <!-- D:QE --> The window offers **Replace** only when the archive still matches Pack's own record; otherwise it refuses too: move the file away, or use another folder or name. <!-- D:OX -->

Choose either example.

```powershell
sdc bsa create export\MyMod --out release --loader-plugin
sdc bsa create export\MyMod --out release --exclude *.psd --exclude source\** --except source\keep.txt
```

Exit codes: 0 written (even with a file left loose that Create could not store, which warns on stderr); 1 cancelled, or publishing stopped part way (the message lists what was already written and what was kept aside; run the same create again); 2 nothing to pack (the message lists every loose file and why), a file in an archive's way, or another refusal before anything was published; 3 a read, write or compress error, and a second Ctrl+C.

## sdc nif

```text
sdc nif <command> <FILE>... [-o <folder>] [--data <folder>...] [--mo2 <instance> [--profile <name>]] [--json]
```

Reads, checks, changes, converts and draws Skyrim SE meshes, for authors who script their mesh work and for agents. `tessalith.exe` does the work without a window, so it must be in the folder of `sdc.exe`, from the same release. <!-- D:OA -->

Start with a look at a mesh, then change it:

```powershell
sdc nif info meshes\clutter\bucket02a.nif
sdc nif set meshes\clutter\bucket02a.nif glossiness=30 flag.Double_Sided=on -o C:\Work\out
sdc nif render C:\Work\out\bucket02a.nif --mo2 C:\MO2 -o C:\Work\pictures
```

Notice: `info` prints `name=value` lines, and `set` takes them back. Put quotes around one with a space: `"shader_type=Environment Map"`.

| Command | What it does |
|---|---|
| `info` | Shapes, shaders, flags, texture slots, nodes with the node above each, collision, extra data, clips. |
| `check` | [What is wrong](#check-a-mesh) with a mesh, each with its fix, if there is one. It looks for the textures only with `--textures`. It [compares the bones of an animated mesh](#check-the-bones-of-an-animated-mesh) with its skeleton. |
| `diff <old> <new>` | The [blocks, fields and shape numbers](#compare-two-meshes) in which two meshes differ. |
| `dump` | Every field of every block, collision and animation included. `--block 5` shows one block, `--full` long lists whole. |
| `render` | [Pictures](#draw-a-mesh) of a mesh, as the 3D view shows it. |
| `set` | [Changes values](#change-values), [vertex colours](#edit-vertex-colours-in-python) or [clips](#make-a-door-that-opens). |
| `export` | The shapes as arrays in an `.npz`, for Python. |
| `shape` | [Puts a shape from an `.npz` into a mesh](#put-a-shape-into-a-mesh), in place of one or as a new one. |
| `clips` | The animations of nodes as text (`.clips.json`). |
| `move` | [Puts nodes and shapes under another node](#move-a-node-under-another), or the bones where the skeleton has them. |
| `copy`, `remove` | Copy a shape, node or extra data into another mesh with all it uses, or delete one. |
| `new`, `node`, `order` | Start an empty mesh, add a node, put the children of a node in order. |
| `collision` | [Makes collision](#add-collision) from the shapes. |
| `convert` | [Makes SE meshes](#convert-le-meshes) from LE ones. |

`sdc nif <command> --help` lists the options of each.

### Check the bones of an animated mesh

A mesh with a behaviour graph, such as a bow, a trap or a mill, is moved by a skeleton. When a bone of the mesh is below another bone than in the skeleton, its part doesn't follow the bone above it in game, although a picture of the mesh looks right. `check` warns about that, and [`sdc nif move bow.nif --as-skeleton -o out`](#move-a-node-under-another) puts them right. <!-- D:OW1,QB2 -->

```powershell
sdc nif check meshes\weapons\mybow\bow.nif --mo2 C:\MO2
```

- **The skeleton is found** through the project the mesh names: first in `--mo2` or `--data`, where the file that wins counts as in the game. Then, and without them, in the mesh's own data folder (the folder that holds `meshes`); for a mesh in an archive, in the archive's folder and then the archive. `--data` looks at loose files only. <!-- D:OW2 -->
- **A note says when the bones weren't checked,** and why. It doesn't change the exit code. When files weren't found and you check several meshes, the text has one line for all of them at the end; `--json` keeps the note in each row. <!-- D:OW2 -->
- **Not checked:** worn meshes with projects below `AuxBones` (tails, SOS, TNG), and meshes without a behaviour graph, such as armour. <!-- D:OW1 -->
- **Only the command checks this,** not the editor in the window. <!-- D:OW1 -->

### Name the meshes

- **A file or a folder.** Add `--recursive` for the folders below it. `diff`, `dump`, `copy`, `remove`, `move`, `node`, `order` and `collision` take single files. <!-- D:KS5 -->
- **A mesh in an archive:** `Mod.bsa\meshes\clutter\cup.nif`, or `Mod.bsa\meshes\clutter\*.nif` for all of a folder. You don't have to extract it. <!-- D:KS1 -->
- **A mesh of your load order:** `meshes\clutter\cup.nif` with `--mo2 <instance>`. It is the copy the game would load, archives included. A load-order file or INI that can't be read stops the command, and the message names it. `--data <folder>` looks in a folder like the game's Data folder instead, at loose files only. <!-- D:KS2 -->
- **A shape or node inside a mesh:** by its name, or by `#` and its number in `info`. Put quotes around that one, `"#5"`: PowerShell takes a bare `#` for a comment. A number is for one mesh, so `set` refuses it for several.

### Where the files go

- **The input files stay as they are.** The new ones go below `-o`, laid out like the input, so the output folder can't be the input folder. <!-- D:KB5 -->
- **A file that is there already is kept and listed.** Add `--overwrite` to replace it. <!-- D:KB6 -->
- **A change that adds an error to the mesh writes nothing** and shows the error. `--allow-errors` writes it all the same. <!-- D:KB4 -->
- **`--dry-run` writes nothing** and shows what would change.
- **A mesh from your load order or from an archive keeps its game path:** `meshes\clutter\cup.nif` goes to `out\meshes\clutter\cup.nif`.

### Check a mesh

`check` reads the shader values, the geometry and the node tree, and [compares the bones of an animated mesh](#check-the-bones-of-an-animated-mesh) with its skeleton. <!-- D:OY,OW -->

- **Errors** (exit 4): a triangle corner past the vertices, also in a skin partition; a vertex position, or a place, rotation or scale, that is no number; a node that is its own ancestor, or a block that is a child twice; a shape that `render` could not draw (one that counts no vertices or triangles of its own is only a warning); and the shader faults the editor shows.
- **Warnings**, among them: scale 0; a bounding sphere that is empty or doesn't hold the vertices (the fix gives the values for `set --block`); normals without length, UVs that are no number or all in one point; triangles that face against their normals; an alpha test with threshold 255 that no controller moves, which leaves only fully opaque pixels; collision while the BSXFlags lack the Havok bit; Parallax without a height map; bone weights that add up to something else than 1 (a vertex with no weight at all is not listed: the game's own meshes have such); a shape very far from all others.
- **`--textures`** also lists the textures that `--mo2`, `--data` or the mesh's own folder can't give, with shape and slot.

`set`, `copy`, `remove`, `node`, `order` and `convert` use the same errors: a change that adds one writes nothing.

### Move a node under another

```powershell
sdc nif move mill.nif --block Blade1 --block Blade2 --under Rotor -o out
sdc nif move bow.nif --as-skeleton --mo2 C:\MO2 -o out
```

- **Nothing moves in the world:** the numbers are worked out from the new parent. `--keep-local` leaves them as they are instead. <!-- D:QB1 -->
- **`--as-skeleton`** finds the skeleton as `check` does and gives each bone the parent it has there. <!-- D:QB2 -->
- **Refused:** the root, a node below itself, and a place that can't be told, for example under a node with scale 0. <!-- D:QB1 -->
- **Read the notes.** A clip that moves, turns or scales the node can now mean something else, when the new parent is placed differently. A node that comes under or leaves a node that a clip or controller moves, shows or hides can start or stop doing so with it. A shape can get another 3D index. A switch node keeps the place empty, and it can hide or show what goes below it. Below a `NiBillboardNode` a part turns with the camera. <!-- D:QB1 -->

### Compare two meshes

`diff` pairs blocks by name, number and place in the tree, and only what is then left under one parent by type and order, so a block that only got another number is no difference. `set` changes no number, so its own list of changes pairs by number. For each shape it names the arrays whose values differ, how many values, and the largest difference. Bone weights are compared bone by bone: each vertex's weight on each bone is one value, and a renamed bone is still the same one. Files too large to compare in full get a line saying so (`notes` in `--json`). Between an LE mesh and its SE one, what the conversion only rounds is not listed. With `--json` a shape's numbers are a change of their own: `{"geometry":{"vertices":[4,4],"triangles":[2,2],"arrays":[{"name":"positions","values":1,"largest":0.5}]}}` (`largest` is null when the arrays are of other lengths, when a value that differs is no number, and for triangle corners). A shape's block can so have two entries in `blocks`, one with its fields and one with its geometry; the changes of `set --json` can have `geometry` too. A removed block has its number in the old file, every other entry the number in the new one. <!-- D:OY -->

### Change values

```powershell
sdc nif set meshes\armor\iron "shader_type=Environment Map" slot5=textures\cubemaps\chrome_e.dds -o C:\Work\out
```

- **Without `--shape` and `--node` every shape is changed.** Give either one more than once to name several. A mesh that lacks one of them is listed as failed. <!-- D:KB2 -->
- **Slots count from 1:** `slot1` is the diffuse, `slot2` the normal map, `slot5` the cubemap, `slot6` its mask.
- **A value that changes over time:** `animate.emissive_multiple=0:0.5,1:2,2:0.5` gives seconds and values; a colour is `r/g/b`. A new controller loops. One that is there keeps its frequency and its cycle, and a note says when the line then doesn't play as written. One that is switched off has no line in `info`, and `set` switches it on. `info` shows the line a mesh has, and `=none` removes it. A value that a clip drives is refused: change the clip in the window. The values are `refraction_strength`, `env_map_scale`, `glossiness`, `specular_strength`, `emissive_multiple`, `shader_alpha`, `uv_offset.u`, `uv_offset.v`, `uv_scale.u`, `uv_scale.v`, `specular_color`, `emissive_color` and `alpha.threshold`. <!-- D:QB3 -->
- **Transparency:** `alpha.flags` and `alpha.threshold` make the alpha property on a shape that you name with `--shape` and that has none, and a note says so. Without `--shape` such a shape is skipped, and a file fails when none of its shapes has the property. <!-- D:QB4 -->
- **`name=` renames** one shape or node, also where the file's own clips and palettes name it. <!-- D:KD6 -->
- **For a field that `info` doesn't show,** find its path with `dump` and set it on one block of one file: `sdc nif set a.nif --block 5 "Rigid Body Info.Mass=4" -o out`. <!-- D:KD7 -->
- **One vertex** is such a field: `"Vertex Data[12].Vertex=1,2,3"` on an SE shape (on its `NiSkinPartition` block when it is skinned), `"Vertices[12]=1,2,3"` on the data block of an LE one. The bounding sphere stays as it was; `check` tells when it no longer holds the vertices.

### Edit vertex colours in Python

1. `sdc nif export cup.nif -o work` writes `work\cup.npz`.
2. Change the colours of a shape, here one named `Cup`:

   ```python
   import numpy as np
   z = dict(np.load("work/cup.npz"))
   z["Cup_c"][:, 3] = 1.0   # columns: red, green, blue, alpha
   np.savez("work/cup-new.npz", **z)
   ```

3. `sdc nif set cup.nif --npz work\cup-new.npz -o out` writes the mesh.

A shape without vertex colours has no `_c`. To give it some, add an array of ones, `np.ones((len(z["Cup_v"]), 4))`, and change that.

Only colours (`_c`) and eye data (`_eye`) go back in, and only for a shape whose vertices are unchanged. An `.npz` of another mesh, which fits no shape, fails with "nothing applied". Move many vertices, UVs or weights in a 3D editor. <!-- D:KR5,OY -->

`export` leaves a triangle that names a vertex past the last out, and passes a position that is no number on; its row says so.

The arrays of a shape: `_v` positions, `_uv`, `_n` normals, `_tan`, `_bit`, `_t` triangles, `_c` colours, `_eye`, `_tex` texture paths, `_world` its place (with the rotation of the top node, which the game leaves out), and for a skin `_W` weights, `_bones`, `_skin2bone`, `_root2skin`, `_part`. `names` lists the shapes and `blocks` their block numbers. `_tan` points along the V of the UVs and `_bit` along their U, as the file names them. `nodes`, `nodeparents` (an index into `nodes`, -1 for none) and `nodeworld` are the node tree. <!-- D:KR2 -->

### Put a shape into a mesh

```powershell
sdc nif shape lantern.nif --from Frame.npz --replace Lantern:0 -o step1
sdc nif shape step1\lantern.nif --from Glass.npz --like Lantern:0 -o step2
sdc nif shape cuirass_1.nif --from Torso.npz --replace Torso -o new
```

- **`--replace`** gives the shape new vertices and triangles, in any number. Its name, place, shader, textures, alpha, extra data and collision stay. <!-- D:QC1 -->
- **`--like`** makes a new shape with a copy of that shape's shader, texture set and alpha, named as in the `.npz`, under the same node (`--under` for another). It has no place of its own: `_v` counts from the node. <!-- D:QC1 -->
- **The arrays** are those `export` writes: `<name>_v` and `_t`, and `_uv`, `_n`, `_c`, `_tan`, `_bit` as far as there are any. `_v`, `_n` and `_tan` count from the shape, not from the root; `_world` is not applied. A note says where the shape stands when that isn't at the root, or when `_world` says otherwise. UVs have V downwards. A triangle's front is where its corners run counterclockwise. An `.npz` with several shapes needs `--name`. <!-- D:QC2 -->
- **Sdc works out** the tangents when there are none (give `_tan` and `_bit` both or neither), the bounding sphere and the vertex layout. A normal that is no unit vector is made one. <!-- D:QC3 -->
- **A skinned shape** takes weights too: `_W` (vertices x bones) and `_bones` (a name for each column), as `export` writes them. At most 4 bones pull a vertex: the largest weights stay and are made to add up to 1, and a note says for how many vertices. <!-- D:QD1 -->
- **Bones are found by name** in the mesh. Where a bone stands against the shape (its bind) comes from `_skin2bone`, else from the replaced shape; `_root2skin` likewise. A new bone therefore needs `_skin2bone`. A note names the bones the shape no longer hangs on and the new ones. A column without any weight whose bone or bind is missing is left out. <!-- D:QD2 -->
- **Body parts** come from `_part`, one number for each triangle. Without it each triangle has the part of the old triangle nearest to it, and a note says so when there were several. <!-- D:QD4 -->
- **Partitions** hold at most 60 bones, as the game's do, and Sdc makes as many as it needs. <!-- D:QD3 -->
- **A skinned shape has no place of its own:** `_v` is where `export` writes it, and `_world` plays no part. <!-- D:QD6 -->
- **Refused:** a corner past the vertices, a value that is no finite number, more than 65,535 vertices or triangles, no UVs when the shader has textures, no normals unless the normal map is in model space, eye data, FaceGen heads, and an output that is the `.npz` itself. For skins also: a vertex of a triangle without weight (one in no triangle may be without, as in the game, and a note counts them), a skin with levels of detail as trees have, a bind of the shape that is no finite number or has no scale, a negative weight, a bone the mesh lacks or has no bind for, weights for a static shape or none for a skinned one, and a skin that another shape shares. A note names arrays it doesn't take. <!-- D:QC4,QD1,QD2,QD6 -->

After it, `.tri` and BodySlide files made for the old vertices no longer fit, and the collision is as it was: `sdc nif collision --replace` makes it anew. <!-- D:QC5 -->

From Blender, this script writes the active object as `<name>.npz` beside the `.blend` file (a `:` or another character a file name can't have becomes `_` in the file's name). Save the file first. The object needs a UV map; its active colour attribute, if it has one, becomes the vertex colours. +Z is up and 1 game unit is 1.42875 cm.

**Skin weights** are the object's vertex groups, one for each bone and named as the bone; an object without groups is written as a static shape. Delete groups that are no bones. The script leaves an armature modifier out, so a pose does not count; an armature that acts another way (as the parent) must be in its rest pose. Leave `PLACE` at `None`: build the object so that its coordinates are the export's `_v` times 0.0142875.

**Where it lands.** `_v` counts from the shape, so Blender's origin becomes the shape's zero point (with `--like`, the zero point of its node). Many shapes stand somewhere else than the mesh's zero point, and `sdc nif shape` says so in a note with the place. For such a one, model where the part is to be in the mesh, run `sdc nif export` on the mesh, put the `.npz` beside the `.blend` file and set `PLACE` to its name and the shape's (with `--like`, the node's). The script then counts `_v` from that place.

```python
import bpy, mathutils, re, numpy as np
CM = 1.42875  # one game unit
PLACE = None  # for a shape that has a place of its own: ("dagger.npz", "Scb")
obj = bpy.context.active_object
place = mathutils.Matrix()
if PLACE:
    z, at = np.load(bpy.path.abspath("//" + PLACE[0])), PLACE[1] + "_world"
    of = z[at] if at in z else z["nodeworld"][list(z["nodes"]).index(PLACE[1])]
    place = mathutils.Matrix(of.tolist())
units = mathutils.Matrix.Scale(100 * bpy.context.scene.unit_settings.scale_length / CM, 4)
into = place.inverted() @ units @ obj.matrix_world
posed = [m for m in obj.modifiers if m.type == "ARMATURE" and m.show_viewport]
for m in posed:  # the game poses the mesh itself
    m.show_viewport = False
mesh = obj.evaluated_get(bpy.context.evaluated_depsgraph_get()).to_mesh()
for m in posed:
    m.show_viewport = True
turn = into.to_3x3().inverted().transposed()  # for normals
mirrored = into.determinant() < 0
uv = mesh.uv_layers.active.data
colour = mesh.color_attributes.active_color  # vertex colours, if it has some
keys, verts, tris, of = {}, [], [], []
for t in mesh.loop_triangles:
    for i in (reversed(t.loops) if mirrored else t.loops):
        v = mesh.loops[i].vertex_index
        n = tuple((turn @ mesh.corner_normals[i].vector).normalized())  # sharp edges have two
        key = (v, *uv[i].uv, *(round(x, 2) for x in n))  # and so do UV seams
        rgba = ()
        if colour:
            rgba = tuple(colour.data[i if colour.domain == "CORNER" else v].color_srgb)
            key += tuple(round(x, 3) for x in rgba)
        if key not in keys:
            keys[key] = len(verts)
            verts.append((*(into @ mesh.vertices[v].co), uv[i].uv[0], 1 - uv[i].uv[1], *n, *rgba))
            of.append(v)
        tris.append(keys[key])
a = np.array(verts, np.float32)
out = {obj.name + "_v": a[:, :3], obj.name + "_uv": a[:, 3:5], obj.name + "_n": a[:, 5:8],
       obj.name + "_t": np.array(tris, np.int32).reshape(-1, 3)}
if colour:
    out[obj.name + "_c"] = a[:, 8:]
if PLACE:
    out[obj.name + "_world"] = np.array(place, np.float32)
if obj.vertex_groups:  # the skin
    W = np.zeros((len(of), len(obj.vertex_groups)), np.float32)
    for row, v in enumerate(of):
        for g in mesh.vertices[v].groups:
            W[row, g.group] = g.weight
    out[obj.name + "_W"] = W
    out[obj.name + "_bones"] = np.array([g.name for g in obj.vertex_groups])
file = re.sub(r'[\x00-\x1f<>:"/\\|?*]', "_", obj.name) + ".npz"
np.savez(bpy.path.abspath("//" + file), **out)
```

### Draw a mesh

```powershell
sdc nif render body.nif cuirass.nif --together --view front --view back --mo2 C:\MO2 -o pictures
```

- **Views:** Z is up and an actor faces +Y. `front` (yaw 0) looks from +Y towards -Y, which for furniture may be the back. A positive yaw moves the camera towards -X, a positive pitch lifts it; zoom 2 stands half as far away as 1; the field of view is 50 degrees over the height. As yaw,pitch,zoom: `three-quarter` 35,15,1, `front` 0,5,1, `back` 180,5,1, `left` 90,5,1, `right` -90,5,1. <!-- D:OZ6 -->
- **`--show`** draws the values the shader of Community Shaders works with: colours aren't the texture's bytes, and hair shows its strand direction as the normal and a darker colour. <!-- D:OZ6 -->
- **Not drawn as in the game:** a Skyrim LE mesh isn't drawn (`sdc nif convert` first), and a billboard doesn't turn to the camera. <!-- D:OZ6 -->
- **The light is a studio with soft boxes,** so metal has something to reflect. `--hdri <file.hdr>` takes your own. <!-- D:KJ1 -->
- **Give `--mo2` or `--data` for the textures.** Without them only the folders above the mesh, or its archive, are searched. <!-- D:KJ6 -->
- **Exit 1 means that the picture isn't what the game shows,** for example because a texture is missing. The picture is there, and its row says why. `--allow-missing` makes a missing texture a note. <!-- D:KJ5 -->
- **Leave a shape out,** a scabbard for example: `--hide Scabbard`, more than once for more. Give the whole name (case counts) or `#` and the block number, which with `--together` means that block of every file. A name that no file has fails; a file without it is drawn. <!-- D:OZ5 -->
- **Parts that a switch node doesn't show aren't drawn,** and a note names them. <!-- D:OZ4 -->
- **A door in motion:** `--clip Open --at 0,0.5,1` makes a picture for each second you name.
- **Collision:** `--collision over` draws it over the model, `only` in place of it. Blue stands still, orange follows its node, green is moved by physics, purple is a trigger. <!-- D:KW3 -->

To see clipping, put a skinned mesh in the pose of an animation: <!-- D:KZ1 -->

```powershell
sdc nif render cuirass.nif --mo2 C:\MO2 --pose meshes\actors\character\animations\sneakmtidle.hkx --skeleton "meshes\actors\character\character assets\skeleton.hkx" --at 0,1 -o pictures
```

Take the skeleton of the creature the animation was made for: an animation holds numbers of bones, not their names. A note tells when the two name different skeletons and the animation has another number of tracks than the skeleton has bones. <!-- D:KZ2,KZ4 -->

A mesh with an animation of its own (a bow, a door) hangs as its own nodes have it, as in the game: a bow with a bone under the wrong node folds up. Under the skeleton of an actor (its root bone is `NPC Root [Root]`) every mesh hangs as the skeleton has it, also one with an animation of its own for a glow or a fade. <!-- D:OZ1 -->

### Make a door that opens

This makes a door from a mesh that has none of the moving parts. Its shape is called `Door01:7`, and its hinge is where the mesh has its zero point.

If the mesh has collision already, delete that first, or it stays in the doorway when the door opens. `sdc nif dump door.nif` shows the number of its `bhkCollisionObject`, here 6: `sdc nif remove door.nif --block 6 -o step0`. Take `step0\door.nif` in step 1.

1. Add a node as the hinge, with the door in it. `--at` is its place, and the door itself doesn't move:

   ```powershell
   sdc nif node door.nif --name Hinge --at 0,0,0 --holds "Door01:7" -o step1
   ```

2. Write the two clips as `door.clips.json`. Times are seconds, turns are degrees:

   ```json
   {"format": "tessalith-clips-1", "clips": [
     {"name": "Open", "stop": 1, "text_keys": [[0, "Sound: DRSWoodSingleLight01Open"]],
      "tracks": [{"node": "Hinge", "rotation": {"z": {"type": "linear", "keys": [{"t": 0, "v": 0}, {"t": 1, "v": -90}]}}}]},
     {"name": "Close", "stop": 1, "text_keys": [[0, "Sound: DRSWoodSingleLight01Close"]],
      "tracks": [{"node": "Hinge", "rotation": {"z": {"type": "linear", "keys": [{"t": 0, "v": -90}, {"t": 1, "v": 0}]}}}]}]}
   ```

3. Put them in: `sdc nif set step1\door.nif --clips door.clips.json -o step2`
4. Add collision that follows the hinge:

   ```powershell
   sdc nif collision step2\door.nif --node Hinge --use animated --box all --material WOOD -o step3
   ```

5. Look at it: `sdc nif render step3\door.nif --mo2 C:\MO2 --clip Open --at 0,1 --collision over -o pictures`. The orange box turns with the door.

Notice: a DOOR or CONT record plays clips named exactly `Open` and `Close`. 246 of the game's 309 doors work this way, without any `.hkx`.

To change the clips of a mesh that has some, write them out with `sdc nif clips`, edit the text and give it back to `set --clips`. What you leave out stays as it is. `"remove": true` takes a clip or a track out. <!-- D:KV2 -->

### Move an activator from a script

An activator usually needs a behaviour file, and the game has eight that fit any mesh. Name the clips of your mesh as the behaviour expects them and add a `BSBehaviorGraphExtraData` with its path: copy that block with `sdc nif copy` from a mesh that has it. `info` shows its number and the path. I read these from the game's files, and none is tried in the game yet.

| Behaviour | Clips the mesh needs | Events a script can send |
|---|---|---|
| `GenericBehaviors\AutoPlay.hkx` | AutoPlay, AutoLoop, AutoFadeOut; for the one-off AutoOneOff, AutoOneOffLoop | StopEffect, Reset, AutoOneOff |
| `GenericBehaviors\IdleTransIdleBack.hkx` | AnimIdle01, AnimTrans01, AnimIdle02, AnimTrans02 | PlayAnim02, PlayAnim01, TransitionAnim |
| `GenericBehaviors\StagesNoLoops\StagesNoLoops.hkx` | stage1, stage2, stage3 | stage2, stage3 |
| `GenericBehaviors\WaitPlayIdleAway\WaitPlayIdleAway.hkx` | Wait, Play, Idle, Away | Play, Away |
| `GenericBehaviors\IdlePlayIdle.hkx` | AnimIdle, AnimPlay | PlayAnim01 |
| `GenericBehaviors\ChooseRandomAnim3\ChooseRandomAnim3.hkx` | anim1, anim2, anim3 | none |
| `Magic\BeginLoopEnd.hkx` | mBegin, mLoop, mEnd | StopEffect, RestartEffect |
| `Magic\IdleOnLoad.hkx` | mIdle | none |

### Add collision

```powershell
sdc nif collision barrel.nif --use clutter --hull all --material WOOD --mass 8 -o out
sdc nif collision house.nif --use static --mesh all --material STONE -o out
```

- **Pick the shape by what the thing does.** `--box`, `--sphere`, `--capsule` and `--hull` go around a shape and work for everything. `--mesh` takes the triangles themselves, for walls and floors: physics can't move it. <!-- D:KW5,KX1 -->
- **`--use`** is `static`, `clutter`, `weapon` or `animated` (a door). It sets the layer and every other value to what most of the game's meshes of that kind have.
- **`--material` decides the sounds:** `WOOD`, `STONE`, or `Lid=WOOD` for one shape.
- **A mesh that has collision is refused** unless you add `--replace`. <!-- D:KW6 -->

### Convert LE meshes

```powershell
sdc nif convert C:\Work\OldMod\meshes --recursive -o C:\Work\NewMod\meshes
```

- **Meshes that are for SE already are left out,** so copy those yourself. <!-- D:KY7 -->
- **A skinned mesh that may be hair, a head, brows, eyes or a mouth is refused until you say which:** `--head-part` for those, `--no-head-part` for armour, clothes and creatures. The game needs another kind of shape for head parts, and a wrong one shows no error. <!-- D:KY4 -->
- **Read the notes.** They name what an SE mesh can't keep and what else needs work, such as an `.hkx` for LE.

### Read it from a program

With `--json` each mesh or picture is one line on stdout, and the last line is the result. This is a `set` of one value:

```json
{"row":"set","path":"cup.nif","out":"out\\cup.nif","state":"written","changes":[{"block":10,"kind":"BSLightingShaderProperty","change":{"fields":[{"name":"glossiness","was":"33","now":"5"}]}}],"skipped":[],"notes":[],"findings":[]}
{"cancelled":false,"exit_code":0,"failed":0,"files":1,"kept":0,"kind":"result","schema":1}
```

- **A `picture` row** has `camera`: its `position`, `direction` and `fov_y` in degrees, in the mesh's space. A picture that was kept has none. <!-- D:OZ7 -->
- **`row`** is the command that made it (`info`, `check`, `diff`, `set`, `export`, `clips`, `convert`), `block` for `dump`, `blocks` for the ones that change the blocks of one mesh and for `set --clips`, `picture` for `render`, or `failed`, which has a `path` and a `why`.
- **`state`** is `"written"`, `"would_write"` or `"unchanged"`. For a file that was kept or refused it is an object with the reason: `{"kept":"..."}` or `{"refused":"..."}`.
- **Without `--json`** the same rows are text on stdout, and the count of files is on stderr.
- **An error that stops the command** is the [error object](#error-messages) instead.
- **PowerShell garbles letters like ä or 門** when a script reads the output. Run `[Console]::OutputEncoding = [Text.Encoding]::UTF8` first.

Ctrl+C ends a command after the mesh it is at, so one that changes a single mesh still finishes. <!-- D:OA7 -->

Exit codes: 0 done; 1 a mesh failed, was refused or kept, or you cancelled before the last one; 2 a wrong argument, and nothing was started; 3 a crash; 4 `check` found an error. <!-- D:KB8 -->

### What it can't do

Make UVs or weights (`nif shape` takes the ones you made), change FaceGen heads, read .fbx, .obj or .blend files, write `.hkx` files, or change LE meshes other than converting them (single values of an LE block `set --block` still changes). I tried doors, collision and converted meshes in the game and they work there, but look at yours in the game too before you release it. <!-- D:OC1,OC2,OC3,OC5 -->

## Cubemaps from the command line

Cube sources, layouts and `cubemap.*` keys are on [Cubemaps](Cubemaps.md). On the command line:

- Every `cubemap.*` key works with `--set`, for example `--set "file:**/chrome_e*.cubemap.style=vanilla_metal"`.
- A cube DDS is skipped like any DDS unless you set `reencode`.
- `sdc cubemap-marker` makes the dynamic marker.
- `sdc status` and `sdc validate` check cube files you already have.

### sdc cubemap-marker

Every target accepts the marker's legacy RGBA8 format. With `--target`, `sdc` checks that the target loads. Without it the marker has no target. <!-- D:XE8 -->

```text
sdc cubemap-marker [--target <id>] [--color <R,G,B>] [--roughness <0..1>] -o <file.dds>
```

Writes the 152-byte 1×1 dynamic-cubemap marker that Community Shaders and ENB read as "reflect the live scene" ([what it is](Cubemaps.md#dynamic-marker)). The bytes equal what the GUI's **Make marker cube…** writes.

| Flag | Default | Meaning |
|---|---|---|
| `--color <R,G,B>` | `0,0,0` | The reflection colour as raw 0 to 255 code values on the +X face. +Y stays black, so the file is always a marker. |
| `--roughness <0..1>` | none | Stored in alpha. Leave it out and Community Shaders uses its defaults. |
| `-o`, `--out <file>` | required | The DDS file to write. |
| `--overwrite` | off | Replace the file even when it isn't a marker Tessalith could have written. |

```powershell
sdc cubemap-marker --color 200,200,210 --roughness 0.3 -o textures\cubemaps\steel_e.dds
```

An existing marker of any colour is replaced. Any other file there is kept and listed under [Not written](#not-written) unless you pass `--overwrite`; a file Tessalith can't read is always kept. <!-- D:FO12 --> Exit codes: 0 written; 1 kept (such an existing file); 2 usage error (a bad colour, a roughness outside 0 to 1); 3 the write failed.

### Checking cube files

`sdc status` reports these cube header issues. `sdc validate` fails the file with `VAL-HEADER`.

- a cube wider than 1 pixel with only one mip (a 1×1 marker is fine);
- a flat 2D texture named `_e`, or under `textures\cubemaps\`, where a cube is expected: exit 4, because the game reads those files as cubes <!-- D:FM22 -->;
- a 1×1 cube whose +Y isn't black (Community Shaders shows a nearly black static reflection);
- a cube in an sRGB format.

`sdc validate` judges a cube file as a `cubemap` unless you pass `--subtype`. A marker passes.

## Packing and helpers from the command line

[Texture packing](Texture-Packing.md) explains what packs and what a helper is. On the command line:

- `--set packing.fill.metallic=255` fills a channel for a whole run. The GUI does it per output on the set editor's card.
- `--set "file:**/<name>.helper.role=opacity"` marks a file as a helper; `helper.*` takes the `file:` form only ([keys](Project-Config.md#files)). The same keys on a `[files]` entry do it without a flag.
- `--set "set:<id>.shader=complex_material"` makes the set build the complex `_m` from roughness, glossiness, metallic, height or `_orm` maps.
- A helper that no output uses shows in the summary as `PACK-UNUSED-INPUT`, with the reason; each reason and its fix is under [Which data wins](Texture-Packing.md#which-data-wins).

## Set shaders from the command line

[Set shaders](Set-Shaders.md) lists the shaders and how the first rule that fits picks one. On the command line:

- Pick one with `--set "set:<id>.shader=<shader>"`.
- Choosing **PBR grass** automatically needs a scan that includes plugins. `sdc convert` can't read that scan. Use `--set "set:<id>.shader=pbr_grass"`.
- For complex grass in `sdc convert`, set `subtype = "complex_grass"` in `[files]` or the texture comes out as a diffuse.
- Nothing resets a format or tag the shader's new type forbids: your value stays, and the file is blocked or reports an error.

## Does the CLI use my GUI edits?

**Save** before you run the command. `sdc export` reads both project files, including set edits, and uses the [last mesh scan](#what-an-export-reads-and-writes).

**Copy CLI command** on the [Files tab](GUI-Review-and-Export.md#the-files-tab) copies `sdc export` with the project folder and `-o` for the export folder or the Also export location. It adds `--validate` when **Validate exported DDS** is on. The folders and setting are the ones currently selected. <!-- D:XA13 -->

If you still run `sdc convert`, it reads `sdc.toml` alone. That includes saved types, alpha settings and input aliases.

| Not in `sdc convert` | What it does instead |
|---|---|
| `sdc-project.toml`: moved files, created sets, borrows, set renames, output names, set shaders, texture set record mappings and fills | It doesn't read the file, so those sets come out differently: an `_rfaos` bakes without the shared normal, and a shared set's maps type as `normal` and `backlight_tint`. A `_fuzz` or `_sheen` map in a set whose picked shader reads no fuzz map, such as **Glow**, is listed unused in the GUI but converted as `<base>_f.dds`. <!-- D:JQ13 --> |
| The mod scan: mesh and grass evidence | It doesn't read the scan database, so it knows no mesh **Remove** and makes no `_m` from meshes in an Also export. |
| The PGPatcher JSON | It writes none, so a set it converted has no entry. |
| The [hair normal's JSON](Texture-Packing.md#what-the-json-says) | It packs a hair flow but neither writes nor corrects the `_n.json`. After a switch, export once from the GUI or with `sdc export`. <!-- D:PP9 --> |

## Troubleshooting on the command line

### Every file is under "Not converted"

```text
Not converted (2):
  textures/rock/rock.png: SUG-LOW-CONFIDENCE type 'diffuse' is only suggested (colour member, non-PBR set). Accept it with --accept-suggestions high
  textures/rock/rock_n.png: SUG-LOW-CONFIDENCE type 'normal' is only suggested (_n, non-PBR set). Accept it with --accept-suggestions high
```

`export` and `status` take High suggestions by default. For `convert` or `inspect`, add `--accept-suggestions high` or record the types in `sdc.toml` ([why the flag matters](#why-you-usually-want---accept-suggestions-high)). A file that says `unknown suffix` is a different case: the flag doesn't help, and [Texture types](Texture-Types.md#how-files-form-a-set) says why.

### The run stops with `sdc: <message>`

That is an error that stops a run, exit 2 or 3: see [Error messages](#error-messages). A code in the summary is on [Diagnostic codes](Diagnostic-Codes.md).

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Success. Every file converted (or was up to date or skipped on purpose) and no file checked this run failed validation. A folder or file under `Could not be read` doesn't change the code, also when only the Vanilla or CM folder of an Also export missed it. |
| 1 | Partial. Some files were unresolved, blocked, failed or cancelled, or a file was not written because it isn't Tessalith's ([Not written](#not-written)). |
| 2 | Usage or configuration error: a bad flag, `--set` value, input path, preset or config file. Nothing was converted. |
| 3 | Fatal: an I/O failure on the output root or manifest, an internal error (`sdc: internal error`), or a second Ctrl-C. |
| 4 | Every file was handled, but at least one file checked this run failed validation (written, or checked in place). |

When several apply, the highest wins: 3, then 2, then 1, then 4, then 0. Intentional skips, up-to-date files and raw maps consumed by packing never cause exit 1.

[`sdc export`](#sdc-export) has the same codes, for the JSON files too. It also exits with: <!-- D:PX34 -->

- **1** when a block or an open question stopped it before it wrote the outputs, when a failure left a set out of its JSON, when the hash of a JSON file wasn't recorded, or when a file or folder of the project couldn't be read;
- **2** when there is no export folder, or `tessalith.exe` is missing or from another release;
- **3** when `tessalith.exe` crashed or gave no answer.

[`sdc nif`](#read-it-from-a-program) has its own list.

A value outside its range, such as `alpha.threshold = 0`, fails only the files it reaches: `CFG-INVALID`, exit 1. A value the key can't hold at all, such as `alpha.threshold = 256`, stops the run with exit 2 in `--set`; in `sdc.toml`, the user config and a preset [it is skipped](#settings-sdc-cant-use).

## Error messages

An error that stops a run prints `sdc: <message>` to stderr and exits 2, or 3 for a write error on the output folder or a crash in `sdc` ([an Also export](#the-summary-of-three-folders) puts one that stops a folder in its summary instead). The message names the cause; the ones worth a fix are below. Scan errors are on [Mod scanning](Mod-Scanning.md#scan-errors).

For an incomplete `--set` field, the error lists fields that start with it. For example, `alpha` offers `alpha.policy` and the other alpha fields. Otherwise a misspelt field, type, code or config key gets the nearest valid name when exactly one is close. The message lists all the `--set` and `--allow` flags with a wrong name or value. <!-- D:PT9,TY4 -->

```text
sdc: --set 'mips.bake_clmp=0.4': unknown field 'mips.bake_clmp'; did you mean 'mips.bake_clamp'?
--set 'subtype=nrmal': unknown type 'nrmal'; did you mean 'normal'?
--allow DIM-SMAL: unknown code; did you mean 'DIM-SMALL'?
```

A value the target can't use, such as `format=rgba16f` under Vanilla, comes alone and only once those are fixed.

With `--json`, the same error is also the last line of stdout, after any events:

```json
{"exit_code":2,"kind":"error","message":"--set 'mips.bake_clmp=0.4': unknown field 'mips.bake_clmp'; did you mean 'mips.bake_clamp'?\n--set 'subtype=nrmal': unknown type 'nrmal'; did you mean 'normal'?\n--allow DIM-SMAL: unknown code; did you mean 'DIM-SMALL'?","schema":1}
```

It has these four fields and no others. <!-- D:PT7 --> A run in which only some files fail has no such object: those are `file_failed` events. A second Ctrl-C ends `sdc` without one.

### Inputs and paths

| Message | Cause and fix |
|---|---|
| `input not found: <path>` | The path doesn't exist. |
| `<path> is a folder; give .dds files` | `validate` takes files, not folders. |
| `--mem-budget '<s>': …` | Not a whole number of bytes with an optional `G` or `M` suffix, or zero. Leave the flag out for the default. |

### `--set` and `--allow`

| Message | Cause and fix |
|---|---|
| `--set '<s>': unknown field '<f>'` and `unknown type '<id>'` | A misspelt field or type. [The field list](Project-Config-Fields.md#fields). |
| `--set '<s>': expected file:<glob>.<field>` | No field `sdc` knows at the end of a `file:` override. |
| ``--set '<s>': a `subtype:` scope cannot set the type`` | A `subtype:` scope can't set `subtype`, `reencode` or `helper.*`, and an unscoped `--set` can't set `helper.*`: use `file:<glob>.…`. |
| ``--set '<s>': a set scope sets only `shader` `` | `set:<id>.` takes `shader` and nothing else. |
| `--allow <X>: unknown code` | A misspelt code. [All codes](Diagnostic-Codes.md). |
| `--subtype <id>: unknown type` | `validate` or `presets show` with a misspelt type. |
| `--subtype <id> is unavailable under <Target> (CFG-UNAVAILABLE)` | `validate` with a type the target lacks. |

### Presets and config

| Message | Cause and fix |
|---|---|
| `unknown preset '<id>'` | A preset id that isn't loaded. `sdc presets list` shows the ids. |
| `preset '<id>' was skipped: <file>: <reason>` | The run uses a user preset whose file can't be used. Fix the file, or pick another preset. |
| `preset inheritance cycle at '<id>'` | Presets whose `base` chain loops. |
| `<file>: config schema_version N is newer than this sdc supports (1)` | The file has a newer schema version. A preset gives `preset schema_version N is newer …`. |
| `<file>: skipped "<setting>": …; write …, or remove it` | A setting that [needs your choice](#settings-that-need-your-choice). |

### Settings `sdc` can't use

A setting in `sdc.toml`, a `--config` file, the user config or a preset that `sdc` doesn't know, or whose value it can't use, is skipped. The run goes on with the rest of the file, and the summary lists every one:

```text
warning CFG-SKIPPED (2): Tessalith skipped a setting it can't use.
  sdc.toml: skipped "mips.bake_clmp": unknown setting; did you mean "mips.bake_clamp"?
  sdc.toml [files."armor/iron.png"]: skipped "format = bc9": not a value for this setting; using the default
```

- **A rule** goes whole when its `match` or `subtype` can't be used, because without them it would reach other files.
- **`[files]` in the user config** is skipped too: it belongs to one project.
- **A preset** that needs this loads after the ones that don't, so those keep their ids and suffix aliases. Without a usable `base`, `target` or `validation.mips`, or with a [quoted setting](#settings-that-need-your-choice), it isn't loaded at all. One in the presets folder is then listed (`CFG-PRESET-SKIPPED`) and stops only a run that uses it, itself or as a base. In a `--preset-file`, an unusable `base` or `target` stops the run even when nothing uses the preset.
- **A settings file that isn't TOML**, or that has a newer schema version, stops the run with exit 2.

### Settings that need your choice

Some settings decide what is written, where, or how much is checked. When `sdc` can't use one of these it writes nothing, exits 2 and says what to write, one line for each:

```text
sdc: sdc.toml [export]: skipped "also = ["vanila"]": not a value for this setting; write also = ["vanilla", "cm"] (or only one) in [export], or remove it
```

- **`target` and `preset`:** `--target` and `--preset` settle them for one run. In the user config, the project's own `target` or `preset` does too.
- **`[export]`**, except `[export.legacy]`, the key `zip`, and a misspelling of a setting that the file also has right (`alos` beside `also`). These are only skipped.
- **`[inputs]`:** an entry without a usable `as`.
- **`validation.mips` and `helper.fills`**, wherever they stand. `sdc` may ask even when another entry for the same file has the setting, for example `[files.wall]` beside `[files."wall.png"]`.
- **`[export]` or `[inputs]` in the user config:** they belong in the project's `sdc.toml`.

A setting written as one quoted key with a dot in it, such as `"export.skip" = ["iron"]`, needs your choice too: TOML reads it as one name, so `sdc` can't tell which setting it is. Write `export.skip` without the quotes. File names keep theirs: `[files."armor/iron.png"]`.

### Sources in output folders

A project can export into a subfolder. Recursive `convert` and `export` report source images skipped in output folders. Images included through another input don't count as skipped. With images elsewhere in the input, the check looks only at the top level of each skipped folder and stops at five images. With no image inputs, it looks deeper, up to 2,000 entries across all the folders. “At least” means the count can be higher. The check leaves out `_sdc` and the `png` folder beside it when the export has a manifest. <!-- D:VT1 -->

### Entries that match nothing

These don't stop the run and don't change the exit code. `sdc` prints them before the summary. A `set:<id>` or an `[inputs]` entry that matches nothing is a problem in the summary instead (`SET-EDIT-STALE`, `IN-ALIAS-STALE`).

| Message | Cause and fix |
|---|---|
| `[files] entry '<key>' is in the output folder.` | The key names an input file relative to `sdc.toml`, with or without the file extension. Discovery skipped its folder. Choose an output folder without your sources. <!-- D:VT1 --> |
| `info CFG-FILE-UNMATCHED [files] entry '<key>' matches no file` | [`CFG-FILE-UNMATCHED`](Diagnostic-Codes.md#configuration). |
| `warning: [files] "<key>" matches no file: keys are exact paths. Put a pattern in [[rules]] (match.glob).` | The key has a `*`, `?`, `[` or `{`. [Rules](Project-Config.md#rules) take patterns. |
| `warning: --set "file:<glob>" matches no input file.` and what a glob is compared with | Give the path below the input folder or from `textures/`. A glob without a `/` is compared with the file name. |

### While running

| Message | Cause and fix |
|---|---|
| `source changed since planning; re-run` and `size changed since planning; re-run` | A source file changed after planning and before its output was written. Nothing is written for it. Run again. <!-- D:RE6 --> |
| `sdc: internal error` | A crash inside `sdc` (exit 3). Report it with the input that caused it. |

## JSON event stream

`convert --json` and `inspect --json` write one JSON object per line to stdout, in `seq` order. The event schema (version 2) is authoritative: `sdc presets schema event`. Every event carries `schema`, `seq`, `ts`, `batch`, `kind`, and, when they apply, `set`, `path` and `job_key` (the output path relative to the output root).

| `kind` | Extra fields |
|---|---|
| `batch_started` | `target` (id), `target_name` (custom targets only), `preset`, `inputs` (count). |
| `file_discovered` | `output`. |
| `set_resolved` | `members`, `pbr`, `bake`, `recipes`, `shader` (`shader`, `provenance`, `wanted`), `warnings`. |
| `file_planned` | `job`: the resolved job with its profile, the provenance of every field, suggestions, warnings and status. |
| `file_started` | none. |
| `progress` | `stage`, `done`, `total`. |
| `warning` | `code`, `severity`, `message`, `data`. |
| `file_done` | `output`, `validation` (`passed`, `levels`, `min_mip_psnr_db`, `alpha`, `coverage`, `bc6h_peak_ratio`, `skipped`: present, as `true`, only when the output was not checked), `copied_from` (the older output this file was copied from; absent for an encode). <!-- D:RE5 --> |
| `file_skipped` | `skip`, `code`, `reason`. A file checked in place keeps `skip: up_to_date`. Only these events include `check_passed`, true for a pass and false for a failure. <!-- D:VJ1 --> |
| `file_failed` | `stage`, `error`. |
| `batch_done` | Only for a dry run, `dry_run` (true) and `ready` (including zero). Every run lists `converted`, `copied` (how many of `converted` were copied instead of encoded; absent when 0), `up_to_date`, `skipped`, `skipped_intentional`, `failed`, `validation_failed`, `checked`, `checked_failed`, `cancelled` (list of inputs), `not_written` (list of `path` and `reason`, sorted by path; absent when empty). <!-- D:LY6 --> |

**With `--json`, read stderr too.** These are on stderr only: <!-- D:PT6 -->

- the warning that a `--set "file:<glob>..."` matches no input file;
- the warning that a `[files]` key is a pattern (that the key matches nothing is a `CFG-FILE-UNMATCHED` event as well, but not in an `inspect` that finds no image);
- `convert`'s summary, or its lines with `--verbose`, and the `still working:` lines.
- The replacement notice at the end of `convert` and `inspect` runs, including failed runs. Help shows it at the top instead. Usage errors omit it. <!-- D:XA1 -->

After an error that stops the command, the last line of stdout is [an error object](#error-messages). It is no event: it has no `seq`, and no `batch_done` comes after it.

**`export --json`** writes the same events, then one last line with `"kind": "result"`: everything its text says, as data. <!-- D:PX45 --> Read that line first. `exit_code` and `message` say how it ended, `blocks` and `questions` what to fix, `files` what became of each file, and in a dry run `planned` and `entries` what would. Without a result the last line is the error object. If there is neither, the command was [ended hard](#stopping-an-export): go by the exit code.

The last `export` result uses schema 1. When planning succeeds, `target` gives the id. Custom targets also have `target_name` (display name). The optional `settings` list gives the flags and values for that run. `choices` lists automatic decisions. With `--manual`, `project` is the working directory. Read the file paths for the actual inputs. <!-- D:VZ1 -->

**`status --json`** writes one schema 1 object with `"kind":"status"`. Read `command` (`status`), `exit_code` and `message` first. The project fields are `project`, `target` and `preset`. `target` is the id, or `null` if planning failed or you asked only about DDS files. Custom targets also have `target_name` (display name). Each of the `sets` has an `id`, `shader`, `excluded` and `textures`. Each texture here and in `loose` has `key`, `subtype`, `format`, `waits`, `suggestion`, `color_tag`, `alpha_policy`, `output` and `warnings`. The `kept_dds` field appears only for a DDS kept as it is and is always `true`. Check `blocks`, `questions` and `problems`. The `outputs` array uses the same rows as `planned` in a dry run. It is `null` when you have no export folder or Tessalith could not compare the outputs. Look in `blocks` for a read error. Also check `choices`, `skipped_settings`, `recovery`, `nif_drafts`, `scan` and `notes`. A cancelled check can return an error object instead. <!-- D:VZ7 -->

For named DDS files, read `dds`, an array of `dds-info` reports. For a folder, `dds_in_folders` gives `count`, `unreadable`, `issues` and one line per problem file in `rows`. <!-- D:XA9 -->

- `skip` values: `up_to_date`, `on_existing_skip`, `unresolved`, `blocked`, `duplicate`, `dds_input`, `packing_input`, `unknown_existing`, `pack_conflict`, `packed_source`, `generated_replaced`.
- `stage` values: `discover`, `group`, `load`, `analyse`, `resolve`, `preprocess`, `mipmaps`, `compress`, `write`, `validate`.
- `validate --json` writes one `dds_validation` record per file (`schema` 1; `target` (id), `path`, `readable`, `subtype`, `alpha_policy`, `judged`, `note`, `passed`, `summary`, `warnings`). An unreadable file gets a shorter record: `kind`, `schema`, `target`, `path`, `readable` (false), `passed` (false), `error`.
- `inspect --json` writes `dds_info` objects with `target` (id) for DDS inputs and the event stream for images. The `dds` array in `status --json` omits `target` on these objects. Without an image it has no `CFG-FILE-UNMATCHED` event: only the text, without `--json`, names a `[files]` key that matches no file. The warning about a pattern still goes to stderr.
