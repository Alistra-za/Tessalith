//! M4 Task 3: the profile fields `mips.normal_base` and `mips.bake_clamp`, their checks, and provenance `set`; and
//! the range check of `mips.kaiser_width` (Note LX8), planned the same way.
use engine::api::*;
use engine::codes::Code;
use engine::config::*;
use engine::dds::read_dds;
use engine::decode::{decode_level, Decoded};
use engine::events::*;
use engine::overrides::parse_set;
use engine::policy::{AcceptSuggestions, JobStatus, Provenance, ResolvedJob};
use engine::presets::{ConfigFile, PresetRegistry};
use image::{ImageBuffer, Luma, Rgb, Rgba};
use std::path::Path;
use std::sync::Arc;

fn plan(dir: &Path, sets: &[&str]) -> Plan {
    let mut req = BatchRequest::new(vec![dir.join("in")], dir.join("out"), Target::Cs);
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    req.overrides = sets.iter().map(|s| parse_set(s).unwrap()).collect();
    Engine::new()
        .unwrap()
        .plan(
            req,
            &Reporter::new(Arc::new(NullSink), "t"),
            &CancelToken::default(),
        )
        .unwrap()
}

fn rmaos(dir: &Path) {
    let p = dir.join("in/textures/pbr/iron_rmaos.png");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(16, 16, |x, _| Rgba([(x * 16) as u8, 0, 200, 255]))
        .save(p)
        .unwrap();
}

#[test]
fn every_builtin_profile_renormalises_mip_0_and_clamps_at_a_quarter() {
    let r = PresetRegistry::builtin().unwrap();
    for t in [Target::Cs, Target::Vanilla] {
        for st in Subtype::ALL {
            let p = r.base_profile(t, st);
            assert_eq!(
                (p.mips.normal_base, p.mips.bake_clamp),
                (NormalBase::Renormalize, 0.25),
                "{t:?} {st:?}"
            );
        }
    }
}

#[test]
fn the_new_fields_are_settable_at_every_scope() {
    assert!(parse_set("mips.normal_base=keep").is_ok());
    assert!(parse_set("file:**/iron_n.png.mips.normal_base=keep").is_ok());
    assert!(parse_set("subtype:rmaos.mips.bake_clamp=0.5").is_ok());
    assert!(parse_set("mips.normal_base_typo=keep").is_err());
}

#[test]
fn a_bake_clamp_outside_zero_to_one_is_cfg_invalid_on_a_roughness_member() {
    for (v, bad) in [
        ("0.0", true),
        ("1.5", true),
        ("-0.1", true),
        ("1.0", false),
        ("0.25", false),
    ] {
        let d = tempfile::tempdir().unwrap();
        rmaos(d.path());
        let p = plan(
            d.path(),
            &[&format!("file:**/iron_rmaos.png.mips.bake_clamp={v}")],
        );
        let j = &p.jobs[0];
        let invalid = j.warnings.iter().any(|w| w.code == Code::CfgInvalid);
        assert_eq!(invalid, bad, "{v}: {:?}", j.warnings);
        if bad {
            assert!(
                matches!(&j.status, JobStatus::Error { codes } if codes.contains(&Code::CfgInvalid)),
                "{v}: {:?}",
                j.status
            );
        }
    }
}

/// An `_n` whose columns alternate between ±0.9 in X, so every 2x2 footprint adds the whole limit.
fn steep_n(dir: &Path, rel: &str) {
    let p = dir.join("in").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(16, 16, |x, _| {
        Rgb([if x % 2 == 0 { 242u8 } else { 13 }, 128, 183])
    })
    .save(p)
    .unwrap();
}

/// The job whose output is `name`: a packed output's input is one of its sources.
fn job<'a>(p: &'a Plan, name: &str) -> &'a ResolvedJob {
    p.jobs
        .iter()
        .find(|j| j.output.file_name().is_some_and(|n| n == name))
        .unwrap_or_else(|| panic!("no job for {name}"))
}

