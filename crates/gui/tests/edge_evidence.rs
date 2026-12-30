//! Note NR9: the scan's clamp mode reaches the plan of an `mips.edge = auto` output, and the settled plan records the
//! verdict into `[files]` as a plain value, so `sdc convert` (which never reads scan.db) plans the same edges.
use crate::support;
use engine::config::{MipEdge, Target};
use engine::presets::ConfigFile;
use image::{ImageBuffer, Rgb};
use sdc_gui::model::bottom::{problems, Level, Problem};
use sdc_gui::model::meshes::clamp_evidence_calls;
use sdc_gui::model::AppModel;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(60);
const WALL: &str = "textures/a/wall.dds";
const AUTO: &str = "[defaults]\nmips = { edge = \"auto\" }\n";

fn rgb(root: &Path, rel: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(16, 16, |x, y| Rgb([(x * 16) as u8, (y * 16) as u8, 90]))
        .save(p)
        .unwrap();
}

/// A scan database where each `(texture, modes)` is slot 0 of one lighting shape per mode, whose `texture_clamp_mode` is
/// that mode (0 clamp both, 1 clamp U wrap V, 2 wrap U clamp V, 3 wrap both).
pub(crate) fn scan(db: &Path, textures: &[(&str, &[i64])]) {
    let s = modscan::store::Store::open(db).unwrap();
    let c = s.conn();
    let mut copy = 1;
    for (n, (tex, modes)) in textures.iter().enumerate() {
        let n = n as i64 + 1;
        c.execute(
            "INSERT INTO path(id, p) VALUES (?1, ?2)",
            rusqlite::params![n, tex],
        )
        .unwrap();
        c.execute(
            "INSERT INTO texset(id, n, t0) VALUES (?1, 1, ?1)",
            rusqlite::params![n],
        )
        .unwrap();
        c.execute(
            "INSERT INTO tex_use(tex_path_id, texset_id, slot) VALUES (?1, ?1, 0)",
            rusqlite::params![n],
        )
        .unwrap();
        for mode in *modes {
            copy += 1;
            c.execute(
                "INSERT INTO path(id, p) VALUES (?1, ?2)",
                rusqlite::params![1000 + copy, format!("meshes/m{copy}.nif")],
            )
            .unwrap();
            c.execute(
                "INSERT INTO origin(id, kind, name, root, priority, enabled) VALUES (?1, 1, ?2, ?2, ?1, 1)",
                rusqlite::params![copy, format!("mod{copy}")],
            )
            .unwrap();
            c.execute(
                "INSERT INTO nif_copy(id, path_id, origin_id, parse_status, is_derived) VALUES (?1, ?2, ?1, 0, 0)",
                rusqlite::params![copy, 1000 + copy],
            )
            .unwrap();
            c.execute(
                "INSERT INTO shape(copy_id, block, kind, shader_kind, shader_type, slsf2, texset_id, params) VALUES (?1, 0, 'BSTriShape', 1, 0, 0, ?2, ?3)",
                rusqlite::params![copy, n, format!("{{\"texture_clamp_mode\":{mode}}}")],
            )
            .unwrap();
        }
    }
}

struct Fx {
    _dir: tempfile::TempDir,
    root: PathBuf,
    db: PathBuf,
    m: AppModel,
}

/// A project of `a/wall.png` whose edge is `auto`, opened with no scan.
fn open(files: &[&str], sdc_toml: &str) -> Fx {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("textures");
    for f in files {
        rgb(&root, f);
    }
    std::fs::write(root.join("sdc.toml"), sdc_toml).unwrap();
    let m = support::opened_as_the_app(root.clone(), dir.path().join("export"));
    let db = dir.path().join("scan.db");
    Fx {
        _dir: dir,
        root,
        db,
        m,
    }
}

impl Fx {
    /// A scan finished: the read lands, the plan with the hint settles and the recorder runs.
    fn read_scan(&mut self) {
        self.m.scan_db = Some(self.db.clone());
        self.m.refresh_mesh_votes(false);
        assert!(self.m.wait_idle(WAIT), "planning did not finish");
    }

    fn edge(&self, key: &str) -> Option<serde_json::Value> {
        self.m
            .project
            .as_ref()
            .unwrap()
            .file_value(key, "mips.edge")
    }

    fn hints(&self) -> Vec<String> {
        self.m
            .request()
            .unwrap()
            .edge_evidence
            .into_keys()
            .collect()
    }

