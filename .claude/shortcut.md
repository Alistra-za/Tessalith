# Shortcuts: known limits left in the code on purpose

One row for each `shortcut:` comment. The comment is the source; this page is the overview.

- The key comes from the file and the comment's whole text: reword a comment and its row no longer fits. After adding, rewording or removing one, run `py -3.13 -I tools/index-lint.py --fix` and fill the empty cells. CI and the gate fail while a comment has no row or a row has an empty cell.
- What a good reason is: "A shortcut earns its place" in `CODING_STANDARDS.md`. A reviewer fails a new or reworded shortcut without one.
- "not stated" marks a comment from before that rule (2026-12-28) that names no reason or no event. It fails no review until the comment itself is reworded; then it needs both, like a new one.

| Key | File | Limit | Why that is fine for now | Upgrade when |
|---|---|---|---|---|
| d4216071 | .claude/hooks/command-guard.js | The guard does not follow git -c, --git-dir, --work-tree or --config-env. It asks instead when a rule would fire. | It asks rather than guessing, and a push with one of these always asks. | These asks become frequent. |
| 25063444 | .claude/hooks/command-guard.js | Only git worktree remove is checked, so deleting a worktree folder another way can lose a plan's workspace. | not stated | A plan workspace is lost this way. |
| 13186a60 | .claude/workflows/golden-capture-lib.mjs | Z is added to SetAngle as is, which is exact only while the X and Y angles are 0. | All plan angles have X and Y at 0. | A plan uses an angle with X or Y not 0. |
| f1279f3f | .claude/workflows/golden-capture.js | The feature check proves a feature is loaded, not that it stays on under its own or another setting. | not stated | A capture is lost. |
| 0ef7f0f1 | .githooks/pre-commit | A staged text file holding a NUL byte is treated as binary and skipped by the line-ending check. | not stated | One such file appears. |
| 49b12d05 | .githooks/pre-commit | An operator inside a string literal on a code line still counts, so the check can fail a harmless line. | The line can be marked with the case-insensitive comment, and the hook says so. | not stated |
| 2f678b34 | crates/bcenc/tests/support/bc1_classes.rs | Only one known block, with jitter, covers the all-on-one-selector arm of the test generator. | It is the task 3 review's block, which reaches that arm. | Initial rounds or rounding change, or the class stops taking Hist16Sel0. |
| c6c4771b | crates/cli/src/dilate.rs | Float images, such as a 32-bit TIFF, are refused rather than dilated. | Dilate reads only 8- and 16-bit images, and the file is skipped with a message. | A float push-pull is wanted. |
| 05bed040 | crates/cli/src/not_written.rs | The identity is read after the write returns, so a file put there in between is taken as the one written. | not stated | A writer here returns its own handle. |
| 96d0389a | crates/cli/src/not_written.rs | A deleted file's id can be reused at an alias, so the new file passes as the one written. | Described as best effort under FS-T1, with no reason given. | not stated |
| 20ed8f89 | crates/cli/src/uv.rs | Each texel of a huge triangle is tested, so a triangle at 16384 is slow. | The cost is only time; the mask stays correct. | Big atlases make sdc uv slow. |
| 1b0aa1fc | crates/cli/src/uv.rs | A triangle repeating more than 16 times along an axis marks its whole UV box, not its exact shape. | not stated | Trim sheets need the exact shape. |
| 67bacfa7 | crates/cli/src/uv.rs | An island across the 0/1 edge of a tiling texture counts as two islands. | The padding window is not wrapped either, so the two stay consistent. | Wrapped layouts need it. |
| 10bb9317 | crates/cli/src/uv.rs | Mask, labels and pixels cost about 12 bytes per texel, several GB at 16384 by 16384. | The cost is memory only; the output is unchanged. | Largest sizes are wanted on small machines. |
| 0963c5d6 | crates/cli/src/uv.rs | Each texture re-reads and re-parses its NIFs, with no parse cache. | The cost is time only; the output is the same. | A recursive run over many textures proves slow. |
| 987bbd16 | crates/encoders-sys/src/target.rs | The best-target rule can differ from the ISPC dispatcher, so an SSE2 label may sit on AVX2 bytes. | No such CPU is known, and the bytes stay valid. | A CPU of this kind is reported. |
| 65cb807a | crates/encoders-sys/vendor/ispctc/kernel.ispc | The value route reads only 0x08 and 0x10, so the neighbour moves are not tried. | The host's scratch_items agrees with this list. | Production or the MaxValue search reads 0x02 there. |
| dd2507e1 | crates/engine/build.rs | The commit string can go stale when the branch moves from outside this worktree. | not stated | not stated |
| 821692cf | crates/engine/src/also/mod.rs | A junction or 8.3 name is not resolved, so one folder can compare as two. | No canonicalize, because the folders may not exist yet. | A user reports it. |
| 22c89f53 | crates/engine/src/also/mod.rs | A packed job is never copied from a twin, so it is encoded again. | Its raw sources' packed_source events belong to its own encode. | A pre-packed copy matters for speed. |
| cb531256 | crates/engine/src/api.rs | Later input folders share the first folder's output prefix. | not stated | Multi-root CLI runs need their own prefix. |
| e29cbf75 | crates/engine/src/api.rs | Gap builds labelled 3.4.0 can still emit legacy fast routes. | not stated | Such a build is known to have reached users. |
| df272be1 | crates/engine/src/api.rs | 3.0.1 builds from before Note LI also wrote max for radius 10. | not stated | Such a build is known to have reached users. |
| ff3157d7 | crates/engine/src/api.rs | A fuzz map that a rule types pbr_fuzz counts as untyped: beside a glow map the set picks Glow, and the written fuzz file is unused and not listed. | Rules need the analysis, which runs later. | A rule needs the pre-pass to see it. |
| c2d81436 | crates/engine/src/api.rs | A file typed by a rule is invisible to this check. | The BV2 writer dedupe catches duplicates, so none writes twice. | A rule needs the pre-pass to see it. |
| d3c90748 | crates/engine/src/api.rs | A fuzz map read as PBR fuzz counts by its raw name, though it writes <base>_f.dds. | Two that would write the same file are left to the BV2 writer dedupe. | The pre-pass must see the reading. |
| 33ba17df | crates/engine/src/api.rs | A fuzz map that a rule types pbr_fuzz counts as untyped: beside a glow map the set picks Glow, and the written fuzz file is unused and not listed. | Rules need the analysis, which runs later. | A rule needs the pre-pass to see it. |
| 9522b585 | crates/engine/src/api.rs | A set whose only fuzz map is shared in gets neither Fuzz-1a nor the f output. | not stated | The shared fuzz map follow-up F10 lands. |
| 40e78a38 | crates/engine/src/api.rs | Rule-named sub-types are not seen here. | Rules need the analysis, which runs later. | A rule names one. |
| 5e0c2507 | crates/engine/src/api.rs | A set skinned only by its chosen shader is not seen, so its _wet is not joined. | not stated | A project needs its _wet joined. |
| c006c4c9 | crates/engine/src/api.rs | A Landscape picked later from a mesh is not seen, so _detail_n needs an explicit shader. | plan_sets repeats the IN-DUPLICATE rule after the pick. | not stated |
| c773e685 | crates/engine/src/api.rs | Stats and thumbnail of a hair flow EXR come from the un-premultiplied read. | The export reads the file as stored, so the written output is unchanged. | Such rules turn up. |
| c05a797f | crates/engine/src/api.rs | A header still being written reserves 0 bytes, so the memory budget can be exceeded. | The cost is memory only; the worker decodes the finished file. | A plan runs over folders another program writes into. |
| 8f8d5110 | crates/engine/src/api.rs | Only one fill retry is made, so an edge change may need more passes to settle. | At the limit the fill is analysed under the final profile and paired with its job. | A real set needs more passes. |
| 36d70d02 | crates/engine/src/api.rs | A derived image's analysis is not cached, so each plan assembles it again. | The cost is only speed on re-planning. | Re-planning an Also export gets slow. |
| f0283fe1 | crates/engine/src/api.rs | A Rename target is checked against the pre-edit sets, so a shader can go to the wrong set. | Only a hand-edited project reaches this. | The GUI writes such an edit sequence. |
| 1afe70a2 | crates/engine/src/api.rs | A 3.0.1 record is read as the new max, even from a dev build that wrote radius 10. | not stated | not stated |
| 0620077d | crates/engine/src/config.rs | Components are read only where the family puts them, so a mixed pack placed elsewhere is misread. | not stated | The first such type is built. |
| d25eb64a | crates/engine/src/derive/assemble.rs | A float EXR colour map is taken as stored values, not converted. | not stated | Such sets turn up in planning. |
| d89077fc | crates/engine/src/derive/plan.rs | A grass set with no _n writes no stack, silently. | not stated | Such sets turn up. |
| 6a236985 | crates/engine/src/derive/plan.rs | An unfolded set's conflict between two inputs and one output still shares the key. | The kept job's row gets no file_failed, as TA12 keys it by its own output. | One is reported. |
| e9a4635b | crates/engine/src/discover.rs | HQ8 is all or nothing, and looks two levels down only; files beside a nested folder export without textures. | not stated | Such a layout shows up. |
| a32a60cd | crates/engine/src/discover.rs | A folder reached through a junction or .. is not recognised as the same folder. | not stated | That shows up. |
| 1a898d3e | crates/engine/src/encode/a1.rs | Terrain is read from the game path, so moving an input changes the route of the same file. | not stated | It is ever reported. |
| e2c36809 | crates/engine/src/group.rs | Preset aliases are not cut from base names when no registry is passed. | The GUI calls this without a registry. | A recipe takes an aliased pre-packed source. |
| c84be257 | crates/engine/src/group.rs | A suffix-less wet or detail_n moved into a set is read as its map, by name only. | not stated | Track joined members by index if that matters. |
| 842a9720 | crates/engine/src/manifest.rs | A copied record keeps its old engine version, so its path reads as an old one. | not stated | One of these two cases shows up. |
| dc409222 | crates/engine/src/pack/assemble.rs | A smaller packed source is enlarged with clamped edges, whatever mips.edge says. | not stated | A seam is reported. |
| ec1b766e | crates/engine/src/pack/plan.rs | A pre-packed DDS is never joined, so a specular beside one is not used. | not stated | Users ask for a specular beside one. |
| ae5f4ce3 | crates/engine/src/pack/plan.rs | An aliased _rmaos or _rfaos always keeps its own job, so its AO is not joined. | The image still gets its own job, so nothing is dropped. | Users ask for AO on aliased images. |
| 72bb130d | crates/engine/src/pack/plan.rs | An in-place skin project's earlier kept _rfaos.dds keeps the set Advanced Skin until deleted. | not stated | The planner can tell Tessalith's output from a hand-made file (F14). |
| bb0e9012 | crates/engine/src/pack/plan.rs | A rule-named sub-type is not seen for a failed file, which has no analysis. | The failed file lacks the analysis that the rule needs. | not stated |
| cb89292e | crates/engine/src/pack/plan.rs | A borrower of a shared fuzz map can get no _f.dds and no row, silently. | A G note explains only the set's own case. | A packed source may also keep its own job (F10). |
| d3824143 | crates/engine/src/policy.rs | The glob cache is never evicted. | Globs come from presets, configs and --set, so there are dozens. | Globs come from data. |
| 5db2c35c | crates/engine/src/policy.rs | Only two inputs per thread are kept folded; a third interleaved input folds again on each call. | The cost is speed only; the result is the same. | A caller interleaves more files. |
| 55691602 | crates/engine/src/policy.rs | A cross cube's swizzled alpha is not judged, so it can be lost without a word. | Unused cells are never written; only the source's alpha is judged. | A user meets it. |
| fd3fdc67 | crates/engine/src/policy.rs | +inf is counted with NaN, so +inf blocks too. | Blocking is the conservative outcome. | A user meets it. |
| 4e72600f | crates/engine/src/policy.rs | A swizzle mixing varying channels compares source R, G and B in place of the pair. | The analysis holds no other pair of spreads. | The spreads are stored when the version moves. |
| 1dd05a66 | crates/engine/src/policy.rs | Soft alpha read from a colour channel is not judged, so no BC1 warning is given for it. | Those channels have no histogram. | A user meets it. |
| 319b1e13 | crates/engine/src/publish.rs | Rust case tables differ from NTFS upcase tables, so names may fold differently. | The fold only blocks and never grants alone (FS-C31). | A real collision is found. |
| 08860ef9 | crates/engine/src/publish.rs | Non-Windows has no share modes, so a write before the stamp is read is stamped. | Windows is the supported target. | not stated |
| 07c9bcf3 | crates/engine/src/publish.rs | Non-Windows follows a link made since the walk. | Windows is the supported target. | not stated |
| f0a91871 | crates/engine/src/publish.rs | Non-Windows has no share modes, so a write during the re-check hash is replaced. | Windows is the supported target. | not stated |
| 442ea5f0 | crates/engine/src/publish.rs | A swap of the staged file between the check and the move is published, since the move takes a path. | not stated | A swap is ever seen. |
| a6a654e1 | crates/engine/src/publish.rs | Non-Windows checks the id, then deletes by name. | Windows is the supported target. | not stated |
| f48b828c | crates/engine/src/publish.rs | A volume without FILE_ID_INFO leaves a refused or failed publish's staged file behind. | The 64-bit index still decides a publish, so the result is right. | Such a volume is seen to need the cleanup. |
| 21fad920 | crates/engine/src/publish.rs | A write in the instant before the rename can be replaced, as Windows has no replace-if-unchanged. | not stated | not stated |
| 736c0b6f | crates/engine/src/publish.rs | Non-Windows replaces with a plain rename after the re-check. | Windows is the supported target. | not stated |
| e302135a | crates/engine/src/publish.rs | A temp file swapped between the check and the move is published, since the move takes a path. | not stated | A swap is ever seen. |
| 7613cab8 | crates/engine/src/publish.rs | A file swapped in at the temp name while it streams is published, and the hash is the stream's. | not stated | publish_new's id re-check is needed if a swap is ever seen. |
| 2b1a0a35 | crates/engine/src/publish.rs | A non-Tessalith write after this check is replaced. | not stated | not stated |
| 451850c2 | crates/engine/src/publish.rs | Non-Windows has no no-replace move, so a file appearing after the check is replaced. | Windows is the supported target. | not stated |
| f5c3e50b | crates/engine/src/publish.rs | Non-Windows asks the name after opening it, not the open handle. | Windows is the supported target. | not stated |
| a5dceb9d | crates/engine/src/publish.rs | Non-Windows deletes the aside name it just hashed, not through the handle. | Windows is the supported target. | not stated |
| 8dacdf57 | crates/engine/src/publish.rs | There is no file lock off Windows. | Tessalith does not ship off Windows. | Tessalith ships off Windows, so std File::try_lock is used. |
| 165b3b7e | crates/engine/src/session.rs | A different mips.edge on the two types costs two loads per re-plan. | The cost is speed only; the output is the same. | A real project does that. |
| fdfddd68 | crates/engine/src/shader.rs | A GUI output-path override that renames the colour member moves its vote key away from the mesh texture path. | not stated | The votes are looked up by the mesh-side path if that bites. |
| bb827804 | crates/engine/src/skeleton.rs | The [files] documents and request are copied whole on every patch. | The cost is time and memory only. | A re-plan with a large [files] table shows it in the profile. |
| 878fe0e6 | crates/esp/src/records.rs | NAM2 and NAM3 skin-texture swap lists are not read. | not stated | A preview needs them. |
| d570640b | crates/gui/src/crash_log.rs | A .new file swapped for a link before the move is moved as it is. | not stated | Rename through a checked handle as publish does. |
| 6cfd3a0e | crates/gui/src/crash_log.rs | A link put at the index between the check and the read is read through. | not stated | Read through a handle opened on the entry, as publish does. |
| 489d3532 | crates/gui/src/crash_log.rs | A link put between the look and the read is read through. | not stated | Read through a handle opened on the entry, as publish does. |
| 7bf80b48 | crates/gui/src/crash_log.rs | A .recovery written by an older build is never offered or removed, so its edits stay unseen. | The next crash moves it to a stamped name, where it is kept. | Offer an unindexed exact-name .recovery read-only, never deleting it. |
| ad74550e | crates/gui/src/crash_log.rs | When both folder listing and index read fail, the second document's recovery files are not named. | Save keeps the recovery files of that document this session. | Users report the gap. |
| c5898480 | crates/gui/src/layout.rs | On a monitor wider than 8192 px, maximized restore may oversize the first frame. | not stated | The first-frame correction is too late on such a monitor. |
| 51c72b98 | crates/gui/src/layout.rs | A window dragged to the full width or height of the area keeps its previous size on that axis. | not stated | The resize drag is read, if that ever matters. |
| 14e3608b | crates/gui/src/look.rs | The text-box scan does not see a box added through a helper other than these two. | not stated | One appears. |
| db4d5b11 | crates/gui/src/look.rs | The colour scan works line by line, so a colour split across two lines is not seen. | not stated | A second colour table appears. |
| 385085e6 | crates/gui/src/look.rs | The style scan does not see a style set through a variable, re-export or helper. | not stated | One appears. |
| ae9b1f93 | crates/gui/src/model/auto_record.rs | An automatic pick that leaves PBR does not revert its own PBR normal. | The kept normal is itself PBR evidence, so leaving it is safe for now. | A set stays in PBR after its other PBR maps are removed. |
| e7a7bf0e | crates/gui/src/model/bottom.rs | The note row is found by matching shared warning text, not by a flag. | not stated | A second warning row needs the same text match. |
| eedf4868 | crates/gui/src/model/bottom.rs | The alias-clash reason is read by parsing the engine's message text. | not stated | A second reader needs the clashing preset ids as typed fields. |
| 64f051f6 | crates/gui/src/model/bottom.rs | The unreadable folder is read by parsing the engine's message text. | not stated | The engine puts the path in the warning's data field. |
| 993f4ad8 | crates/gui/src/model/bulk.rs | A Reset during a plan still shows the old value until the plan lands. | The document has no unset value to show instead, and it lasts only while a plan runs. | A Reset-then-read race is ever reported. |
| 03597941 | crates/gui/src/model/bulk.rs | Copy does not match rules again, so it skips BC1/BC3 weighting and 1-bit alpha for the copied type. | A Channel pick lands inert with warning ENC-BC1-WEIGHTS-IGNORED, so the miss is visible. | Another lock needs the new type's values, or inert Channel picks are reported. |
| b331e8be | crates/gui/src/model/bulk.rs | A type inherited from defaults or a rule is not compared with the document. | not stated | The GUI ever edits one of those types. |
| 9dd871a9 | crates/gui/src/model/bulk.rs | A copy to BC7 does not carry BC7 weighting, and a landed Perceptual pick is left out. | No field's lock reads that value, so nothing depends on it. | A copy that changes the format to BC7 should carry the weighting. |
| ae41212d | crates/gui/src/model/command/check.rs | Files the run decides about are not counted, so a dry run can report 0 where the run writes 1. | not stated | The plan can tell which of those files are written. |
| 797565c2 | crates/gui/src/model/cs_pbr.rs | CS PBR scan reads run on the UI thread on demand and can stall on a large modlist. | Each key is read once and cached, so the cost is paid once per key. | A modlist makes the reads slow. |
| b1200441 | crates/gui/src/model/cs_skin_json.rs | An output moved to another depth gets a wrong path prefix in its game path. | The comment says none does this for skin and hair outputs. | An override moves an output to another depth. |
| 3e990510 | crates/gui/src/model/export.rs | The export folder is resolved on the caller's thread, which can stall the window on a slow network folder. | The writes run on that same thread, so the folder is resolved where it is used. | A network export folder stalls the window. |
| f5da41ce | crates/gui/src/model/file_tables.rs | A key-based table may also name another texture, and nothing checks for that. | not stated | Callers that build it from an item key switch to row_tables. |
| ad8d70d7 | crates/gui/src/model/file_tables.rs | In a set without a diffuse, a recipe switch can write an output name the engine does not read. | not stated | The new recipe's first source gives the name in recipe_pair. |
| c94dc4f4 | crates/gui/src/model/format_rule.rs | Suffix branch rows are not fixed here, so a grey type can keep a format the preset does not allow. | Their combo and setter are already guarded. | A user preset's branch gives a grey type another format. |
| 26e815c8 | crates/gui/src/model/hair_json.rs | Each hair row's normal and flow are read and hashed on the UI thread at every export. | not stated | A project has hundreds of hair sets. |
| 27dfd425 | crates/gui/src/model/history.rs | With a cube among the textures, the document is read again for each history state with such places. | not stated | That read is ever slow. |
| 0f7a6e9c | crates/gui/src/model/history.rs | A concurrent writer can swap in old bytes before publish opens the file, and they are accepted. | Best effort under spec 3.7 R7 and FS-T1. | not stated |
| 02cf9803 | crates/gui/src/model/history.rs | On a case-sensitive folder with hard-linked names, publish then rename can restore old bytes. | Exotic in modding setups, per a controller review round. | not stated |
| 46cc1e6e | crates/gui/src/model/input_name.rs | A set moved out of textures\pbr by rename leaves its outputs offered as input names. | not stated | Filter every exported path if that shows up. |
| a32c61c8 | crates/gui/src/model/input_name.rs | The pick trial runs on the window thread and can hang a click on a large folder. | Timing is 0.04 s for 1,000 files and 0.5 s for 10,000. | A click is felt to hang. |
| c735d45b | crates/gui/src/model/json_finish.rs | Two case-distinct files on a case-sensitive folder share one approval key. | not stated | not stated |
| 6781a463 | crates/gui/src/model/meshes.rs | An MO2 overwrite folder outside the instance is named wrongly, and file times move with later writes. | not stated | modscan records the instance and the scan time. |
| ed9a93c5 | crates/gui/src/model/meshes/edit_doc.rs | After a clip drop, reported line numbers follow the filtered text, not the original file. | The quoted line still shows the fault. | A user reports a wrong line. |
| c8aa575b | crates/gui/src/model/meshes/edit_doc.rs | A write made after the re-check and before the move is replaced, as Windows cannot replace only if unchanged. | Windows has no replace-if-unchanged operation. | not stated |
| 78612180 | crates/gui/src/model/meshes/nif_edit.rs | Each open closed edit holds its NIF in memory, a few MB each. | Each is only a few MB, so typical use is fine. | Users edit hundreds of meshes. |
| 0bf16854 | crates/gui/src/model/meshes/nif_edit.rs | A folder whose nif-edits was deleted is not recognised as ours. | not stated | Users report it. |
| 8891032b | crates/gui/src/model/meshes/nif_edit.rs | Two shapes with a warning on the same tab and field can be mixed up. | not stated | NifProblem carries the target. |
| 4cf429c3 | crates/gui/src/model/meshes/nif_edit.rs | A write made after the re-check and before the move is replaced, as Windows cannot replace only if unchanged. | Windows has no replace-if-unchanged operation. | not stated |
| 975a07b7 | crates/gui/src/model/meshes/pg_entries.rs | Load priority uses MO2 priority in place of PGPatcher's own mod priority. | not stated | The owner's orders differ from MO2's. |
| cb3d0657 | crates/gui/src/model/meshes/pg_entries.rs | JSON packed in a BSA is not read. | The UI says so, so the user is told. | not stated |
| 1542cdf2 | crates/gui/src/model/meshes/skin_preview.rs | A cut folder shows an arbitrary set of its files, chosen by directory walk order. | not stated | A project outgrows the walk cap. |
| f4f27e67 | crates/gui/src/model/meshes/worklist.rs | Rows with the same text on two targets read the same, as the problem has no target. | not stated | Users cannot tell the rows apart. |
| d8d87f88 | crates/gui/src/model/messages.rs | The log time is UTC on platforms other than Windows. | The GUI ships for Windows only. | The GUI ships on another platform. |
| 5c8885ec | crates/gui/src/model/mod.rs | The recovery hash is kept in memory only, so after a restart a recovery can be skipped. | Owner ruling Note NP2 keeps it in memory. | Users ask for the hash back after a restart. |
| 05afe819 | crates/gui/src/model/mod.rs | Review rechecks the copy on each pass until the export records it. | not stated | A large project's Review gets slow. |
| 3b6e7192 | crates/gui/src/model/mod.rs | A non-ASCII folder name may not match the NIF side's ASCII fold. | not stated | A non-ASCII game path is reported. |
| 545dfacd | crates/gui/src/model/mod.rs | A document with no target is judged by the landed target until its plan lands. | It lasts only until the plan lands, which then sets the target. | A refused or misplaced type is reported there. |
| b5b5c606 | crates/gui/src/model/mod.rs | A write made after the re-check and before the move is replaced, as Windows cannot replace only if unchanged. | Windows has no replace-if-unchanged operation. | not stated |
| 527055e9 | crates/gui/src/model/mod.rs | Any change to the one file counts as unsaved, even one a rename did not make. | not stated | The ids are compared, if the question comes up too often. |
| c9aba79f | crates/gui/src/model/mod.rs | A rename that is no longer an Undo step, after a crash restore, is not seen. | not stated | The rename ever loses settings. |
| 2858f3e6 | crates/gui/src/model/nav.rs | A linear scan runs per path for the 3D panels and listed texture paths. | It runs only when the list or the items change. | A list grows. |
| beffbadd | crates/gui/src/model/normal_follow.rs | Renamed list keys are not renamed with the files, so a renamed file reads as the user's own. | not stated | A rename that matters is seen in a user report. |
| 69d4d917 | crates/gui/src/model/old_names.rs | Two names that differ only in a sigma share one key, so one of them has no row. | not stated | That is ever reported. |
| 3864432e | crates/gui/src/model/old_names.rs | An old file in the Vanilla or CM folders stays listed until the export that writes it again. | not stated | The engine gives a plan of those folders. |
| 9475d79b | crates/gui/src/model/old_names.rs | Meshes, plugins and the project folder are not read, so a file still in use there can be listed as old. | not stated | A file in use is ever listed. |
| 3f3d18af | crates/gui/src/model/old_names.rs | Each look re-parses the manifests, re-stats files and re-walks JSON files. | not stated | Looks are ever slow on a large project. |
| a11edfa7 | crates/gui/src/model/pack.rs | Archives another window packs in between the two looks are replaced without a question. | not stated | vfs::pack takes a question, as Create does. |
| 4009f7b3 | crates/gui/src/model/panel_groups.rs | Option labels come from one representative texture's profile, so mixed PBR and other maps may name slots wrongly. | The bulk rows' editors already read labels the same way. | A selection mixing PBR and other maps must name slots per texture. |
| 9704af9f | crates/gui/src/model/panel_groups.rs | The problem's field is found by parsing the engine message text. | not stated | The engine puts the field in Warning::data. |
| 2a35e88c | crates/gui/src/model/pbr_export.rs | A pack with no PGPatcher prefix has no explicit output, so its new name is not checked here. | Export still blocks the clash. | A refusal is missed at that point. |
| b61fcef7 | crates/gui/src/model/pbr_follow.rs | The recipe check compares only the two packed names, so a renamed output without a recipe is not seen. | not stated | Either name is hit, so compare the planned output's name. |
| 2fffaa79 | crates/gui/src/model/picker.rs | A file arriving between the dialog's OK and the check is taken as the one the user confirmed. | The OS dialog reports nothing earlier to bind to. | not stated |
| 9f2d6c28 | crates/gui/src/model/picker.rs | A link placed between the check and the publish read is followed by the equal-bytes adoption. | not stated | The entry inside that adoption is ever seen. |
| 667ae044 | crates/gui/src/model/presets.rs | Text that cannot be used beside a value, or in a table an edit empties, is dropped with the edit. | not stated | A preset author loses text that way. |
| 159919ad | crates/gui/src/model/presets.rs | A write made after the re-check and before the move is replaced, as Windows cannot replace only if unchanged. | Windows has no replace-if-unchanged operation. | not stated |
| 08d08c79 | crates/gui/src/model/preview.rs | A UI read of a mip waits while a heatmap worker holds that mip's lock. | not stated | That ever shows, so decode the heatmap mip before queuing. |
| 7b554903 | crates/gui/src/model/preview.rs | A mipless 4K DDS decodes its full level once on the worker for its thumbnail. | not stated | Open time shows it, so read a cached thumb. |
| c60aec56 | crates/gui/src/model/preview.rs | A skin detail map gets no type, so a BC5 one shows its stored blue. | not stated | Ask the set's shader if that matters. |
| 10380097 | crates/gui/src/model/review.rs | The NIF export skip test is copied inside a NIF-team loop, as nothing callable exists yet. | The NIF-team file has no callable function to reuse yet. | nif_edit exposes one. |
| 1b4d4be9 | crates/gui/src/model/set_preview.rs | A link on game slot 5 is known but not drawn, as no slot kind uses that slot. | No slot kind uses game slot 5 today. | Members can be keyed by game slot. |
| 92d3c465 | crates/gui/src/model/set_preview.rs | The blue channel is rebuilt per texel from 8-bit codes, not as the game does. | The game rebuilds it after filtering, and this is preview only. | The pinned CS shaders rebuild it. |
| 4c6726d6 | crates/gui/src/model/set_preview.rs | A rescan while the layer is on shows only after the user toggles it off and on. | not stated | A requery after the scene push is added. |
| 873f6a51 | crates/gui/src/model/sets.rs | An untouched subsurface_tint in a fuzz-map set stays under the PBR pick. | not stated | Add the _s arm from engine::suggest (follow-up F13). |
| c9da1418 | crates/gui/src/model/sets.rs | Each set_views call clones the views for about 20 callers. | Those callers take ownership of the result. | It shows in a profile. |
| a74b22cb | crates/gui/src/model/sets.rs | Lookups are linear in the sets per scope set, and a big bulk edit builds every view. | not stated | A big bulk edit's frame shows in a profile. |
| 89b64c22 | crates/gui/src/model/sets.rs | A mapped or linked project rebuilds every view instead of splicing a few. | A splice cannot tell which sets a link or fill reads, so a full rebuild is the safe path. | A splice can name the sets a link reads, or a profile shows the cost. |
| 1cb32e54 | crates/gui/src/model/sets.rs | A share follows its file only through certain GUI edits, so it goes stale silently after other changes. | not stated | A user loses a share that way. |
| a9445c79 | crates/gui/src/model/sets.rs | A file whose type changed since a failed plan counts with its old slot number. | not stated | A failed plan after a type change turns up. |
| c471de1f | crates/gui/src/model/sets.rs | The automatic set is found by name, so a renamed one still gets a share line. | The views and the engine ignore that line once the file is a member again. | That line confuses a user. |
| 46ea18d0 | crates/gui/src/model/sets.rs | The predicted set id ignores preset aliases and the _detail join, so it can mispredict. | not stated | The predicted id is wrong in use. |
| e51aba43 | crates/gui/src/model/sets.rs | A set with a _fuzz or _sheen map records its _f as pbr_fuzz again in the next plan. | It is recorded again in a step of its own, so the result stays the same. | A user sees that happen in the plan. |
| 42e108da | crates/gui/src/model/shared_alpha.rs | A set with no shader leaves its owner normal pairs unsure, so that normal is neither written nor cleared in the step. | Other keys are unaffected, and the plan shows the result afterwards. | not stated |
| 6f6979cb | crates/gui/src/model/target_mod.rs | A BSA-packed target lists its records only, not its loose files. | not stated | Owners hit it, so read the scan's origin rows. |
| d392ba1b | crates/gui/src/model/txst_map.rs | A user junction inside the export folder is followed, so a write can land outside it. | It is treated as for every other output. | The engine's write boundary resolves real paths. |
| 803614a6 | crates/gui/src/model/txst_map.rs | A link on game slot 5 with no kind of the set has no row, so it turns no feature on. | Slot 5 has no feature key yet, so there is no feature to turn on. | Slot 5 gets a feature key. |
| d303a218 | crates/gui/src/model/viewport3d.rs | The preview changes only the slots, not the TXST DNAM flags or decal data. | not stated | A preview mismatch is traced to those flags or data. |
| 97645efc | crates/gui/src/model/xpmf_json.rs | A typed path without textures/ or .dds is not matched to an output, so it is not checked. | not stated | Users type those forms. |
| 802f936e | crates/gui/src/nif_cmd/mod.rs | Files are read one at a time, so a whole mod folder can take a long time. | not stated | A whole mod folder takes too long. |
| ec5b2eaa | crates/gui/src/nif_cmd/sources.rs | Every folder is asked for every texture, which is slow with many mods. | not stated | A profile with thousands of mods is slow. |
| f61e9b1f | crates/gui/src/project.rs | A write made after the re-check and before the move is replaced, as Windows cannot replace only if unchanged. | Windows has no replace-if-unchanged operation. | not stated |
| d03da24f | crates/gui/src/project.rs | The staged leftover file is not shown when a project write is refused. | not stated | The ChangedOnDisk refusal carries text. |
| ccf4d364 | crates/gui/src/project.rs | A batch of removals rebuilds its place index after each write, and reads the text again. | not stated | A reset with a PBR follow-on is slow. |
| 50a92a8a | crates/gui/src/project.rs | An alias refused because another file has that name is counted as taken here. | not stated | not stated |
| ede824b0 | crates/gui/src/project.rs | An entry written as an inline table moves to the end of the files section. | not stated | It bothers someone. |
| db5ec404 | crates/gui/src/sets_doc.rs | A kept key in another set's add still moves its first match there, which can split a same-stem pair. | not stated | A user reports a same-stem pair split across sets. |
| 5f53167e | crates/gui/src/settings.rs | A write to gui.toml made after the re-check and before the move is replaced, as Windows cannot replace only if unchanged. | Windows has no replace-if-unchanged operation. | not stated |
| afe7ea8b | crates/gui/src/ui/cube_section.rs | Engine error lines are matched to a field by their leading text, not a structured field. | not stated | The engine adds a field to CFG-INVALID. |
| e4f1a547 | crates/gui/src/ui/cube_section.rs | An inherited highlight clamp cannot be unticked, as the engine has no off value. | Only a precedent is cited: Blur, Note DT13. | Users need to untick it. |
| 336a5c91 | crates/gui/src/ui/dialogs.rs | One look-up per texture runs while the reset question is open. | not stated | A huge selection makes it slow. |
| f85c95ab | crates/gui/src/ui/drawer.rs | Each visible warning row scans the intended keys every frame and again on an index rebuild. | not stated | a profile shows the scan costs time |
| 3da540c0 | crates/gui/src/ui/group.rs | Two draws sharing one parent Ui get the same header ids and merge their AccessKit nodes. | The app draws each surface in its own panel, so two draws never share a parent. | one parent ever holds two draws, then give each draw a push_id scope |
| 6f76f631 | crates/gui/src/ui/group.rs | Ids are hashed to a u64 first, so egui's own persistent-id helper is not used. | egui ids carry a Debug bound that this hashing avoids for any id type. | egui drops the Debug bound, or every caller's id type derives Debug |
| 7c59d98f | crates/gui/src/ui/input_name.rs | A second slash-key press in one frame is not stopped, because the decision uses the selection from before the frame. | Key repeat is 30 ms or more apart and frames are shorter, so this rarely arises. | a slow frame ever deletes a slash under a held key |
| 6e7193fe | crates/gui/src/ui/meshes.rs | The edit column's width cap is one frame behind during a drag. | not stated | the 3D view dips below its minimum for a frame |
| 512e515f | crates/gui/src/ui/meshes/edit_ctrl.rs | Every curve key is one grid row, with no virtual scrolling of rows. | Corpus curves have at most 8 keys. | curves reach a few hundred keys; then use show_rows |
| 632592b4 | crates/gui/src/ui/meshes/edit_extra.rs | Typed rotations past about 3754 degrees are clamped to the maximum instead of wrapping. | not stated | not stated |
| 19c98f8c | crates/gui/src/ui/meshes/edit_extra.rs | An SDTA that is not a JSON list is left unchanged, so its height is not written. | HH_OFFSET wins in game anyway. | not stated |
| bd5a5ac4 | crates/gui/src/ui/meshes/edit_fields.rs | A warning that appears later on a closed flag list stays hidden inside it. | The Export footer still names the blocking warning. | users miss a new warning in a closed list |
| 3b740fa9 | crates/gui/src/ui/meshes/edit_panel.rs | Below about 300 px of panel height the editor's lower part is cut off. | The footer stays whole and clickable, so Export still works. | a window that small must work |
| 076df880 | crates/gui/src/ui/meshes/edit_panel.rs | The idle dot is a hand-drawn copy of status::dot, with no Idle status. | Only this view needs an idle dot, so the copy stays here. | another view needs an idle dot; then add Status::Idle |
| d6004fac | crates/gui/src/ui/meshes/edit_panel.rs | The diff lines are read at the click and go stale after a later edit. | Diff… again reads them anew. | not stated |
| 667d3420 | crates/gui/src/ui/messages.rs | A new toast's first frame draws the stack one toast too low. | A fix costs a second pass of the whole UI, and egui allows one such pass per frame, which another measure may already take. | egui sizes anchored Areas in the same pass. |
| 68daace3 | crates/gui/src/ui/pgp_fields.rs | Accessibility value changes skip the drag range, so a value can go out of range. | not stated | not stated |
| ca1a83dc | crates/gui/src/ui/rename_dialog.rs | The rename table has no New column, so one row is renamed by unticking the others. | In this fixed-size dialog a New column was too narrow to read. | the rename dialog becomes resizable |
| baf8455a | crates/gui/src/ui/set_preview.rs | The saved window width uses an excess measured once, so a dragged width is saved slightly narrower. | A saved width never passes the widest content's minimum, so it stays bounded. | a saved width passes the widest minimum, or a drag must return exactly |
| 92e3bc10 | crates/gui/src/ui/sets_column.rs | Docked helpers count as extra members and helper tiles as full chips, so a card may be estimated too tall. | Drawing corrects the estimate (FM32), so the error is only a layout guess. | a scroll jump shows |
| 9b9b3aa3 | crates/gui/src/ui/sets_column.rs | Three badges meeting in one spot are split pairwise in list order, not at a common point. | The dock draws at most two badges per chip, 16 px apart, so this does not arise. | not stated |
| e40208c6 | crates/gui/src/ui/settings_panel.rs | Only a few rows give their reset button a screen-reader name. | not stated | name every row's reset button, with tests |
| 379d4bc2 | crates/gui/src/worker.rs | Thumbnails read each whole DDS file, so a folder of 4K files reads every byte once per session. | The cost is one read per session, so it only matters for large folders. | open time shows it |
| 59687d14 | crates/gui/tests/it/main.rs | Module scan is line by line, so inline mods, macros and cfg_attr paths are not followed. | not stated | a test file declares modules that way |
| 1453ad1e | crates/gui/tests/it/main.rs | The directory walk follows links, so a link cycle would recurse without end. | not stated | a link appears under a scanned root |
| c12573ce | crates/gui/tests/it/main.rs | The source scan is line by line, so a call split across lines or behind a helper is missed. | not stated | a harness builder is wrapped |
| a022590d | crates/gui/tests/it/return_scan.rs | Return scan miscounts braces in multi-line strings, comments, closures and match arms. | not stated | a test does any of these |
| 6b866114 | crates/gui/tests/it/return_scan.rs | Positional checks pass some guard shapes that hide a return with no reason. | not stated | a test writes any of these shapes |
| 7de426a1 | crates/gui/tests/ui_drive/checks.rs | Bare tiles are flagged only when most tiles have text, so one lettered tile among bare ones is missed. | not stated | not stated |
| a3f4451c | crates/gui/tests/ui_drive/checks.rs | A node only has to touch the text's rect, so a nearby wrong node can pass. | Rotated or right-aligned text has a wider rect than its glyphs. | a stray neighbour hides a miss |
| 12e25a40 | crates/gui/tests/ui_proof/invariants.rs | The scroll bar check covers vertical bars only; horizontal bars are not read. | Every bar of the shipped screens is vertical. | the app gets its first horizontal bar |
| 81c18b3d | crates/gui/tests/ui_proof/invariants.rs | A status circle is judged by tree nodes, so an unlabelled painted widget counts as no node. | not stated | a status circle sits in a widget the tree does not list |
| 54e6cf83 | crates/gui/tests/ui_proof/invariants.rs | The off-window check misses previews, tooltips, error states, light theme and windows under 1100 wide. | The headless run has no GPU, so those views are not drawn. | a user sees a fault hidden in one of those views |
| 15c26d0f | crates/gui/tests/ui_proof/invariants.rs | Only a label's left and right cuts are listed; top and bottom cuts appear only in the summary. | The summary finding still counts top and bottom cuts. | the first vertical cut a user reports |
| f67f722d | crates/gui/tests/ui_proof/invariants.rs | Cut text is judged by the smallest node holding its rect, which can be the wrong node. | not stated | a hit names the wrong node |
| 177c3310 | crates/modscan/src/store.rs | No scan lock is taken off Windows. | This app does not ship off Windows; in-memory stores skip the lock. | the app ships on another system; then use File::try_lock |
| 45ec5e8f | crates/modscan/src/store.rs | Off Windows, a file appearing after the check is replaced by the move. | The app ships on Windows only. | not stated |
| 3ff0329c | crates/modscan/src/store.rs | The interner keeps dropped path ids, and orphan path rows stay in the store. | The store size is bounded by distinct paths ever seen. | store size starts to matter |
| 3572af38 | crates/nif/src/anim.rs | Bit 4 is read as play backwards, and the phase is not checked against the engine. | not stated | an engine capture shows a different phase |
| 71ee77e9 | crates/nif/src/ctrl.rs | A malformed text-key block reads as no keys, with no error shown. | The sequence itself still reads. | not stated |
| 81bae88d | crates/nif/src/diff.rs | Blocks are paired by number, so one inserted in the middle shows every later block as changed. | not stated | every block type's references can be read |
| 2294a44e | crates/nif/src/edit/structural.rs | Orphan interpolators are not counted when deciding whether to copy a shared one. | not stated | orphans come back to life |
| 0cce7821 | crates/nif/src/edit/validate.rs | Block order is not checked against scene-graph order for heeled shapes. | not stated | two heeled shapes in game with swapped block and child order |
| d73b9a12 | crates/nif/src/model.rs | A particle controller and the controllers chained after it are not read. | not stated | not stated |
| 87929e3a | crates/render3d/shaders/cs/ExtendedMaterials/ExtendedMaterialsLodTerrain.hlsli | Terrain height is bilinear, but the engine mesh uses two triangles per grid square. | The error is within a unit or two on steep slopes. | blends visibly float on terrain |
| 30a23d09 | crates/render3d/shaders/cs/ExtendedMaterials/ExtendedMaterialsLodTerrain.hlsli | Skirts shallower than 128 units still flatten to the land. | not stated | a generator makes skirt vertices in the mesh |
| 0a958e7a | crates/render3d/shaders/cs/Lighting.hlsl | Between LOD edge vertices coarser than the grid, the edge stays a chord of the land. | not stated | slivers show; then add a skirt |
| 8042a519 | crates/render3d/shaders/cs/Lighting.hlsl | Loaded land's specular colour is taken as white. | The landscape material's specular is white. | a land material differs; then bake the colour |
| 34c6a4bd | crates/render3d/src/cs_settings.rs | ENABLE_ACESCG is not compiled, so the readback has no ACEScg conversion. | Without the define no user can turn ACEScg on. | a user reports ACEScg on |
| fb52bfac | crates/render3d/src/effect.rs | Skinned shape draw order uses the file's middle, not its bones' spheres. | not stated | a mesh shows another draw order |
| a06756ca | crates/render3d/src/hdri.rs | The ambient integration has no memo, so it runs on every call. | A rendered frame calls it once, at about 12k multiply-adds. | a profile shows it |
| bbc7fcec | crates/render3d/src/lib.rs | Hidden opaque shapes can leak specular and reflectance into deferred pixels in the composite. | not stated | a leak shows in a preview |
| 8c7ace9c | crates/render3d/src/particles/sim.rs | Particles ignore turbulence and colliders. | not stated | a mesh looks wrong without them |
| 01f102a0 | crates/render3d/src/particles/sim.rs | The decay curve is not measured and is read as an acceleration. | not stated | a burst looks wrong against a capture |
| 424f1d8c | crates/render3d/src/permutation.rs | Shader types 5 and 6 keep their technique, which may not match the capture. | Those techniques compile. | a capture shows they should be dropped |
| 8a6997f6 | crates/render3d/src/replay.rs | Blended subjects cannot be replayed; the replay returns an error. | not stated | not stated |
| f03bacfc | crates/render3d/src/textures.rs | Parallax steps by 1/128 of the texture, so relief finer than that can be missed. | not stated | a preview shows missed relief |
| 2a67fcc0 | crates/vfs/src/archive/extract.rs | A killed run leaves its temp file, which no later run deletes. | A run cannot prove the file is its own. | users report leftover temp files |
| 49cb7bc1 | crates/vfs/src/archive/extract.rs | Temp file is not flushed before publish, so power loss can leave an empty file at a final name. | Owner accepted this limit on 2026-12-01. | a user reports a damaged file after a power cut |
| ef608c67 | crates/vfs/src/archive/extract.rs | A short name made during the run is not seen by the first look. | A later entry spelling it is caught by the no-replace rule. | a kept file is reported as Appeared that an earlier entry wrote |
| b94b3419 | crates/vfs/src/archive/extract.rs | A folder swapped for a link after the look can take a write elsewhere. | The change is treated as accidental, not tampering. | a user reports a write through a link made during a run |
| 5bffc5e5 | crates/vfs/src/archive/extract.rs | Off Windows the archive is identified by path, which a changed directory or link can defeat. | not stated | extract is used outside Windows |
| f5ab73b4 | crates/vfs/src/archive/extract.rs | Off Windows the target is canonicalised by name, so a link swapped in between is followed. | not stated | extract is used outside Windows |
| 75e44f58 | crates/vfs/src/archive/extract.rs | A replaced file is recognised by size and time, not a hash, so a changed edit can be replaced. | not stated | a user reports a replaced edit |
| 009170f3 | crates/vfs/src/archive/extract.rs | A program rewriting the file between the last look and the rename loses its write. | The same window exists in every write_atomic export. | a user reports a lost edit |
| 25685add | crates/vfs/src/fmt.rs | Off Windows the date uses UTC, not local time. | The GUI ships for Windows only. | the GUI ships on another platform |
| ad2102e6 | crates/vfs/src/pack.rs | A split pack name of 238 to 240 characters still fails at the first archive name. | not stated | someone meets that name length |
| ab93b0cb | crates/vfs/src/pack.rs | A first run into a new destination walks its input twice. | The extra walk happens only once, on a first run. | the walk shows in Create timings |
| ecebf2ed | crates/vfs/src/pack.rs | Pack can leave unrecorded names out of its report, with no warning for them. | not stated | Pack must tell users about unrecorded archives it left live |
| 3c0c4b39 | crates/vfs/src/pack.rs | Consent to replace a file uses size and time, so an edit that keeps both can be replaced. | not stated | users must tell edits apart by content |
| be02215a | crates/vfs/src/pack.rs | A kill or failed repair can leave a provisional record that accepts a planted archive. | not stated | the publisher can record claims only after installing files |
| cbb783fa | crates/vfs/src/pack.rs | Stale loaders can stay live while their old archives are moved aside. | not stated | publishing can coordinate removal without weakening recovery |
| b08fb722 | crates/vfs/src/pack.rs | Re-linking _sdc between checks is not guarded, so writes could go elsewhere. | not stated | a user reports another tool doing this during a pack |
| 5bb7f79c | crates/vfs/src/pack/publish.rs | Directory entries are not flushed, so power loss can lose the last rename or record write. | not stated | a user reports a damaged record after a power cut |
| 6c620d62 | crates/vfs/src/pack/publish.rs | Off Windows the delete goes by name after the check, so a replaced file can be deleted. | not stated | a user reports a lost edit |
| 78724457 | crates/vfs/src/pack/publish.rs | Another program writing inside _sdc while the lock is held is not covered. | not stated | a user reports another tool writing there |
| f4c42fa4 | crates/vfs/src/pack/publish.rs | Off Windows the move is a check then a rename, so a file created between them can be replaced. | not stated | Pack is used outside Windows |
| 38f25e60 | crates/vfs/src/pack/publish.rs | Off Windows the file is deleted by name after the check. | not stated | Pack is used outside Windows |
| c2c2c79b | crates/vfs/src/pack/publish.rs | Another program's record write between the re-read and the replace is lost. | Only a program that ignores pack.lock and _sdc can hit it. | a user reports a lost record |
| 829c01b3 | crates/vfs/src/pack/publish.rs | Off Windows the move and delete use a pathname with no handle, so the target can be replaced. | not stated | a no-replace move and identity check exist there |
| 83e2b648 | crates/vfs/src/pack/record.rs | Off Windows an entry is checked, then opened by name, which can follow a swapped link. | not stated | extract or Create is used outside Windows |
| 1caa61f6 | tools/cs-bundle.py | The walk differs from includes::expand on dot segments and angle-bracket includes. | This pin is unaffected, and closure tests catch any difference. | the next pin update |
| e3756bd8 | tools/doc-lint.py | Doc scans read line by line, so split phrases are missed and code-fence text is judged as prose. | not stated | a page needs either |
| 756bf4b5 | tools/mipq-compare.ps1 | The summary trusts its config list, which can hide a candidate if it disagrees with the report. | not stated | phase 2 passes the report's own list |
| b6acc3d7 | tools/mipq-compare.ps1 | Run type 'Colour' passes the script check but fails the Python choices. | not stated | phase 2 lowercases it before the call |
| cffd4bfa | tools/profile-corpus.ps1 | Links under the mod folder are skipped, so their files are not in the corpus. | Skipping links keeps the scan inside the mods folder. | an owner mod is a link |
| 7f7bb1b9 | tools/profile-paths.ps1 | Mapped and subst drives are not resolved, so a protected path behind one is not caught. | not stated | a protected path is reached through one |
| b706d30c | tools/profile-run.ps1 | The first attempt of a corpus and build needs an expected byte count typed by hand. | not stated | Expected records planned output sizes |
| 4c19b541 | tools/profile-samply.py | The samply sidecar layout is unverified against a real run. | A missing key stops the run with a message, so no error is silent. | a real run is seen |
| d431d8f4 | tools/profile-summary.py | The recorder and sampler clocks share no zero, so CPU buckets may be off by tens of ms. | The unrecorded-CPU column is informational only (spec 4.2). | a decision rests on that column |
| a8295477 | tools/profile-summary.py | A report from elsewhere can count one DDS twice under path aliases. | not stated | phase 2 normalises keys like the engine |
| 9c64310d | tools/profile-summary.py | Without run type and expected, a guard or config list gives no insufficient verdict. | not stated | phase 2 makes both required |
| a7edeb92 | tools/profile-summary.py | An explicit cutout run inherits colour requirements when a guard names part B. | not stated | phase 2 lets the run type decide required parts |