/// Note PS4: a complex `_m` reads the limit where its gloss bake is switched on, so the range check covers it, with or
/// without an `_n` to bake. Catches a check that asks for packed roughness or a `_cnr` only.
#[test]
fn a_bake_clamp_outside_zero_to_one_is_cfg_invalid_on_a_complex_material() {
    for with_n in [true, false] {
        for (v, bad) in [
            ("0.0", true),
            ("1.5", true),
            ("-0.1", true),
            ("1.0", false),
            ("0.25", false),
        ] {
            let d = tempfile::tempdir().unwrap();
            let m = d.path().join("in/textures/clutter/bolt_m.png");
            std::fs::create_dir_all(m.parent().unwrap()).unwrap();
            ImageBuffer::from_fn(16, 16, |x, _| Rgba([64, (x * 16) as u8, 200, 255]))
                .save(m)
                .unwrap();
            let clamp = format!("file:**/bolt_m.png.mips.bake_clamp={v}");
            let mut sets = vec!["file:**/bolt_m.png.subtype=complex_material", &clamp];
            if with_n {
                steep_n(d.path(), "textures/clutter/bolt_n.png");
                sets.push("file:**/bolt_n.png.subtype=normal");
                sets.push("file:**/bolt_m.png.mips.variance_bake=true");
            }
            let p = plan(d.path(), &sets);
            let j = job(&p, "bolt_m.dds");
            let invalid = j.warnings.iter().any(|w| w.code == Code::CfgInvalid);
            assert_eq!(invalid, bad, "{v}, _n {with_n}: {:?}", j.warnings);
            let failed = matches!(&j.status, JobStatus::Error { codes } if codes.contains(&Code::CfgInvalid));
            assert_eq!(failed, bad, "{v}, _n {with_n}: {:?}", j.status);
            assert_eq!(j.bake.is_some(), with_n && !bad, "{v}, _n {with_n}");
        }
    }
}

/// Note PS4: the limit is the baked texture's own (`_rmaos`), never the `_n`'s, through every way of setting it and for a
/// packed `_rmaos` too. With roughness 0 and every footprint at the cap, mip 1 stores 255 * sqrt(limit): 102 for 0.16,
/// 127.5 stored as 128 for 0.25. Catches the limit read from the `_n`'s profile.
#[test]
fn the_receivers_limit_decides_the_written_mip() {
    let toml = |scope: &str, key: &str, v: f64| {
        format!("[{scope}.\"{key}\"]\nmips = {{ bake_clamp = {v} }}\n")
    };
    for packed in [false, true] {
        for (receiver, normal, want) in [(0.16, 0.25, 102), (0.25, 0.16, 128)] {
            // A packed output's `[files]` key has no extension; a glob matches it with its first source's.
            let key = if packed {
                "iron_rmaos"
            } else {
                "iron_rmaos.png"
            };
            let ways: [(&str, String, Vec<String>); 4] = [
                (
                    "[files]",
                    toml("files", &format!("textures/pbr/{key}"), receiver)
                        + &toml("files", "textures/pbr/iron_n.png", normal),
                    vec![],
                ),
                (
                    "[subtypes]",
                    toml("subtypes", "rmaos", receiver) + &toml("subtypes", "pbr_normal", normal),
                    vec![],
                ),
                (
                    "--set file:",
                    String::new(),
                    vec![
                        format!("file:**/iron_rmaos.png.mips.bake_clamp={receiver}"),
                        format!("file:**/iron_n.png.mips.bake_clamp={normal}"),
                    ],
                ),
                (
                    "--set subtype:",
                    String::new(),
                    vec![
                        format!("subtype:rmaos.mips.bake_clamp={receiver}"),
                        format!("subtype:pbr_normal.mips.bake_clamp={normal}"),
                    ],
                ),
            ];
            for (way, text, mut sets) in ways {
                let at = format!("{way}, packed {packed}, limit {receiver}");
                let d = tempfile::tempdir().unwrap();
                steep_n(d.path(), "textures/pbr/iron_n.png");
                let dir = d.path().join("in/textures/pbr");
                if packed {
                    for f in ["iron_roughness.png", "iron_metallic.png"] {
                        ImageBuffer::from_pixel(16, 16, Luma([0u8]))
                            .save(dir.join(f))
                            .unwrap();
                    }
                } else {
                    ImageBuffer::from_pixel(16, 16, Rgba([0u8, 0, 200, 255]))
                        .save(dir.join("iron_rmaos.png"))
                        .unwrap();
                }
                std::fs::write(d.path().join("in/sdc.toml"), text).unwrap();
                sets.push("subtype:rmaos.format=rgba8".into());
                let p = plan(
                    d.path(),
                    &sets.iter().map(String::as_str).collect::<Vec<_>>(),
                );
                let j = job(&p, "iron_rmaos.dds");
                assert_eq!(j.pack.is_some(), packed, "{at}");
                assert!(j.bake.is_some(), "{at}: {:?}", j.warnings);
                assert_eq!(
                    job(&p, "iron_n.dds").profile.mips.bake_clamp,
                    normal,
                    "{at}: the _n holds the other limit"
                );
                let out = j.output.clone();
                let rep = Reporter::new(Arc::new(NullSink), "t");
                let s = Engine::new()
                    .unwrap()
                    .run(p, &rep, &CancelToken::default())
                    .unwrap();
                assert_eq!(s.failed, 0, "{at}");
                let f = read_dds(&std::fs::read(out).unwrap()).unwrap();
                let (w, h, r) = f.levels[1].clone();
                let Decoded::Ldr(px) = decode_level(f.format, w, h, &f.data[r]).unwrap() else {
                    panic!("LDR expected")
                };
                assert!(px.iter().all(|p| p[0] == want), "{at}: R {}", px[0][0]);
            }
        }
    }
}