    /// Whether the Problems row names a recorded edge (a type recorded when the folder opened is not one).
    fn edge_row(&self) -> bool {
        self.row()
            .is_some_and(|r| r.detail.unwrap_or_default().contains("edge "))
    }

    fn row(&self) -> Option<Problem> {
        problems(&self.m)
            .iter()
            .find(|p| p.level == Level::Info && p.text.contains("set automatically"))
            .cloned()
    }
}

/// What `sdc convert` plans from the document's text with no scan.
fn cli_job(root: &Path, toml: &str) -> engine::policy::ResolvedJob {
    use engine::api::*;
    use engine::events::{new_batch_id, NullSink, Reporter};
    let mut req = BatchRequest::new(vec![root.to_path_buf()], root.join("../cli"), Target::Cs);
    req.recursive = true;
    req.project_config_inline = Some(ConfigFile::parse(toml, "sdc.toml").unwrap());
    let rep = Reporter::new(std::sync::Arc::new(NullSink), new_batch_id());
    let plan = Engine::new()
        .unwrap()
        .plan(req, &rep, &CancelToken::default())
        .unwrap();
    plan.jobs
        .into_iter()
        .find(|j| j.input.ends_with("wall.png"))
        .expect("the wall job")
}

#[test]
fn a_clamping_scan_is_recorded_into_files_and_the_cli_plans_it_from_the_project() {
    let mut f = open(&["a/wall.png"], AUTO);
    assert_eq!(f.edge("a/wall.png"), None);
    scan(&f.db, &[(WALL, &[0, 0])]);
    f.read_scan();
    assert_eq!(f.edge("a/wall.png"), Some(json!("clamp")));
    let job = f.m.item("a/wall.png").unwrap().job.clone().unwrap();
    assert_eq!(job.profile.mips.edge, MipEdge::Clamp);
    // The recorded value is explicit now: the output is no longer `auto`, so it qualifies for no key.
    assert!(f.hints().is_empty(), "{:?}", f.hints());
    // The row: a value, counted once, with its line and the paragraph, and nothing to undo.
    let row = f.row().expect("the row");
    assert_eq!(row.text, "1 value set automatically: wall.png");
    assert_eq!(row.fix, None);
    let detail = row.detail.expect("hover");
    assert!(detail.contains("wall.png: edge clamp"), "{detail}");
    assert!(
        detail.ends_with(
            "The meshes that use it decide this edge, so Tessalith recorded it. It stays until you set the file's edge back to auto."
        ),
        "{detail}"
    );
    // The CLI, which reads no scan, plans the recorded edge with no hint.
    let cli = cli_job(&f.root, &f.m.project.as_ref().unwrap().text());
    assert_eq!(cli.profile.mips.edge, MipEdge::Clamp);
    assert_eq!(cli.profile.edge_evidence, None);
}

#[test]
fn no_scan_or_no_row_sends_and_writes_nothing() {
    let mut f = open(&["a/wall.png"], AUTO);
    assert!(f.hints().is_empty());
    // No database at all.
    f.m.scan_db = None;
    f.m.refresh_mesh_votes(false);
    assert!(f.m.wait_idle(WAIT));
    assert_eq!((f.edge("a/wall.png"), f.hints()), (None, vec![]));
    // A database that knows another texture only.
    scan(&f.db, &[("textures/a/other.dds", &[0])]);
    f.read_scan();
    assert_eq!((f.edge("a/wall.png"), f.hints()), (None, vec![]));
    assert!(!f.edge_row());
}

/// Note PV: text in the file's entry that can't be used keeps the recorder out, so the plan is the CLI's, which reads no
/// scan. Catches a hint sent for an edge that is never written.
#[test]
fn an_entry_with_unusable_text_gets_no_edge() {
    let text = format!("{AUTO}\n[files.\"a/wall.png\"]\nsubtype = \"diffuse\"\nformt = 1 # mine\n");
    let mut f = open(&["a/wall.png"], &text);
    scan(&f.db, &[(WALL, &[0, 0])]);
    f.read_scan();
    assert!(f.hints().is_empty(), "{:?}", f.hints());
    assert_eq!(f.m.project.as_ref().unwrap().text(), text);
    let job = f.m.item("a/wall.png").unwrap().job.clone().unwrap();
    let cli = cli_job(&f.root, &text.replace("formt = 1 # mine\n", ""));
    assert_eq!(job.profile, cli.profile);
}

