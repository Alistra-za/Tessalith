# Troubleshooting

For anyone whose conversion skipped a file, looks wrong in game, or whose GUI won't cooperate. Problems are listed by what you see. A code from a Problems row is on [Diagnostic codes](Diagnostic-Codes.md), and scan errors are on [Mod scanning](Mod-Scanning.md#scan-errors). Errors and skipped files on the command line are on the [CLI reference](CLI-Reference.md#troubleshooting-on-the-command-line).

## Files are skipped or wait for you

### A colour map asks what its alpha means

The mesh decides whether a varying alpha is a cutout, a blend or unused, so the image alone can't answer. Set `alpha.policy` on the file, use the alpha dropdown, or scan your mods so the meshes answer ([Alpha from the meshes](GUI-Texture-Panel.md#alpha-from-the-meshes)).

### A normal map waits for a type

A lone `rock_nm.png` has no suffix Tessalith knows, so it waits instead of becoming a colour map. Rename it `_n`, or give it a normal type ([how](Texture-Types.md#suffixes)).

## It looks wrong in game

### A texture is black under torchlight

Look for `CHK-GREEN-GUESS` on its normal map: the ⓘ badge on the set card, or the texture's settings. A normal map whose green points the wrong way lights from the wrong side. The check reads the map's slopes and says it looks OpenGL; it's a hint, and weak on straight ridges, so look at the map too. If it's right, set **Green direction** to OpenGL under the texture's **Format**, or `channels.green_convention = "opengl"` on the file. A `CHK-Z-SIGN` row on the same map means its blue channel is flipped as well.

## Packing and helpers

### A PBR set isn't packed, or its raw maps are unused

Raw maps are packed only under the target that reads them. Under `vanilla` only metallic or specular builds an `_m`; roughness, AO and the rest are `PACK-UNUSED-INPUT`. Check the target ([packed maps per target](Texture-Packing.md)).

### My opacity map isn't used

The Helpers row says "not used" with the reason (`PACK-UNUSED-INPUT`). Each reason and its fix: [Which data wins](Texture-Packing.md#which-data-wins).

## The GUI

### The GUI is read-only

`sdc.toml` was [rejected](GUI-Main-Window.md#when-sdctoml-is-rejected). The banner names the problem: fix the file in a text editor and press **Reload**. If `sdc-project.toml` failed, only sets and the JSON are read-only, and no texture is exported until you correct it; its red Problems row names the line or the setting and has **Open in editor** and **Reload**. A save refused because the file has Windows' read-only flag leaves a row with **Clear read-only flag**.

### Why are the previews off?

The previews need a GPU; without one they're off and everything else works.

### The 3D preview shows plain textures, or PBR grass looks different

The PGPatcher simulation needs the `cs` target and a PBR set, and PBR grass is drawn with the plain PBR shader. Both are on [What the 3D view assumes](Previews.md#what-the-3d-view-assumes). The exported files aren't affected.

## Crashes and recovery

### A background job failed

An "internal error in …" dialog appears and the window keeps running. A failed plan or export shows its error in a dialog and in the status line.

### After a crash

The error goes to `%LOCALAPPDATA%\sdc\logs\crash-<date>-<time>.log`, and your unsaved edits are written beside their files as `sdc.toml.recovery` and `sdc-project.toml.recovery`. The originals aren't touched. When you open the folder again the edits come back as one Undo step, "Restore crash edits", with a toast. <!-- D:FB5 --> If a file doesn't parse, its `.recovery` stays and the banner says where. Edits of `sdc.toml` and `sdc-project.toml` that were written together come back together. If one of the two can't come back, neither is restored, **Messages** names them and says why, and the files stay. <!-- D:SY1 -->

Tessalith records each recovery file it writes, with its hash, in `<file>.recovery.index.json` beside it, and offers or deletes only the files that index lists. A second crash keeps the first recovery as `<file>.recovery.<date>T<time>-<n>`. <!-- D:LY15 -->
- A `.recovery` file you edited by hand doesn't match the index: it is never offered or deleted, and stays on disk for you.
- A recovery file whose text can't be used, for example one with a TOML error, isn't restored. **Messages** names it with the reason, and it stays on disk: copy what you need from it by hand. <!-- D:RS3 -->
- A `.recovery` file from Tessalith 3.2.0 or earlier isn't in the index either. The next crash moves it to a dated name beside it; open it in a text editor to copy your edits back.
- If another program has a recovery file open while Tessalith loads the project, Tessalith skips that file, names it in **Messages** (past three files of one document, in one entry that lists them), and **Save** keeps it. Close that program and open the folder again before you save to get those edits back. If you save first, the file stays on disk and a later open names it. **Save** removes only the recovery you were shown: copy what you need from any other by hand. <!-- D:NP1,SH3 -->
- Known limit: if two Tessalith windows on one project save at the same instant one of them is writing a crash recovery, a later Save may remove a file you put at a recovery name Tessalith had vacated, but only if that file holds exactly the bytes of Tessalith's recovery text.

An automatic normal type and its ownership list alone need no recovery. If you also edit a texture setting, recovery keeps both dirty files together so Tessalith still knows which types it can change. The close dialog can name just `sdc.toml` in that case. A failed **Save** leaves the list classified as an automatic edit when you retry. <!-- D:JS5 -->

### The graphics device was lost

The log has a "wgpu device lost" line. It isn't a crash: a message appears with **Restart**, and Tessalith reopens the same folder with your edits restored. If an export, **Pack** or Archives job was running, the message and, on the next open, **Messages** say it may have been interrupted: check its output. <!-- D:SH7 -->

## Reporting a problem

Open an issue on [GitHub](https://github.com/Alistra-za/Tessalith/issues/new/choose); the bug form lists what to attach.

## Quick Q/A

**Will it re-encode my existing DDS files?** No, not by default: [Which files Tessalith reads](Texture-Types.md#which-files-tessalith-reads).
