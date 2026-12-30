//! Run tests for publication races, guarded overwrites, cleanup and events.

mod tests {
    use super::super::super::request::OverwriteScope;
    use super::super::super::test_support::{approved, preview_fixture, OnEvent};
    use super::super::*;
    use std::sync::Arc;

    /// The kept lines end "it" after a count of 1 and "them" after more (the singular case is pinned in
    /// `tests/api.rs`).
    #[test]
    fn the_kept_lines_say_them_for_more_than_one() {
        let s = BatchSummary {
            kept_older_encode: 2,
            kept_lower_target: 3,
            ..Default::default()
        };
        let by_format = BTreeMap::from([(Format::Bc7, 2)]);
        let by_subtype = BTreeMap::from([(Subtype::Diffuse, 2)]);
        let w = kept_warnings(&s, &EvScope::Off, &by_format, &by_subtype);
        let msg = |c: Code| w.iter().find(|w| w.code == c).unwrap().message.clone();
        assert_eq!(
            msg(Code::OutKeptOlderEncode),
            "2 outputs were written by an older encode version and kept (bc7 2); --ev re-encodes them, --ev --property <words> only the matching ones"
        );
        assert_eq!(
            msg(Code::OutKeptLowerTarget),
            "3 outputs were encoded at a higher quality target than asked and kept; --on-existing overwrite re-encodes them"
        );
        // Under `--property` the tail is singular after a count of 1, plural after more.
        let scope = EvScope::matching(vec![crate::ev_scope::PropertyGroup::new(vec![
            crate::ev_scope::Property::Cutout,
        ])
        .unwrap()])
        .unwrap();
        let one = BatchSummary {
            kept_older_encode: 1,
            ..Default::default()
        };
        let w = kept_warnings(&one, &scope, &by_format, &by_subtype);
        assert!(
            w[0].message
                .ends_with("; it is outside the --property scope"),
            "{}",
            w[0].message
        );
        let w = kept_warnings(&s, &scope, &by_format, &by_subtype);
        assert!(
            w[0].message
                .ends_with("; they are outside the --property scope"),
            "{}",
            w[0].message
        );
    }

    #[test]
    fn run_protects_an_unrecorded_dds_that_appears_on_file_started() {
        use crate::events::{EventSink, VecSink};
        for mode in [
            OnExisting::IfChanged,
            OnExisting::Reencode,
            OnExisting::Skip,
            OnExisting::Overwrite,
        ] {
            let (_dir, engine, mut req) = preview_fixture();
            req.on_existing = mode;
            req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
            let path = req.output_root.join("a.dds");
            let dest = path.clone();
            let events = Arc::new(VecSink::default());
            let log = events.clone();
            let rep = Reporter::new(
                Arc::new(OnEvent(move |e: &crate::events::EngineEvent| {
                    if matches!(e.kind, EventKind::FileStarted) {
                        assert_eq!(e.job.as_deref(), Some("a.dds"));
                        std::fs::write(&dest, b"foreign bytes").unwrap();
                    }
                    log.emit(e);
                })),
                "late file",
            );
            let cancel = CancelToken::default();
            let manifest = Manifest::at(&req.output_root);
            let plan = engine.plan(req, &rep, &cancel).unwrap();
            let summary = engine.run(plan, &rep, &cancel).unwrap();
            assert!(
                events
                    .take()
                    .iter()
                    .any(|e| e.job.as_deref() == Some("a.dds")
                        && matches!(
                            e.kind,
                            EventKind::FileSkipped {
                                kind: SkipKind::UnknownExisting,
                                ..
                            }
                        )),
                "{mode:?}"
            );
            assert_eq!(std::fs::read(&path).unwrap(), b"foreign bytes");
            assert_eq!(
                (summary.converted, summary.skipped, summary.failed),
                (0, 1, 0)
            );
            assert_eq!(summary.not_written.len(), 1, "{mode:?}");
            assert!(manifest.read().unwrap().is_empty());
        }
    }