#[test]
fn evidence_a_project_cannot_say_is_not_sent_or_written() {
    // U clamps and V wraps, then the meshes disagree on both axes: neither fits one `mips.edge`.
    for modes in [&[1][..], &[0, 3][..], &[2, 3][..]] {
        let mut f = open(&["a/wall.png"], AUTO);
        scan(&f.db, &[(WALL, modes)]);
        f.read_scan();
        assert_eq!(f.edge("a/wall.png"), None, "{modes:?}");
        assert!(f.hints().is_empty(), "{modes:?}");
        let job = f.m.item("a/wall.png").unwrap().job.clone().unwrap();
        assert_eq!(job.profile.edge_evidence, None, "{modes:?}");
        assert!(!f.edge_row(), "{modes:?}");
    }
}

/// Note OR1: a poll that looks at a moved database lets go of it, so another window or program can replace it.
#[test]
fn a_poll_does_not_keep_the_scan_database_open() {
    let mut f = open(&["a/wall.png"], AUTO);
    scan(&f.db, &[(WALL, &[0])]);
    f.read_scan();
    // An incomplete checkpoint probes the store without starting workers that could also hold it.
    modscan::store::Store::open(&f.db)
        .unwrap()
        .conn()
        .execute("UPDATE origin SET enabled = 0", [])
        .unwrap();
    let file = std::fs::File::options().write(true).open(&f.db).unwrap();
    file.set_modified(std::time::UNIX_EPOCH).unwrap();
    drop(file);
    f.m.poll();
    std::fs::remove_file(&f.db).unwrap();
}

#[test]
fn a_recorded_edge_is_not_rewritten_and_setting_it_back_to_auto_decides_again() {
    let mut f = open(&["a/wall.png"], AUTO);
    scan(&f.db, &[(WALL, &[0])]);
    f.read_scan();
    assert_eq!(f.edge("a/wall.png"), Some(json!("clamp")));
    // The meshes change their mind: the file is no longer `auto`, so nothing changes.
    std::fs::remove_file(&f.db).unwrap();
    scan(&f.db, &[(WALL, &[3])]);
    f.read_scan();
    assert_eq!(f.edge("a/wall.png"), Some(json!("clamp")));
    assert!(f.hints().is_empty());
    // Back to `auto`: the plan's own read carries the key again and records the new verdict.
    f.m.set_field("a/wall.png", "mips.edge", json!("auto"));
    assert!(f.m.wait_idle(WAIT));
    assert_eq!(f.edge("a/wall.png"), Some(json!("wrap")));
    assert!(f.hints().is_empty());
}

#[test]
fn a_key_in_a_shared_files_table_gets_no_hint_and_plans_what_the_cli_plans() {
    // Two `[files]` tables spelled apart from the file's own name both match it: a write has no one table to go to.
    let mut f = open(
        &["a/wall.png"],
        &format!(
            "{AUTO}\n[files.\"A/wall.png\"]\nformat = \"bc7\"\n\n[files.\"a/WALL.png\"]\nformat = \"bc7\"\n"
        ),
    );
    scan(&f.db, &[(WALL, &[0])]);
    f.read_scan();
    // The verdict cannot be recorded there, so it is neither read nor sent, and the plan is the CLI's (the ratio).
    assert_eq!(f.edge("a/wall.png"), None);
    assert!(!f.edge_row());
    assert!(f.hints().is_empty());
    assert_eq!(clamp_evidence_calls(&f.db), Vec::<usize>::new());
    let gui = f.m.item("a/wall.png").unwrap().job.clone().unwrap();
    let cli = cli_job(&f.root, &f.m.project.as_ref().unwrap().text());
    assert_eq!(
        (gui.profile.mips.edge, gui.profile.edge_evidence),
        (MipEdge::Auto, None)
    );
    assert_eq!(
        (cli.profile.mips.edge, cli.profile.edge_evidence),
        (MipEdge::Auto, None)
    );
}

/// The fast re-plan keeps what the full plan keeps: an edit to another file re-plans only that file's set, and the
/// wall's job, whose shared tables keep its verdict from being recorded, stays unhinted.
#[test]
fn an_edit_elsewhere_leaves_an_unrecordable_job_unhinted() {
    let mut f = open(
        &["a/wall.png", "a/rock.png"],
        &format!(
            "{AUTO}\n[files.\"A/wall.png\"]\nformat = \"bc7\"\n\n[files.\"a/WALL.png\"]\nformat = \"bc7\"\n"
        ),
    );
    scan(&f.db, &[(WALL, &[0])]);
    f.read_scan();
    let hint = |f: &Fx| {
        f.m.item("a/wall.png")
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .profile
            .edge_evidence
    };
    assert!(hint(&f).is_none());
    f.m.set_field("a/rock.png", "format", json!("bc7"));
    assert!(f.m.wait_idle(WAIT));
    assert!(hint(&f).is_none());
    assert!(f.hints().is_empty());
}

