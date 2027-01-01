//! NB-28: the whole-list reads (`Store::winning_textures`, `texture_uses`, …) and the left-out folder.
#[path = "../../esp/tests/common/mod.rs"]
mod b;
#[path = "../../nif/tests/builder/mod.rs"]
mod builder;
mod common;
use b::{alt, edid, form, grup, plugin, rec, rec_raw, sub, top, zstr};
use builder::scenes::{bstri_named, effect, lsp, net, texset};
use builder::Nif;
use common::{bsa, instance_fixture, put};
use modscan::facts::{Missing, MissingKind, ScanOutcome};
use modscan::mo2::Instance;
use modscan::scan::{run, Report, Source};
use modscan::store::Store;
use std::sync::atomic::{AtomicBool, Ordering};

const TXST: u32 = 0x100;
const ARMA: u32 = 0x200;

/// A mesh with one shape per list of slots; every shape has the alpha property `(flags 0x12ED, threshold 128)`.
/// `sky`: a sky shader block on the side.
fn mesh(shapes: &[(&str, &[&str])], sky: Option<&str>) -> Vec<u8> {
    let mut n = Nif::new(100);
    for (i, (name, slots)) in shapes.iter().enumerate() {
        let name = n.string(name);
        let at = 4 * i as i32;
        n.block("BSTriShape", bstri_named(name, at + 1, at + 3));
        n.block("BSLightingShaderProperty", lsp(0, at + 2));
        n.block("BSShaderTextureSet", texset(slots));
        n.block("NiAlphaProperty", net(-1).u16(0x12ED).u8(128).0);
    }
    if let Some(path) = sky {
        let body = net(-1).u32(0).u32(0).fs(&[0.0, 0.0, 1.0, 1.0]);
        n.block("BSSkyShaderProperty", body.sized(path).u32(0).0);
    }
    n.bytes()
}

fn one(texture: &str) -> Vec<u8> {
    mesh(&[("S", &[texture])], None)
}

fn modl(path: &str) -> Vec<u8> {
    sub(b"MODL", &zstr(path))
}

fn path(sig: &[u8; 4], p: &str) -> Vec<u8> {
    sub(sig, &zstr(p))
}

/// A MATO `DNAM` property of the string kind.
fn dnam(p: &str) -> Vec<u8> {
    let mut d = 9u32.to_le_bytes().to_vec();
    d.extend((p.len() as u32).to_le_bytes());
    d.extend(p.as_bytes());
    sub(b"DNAM", &d)
}

