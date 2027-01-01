//! Encode currency, version and profile target tests.

mod tests {
    use super::super::*;
    use crate::ev_scope::EvScope;
    use crate::events::Reporter;
    use crate::manifest::{output_record, PresetRef, ENGINE_VERSION};
    use crate::presets::*;
    use std::sync::Arc;

    #[test]
    fn effort_ranks_follow_the_four_rungs_for_both_codecs() {
        let efforts = [
            Effort::Ultrafast,
            Effort::Fast,
            Effort::Default,
            Effort::Max,
        ];
        for f in [Format::Bc7, Format::Bc6hUf16] {
            assert_eq!(
                efforts.map(|effort| effort_rank(f, effort)),
                [Some(0), Some(1), Some(2), Some(3)]
            );
        }
        assert_eq!(
            efforts.map(|effort| effort_rank(Format::Bc1, effort)),
            [None; 4]
        );
    }

    #[test]
    fn currency_follows_the_owners_rule() {
        use crate::manifest::MANIFEST_SCHEMA;
        use Currency::{Current, Kept, Stale};
        const ENC: Currency = Kept {
            older_encode: true,
            lower_target: false,
        };
        const TGT: Currency = Kept {
            older_encode: false,
            lower_target: true,
        };
        const BOTH: Currency = Kept {
            older_encode: true,
            lower_target: true,
        };
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("rock.png");
        std::fs::write(&src, b"source bytes").unwrap();
        let reg = PresetRegistry::builtin().unwrap();
        let job0 = ResolvedJob::ready_job(
            src.clone(),
            d.path().join("rock.dds"),
            "rock",
            "x/rock",
            reg.base_profile(Target::Cs, Subtype::Diffuse),
        );
        assert_eq!(job0.profile.format, Format::Bc7);
        std::fs::write(&job0.output, b"dds").unwrap();
        let enc = EncoderVersions::current(Bc7Route::Std);
        // The record the run writes for `job` when the profile was `job`'s edited by `rec`.
        let entry = |job: &ResolvedJob, rec: &dyn Fn(&mut Profile)| {
            let mut p = job.profile.clone();
            rec(&mut p);
            ManifestEntry {
                schema: MANIFEST_SCHEMA,
                output: "rock.dds".into(),
                source_sha256: sha256_file(&src).unwrap(),
                sources: vec![],
                profile_sha256: profile_sha256(&p).unwrap(),
                engine_version: ENGINE_VERSION.into(),
                encode_version: Some(crate::manifest::encode_version(job.profile.subtype).into()),
                // The job's route (`pdm` for the complex material rows, Note NL4).
                encoders: Some(EncoderVersions::current(crate::encode::route(job))),
                preset: PresetRef::for_preset(&reg, "cs-quality", None),
                bc1_model: Some(BC1_ENCODE_ID.into()),
                rdo: None,
                output_stamp: SourceStamp::of(&job.output),
                output_sha256: None,
                copied_from: None,
                raw: serde_json::json!({
                    "validation": { "passed": true, "levels": 7 },
                    "profile": p,
                }),
                raw_line: Box::default(),
            }
        };
        type Edit<'a, T> = &'a dyn Fn(&mut T);
        let same: Edit<Profile> = &|_| {};
        let as_is: Edit<ManifestEntry> = &|_| {};
        let mut rows: Vec<(String, ResolvedJob, ManifestEntry, [Currency; 2])> = vec![];
        let mut row = |what: &str,
                       job: Edit<Profile>,
                       rec: Edit<Profile>,
                       edit: Edit<ManifestEntry>,
                       want: [Currency; 2]| {
            let mut j = job0.clone();
            job(&mut j.profile);
            let mut e = entry(&j, rec);
            edit(&mut e);
            rows.push((what.to_string(), j, e, want));
        };
        let fmt = |f: Format| move |p: &mut Profile| p.format = f;
        let effort = |x: Effort| move |p: &mut Profile| p.encoder.effort = x;
        let radius = |r: SearchRadius| move |p: &mut Profile| p.encoder.bc45_search_radius = r;
        let search = |s: Bc1Search| move |p: &mut Profile| p.encoder.bc1_search = s;
        let both = |a: &dyn Fn(&mut Profile), b: &dyn Fn(&mut Profile), p: &mut Profile| {
            a(p);
            b(p)
        };
        let ev = |v: &'static str| move |e: &mut ManifestEntry| e.encode_version = Some(v.into());

        row("matching record", same, same, as_is, [Current, Current]);
        row(
            "unknown historical type",
            same,
            same,
            &|e| e.raw["profile"]["subtype"] = "missing-map".into(),
            [Stale, Stale],
        );
        row(
            "type digest on a built-in",
            same,
            same,
            &|e| e.raw["profile"]["type_sha256"] = "foreign".into(),
            [Stale, Stale],
        );
        row(
            "other engine_version",
            same,
            same,
            &|e| e.engine_version = "0.0.0".into(),
            [Current, Current],
        );
        for v in ["0.9.0", "1.0.0", "1.1.0"] {
            row(
                &format!("no encode_version, engine {v}"),
                same,
                same,
                &|e| {
                    e.encode_version = None;
                    e.engine_version = v.into()
                },
                [Stale, Stale],
            );
        }
        row(
            "no encoders",
            same,
            same,
            &|e| e.encoders = None,
            [Stale, Stale],
        );
        row(
            "no preset",
            same,
            same,
            &|e| e.preset = None,
            [Stale, Stale],
        );
        row(
            "newer schema",
            same,
            same,
            &|e| e.schema = MANIFEST_SCHEMA + 1,
            [Stale, Stale],
        );
        for v in ["2.5.0", "99.0.0", "0.9.0"] {
            row(
                &format!("encode_version {v}"),
                same,
                same,
                &ev(v),
                [ENC, Stale],
            );
        }
        row("empty encode_version", same, same, &ev(""), [Stale, Stale]);
        // The ISPC compiler builds only the bc7e (BC7) and ISPC TC (BC6H) objects; other formats ignore the tag (Note LU).
        for f in [
            Format::Bc1,
            Format::Bc3,
            Format::Bc4,
            Format::Bc5,
            Format::Bc6hUf16,
            Format::Bc7,
            Format::Rgba8,
        ] {
            let want = match f {
                Format::Bc6hUf16 | Format::Bc7 => [ENC, Stale],
                _ => [Current, Current],
            };
            row(
                &format!("{f:?} other ispc"),
                &fmt(f),
                same,
                &|e| e.encoders.as_mut().unwrap().ispc = "1.0.0".into(),
                want,
            );
            // A missing value cannot parse (the field has no serde default), so an empty one stands for it.
            row(
                &format!("{f:?} empty ispc"),
                &fmt(f),
                same,
                &|e| e.encoders.as_mut().unwrap().ispc = String::new(),
                want,
            );
        }
        // The rgbcx patches only change BC1/BC3/BC4/BC5 output; a record from before them is current for the rest.
        for f in [
            Format::Bc1,
            Format::Bc3,
            Format::Bc4,
            Format::Bc5,
            Format::Bc6hUf16,
            Format::Bc7,
            Format::Rgba8,
        ] {
            let want = match f {
                Format::Bc1 | Format::Bc3 | Format::Bc4 | Format::Bc5 => [ENC, Stale],
                _ => [Current, Current],
            };
            row(
                &format!("{f:?} without rgbcx_patch"),
                &fmt(f),
                same,
                &|e| e.encoders.as_mut().unwrap().rgbcx_patch = None,
                want,
            );
            // The fake hash only proves that any other tag string counts, not the real old value format.
            row(
                &format!("{f:?} old rgbcx_patch"),
                &fmt(f),
                same,
                &|e| {
                    e.encoders.as_mut().unwrap().rgbcx_patch =
                        Some("bc4-round-to-nearest@sha256:00".into())
                },
                want,
            );
        }
        // bc7e patch 0005 only changes BC7 output; a record from before it is current for the rest (Note LR).
        for f in [
            Format::Bc1,
            Format::Bc3,
            Format::Bc4,
            Format::Bc5,
            Format::Bc6hUf16,
            Format::Bc7,
            Format::Rgba8,
        ] {
            let want = match f {
                Format::Bc7 => [ENC, Stale],
                _ => [Current, Current],
            };
            row(
                &format!("{f:?} without bc7e_fixes"),
                &fmt(f),
                same,
                &|e| e.encoders.as_mut().unwrap().bc7e_fixes = None,
                want,
            );
            // The fake hash only proves that any other tag string counts.
            row(
                &format!("{f:?} old bc7e_fixes"),
                &fmt(f),
                same,
                &|e| {
                    e.encoders.as_mut().unwrap().bc7e_fixes =
                        Some("0005-bc7e-fixes@sha256:00".into())
                },
                want,
            );
        }
        // The BC1 encode id only matters for the formats whose colour blocks are encoded as BC1.
        for f in [Format::Bc1, Format::Bc3] {
            row(
                &format!("{f:?} 1.x target"),
                &fmt(f),
                same,
                &|e| e.bc1_model = Some("ideal".into()),
                [ENC, Stale],
            );
            row(
                &format!("{f:?} unrecorded target"),
                &fmt(f),
                same,
                &|e| e.bc1_model = None,
                [ENC, Stale],
            );
        }
        row(
            "BC7 unrecorded target",
            same,
            same,
            &|e| e.bc1_model = None,
            [Current, Current],
        );
        let balanced = |p: &mut Profile| p.encoder.rdo = crate::config::RdoLevel::Balanced;
        let complex_material = |p: &mut Profile| {
            *p = reg.base_profile(Target::Cs, Subtype::ComplexMaterial);
            balanced(p);
        };
        for (name, profile, recorded, want) in [
            (
                "BC7 with a matching RDO identity",
                &balanced as Edit<Profile>,
                Some(crate::rdo::RDO_ENCODE_ID),
                [Current, Current],
            ),
            (
                "BC7 with an older RDO identity",
                &balanced,
                Some("older-rdo"),
                [ENC, Stale],
            ),
            (
                "BC7 missing its RDO identity",
                &balanced,
                None,
                [ENC, Stale],
            ),
            (
                "excluded complex material with an RDO identity",
                &complex_material,
                Some("older-rdo"),
                [ENC, Stale],
            ),
            (
                "excluded complex material without an RDO identity",
                &complex_material,
                None,
                [Current, Current],
            ),
        ] {
            row(
                name,
                profile,
                same,
                &|e| e.rdo = recorded.map(str::to_owned),
                want,
            );
        }
        let stale: [(&str, Edit<ManifestEntry>); 7] = [
            ("other source", &|e| e.source_sha256 = "0".repeat(64)),
            ("no output stamp", &|e| e.output_stamp = None),
            ("replaced output", &|e| {
                e.output_stamp.as_mut().unwrap().size += 1
            }),
            ("validation failed", &|e| {
                e.raw["validation"]["passed"] = false.into()
            }),
            ("no validation", &|e| {
                e.raw.as_object_mut().unwrap().remove("validation");
            }),
            ("a packed source changed", &|e| {
                e.sources = vec![crate::manifest::SourceRef {
                    path: "a.png".into(),
                    sha256: "0".repeat(64),
                    role: None,
                    invert: false,
                    bake: None,
                    derive: None,
                    derive_role: None,
                    cube_face: None,
                    fill: None,
                }]
            }),
            // The record's own profile, but a hash it does not have.
            ("other profile hash", &|e| e.profile_sha256 = "0".repeat(64)),
        ];
        for (what, edit) in stale {
            row(what, same, same, edit, [Stale, Stale]);
        }
        let changed: [(&str, Edit<Profile>); 5] = [
            ("format", &fmt(Format::Bc3)),
            ("perceptual", &|p| {
                p.encoder.perceptual = !p.encoder.perceptual
            }),
            ("bc7_weights", &|p| {
                p.encoder.bc7_weights = Some(Bc7Weights::Alpha8)
            }),
            ("bc1_weights", &|p| {
                p.encoder.bc1_weights = match p.encoder.bc1_weights {
                    None => Some(Bc1Weights::Channel),
                    Some(_) => None,
                }
            }),
            ("alpha.threshold", &|p| p.alpha.threshold = 100),
        ];
        for (what, rec) in changed {
            row(&format!("{what} changed"), same, rec, as_is, [Stale, Stale]);
        }
        row(
            "effort raised on BC7",
            &effort(Effort::Default),
            &effort(Effort::Fast),
            as_is,
            [Stale, Stale],
        );
        row(
            "effort lowered on BC7",
            &effort(Effort::Fast),
            &effort(Effort::Default),
            as_is,
            [TGT, TGT],
        );
        row(
            "effort raised on BC1",
            &|p| both(&fmt(Format::Bc1), &effort(Effort::Max), p),
            &effort(Effort::Fast),
            as_is,
            [Current, Current],
        );
        // Both logical Max routes rank above Default for the entire format.
        row(
            "BC6H default to max",
            &|p| both(&fmt(Format::Bc6hUf16), &effort(Effort::Max), p),
            &effort(Effort::Default),
            as_is,
            [Stale, Stale],
        );
        // Note NN7: the Max record as today's writer names an in-range output.
        row(
            "BC6H max to default",
            &|p| both(&fmt(Format::Bc6hUf16), &effort(Effort::Default), p),
            &effort(Effort::Max),
            &|e| {
                e.encoders.as_mut().unwrap().bc6h_max =
                    Bc6hMaxNames::current().record_tag(true, false)
            },
            [TGT, TGT],
        );
        row(
            "BC6H fast to default",
            &|p| both(&fmt(Format::Bc6hUf16), &effort(Effort::Default), p),
            &effort(Effort::Fast),
            as_is,
            [Stale, Stale],
        );
        row(
            "BC6H default to ultrafast",
            &|p| both(&fmt(Format::Bc6hUf16), &effort(Effort::Ultrafast), p),
            &effort(Effort::Default),
            as_is,
            [TGT, TGT],
        );
        row(
            "bc1_search to fast on BC7",
            &search(Bc1Search::Fast),
            &search(Bc1Search::Default),
            as_is,
            [Current, Current],
        );
        let rdo = |level| move |p: &mut Profile| p.encoder.rdo = level;
        row(
            "rdo off to balanced on BC7",
            &rdo(RdoLevel::Balanced),
            &rdo(RdoLevel::Off),
            as_is,
            [Stale, Stale],
        );
        row(
            "rdo balanced to off on BC7",
            &rdo(RdoLevel::Off),
            &rdo(RdoLevel::Balanced),
            as_is,
            [Stale, Stale],
        );
        row(
            "radius fast to max on BC4",
            &|p| both(&fmt(Format::Bc4), &radius(SearchRadius::Max), p),
            &radius(SearchRadius::Fast),
            as_is,
            [Stale, Stale],
        );
        row(
            "radius max to fast on BC4",
            &|p| both(&fmt(Format::Bc4), &radius(SearchRadius::Fast), p),
            &radius(SearchRadius::Max),
            as_is,
            [TGT, TGT],
        );
        row(
            "radius default to max on BC4",
            &|p| both(&fmt(Format::Bc4), &radius(SearchRadius::Max), p),
            &radius(SearchRadius::Default),
            as_is,
            [Stale, Stale],
        );
        row(
            "radius max to default on BC4",
            &|p| both(&fmt(Format::Bc4), &radius(SearchRadius::Default), p),
            &radius(SearchRadius::Max),
            as_is,
            [TGT, TGT],
        );
        row(
            "radius default to max on BC3",
            &|p| both(&fmt(Format::Bc3), &radius(SearchRadius::Max), p),
            &radius(SearchRadius::Default),
            as_is,
            [Stale, Stale],
        );
        row(
            "radius default to fast on BC5",
            &|p| both(&fmt(Format::Bc5), &radius(SearchRadius::Fast), p),
            &radius(SearchRadius::Default),
            as_is,
            [TGT, TGT],
        );
        row(
            "bc1_search fast to default on BC1",
            &|p| both(&fmt(Format::Bc1), &search(Bc1Search::Default), p),
            &search(Bc1Search::Fast),
            as_is,
            [Stale, Stale],
        );
        row(
            "bc1_search default to fast on BC1",
            &|p| both(&fmt(Format::Bc1), &search(Bc1Search::Fast), p),
            &search(Bc1Search::Default),
            as_is,
            [TGT, TGT],
        );
        row(
            "bc1_search raised and radius lowered on BC3",
            &|p| {
                both(&fmt(Format::Bc3), &search(Bc1Search::Default), p);
                radius(SearchRadius::Fast)(p)
            },
            &|p| both(&search(Bc1Search::Fast), &radius(SearchRadius::Max), p),
            as_is,
            [Stale, Stale],
        );
        row(
            "radius lowered and effort raised on BC3",
            &|p| {
                both(&fmt(Format::Bc3), &radius(SearchRadius::Fast), p);
                effort(Effort::Max)(p)
            },
            &|p| both(&radius(SearchRadius::Max), &effort(Effort::Fast), p),
            as_is,
            [TGT, TGT],
        );
        row(
            "bc7_weights unset to linear",
            &|p| p.encoder.bc7_weights = Some(Bc7Weights::Linear),
            &|p| p.encoder.bc7_weights = None,
            as_is,
            [Stale, Stale],
        );
        // Note NF2: the BC1 weights reach a BC1 output's identity through the profile hash only, `linear` included.
        for (what, job, rec) in [
            (
                "bc1_weights unset to channel on BC1",
                Some(Bc1Weights::Channel),
                None,
            ),
            (
                "bc1_weights channel to unset on BC1",
                None,
                Some(Bc1Weights::Channel),
            ),
            (
                "bc1_weights unset to linear on BC1",
                Some(Bc1Weights::Linear),
                None,
            ),
        ] {
            row(
                what,
                &|p| both(&fmt(Format::Bc1), &|p| p.encoder.bc1_weights = job, p),
                &|p| p.encoder.bc1_weights = rec,
                as_is,
                [Stale, Stale],
            );
        }
        // The rows below would be a lower target if the record's profile were read as it claims.
        row(
            "raw profile a string",
            &effort(Effort::Fast),
            &effort(Effort::Default),
            &|e| e.raw["profile"] = "cs-quality".into(),
            [Stale, Stale],
        );
        row(
            "a profile that parses but hashes otherwise",
            &effort(Effort::Fast),
            &effort(Effort::Default),
            &|e| e.profile_sha256 = "0".repeat(64),
            [Stale, Stale],
        );
        // A 3.0.0 record has no `bc1_search` (it reads as `default`), and its hash is that of the profile without it.
        let v300: Edit<ManifestEntry> = &|e| {
            let p = &mut e.raw["profile"];
            p["encoder"].as_object_mut().unwrap().remove("bc1_search");
            let was: Profile = serde_json::from_value(p.clone()).unwrap();
            e.profile_sha256 = profile_sha256(&was).unwrap();
        };
        row(
            "3.0.0 record against fast on BC1",
            &|p| both(&fmt(Format::Bc1), &search(Bc1Search::Fast), p),
            &search(Bc1Search::Fast),
            v300,
            [TGT, TGT],
        );
        row(
            "3.0.0 record against fast on BC7",
            &search(Bc1Search::Fast),
            &search(Bc1Search::Fast),
            v300,
            [Current, Current],
        );
        row(
            "encode version changed and target lowered",
            &effort(Effort::Fast),
            &effort(Effort::Default),
            &ev("0.9.0"),
            [BOTH, Stale],
        );
        // Note LI: through engine 3.0.0 a `max` record was the historical radius-10 search.
        let dated = |v: &'static str| move |e: &mut ManifestEntry| e.engine_version = v.into();
        let at = |f: Format, r: SearchRadius| {
            move |p: &mut Profile| {
                p.format = f;
                p.encoder.bc45_search_radius = r;
            }
        };
        row(
            "3.0.0 record at max against max on BC4",
            &at(Format::Bc4, SearchRadius::Max),
            &radius(SearchRadius::Max),
            &dated("3.0.0"),
            [Stale, Stale],
        );
        row(
            "3.0.0 record at max against default on BC4",
            &at(Format::Bc4, SearchRadius::Default),
            &radius(SearchRadius::Max),
            &dated("3.0.0"),
            [TGT, TGT],
        );
        row(
            "2.0.0 record at max against max on BC3",
            &at(Format::Bc3, SearchRadius::Max),
            &radius(SearchRadius::Max),
            &dated("2.0.0"),
            [Stale, Stale],
        );
        row(
            "3.0.0 record at max against max on BC7",
            &at(Format::Bc7, SearchRadius::Max),
            &radius(SearchRadius::Max),
            &dated("3.0.0"),
            [Current, Current],
        );
        // shortcut: a 3.0.1 record is the new `max`, even from a dev build that wrote radius 10.
        row(
            "3.0.1 record at max against max on BC5",
            &at(Format::Bc5, SearchRadius::Max),
            &radius(SearchRadius::Max),
            &dated(ENGINE_VERSION),
            [Current, Current],
        );
        row(
            "record without engine_version at max against max on BC4",
            &at(Format::Bc4, SearchRadius::Max),
            &radius(SearchRadius::Max),
            &dated(""),
            [Stale, Stale],
        );
        row(
            "record without engine_version at max against default on BC4",
            &at(Format::Bc4, SearchRadius::Default),
            &radius(SearchRadius::Max),
            &dated(""),
            [TGT, TGT],
        );
        row(
            "record without engine_version at max against max on BC7",
            &at(Format::Bc7, SearchRadius::Max),
            &radius(SearchRadius::Max),
            &dated(""),
            [Current, Current],
        );
        // BC45-R14: a recorded `max` of unknown age has the historical radius-10 rank.
        row(
            "record without engine_version at fast against default on BC4",
            &at(Format::Bc4, SearchRadius::Default),
            &radius(SearchRadius::Fast),
            &dated(""),
            [Stale, Stale],
        );
        for (what, job, e, [without, with]) in &rows {
            assert_eq!(
                currency(e, job, &enc, &Bc6hMaxNames::current(), false),
                *without,
                "{what}, without ev"
            );
            assert_eq!(
                currency(e, job, &enc, &Bc6hMaxNames::current(), true),
                *with,
                "{what}, with ev"
            );
        }
        // BC45-R9, BC45-R14: the same record as the reader hands it over, with no `engine_version` key on disk.
        let mut bc4 = job0.clone();
        at(Format::Bc4, SearchRadius::Max)(&mut bc4.profile);
        let e = entry(&bc4, &radius(SearchRadius::Max));
        let line = serde_json::json!({
            "schema": e.schema,
            "output": e.output,
            "source_sha256": e.source_sha256,
            "sources": e.sources,
            "profile_sha256": e.profile_sha256,
            "encode_version": e.encode_version,
            "encoders": e.encoders,
            "preset": e.preset,
            "bc1_model": e.bc1_model,
            "output_stamp": e.output_stamp,
            "validation": e.raw["validation"],
            "profile": e.raw["profile"],
        });
        let root = d.path();
        std::fs::create_dir_all(root.join("_sdc")).unwrap();
        std::fs::write(
            root.join("_sdc").join("manifest.jsonl"),
            format!("{line}\n"),
        )
        .unwrap();
        let read = Manifest::at(root).read().unwrap();
        let loaded = output_record(&read, root, &bc4.output).expect("the record is read back");
        assert_eq!(loaded.engine_version, "");
        assert_eq!(
            recorded_radius_rank(loaded, Format::Bc4, SearchRadius::Max, "max"),
            Some(2)
        );
        assert_eq!(
            recorded_radius_rank(loaded, Format::Bc4, SearchRadius::Default, "slowest"),
            Some(2)
        );
        let mut default = bc4.clone();
        at(Format::Bc4, SearchRadius::Default)(&mut default.profile);
        for ev in [false, true] {
            assert_eq!(
                currency(loaded, &bc4, &enc, &Bc6hMaxNames::current(), ev),
                Stale,
                "undated max against max, ev {ev}"
            );
            assert_eq!(
                currency(loaded, &default, &enc, &Bc6hMaxNames::current(), ev),
                TGT,
                "undated max against default, ev {ev}"
            );
        }
    }