#[test]
fn the_scan_read_asks_the_store_once_for_every_auto_output() {
    let mut f = open(&["a/wall.png", "a/rock.png", "a/slab.png"], AUTO);
    scan(
        &f.db,
        &[
            (WALL, &[0]),
            ("textures/a/rock.dds", &[3]),
            ("textures/a/slab.dds", &[1]),
        ],
    );
    f.read_scan();
    // One call per read, each holding the keys of every `auto` output: the plan that met the scan, the plan with the
    // hints (which settles and records), and the plan after the record, which asks for the one output still `auto`
    // (its evidence cannot be recorded). Never once per texture.
    assert_eq!(clamp_evidence_calls(&f.db), vec![3, 3, 1]);
    assert_eq!(f.edge("a/wall.png"), Some(json!("clamp")));
    assert_eq!(f.edge("a/rock.png"), Some(json!("wrap")));
    assert_eq!(f.edge("a/slab.png"), None);
}

/// Branch review #4: while the crash restore is the top step (its toast can still undo it) the recorder writes nothing
/// (Note FB5), so the plan request carries no edge hint and no mesh alpha either, and an export then plans what the
/// project holds. The same project opened plainly sends both (the control).
#[test]
fn a_crash_restore_on_top_sends_no_edge_or_mesh_alpha_hint() {
    let sent = |m: &AppModel| {
        let r = m.request().unwrap();
        (r.edge_evidence.len(), r.mesh_alpha.len())
    };
    let mut plain = open(&["a/wall.png"], AUTO);
    stub_evidence(&mut plain.m);
    assert_eq!(sent(&plain.m), (1, 1), "control");

    let (_f, mut m) = crash_restored();
    stub_evidence(&mut m);
    assert_eq!(sent(&m), (0, 0));
}

/// Branch review 2 #1: with the restore on top and mesh alpha held, the plan the request asks for must be the plan the
/// settled check compares against, so the replans end and Export is not refused as "the sets changed".
#[test]
fn a_crash_restore_on_top_with_mesh_alpha_still_lets_an_export_start() {
    let (_f, mut m) = crash_restored();
    stub_evidence(&mut m);
    m.replan();
    assert!(m.wait_idle(WAIT));
    m.export_clicked();
    assert!(
        !matches!(&m.dialog, Some(sdc_gui::model::Dialog::Error(e)) if e.contains("sets changed")),
        "{:?}",
        m.dialog
    );
}

fn stub_evidence(m: &mut AppModel) {
    m.edge_evidence = [(
        WALL.to_string(),
        engine::edge_evidence::EdgeEvidence {
            u_wrap: Some(false),
            v_wrap: Some(false),
        },
    )]
    .into();
    m.mesh_alpha = [(
        "textures/a/wall".to_string(),
        vec![engine::shader::MeshAlpha {
            blend: false,
            test: true,
            threshold: 100,
        }],
    )]
    .into();
}

/// A model of `a/wall.png` opened with the crash restore as its top undo step.
fn crash_restored() -> (Fx, AppModel) {
    let f = open(&["a/wall.png"], AUTO);
    let file = f.root.join("sdc.toml");
    std::fs::write(&file, format!("target = \"vanilla\"\n{AUTO}")).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(86_400))
        .unwrap();
    // Written as the panic hook writes it (indexed, Note LY).
    sdc_gui::crash_log::write_recovery_one(&file, &format!("target = \"cs\"\n{AUTO}")).unwrap();
    let mut m = AppModel::new(
        sdc_gui::settings::GuiSettings::default(),
        None,
        support::session(),
    );
    m.open_folder(f.root.clone());
    assert!(m.wait_idle(WAIT));
    assert_eq!(m.undo_label(), Some("Restore crash edits"), "premise");
    (f, m)
}

#[test]
fn a_project_with_no_auto_edge_reads_no_clamp_evidence() {
    let mut f = open(&["a/wall.png"], "");
    scan(&f.db, &[(WALL, &[0])]);
    f.read_scan();
    assert_eq!(clamp_evidence_calls(&f.db), Vec::<usize>::new());
    assert_eq!((f.edge("a/wall.png"), f.hints()), (None, vec![]));
}