/// Note LX8: `mips.kaiser_width` outside 3 to 8 is CFG-INVALID, checked like `mips.bake_clamp` above, on an
/// otherwise eligible Kaiser diffuse. Catches a missing range check (a `u8` parses 2 and 9) and an off-by-one bound.
#[test]
fn a_kaiser_width_outside_three_to_eight_is_rejected() {
    for (v, bad) in [("2", true), ("9", true), ("3", false), ("8", false)] {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("in/textures/clutter/wall.png");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        ImageBuffer::from_fn(16, 16, |x, y| {
            Rgba([(x * 16) as u8, (y * 16) as u8, 90, 255])
        })
        .save(p)
        .unwrap();
        let p = plan(
            d.path(),
            &[
                "file:**/wall.png.subtype=diffuse",
                "file:**/wall.png.mips.filter=kaiser",
                &format!("file:**/wall.png.mips.kaiser_width={v}"),
            ],
        );
        let j = &p.jobs[0];
        assert_eq!(j.profile.mips.filter, MipFilter::Kaiser, "{v}");
        let invalid = j.warnings.iter().any(|w| w.code == Code::CfgInvalid);
        assert_eq!(invalid, bad, "{v}: {:?}", j.warnings);
        if bad {
            assert!(
                matches!(&j.status, JobStatus::Error { codes } if codes.contains(&Code::CfgInvalid)),
                "{v}: {:?}",
                j.status
            );
        } else {
            assert!(
                matches!(j.status, JobStatus::Ready),
                "{v}: {:?} {:?}",
                j.status,
                j.warnings
            );
        }
    }
}

#[test]
fn srgb_content_on_a_roughness_member_is_tag_content_mismatch() {
    let d = tempfile::tempdir().unwrap();
    rmaos(d.path());
    let p = plan(d.path(), &["file:**/iron_rmaos.png.color.content=srgb"]);
    let w = p.jobs[0]
        .warnings
        .iter()
        .find(|w| w.code == Code::TagContentMismatch)
        .expect("TAG-CONTENT-MISMATCH");
    assert!(w.message.contains("roughness"), "{}", w.message);
}

/// A 16x16 PNG of one colour at `in/<rel>`.
fn constant(dir: &Path, rel: &str, px: [u8; 4]) {
    let p = dir.join("in").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_pixel(16, 16, Rgba(px)).save(p).unwrap();
}

/// A grey 16x16 raw map at `in/<rel>`.
fn raw(dir: &Path, rel: &str, v: u8) {
    let p = dir.join("in").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_pixel(16, 16, Luma([v])).save(p).unwrap();
}

/// A `_cnr` with `steep_n`'s directions and a coat roughness (A) of 100.
fn steep_coat(dir: &Path, rel: &str) {
    let p = dir.join("in").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(16, 16, |x, _| {
        Rgba([if x % 2 == 0 { 242u8 } else { 13 }, 128, 183, 100])
    })
    .save(p)
    .unwrap();
}

/// An `if-changed` export of `in/` to `out/`. Every output is RGBA8, so its codes are the chain's.
fn switch_request(dir: &Path, target: Target, sets: &[&str]) -> BatchRequest {
    let mut req = BatchRequest::new(vec![dir.join("in")], dir.join("out"), target);
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    req.on_existing = OnExisting::IfChanged;
    req.overrides = ["format=rgba8", "color.tag=unorm"]
        .iter()
        .chain(sets)
        .map(|s| parse_set(s).unwrap())
        .collect();
    req
}

/// One export: its plan's jobs, the files it wrote and its events.
struct Ran {
    jobs: Vec<ResolvedJob>,
    written: u32,
    events: Vec<EngineEvent>,
}