    /// The `rgbcx_patch` tag a record written while the C++ rgbcx was in the build carries (`<name>@sha256:<the
    /// patched rgbcx.h and rgbcx.cpp>`): it stays current by name on every format the tag reaches, with `--ev` off and
    /// on (Note NL4). The tag is the literal on disk, never built from `EncoderVersions::current`.
    #[test]
    fn a_record_with_todays_tag_is_current() {
        use crate::manifest::{output_key, MANIFEST_SCHEMA};
        const TAG: &str = "bc4-round-to-nearest+bc4-search+bc1-dual+bc4-guard-cut+bc1-alpha+bc1-perceptual@sha256:14b2900111525b03f1fec6c3d1ae2df6e0024ab34818e3da6dd9dc035f963135";
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let src = root.join("rock.png");
        std::fs::write(&src, b"source bytes").unwrap();
        let reg = PresetRegistry::builtin().unwrap();
        let enc = EncoderVersions::current(Bc7Route::Std);
        let mut encoders = serde_json::to_value(&enc).unwrap();
        encoders["rgbcx_patch"] = TAG.into();
        let formats = [Format::Bc1, Format::Bc3, Format::Bc4, Format::Bc5];
        let mut jobs = vec![];
        let mut lines = String::new();
        for f in formats {
            let mut profile = reg.base_profile(Target::Cs, Subtype::Diffuse);
            profile.format = f;
            let output = root.join(format!("rock_{f:?}.dds"));
            std::fs::write(&output, b"dds").unwrap();
            let line = serde_json::json!({
                "schema": MANIFEST_SCHEMA,
                "output": format!("rock_{f:?}.dds"),
                "source_sha256": sha256_file(&src).unwrap(),
                "sources": [],
                "profile_sha256": profile_sha256(&profile).unwrap(),
                "engine_version": ENGINE_VERSION,
                "encode_version": crate::manifest::encode_version(profile.subtype),
                "encoders": encoders,
                "preset": PresetRef::for_preset(&reg, "cs-quality", None),
                "bc1_model": BC1_ENCODE_ID,
                "output_stamp": SourceStamp::of(&output),
                "validation": { "passed": true, "levels": 7 },
                "profile": profile,
            });
            lines.push_str(&line.to_string());
            lines.push('\n');
            jobs.push(ResolvedJob::ready_job(
                src.clone(),
                output,
                "rock",
                "x/rock",
                profile,
            ));
        }
        std::fs::create_dir_all(root.join("_sdc")).unwrap();
        std::fs::write(root.join("_sdc").join("manifest.jsonl"), lines).unwrap();
        let read = Manifest::at(root).read().unwrap();
        for job in &jobs {
            let f = job.profile.format;
            let rec = read
                .get(&output_key(root, &job.output))
                .expect("the record is read back");
            let tag = rec.encoders.as_ref().unwrap().rgbcx_patch.as_deref();
            assert_eq!(tag, Some(TAG), "{f:?}: the fixture carries the literal");
            for ev in [false, true] {
                assert_eq!(
                    currency(rec, job, &enc, &Bc6hMaxNames::current(), ev),
                    Currency::Current,
                    "{f:?}, ev {ev}"
                );
            }
        }
    }

