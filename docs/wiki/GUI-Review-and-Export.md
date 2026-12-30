# Review and Export

For mod authors exporting a project or a few sets, Review shows which files Tessalith will touch. The Files tab shows what happened.

## The Export button

Click **Review n files…** in the header to review the whole project. Pending NIF edits appear beside the file count. **Export** in the **Ctrl+K** palette does what the header button says, even with Review open for one set or group. If the header says **Export n files now**, the palette starts the whole-project export immediately. <!-- D:JY2 -->

To skip Review on a clean export, tick **Export without review next time** beside **Close** in Review. Clear **Export without review** in **Settings…** to bring Review back. Both controls need an open, writable project that has finished opening. <!-- D:JY3 --> The choice belongs to this project and starts off. It saves at once if the project document is clean, or with your next **Save** if you have edits. <!-- D:JY1 -->

**Export n files now** writes on click. You'll see it when planning has settled, there are files to export, and nothing needs review. [See what opens Review](#review). <!-- D:JY2 -->

## What Export does

When the export opens Review, follow these steps.

1. Check the files and resolve any blockers in [Review](#review).
2. Click Review's **Export** button. Tessalith saves pending settings in `sdc.toml` and `sdc-project.toml` before writing outputs. Review writes only over the list on screen: while a plan runs the button is off with **Planning…** beside it. If the plan or the JSON file name changes as you press, nothing is written, the status line says so and the next press exports.
3. If a source changed on disk, Tessalith plans again and writes nothing: check the new list and press **Export** again. An alpha helper, any face of a cube and the normal a roughness bake reads count as sources too. <!-- D:PB7 -->
4. The [Files tab](#the-files-tab) opens when the export starts.
5. After a complete texture export, Tessalith writes the [PGPatcher JSON](GUI-PGPatcher-JSON.md#where-the-json-goes), then any [NIF edits](GUI-NIF-Edit.md). A hair normal's JSON is written after a cancelled or failed export too.

Export can't write into the folder it reads. With no export folder chosen, Review blocks the write. [Choose the destination](GUI-Main-Window.md#export-to).

**IMPORTANT:** files an earlier export wrote that the project no longer produces stay in the export folder. Tessalith never deletes them. After an export, the Files tab lists under **Old names (n)** the old files whose new one has another name or place, unless a slot path or a JSON file of the mod names them. <!-- D:RF1 -->

Discarding edits, a crash or a read-only `sdc-project.toml` never makes the next export take Tessalith's own JSON for one edited outside Tessalith. <!-- D:FC11 -->

## Encoding every output again

Export encodes only what changed ([what counts as changed](Validation-and-Output.md#re-runs-and-if-changed)). After a Tessalith update that changes how a texture type is encoded, or to rebuild a mod from scratch:

1. Open **Tools ▾** in the header and tick **Re-encode every output**. The menu stays open.
2. Start a whole-project or scoped export and confirm it if Review opens.

- This re-encodes the outputs of this export that the destination's manifest already records.
- A file that isn't Tessalith's is still kept: [Not written](#not-written).
- The tick is for one export: it clears itself when that export starts, and it isn't saved. <!-- D:JA11,JA12 -->

When an export keeps outputs instead, its **Export details** in the Files tab say how many of each kind, for example `1 kept at a higher quality target`, and point you to this item.

## Exporting part of the project

Use these when you're tuning one set and don't want to wait for the whole mod, or when finished sets should stop being rewritten.

- **Export set** (a card's right-click menu), **Export n sets** (the menu of a selection) and **Export group** (a group header's menu) export only those sets. A borrowed slot or resolved slot link brings its source set along, including any sets it borrows from. <!-- D:HF10 -->
- These commands open Review for the selected sets. The same [project preference](#the-export-button) allows a clean selection to export immediately. Other sets' problems don't hold it back. Project-wide blockers still apply. Review's button names the selection, for example **Export group Armor**. Closing Review or finishing the export clears the export scope. <!-- D:JY2 -->
- **Exclude from export** on a group header leaves its sets out of every whole-project **Export** until **Include in export**. **Export group** on an excluded group still exports it, and the group stays excluded. A set borrowing from an excluded set doesn't bring it in: the excluded set's file on disk is used as it is. <!-- D:HF11 -->
- Files of the sets left out stay exactly as they are in the export folder: Tessalith doesn't touch, rewrite or report them. Their per-set JSON files stay too, and the PGPatcher JSON keeps their entries ([Where the JSON goes](GUI-PGPatcher-JSON.md#where-the-json-goes)). <!-- D:HF12 -->
- With either **Also export** option on, a partial export writes the PBR folder only. Its Review omits the [Also settings](Set-Shaders.md#turn-it-on). An excluded group gets no Vanilla or CM files.

These entries are greyed while an export runs, and **Export set** is greyed on a set whose files are all gone.

## Review

Review opens in the bottom panel. Even with **Export without review** on, blockers, undecided textures, counted problems, writable NIF edits or an applicable **Also export** tick bring you here. Checks, Notes, queued fixes and marked warnings don't prevent a clean export. <!-- D:JY2 -->

You can edit the project with Review open and its lists update. A click on **Export** writes: deciding the last texture doesn't, and neither does Enter. **Close** leaves. <!-- D:CA19 -->

![The Review tab.](../img/gui/GUI-Review-and-Export/review-tab.png)

- **Blockers** (red) carry the buttons of [Rows and their fixes](GUI-Problems.md#rows-and-their-fixes). A missing export folder, a missing preset (**Choose preset…**), a read-only `sdc.toml` and an `sdc-project.toml` that can't be used count as blockers. <!-- D:FP8 --> Export stays greyed with the reason ("Fix 2 blockers first").
- **Undecided** rows carry the same buttons as Problems, and **Accept all suggestions**: [Deciding from the list](GUI-Problems.md#deciding-from-the-list). Warnings aren't listed here and don't hold back Export ([Problems](GUI-Problems.md#rows-and-their-fixes)), except a slot path with no file, which is an amber row under **Blockers**. <!-- D:RL6 -->
- **What will be written** groups the primary outputs by path under **Will be written**, **Up to date**, **Kept** and **Not Tessalith's** (files the export will leave alone: [why](Validation-and-Output.md#files-tessalith-didnt-write)). You can export while it says *checking which changed…*. A path labelled *depends on this export* is one Review can't yet say will be written. **Will be written** counts every DDS file it lists. It reads *up to 3* when one of them has that label and other files are already in another group. <!-- D:RH1 --> The list also shows the state of each JSON. <!-- D:JY7,JY8 --> A hair normal's JSON [follows the exported normal](Texture-Packing.md#what-the-json-says), and its line says so.
- **Also updated:** lists other paths the export can change, including project settings, ownership records, the output manifest and borrowed-slot copies. Hover an entry for its full path and purpose. An extra output folder has one entry for its contents. <!-- D:JY4 --> For each NIF that will be written, the list includes the NIF and its export record. It includes the draft when Export needs to save edits or identify an older draft for its first export, plus any recovery files it will back up or remove. <!-- D:LD1,LD3 -->
- **NIF edits** lists each edited NIF. An edit that can't be written, or whose file on disk you chose to keep, is under **NIF edits skipped** with its reason. <!-- D:RH1 --> You can still export the textures. Cancelling the texture export leaves the NIFs alone.

**Export 20 files (skip 2 undecided)** writes the decided textures. A project without textures to write names its JSON files there. **Close** cancels an export queued from Review.

### Options

**Options** starts closed. Open it for **Also export as**, the extra folder names, CM settings, skipped sets and **Recipe settings…**. An Also blocker opens this section and gives its reason under **Blockers**. When Options is closed, its heading still names the active folders and any skipped sets. <!-- D:JY5 --> With an Also tick on, **Export 20 files + Vanilla folder** counts the primary PBR files. The extra folders are planned during export. <!-- D:JF1 --> [Choose the Also folders and recipe](Set-Shaders.md#where-the-folders-go).

### Overwrite questions

A NIF whose export path holds a file Tessalith didn't write asks **Keep the edited file** or **Overwrite it**. Neither is preselected, and Review's **Export** stays off until each is answered. The answer is tied to the file as it is now and applies to the next export only ([NIF exports](GUI-NIF-Edit.md#a-file-tessalith-did-not-write)).

A JSON edited outside Tessalith asks nothing here: the export keeps it and lists it under [Not written](#not-written), where you can overwrite it. Once you have chosen to overwrite it, Review reads "edited outside Tessalith; will be overwritten, as you chose" (a hair JSON: "may be overwritten"), until the file changes again. <!-- D:LY9 --> For an edited hair JSON it warns "it may not match the exported normal until you choose Overwrite". Until then PGPatcher may read the normal as the wrong kind. <!-- D:PP10 -->

## The Files tab

The **Files** tab opens when Export starts, with one row per file and its state. A file that only got a new name says `copied from <old file>` ([why](Validation-and-Output.md#re-runs-and-if-changed)). **Failed only** and **Has warnings** narrow it and show how many files a click would list, and **Show in Explorer** on a row selects the written output. <!-- D:RJ2 -->

- **Save report…** writes the report as JSON Lines or Markdown, to the file the Save dialog confirmed. If another export runs while the dialog is open, or the chosen file changes before the write, nothing is written and the status line says to save again. <!-- D:LY11 -->
- **Copy CLI command** copies the matching command line: [CLI reference](CLI-Reference.md#does-the-cli-use-my-gui-edits).
- **Export details** lists what the export did besides converting, including JSON files written or kept, borrowed-slot copies and files left in place. The Markdown report has the same lines under **Export details**. <!-- D:FN4,JY19 -->

Read the result in **Files** or **Messages**. Written, up-to-date, failed, kept, not written and cancelled outputs account for the progress total. Skipped source files have a separate count. With Also folders, each phase reports its own results. <!-- D:JY8 --> An Info line counts the artist-check warnings.

### Not written

When an export leaves files alone because they aren't Tessalith's ([the rule](Validation-and-Output.md#files-tessalith-didnt-write)), the **Files** tab shows a **Not written (n)** section above **Export details**, from the first such file on. The export's toast counts "n not written". Each row is a file and its reason; hover the reason for the whole line. <!-- D:LY8 -->

![The Files tab's Not written (4) section: Select all, four files with a box, the path and the reason (one ticked, one unreadable with its box off), then Overwrite 1 selected file and Keep these 4 files.](../img/gui/GUI-Review-and-Export/files-not-written.png)

1. Tick the files to replace, or **Select all**.
2. Click **Overwrite n selected files**. The same export runs again, for the same sets, and opens Review if it would anyway. (If you ticked only a `_sdc\generated.json` that couldn't be read as JSON, that file is rewritten at once and no export runs.) Each ticked file is written only while it still holds the bytes its row showed. If `sdc-project.toml` changed on disk, the **sdc-project.toml changed on disk** dialog can open first. Once you reload or overwrite there, export again to get a fresh list.

Or click **Keep these n files**: the list clears and the files stay as they are. An **Overwrite** still waiting, in Review too, ends. <!-- D:LY8,RD7 -->

**Overwrite** clicked while the export runs starts when it has ended. The section then says "Overwrites n files when this export ends", with **Undo** beside it. To change the choice, tick other files and click **Overwrite** again. Nothing is overwritten if you cancel the export, change or reload the project, export again, open another folder or close the window, or if the export fails or needs a new plan first; **Messages** says why. `_sdc\generated.json` can be ticked only once the export has ended. <!-- D:RD2,RD3,RD5 -->

- A ticked file that changes before the write is kept and listed again, "changed since you chose to overwrite it". One you delete is refused once; the next export writes it as a new file. <!-- D:LY4 -->
- A file Tessalith can't read, or a row that says link, can't be ticked; hover its box for why. A link to a readable file that no record covers can still show a box you can tick, but Tessalith never writes through a link: the retry lists it again as a link.
- After you edit the project both buttons are off, and the section says why. If the export still runs, they come back when it has ended; otherwise export again.
- Enter presses neither button.
- When `_sdc\generated.json` is a link, a row says so from the moment the project opens, until a reload finds a plain file: Tessalith neither reads nor replaces it. <!-- D:LY13 -->

## Packing the export into BSAs

**Pack…** in the Files tab packs your export folder's textures into Skyrim SE BSAs, as [`sdc pack`](CLI-Reference.md#sdc-pack) does. It is greyed while an export runs or while the export folder isn't on disk; hover it for the reason.

1. Click **Pack…**. **Pack textures into BSAs** opens with your export folder, its folder name as **Name**, and a `<folder> packed` folder beside it as **Destination**.
2. Change what you need. **Choose…** picks another folder or destination; a **Name** and **Destination** you didn't change follow the folder. <!-- D:RQ1 --> **Max size** takes what [`--max-size`](CLI-Reference.md#sdc-pack) takes. **Leave `<Name>.bsa` free for meshes and scripts** and **Add a loader plugin (`<Name>.esp`)** match `--keep-main-bsa-free` and `--loader-plugin`.
3. Click **Pack**. Enter and Space don't start it, because Pack writes files. If the Archives page has an archive in the destination open, Pack closes it first so it can replace the archive. If an earlier pack left archives with that name there, Pack replaces them. If **Archives > Create** wrote an archive under a name Pack wants, the dialog asks before it replaces it. <!-- D:OX --> When the **Name** or **Destination** isn't the folder's default, the dialog lists the ones Pack would replace or remove, with who wrote each, and asks first: **Replace n archives** goes on, **Don't replace** goes back to the form. <!-- D:RQ2 --> Create's `<Name> - Textures.bsa` is in that list too, because every pack writes it. <!-- D:QE --> The list can also name an archive that a smaller pack then keeps: an older archive of textures that records no writer, or one of Pack's own when another pack's record in `_sdc` can't be read. Then it counts the files as they go in.
4. Read the result: each archive with its size and file count, the plugins written, the files removed, warnings, and every loose file Pack scanned, with its reason. **Open folder** opens the destination. The result stays until you click **Close**, even if another dialog hid it: **Pack…** shows it again.

![The Pack textures into BSAs dialog with its folder, name, destination and size fields.](../img/gui/GUI-Review-and-Export/pack-dialog.png)

- Files Pack can't store stay loose, and so does everything that isn't a `.dds` under `textures\` ([what stays loose, and how the archives are named](CLI-Reference.md#sdc-pack)). Large textures are stored so the Faster Archives mod can unpack them in parallel; the game reads them without it too.
- Pack replaces only files Tessalith wrote into that destination, and removes only those Pack wrote (not Create). If a file it didn't write is at one of its names when it checks, before it puts anything in place, it stops and names that file in red: no archive or plugin was published or removed ([the ownership rule](CLI-Reference.md#sdc-pack)). Pack recognises its own files by content, so a byte-identical copy of a file Pack recorded counts as Pack's. <!-- D:IK5 -->
- A file that appears or changes while Pack is putting the archives in place stops it there. The red text lists what was already replaced, installed or removed, and where any moved file is kept; pack again to finish.
- **Cancel** while it runs stops it before the archives are put in place, so nothing is published. Once that step has started, it finishes. While Pack stops, **Cancel** is greyed and the dialog says it is stopping.
- Closing Tessalith while Pack runs asks first. **Stop the pack and close** cancels it the same way and closes the window once Pack has ended; **Keep packing** keeps the window. While Pack is already stopping, closing asks nothing: the window closes once Pack has stopped. <!-- D:IK9 -->
