# Validation and output

For anyone installing or re-running an export: where each file lands, what Tessalith checks before it writes, and why a re-run did or didn't rebuild a file.

## Where the files go

- Each output goes to its game path under the output root, with a `.dds` extension: the output tree mirrors the input tree from the `textures` folder the game path starts at. Open `MyMod\textures` or `MyMod\textures\armor` and the files land in `<output root>\textures\armor\`, the path the game loads, with the `_sdc` manifest in `<output root>\textures\armor\_sdc`; folder names keep the case they have on disk. Set names don't change. An input folder with no `textures` folder in its path gets none added. With the output root set to the input folder itself, or to a folder that holds it, each DDS goes beside its source. <!-- D:HQ1 -->
- Exporter names are normalised: `iron_albedo.png` is written as `iron.dds`, `iron_normalgl.png` as `iron_n.dds`, and raw maps become packed outputs such as `iron_rmaos.dds`.

```text
C:\Work\IronPlate\                          C:\Work\IronPlate-out\
  textures\pbr\armor\ironplate\               textures\pbr\armor\ironplate\
    ironplate_albedo.png            ->          ironplate.dds
    ironplate_normal.png            ->          ironplate_n.dds
    ironplate_roughness.png         -\
    ironplate_metallic.png          ---->       ironplate_rmaos.dds
    ironplate_ao.png                -/
                                              _sdc\
                                                manifest.jsonl