fn export(req: BatchRequest) -> Ran {
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "switch");
    let e = Engine::new().unwrap();
    let p = e.plan(req, &rep, &CancelToken::default()).unwrap();
    let jobs = p.jobs.clone();
    let s = e.run(p, &rep, &CancelToken::default()).unwrap();
    assert_eq!((s.failed, s.validation_failed), (0, 0), "{s:?}");
    Ran {
        jobs,
        written: s.converted,
        events: sink.take(),
    }
}

impl Ran {
    fn job(&self, name: &str) -> &ResolvedJob {
        self.jobs
            .iter()
            .find(|j| j.output.file_name().is_some_and(|n| n == name))
            .unwrap_or_else(|| panic!("no job for {name}"))
    }

    fn bytes(&self, name: &str) -> Vec<u8> {
        std::fs::read(&self.job(name).output).unwrap()
    }

    fn levels(&self, name: &str) -> Vec<Vec<[u8; 4]>> {
        let f = read_dds(&self.bytes(name)).unwrap();
        f.levels
            .iter()
            .map(|(w, h, r)| {
                let Decoded::Ldr(px) = decode_level(f.format, *w, *h, &f.data[r.clone()]).unwrap()
                else {
                    panic!("LDR expected")
                };
                px
            })
            .collect()
    }
}

/// `on` is `off` with the bake in channel `c`: mip 0 and the other channels are equal, and every texel of every smaller
/// mip is rougher (a higher code, a lower one for gloss).
fn assert_baked(on: &[Vec<[u8; 4]>], off: &[Vec<[u8; 4]>], c: usize, gloss: bool, at: &str) {
    assert_eq!((on.len(), off.len()), (5, 5), "{at}");
    assert_eq!(on[0], off[0], "{at}: mip 0");
    for level in 1..on.len() {
        for (a, b) in on[level].iter().zip(&off[level]) {
            let rougher = if gloss { a[c] < b[c] } else { a[c] > b[c] };
            assert!(rougher, "{at}: mip {level} {a:?}, off {b:?}");
            assert!(
                (0..4).all(|i| i == c || a[i] == b[i]),
                "{at}: mip {level} {a:?}, off {b:?}"
            );
        }
    }
}

const WALL_M: &str = "file:**/wall_m.png.subtype=complex_material";

/// Note PU: `mips.variance_bake` on each of the four types: unset is on for `rmaos`, `skin_rfaos` and `coat_normal` and
/// off for `complex_material` under both targets. Catches a default taken from the wrong side and a type that ignores
/// the switch.
#[test]
fn the_switch_turns_each_bake_on_and_off() {
    use Target::{Cs, Vanilla};
    // (receiver, its `_n`, target, channel, on when unset)
    let cases: [(&str, Option<&str>, Target, usize, bool); 5] = [
        (
            "textures/pbr/iron_rmaos",
            Some("textures/pbr/iron_n.png"),
            Cs,
            0,
            true,
        ),
        (
            "textures/actors/skin/a_rfaos",
            Some("textures/actors/skin/a_n.png"),
            Cs,
            0,
            true,
        ),
        ("textures/pbr/silk_cnr", None, Cs, 3, true),
        (
            "textures/a/wall_m",
            Some("textures/a/wall_n.png"),
            Cs,
            1,
            false,
        ),
        (
            "textures/a/wall_m",
            Some("textures/a/wall_n.png"),
            Vanilla,
            1,
            false,
        ),
    ];
    for (receiver, normal, target, c, default_on) in cases {
        let name = receiver.rsplit('/').next().unwrap();
        let run = |value: Option<bool>| {
            let d = tempfile::tempdir().unwrap();
            if let Some(n) = normal {
                steep_n(d.path(), n);
                constant(
                    d.path(),
                    &format!("{receiver}.png"),
                    [51, if c == 1 { 204 } else { 0 }, 200, 255],
                );
            } else {
                steep_coat(d.path(), &format!("{receiver}.png"));
            }
            let value = value.map(|v| format!("file:**/{name}.png.mips.variance_bake={v}"));
            let mut sets: Vec<&str> = value.iter().map(String::as_str).collect();
            if c == 1 {
                sets.push(WALL_M);
            }
            let ran = export(switch_request(d.path(), target, &sets));
            assert_eq!(ran.written, 1 + u32::from(normal.is_some()), "{name}");
            let out = format!("{name}.dds");
            (ran.levels(&out), ran.bytes(&out))
        };
        let at = format!("{name} {target:?}");
        let (unset, on, off) = (run(None), run(Some(true)), run(Some(false)));
        assert_baked(&on.0, &off.0, c, c == 1, &at);
        let default = if default_on { &on } else { &off };
        assert!(unset.1 == default.1, "{at}: unset is on = {default_on}");
    }
}