    /// Note NL4: encoder tags are compared by name, the part before any `@sha256:`. The `encoders` objects are typed
    /// here, never built from `EncoderVersions::current`: the 3.3 cut's tags (a BC7 record reads as an older encode,
    /// since its `bc7e_fixes` name is `0005-bc7e-fixes`, not `bc7e-r1-*`), today's bare names, and today's names with
    /// any digest. `bc7e_patch` counts on every format, `rgbcx_patch` on BC1/BC3/BC4/BC5, `bc7e_fixes` on BC7 only.
    #[test]
    fn records_compare_encoder_names_only() {
        use crate::manifest::{output_key, MANIFEST_SCHEMA};
        use Currency::{Current, Kept, Stale};
        const PATCH: &str = "0001-exact-opaque-alpha@sha256:a15f9db48ec502a0fefb0d93a40b7e9e704f099fc2a0e94fb1d136c57b3809d4";
        const FIXES: &str =
            "0005-bc7e-fixes@sha256:09482c99b3e37e7f06b6565f7932bf21042a68fdf0ce135db07e8bab09b0740d";
        const RGBCX: &str =
            "bc4-round-to-nearest+bc4-search+bc1-dual+bc4-guard-cut+bc1-alpha+bc1-perceptual";
        // One hex digit off each: the name is the same.
        const OTHER_PATCH: &str = "0001-exact-opaque-alpha@sha256:a15f9db48ec502a0fefb0d93a40b7e9e704f099fc2a0e94fb1d136c57b3809d5";
        const OTHER_FIXES: &str =
            "0005-bc7e-fixes@sha256:09482c99b3e37e7f06b6565f7932bf21042a68fdf0ce135db07e8bab09b0740e";
        const OTHER_DIGEST: &str =
            "@sha256:0000000000000000000000000000000000000000000000000000000000000001";
        const ENC: Currency = Kept {
            older_encode: true,
            lower_target: false,
        };
        let cut = serde_json::json!({
            "bc7enc_rdo": "b943862",
            "ispctc": "79ddbc9",
            "ispc": "1.32.0",
            "bc7e_patch": PATCH,
            "rgbcx_patch": format!("{RGBCX}@sha256:14b2900111525b03f1fec6c3d1ae2df6e0024ab34818e3da6dd9dc035f963135"),
            "bc7e_fixes": FIXES,
        });
        let bare = serde_json::json!({
            "bc7enc_rdo": "b943862",
            "ispctc": "79ddbc9",
            "ispc": "1.32.0",
            "bc7e_patch": "0001-exact-opaque-alpha",
            "rgbcx_patch": RGBCX,
            "bc7e_fixes": "bc7e-r1-std",
        });
        let with = |base: &serde_json::Value, edits: &[(&str, Option<String>)]| {
            let mut e = base.clone();
            for (field, value) in edits {
                match value {
                    Some(v) => e[*field] = v.clone().into(),
                    None => {
                        e.as_object_mut().unwrap().remove(*field);
                    }
                }
            }
            e
        };
        let s = |v: &str| Some(v.to_string());
        // (what, format, encoders, [verdict without --ev, with --ev])
        let mut rows: Vec<(String, Format, serde_json::Value, [Currency; 2])> = vec![];
        for f in [Format::Bc7, Format::Bc1, Format::Bc5, Format::Bc6hUf16] {
            let bc7 = f == Format::Bc7;
            let fixes_counts = |v: [Currency; 2]| if bc7 { v } else { [Current, Current] };
            rows.extend([
                (
                    format!("{f:?} cut record"),
                    f,
                    cut.clone(),
                    fixes_counts([ENC, Stale]),
                ),
                (
                    format!("{f:?} cut record, other 0005 digest"),
                    f,
                    with(&cut, &[("bc7e_fixes", s(OTHER_FIXES))]),
                    fixes_counts([ENC, Stale]),
                ),
                (
                    format!("{f:?} 0005@sha256:00"),
                    f,
                    with(&bare, &[("bc7e_fixes", s("0005-bc7e-fixes@sha256:00"))]),
                    fixes_counts([ENC, Stale]),
                ),
                (
                    format!("{f:?} without bc7e_fixes"),
                    f,
                    with(&bare, &[("bc7e_fixes", None)]),
                    fixes_counts([ENC, Stale]),
                ),
                (
                    format!("{f:?} a later revision bc7e-r3-std"),
                    f,
                    with(&bare, &[("bc7e_fixes", s("bc7e-r3-std"))]),
                    fixes_counts([ENC, Stale]),
                ),
                (
                    format!("{f:?} bc7e-r2-std, which no engine wrote"),
                    f,
                    with(&bare, &[("bc7e_fixes", s("bc7e-r2-std"))]),
                    fixes_counts([Stale, Stale]),
                ),
                (
                    format!("{f:?} bc7e-r10-std is not r1"),
                    f,
                    with(&bare, &[("bc7e_fixes", s("bc7e-r10-std"))]),
                    fixes_counts([ENC, Stale]),
                ),
                (
                    format!("{f:?} bare names"),
                    f,
                    bare.clone(),
                    [Current, Current],
                ),
                (
                    format!("{f:?} bc7e-r1-std with a digest"),
                    f,
                    with(
                        &bare,
                        &[("bc7e_fixes", Some(format!("bc7e-r1-std{OTHER_DIGEST}")))],
                    ),
                    [Current, Current],
                ),
                // The diffuse job's route is `std`.
                (
                    format!("{f:?} bc7e-r1-nm on a std route"),
                    f,
                    with(&bare, &[("bc7e_fixes", s("bc7e-r1-nm"))]),
                    if bc7 {
                        [Stale, Stale]
                    } else {
                        [Current, Current]
                    },
                ),
                (
                    format!("{f:?} the cut's bc7e_patch"),
                    f,
                    with(&bare, &[("bc7e_patch", s(PATCH))]),
                    [Current, Current],
                ),
                (
                    format!("{f:?} OTHER_PATCH"),
                    f,
                    with(&bare, &[("bc7e_patch", s(OTHER_PATCH))]),
                    [Current, Current],
                ),
                (
                    format!("{f:?} another bc7e_patch name"),
                    f,
                    with(&bare, &[("bc7e_patch", s("0002-endpoint-search"))]),
                    [ENC, Stale],
                ),
            ]);
        }
        for f in [Format::Bc1, Format::Bc5] {
            rows.extend([
                (
                    format!("{f:?} the cut's rgbcx_patch"),
                    f,
                    with(
                        &bare,
                        &[("rgbcx_patch", cut["rgbcx_patch"].as_str().map(Into::into))],
                    ),
                    [Current, Current],
                ),
                (
                    format!("{f:?} rgbcx_patch with another digest"),
                    f,
                    with(
                        &bare,
                        &[("rgbcx_patch", Some(format!("{RGBCX}{OTHER_DIGEST}")))],
                    ),
                    [Current, Current],
                ),
                (
                    format!("{f:?} a shortened rgbcx_patch name"),
                    f,
                    with(
                        &bare,
                        &[("rgbcx_patch", s("bc4-round-to-nearest@sha256:00"))],
                    ),
                    [ENC, Stale],
                ),
            ]);
        }
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let src = root.join("rock.png");
        std::fs::write(&src, b"source bytes").unwrap();
        let reg = PresetRegistry::builtin().unwrap();
        let mut jobs = vec![];
        let mut lines = String::new();
        for (i, (_, format, encoders, _)) in rows.iter().enumerate() {
            let mut profile = reg.base_profile(Target::Cs, Subtype::Diffuse);
            profile.format = *format;
            let name = format!("rock_{i}.dds");
            let output = root.join(&name);
            std::fs::write(&output, b"dds").unwrap();
            let line = serde_json::json!({
                "schema": MANIFEST_SCHEMA,
                "output": name,
                "source_sha256": sha256_file(&src).unwrap(),
                "sources": [],
                "profile_sha256": profile_sha256(&profile).unwrap(),
                "engine_version": ENGINE_VERSION,
                "encode_version": crate::manifest::encode_version(profile.subtype),
                "encoders": encoders,
                "preset": PresetRef::for_preset(&reg, "cs-quality", None),
                "bc1_model": BC1_ENCODE_ID,
                "output_stamp": SourceStamp::of(&output),
                "validation": { "passed": true, "levels": 7 },
                "profile": profile,
            });
            lines.push_str(&line.to_string());
            lines.push('\n');
            jobs.push(ResolvedJob::ready_job(
                src.clone(),
                output,
                "rock",
                "x/rock",
                profile,
            ));
        }
        std::fs::create_dir_all(root.join("_sdc")).unwrap();
        std::fs::write(root.join("_sdc").join("manifest.jsonl"), lines).unwrap();
        let read = Manifest::at(root).read().unwrap();
        let enc = EncoderVersions::current(Bc7Route::Std);
        for ((what, _, encoders, want), job) in rows.iter().zip(&jobs) {
            let rec = read
                .get(&output_key(root, &job.output))
                .expect("the record is read back");
            assert_eq!(
                serde_json::to_value(rec.encoders.as_ref().unwrap()).unwrap(),
                *encoders,
                "{what}: the fixture carries the literals"
            );
            for (ev, want) in [false, true].into_iter().zip(want) {
                assert_eq!(
                    currency(rec, job, &enc, &Bc6hMaxNames::current(), ev),
                    *want,
                    "{what}, ev {ev}"
                );
            }
        }
    }