fn skyrim_esm() -> Vec<u8> {
    let group = |sig: &[u8; 4], id: u32, subs: &[Vec<u8>]| top(sig, &[rec(sig, id, subs)]);
    let cell = rec(
        b"CELL",
        0x500,
        &[
            edid("Room"),
            path(b"XWEM", "Data\\Textures\\cubemaps\\room_e.dds"),
        ],
    );
    let refr = rec(b"REFR", 0x501, &[path(b"XWEM", "cubemaps\\not_a_cell.dds")]);
    let cells = grup(
        b"\0\0\0\0",
        2,
        &[grup(b"\0\0\0\0", 3, &[cell, grup(b"\0\0\0\0", 6, &[refr])])],
    );
    plugin(
        esp::FLAG_ESM,
        &[],
        &[
            group(
                b"TXST",
                TXST,
                &[
                    edid("Skin"),
                    path(b"TX00", "skin.dds"),
                    sub(b"DNAM", &[4, 0]),
                ],
            ),
            top(b"TXST", &[rec(b"TXST", TXST + 0x10, &[edid("Ground")])]),
            group(
                b"STAT",
                0x101,
                &[
                    edid("Rock"),
                    modl("rock.nif"),
                    sub(b"MODS", &alt(&[("A", TXST, 3)])),
                ],
            ),
            group(
                b"ARMA",
                ARMA,
                &[
                    edid("CuirassAA"),
                    sub(b"MOD2", &zstr("armor.nif")),
                    form(b"NAM0", TXST),
                ],
            ),
            group(
                b"ARMO",
                0x201,
                &[
                    edid("Cuirass"),
                    form(b"MODL", ARMA),
                    sub(b"MOD2", &zstr("ground.nif")),
                ],
            ),
            group(
                b"HDPT",
                0x102,
                &[
                    edid("Hair"),
                    sub(b"PNAM", &3u32.to_le_bytes()),
                    modl("head.nif"),
                    form(b"TNAM", TXST),
                ],
            ),
            group(b"NPC_", 0x103, &[edid("Bob"), form(b"FTST", TXST)]),
            group(b"LTEX", 0x104, &[edid("Dirt"), form(b"TNAM", TXST + 0x10)]),
            group(
                b"EFSH",
                0x105,
                &[
                    edid("Fire"),
                    path(b"ICON", "effects\\fill.dds"),
                    path(b"ICO2", "effects\\particle.dds"),
                    path(b"NAM8", "effects\\gradients\\fire.dds"),
                ],
            ),
            top(
                b"MISC",
                &[
                    rec(
                        b"MISC",
                        0x106,
                        &[edid("Coin"), path(b"ICON", "clutter\\coin.dds")],
                    ),
                    rec(
                        b"MISC",
                        0x107,
                        &[edid("Ui"), path(b"ICON", "interface\\icon.dds")],
                    ),
                ],
            ),
            group(
                b"WTHR",
                0x108,
                &[edid("Rain"), path(b"00TX", "sky\\clouds.dds")],
            ),
            group(
                b"CLMT",
                0x109,
                &[edid("Tamriel"), path(b"FNAM", "sky\\sun.dds")],
            ),
            group(
                b"WATR",
                0x10A,
                &[edid("River"), path(b"NAM2", "Data\\Textures\\water\\n.dds")],
            ),
            group(
                b"RACE",
                0x10B,
                &[edid("Nord"), path(b"TINT", "actors\\tint.dds")],
            ),
            group(
                b"MATO",
                0x10C,
                &[edid("Snow"), dnam("textures\\landscape\\snow.dds")],
            ),
            // Overridden by A.esp without the icon.
            group(
                b"MISC",
                0x10D,
                &[edid("Gone"), path(b"ICON", "clutter\\gone.dds")],
            ),
            top(b"CELL", &[cells]),
        ],
    )
}

/// Priority, highest first: Out, PGP, B, A; `Off` is disabled.
fn fixture() -> tempfile::TempDir {
    let d = instance_fixture("+Out\n+PGP\n+B\n+A\n-Off\n");
    let r = d.path();
    let shared = "textures\\shared.dds";
    let two = mesh(
        &[
            ("A", &[shared, "textures\\rock_n.dds", shared]),
            ("A", &[shared]),
        ],
        None,
    );
    put(r, "mods/A/meshes/rock.nif", &two);
    put(
        r,
        "mods/A/meshes/lose.nif",
        &one("textures\\only_loser.dds"),
    );
    put(r, "mods/B/meshes/lose.nif", &one("textures\\winner.dds"));
    put(
        r,
        "mods/Out/meshes/lose.nif",
        &one("textures\\out_mesh.dds"),
    );
    put(r, "mods/Off/meshes/off.nif", &one("textures\\off.dds"));
    put(r, "mods/A/meshes/p.nif", &one("textures\\source.dds"));
    let patched = mesh(
        &[("P", &["textures\\pbr\\p.dds"])],
        Some("textures\\sky\\p.dds"),
    );
    put(r, "mods/PGP/meshes/p.nif", &patched);
    put(
        r,
        "mods/PGP/meshes/_pgpatcher_dups/1/p.nif",
        &one("textures\\pbr\\dup.dds"),
    );
    put(r, "mods/PGP/PGPatcher.esp", &plugin(0, &[], &[]));
    put(
        r,
        "mods/PGP/ParallaxGen_Diff.json",
        br#"{"meshes\\p.nif":{}}"#,
    );
    put(r, "mods/A/meshes/bad.nif", b"not a nif");
    for m in ["A", "B", "Out"] {
        put(r, &format!("mods/{m}/textures/shared.dds"), b"x");
    }
    put(r, "mods/A/textures/note.csskin.json", b"{}");
    put(
        r,
        "Game/Data/Skyrim - Textures0.bsa",
        &bsa(&[("textures", "arch.dds", b"x")]),
    );
    put(r, "Game/Data/Skyrim.esm", &skyrim_esm());
    let gone = rec(b"MISC", 0x10D, &[edid("Gone")]);
    put(
        r,
        "mods/A/A.esp",
        &plugin(0, &["Skyrim.esm"], &[top(b"MISC", &[gone])]),
    );
    let stat = rec(b"STAT", 0x0100_0800, &[edid("OutStat"), modl("out.nif")]);
    put(
        r,
        "mods/Out/Out.esp",
        &plugin(0, &["Skyrim.esm"], &[top(b"STAT", &[stat])]),
    );
    put(r, "profiles/Default/plugins.txt", b"*A.esp\n*Out.esp\n");
    d
}

