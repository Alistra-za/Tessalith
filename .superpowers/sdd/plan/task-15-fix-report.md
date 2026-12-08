# Task 15 fix report

Findings 2-6 of t15-review.md.

- 2: crates/engine/src/api.rs, `a_default_bc6h_record_ignores_the_tag` now loops Default, Fast, Ultrafast as the recorded (and job) effort. RED: mutation `recorded_effort != Effort::Default` in the currency guard (api.rs ~:1863) failed it (left `[Kept { older_encode: true, lower_target: false }, Stale]`, right `[Current, Current]`); restored.
- 3: `process_file` takes `bc6h: &Bc6hMaxNames` (run_one passes the run's `bc6h` from api.rs ~:4622 through the spawned closure); the writer calls `bc6h.record_tag(ir, hdr)`. No byte change.
- 4: also_export.rs `an_also_copy_carries_the_twin_tag` uses `fork-bc6h-r0-ir+fork-bc6h-r0-hdr`. RED: mutation inserting today's names (`fork-bc6h-r1-ir+fork-bc6h-r1-hdr`) into the copied `encoders` in also/mod.rs failed at also_export.rs:2108; restored (git status shows also/mod.rs clean). Wrong implementation caught: a copy that replaces the tag with today's names.
- 5: DECISIONS NN1 frame 354,104 bytes (plain edit).
- 6: CHANGELOG second route reworded: "everything else (real HDR, and linear RGB even when every value is at or below 1.0)".

Gates: fmt clean, both clippys exit 0, `cargo test -p engine -p sdc` exit 0 (all test results ok, includes encode_versions, golden, encode, also_export), doc-lint 0 failures. No pin moved (no pin file changed).