    const R1_IR: &str = "fork-bc6h-r1-ir";
    const R1_HDR: &str = "fork-bc6h-r1-hdr";
    const R1_MIXED: &str = "fork-bc6h-r1-ir+fork-bc6h-r1-hdr";
    const SHA_X: &str = "@sha256:0000000000000000000000000000000000000000000000000000000000000001";
    const OLDER: [Currency; 2] = [
        Currency::Kept {
            older_encode: true,
            lower_target: false,
        },
        Currency::Stale,
    ];
    const CURRENT: [Currency; 2] = [Currency::Current, Currency::Current];

    fn bc6h_names(ir: Option<&str>, hdr: Option<&str>) -> Bc6hMaxNames {
        Bc6hMaxNames {
            ir: ir.map(Into::into),
            hdr: hdr.map(Into::into),
        }
    }

    /// Both routes named `-r1`, as constructed names (Note NN): `versions()` is not read.
    fn bc6h_r1() -> Bc6hMaxNames {
        bc6h_names(Some(R1_IR), Some(R1_HDR))
    }

    /// Note NN: today's diffuse job in `format` at `job_effort`, and a constructed record of the same file written at
    /// `rec_effort` whose `encoders.bc6h_max` is `tag`. The verdicts of `currency` under `names`, without and with a
    /// covering `--ev`.
    fn bc6h_max_verdicts(
        format: Format,
        job_effort: Effort,
        rec_effort: Effort,
        tag: Option<&str>,
        names: &Bc6hMaxNames,
    ) -> [Currency; 2] {
        use crate::manifest::MANIFEST_SCHEMA;
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("sky.png");
        std::fs::write(&src, b"source bytes").unwrap();
        let reg = PresetRegistry::builtin().unwrap();
        let mut profile = reg.base_profile(Target::Cs, Subtype::Diffuse);
        profile.format = format;
        profile.encoder.effort = job_effort;
        let job = ResolvedJob::ready_job(
            src.clone(),
            d.path().join("sky.dds"),
            "sky",
            "x/sky",
            profile,
        );
        std::fs::write(&job.output, b"dds").unwrap();
        let mut was = job.profile.clone();
        was.encoder.effort = rec_effort;
        let mut encoders = EncoderVersions::current(crate::encode::route(&job));
        encoders.bc6h_max = tag.map(Into::into);
        let e = ManifestEntry {
            schema: MANIFEST_SCHEMA,
            output: "sky.dds".into(),
            source_sha256: sha256_file(&src).unwrap(),
            sources: vec![],
            profile_sha256: profile_sha256(&was).unwrap(),
            engine_version: ENGINE_VERSION.into(),
            encode_version: Some(crate::manifest::encode_version(job.profile.subtype).into()),
            encoders: Some(encoders),
            preset: PresetRef::for_preset(&reg, "cs-quality", None),
            bc1_model: Some(BC1_ENCODE_ID.into()),
            rdo: None,
            output_stamp: SourceStamp::of(&job.output),
            output_sha256: None,
            copied_from: None,
            raw: serde_json::json!({
                "validation": { "passed": true, "levels": 7 },
                "profile": was,
            }),
            raw_line: Box::default(),
        };
        let enc = EncoderVersions::current(Bc7Route::Std);
        [false, true].map(|ev| currency(&e, &job, &enc, names, ev))
    }