/// The plugins every load order names, so that none of them is missing.
fn base_masters(d: &tempfile::TempDir) {
    for name in ["Update", "Dawnguard", "HearthFires", "Dragonborn"] {
        put(
            d.path(),
            &format!("Game/Data/{name}.esm"),
            &plugin(esp::FLAG_ESM, &[], &[]),
        );
    }
}

fn scan(d: &tempfile::TempDir, leave_out: Option<&str>) -> (Store, Report) {
    let mut inst = Instance::load(d.path(), None).unwrap();
    inst.leave_out = leave_out.map(|m| d.path().join("mods").join(m));
    // One database for every scan of a fixture: what an earlier scan stored of a folder left out now must not show.
    let mut store = open(d);
    let r = run(
        &Source::Mo2(inst),
        &mut store,
        &AtomicBool::new(false),
        &|_| {},
        &Vec::new,
    )
    .unwrap();
    (store, r)
}

fn open(d: &tempfile::TempDir) -> Store {
    Store::open(&d.path().join("scan.db")).unwrap()
}

/// A scan of `src` into the fixture's database that is cancelled when `phase` first reports.
fn cancel_at(d: &tempfile::TempDir, phase: &str) -> (Store, Result<Report, modscan::ScanError>) {
    let src = Source::Mo2(Instance::load(d.path(), None).unwrap());
    let mut store = open(d);
    let cancel = AtomicBool::new(false);
    let seen = |p: modscan::scan::Progress| {
        if p.phase == phase {
            cancel.store(true, Ordering::Relaxed);
        }
    };
    let r = run(&src, &mut store, &cancel, &seen, &Vec::new);
    (store, r)
}

/// (texture, slot, mesh, shape block, patched, source mesh)
type Use = (String, u32, String, u32, bool, Option<String>);

fn uses(s: &Store) -> Vec<Use> {
    let mut v = vec![];
    s.texture_uses(|u| {
        assert_eq!((u.shader_kind, u.shader_type), (1, Some(0)));
        assert_eq!(
            (u.alpha_flags, u.alpha_threshold),
            (Some(0x12ED), Some(128))
        );
        v.push((
            u.texture.to_string(),
            u.slot,
            u.mesh.to_string(),
            u.shape_block,
            u.patched,
            u.source_mesh.map(str::to_string),
        ))
    })
    .unwrap();
    v
}

#[test]
fn texture_uses_are_the_game_winners_by_texture() {
    let d = fixture();
    let (s, _) = scan(&d, Some("Out"));
    let got = uses(&s);
    assert!(got.windows(2).all(|w| w[0].0 <= w[1].0), "{got:?}");
    let row = |t: &str, slot, mesh: &str, block, patched, source: Option<&str>| -> Use {
        (
            t.into(),
            slot,
            mesh.into(),
            block,
            patched,
            source.map(Into::into),
        )
    };
    let mut want = vec![
        row(
            "textures/pbr/dup.dds",
            0,
            "meshes/_pgpatcher_dups/1/p.nif",
            0,
            true,
            Some("meshes/p.nif"),
        ),
        row(
            "textures/pbr/p.dds",
            0,
            "meshes/p.nif",
            0,
            true,
            Some("meshes/p.nif"),
        ),
        row("textures/rock_n.dds", 1, "meshes/rock.nif", 0, false, None),
        row("textures/shared.dds", 0, "meshes/rock.nif", 0, false, None),
        row("textures/shared.dds", 2, "meshes/rock.nif", 0, false, None),
        row("textures/shared.dds", 0, "meshes/rock.nif", 4, false, None),
        row("textures/winner.dds", 0, "meshes/lose.nif", 0, false, None),
    ];
    let mut got = got;
    got.sort();
    want.sort();
    assert_eq!(got, want);
    let mesh_tex = s.mesh_textures().unwrap();
    assert_eq!(mesh_tex.len(), 1, "{mesh_tex:?}");
    assert_eq!(
        (
            &*mesh_tex[0].texture,
            &*mesh_tex[0].block_type,
            &*mesh_tex[0].mesh
        ),
        ("textures/sky/p.dds", "BSSkyShaderProperty", "meshes/p.nif")
    );
    let unread = s.unread_meshes().unwrap();
    assert_eq!(unread.len(), 1, "{unread:?}");
    assert_eq!(
        (&*unread[0].mesh, unread[0].partial),
        ("meshes/bad.nif", false)
    );
}