    /// The preview fixture's `a.dds` alone, exported once; then `setup(a.dds)`, and a second export that calls
    /// `on_started(a.dds)` on its `file_started`. Gives the second summary and events, `a.dds` and its first bytes.
    fn rerun_a(
        setup: impl FnOnce(&Path),
        on_started: impl Fn(&Path) + Send + Sync + 'static,
    ) -> (
        tempfile::TempDir,
        BatchSummary,
        Vec<crate::events::EngineEvent>,
        PathBuf,
        Vec<u8>,
    ) {
        use crate::events::{EventSink, VecSink};
        let (dir, engine, mut req) = preview_fixture();
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        let cancel = CancelToken::default();
        let quiet = Reporter::new(Arc::new(VecSink::default()), "first");
        let plan = engine.plan(req.clone(), &quiet, &cancel).unwrap();
        assert_eq!(engine.run(plan, &quiet, &cancel).unwrap().converted, 1);
        let a = req.output_root.join("a.dds");
        let first = std::fs::read(&a).unwrap();
        setup(&a);
        let dest = a.clone();
        let events = Arc::new(VecSink::default());
        let log = events.clone();
        let rep = Reporter::new(
            Arc::new(OnEvent(move |e: &crate::events::EngineEvent| {
                if matches!(e.kind, EventKind::FileStarted) {
                    on_started(&dest);
                }
                log.emit(e);
            })),
            "second",
        );
        let plan = engine.plan(req, &quiet, &cancel).unwrap();
        let summary = engine.run(plan, &rep, &cancel).unwrap();
        (dir, summary, events.take(), a, first)
    }

    /// `a.dds`'s source, `in/a.png`, given a new image so its recorded output is stale.
    fn change_source(a: &Path) {
        let png = a.parent().unwrap().parent().unwrap().join("in/a.png");
        image::RgbImage::from_pixel(32, 32, image::Rgb([12, 55, 92]))
            .save(png)
            .unwrap();
    }

    /// Note LY (FS audit Critical 1, second race): a recorded output deleted before the run is absent at its verdict,
    /// so its record selects no replace, and a file put there during encoding is kept and listed.
    #[test]
    fn a_recorded_output_deleted_then_republished_during_encoding_is_kept() {
        let (_dir, summary, _, a, _) = rerun_a(
            |a| std::fs::remove_file(a).unwrap(),
            |a| std::fs::write(a, b"foreign bytes").unwrap(),
        );
        assert!(std::fs::read(&a).unwrap() == b"foreign bytes", "kept");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        assert_eq!(
            summary.not_written[0].reason,
            NotWrittenReason::AppearedDuringExport
        );
        assert_eq!((summary.converted, summary.skipped), (0, 1));
    }

    /// Note LY (spec C4): a stale recorded output (its stamp moved, its bytes still Tessalith's, so classification
    /// hashed it; its source changed, so the encode differs and is a replace) that is written over during encoding is
    /// kept, and the manifest gains nothing.
    #[test]
    fn an_output_replaced_during_encoding_is_kept() {
        let manifest_before = std::cell::RefCell::new(vec![]);
        let touch = |a: &Path| {
            let f = std::fs::File::options().write(true).open(a).unwrap();
            let later =
                f.metadata().unwrap().modified().unwrap() + std::time::Duration::from_secs(10);
            f.set_modified(later).unwrap();
            change_source(a);
            *manifest_before.borrow_mut() =
                std::fs::read(Manifest::at(a.parent().unwrap()).path()).unwrap();
        };
        let (_dir, summary, _, a, _) = rerun_a(touch, |a| std::fs::write(a, b"hand edit").unwrap());
        assert!(std::fs::read(&a).unwrap() == b"hand edit", "kept");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        assert_eq!(
            summary.not_written[0].reason,
            NotWrittenReason::ChangedDuringExport
        );
        let manifest = Manifest::at(a.parent().unwrap());
        assert!(
            std::fs::read(manifest.path()).unwrap() == *manifest_before.borrow(),
            "the manifest gained nothing"
        );
    }

    /// Review r2 I2: a current-stamp recorded output whose source changed is a write classification never read, so it
    /// is observed when queued; an edit during encoding that keeps its length and mtime is still caught.
    #[test]
    fn a_same_stamp_output_edited_during_encoding_is_kept() {
        let edit = |a: &Path| {
            let mut bytes = std::fs::read(a).unwrap();
            let mtime = std::fs::metadata(a).unwrap().modified().unwrap();
            let last = bytes.len() - 1;
            bytes[last] ^= 0xff;
            std::fs::write(a, &bytes).unwrap();
            let f = std::fs::File::options().write(true).open(a).unwrap();
            f.set_modified(mtime).unwrap();
        };
        let (_dir, summary, _, a, mut edited) = rerun_a(change_source, edit);
        let last = edited.len() - 1;
        edited[last] ^= 0xff;
        assert!(std::fs::read(&a).unwrap() == edited, "the edit stays");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        assert_eq!(
            summary.not_written[0].reason,
            NotWrittenReason::ChangedDuringExport
        );
    }