    fn bc6h_at(
        job_effort: Effort,
        rec_effort: Effort,
        tag: Option<&str>,
        names: &Bc6hMaxNames,
    ) -> [Currency; 2] {
        bc6h_max_verdicts(Format::Bc6hUf16, job_effort, rec_effort, tag, names)
    }

    /// Note NN (D9): a Max BC6H record without `bc6h_max` is an older encode, kept by `if-changed`, once either route is
    /// named.
    #[test]
    fn a_legacy_max_bc6h_record_is_an_older_encode() {
        for names in [
            bc6h_r1(),
            bc6h_names(Some(R1_IR), None),
            bc6h_names(None, Some(R1_HDR)),
        ] {
            assert_eq!(
                bc6h_at(Effort::Max, Effort::Max, None, &names)[0],
                OLDER[0],
                "{names:?}"
            );
        }
    }

    /// Note NN (D9): the same legacy record is stale under a covering `--ev`.
    #[test]
    fn a_legacy_max_bc6h_record_with_ev_is_stale() {
        assert_eq!(
            bc6h_at(Effort::Max, Effort::Max, None, &bc6h_r1())[1],
            Currency::Stale
        );
    }

    /// Note NN (D9): the field is read at the effort the record was written at (Max), not today's (Default, Fast or
    /// Ultrafast), so a legacy Max record under a lower job is older and a lower target.
    #[test]
    fn a_legacy_max_record_under_a_default_job_is_older_and_lower() {
        let both = Currency::Kept {
            older_encode: true,
            lower_target: true,
        };
        for job in [Effort::Default, Effort::Fast, Effort::Ultrafast] {
            assert_eq!(
                bc6h_at(job, Effort::Max, None, &bc6h_r1()),
                [both, Currency::Stale],
                "{job:?}"
            );
        }
    }

    /// Note NN (D9): a tagged Max record under a Default, Fast or Ultrafast job is only a lower target, also under
    /// `--ev`.
    #[test]
    fn a_tagged_max_record_under_a_default_job_is_a_lower_target_only() {
        for job in [Effort::Default, Effort::Fast, Effort::Ultrafast] {
            for tag in [R1_IR, R1_HDR, R1_MIXED] {
                assert_eq!(
                    bc6h_at(job, Effort::Max, Some(tag), &bc6h_r1()),
                    [LOWER, LOWER],
                    "{job:?} {tag}"
                );
            }
        }
    }

    /// Note NN (D9): each route's own tag is current; each suffix is compared with its own route's name.
    #[test]
    fn a_tagged_max_record_is_current() {
        for tag in [R1_IR, R1_HDR] {
            assert_eq!(
                bc6h_at(Effort::Max, Effort::Max, Some(tag), &bc6h_r1()),
                CURRENT,
                "{tag}"
            );
        }
    }

    /// Note NN (D9): a BC6H record written below Max (Default, Fast or Ultrafast) never reads the field, whatever it
    /// holds.
    #[test]
    fn a_default_bc6h_record_ignores_the_tag() {
        for effort in [Effort::Default, Effort::Fast, Effort::Ultrafast] {
            for tag in [None, Some("fork-bc6h-r0-ir"), Some("garbage")] {
                assert_eq!(
                    bc6h_at(effort, effort, tag, &bc6h_r1()),
                    CURRENT,
                    "{effort:?} {tag:?}"
                );
            }
        }
    }

    /// Note NN (D9): a Default record under a Max job is a target rise, stale even with a current tag. A pin of the
    /// effort rule (`profile_targets`), which runs before the tag is read.
    #[test]
    fn a_default_record_under_a_max_job_is_stale() {
        for tag in [None, Some(R1_IR)] {
            assert_eq!(
                bc6h_at(Effort::Max, Effort::Default, tag, &bc6h_r1()),
                [Currency::Stale, Currency::Stale],
                "{tag:?}"
            );
        }
    }

    /// Note NN (D9): a file whose mips took both routes lists both, and is current when both names match.
    #[test]
    fn a_mixed_route_tag_is_current() {
        assert_eq!(
            bc6h_at(Effort::Max, Effort::Max, Some(R1_MIXED), &bc6h_r1()),
            CURRENT
        );
    }