const NO_BAKE: &str = "mips = { variance_bake = false }";

/// Note PU: a packed output reads its own switch, by every way of setting one: `--set` with a glob, `[files]`, a rule and
/// a preset. Catches a switch looked up on one of the packed sources.
#[test]
fn a_packed_rmaos_is_switched_off_by_every_way_of_setting_it() {
    let run = |way: &str| {
        let d = tempfile::tempdir().unwrap();
        steep_n(d.path(), "textures/pbr/iron_n.png");
        for (f, v) in [("roughness", 0), ("metallic", 30), ("ao", 200)] {
            raw(d.path(), &format!("textures/pbr/iron_{f}.png"), v);
        }
        let mut req = switch_request(d.path(), Target::Cs, &[]);
        let config = match way {
            "[files]" => format!("[files.\"textures/pbr/iron_rmaos\"]\n{NO_BAKE}\n"),
            "rule" => format!(
                "[[rules]]\nmatch = {{ glob = \"**/iron_rmaos*\" }}\noverrides = {{ {NO_BAKE} }}\n"
            ),
            _ => String::new(),
        };
        req.project_config_inline = Some(ConfigFile::parse(&config, "sdc.toml").unwrap());
        if way == "--set" {
            let set = "file:**/iron_rmaos*.mips.variance_bake=false";
            req.overrides.push(parse_set(set).unwrap());
        }
        if way == "preset" {
            req.user_presets = Some(mine(d.path(), &format!("[subtypes.rmaos]\n{NO_BAKE}\n")));
            req.preset = Some("mine".into());
        }
        let ran = export(req);
        assert_eq!(ran.written, 2, "{way}: the _n and the _rmaos");
        let j = ran.job("iron_rmaos.dds");
        assert_eq!(j.pack.as_ref().unwrap().sources.len(), 3);
        assert_eq!(j.bake.is_some(), way == "unset", "{way}");
        ran.levels("iron_rmaos.dds")
    };
    let unset = run("unset");
    for way in ["--set", "[files]", "rule", "preset"] {
        assert_baked(&unset, &run(way), 0, false, way);
    }
}

/// The folder of a user preset `mine` over `cs-quality` with `body`.
fn mine(dir: &Path, body: &str) -> std::path::PathBuf {
    let folder = dir.join("presets");
    std::fs::create_dir_all(&folder).unwrap();
    let head = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n";
    std::fs::write(folder.join("mine.toml"), format!("{head}{body}")).unwrap();
    folder
}

/// Note PU: the other two packed receivers: an Advanced Skin `_rfaos` baked from its own or a borrowed plain normal, and
/// a Vanilla complex `_m`, which is off until it is switched on.
#[test]
fn a_packed_receiver_follows_its_own_switch() {
    for borrowed in [false, true] {
        let run = |sets: &[&str]| {
            let d = tempfile::tempdir().unwrap();
            let skin = "textures/actors/skin/b";
            raw(d.path(), &format!("{skin}_roughness.png"), 0);
            raw(d.path(), &format!("{skin}_fuzz.png"), 30);
            let normal = if borrowed {
                constant(d.path(), "textures/armor/x.png", [90, 80, 70, 255]);
                "textures/armor/x_n.png".to_string()
            } else {
                format!("{skin}_n.png")
            };
            steep_n(d.path(), &normal);
            let plain = format!("file:**/{normal}.subtype=normal");
            let mut all = vec![plain.as_str()];
            all.extend(sets);
            let mut req = switch_request(d.path(), Target::Cs, &all);
            if borrowed {
                req.borrowed_normal
                    .insert(skin.into(), "textures/armor/x".into());
            }
            let config = format!("[files.\"{skin}_rfaos\".packing]\nrecipe = \"rfaos\"\n");
            req.project_config_inline = Some(ConfigFile::parse(&config, "sdc.toml").unwrap());
            let ran = export(req);
            // The `_n` and the `_rfaos`, and the lender's diffuse: the packed sources are not written on their own.
            assert_eq!(ran.written, 2 + u32::from(borrowed), "borrowed {borrowed}");
            let j = ran.job("b_rfaos.dds");
            assert_eq!(j.profile.subtype, Subtype::SkinRfaos);
            assert!(j.pack.is_some());
            (j.bake.is_some(), ran.levels("b_rfaos.dds"))
        };
        let on = run(&[]);
        let off = run(&["file:**/b_rfaos*.mips.variance_bake=false"]);
        assert_eq!((on.0, off.0), (true, false), "borrowed {borrowed}");
        assert_baked(&on.1, &off.1, 0, false, "_rfaos");
    }
    let run = |sets: &[&str]| {
        let d = tempfile::tempdir().unwrap();
        steep_n(d.path(), "textures/a/iron_n.png");
        for (f, v) in [("roughness", 51), ("metallic", 40), ("height", 90)] {
            raw(d.path(), &format!("textures/a/iron_{f}.png"), v);
        }
        let mut all = vec!["set:iron.shader=complex_material"];
        all.extend(sets);
        let ran = export(switch_request(d.path(), Target::Vanilla, &all));
        assert_eq!(ran.written, 2, "the _n and the _m");
        let j = ran.job("iron_m.dds");
        assert_eq!(j.profile.subtype, Subtype::ComplexMaterial);
        assert!(j.pack.is_some());
        (j.bake.is_some(), ran.levels("iron_m.dds"))
    };
    let off = run(&[]);
    let on = run(&["file:**/iron_m*.mips.variance_bake=true"]);
    assert_eq!((on.0, off.0), (true, false), "_m");
    assert_baked(&on.1, &off.1, 1, true, "_m");
}