#[test]
fn winning_textures_say_where_each_lies() {
    let d = fixture();
    let (s, _) = scan(&d, Some("Out"));
    let all = s.winning_textures().unwrap();
    let roots: Vec<_> = all
        .iter()
        .map(|t| std::path::PathBuf::from(&t.root))
        .collect();
    assert_eq!(
        roots,
        [
            d.path().join("Game/Data/Skyrim - Textures0.bsa"),
            d.path().join("mods/B")
        ]
    );
    let got: Vec<_> = all
        .into_iter()
        .map(|t| (t.path, t.origin, t.in_archive, t.n_copies))
        .collect();
    assert_eq!(
        got,
        [
            (
                "textures/arch.dds".into(),
                "Skyrim - Textures0.bsa".into(),
                true,
                1
            ),
            ("textures/shared.dds".into(), "B".into(), false, 2),
        ]
    );
}

#[test]
fn record_textures_and_links_come_from_winning_records_only() {
    let d = fixture();
    let (s, _) = scan(&d, Some("Out"));
    let got: Vec<_> = s
        .record_textures()
        .unwrap()
        .into_iter()
        .map(|t| (t.sig, t.subrecord, t.texture, t.txst_flags))
        .collect();
    let row = |sig: &str, sub: &str, t: &str| -> (String, String, String, Option<u16>) {
        let flags = (sig == "TXST").then_some(4);
        (sig.into(), sub.into(), format!("textures/{t}"), flags)
    };
    assert_eq!(
        got,
        [
            row("RACE", "TINT", "actors/tint.dds"),
            row("MISC", "ICON", "clutter/coin.dds"),
            row("CELL", "XWEM", "cubemaps/room_e.dds"),
            row("EFSH", "ICON", "effects/fill.dds"),
            row("EFSH", "NAM8", "effects/gradients/fire.dds"),
            row("EFSH", "ICO2", "effects/particle.dds"),
            row("MATO", "DNAM", "landscape/snow.dds"),
            row("TXST", "TX00", "skin.dds"),
            row("WTHR", "00TX", "sky/clouds.dds"),
            row("CLMT", "FNAM", "sky/sun.dds"),
            row("WATR", "NAM2", "water/n.dds"),
        ]
    );
    let links: Vec<_> = s
        .txst_links()
        .unwrap()
        .into_iter()
        .map(|l| {
            let named = (l.txst_formid, l.formid, l.edid.unwrap());
            (l.sig, l.subrecord, named, l.part_type)
        })
        .collect();
    let link = |sig: &str, sub: &str, to, from, edid: &str, part| {
        (
            sig.to_string(),
            sub.to_string(),
            (to, from, edid.to_string()),
            part,
        )
    };
    assert_eq!(
        links,
        [
            link("ARMA", "NAM0", TXST, ARMA, "CuirassAA", None),
            link("HDPT", "TNAM", TXST, 0x102, "Hair", Some(3)),
            link("NPC_", "FTST", TXST, 0x103, "Bob", None),
            link("LTEX", "TNAM", TXST + 0x10, 0x104, "Dirt", None),
        ]
    );
}