    /// Note NN (D9): one old item, in either place, makes the record older; so does an item with another suffix or one
    /// for a route that has no name today.
    #[test]
    fn a_mixed_tag_with_an_old_item_is_older() {
        for (tag, names) in [
            ("fork-bc6h-r1-ir+fork-bc6h-r0-hdr", bc6h_r1()),
            ("fork-bc6h-r0-ir+fork-bc6h-r1-hdr", bc6h_r1()),
            ("fork-bc6h-r1-ir+fork-bc6h-r1-ldr", bc6h_r1()),
            ("", bc6h_r1()),
            (R1_MIXED, bc6h_names(Some(R1_IR), None)),
            (R1_HDR, bc6h_names(Some(R1_IR), None)),
        ] {
            assert_eq!(
                bc6h_at(Effort::Max, Effort::Max, Some(tag), &names),
                OLDER,
                "{tag:?} under {names:?}"
            );
        }
    }

    /// Note NN (D9): while neither route is named, no Max record ages.
    #[test]
    fn a_legacy_max_record_is_current_when_no_route_is_named() {
        assert_eq!(
            bc6h_at(Effort::Max, Effort::Max, None, &Bc6hMaxNames::default()),
            CURRENT
        );
    }

    /// Note NN (D9): a later release names `fork-bc6h-r2-ir` beside `fork-bc6h-r1-hdr`. Records that list the in-range
    /// route at r1 age; an HDR-only record does not.
    #[test]
    fn an_ir_bump_ages_ir_and_mixed_records_only() {
        let bump = bc6h_names(Some("fork-bc6h-r2-ir"), Some(R1_HDR));
        for (tag, want) in [
            (R1_IR, OLDER),
            (R1_MIXED, OLDER),
            (R1_HDR, CURRENT),
            ("fork-bc6h-r2-ir+fork-bc6h-r1-hdr", CURRENT),
        ] {
            assert_eq!(
                bc6h_at(Effort::Max, Effort::Max, Some(tag), &bump),
                want,
                "{tag}"
            );
        }
    }

    /// Note NN (D9): the field is split on `+` before any `@sha256:` is cut, so a digest on the first item cannot hide
    /// an old second item.
    #[test]
    fn a_digest_on_the_first_item_does_not_hide_the_second() {
        let tag = format!("{R1_IR}{SHA_X}+fork-bc6h-r0-hdr");
        assert_eq!(
            bc6h_at(Effort::Max, Effort::Max, Some(&tag), &bc6h_r1()),
            OLDER
        );
    }

    /// Note NN (D9, NL4): items are compared by name, the part before any `@sha256:`.
    #[test]
    fn a_tag_with_a_digest_compares_by_name() {
        for tag in [
            format!("{R1_IR}{SHA_X}"),
            format!("{R1_IR}{SHA_X}+{R1_HDR}{SHA_X}"),
        ] {
            assert_eq!(
                bc6h_at(Effort::Max, Effort::Max, Some(&tag), &bc6h_r1()),
                CURRENT,
                "{tag}"
            );
        }
    }

    /// Note NN (D9): a BC7 record of the same sub-type at Max never reads `bc6h_max`.
    #[test]
    fn a_bc7_record_ignores_bc6h_max() {
        for tag in [None, Some("fork-bc6h-r0-ir")] {
            assert_eq!(
                bc6h_max_verdicts(Format::Bc7, Effort::Max, Effort::Max, tag, &bc6h_r1()),
                CURRENT,
                "{tag:?}"
            );
        }
    }

    /// A CS project with one 64 x 64 tangent normal `textures/a/x_n.png` (`textures/landscape/a/x_n.png` when
    /// `landscape`), converted with `sets`: the folder, the converted job and its record.
    fn a1_converted(
        sets: &[&str],
        landscape: bool,
    ) -> (tempfile::TempDir, ResolvedJob, ManifestEntry) {
        a1_converted_with(sets, landscape, false)
    }

    /// [`a1_converted`] of a source whose alpha varies, when `varying_alpha`.
    fn a1_converted_with(
        sets: &[&str],
        landscape: bool,
        varying_alpha: bool,
    ) -> (tempfile::TempDir, ResolvedJob, ManifestEntry) {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join(if landscape {
            "in/textures/landscape/a/x_n.png"
        } else {
            "in/textures/a/x_n.png"
        });
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        if varying_alpha {
            image::RgbaImage::from_fn(64, 64, |x, y| {
                image::Rgba([
                    (64 + x * 2) as u8,
                    (200 - y * 2) as u8,
                    230,
                    (40 + x + y) as u8,
                ])
            })
            .save(&src)
            .unwrap();
        } else {
            image::RgbImage::from_fn(64, 64, |x, y| {
                image::Rgb([(64 + x * 2) as u8, (200 - y * 2) as u8, 230])
            })
            .save(&src)
            .unwrap();
        }
        let (job, rec) = a1_replan(dir.path(), sets, true);
        (dir, job, rec.expect("the conversion wrote a record"))
    }

    /// Plans `dir`'s project with `sets`, and runs it when `run`: the one job and its record, if any.
    fn a1_replan(
        dir: &std::path::Path,
        sets: &[&str],
        run: bool,
    ) -> (ResolvedJob, Option<ManifestEntry>) {
        use crate::events::VecSink;
        let out = dir.join("out");
        let mut req = BatchRequest::new(vec![dir.join("in")], out.clone(), Target::Cs);
        req.recursive = true;
        req.accept = crate::policy::AcceptSuggestions::High;
        req.on_existing = OnExisting::Overwrite;
        req.overrides = sets
            .iter()
            .map(|s| crate::overrides::parse_set(s).unwrap())
            .collect();
        let engine = Engine::new().unwrap();
        let rep = Reporter::new(Arc::new(VecSink::default()), "a1 route");
        let cancel = Default::default();
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        assert_eq!(plan.jobs.len(), 1);
        let job = plan.jobs[0].clone();
        if run {
            assert_eq!(engine.run(plan, &rep, &cancel).unwrap().converted, 1);
        }
        let records = Manifest::at(&out).read().unwrap_or_default();
        let rec = output_record(&records, &out, &job.output).cloned();
        (job, rec)
    }

    fn route_of(e: &ManifestEntry) -> RecordedRoute {
        recorded_route(e.encoders.as_ref().unwrap().bc7e_fixes.as_deref())
    }

    /// `job` with its game path moved into `textures/landscape/` (`into`) or out of it, as a file moved there plans.
    fn moved(job: &ResolvedJob, into: bool) -> ResolvedJob {
        let (from, to) = if into {
            ("textures/a/", "textures/landscape/a/")
        } else {
            ("textures/landscape/a/", "textures/a/")
        };
        let mut j = job.clone();
        assert!(j.game_path.starts_with(from), "{}", j.game_path);
        j.game_path = j.game_path.replacen(from, to, 1);
        j
    }

    // BC7 is chosen: only a BC7 cell takes the direction weights (Note NL1), and BC5 is the default (Note SG).
    const A1_DEFAULT: [&str; 3] = ["subtype=pbr_normal", "format=bc7", "encoder.effort=default"];
    const A1_ULTRAFAST: [&str; 3] = [
        "subtype=pbr_normal",
        "format=bc7",
        "encoder.effort=ultrafast",
    ];
    /// R2-3 reaches only a `normal` with its alpha removed (Note NR12).
    const NORMAL_DEFAULT: [&str; 3] = [
        "subtype=normal",
        "alpha.policy=remove",
        "encoder.effort=default",
    ];
    const NORMAL_ULTRAFAST: [&str; 3] = [
        "subtype=normal",
        "alpha.policy=remove",
        "encoder.effort=ultrafast",
    ];
    const LOWER: Currency = Currency::Kept {
        older_encode: false,
        lower_target: true,
    };

    /// Note NL4: a weighted output (`bc7e-r1-nm`, written at Default, an admitted effort of `pbr_normal`) and today's
    /// same job at Ultrafast, the effort every row is stock at (no other table-stock effort ranks below Default). At
    /// the recorded effort the route is still `nm`, so a pure effort drop keeps the output as a lower target, with
    /// `--ev` off and on.
    #[test]
    fn an_effort_drop_keeps_the_weighted_output_as_lower_target() {
        let (dir, job, rec) = a1_converted(&A1_DEFAULT, false);
        assert_eq!(route_of(&rec), RecordedRoute::Is(Bc7Route::Nm));
        assert_eq!(route_at(&job, Effort::Default), Bc7Route::Nm);
        let (today, _) = a1_replan(dir.path(), &A1_ULTRAFAST, false);
        assert_eq!(today.profile.encoder.effort, Effort::Ultrafast);
        assert_eq!(
            crate::encode::route(&today),
            Bc7Route::Std,
            "today's own route"
        );
        let enc = EncoderVersions::current(Bc7Route::Std);
        for ev in [false, true] {
            assert_eq!(
                currency(&rec, &today, &enc, &Bc6hMaxNames::current(), ev),
                LOWER,
                "ev {ev}"
            );
        }
    }