/// Note PU: the switch is each receiver's own: an `_rmaos` and an `_rfaos` of one set, and the `_rmaos` maps of two sets
/// that borrow one `_n`, can differ, or both be off. Catches one decision for the whole set or for the whole `_n`, and a
/// lender told that it has no roughness because its borrowers are off.
#[test]
fn receivers_of_one_normal_can_differ() {
    // (borrowed, the two receivers): one set, then two sets that borrow `iron_n`.
    for (borrowed, receivers) in [
        (false, ["iron_rmaos", "iron_rfaos"]),
        (true, ["steel_rmaos", "brass_rmaos"]),
    ] {
        let run = |off: &[&str]| {
            let d = tempfile::tempdir().unwrap();
            steep_n(d.path(), "textures/pbr/iron_n.png");
            for r in receivers {
                constant(d.path(), &format!("textures/pbr/{r}.png"), [0, 0, 200, 255]);
            }
            let set = |r: &&str| format!("file:**/{r}.png.mips.variance_bake=false");
            let sets: Vec<String> = off.iter().map(set).collect();
            let sets: Vec<&str> = sets.iter().map(String::as_str).collect();
            let mut req = switch_request(d.path(), Target::Cs, &sets);
            if borrowed {
                for b in ["steel", "brass"] {
                    req.borrowed_normal
                        .insert(format!("textures/pbr/{b}"), "textures/pbr/iron".into());
                }
            }
            let ran = export(req);
            assert_eq!(ran.written, 3);
            let n = &ran.job("iron_n.dds").warnings;
            assert!(
                n.iter().all(|w| !w.code.as_str().starts_with("SET-")),
                "{off:?}: {n:?}"
            );
            receivers.map(|r| {
                let r = format!("{r}.dds");
                (ran.job(&r).bake.is_some(), ran.levels(&r))
            })
        };
        let both = run(&[]);
        assert!(both.iter().all(|r| r.0));
        for i in 0..2 {
            let one = run(&[receivers[i]]);
            assert_eq!(one.each_ref().map(|r| r.0), [i != 0, i != 1]);
            assert_baked(&both[i].1, &one[i].1, 0, false, receivers[i]);
            assert!(one[1 - i].1 == both[1 - i].1, "{} moved", receivers[1 - i]);
        }
        // With both off no bake is left, and `run` finds no note on the `_n`: its receivers are still its companions.
        assert!(run(&receivers).iter().all(|r| !r.0), "{receivers:?} off");
    }
}