    /// Review I1: an existing output without a record is observed once, so its row carries the hash to approve.
    #[test]
    fn an_unrecorded_output_is_listed_with_its_hash() {
        let (_dir, engine, mut req) = preview_fixture();
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        std::fs::create_dir(&req.output_root).unwrap();
        let a = req.output_root.join("a.dds");
        std::fs::write(&a, b"foreign bytes").unwrap();
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "unrecorded");
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        let summary = engine.run(plan, &rep, &cancel).unwrap();
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        let nw = &summary.not_written[0];
        assert_eq!((&nw.path, &nw.reason), (&a, &NotWrittenReason::Unrecorded));
        assert_eq!(
            nw.disk_sha256,
            Some(crate::publish::sha256_hex(b"foreign bytes"))
        );
    }

    /// The preview fixture's sets `sets` exported once under `mode`, with each `existing` output (`<name>.dds`, bytes)
    /// there first and no manifest, and `req.overwrite = scope(output root)`. Gives the summary, the events and the
    /// output root.
    fn export_over(
        sets: &[&str],
        existing: &[(&str, &[u8])],
        mode: OnExisting,
        scope: impl FnOnce(&Path) -> OverwriteScope,
    ) -> (
        tempfile::TempDir,
        BatchSummary,
        Vec<crate::events::EngineEvent>,
        PathBuf,
    ) {
        let (dir, engine, mut req) = preview_fixture();
        req.on_existing = mode;
        req.write_only = Some(
            sets.iter()
                .map(|s| crate::sets::set_key(&req.output_root, s))
                .collect(),
        );
        std::fs::create_dir_all(&req.output_root).unwrap();
        for (name, bytes) in existing {
            std::fs::write(req.output_root.join(format!("{name}.dds")), bytes).unwrap();
        }
        req.overwrite = scope(&req.output_root);
        let out = req.output_root.clone();
        let sink = Arc::new(crate::events::VecSink::default());
        let rep = Reporter::new(sink.clone(), "export over");
        let cancel = CancelToken::default();
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        let summary = engine.run(plan, &rep, &cancel).unwrap();
        (dir, summary, sink.take(), out)
    }

    /// Note LY: `Foreign` writes an existing output that is not Tessalith's, under `if-changed` and re-encode.
    #[test]
    fn foreign_scope_writes_outputs_that_are_not_ours() {
        for mode in [OnExisting::IfChanged, OnExisting::Reencode] {
            let (_dir, summary, _, out) = export_over(&["a"], &[("a", b"a foreign")], mode, |_| {
                OverwriteScope::Foreign
            });
            assert_eq!(
                (summary.converted, summary.skipped),
                (1, 0),
                "{mode:?}: {summary:?}"
            );
            assert!(summary.not_written.is_empty(), "{mode:?}: {summary:?}");
            assert!(std::fs::read(out.join("a.dds")).unwrap() != b"a foreign");
        }
    }

    /// FS-C82: an approval names the file the list showed; when it is deleted before the run, that output is refused,
    /// not created, and an output without an approval is still created.
    #[test]
    fn an_approved_output_deleted_before_the_run_is_not_created() {
        let (_dir, summary, _, out) = export_over(&["a", "b"], &[], OnExisting::IfChanged, |out| {
            approved(&[(&out.join("a.dds"), b"a foreign")])
        });
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        let nw = &summary.not_written[0];
        assert_eq!(nw.path.file_name(), Some("a.dds".as_ref()), "{nw:?}");
        assert_eq!(nw.reason, NotWrittenReason::ChangedSinceApproved);
        assert!(!out.join("a.dds").exists());
        assert!(out.join("b.dds").is_file());
    }

    /// Note LY: an approval writes its own file only, and a key that names no output of the run (here with `b.dds`'s
    /// hash) is ignored; `b.dds` is kept as unrecorded.
    #[test]
    fn an_approval_writes_only_the_listed_file() {
        let (_dir, summary, _, out) = export_over(
            &["a", "b"],
            &[("a", b"a foreign"), ("b", b"b foreign")],
            OnExisting::IfChanged,
            |out| {
                approved(&[
                    (&out.join("a.dds"), b"a foreign"),
                    (&out.join("elsewhere.dds"), b"b foreign"),
                ])
            },
        );
        assert_eq!((summary.converted, summary.skipped), (1, 1), "{summary:?}");
        assert!(std::fs::read(out.join("a.dds")).unwrap() != b"a foreign");
        assert_eq!(std::fs::read(out.join("b.dds")).unwrap(), b"b foreign");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        let nw = &summary.not_written[0];
        assert_eq!(
            (&nw.path, &nw.reason),
            (&out.join("b.dds"), &NotWrittenReason::Unrecorded)
        );
    }

    /// Note LY: an approval binds the hash the user saw; a file that changed since is kept and says so.
    #[test]
    fn a_stale_approval_is_not_written() {
        let (_dir, summary, _, out) =
            export_over(&["a"], &[("a", b"edited")], OnExisting::IfChanged, |out| {
                approved(&[(&out.join("a.dds"), b"seen")])
            });
        assert_eq!(std::fs::read(out.join("a.dds")).unwrap(), b"edited");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        let nw = &summary.not_written[0];
        assert_eq!(nw.reason, NotWrittenReason::ChangedSinceApproved);
        assert_eq!(nw.disk_sha256, Some(crate::publish::sha256_hex(b"edited")));
        assert_eq!((summary.converted, summary.skipped), (0, 1));
    }

    /// FS-C18: an approval binds the exact path. Two folders whose names fold to one `path_key` (`A` and `a` in a
    /// case-sensitive folder) hold the same foreign `a.dds`; approving the first leaves the second's file alone.
    #[test]
    fn an_approval_binds_the_exact_path_not_its_folded_key() {
        let (dir, engine, mut req) = preview_fixture();
        let cs = dir.path().join("cs");
        std::fs::create_dir(&cs).unwrap();
        #[cfg(windows)]
        let _ = std::process::Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&cs)
            .arg("enable")
            .output();
        let (first, second) = (cs.join("A"), cs.join("a"));
        std::fs::create_dir(&first).unwrap();
        // fsutil can refuse with exit code zero; a second folder made proves the two names are two folders.
        if let Err(e) = std::fs::create_dir(&second) {
            eprintln!("skipped: case-sensitive folders unavailable ({e})");
            return;
        }
        for folder in [&first, &second] {
            std::fs::write(folder.join("a.dds"), b"same foreign bytes").unwrap();
        }
        let (approved_path, run_path) = (first.join("a.dds"), second.join("a.dds"));
        assert_eq!(
            crate::publish::path_key(&approved_path),
            crate::publish::path_key(&run_path),
            "the fixture needs one folded key"
        );
        assert!(
            approved_path != run_path,
            "and two names (a filesystem that folds them is no fixture)"
        );
        req.output_root = second;
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        req.overwrite = approved(&[(&approved_path, b"same foreign bytes")]);
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "exact path");
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        let summary = engine.run(plan, &rep, &cancel).unwrap();
        assert_eq!(std::fs::read(&run_path).unwrap(), b"same foreign bytes");
        assert_eq!((summary.converted, summary.skipped), (0, 1), "{summary:?}");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        assert_eq!(summary.not_written[0].path, run_path);
        assert_eq!(summary.not_written[0].reason, NotWrittenReason::Unrecorded);
    }

    /// Review Minor: one batch keeps `a.dds` at classification (unrecorded)
    /// and `b.dds` at publication (a stale approval), and `batch_done` lists both once, in path order, each with its
    /// own reason.
    #[test]
    fn batch_done_lists_each_refusal_once_with_its_reason() {
        let (_dir, summary, events, out) = export_over(
            &["a", "b"],
            &[("a", b"a foreign"), ("b", b"edited")],
            OnExisting::IfChanged,
            |out| approved(&[(&out.join("b.dds"), b"seen")]),
        );
        assert_eq!(summary.not_written.len(), 2, "{summary:?}");
        let done = events
            .into_iter()
            .find(|e| matches!(e.kind, EventKind::BatchDone { .. }))
            .expect("batch_done");
        let value = serde_json::to_value(&done).unwrap();
        let listed = value
            .as_object()
            .and_then(|o| {
                o.values()
                    .find_map(|v| v.get("not_written"))
                    .or(o.get("not_written"))
            })
            .expect("not_written")
            .clone();
        let want = serde_json::json!([
            {"path": slash(&out.join("a.dds")), "reason": NotWrittenReason::Unrecorded.to_string()},
            {"path": slash(&out.join("b.dds")), "reason": NotWrittenReason::ChangedSinceApproved.to_string()},
        ]);
        assert_eq!(listed, want);
        assert_ne!(want[0]["reason"], want[1]["reason"]);
    }

    /// Review C1 setup: `a.dds` exported, then edited with its size and mtime kept, and its source changed. The
    /// rerun finds it stale without reading it, so only publication sees the edit. A third export runs under
    /// `scope(a.dds, the hash the rerun listed)`. Gives the rerun's and the third export's summaries, `a.dds` and the
    /// edited bytes.
    fn rerun_a_same_stamp_edit(
        scope: impl FnOnce(&Path, &str) -> OverwriteScope,
    ) -> (
        tempfile::TempDir,
        BatchSummary,
        BatchSummary,
        PathBuf,
        Vec<u8>,
    ) {
        let (dir, engine, mut req) = preview_fixture();
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "same stamp");
        let run = |req: &BatchRequest| {
            let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
            engine.run(plan, &rep, &cancel).unwrap()
        };
        assert_eq!(run(&req).converted, 1);
        let a = req.output_root.join("a.dds");
        let mut edited = std::fs::read(&a).unwrap();
        let mtime = std::fs::metadata(&a).unwrap().modified().unwrap();
        let last = edited.len() - 1;
        edited[last] ^= 0xff;
        std::fs::write(&a, &edited).unwrap();
        let f = std::fs::File::options().write(true).open(&a).unwrap();
        f.set_modified(mtime).unwrap();
        drop(f);
        change_source(&a);
        let listed = run(&req);
        let disk = listed
            .not_written
            .first()
            .and_then(|nw| nw.disk_sha256.clone())
            .unwrap_or_default();
        req.overwrite = scope(&a, &disk);
        let rerun = run(&req);
        (dir, listed, rerun, a, edited)
    }

    /// The rerun of [`rerun_a_same_stamp_edit`] lists `a.dds` as changed, with the edited bytes' hash.
    fn assert_listed_changed(listed: &BatchSummary, edited: &[u8]) {
        assert_eq!(listed.not_written.len(), 1, "{listed:?}");
        let nw = &listed.not_written[0];
        assert_eq!(nw.reason, NotWrittenReason::Changed);
        assert_eq!(nw.disk_sha256, Some(crate::publish::sha256_hex(edited)));
    }

    /// Review C1: an approval reaches a job whose verdict was `WillWrite` (a stale record, its edit found only at
    /// publication), not only the `ChangedExisting` and `UnknownExisting` ones.
    #[test]
    fn an_approval_reaches_a_job_the_verdict_called_stale() {
        let (_dir, listed, rerun, a, edited) = rerun_a_same_stamp_edit(|a, disk| {
            OverwriteScope::Approved(
                [(
                    crate::publish::path_key(a),
                    (a.to_path_buf(), disk.to_owned()),
                )]
                .into(),
            )
        });
        assert_listed_changed(&listed, &edited);
        assert_eq!((rerun.converted, rerun.skipped), (1, 0), "{rerun:?}");
        assert!(rerun.not_written.is_empty(), "{rerun:?}");
        assert!(std::fs::read(&a).unwrap() != edited, "written");
    }

    /// Review r2 I5: `Foreign` covers an output whose mismatch only publication found, so the rerun the list
    /// advertises writes it rather than listing it forever.
    #[test]
    fn foreign_scope_covers_a_mismatch_found_at_publication() {
        let (_dir, listed, rerun, a, edited) =
            rerun_a_same_stamp_edit(|_, _| OverwriteScope::Foreign);
        assert_listed_changed(&listed, &edited);
        assert_eq!((rerun.converted, rerun.skipped), (1, 0), "{rerun:?}");
        assert!(rerun.not_written.is_empty(), "{rerun:?}");
        assert!(std::fs::read(&a).unwrap() != edited, "written");
    }

    /// Note LY: `overwrite` and `skip` ignore the scope: a stale approval does not stop `overwrite` writing, and
    /// `Foreign` does not make `skip` write.
    #[test]
    fn overwrite_and_skip_ignore_the_overwrite_scope() {
        let (_dir, summary, _, out) =
            export_over(&["a"], &[("a", b"edited")], OnExisting::Overwrite, |out| {
                approved(&[(&out.join("a.dds"), b"seen")])
            });
        assert_eq!((summary.converted, summary.skipped), (1, 0), "{summary:?}");
        assert!(std::fs::read(out.join("a.dds")).unwrap() != b"edited");
        let (_dir, summary, _, out) =
            export_over(&["a"], &[("a", b"foreign")], OnExisting::Skip, |_| {
                OverwriteScope::Foreign
            });
        assert_eq!(
            (summary.converted, summary.skipped_intentional),
            (0, 1),
            "{summary:?}"
        );
        assert!(summary.not_written.is_empty(), "{summary:?}");
        assert_eq!(std::fs::read(out.join("a.dds")).unwrap(), b"foreign");
    }

    /// Note LY: `batch_done` lists each file not written with its path, as `file_done` gives an output, and its
    /// reason; a run that kept nothing has no `not_written` key.
    #[test]
    fn batch_done_lists_what_was_not_written() {
        let done = |events: Vec<crate::events::EngineEvent>| {
            let e = events
                .into_iter()
                .find(|e| matches!(e.kind, EventKind::BatchDone { .. }))
                .expect("batch_done");
            serde_json::to_string(&e).unwrap()
        };
        let (_dir, _, events, out) =
            export_over(&["a"], &[("a", b"foreign")], OnExisting::IfChanged, |_| {
                OverwriteScope::None
            });
        let path = serde_json::to_string(&slash(&out.join("a.dds"))).unwrap();
        let want = format!(
            r#""not_written":[{{"path":{path},"reason":"exists, and Tessalith has no record of writing it"}}]"#
        );
        let line = done(events);
        assert!(line.contains(&want), "{line}");
        let (_dir, _, events, _) =
            export_over(&["a"], &[], OnExisting::IfChanged, |_| OverwriteScope::None);
        let line = done(events);
        assert!(!line.contains("not_written"), "{line}");
    }

    /// Note RD: the skip event of a kept output carries the summary's own refusal, hash included, to a sink in this
    /// process, and its JSON line does not.
    #[test]
    fn a_kept_outputs_event_carries_the_refusal_outside_its_json() {
        let (_dir, summary, events, _) =
            export_over(&["a"], &[("a", b"foreign")], OnExisting::IfChanged, |_| {
                OverwriteScope::None
            });
        let [kept] = &summary.not_written[..] else {
            panic!("{summary:?}");
        };
        assert_eq!(
            kept.disk_sha256,
            Some(crate::publish::sha256_hex(b"foreign"))
        );
        let carried: Vec<_> = events
            .iter()
            .filter_map(|e| match &e.kind {
                EventKind::FileSkipped {
                    not_written: Some(nw),
                    ..
                } => Some((&**nw, serde_json::to_value(e).unwrap())),
                _ => None,
            })
            .collect();
        let [(carried, json)] = &carried[..] else {
            panic!("{carried:?}");
        };
        assert_eq!(*carried, kept);
        assert_eq!(json["skip"], "unknown_existing");
        assert_eq!(json.get("not_written"), None);
    }

    /// Note LY: a recorded output another program holds open with no sharing cannot be read, so it is listed as
    /// unreadable under `OUT-CHANGED-EXISTING`, and the file is skipped, not failed.
    #[cfg(windows)]
    #[test]
    fn a_locked_output_is_listed_unreadable() {
        use std::os::windows::fs::OpenOptionsExt;
        let held = std::sync::Mutex::new(None);
        let (_dir, summary, events, a, first) = {
            let held = &held;
            rerun_a(
                |a| {
                    change_source(a);
                    let f = std::fs::File::options()
                        .read(true)
                        .share_mode(0)
                        .open(a)
                        .unwrap();
                    *held.lock().unwrap() = Some(f);
                },
                |_| {},
            )
        };
        drop(held);
        assert!(std::fs::read(&a).unwrap() == first, "kept");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        assert!(
            matches!(
                summary.not_written[0].reason,
                NotWrittenReason::Unreadable(_)
            ),
            "{summary:?}"
        );
        assert_eq!(
            (summary.converted, summary.skipped, summary.failed),
            (0, 1, 0)
        );
        assert!(events.iter().any(|e| matches!(
            &e.kind,
            EventKind::Warning(w) if w.code == Code::OutChangedExisting
        )));
    }

    /// Task 3 review Important: a recorded output another program locks after its first observation (here on
    /// `file_started`, while it is encoded) cannot be re-checked, and is listed as unreadable, never as changed.
    #[cfg(windows)]
    #[test]
    fn a_lock_taken_during_encoding_is_listed_unreadable() {
        use std::os::windows::fs::OpenOptionsExt;
        let held = Arc::new(Mutex::new(None));
        let h = held.clone();
        let (_dir, summary, _, a, first) = rerun_a(change_source, move |a| {
            let f = std::fs::File::options()
                .read(true)
                .share_mode(0)
                .open(a)
                .unwrap();
            *h.lock().unwrap() = Some(f);
        });
        drop(held.lock().unwrap().take().expect("locked on file_started"));
        assert!(std::fs::read(&a).unwrap() == first, "kept");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        assert!(
            matches!(
                summary.not_written[0].reason,
                NotWrittenReason::Unreadable(_)
            ),
            "{summary:?}"
        );
        assert_eq!(
            (summary.converted, summary.skipped, summary.failed),
            (0, 1, 0)
        );
    }

    /// FS-C3 with an empty manifest: a folder at an unrecorded output is never judged, under `if-changed` and
    /// `reencode` too. The preview says it is written, and the run's write fails, as for a recorded one; nothing is
    /// listed.
    #[test]
    fn an_unrecorded_folder_at_an_output_fails_the_write() {
        use crate::events::VecSink;
        for mode in [OnExisting::IfChanged, OnExisting::Reencode] {
            let (_dir, engine, mut req) = preview_fixture();
            req.on_existing = mode;
            req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
            let a = req.output_root.join("a.dds");
            std::fs::create_dir_all(&a).unwrap();
            let cancel = CancelToken::default();
            let sink = Arc::new(VecSink::default());
            let rep = Reporter::new(sink.clone(), "folder");
            let plan = engine.plan(req, &rep, &cancel).unwrap();
            assert_eq!(
                engine.currency_preview(&plan, &cancel).unwrap(),
                [("a.dds".into(), PreviewVerdict::WillWrite)].into(),
                "{mode:?}"
            );
            sink.take();
            let summary = engine.run(plan, &rep, &cancel).unwrap();
            assert_eq!(
                (summary.converted, summary.skipped, summary.failed),
                (0, 0, 1),
                "{mode:?}: {summary:?}"
            );
            assert!(summary.not_written.is_empty(), "{mode:?}: {summary:?}");
            let stages: Vec<_> = sink
                .take()
                .into_iter()
                .filter_map(|e| match e.kind {
                    EventKind::FileFailed { stage, .. } => Some(stage),
                    _ => None,
                })
                .collect();
            assert_eq!(stages, [Stage::Write], "{mode:?}");
            assert!(a.is_dir());
        }
    }

    /// FS-C14: the first observation of an output classification did not read (same stamp, source changed) is made at
    /// the start of its job on the worker pool, so the run's calling thread hashes nothing.
    #[test]
    fn a_queued_output_is_observed_on_the_worker_pool() {
        let before = crate::publish::hashes_on_this_thread();
        let (_dir, summary, _, _, _) = rerun_a(change_source, |_| {});
        assert_eq!(summary.converted, 1, "{summary:?}");
        assert_eq!(
            crate::publish::hashes_on_this_thread() - before,
            0,
            "hashed on the calling thread"
        );
    }

    /// Spec C4: cleanup after a failure removes only a file this run created, and only while its bytes are the ones
    /// written; a replaced output (a complete one, the old one already gone) and an adopted one are left alone.
    #[test]
    fn cleanup_removes_a_created_file_only() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.dds");
        let ours = crate::publish::sha256_hex(b"ours");
        std::fs::write(&p, b"ours").unwrap();
        let r = cleanup_after_failure(&p, Some((&Written::Created, &ours))).unwrap();
        assert!(!p.exists(), "{r:?}");
        std::fs::write(&p, b"foreign").unwrap();
        cleanup_after_failure(&p, Some((&Written::Created, &ours))).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"foreign");
        std::fs::write(&p, b"ours").unwrap();
        for kind in [Written::Replaced, Written::Adopted] {
            cleanup_after_failure(&p, Some((&kind, &ours))).unwrap();
            assert_eq!(std::fs::read(&p).unwrap(), b"ours", "{kind:?}");
        }
    }

    /// Review r2 C2: a created output that is no longer the bytes written, whose name is taken again while cleanup
    /// holds it aside, is kept under a new name, which cleanup returns for the failure message.
    #[test]
    fn cleanup_names_a_kept_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.dds");
        std::fs::write(&p, b"replaced").unwrap();
        let again = p.clone();
        let _hook = crate::publish::on_after_aside(&p, move || {
            std::fs::write(&again, b"retaken").unwrap();
        });
        let ours = crate::publish::sha256_hex(b"ours");
        let r = cleanup_after_failure(&p, Some((&Written::Created, &ours))).unwrap();
        let kept = r.as_ref().and_then(Removed::retained).expect("a kept path");
        assert!(matches!(r, Some(Removed::KeptAs(_))), "{r:?}");
        assert_eq!(std::fs::read(kept).unwrap(), b"replaced");
        assert_eq!(std::fs::read(&p).unwrap(), b"retaken");
    }

    /// Review r2 C2, r3 I1: the failure message names what cleanup kept, and where; a removed or absent file adds
    /// nothing.
    #[test]
    fn the_failure_names_what_cleanup_kept() {
        let at = |p: &str| PathBuf::from(p);
        let created = Some(Written::Created);
        let cases = [
            (
                Some(Written::Replaced),
                Ok(None),
                "; the new file is kept without a record",
            ),
            (
                created,
                Ok(Some(Removed::KeptAs(at("o/a.dds.kept-1")))),
                "; a different file was found there and kept as o/a.dds.kept-1",
            ),
            (
                created,
                Ok(Some(Removed::Unreadable {
                    kept_at: at("o/.sdc-del-0.tmp"),
                    error: "denied".into(),
                })),
                "; it could not be read and was kept at o/.sdc-del-0.tmp",
            ),
            (
                created,
                Err(std::io::Error::other("o/a.dds: busy")),
                "; it could not be removed (o/a.dds: busy)",
            ),
            (created, Ok(Some(Removed::Removed)), ""),
            (created, Ok(Some(Removed::Different)), ""),
            (None, Ok(None), ""),
        ];
        for (kind, cleanup, want) in cases {
            assert_eq!(kept_note(kind, cleanup), want, "{kind:?}");
        }
    }

    /// Review r3 I1: the run learns a write's kind before the manifest append, so an append that panics still cleans
    /// up by kind: the created `a.dds` is removed, the replaced `b.dds` keeps its new bytes and says so.
    #[test]
    fn a_panicking_append_still_cleans_up_a_created_output() {
        use crate::events::VecSink;
        let (_dir, engine, req) = preview_fixture();
        let cancel = CancelToken::default();
        let quiet = Reporter::new(Arc::new(VecSink::default()), "first");
        let plan = engine.plan(req.clone(), &quiet, &cancel).unwrap();
        assert_eq!(engine.run(plan, &quiet, &cancel).unwrap().converted, 3);
        let (a, b) = (req.output_root.join("a.dds"), req.output_root.join("b.dds"));
        let old_b = std::fs::read(&b).unwrap();
        std::fs::remove_file(&a).unwrap();
        image::RgbImage::from_pixel(32, 32, image::Rgb([12, 55, 92]))
            .save(req.inputs[0].join("b.png"))
            .unwrap();
        struct Unlist(Vec<PathBuf>);
        impl Drop for Unlist {
            fn drop(&mut self) {
                crate::pipeline::PANIC_ON_APPEND
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .retain(|p| !self.0.contains(p));
            }
        }
        let _unlist = Unlist(vec![a.clone(), b.clone()]);
        crate::pipeline::PANIC_ON_APPEND
            .lock()
            .unwrap()
            .extend([a.clone(), b.clone()]);
        let sink = Arc::new(VecSink::default());
        let rep = Reporter::new(sink.clone(), "second");
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        let summary = engine.run(plan, &rep, &cancel).unwrap();
        assert_eq!((summary.converted, summary.failed), (0, 2), "{summary:?}");
        assert!(!a.exists(), "the created output is removed");
        let new_b = std::fs::read(&b).expect("the replaced output is kept");
        assert_ne!(new_b, old_b);
        let failed: BTreeMap<_, _> = sink
            .take()
            .into_iter()
            .filter_map(|e| match e.kind {
                EventKind::FileFailed { error, .. } => Some((e.job.unwrap(), error)),
                _ => None,
            })
            .collect();
        assert!(
            failed["b.dds"].ends_with("; the new file is kept without a record"),
            "{failed:?}"
        );
        assert!(!failed["a.dds"].contains("kept"), "{failed:?}");
    }

    /// Note RE: a copy that fails after its publication is cleaned up as an encode is, and the old file stays.
    #[test]
    fn a_copy_whose_append_fails_removes_only_the_new_file() {
        use crate::events::VecSink;
        let (_dir, engine, mut req) = preview_fixture();
        req.accept = AcceptSuggestions::High;
        let cancel = CancelToken::default();
        let sink = Arc::new(VecSink::default());
        let rep = Reporter::new(sink.clone(), "run");
        let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
        assert_eq!(engine.run(plan, &rep, &cancel).unwrap().converted, 3);
        let input = |name: &str| req.inputs[0].join(name);
        std::fs::rename(input("a.png"), input("head.png")).unwrap();
        let (a, head) = (
            req.output_root.join("a.dds"),
            req.output_root.join("head.dds"),
        );
        let old = std::fs::read(&a).unwrap();
        let fails = &crate::pipeline::PANIC_ON_APPEND;
        fails.lock().unwrap().push(head.clone());
        sink.take();
        let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
        let failed = engine.run(plan, &rep, &cancel).unwrap();
        fails.lock().unwrap().retain(|p| *p != head);
        assert_eq!((failed.converted, failed.failed), (0, 1), "{failed:?}");
        let compressed = |e: &crate::events::EngineEvent| {
            matches!(
                e.kind,
                EventKind::Progress {
                    stage: Stage::Compress,
                    ..
                }
            )
        };
        assert!(!sink.take().iter().any(compressed), "it was a copy");
        assert!(!head.exists());
        assert!(std::fs::read(&a).unwrap() == old);
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        let again = engine.run(plan, &rep, &cancel).unwrap();
        assert_eq!((again.converted, again.copied), (1, 1), "{again:?}");
    }
}