    /// Review r3 Critical (A1-C17): a `normal` record written at Default under `textures/landscape/` (`bc7e-r1-std`,
    /// R2-3), and today's same file moved out of it at Default and at Ultrafast. Today's own route at Ultrafast is
    /// `std` too, but outside the folder the recorded effort gives `nm`, so the output is stale in both, with `--ev`
    /// off and on.
    #[test]
    fn a_landscape_to_ordinary_path_with_an_effort_drop_is_stale() {
        let (dir, job, rec) = a1_converted(&NORMAL_DEFAULT, true);
        assert_eq!(route_at(&job, Effort::Default), Bc7Route::Std);
        assert_eq!(route_of(&rec), RecordedRoute::Is(Bc7Route::Std));
        let enc = EncoderVersions::current(Bc7Route::Std);
        // The path leaves the profile alone: only the route tells the two jobs apart.
        let ordinary = moved(&a1_replan(dir.path(), &NORMAL_DEFAULT, false).0, false);
        assert_eq!(
            profile_sha256(&ordinary.profile).unwrap(),
            rec.profile_sha256
        );
        assert_eq!(crate::encode::route(&ordinary), Bc7Route::Nm);
        for ev in [false, true] {
            assert_eq!(
                currency(&rec, &ordinary, &enc, &Bc6hMaxNames::current(), ev),
                Currency::Stale,
                "at Default, ev {ev}"
            );
        }
        let today = moved(&a1_replan(dir.path(), &NORMAL_ULTRAFAST, false).0, false);
        assert_eq!(
            crate::encode::route(&today),
            Bc7Route::Std,
            "today's own route"
        );
        assert_eq!(route_at(&today, Effort::Default), Bc7Route::Nm);
        for ev in [false, true] {
            assert_eq!(
                currency(&rec, &today, &enc, &Bc6hMaxNames::current(), ev),
                Currency::Stale,
                "ev {ev}"
            );
        }
    }

    /// Note NL4: the Default `nm` record of a `normal` and today's same file moved under `textures/landscape/`, at
    /// Ultrafast. The effort drop alone would keep the output as a lower target, but the moved file's route at the
    /// recorded effort is `std` (R2-3), so it is stale, with `--ev` off and on.
    #[test]
    fn an_ordinary_to_landscape_path_with_an_effort_drop_is_stale() {
        let (dir, _, rec) = a1_converted(&NORMAL_DEFAULT, false);
        assert_eq!(route_of(&rec), RecordedRoute::Is(Bc7Route::Nm));
        let today = moved(&a1_replan(dir.path(), &NORMAL_ULTRAFAST, false).0, true);
        assert_ne!(profile_sha256(&today.profile).unwrap(), rec.profile_sha256);
        assert_eq!(route_at(&today, Effort::Default), Bc7Route::Std);
        let enc = EncoderVersions::current(Bc7Route::Std);
        for ev in [false, true] {
            assert_eq!(
                currency(&rec, &today, &enc, &Bc6hMaxNames::current(), ev),
                Currency::Stale,
                "ev {ev}"
            );
        }
    }

    /// Note NL4: a stock record written at Ultrafast (`bc7e-r1-std`, the effort every row is stock at), and today's same
    /// job at Default, an admitted effort. The route at the recorded effort is still `std`, but the effort rose, so the
    /// output is stale, with `--ev` off and on.
    #[test]
    fn an_effort_rise_into_an_admitted_effort_is_stale() {
        let (dir, job, rec) = a1_converted(&A1_ULTRAFAST, false);
        assert_eq!(job.profile.encoder.effort, Effort::Ultrafast);
        assert_eq!(route_of(&rec), RecordedRoute::Is(Bc7Route::Std));
        let (today, _) = a1_replan(dir.path(), &A1_DEFAULT, false);
        assert_eq!(crate::encode::route(&today), Bc7Route::Nm);
        assert_eq!(route_at(&today, Effort::Ultrafast), Bc7Route::Std);
        let enc = EncoderVersions::current(Bc7Route::Nm);
        for ev in [false, true] {
            assert_eq!(
                currency(&rec, &today, &enc, &Bc6hMaxNames::current(), ev),
                Currency::Stale,
                "ev {ev}"
            );
        }
    }

    /// Note NL4: the Default `nm` record of a `normal` and today's job at Default with the file's game path below
    /// `textures/landscape/`, then below `textures/terrain/`: the route at the recorded effort is `std`, so the output
    /// is stale, with `--ev` off and on. The job as it was reads current.
    #[test]
    fn a_path_flip_makes_a_weighted_output_stale() {
        let (_dir, job, rec) = a1_converted(&NORMAL_DEFAULT, false);
        assert_eq!(route_of(&rec), RecordedRoute::Is(Bc7Route::Nm));
        let enc = EncoderVersions::current(Bc7Route::Std);
        for ev in [false, true] {
            assert_eq!(
                currency(&rec, &job, &enc, &Bc6hMaxNames::current(), ev),
                Currency::Current,
                "as it was"
            );
        }
        let landscape = moved(&job, true);
        let mut terrain = job.clone();
        terrain.game_path = "textures/terrain/a/x_n.png".into();
        for (what, today) in [("landscape path", &landscape), ("terrain path", &terrain)] {
            assert_eq!(route_at(today, Effort::Default), Bc7Route::Std, "{what}");
            for ev in [false, true] {
                assert_eq!(
                    currency(&rec, today, &enc, &Bc6hMaxNames::current(), ev),
                    Currency::Stale,
                    "{what}, ev {ev}"
                );
            }
        }
    }

    /// A1-C14: a BC7 `rmaos` records `bc7e-r1-pdm`, which reads current with any digest after it. The same job with the
    /// recorded suffix `std`, and a BC7 diffuse (`std`) with the recorded suffix `pdm`, are stale (the only difference
    /// is the suffix).
    #[test]
    fn a_pdm_route_flip_is_stale() {
        let with = |rec: &ManifestEntry, name: &str| {
            let mut e = rec.clone();
            e.encoders.as_mut().unwrap().bc7e_fixes = Some(name.into());
            e
        };
        let enc = EncoderVersions::current(Bc7Route::Std);
        let (_pdm_dir, pdm, pdm_rec) = a1_converted(
            &["subtype=rmaos", "format=bc7", "alpha.policy=remove"],
            false,
        );
        assert_eq!(route_of(&pdm_rec), RecordedRoute::Is(Bc7Route::Pdm));
        let (_std_dir, std, std_rec) = a1_converted(&["subtype=diffuse", "format=bc7"], false);
        assert_eq!(route_of(&std_rec), RecordedRoute::Is(Bc7Route::Std));
        let other = "@sha256:0000000000000000000000000000000000000000000000000000000000000001";
        for ev in [false, true] {
            for (what, rec, job, want) in [
                ("pdm as written", pdm_rec.clone(), &pdm, Currency::Current),
                (
                    "pdm with a digest",
                    with(&pdm_rec, &format!("bc7e-r1-pdm{other}")),
                    &pdm,
                    Currency::Current,
                ),
                (
                    "pdm job, std record",
                    with(&pdm_rec, "bc7e-r1-std"),
                    &pdm,
                    Currency::Stale,
                ),
                ("std as written", std_rec.clone(), &std, Currency::Current),
                (
                    "std job, pdm record",
                    with(&std_rec, "bc7e-r1-pdm"),
                    &std,
                    Currency::Stale,
                ),
            ] {
                assert_eq!(
                    currency(&rec, job, &enc, &Bc6hMaxNames::current(), ev),
                    want,
                    "{what}, ev {ev}"
                );
            }
        }
    }