/// Note PU: turning the bake off and on again under `if-changed` writes that one file each time and gives the first
/// bytes back, from either start; the `_n` is never written again. A value equal to the default writes nothing. Catches
/// an on state that cannot be told from off (a hash or a source without it) and the switch itself in the hash.
#[test]
fn off_and_on_again_gives_the_first_bytes() {
    for name in ["iron_rmaos", "silk_cnr"] {
        for first in [true, false] {
            let d = tempfile::tempdir().unwrap();
            steep_n(d.path(), "textures/pbr/iron_n.png");
            constant(d.path(), "textures/pbr/iron_rmaos.png", [0, 0, 200, 255]);
            steep_coat(d.path(), "textures/pbr/silk_cnr.png");
            let run = |value: Option<bool>| {
                let set = value.map(|v| format!("file:**/{name}.png.mips.variance_bake={v}"));
                let sets: Vec<&str> = set.iter().map(String::as_str).collect();
                let ran = export(switch_request(d.path(), Target::Cs, &sets));
                let out = format!("{name}.dds");
                (ran.written, ran.bytes(&out), ran.levels(&out))
            };
            let at = format!("{name}, first {first}");
            let start = run(Some(first));
            assert_eq!(start.0, 3, "{at}");
            assert_eq!(run(Some(first)).0, 0, "{at}: unchanged");
            let other = run(Some(!first));
            assert_eq!(other.0, 1, "{at}: switched");
            let (on, off) = if first {
                (&start, &other)
            } else {
                (&other, &start)
            };
            assert_baked(
                &on.2,
                &off.2,
                if name == "silk_cnr" { 3 } else { 0 },
                false,
                &at,
            );
            let back = run(Some(first));
            assert_eq!(back.0, 1, "{at}: switched back");
            assert!(back.1 == start.1, "{at}: the first bytes");
            assert_eq!(run(Some(first)).0, 0, "{at}: unchanged again");
            let unset = run(None);
            assert_eq!(unset.0, u32::from(!first), "{at}: unset is on");
        }
    }
}

/// Note PU: on a receiver with nothing to bake from, the switch changes neither bytes nor identity, so no value of it
/// writes the file again.
#[test]
fn a_switch_without_a_usable_normal_writes_nothing() {
    for (name, extra) in [("iron_rmaos", None), ("wall_m", Some(WALL_M))] {
        let d = tempfile::tempdir().unwrap();
        constant(
            d.path(),
            &format!("textures/pbr/{name}.png"),
            [51, 204, 90, 255],
        );
        let run = |value: Option<bool>| {
            let set = value.map(|v| format!("file:**/{name}.png.mips.variance_bake={v}"));
            let mut sets: Vec<&str> = set.iter().map(String::as_str).collect();
            sets.extend(extra);
            let ran = export(switch_request(d.path(), Target::Cs, &sets));
            assert!(ran.jobs[0].bake.is_none(), "{name}");
            ran.written
        };
        let written = [None, Some(false), Some(true), None].map(run);
        assert_eq!(written, [1, 0, 0, 0], "{name}");
    }
}