```

The GUI writes to the folder you choose for the project (Review asks before it exports) and refuses to write into the folder it reads. For command line destinations see [export](CLI-Reference.md#what-an-export-reads-and-writes) and [convert](CLI-Reference.md#sdc-convert).

- The output root and any `_sdc` folder are never read as input, so an output folder inside the source folder is safe.
- Two inputs that would write the same output (`rock.png` and `rock.tga`) are both blocked with `IN-DUPLICATE`: rename or remove one.

### Atomic writes

Every file is written to a temporary `.sdc-*.tmp` file in the target folder, then renamed into place, so an interrupted run never leaves a half-written DDS. A hard abort (a crash, a killed process) can leave `.sdc-*.tmp` files behind. Delete them by hand.

### The DDS header

Tessalith writes its own headers: legacy or DX10, picked from the format and the `_SRGB` tag, and never the non-standard `DDPF_NORMAL` flag. The `header` field ([Project config](Project-Config-Fields.md#format-and-size)) overrides the pick.

## What is checked

Complex material `_m` and complex grass outputs are always checked; other outputs are checked when you ask (**Validate exported DDS** in Settings or [`--validate`](CLI-Reference.md#sdc-export) on the command line). Mip quality, coverage and the BC6H peak need the encoder input, so only a conversion runs them. A checking run also checks, in place and against the rebuilt encoder input, the outputs an earlier run left unchecked; their files are not written. Some outputs wait for a re-encode instead: an output kept for an older encode version (`--ev`) or for a lower quality target, a packed output whose channel pick would differ now, and every Vanilla copy made by an Also export. A copy is not checked until it is encoded again, so when its PBR twin fails the check, the copy is encoded in that run and the twin waits for the next one. A check still queued when you cancel counts as cancelled, not as up to date. <!-- D:LG9,LG10,LG11 --> The other checks also work on DDS files you already have, from the command line: [CLI reference](CLI-Reference.md#sdc-validate).

The thresholds are fixed; only `validation.mips` is a setting.

| Check | Rule | Code | Severity |
|---|---|---|---|
| Header | Flags, caps, mip count, format and header form are correct. | `VAL-HEADER` | error |
| Mip quality | Each mip's PSNR against the encoder input is at least 30 dB. With `validation.mips = "smallest"`, only the smallest mip is checked. A BC1, BC3 or BC7 texture with `encoder.perceptual` on is scored by Rec.709 luma PSNR, the measure that encoder optimises. | `VAL-MIP-ERROR` | warning |
| Opaque alpha | With `remove`, decoded alpha is at least 254 for a BC7 file without channel guard A (`alpha.exact_opaque`), and exactly 255 for BC7 with it and for every other format. | `VAL-ALPHA-GUARANTEE` | error |
| Cutout coverage | With `cutout`, `cutout_blend`, or `blend` as BC1 1-bit alpha, coverage stays within 2 percentage points of mip 0, or of the original source if resized. The check uses [the chosen coverage target](Project-Config-Fields.md), counting texels or bilinear samples on levels of 256 texels or more. | `VAL-COVERAGE` | warning |
| Complex `_m` margin | The smallest mip's alpha is at or above 247, close to or past the 251/255 point where Community Shaders turns complex material off. | `VAL-M-COMPLEX-MARGIN` | warning |
| Complex `_m` grey | The smallest mip is grey and not black-with-height, so Community Shaders reads it as a plain env mask. | `VAL-M-GRAYSCALE` | warning |
| Complex `_m` height | Large alpha areas at or below 4/255 or at or above 251/255 give no parallax. | `VAL-M-HEIGHT-CLIP` | warning |
| PGPatcher 50% rule | A plain `_m` that stores alpha has a share of non-255 alpha at or above 50%, so PGPatcher would treat it as complex. | `VAL-PGPATCHER-50` | warning |
| BC6H peak | The decoded peak divided by the source peak is at least 0.8. | `VAL-BC6H-PEAK` | warning |
| Complex grass corner | The encoded bottom-left texel still passes Community Shaders' detection test. | `VAL-GRASS-DETECT` | error |

- A file written this run with a validation error stays on disk. The summary counts it under "failed validation".
- An earlier output that fails its check in place is left alone and counted under "checked in place".
- The next `if-changed` run re-encodes either one.

## The manifest

Every output root has `<output root>\_sdc\manifest.jsonl`: one JSON line per file written. When a file is converted again a new line is appended, and the last line for each output wins. A record holds the resolved settings and where each came from, the source hashes, the encoder versions, the CPU path that encoded it (`isa`: `avx512`, `avx2` or `sse2`; `avx` and `sse4` appear only in records an older version wrote), the validation summary (or `skipped` when that output was not checked), and the output's size, time and SHA-256 (`output_sha256`, what makes the file Tessalith's: [Files Tessalith didn't write](#files-tessalith-didnt-write)). The JSON Schema for it is `manifest`: [CLI reference](CLI-Reference.md#sdc-presets).

## Re-runs and if-changed

Re-runs default to `if-changed`. For each output that already exists, Tessalith reads its manifest record and encodes the output again when any of these changed:

- a source file's content (by SHA-256), including packing sources and the baked normal map;
- the output file's size or modified time, so touching an output counts (an output you replaced by hand is kept: [Files Tessalith didn't write](#files-tessalith-didnt-write));
- a resolved setting, other than a quality target set lower;
- the record failed validation. <!-- D:LG4 -->

So editing a source, or changing a setting in `sdc.toml` or a preset, re-encodes exactly the files affected. <!-- D:JA1 --> A record written by Tessalith 1.x is encoded again while the file's size and modified time still match it. <!-- D:JA4,LY2 --> A current output stays as it is, except that a checking run checks it in place if an earlier run left it unchecked ([what is checked](#what-is-checked)).

Two kinds of output are kept and counted instead. Every run says how many: the CLI on its `done` line and, with `--json`, by format ([the log](CLI-Reference.md#reading-the-log)); the GUI in the bottom panel's **Files** tab, under its **Export details (n)** heading.

- **Encoded at a higher quality target.** The output was encoded with a higher search target than the job asks for. A raised target encodes it again. <!-- D:JA5 -->
- **Written by an older encode version.** A Tessalith release that changes how a texture type is encoded (an encoder change or a fix) leaves the outputs of that type at an older encode version. They are encoded again only with `--ev`, and `--ev --property <words>` limits that to what the release names, for example `--ev --property cutout,mips` for a fix to alpha mipmaps ([the words](CLI-Reference.md#property-words)). The changelog entry of such a release ends with the command to run. <!-- D:JA2,JA8 -->

With `[export] also`, a run without `--ev` after such a release keeps a PBR file and the unchanged Vanilla copy made from it together. Add `--ev` to bring both up to date. An `--ev --property` run that leaves the PBR file out still encodes the Vanilla file again. <!-- D:JA7,NS20 -->

The CPU is not on either list. BC7 and BC6H bytes differ between a CPU with AVX-512, one with AVX2 and an older one (which runs the SSE2 path). AVX-512 against AVX2, the one pair measured, is at equal quality (PSNR within 0.002 dB). They can also differ between an Intel and an AMD CPU on the same path, as they did on the AVX2 path and, for BC6H, the SSE2 path of the Intel CPUs tested. A file is not re-encoded because the CPU changed: move a project to another PC and only files that are stale for another reason are encoded again, so one output folder can hold files from several CPUs. Each record's `isa` says which ISPC path BC7 and BC6H encode on (BC1, BC3, BC4 and BC5 are encoded in Rust, with the same bytes on every CPU). <!-- D:HZ2,JC1 -->

**A renamed file is copied, not encoded again.** Rename a source or a set, and the output under the new name has no file yet. If an earlier output in the same export folder was encoded from the same sources with the same settings and encoder version, Tessalith copies that file's bytes and records them for the new name. The old file stays where it is; delete it yourself if you no longer want it. Any doubt means a normal encode: the old file is gone, was changed by hand or is a link, or this run validates and the old file was never validated. Only `--on-existing if-changed` reuses an earlier output this way. The checks of the run still apply to a copy, so a validating run decodes the source again. <!-- D:RE1,RE2,RE4 -->

In the GUI, **Re-encode every output** encodes every recorded output again: [Review and Export](GUI-Review-and-Export.md#encoding-every-output-again).

## Files Tessalith didn't write

**IMPORTANT** Tessalith never overwrites or deletes a file it didn't write. An export writes everything else, then lists the files it left alone, each with the reason. <!-- D:LY1,LY6 -->

To overwrite some of them anyway:
- In the GUI, tick them in the **Not written** list of the **Files** tab and click **Overwrite**: [Review and Export](GUI-Review-and-Export.md#not-written). A kept cube marker has its own **Overwrite** button in the marker dialog.
- On the command line, check [which files export can replace](CLI-Reference.md#which-files-to-replace) or [how to retry a conversion](CLI-Reference.md#not-written). `sdc cubemap-marker`, `sdc presets schema`, `sdc uv`, `sdc dilate` and `sdc png` take `--overwrite`: [CLI reference](CLI-Reference.md#not-written).

A file is Tessalith's only when its bytes are the ones Tessalith recorded writing there: the SHA-256 in the output's manifest record, or in `_sdc\generated.json` for a JSON file. <!-- D:LY1,LY3 -->
- The same bytes already there are kept and recorded; nothing is written. With `--on-existing if-changed` (the default), a DDS with no record is listed even when its bytes match, and the next run lists it again until you overwrite it.
- A record from Tessalith 3.2.0 or earlier has no hash. It counts while the file's size and modified time still match it, so an older project exports as before. <!-- D:LY2 -->
- A link (symbolic link or junction) at an output path is your setup, and Tessalith never replaces it. <!-- D:LY1 -->

The rule covers every file an export writes: DDS outputs, Also copies, the cube marker, every JSON Tessalith exports (PGPatcher, Community Shaders PBR, complex material, skin, XPMF, hair), borrowed-slot copies, `_sdc\generated.json`, schema files, and the images of `sdc uv`, `sdc dilate` and `sdc png`. The files you edit or pick stay off the list: `sdc.toml` and `sdc-project.toml` keep their own "changed on disk" question, a preset's **Save** asks in the Presets window, `gui.toml` takes in another program's edits before it saves, and **Save report…** writes where its Save dialog confirmed. <!-- D:LY11,LY12 -->

A DDS left alone is also reported as `OUT-UNKNOWN-EXISTING` (no record) or `OUT-CHANGED-EXISTING` (a record, other bytes) ([codes](Diagnostic-Codes.md)). The reasons: <!-- D:LY6 -->

| Reason | What it means |
|---|---|
| exists, and Tessalith has no record of writing it | The file was there and no record names it. |
| changed since Tessalith wrote it | Its bytes, or its size and date for an older record, aren't the ones recorded. |
| Tessalith has no record of this file's contents | A Tessalith 1.x record with no size, date or hash. |
| could not be read | Another program holds it open, or it can't be read; it can't be ticked. |
| appeared during the export | The path was free when the export started. |
| changed during the export | It changed between the first look and the write. |
| changed since you chose to overwrite it | You ticked it, then it changed or was deleted. |
| is a link (a symbolic link or junction), which Tessalith never replaces | Change the link yourself. |
| could not be read as JSON | `_sdc\generated.json` holds something that isn't JSON. |

## Installing the output

- Copy the contents of the output root into your mod so the files land under `Data\textures\…`.
- Leave `_sdc` out: it's Tessalith's.
- A PBR set also needs its PGPatcher JSON: [GUI-PGPatcher-JSON](GUI-PGPatcher-JSON.md).
