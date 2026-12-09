## 3.4.1

- **Crash edits are kept when Tessalith can't read them.** If another program held a crash recovery file while your project opened, **Save** no longer deletes it, and **Messages** names it. Close that program and open the folder again before you save to get those edits back. **Save** also keeps the crash edits beside an `sdc.toml` that was read-only when the folder opened and that you fixed by hand since: open the folder again before you save to get them back. A fixed read-only project no longer gets an older backup restored over it: the recovery its banner named is offered whatever its age, and other backups only when they are newer than the file.
- **Borrowed BC5 PBR normals.** `FMT-BC5-NORMAL` now blocks BC5 only on the `_n` a borrower whose shader reads Z directly really borrows, also while that file has an error or waits for your answer. That file's Format pickers no longer offer BC5. Advanced Skin sets under Community Shaders now accept BC5 normals too - this needs CS's dev build, as for PBR.
- **Copy settings and 1-bit alpha.** **Copy settings** no longer refuses **Channel weighted** on a BC1 or BC3 texture whose 1-bit alpha came from a rule, when the copied **Alpha** switches to or from **Remove**.
- **Archives fixes.** Closing Tessalith from the taskbar while it is minimized now asks about a running extract, Create, export or Pack, and about unsaved edits, as an open window does. A Create recovery report stays until you dismiss it, and the Pack window no longer covers it. Create keeps the rules you typed when two windows are open, and checks for archive names that differ only in case before it asks to replace anything. The Browse table scrolls sideways in a narrow window, and the file filter keeps the keyboard during a mod scan.

Source: https://github.com/Alistra-za/Tessalith/tree/v3.4.1

Full changelog: https://github.com/Alistra-za/Tessalith/blob/main/CHANGELOG.md
