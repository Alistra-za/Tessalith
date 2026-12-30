//! Ownership, output claims and currency preview tests.

mod tests {
    use super::super::super::plan::BatchSummary;
    use super::super::super::test_support::{approved, preview_fixture, OnEvent};
    use super::super::*;
    use crate::codes::Code;
    use crate::ev_scope::EvScope;
    use crate::events::{EventKind, Reporter, SkipKind};
    use crate::manifest::output_record;
    use std::sync::Arc;

    /// Note PB1: a job the alpha check blocks writes nothing, so it gives up an output path it shares and the next job in
    /// plan order writes there. `a_fuzz.png` writes `a_f.dds` by its name; `z.png` is sent to the same path.
    #[test]
    fn a_job_that_becomes_blocked_gives_up_its_output_path() {
        let dir = tempfile::tempdir().unwrap();
        let t = dir.path().join("textures");
        for (name, blue) in [("a/a_fuzz.png", 90), ("b/z.png", 200)] {
            let p = t.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            image::RgbImage::from_fn(64, 64, |x, y| {
                image::Rgb([(x * 4) as u8, (y * 4) as u8, blue])
            })
            .save(p)
            .unwrap();
        }
        let engine = Engine::new().unwrap();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "t");
        // The exact files written, and the source the record of `a_f.dds` names.
        let written = |swizzle: &str| {
            let out = dir.path().join(format!("out-{swizzle}"));
            let mut r = BatchRequest::new(vec![t.clone()], out.clone(), Target::Cs);
            r.recursive = true;
            r.overrides = [
                "file:**/a_fuzz.png.subtype=pbr_fuzz",
                "file:**/a_fuzz.png.format=bc1",
                "file:**/a_fuzz.png.alpha.policy=data",
                &format!("file:**/a_fuzz.png.channels.swizzle={swizzle}"),
                "file:**/z.png.subtype=diffuse",
            ]
            .map(|s| crate::overrides::parse_set(s).unwrap())
            .to_vec();
            r.output_paths.insert(
                crate::sets::OutputKey::File("b/z.png".into()),
                "textures/a/a_f.dds".into(),
            );
            let cancel = Default::default();
            let root = {
                let p = engine.plan(r, &rep, &cancel).unwrap();
                let root = p.request.output_root.clone();
                assert_eq!(engine.run(p, &rep, &cancel).unwrap().converted, 1);
                root
            };
            let dds: Vec<PathBuf> = ["a/a_f.dds", "a/a_fuzz.dds", "b/z.dds"]
                .map(|f| out.join("textures").join(f))
                .into_iter()
                .filter(|p| p.exists())
                .collect();
            assert_eq!(dds, [out.join("textures/a/a_f.dds")]);
            let records = Manifest::at(&root).read().unwrap();
            assert_eq!(records.len(), 1);
            records.into_values().next().unwrap().source_sha256
        };
        let sha = |name: &str| crate::manifest::sha256_file(&t.join(name)).unwrap();
        assert_eq!(written("rgb1"), sha("a/a_fuzz.png"));
        assert_eq!(written("rgbr"), sha("b/z.png"));
    }

    #[test]
    fn a_lowercased_legacy_manifest_record_still_vouches_for_its_output() {
        use crate::events::VecSink;

        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in");
        let out = dir.path().join("out");
        let source = input.join("textures/Actors/x.png");
        let output = out.join("textures/Actors/x.dds");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        let save_source = |blue| {
            image::RgbImage::from_fn(32, 32, |x, y| {
                image::Rgb([(x * 7) as u8, (y * 5) as u8, blue])
            })
            .save(&source)
            .unwrap();
        };
        let engine = Engine::new().unwrap();
        let rep = Reporter::new(Arc::new(VecSink::default()), "legacy manifest");
        let cancel = Default::default();
        let mut req = BatchRequest::new(vec![input], out.clone(), Target::Cs);
        req.recursive = true;
        req.on_existing = OnExisting::IfChanged;
        req.overrides
            .push(crate::overrides::parse_set("file:**/x.png.subtype=diffuse").unwrap());
        let run = || {
            let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
            engine.run(plan, &rep, &cancel).unwrap()
        };

        save_source(50);
        let first = run();
        assert_eq!(first.converted, 1, "{first:?}");
        let manifest = Manifest::at(&out);
        let line = std::fs::read(manifest.path()).unwrap();
        let mut record: serde_json::Value = serde_json::from_slice(&line).unwrap();
        assert_eq!(record["output"], "textures/Actors/x.dds");
        assert_eq!(record["spelling"], "exact");
        let old_hash = sha256_file(&output).unwrap();
        assert_eq!(record["output_sha256"], old_hash);
        // Model a legacy writer's full-lowercase output key with all other record fields intact.
        record["output"] = serde_json::json!("textures/actors/x.dds");
        record.as_object_mut().unwrap().remove("spelling");
        std::fs::write(manifest.path(), format!("{record}\n")).unwrap();

        let unchanged = run();
        assert_eq!(sha256_file(&output).unwrap(), old_hash);
        save_source(210);
        let changed = run();
        assert_eq!(
            (unchanged.up_to_date, changed.converted),
            (1, 1),
            "unchanged source: {unchanged:?}; changed source: {changed:?}"
        );
        assert!(unchanged.not_written.is_empty(), "{unchanged:?}");
        assert!(changed.not_written.is_empty(), "{changed:?}");
        let new_hash = sha256_file(&output).unwrap();
        assert_ne!(new_hash, old_hash);
        let records = manifest.load().unwrap();
        assert_eq!(records.len(), 1, "keys: {:?}", records.keys());
        let updated = &records["textures/Actors/x.dds"];
        assert_eq!(updated.raw["spelling"], "exact");
        assert_eq!(updated.output_sha256.as_deref(), Some(new_hash.as_str()));
    }

    #[test]
    fn a_fold_only_manifest_match_cannot_grant_an_overwrite() {
        assert_unrelated_manifest_path_cannot_grant_an_overwrite("\u{130}", "i\u{307}");
    }

    #[test]
    fn a_kelvin_sign_manifest_record_cannot_grant_an_overwrite_at_k() {
        assert_unrelated_manifest_path_cannot_grant_an_overwrite("\u{212a}", "k");
        assert_unrelated_manifest_path_cannot_grant_an_overwrite("k", "\u{212a}");
    }

    #[test]
    fn a_sigma_manifest_record_cannot_grant_an_overwrite_at_final_sigma() {
        assert_unrelated_manifest_path_cannot_grant_an_overwrite("\u{3c3}", "\u{3c2}");
    }

    fn assert_unrelated_manifest_path_cannot_grant_an_overwrite(first_dir: &str, second_dir: &str) {
        use crate::events::VecSink;

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        let input_for = |root: &str, folder: &str, blue: u8| {
            let root = dir.path().join(root);
            let subdir = root.join(folder);
            std::fs::create_dir_all(&subdir).unwrap();
            image::RgbImage::from_fn(32, 32, |x, y| {
                image::Rgb([(x * 7) as u8, (y * 5) as u8, blue])
            })
            .save(subdir.join("wall.png"))
            .unwrap();
            root
        };
        let first_input = input_for("first", first_dir, 50);
        let second_input = input_for("second", second_dir, 210);
        let first = out.join(first_dir).join("wall.dds");
        let second = out.join(second_dir).join("wall.dds");
        let engine = Engine::new().unwrap();
        let rep = Reporter::new(Arc::new(VecSink::default()), "fold twins");
        let cancel = Default::default();
        let run = |input: PathBuf, overwrite| {
            let mut req = BatchRequest::new(vec![input], out.clone(), Target::Cs);
            req.recursive = true;
            req.on_existing = OnExisting::IfChanged;
            req.overwrite = overwrite;
            req.overrides
                .push(crate::overrides::parse_set("file:**/wall.png.subtype=diffuse").unwrap());
            let plan = engine.plan(req, &rep, &cancel).unwrap();
            engine.run(plan, &rep, &cancel).unwrap()
        };

        let first_run = run(first_input, OverwriteScope::default());
        assert_eq!(first_run.converted, 1, "{first_run:?}");
        let bytes = std::fs::read(&first).unwrap();
        std::fs::create_dir(second.parent().unwrap()).unwrap();
        std::fs::write(&second, &bytes).unwrap();
        let summary = run(second_input.clone(), OverwriteScope::default());
        assert!(
            std::fs::read(&second).unwrap() == bytes,
            "fold-only record granted an overwrite: {summary:?}"
        );
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        assert_eq!(summary.not_written[0].path, second);
        assert_eq!(summary.not_written[0].reason, NotWrittenReason::Unrecorded);

        let approved = run(second_input, approved(&[(&second, &bytes)]));
        assert_eq!(approved.converted, 1, "{approved:?}");
        assert_ne!(
            std::fs::read(&second).unwrap(),
            bytes,
            "the new encode differs"
        );
        assert_eq!(std::fs::read(&first).unwrap(), bytes);
    }

    /// Note LY: a recorded output that is not ours is kept under `if-changed` and re-encode, while `skip` keeps and
    /// `overwrite` writes whatever exists. An output that is ours (stamp moved, same bytes) is written as stale.
    #[test]
    fn the_verdict_maps_ownership_under_every_mode() {
        use OnExisting::*;
        let not_ours = Ownership::NotOurs {
            observed: Observation::Present {
                sha256: "ab".into(),
            },
            reason: NotWrittenReason::Changed,
        };
        let ours = Ownership::Ours {
            observed: Observation::Present {
                sha256: "ab".into(),
            },
        };
        let stale = Some(Currency::Stale);
        for (mode, want) in [
            (IfChanged, PreviewVerdict::ChangedExisting),
            (Reencode, PreviewVerdict::ChangedExisting),
            (Skip, PreviewVerdict::OnExistingSkip),
            (Overwrite, PreviewVerdict::WillWrite),
        ] {
            assert_eq!(
                ready_verdict(mode, true, stale, Some(&not_ours)),
                want,
                "{mode:?}"
            );
        }
        for mode in [IfChanged, Reencode, Overwrite] {
            assert_eq!(
                ready_verdict(mode, true, stale, Some(&ours)),
                PreviewVerdict::WillWrite,
                "{mode:?} ours"
            );
        }
        // Gone by the verdict: nothing to keep.
        assert_eq!(
            ready_verdict(IfChanged, false, stale, Some(&not_ours)),
            PreviewVerdict::WillWrite
        );
    }

    /// Note LY: the scope turns a kept file that is not ours into a write only when it covers the output and the file
    /// was seen present and readable (FS-C10); every other verdict passes through, and an empty scope changes nothing.
    #[test]
    fn the_scope_writes_only_a_readable_file_that_is_not_ours() {
        use PreviewVerdict::*;
        let not_ours = |observed| Ownership::NotOurs {
            observed,
            reason: NotWrittenReason::Changed,
        };
        let seen = not_ours(Observation::Present {
            sha256: "ab".into(),
        });
        let locked = not_ours(Observation::Unreadable("denied".into()));
        let foreign = Scoped {
            foreign: true,
            approved: None,
        };
        let approval = Scoped {
            foreign: false,
            approved: Some("ab"),
        };
        let kept = Kept {
            older_encode: true,
            lower_target: false,
        };
        let present = Presence::Present;
        for scope in [foreign, approval] {
            let cases = [
                (ChangedExisting, present, Some(&seen), WillWrite),
                (UnknownExisting, present, None, WillWrite),
                (ChangedExisting, present, Some(&locked), ChangedExisting),
                (UnknownExisting, Presence::Unknown, None, UnknownExisting),
                (Current, present, None, Current),
                (kept, present, None, kept),
                (OnExistingSkip, present, None, OnExistingSkip),
                (WillWrite, present, None, WillWrite),
            ];
            for (verdict, presence, ownership, want) in cases {
                assert_eq!(
                    scope_verdict(verdict, scope, presence, ownership),
                    want,
                    "{scope:?} {verdict:?} {presence:?} {ownership:?}"
                );
            }
        }
        for verdict in [ChangedExisting, UnknownExisting] {
            assert_eq!(
                scope_verdict(verdict, Scoped::default(), present, Some(&seen)),
                verdict,
                "an empty scope"
            );
        }
    }

    /// Note LY: the preview predicts the run under a scope: `Foreign` writes every foreign output, an approval only its
    /// own, and `skip` ignores the scope.
    #[test]
    fn the_preview_follows_the_overwrite_scope() {
        use PreviewVerdict::*;
        let (_dir, engine, mut req) = preview_fixture();
        req.write_only = Some(
            ["a", "b"]
                .map(|s| crate::sets::set_key(&req.output_root, s))
                .into(),
        );
        std::fs::create_dir_all(&req.output_root).unwrap();
        let a = req.output_root.join("a.dds");
        std::fs::write(&a, b"a foreign").unwrap();
        std::fs::write(req.output_root.join("b.dds"), b"b foreign").unwrap();
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "preview");
        let mut plan = engine.plan(req, &rep, &cancel).unwrap();
        let mut preview = |mode, scope| {
            plan.request.on_existing = mode;
            plan.request.overwrite = scope;
            let got = engine.currency_preview(&plan, &cancel).unwrap();
            (got["a.dds"], got["b.dds"])
        };
        use OnExisting::{IfChanged, Skip};
        assert_eq!(
            preview(IfChanged, OverwriteScope::None),
            (UnknownExisting, UnknownExisting)
        );
        assert_eq!(
            preview(IfChanged, OverwriteScope::Foreign),
            (WillWrite, WillWrite)
        );
        assert_eq!(
            preview(IfChanged, approved(&[(&a, b"a foreign")])),
            (WillWriteIfUnchanged, UnknownExisting)
        );
        assert_eq!(
            preview(Skip, OverwriteScope::Foreign),
            (OnExistingSkip, OnExistingSkip)
        );
    }

    #[test]
    fn currency_preview_agrees_with_the_run() {
        use PreviewVerdict::{Current, WillWrite};
        let (_dir, engine, req) = preview_fixture();
        let cancel = CancelToken::default();
        let sink = Arc::new(crate::events::VecSink::default());
        let rep = Reporter::new(sink.clone(), "preview");
        let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
        let expected = |b| {
            BTreeMap::from([
                ("a.dds".into(), Current),
                ("b.dds".into(), b),
                ("c.dds".into(), Current),
            ])
        };
        let first = engine.currency_preview(&plan, &cancel).unwrap();
        assert_eq!(
            first,
            ["a.dds", "b.dds", "c.dds"]
                .map(|k| (k.to_owned(), WillWrite))
                .into()
        );
        assert!(!req.output_root.exists());
        assert_eq!(engine.run(plan, &rep, &cancel).unwrap().converted, 3);

        image::RgbImage::from_pixel(32, 32, image::Rgb([12, 55, 92]))
            .save(req.inputs[0].join("b.png"))
            .unwrap();
        let manifest = Manifest::at(&req.output_root);
        let mut plan = engine.plan(req, &rep, &cancel).unwrap();
        // Duplicate a stale record past both compaction thresholds, retaining the three live records.
        let mut line = br#"{"schema":1,"output":"stale.dds"}"#.to_vec();
        line.resize(65535, b' ');
        line.push(b'\n');
        let n = crate::manifest::COMPACT_MIN_BYTES as usize / line.len() + 1;
        let mut before = line.repeat(n);
        before.extend(std::fs::read(manifest.path()).unwrap());
        std::fs::write(manifest.path(), &before).unwrap();
        let verdicts = engine.currency_preview(&plan, &cancel).unwrap();
        assert_eq!(verdicts, expected(WillWrite));
        plan.request.on_existing = OnExisting::Reencode;
        assert_eq!(engine.currency_preview(&plan, &cancel).unwrap(), first);
        plan.request.on_existing = OnExisting::IfChanged;
        assert!(
            std::fs::read(manifest.path()).unwrap() == before,
            "currency preview rewrote the manifest"
        );
        sink.take();
        let summary = engine.run(plan, &rep, &cancel).unwrap();
        assert_eq!((summary.converted, summary.up_to_date), (1, 2));
        let mut terminal = BTreeMap::new();
        for event in sink.take() {
            let verdict = match event.kind {
                EventKind::FileDone { .. } => WillWrite,
                EventKind::FileSkipped {
                    kind: SkipKind::UpToDate,
                    ..
                } => Current,
                EventKind::FileSkipped { .. } | EventKind::FileFailed { .. } => panic!("{event:?}"),
                _ => continue,
            };
            assert!(terminal.insert(event.job.unwrap(), verdict).is_none());
        }
        assert_eq!(terminal, verdicts);
    }

    /// `a.dds` with the bytes `edited` on disk (recorded as written by a first export when `recorded`, else just
    /// there), approved as `approve`: the preview's verdict for it, then the run's summary on the same unchanged disk.
    fn preview_then_run(
        recorded: bool,
        approve: &[u8],
    ) -> (PreviewVerdict, BatchSummary, PathBuf, tempfile::TempDir) {
        let (dir, engine, mut req) = preview_fixture();
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "approval");
        let a = req.output_root.join("a.dds");
        if recorded {
            let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
            assert_eq!(engine.run(plan, &rep, &cancel).unwrap().converted, 1);
        } else {
            std::fs::create_dir_all(&req.output_root).unwrap();
        }
        std::fs::write(&a, b"edited").unwrap();
        req.overwrite = approved(&[(&a, approve)]);
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        let verdict = engine.currency_preview(&plan, &cancel).unwrap()["a.dds"];
        let summary = engine.run(plan, &rep, &cancel).unwrap();
        (verdict, summary, a, dir)
    }

    /// FS-C19: a recorded output edited since it was approved previews as kept, and the run keeps it for that reason;
    /// the same edit approved as it is previews and runs as a write.
    #[test]
    fn the_preview_shows_a_stale_approval_the_run_refuses() {
        let (verdict, summary, a, _dir) = preview_then_run(true, b"seen");
        assert_eq!(verdict, PreviewVerdict::ChangedSinceApproved);
        assert_eq!(std::fs::read(&a).unwrap(), b"edited");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        assert_eq!(
            summary.not_written[0].reason,
            NotWrittenReason::ChangedSinceApproved
        );
        let (verdict, summary, a, _dir) = preview_then_run(true, b"edited");
        assert_eq!(verdict, PreviewVerdict::WillWrite);
        assert!(std::fs::read(&a).unwrap() != b"edited");
        assert_eq!(summary.converted, 1, "{summary:?}");
    }

    /// FS-C19: an unrecorded output is not read by the preview, so an approved write is marked conditional; the run
    /// then reads it and keeps a stale one.
    #[test]
    fn the_preview_marks_an_unread_approved_write_conditional() {
        let (verdict, summary, a, _dir) = preview_then_run(false, b"seen");
        assert_eq!(verdict, PreviewVerdict::WillWriteIfUnchanged);
        assert_eq!(std::fs::read(&a).unwrap(), b"edited");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        assert_eq!(
            summary.not_written[0].reason,
            NotWrittenReason::ChangedSinceApproved
        );
        let (verdict, summary, _, _dir) = preview_then_run(false, b"edited");
        assert_eq!(verdict, PreviewVerdict::WillWriteIfUnchanged);
        assert_eq!(summary.converted, 1, "{summary:?}");
    }

    fn entry(sha256: Option<&str>, stamp: Option<SourceStamp>) -> ManifestEntry {
        ManifestEntry {
            schema: 2,
            output: "a.dds".into(),
            source_sha256: String::new(),
            sources: vec![],
            profile_sha256: String::new(),
            engine_version: String::new(),
            encode_version: None,
            encoders: None,
            preset: None,
            bc1_model: None,
            rdo: None,
            output_stamp: stamp,
            output_sha256: sha256.map(Into::into),
            copied_from: None,
            raw: Value::Null,
            raw_line: Box::default(),
        }
    }

    /// Spec §3.2 and FS-C10: a recorded output vouches by its hash (by its stamp only without one, P1), `overwrite`
    /// makes a present file ours, an approval is carried (Note LY), and the first observation is classification's when
    /// it made one. An output whose metadata or bytes could not be read gets neither the record nor `any`, even under
    /// `overwrite`; it keeps its approval (FS-C86), which under `no_clobber` can only refuse.
    #[test]
    fn the_claim_follows_the_record_the_mode_and_what_was_seen() {
        let stamp = Some(SourceStamp {
            size: 4,
            mtime_ns: 9,
        });
        let seen = || Observation::Present {
            sha256: "seen".into(),
        };
        let unreachable = || -> Observation { panic!("classification observed it") };
        let hashed = entry(Some("ab"), stamp);
        let ours = Ownership::Ours { observed: seen() };
        let got = claim_spec(
            Some(&hashed),
            Presence::Present,
            Some(ours),
            true,
            None,
            unreachable,
        );
        let want = ClaimSpec {
            recorded_sha256: Some("ab".into()),
            legacy_stamp: None,
            approved_sha256: None,
            any: true,
            no_clobber: false,
            first: Some(seen()),
        };
        assert_eq!(got, want, "a hashed record; overwrite");
        let legacy = entry(None, stamp);
        let got = claim_spec(
            Some(&legacy),
            Presence::Present,
            None,
            false,
            Some("seen"),
            seen,
        );
        assert_eq!(
            (got.recorded_sha256, got.legacy_stamp, got.any, got.first),
            (None, stamp, false, Some(seen())),
            "a stamp-only record, observed when queued"
        );
        assert_eq!(
            got.approved_sha256.as_deref(),
            Some("seen"),
            "an approval is carried beside the record (Note LY)"
        );
        let got = claim_spec(None, Presence::Absent, None, true, None, unreachable);
        assert_eq!(
            (got.any, got.first),
            (false, Some(Observation::Absent)),
            "absent"
        );
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        // FS-C86: the approval stays; under `no_clobber` it can only refuse.
        let unknown = ClaimSpec {
            no_clobber: true,
            approved_sha256: Some("seen".into()),
            first: Some(Observation::Unreadable(denied.to_string())),
            ..ClaimSpec::default()
        };
        let got = claim_spec(
            Some(&hashed),
            Presence::Present,
            Some(unreadable(&denied)),
            true,
            Some("seen"),
            unreachable,
        );
        assert_eq!(
            got, unknown,
            "a recorded output whose metadata failed: no record or `any`, the approval kept"
        );
        let got = claim_spec(None, Presence::Unknown, None, true, None, seen);
        assert_eq!(
            (got.any, got.no_clobber, got.first),
            (false, true, Some(seen())),
            "an unrecorded output whose metadata failed"
        );
    }

    #[test]
    fn currency_preview_protects_an_unrecorded_dds() {
        let (_dir, engine, mut req) = preview_fixture();
        let cancel = CancelToken::default();
        let sink = Arc::new(crate::events::VecSink::default());
        let rep = Reporter::new(sink.clone(), "preview");
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        std::fs::create_dir(&req.output_root).unwrap();
        let path = req.output_root.join("a.dds");
        std::fs::write(&path, b"foreign bytes").unwrap();
        for mode in [OnExisting::IfChanged, OnExisting::Reencode] {
            req.on_existing = mode;
            let mut plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
            for (policy, want) in [
                (mode, PreviewVerdict::UnknownExisting),
                (OnExisting::Skip, PreviewVerdict::OnExistingSkip),
                (OnExisting::Overwrite, PreviewVerdict::WillWrite),
            ] {
                plan.request.on_existing = policy;
                assert_eq!(
                    engine.currency_preview(&plan, &cancel).unwrap(),
                    [("a.dds".into(), want)].into()
                );
            }
            plan.request.on_existing = mode;
            let summary = engine.run(plan, &rep, &cancel).unwrap();
            assert_eq!(
                (
                    summary.converted,
                    summary.skipped,
                    summary.skipped_intentional
                ),
                (0, 1, 0)
            );
            let protected: Vec<_> = sink
                .take()
                .into_iter()
                .filter(|e| {
                    matches!(
                        e.kind,
                        EventKind::FileSkipped {
                            kind: SkipKind::UnknownExisting,
                            ..
                        }
                    )
                })
                .map(|e| e.job.unwrap())
                .collect();
            assert_eq!(protected, ["a.dds"]);
            assert_eq!(std::fs::read(&path).unwrap(), b"foreign bytes");
        }
    }

    /// Note LY (spec C5): Review's preview knows a hand-replaced recorded output is not ours before anything runs, as
    /// the run does.
    #[test]
    fn currency_preview_names_a_replaced_recorded_output() {
        let (_dir, engine, mut req) = preview_fixture();
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "preview");
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
        assert_eq!(engine.run(plan, &rep, &cancel).unwrap().converted, 1);
        std::fs::write(req.output_root.join("a.dds"), b"replaced by hand").unwrap();
        let mut plan = engine.plan(req, &rep, &cancel).unwrap();
        for (policy, want) in [
            (OnExisting::IfChanged, PreviewVerdict::ChangedExisting),
            (OnExisting::Reencode, PreviewVerdict::ChangedExisting),
            (OnExisting::Skip, PreviewVerdict::OnExistingSkip),
            (OnExisting::Overwrite, PreviewVerdict::WillWrite),
        ] {
            plan.request.on_existing = policy;
            assert_eq!(
                engine.currency_preview(&plan, &cancel).unwrap(),
                [("a.dds".into(), want)].into(),
                "{policy:?}"
            );
        }
    }

    /// Runs the preview fixture once, deletes `b.dds`, then runs it again with `appear(b.dds)` called on `a.dds`'s
    /// skip: `a.dds` is current, so that comes after classification and before `b.dds`'s verdict. Gives the first and
    /// second summaries, the second run's warnings with `OUT-CHANGED-EXISTING`, and `b.dds`'s path.
    fn run_with_b_appearing(
        appear: impl Fn(&Path) + Send + Sync + 'static,
    ) -> (
        tempfile::TempDir,
        BatchSummary,
        BatchSummary,
        Vec<String>,
        PathBuf,
    ) {
        run_with_b_changing(|b| std::fs::remove_file(b).unwrap(), appear)
    }

    /// [`run_with_b_appearing`] with `setup(b.dds)` in place of the deletion.
    fn run_with_b_changing(
        setup: impl FnOnce(&Path),
        appear: impl Fn(&Path) + Send + Sync + 'static,
    ) -> (
        tempfile::TempDir,
        BatchSummary,
        BatchSummary,
        Vec<String>,
        PathBuf,
    ) {
        use crate::events::{EventSink, VecSink};
        let (dir, engine, req) = preview_fixture();
        let cancel = CancelToken::default();
        let quiet = Reporter::new(Arc::new(VecSink::default()), "first");
        let plan = engine.plan(req.clone(), &quiet, &cancel).unwrap();
        let first = engine.run(plan, &quiet, &cancel).unwrap();
        assert_eq!(first.converted, 3);
        let b = req.output_root.join("b.dds");
        setup(&b);
        let dest = b.clone();
        let events = Arc::new(VecSink::default());
        let log = events.clone();
        let rep = Reporter::new(
            Arc::new(OnEvent(move |e: &crate::events::EngineEvent| {
                if e.job.as_deref() == Some("a.dds")
                    && matches!(e.kind, EventKind::FileSkipped { .. })
                {
                    appear(&dest);
                }
                log.emit(e);
            })),
            "appears",
        );
        let plan = engine.plan(req, &quiet, &cancel).unwrap();
        let second = engine.run(plan, &rep, &cancel).unwrap();
        let kept = events
            .take()
            .into_iter()
            .filter_map(|e| match e.kind {
                EventKind::Warning(w) if w.code == Code::OutChangedExisting => Some(w.message),
                _ => None,
            })
            .collect();
        (dir, first, second, kept, b)
    }

    /// Note LY (review C1): a recorded output absent at classification but there by its verdict is judged then, so a
    /// foreign file that appeared meanwhile is kept and named once, never written over.
    #[test]
    fn a_recorded_output_that_appears_after_classification_is_judged() {
        let (_dir, first, summary, kept, b) =
            run_with_b_appearing(|b| std::fs::write(b, b"foreign bytes").unwrap());
        assert_eq!(
            (summary.converted, summary.up_to_date, summary.skipped),
            (0, 2, first.skipped + 1)
        );
        assert_eq!(std::fs::read(&b).unwrap(), b"foreign bytes");
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert!(
            kept[0].ends_with("b.dds: appeared during the export; kept"),
            "{kept:?}"
        );
    }

    /// FS-C3: a folder that appears there instead is not judged, as one found at classification is not: the write
    /// fails.
    #[test]
    fn a_folder_that_appears_at_a_recorded_output_is_not_judged() {
        let (_dir, first, summary, kept, b) =
            run_with_b_appearing(|b| std::fs::create_dir(b).unwrap());
        assert_eq!(
            (summary.converted, summary.failed, summary.skipped),
            (0, 1, first.skipped)
        );
        assert!(b.is_dir());
        assert!(kept.is_empty(), "{kept:?}");
    }

    /// Removes the hash from every record in `root`'s manifest, leaving records of the stamp-only (P1) shape.
    fn strip_hashes(root: &Path) {
        let m = Manifest::at(root);
        let lines: String = std::fs::read_to_string(m.path())
            .unwrap()
            .lines()
            .map(|l| {
                let mut v: Value = serde_json::from_str(l).unwrap();
                assert!(v.as_object_mut().unwrap().remove("output_sha256").is_some());
                format!("{v}\n")
            })
            .collect();
        std::fs::write(m.path(), lines).unwrap();
    }

    /// Strips the hashes, then moves `b.dds` aside (a rename keeps its size and mtime) to bring it back at its verdict.
    fn strip_and_move_aside(b: &Path) {
        strip_hashes(b.parent().unwrap());
        std::fs::rename(b, b.with_extension("away")).unwrap();
    }

    /// P1 (Task 2 review r2): a stamp-only output moved away before classification and back before its verdict still
    /// has the size and mtime its record holds, so it is ours as classification would find it: `if-changed` keeps it
    /// as up to date, with no warning.
    #[test]
    fn a_restored_stamp_only_output_is_up_to_date() {
        let (_dir, first, summary, kept, b) = run_with_b_changing(strip_and_move_aside, |b| {
            std::fs::rename(b.with_extension("away"), b).unwrap()
        });
        assert_eq!(
            (summary.converted, summary.up_to_date, summary.skipped),
            (0, 3, first.skipped)
        );
        assert!(kept.is_empty(), "{kept:?}");
        assert!(b.is_file());
    }

    /// The control: brought back with a later mtime, the stamp-only record no longer vouches for it, so it is kept and
    /// named as having appeared.
    #[test]
    fn a_restored_stamp_only_output_with_a_later_mtime_is_kept() {
        let (_dir, first, summary, kept, _b) = run_with_b_changing(strip_and_move_aside, |b| {
            std::fs::rename(b.with_extension("away"), b).unwrap();
            let f = std::fs::File::options().write(true).open(b).unwrap();
            let later =
                f.metadata().unwrap().modified().unwrap() + std::time::Duration::from_secs(10);
            f.set_modified(later).unwrap();
        });
        assert_eq!(
            (summary.converted, summary.up_to_date, summary.skipped),
            (0, 2, first.skipped + 1)
        );
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert!(
            kept[0].ends_with("b.dds: appeared during the export; kept"),
            "{kept:?}"
        );
    }

    /// FS-C3 (Task 2 review r2): a folder seen at the verdict is never judged, whatever classification found there, so
    /// neither an unreadable verdict nor a current one carries over: it is written, and the write fails.
    #[test]
    fn a_folder_at_the_verdict_drops_what_classification_found() {
        let (_dir, engine, req) = preview_fixture();
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "folder");
        let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
        assert_eq!(engine.run(plan, &rep, &cancel).unwrap().converted, 3);
        let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
        let existing = Manifest::at(&req.output_root).read().unwrap();
        let job = plan
            .ready_jobs()
            .find(|j| j.output.ends_with("b.dds"))
            .unwrap();
        std::fs::remove_file(&job.output).unwrap();
        std::fs::create_dir(&job.output).unwrap();
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let encoders = EncoderVersions::current(Bc7Route::Std);
        let bc6h = Bc6hMaxNames::current();
        let got: Vec<_> = [
            (Look::Judged(unreadable(&denied)), Currency::Stale),
            (Look::Unread, Currency::Current),
        ]
        .into_iter()
        .map(|(look, currency)| {
            let record = output_record(&existing, &req.output_root, &job.output);
            let (presence, recorded, ownership) = at_verdict(
                job,
                &plan.request,
                &encoders,
                &bc6h,
                record,
                Some(currency),
                Some(look),
            );
            let verdict = ready_verdict(
                plan.request.on_existing,
                presence != Presence::Absent,
                recorded,
                ownership.as_ref(),
            );
            (presence, recorded, ownership.is_some(), verdict)
        })
        .collect();
        let written = (
            Presence::Present,
            Some(Currency::Stale),
            false,
            PreviewVerdict::WillWrite,
        );
        assert_eq!(got, [written; 2]);
    }

    #[test]
    fn currency_preview_counts_a_doubly_kept_output_once() {
        let (_dir, engine, mut req) = preview_fixture();
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "preview");
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        let mut plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
        for job in &mut plan.jobs {
            job.profile.encoder.effort = Effort::Default;
        }
        assert_eq!(engine.run(plan, &rep, &cancel).unwrap().converted, 1);
        let manifest = Manifest::at(&req.output_root);
        let mut record: Value =
            serde_json::from_slice(&std::fs::read(manifest.path()).unwrap()).unwrap();
        record["encode_version"] = "0.9.0".into();
        std::fs::write(manifest.path(), serde_json::to_vec(&record).unwrap()).unwrap();
        let mut plan = engine.plan(req, &rep, &cancel).unwrap();
        for job in &mut plan.jobs {
            job.profile.encoder.effort = Effort::Fast;
        }
        let kept = PreviewVerdict::Kept {
            older_encode: true,
            lower_target: true,
        };
        assert_eq!(
            engine.currency_preview(&plan, &cancel).unwrap(),
            [("a.dds".into(), kept)].into()
        );
        plan.request.ev = EvScope::All;
        assert_eq!(
            engine.currency_preview(&plan, &cancel).unwrap(),
            [("a.dds".into(), PreviewVerdict::WillWrite)].into()
        );
    }

    #[test]
    fn currency_preview_returns_an_error_when_cancelled() {
        let (_dir, engine, req) = preview_fixture();
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "preview");
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        cancel.cancel();
        assert!(engine.currency_preview(&plan, &cancel).is_err());
    }

    #[test]
    fn currency_preview_returns_an_error_for_an_unreadable_manifest() {
        let (_dir, engine, req) = preview_fixture();
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "preview");
        let manifest = Manifest::at(&req.output_root);
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        std::fs::create_dir_all(manifest.path()).unwrap();
        assert!(engine.currency_preview(&plan, &cancel).is_err());
    }

    /// `f` with the verdict's metadata query of `output` failing on this thread (`READY_STAT_DENIED`).
    fn with_ready_stat_denied<T>(output: &Path, f: impl FnOnce() -> T) -> T {
        READY_STAT_DENIED.with_borrow_mut(|d| d.push(output.to_path_buf()));
        let out = f();
        READY_STAT_DENIED.with_borrow_mut(|d| d.retain(|p| p != output));
        out
    }

    /// FS-C10 through the run: an unrecorded output whose metadata could not be read at its verdict keeps no-clobber
    /// through publication under `overwrite`, so a file there holding the very bytes the encode makes is kept and
    /// listed, never adopted and recorded.
    #[test]
    fn an_unknown_output_holding_equal_bytes_is_kept() {
        let (_dir, engine, mut req) = preview_fixture();
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "unknown");
        let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
        assert_eq!(engine.run(plan, &rep, &cancel).unwrap().converted, 1);
        let manifest = Manifest::at(&req.output_root);
        std::fs::remove_file(manifest.path()).unwrap();
        let a = req.output_root.join("a.dds");
        let bytes = std::fs::read(&a).unwrap();
        req.on_existing = OnExisting::Overwrite;
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        let summary = with_ready_stat_denied(&a, || engine.run(plan, &rep, &cancel).unwrap());
        assert_eq!(
            (summary.converted, summary.skipped, summary.failed),
            (0, 1, 0),
            "{summary:?}"
        );
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        let nw = &summary.not_written[0];
        assert_eq!((&nw.path, &nw.reason), (&a, &NotWrittenReason::Unrecorded));
        assert_eq!(nw.disk_sha256, Some(crate::publish::sha256_hex(&bytes)));
        assert!(manifest.read().unwrap().is_empty(), "no record");
    }

    /// Task 3 review minor: an output gone by the observation that would list it (the verdict's metadata query
    /// failed) is no phantom refusal: it is written no-clobber, from a first observation of absent.
    #[test]
    fn an_output_gone_by_its_observation_is_written() {
        let (_dir, engine, mut req) = preview_fixture();
        req.on_existing = OnExisting::IfChanged;
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        let a = req.output_root.join("a.dds");
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "gone");
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        let summary = with_ready_stat_denied(&a, || engine.run(plan, &rep, &cancel).unwrap());
        assert_eq!(
            (summary.converted, summary.skipped, summary.failed),
            (1, 0, 0),
            "{summary:?}"
        );
        assert!(summary.not_written.is_empty(), "{summary:?}");
        assert!(a.is_file());
    }

    /// FS-C86 through a DDS run: the verdict's metadata query fails and the approved file is gone; the run refuses it
    /// (FS-C82) instead of creating it. A pin: the run reads an unrecorded unknown output again and goes on from
    /// `Absent`, which keeps the approval.
    #[test]
    fn an_approved_output_gone_after_an_unknown_verdict_is_not_created() {
        let (_dir, engine, mut req) = preview_fixture();
        req.on_existing = OnExisting::IfChanged;
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        let a = req.output_root.join("a.dds");
        req.overwrite = approved(&[(&a, b"a foreign")]);
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "gone");
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        let summary = with_ready_stat_denied(&a, || engine.run(plan, &rep, &cancel).unwrap());
        assert_eq!(summary.converted, 0, "{summary:?}");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        let nw = &summary.not_written[0];
        assert_eq!(
            (&nw.path, &nw.reason),
            (&a, &NotWrittenReason::ChangedSinceApproved)
        );
        assert!(!a.exists());
    }

    /// FS-C86: the claim a worker builds (DDS `run_one`, Also's copies) keeps the path's approval when the metadata
    /// query failed (`Presence::Unknown`, which Also's copies carry to the worker), so publishing it to a path the
    /// worker observes absent refuses (FS-C82) instead of creating.
    #[test]
    fn an_unknown_presence_keeps_the_approval_so_a_gone_file_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.dds");
        let spec = claim_spec(None, Presence::Unknown, None, false, Some("seen"), || {
            observe(&p)
        });
        assert_eq!(spec.approved_sha256.as_deref(), Some("seen"));
        match crate::publish::publish(&p, b"ours", &spec.claim(), spec.first.clone()).unwrap() {
            crate::publish::Outcome::NotWritten(nw) => {
                assert_eq!(nw.reason, NotWrittenReason::ChangedSinceApproved);
            }
            other => panic!("created: {other:?}"),
        }
        assert!(!p.exists());
    }

    #[test]
    fn cancelled_ready_outputs_skip_the_existence_check() {
        let (_dir, engine, req) = preview_fixture();
        std::fs::create_dir(&req.output_root).unwrap();
        std::fs::write(req.output_root.join("a.dds"), b"foreign bytes").unwrap();
        let cancel = CancelToken::default();
        let token = cancel.clone();
        let rep = Reporter::new(
            Arc::new(OnEvent(move |e: &crate::events::EngineEvent| {
                if e.job.as_deref() == Some("a.dds")
                    && matches!(e.kind, EventKind::FileSkipped { .. })
                {
                    token.cancel();
                }
            })),
            "cancel",
        );
        let remaining = ["b.png", "c.png"].map(|name| req.inputs[0].join(name));
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        READY_EXISTENCE_CHECKS.set(0);
        let summary = engine.run(plan, &rep, &cancel).unwrap();
        assert_eq!(summary.cancelled, remaining);
        assert_eq!(READY_EXISTENCE_CHECKS.get(), 1, "only a.dds was checked");
    }
}