#[test]
fn an_armour_has_its_armatures_meshes() {
    let d = fixture();
    let (s, _) = scan(&d, Some("Out"));
    let got = s.mesh_records().unwrap();
    let rows: Vec<_> = got
        .iter()
        .map(|m| {
            (
                m.mesh.as_str(),
                m.sig.as_str(),
                m.model_slot,
                m.via_arma,
                m.part_type,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("meshes/armor.nif", "ARMA", 2, None, None),
            ("meshes/armor.nif", "ARMO", 2, Some(ARMA), None),
            ("meshes/ground.nif", "ARMO", 2, None, None),
            ("meshes/head.nif", "HDPT", 0, None, Some(3)),
            ("meshes/rock.nif", "STAT", 0, None, None),
        ]
    );
    assert_eq!(got[1].edid.as_deref(), Some("Cuirass"));
    // The armature's skin swap reaches the armour's row too.
    assert!(
        got[1].swaps.len() == 1 && got[1].swaps[0].is_skin(),
        "{got:?}"
    );
    let rock = &got[4].swaps;
    assert_eq!(
        (&*rock[0].shape_name, rock[0].index, rock[0].txst_formid),
        ("A", Some(3), TXST)
    );
}

#[test]
fn a_left_out_folder_counts_as_not_there() {
    let d = fixture();
    let (all, r) = scan(&d, None);
    assert!(
        !r.notes.iter().any(|n| n.contains("left out")),
        "{:?}",
        r.notes
    );
    let lose = |s: &Store| {
        let u = uses(s);
        u.into_iter().find(|u| u.2 == "meshes/lose.nif").unwrap().0
    };
    let shared = |s: &Store| {
        let t = s.winning_textures().unwrap();
        t.into_iter()
            .find(|t| t.path == "textures/shared.dds")
            .unwrap()
            .origin
    };
    let stats = |s: &Store| {
        s.mesh_records()
            .unwrap()
            .iter()
            .filter(|m| m.sig == "STAT")
            .count()
    };
    assert_eq!(
        (lose(&all), shared(&all), stats(&all)),
        ("textures/out_mesh.dds".into(), "Out".into(), 2)
    );
    drop(all);
    let (without, r) = scan(&d, Some("Out"));
    assert_eq!(
        (lose(&without), shared(&without), stats(&without)),
        ("textures/winner.dds".into(), "B".into(), 1)
    );
    let notes: Vec<_> = r.notes.iter().filter(|n| n.contains("left out")).collect();
    assert!(
        notes.len() == 1 && notes[0].starts_with("Out.esp is active"),
        "{:?}",
        r.notes
    );
}

/// A scan that is running or didn't finish leaves every origin disabled, beside the winners of the run before.
#[test]
fn a_disabled_origin_gives_no_rows() {
    let d = fixture();
    let (s, _) = scan(&d, None);
    s.conn()
        .execute("UPDATE origin SET enabled = 0", [])
        .unwrap();
    assert_eq!(uses(&s), []);
    assert_eq!(s.winning_textures().unwrap(), []);
    assert_eq!(s.mesh_textures().unwrap(), []);
    assert_eq!(s.unread_meshes().unwrap(), []);
}

#[test]
fn the_whole_list_queries_look_nothing_up_by_scanning() {
    let d = fixture();
    let (s, _) = scan(&d, None);
    let plans = s.fact_query_plans().unwrap();
    // The one table each query walks; every other one must be reached through an index.
    let walked = [
        ("texture_uses", &["SCAN tp"][..]),
        ("mesh_textures", &["SCAN m"]),
        ("mesh_records", &["SCAN m", "SCAN a"]),
        ("record_textures", &["SCAN t"]),
        ("txst_links", &["SCAN a"]),
        ("swaps", &["SCAN a"]),
    ];
    assert_eq!(plans.len(), walked.len());
    for ((name, plan), (want, scans)) in plans.iter().zip(walked) {
        assert_eq!(*name, want);
        for line in plan.iter().filter(|l| l.starts_with("SCAN")) {
            assert!(
                scans.iter().any(|s| line.starts_with(s)),
                "{name}: {plan:#?}"
            );
        }
        assert!(
            !plan.iter().any(|l| l.contains("AUTOMATIC")),
            "{name}: {plan:#?}"
        );
        // A search by plugin alone walks that plugin's every record.
        let whole_plugin = plan.iter().any(|l| l.contains("(plugin_id=?)"));
        assert!(!whole_plugin, "{name}: {plan:#?}");
    }
    assert!(
        !plans[0].1.iter().any(|l| l.contains("TEMP B-TREE")),
        "texture_uses sorts: {:#?}",
        plans[0].1
    );
}

/// NB-28 review I1: a scan that stopped before it resolved the plugins again leaves no record answers, though the
/// last run's rows are still stored.
#[test]
fn a_cancelled_rescan_gives_no_record_rows() {
    for phase in ["walk", "parse"] {
        let d = fixture();
        put(d.path(), "mods/A/meshes/bad_plugin.nif", b"x");
        put(
            d.path(),
            "mods/A/Bad.esp",
            &plugin(
                0,
                &[],
                &[top(b"STAT", &[rec_raw(b"STAT", 0x800, 0, b"EDID\xff\0")])],
            ),
        );
        put(
            d.path(),
            "profiles/Default/plugins.txt",
            b"*A.esp\n*Bad.esp\n",
        );
        let (s, _) = scan(&d, None);
        assert!(!s.mesh_records().unwrap().is_empty());
        assert_eq!(s.plugin_errors().unwrap().len(), 1);
        drop(s);
        // Changed profile, and enough new meshes for a second parse chunk.
        put(d.path(), "profiles/Default/modlist.txt", b"+Out\n+B\n+A\n");
        for i in 0..600 {
            put(d.path(), &format!("mods/B/meshes/many/{i}.nif"), b"x");
        }
        let (s, r) = cancel_at(&d, phase);
        assert!(matches!(r, Err(modscan::ScanError::Cancelled)), "{phase}");
        assert!(s.plugins_unread().unwrap());
        assert_eq!(s.mesh_records().unwrap(), [], "{phase}");
        assert_eq!(s.record_textures().unwrap(), [], "{phase}");
        assert_eq!(s.txst_links().unwrap(), [], "{phase}");
        assert_eq!(s.plugin_errors().unwrap(), [], "{phase}");
        assert_eq!(
            s.scan_outcome().unwrap(),
            ScanOutcome::Unfinished,
            "{phase}"
        );
    }
}

fn gap(kind: MissingKind, name: &str, detail: &str) -> Missing {
    Missing {
        kind,
        name: name.into(),
        detail: detail.into(),
    }
}

/// NB-28 review I2: the database says by itself how its last scan ended.
#[test]
fn a_database_says_how_its_last_scan_ended() {
    let d = fixture();
    base_masters(&d);
    assert_eq!(open(&d).scan_outcome().unwrap(), ScanOutcome::Never);
    let (s, r) = scan(&d, None);
    assert_eq!(r.plugins.unwrap().problems, []);
    drop(s);
    assert_eq!(open(&d).scan_outcome().unwrap(), ScanOutcome::Finished);
    // Cancelled in the plugin pass: the run returns, and is not finished.
    let (s, r) = cancel_at(&d, "plugins");
    assert!(r.is_ok());
    assert_eq!(s.scan_outcome().unwrap(), ScanOutcome::Unfinished);
    let mut s = s;
    let folder = Source::Folder(d.path().join("mods/A"));
    run(&folder, &mut s, &AtomicBool::new(false), &|_| {}, &Vec::new).unwrap();
    assert_eq!(s.scan_outcome().unwrap(), ScanOutcome::Folder(vec![]));
}

/// NB-28 review I2: the pass fails after the origins are enabled.
#[test]
fn a_scan_that_fails_in_the_plugin_pass_is_unfinished() {
    let d = fixture();
    open(&d)
        .conn()
        .execute_batch(
            "CREATE TRIGGER t BEFORE INSERT ON plugin BEGIN SELECT RAISE(ABORT, 'no'); END",
        )
        .unwrap();
    let (s, r) = cancel_at(&d, "never");
    assert!(r.is_err(), "{r:?}");
    assert_eq!(s.scan_outcome().unwrap(), ScanOutcome::Unfinished);
}

#[test]
fn a_finished_scan_keeps_what_it_could_not_read() {
    let d = fixture();
    base_masters(&d);
    let r = d.path();
    put(r, "Game/Data/Skyrim - Meshes0.bsa", b"not an archive");
    let missing = plugin(0, &["Gone.esm"], &[]);
    put(r, "mods/A/Needs.esp", &missing);
    put(
        r,
        "profiles/Default/plugins.txt",
        b"*A.esp\n*Needs.esp\n*Absent.esp\n",
    );
    drop(scan(&d, None));
    let ScanOutcome::Incomplete(got) = open(&d).scan_outcome().unwrap() else {
        panic!("finished");
    };
    let bsa = r.join("Game").join("Data").join("Skyrim - Meshes0.bsa");
    assert_eq!(got.len(), 3, "{got:?}");
    assert_eq!(
        got.iter().map(|m| (m.kind, &*m.name)).collect::<Vec<_>>(),
        [
            (MissingKind::Archive, &*bsa.display().to_string()),
            (MissingKind::Plugin, "absent.esp"),
            (MissingKind::Master, "Gone.esm"),
        ]
    );
    assert_eq!(
        got[2],
        gap(MissingKind::Master, "Gone.esm", "a master of Needs.esp")
    );
}

/// NB-28 review I3.
#[test]
fn a_deleted_record_wins_and_has_no_content() {
    let d = fixture();
    let deleted =
        |sig: &[u8; 4], id, subs: &[Vec<u8>]| top(sig, &[rec_raw(sig, id, 0x20, &subs.concat())]);
    let a = plugin(
        0,
        &["Skyrim.esm"],
        &[
            deleted(b"TXST", TXST, &[edid("Skin"), path(b"TX00", "skin.dds")]),
            deleted(b"STAT", 0x101, &[edid("Rock"), modl("rock.nif")]),
        ],
    );
    put(d.path(), "mods/A/A.esp", &a);
    let (s, _) = scan(&d, Some("Out"));
    let records = s.record_textures().unwrap();
    assert!(records.iter().all(|t| t.sig != "TXST"), "{records:?}");
    let meshes = s.mesh_records().unwrap();
    assert!(meshes.iter().all(|m| m.sig != "STAT"), "{meshes:?}");
    assert_eq!(s.txst_textures(TXST).unwrap(), None);
    let named: Vec<_> = s.winning_records("TXST").unwrap();
    assert!(named.iter().all(|w| w.formid != TXST), "{named:?}");
    assert!(s.plugin_uses_of_mesh("meshes/rock.nif").unwrap().is_empty());
}

/// NB-28 review I4 and I5.
#[test]
fn each_model_has_its_own_swaps_and_a_stored_index_stays() {
    let d = fixture();
    let stages = rec(
        b"ACTI",
        0x0100_0800,
        &[
            edid("Crate"),
            sub(b"DMDL", &zstr("stage1.nif")),
            sub(b"DMDS", &alt(&[("One", TXST, -1)])),
            sub(b"DMDL", &zstr("stage2.nif")),
            sub(b"DMDS", &alt(&[("Two", TXST, 2)])),
        ],
    );
    put(
        d.path(),
        "mods/A/A.esp",
        &plugin(0, &["Skyrim.esm"], &[top(b"ACTI", &[stages])]),
    );
    let (s, _) = scan(&d, Some("Out"));
    let want = [
        ("meshes/stage1.nif", "One", -1),
        ("meshes/stage2.nif", "Two", 2),
    ];
    let all = s.mesh_records().unwrap();
    for (mesh, shape, index) in want {
        let row = all.iter().find(|m| m.mesh == mesh).unwrap();
        let used = &s.plugin_uses_of_mesh(mesh).unwrap()[0];
        for swaps in [&row.swaps, &used.swaps] {
            assert_eq!(swaps.len(), 1, "{mesh}: {swaps:?}");
            assert_eq!(
                (&*swaps[0].shape_name, swaps[0].index),
                (shape, Some(index))
            );
            assert!(!swaps[0].is_skin(), "{mesh}");
        }
    }
}

#[test]
fn an_effect_shape_gives_its_source_and_palette_with_flags_and_name() {
    let d = instance_fixture("+A\n");
    let mut n = Nif::new(100);
    let name = n.string("Glow");
    n.block("BSTriShape", bstri_named(name, 1, -1));
    n.block(
        "BSEffectShaderProperty",
        effect("textures\\fx.dds", "textures\\grey.dds"),
    );
    put(d.path(), "mods/A/meshes/fx.nif", &n.bytes());
    let (s, _) = scan(&d, None);
    let mut got = vec![];
    s.texture_uses(|u| {
        got.push((
            u.texture.to_string(),
            u.slot,
            (u.shader_kind, u.shader_type),
            (u.slsf1, u.slsf2),
            u.shape_name.map(str::to_string),
        ))
    })
    .unwrap();
    let row = |t: &str, slot| {
        (
            t.to_string(),
            slot,
            (2, None),
            (Some(0x8000_0000), Some(0x21)),
            Some("Glow".to_string()),
        )
    };
    assert_eq!(
        got,
        [row("textures/fx.dds", 0), row("textures/grey.dds", 1)]
    );
}

/// The armour's rows are its winning armature's, not a losing copy's.
#[test]
fn a_losing_armature_gives_no_mesh() {
    let d = fixture();
    let arma = rec(
        b"ARMA",
        ARMA,
        &[edid("CuirassAA"), sub(b"MOD2", &zstr("armor_new.nif"))],
    );
    put(
        d.path(),
        "mods/A/A.esp",
        &plugin(0, &["Skyrim.esm"], &[top(b"ARMA", &[arma])]),
    );
    let (s, _) = scan(&d, Some("Out"));
    let armour: Vec<_> = s
        .mesh_records()
        .unwrap()
        .into_iter()
        .filter(|m| m.via_arma.is_some())
        .map(|m| (m.mesh, m.swaps.len()))
        .collect();
    assert_eq!(armour, [("meshes/armor_new.nif".to_string(), 0)]);
}

#[test]
fn leaving_out_covers_the_overwrite_and_archives_and_undoes_itself() {
    let d = fixture();
    let r = d.path();
    put(r, "overwrite/textures/over.dds", b"x");
    put(
        r,
        "mods/Out/Out - Textures.bsa",
        &bsa(&[("textures", "packed.dds", b"x")]),
    );
    let paths = |leave: Option<&str>| {
        let mut inst = Instance::load(r, None).unwrap();
        inst.leave_out = leave.map(|f| r.join(f));
        let mut s = open(&d);
        run(
            &Source::Mo2(inst),
            &mut s,
            &AtomicBool::new(false),
            &|_| {},
            &Vec::new,
        )
        .unwrap();
        let tex: Vec<_> = s
            .winning_textures()
            .unwrap()
            .into_iter()
            .map(|t| t.path)
            .collect();
        let stats = s.mesh_records().unwrap();
        (
            tex.contains(&"textures/over.dds".to_string()),
            tex.contains(&"textures/packed.dds".to_string()),
            stats.iter().any(|m| m.mesh == "meshes/out.nif"),
        )
    };
    assert_eq!(paths(None), (true, true, true));
    assert_eq!(paths(Some("overwrite")), (false, true, true));
    assert_eq!(paths(Some("mods/Out")), (true, false, false));
    assert_eq!(paths(None), (true, true, true));
}

/// NB-28 review 2 A: the outcome and the facts read inside one snapshot belong to one scan.
#[test]
fn a_snapshot_holds_one_scan_across_reads() {
    let d = fixture();
    base_masters(&d);
    let (s, _) = scan(&d, None);
    let mut other = open(&d);
    s.snapshot(|s| {
        assert_eq!(s.scan_outcome()?, ScanOutcome::Finished);
        other.begin_scan()?;
        assert_eq!(s.scan_outcome()?, ScanOutcome::Finished);
        assert!(!s.mesh_records()?.is_empty());
        Ok(())
    })
    .unwrap();
    assert_eq!(s.scan_outcome().unwrap(), ScanOutcome::Unfinished);
    assert_eq!(s.mesh_records().unwrap(), []);
}

/// NB-28 review 2 D: only a plugin that no other folder provides is excused.
#[cfg(windows)]
#[test]
fn a_left_out_plugin_that_another_folder_cannot_give_stays_a_gap() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = fixture();
    base_masters(&d);
    let (s, _) = scan(&d, Some("Out"));
    assert_eq!(s.scan_outcome().unwrap(), ScanOutcome::Finished);
    drop(s);
    put(d.path(), "mods/A/OUT.esp", &plugin(0, &[], &[]));
    let _locked = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(d.path().join("mods/A/OUT.esp"))
        .unwrap();
    let (s, _) = scan(&d, Some("Out"));
    let ScanOutcome::Incomplete(gaps) = s.scan_outcome().unwrap() else {
        panic!("finished");
    };
    assert!(
        gaps.iter()
            .any(|m| m.kind == MissingKind::Plugin && m.name.eq_ignore_ascii_case("out.esp")),
        "{gaps:?}"
    );
}