/// Note PU: `mips.normal`, retired in 3.7, loads with either value from every layer and changes nothing: the same
/// notices, bakes, `profile_sha256` and bytes, also for a preset's profile that no layer touched. Catches the old opt-out
/// and opt-in, and a hash that still holds the key.
#[test]
fn the_old_key_changes_nothing() {
    type File = (String, String, bool, Vec<Code>, Vec<u8>, String);
    let run = |place: &str, value: &str| {
        let d = tempfile::tempdir().unwrap();
        steep_n(d.path(), "textures/pbr/iron_n.png");
        constant(d.path(), "textures/pbr/iron_rmaos.png", [0, 0, 200, 255]);
        steep_coat(d.path(), "textures/pbr/silk_cnr.png");
        steep_n(d.path(), "textures/a/wall_n.png");
        constant(d.path(), "textures/a/wall.png", [90, 80, 70, 255]);
        constant(d.path(), "textures/a/wall_m.png", [64, 204, 90, 255]);
        let key = format!("mips = {{ normal = \"{value}\" }}");
        let all = [
            "pbr/iron_n",
            "pbr/iron_rmaos",
            "pbr/silk_cnr",
            "a/wall_n",
            "a/wall",
            "a/wall_m",
        ];
        let config = match place {
            "[files]" => all
                .map(|f| format!("[files.\"textures/{f}.png\"]\n{key}\n"))
                .concat(),
            "[defaults]" => format!("[defaults]\n{key}\n"),
            "rule" => {
                format!("[[rules]]\nmatch = {{ glob = \"**/*\" }}\noverrides = {{ {key} }}\n")
            }
            _ => String::new(),
        };
        let mut req = switch_request(d.path(), Target::Cs, &[WALL_M]);
        req.project_config_inline = Some(ConfigFile::parse(&config, "sdc.toml").unwrap());
        let body = if place == "preset" {
            [
                "categories.color",
                "categories.normal",
                "categories.data",
                "subtypes.coat_normal",
            ]
            .map(|table| format!("[{table}]\n{key}\n"))
            .concat()
        } else {
            String::new()
        };
        req.user_presets = Some(mine(d.path(), &body));
        req.preset = Some("mine".into());
        let plan = Engine::new()
            .unwrap()
            .plan(
                req.clone(),
                &Reporter::new(Arc::new(NullSink), "t"),
                &CancelToken::default(),
            )
            .unwrap();
        let untouched: Vec<String> = Subtype::ALL
            .iter()
            .map(|&st| {
                let p = plan.registry.profile("mine", Target::Cs, st).unwrap();
                engine::manifest::profile_sha256(&p).unwrap()
            })
            .collect();
        let ran = export(req);
        let notes: Vec<Code> = ran
            .events
            .iter()
            .filter_map(|e| match &e.kind {
                EventKind::Warning(w) if e.job.is_none() => Some(w.code),
                _ => None,
            })
            .collect();
        let mut files: Vec<File> = ran
            .jobs
            .iter()
            .map(|j| {
                (
                    j.game_path.clone(),
                    engine::manifest::profile_sha256(&j.profile).unwrap(),
                    j.bake.is_some(),
                    j.warnings.iter().map(|w| w.code).collect(),
                    std::fs::read(&j.output).unwrap(),
                    serde_json::to_string(&j.profile).unwrap(),
                )
            })
            .collect();
        files.sort();
        (ran.written, plan.notices, notes, untouched, files)
    };
    let without = run("nowhere", "renormalize");
    assert_eq!(without.0, 6);
    let bakes: Vec<bool> = without.4.iter().map(|f| f.2).collect();
    assert_eq!(bakes.iter().filter(|b| **b).count(), 1, "the _rmaos alone");
    for place in ["[files]", "[defaults]", "rule", "preset"] {
        for value in ["renormalize", "renormalize_bake"] {
            let with = run(place, value);
            assert_eq!(with.0, without.0, "{place} {value}");
            assert_eq!(
                (&with.1, &with.2),
                (&without.1, &without.2),
                "{place} {value}"
            );
            assert!(
                with.3 == without.3,
                "{place} {value}: a preset's own hashes"
            );
            for (a, b) in with.4.iter().zip(&without.4) {
                assert_eq!(
                    (&a.0, &a.1, a.2, &a.3),
                    (&b.0, &b.1, b.2, &b.3),
                    "{place} {value}"
                );
                assert!(a.4 == b.4, "{place} {value}: {} moved", a.0);
                assert_eq!(a.5, b.5, "{place} {value}: the resolved profile");
            }
        }
    }
}

/// DECISIONS S6: a DDS `_rmaos` that is re-encoded bakes nothing whatever its switch says; a re-encoded DDS `_cnr` bakes
/// its own directions, so it follows it.
#[test]
fn a_reencoded_dds_bakes_only_into_itself() {
    use engine::dds::{dds_bytes, DdsDesc, ResolvedHeader};
    let run = |name: &str, value: bool| {
        let d = tempfile::tempdir().unwrap();
        steep_n(d.path(), "textures/pbr/iron_n.png");
        let px: Vec<u8> = (0..256)
            .flat_map(|i| [if i % 2 == 0 { 242u8 } else { 13 }, 128, 183, 100])
            .collect();
        let desc = DdsDesc {
            width: 16,
            height: 16,
            format: Format::Rgba8,
            srgb: false,
            header: ResolvedHeader::Dx10,
        };
        std::fs::write(
            d.path().join(format!("in/textures/pbr/{name}.dds")),
            dds_bytes(&desc, &[px]).unwrap(),
        )
        .unwrap();
        let ran = export(switch_request(
            d.path(),
            Target::Cs,
            &[
                &format!("file:**/{name}.dds.reencode=true"),
                &format!("file:**/{name}.dds.mips.variance_bake={value}"),
            ],
        ));
        assert_eq!(ran.written, 2);
        let name = format!("{name}.dds");
        assert!(ran.job(&name).bake.is_none());
        ran.levels(&name)
    };
    assert!(run("iron_rmaos", true) == run("iron_rmaos", false));
    let (on, off) = (run("silk_cnr", true), run("silk_cnr", false));
    assert_baked(&on, &off, 3, false, "a DDS _cnr");
}

#[test]
fn provenance_set_round_trips() {
    assert_eq!(Provenance::Set.to_string(), "set");
    assert_eq!("set".parse::<Provenance>(), Ok(Provenance::Set));
    assert_eq!(
        serde_json::to_value(Provenance::Set).unwrap(),
        serde_json::json!("set")
    );
}