    /// Note PC4: both tables of the route names, on a job the signed estimate takes and the same job at Default: the
    /// verdict without `--ev` or with a scope that leaves the file out, and under one that covers it.
    #[test]
    fn the_route_verdicts() {
        use Currency::{Current, Kept, Stale};
        const OLDER: Currency = Kept {
            older_encode: true,
            lower_target: false,
        };
        const OLDER_LOWER: Currency = Kept {
            older_encode: true,
            lower_target: true,
        };
        let digest = |name: &str| format!("{name}@sha256:{}", "0".repeat(64));
        // The opaque claim of the four types (an RGB source, alpha removed) and data in alpha of the four (a source
        // with a varying alpha, kept).
        let (remove, data) = ("alpha.policy=remove", "alpha.policy=data");
        for (subtype, policy, old, other) in [
            (
                "subtype=complex_material",
                data,
                "bc7e-r1-pdm",
                "bc7e-r1-std",
            ),
            ("subtype=rmaos", remove, "bc7e-r1-pdm", "bc7e-r1-std"),
            ("subtype=generic_data", remove, "bc7e-r1-std", "bc7e-r1-pdm"),
            ("subtype=skin_rfaos", remove, "bc7e-r1-pdm", "bc7e-r1-std"),
            (
                "subtype=complex_material",
                remove,
                "bc7e-r1-pdm",
                "bc7e-r1-std",
            ),
            ("subtype=rmaos", data, "bc7e-r1-pdm", "bc7e-r1-std"),
            ("subtype=generic_data", data, "bc7e-r1-std", "bc7e-r1-pdm"),
            ("subtype=skin_rfaos", data, "bc7e-r1-pdm", "bc7e-r1-std"),
        ] {
            let varying = policy == data;
            let max = [subtype, policy, "encoder.effort=max"];
            let default = [subtype, policy, "encoder.effort=default"];
            let (dir, max_job, max_rec) = a1_converted_with(&max, false, varying);
            assert_eq!(route_of(&max_rec), RecordedRoute::Is(Bc7Route::PdmSigned));
            let (_default_dir, _, default_rec) = a1_converted_with(&default, false, varying);
            assert_eq!(
                default_rec.encoders.as_ref().unwrap().bc7e_fixes.as_deref(),
                Some(old)
            );
            let (default_job, _) = a1_replan(dir.path(), &default, false);
            let with =
                |sets: &[&str], extra| a1_replan(dir.path(), &[sets, &[extra]].concat(), false).0;
            // Each row has one fact, so it is the one that routes it.
            assert_eq!(
                (max_job.opaque_alpha, max_job.data_alpha),
                (!varying, varying),
                "{subtype} {policy}"
            );
            let mut uncovered = max_job.clone();
            (uncovered.opaque_alpha, uncovered.data_alpha) = (false, false);
            let one_mip = with(&max, "mips.levels=none");
            assert_eq!(crate::encode::route(&one_mip), Bc7Route::PdmSigned);
            // The complex `_m` has no RDO class, so no RDO level reaches it.
            let rdo_rows = (!subtype.ends_with("complex_material")).then(|| {
                let balanced = [&max[..], &["encoder.rdo=balanced"]].concat();
                let (dir, rdo, rdo_rec) = a1_converted_with(&balanced, false, varying);
                assert_eq!(rdo_rec.rdo.as_deref(), Some(crate::rdo::RDO_ENCODE_ID));
                let mut rdo_signed = rdo_rec.clone();
                rdo_signed.encoders.as_mut().unwrap().bc7e_fixes = Some("bc7e-r2-pdm".into());
                (dir, rdo, rdo_rec, rdo_signed)
            });
            assert_eq!(uncovered.profile, max_job.profile, "only the facts differ");
            assert_eq!(crate::encode::route(&uncovered).name(), old);

            let named = |name: &str| {
                let mut e = max_rec.clone();
                e.encoders.as_mut().unwrap().bc7e_fixes = Some(name.into());
                e
            };
            let none = {
                let mut e = max_rec.clone();
                e.encoders.as_mut().unwrap().bc7e_fixes = None;
                e
            };
            // The Default record is of another copy of the same source, at its own path.
            let mut at_default = default_rec.clone();
            at_default.output_stamp = max_rec.output_stamp;
            let (signed, nm) = ("bc7e-r2-pdm", "bc7e-r1-nm");
            let mut rows = vec![
                ("old name", named(old), &max_job, [OLDER, Stale]),
                (
                    "old name with a digest",
                    named(&digest(old)),
                    &max_job,
                    [OLDER, Stale],
                ),
                (
                    "old name, Default",
                    named(old),
                    &default_job,
                    [OLDER_LOWER, Stale],
                ),
                ("signed", max_rec.clone(), &max_job, [Current; 2]),
                (
                    "signed with a digest",
                    named(&digest(signed)),
                    &max_job,
                    [Current; 2],
                ),
                ("signed, Default", max_rec.clone(), &default_job, [LOWER; 2]),
                ("Default", at_default.clone(), &default_job, [Current; 2]),
                ("Default, Max", at_default, &max_job, [Stale; 2]),
                ("another route", named(other), &max_job, [Stale; 2]),
                (
                    "another route, Default",
                    named(other),
                    &default_job,
                    [Stale; 2],
                ),
                ("nm", named(nm), &max_job, [Stale; 2]),
                ("nm with a digest", named(&digest(nm)), &max_job, [Stale; 2]),
                (
                    "signed, not covered",
                    max_rec.clone(),
                    &uncovered,
                    [Stale; 2],
                ),
                (
                    "old name, not covered",
                    named(old),
                    &uncovered,
                    [Current; 2],
                ),
                ("another profile", max_rec.clone(), &one_mip, [Stale; 2]),
                ("r1-bogus", named("bc7e-r1-bogus"), &max_job, [Stale; 2]),
                (
                    "r1-bogus, Default",
                    named("bc7e-r1-bogus"),
                    &default_job,
                    [Stale; 2],
                ),
                ("r2-std", named("bc7e-r2-std"), &max_job, [Stale; 2]),
                (
                    "r2-std, Default",
                    named("bc7e-r2-std"),
                    &default_job,
                    [Stale; 2],
                ),
                ("r3-std", named("bc7e-r3-std"), &max_job, [OLDER, Stale]),
                ("r10-std", named("bc7e-r10-std"), &max_job, [OLDER, Stale]),
                ("no name", none, &max_job, [OLDER, Stale]),
            ];
            if let Some((_, rdo, rdo_rec, rdo_signed)) = &rdo_rows {
                rows.push(("an RDO level", rdo_rec.clone(), rdo, [Current; 2]));
                rows.push(("signed, an RDO level", rdo_signed.clone(), rdo, [Stale; 2]));
            }
            let mut req = BatchRequest::new(vec![], dir.path().join("out"), Target::Cs);
            for (what, rec, job, [plain, covered]) in &rows {
                for (ev, covers, want) in [
                    (EvScope::Off, false, plain),
                    (
                        EvScope::matching(vec!["bc1".parse().unwrap()]).unwrap(),
                        false,
                        plain,
                    ),
                    (EvScope::All, true, covered),
                ] {
                    req.ev = ev;
                    assert_eq!(
                        ev_covers(&req, rec, job),
                        covers,
                        "{subtype} {policy}: {what}"
                    );
                    let enc = EncoderVersions::current(Bc7Route::Std);
                    let got = currency(rec, job, &enc, &Bc6hMaxNames::current(), covers);
                    assert_eq!(got, *want, "{subtype} {policy}: {what}, {:?}", req.ev);
                }
            }
        }
        // 3.5.0 read a name only as `bc7e-r1-<route>`, so a signed output is an older encode to it, which it keeps.
        let read_by_350 = |tag: &'static str| tag.strip_prefix("bc7e-r1")?.strip_prefix('-');
        assert_eq!(read_by_350(Bc7Route::PdmSigned.name()), None);
        assert_eq!(read_by_350(Bc7Route::Pdm.name()), Some("pdm"));
    }

    /// The `""` rows of `currency_follows_the_owners_rule` stand for what the reader hands `currency`.
    #[test]
    fn a_record_without_engine_version_reads_as_empty() {
        use crate::manifest::MANIFEST_SCHEMA;
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("_sdc")).unwrap();
        let lines = [
            serde_json::json!({ "schema": MANIFEST_SCHEMA, "output": "a.dds" }),
            serde_json::json!({ "schema": MANIFEST_SCHEMA, "output": "b.dds", "engine_version": 3 }),
        ];
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(d.path().join("_sdc").join("manifest.jsonl"), text).unwrap();
        let read = Manifest::at(d.path()).read().unwrap();
        assert_eq!(read.len(), 2);
        for key in ["a.dds", "b.dds"] {
            let entry = output_record(&read, d.path(), &d.path().join(key)).unwrap();
            assert_eq!(entry.engine_version, "", "{key}");
        }
    }

    #[test]
    fn record_age_reads_core_versions() {
        use RecordAge::{New, Old, Unknown};
        let last = MAX_WAS_SLOWEST_THROUGH;
        for v in ["3.0.0", "3.0.0-rc.1", "2.0.0", "1.2.0+x"] {
            assert_eq!(record_age(v, last), Old, "{v}");
        }
        for v in ["3.0.1", "10.0.0", ENGINE_VERSION] {
            assert_eq!(record_age(v, last), New, "{v}");
        }
        for v in ["", "3.0", "a.b.c", "3.0.0.1"] {
            assert_eq!(record_age(v, last), Unknown, "{v}");
        }
    }

    #[test]
    fn encode_current_compares_the_record_with_the_given_type_version() {
        let mk = |enc: Option<&str>, engine: &str| ManifestEntry {
            schema: crate::manifest::MANIFEST_SCHEMA,
            output: "x.dds".into(),
            source_sha256: String::new(),
            sources: vec![],
            profile_sha256: String::new(),
            engine_version: engine.into(),
            encode_version: enc.map(String::from),
            encoders: None,
            preset: None,
            bc1_model: None,
            rdo: None,
            output_stamp: None,
            output_sha256: None,
            copied_from: None,
            raw: serde_json::json!({}),
            raw_line: Box::default(),
        };
        let e = mk(Some("2.0.0"), "2.1.0");
        assert!(encode_current(&e, "2.0.0")); // type unchanged in 2.1.0
        assert!(!encode_current(&e, "2.1.0")); // type bumped in 2.1.0
        for engine in ["0.9.0", "1.0.0", "1.1.0"] {
            assert!(!encode_current(&mk(None, engine), "2.0.0"), "{engine}");
        }
    }
}
