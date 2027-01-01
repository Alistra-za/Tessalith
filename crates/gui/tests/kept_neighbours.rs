//! Note PV: an edit takes out what it was asked to take out and nothing else, and one that can't be made writes nothing.
use crate::skipped_settings::{project, project_text, text_of};
use crate::support::{self, idle, ready_project};
use engine::config::{ResizeMode, Subtype, Target};
use sdc_gui::model::bulk::BulkOp;
use sdc_gui::model::presets::PresetsModel;
use sdc_gui::model::set_groups::GroupTarget;
use sdc_gui::model::AppModel;
use sdc_gui::sets_doc::SetsDoc;
use serde_json::json;
use std::path::Path;

/// `sdc.toml` after Save, as a new start of Tessalith reads it.
fn saved(m: &mut AppModel, dir: &Path) -> String {
    m.save().unwrap();
    let text = std::fs::read_to_string(dir.join("textures/sdc.toml")).unwrap();
    m.reload_documents();
    idle(m);
    assert_eq!(text_of(m), text, "reopened");
    text
}

/// Reset all settings takes the usable type and leaves the one that can't be used under the other spelling.
#[test]
fn reset_all_leaves_an_unusable_type_under_another_spelling() {
    let d = tempfile::tempdir().unwrap();
    let theirs = "[files.\"g/A.png\"]\nsubtype = \"Difuse\" # mine\n";
    let more = "\n[files.\"g/a.png\"]\nsubtype = \"diffuse\"\nmips.levels = 3\n\n[files.\"g/a_n.png\"]\nsubtype = \"normal\"\n";
    let mut m = project(d.path(), &format!("{theirs}{more}"));
    m.reset_all_settings(&["g/a.png".into()]);
    idle(&mut m);
    let text = saved(&mut m, d.path());
    assert!(text.contains(theirs), "{text}");
    assert!(!text.contains("mips.levels"), "{text}");
}

const FACES: [&str; 6] = ["px", "nx", "py", "ny", "pz", "nz"];

/// Six files of one cube with `text` as their `sdc.toml`.
fn cube(dir: &Path, text: &str) -> AppModel {
    let g = dir.join("textures/g");
    std::fs::create_dir_all(&g).unwrap();
    for (i, f) in FACES.iter().enumerate() {
        image::RgbImage::from_pixel(16, 16, image::Rgb([30 + 40 * i as u8, 20, 10]))
            .save(g.join(format!("chrome_e_{f}.png")))
            .unwrap();
    }
    std::fs::write(dir.join("textures/sdc.toml"), text).unwrap();
    let mut m = support::opened_as_the_app(dir.join("textures"), dir.join("export"));
    idle(&mut m);
    assert_eq!(text_of(&m), text, "opening writes nothing");
    assert!(is_cube(&m), "premise: a cube");
    m
}

const PX: &str = "g/chrome_e_px.png";

fn is_cube(m: &AppModel) -> bool {
    let job = m.item(PX).and_then(|i| i.job.as_ref());
    job.is_some_and(|j| j.cube.as_ref().is_some_and(|c| c.sources.len() == 6))
}

fn on_faces(m: &AppModel, field: &str) -> Vec<Option<serde_json::Value>> {
    let p = m.project.as_ref().unwrap();
    let of = |f: &&str| p.effective_value(&format!("g/chrome_e_{f}.png"), field);
    FACES.iter().map(of).collect()
}

/// The first face's new entry stands beside the one without an extension, which still sets the rest. Catches the other
/// faces losing what the new entry doesn't repeat, in a single edit and in a batch.
#[test]
fn a_cube_edit_that_makes_an_entry_takes_nothing_from_the_other_faces() {
    let own = "subtype = \"cubemap\"\nallow = [\"DIM-SMALL\"]\n";
    let rest = FACES[1..].iter();
    let rest = rest.map(|f| format!("\n[files.\"g/chrome_e_{f}.png\"]\n{own}"));
    let rest: String = rest.collect();
    for (table, field, v) in [("cubemap", "cubemap.yaw", 90), ("mips", "mips.levels", 3)] {
        let d = tempfile::tempdir().unwrap();
        let first = format!("[files.\"g/chrome_e_px\"]\n{table} = 5 # mine\n{own}");
        let mut m = cube(d.path(), &format!("{first}{rest}"));
        if table == "mips" {
            m.apply_bulk_edit(&[PX.into()], field, BulkOp::Set(json!(v)));
        } else {
            m.set_field(PX, field, json!(v));
        }
        idle(&mut m);
        assert_eq!(on_faces(&m, field), vec![Some(json!(v)); 6]);
        let now = saved(&mut m, d.path());
        assert!(now.contains(&first), "{now}");
        assert_eq!(now.matches(own).count(), 6, "{now}");
        assert!(is_cube(&m));

        m.clear_field(PX, field);
        idle(&mut m);
        assert_eq!(on_faces(&m, field), vec![None; 6], "{}", text_of(&m));
        assert_eq!(text_of(&m).matches(own).count(), 6, "{}", text_of(&m));
    }
}

/// Catches a face's value written to its first spelling while a later one decides, which splits the cube.
#[test]
fn a_cube_edit_goes_to_the_entry_that_decides_on_each_face() {
    let entry = |k: &str| format!("[files.\"g/{k}.png\"]\nsubtype = \"cubemap\"\n");
    let rest = FACES[2..].iter().chain(&FACES[..1]);
    let rest: String = rest.map(|f| entry(&format!("chrome_e_{f}"))).collect();
    let text = format!(
        "{}[files.\"g/Chrome_e_nx.png\"]\ncubemap.yaw = 0 # mine\n{rest}",
        entry("CHROME_e_nx")
    );
    let d = tempfile::tempdir().unwrap();
    let mut m = cube(d.path(), &text);
    m.set_field(PX, "cubemap.yaw", json!(90));
    idle(&mut m);
    assert_eq!(
        on_faces(&m, "cubemap.yaw"),
        vec![Some(json!(90)); 6],
        "{}",
        text_of(&m)
    );
    assert!(is_cube(&m), "{}", text_of(&m));
    assert!(text_of(&m).contains("cubemap.yaw = 90 # mine"));
    m.clear_field(PX, "cubemap.yaw");
    idle(&mut m);
    assert_eq!(
        on_faces(&m, "cubemap.yaw"),
        vec![None; 6],
        "{}",
        text_of(&m)
    );
}

/// Catches an edit of one group that writes the others anew, or drops a table it can't read as a group.
#[test]
fn an_edit_of_one_group_leaves_the_others_as_they_are() {
    let rest = concat!(
        "[[groups]] # second\nname = \"B\"\nsets = [\n  \"g/b\", # b\n  7, # odd\n]\n",
        "excluded = false # include this in release builds\n\n",
        "[[groups]]\n# no name yet\nsets = [\"g/x\"]\n\n",
        "[[groups]]\nname = \"b\"\nsets = [\"g/y\"] # the same name\n\n",
        "[[groups]]\nname = \"C\"\nsets = 5 # mine\nexcluded = \"no\" # mine\n\n",
        "[[groups]]\nname = \"D\"\nsets = [] # none yet\n"
    );
    let first = "[[groups]]\nname = \"A\"\nsets = [\"g/a\"]\n\n";
    type Edit = fn(&mut AppModel) -> Result<(), String>;
    let edits: [(&str, Edit); 5] = [
        ("rename", |m| m.rename_group("A", "Armor")),
        ("exclude", |m| m.set_group_excluded("A", true)),
        ("ungroup", |m| m.ungroup("A")),
        ("empty", |m| {
            m.move_to_group(&["g/a".into()], GroupTarget::None)
        }),
        ("add", |m| {
            m.move_to_group(&["g/z".into()], GroupTarget::Existing("A".into()))
        }),
    ];
    for (what, edit) in edits {
        let d = tempfile::tempdir().unwrap();
        let mut m = ready_project(d.path(), &["a"]);
        let file = d.path().join("textures/sdc-project.toml");
        std::fs::write(&file, format!("{first}{rest}")).unwrap();
        m.reload_documents();
        idle(&mut m);
        let before = m.sets_doc.as_ref().unwrap().text();
        assert!(before.contains(rest), "premise: {before}");
        edit(&mut m).unwrap();
        idle(&mut m);
        m.save().unwrap();
        let now = std::fs::read_to_string(&file).unwrap();
        assert_ne!(now, before, "{what}");
        assert!(now.contains(rest), "{what}\n{now}");
    }
}

/// The group an edit is for keeps what the edit isn't about, and a new one stands behind the others.
#[test]
fn a_changed_group_keeps_its_other_settings() {
    let d = tempfile::tempdir().unwrap();
    let mut doc = SetsDoc::open(d.path());
    let b = "[[groups]]\nname = \"B\"\nsets = [\n  \"g/b\", # b\n  7, # odd\n  \"g/c\",\n]\nexcluded = false # mine\n";
    doc.restore(b);
    doc.move_to_group(&["g/c".into()], &GroupTarget::New("N".into()));
    let text = doc.text();
    for kept in ["\"g/b\", # b\n", "7, # odd\n", "excluded = false # mine\n"] {
        assert_eq!(text.matches(kept).count(), 1, "{kept}{text}");
    }
    assert_eq!(doc.groups()[0].sets, ["g/b"]);
    assert_eq!(doc.groups()[1].sets, ["g/c"]);
    // The last set it reads leaves, and the group with it.
    doc.move_to_group(&["g/b".into()], &GroupTarget::Existing("N".into()));
    assert_eq!(doc.groups().len(), 1, "{}", doc.text());

    // Text in the place of the groups is no list to add one to (Note RS3).
    let text = "groups = \"A\" # mine\n";
    let mut m = ready_project(d.path(), &["a"]);
    std::fs::write(d.path().join("textures/sdc-project.toml"), text).unwrap();
    m.reload_documents();
    idle(&mut m);
    let before = m.sets_doc.as_ref().unwrap().text();
    let why = m.move_to_group(&["g/a".into()], GroupTarget::New("N".into()));
    assert!(why.unwrap_err().contains("\"groups\""));
    assert_eq!(m.sets_doc.as_ref().unwrap().text(), before);

    // A set that is listed again leaves every list when it leaves its group, and only then.
    let again = "[[groups]]\nname = \"A\"\nsets = [\"g/a\", \"g/d\"]\n[[groups]]\nname = \"B\"\nsets = [\n  \"g/a\", # again\n  \"g/b\", # b\n]\n";
    doc.restore(again);
    doc.move_to_group(&["g/d".into()], &GroupTarget::None);
    assert_eq!(doc.text(), again.replace(", \"g/d\"", ""));
    doc.move_to_group(&["g/a".into()], &GroupTarget::None);
    assert_eq!(doc.groups().len(), 1, "{}", doc.text());
    assert_eq!(doc.groups()[0].sets, ["g/b"], "{}", doc.text());
}

/// Catches Stop clearing the file's own value and then finding that another entry keeps the re-encoding on.
#[test]
fn stop_reencoding_is_refused_before_it_writes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let own = "[files.\"A.dds\"]\nsubtype = \"diffuse\"\nreencode = false # mine\n";
    let stem = "\n[files.a]\nreencode = true\n";
    let blocked = format!("[files]\n\"a.dds\" = 5\n\n{own}{stem}");
    project_text(&mut m, d.path(), &blocked);
    let key = ["A.dds".to_string()];
    let (before, steps) = (text_of(&m), m.history.undo.len());
    assert!(m.reencode_on("A.dds"), "premise");
    m.messages.clear();
    m.set_reencode(&key, false);
    assert_eq!((text_of(&m), m.history.undo.len()), (before, steps));
    let said: String = m.messages.entries().map(|e| e.text.clone()).collect();
    assert!(said.contains("\"files.a.dds\""), "{said}");

    // With a place for it, the false goes there, and nothing else changes.
    project_text(&mut m, d.path(), &format!("{own}{stem}"));
    m.set_reencode(&key, false);
    assert!(!m.reencode_on("A.dds"), "{}", text_of(&m));
    let now = saved(&mut m, d.path());
    assert!(
        now.contains(stem) && now.contains("subtype = \"diffuse\""),
        "{now}"
    );

    // A true of its own that the false replaces keeps its line.
    let on = "[files.\"a.dds\"]\nreencode = true # mine\n";
    project_text(&mut m, d.path(), &format!("{on}{stem}"));
    m.set_reencode(&key, false);
    let want = format!("{}{stem}", on.replace("true", "false"));
    assert!(text_of(&m).starts_with(&want), "{}", text_of(&m));
}

/// Catches the comment above the first element copied onto the one that moves in front of it.
#[test]
fn an_element_moved_off_a_shared_line_takes_no_comment_along() {
    let d = tempfile::tempdir().unwrap();
    let mut doc = SetsDoc::open(d.path());
    doc.restore("[project]\norder = [\n  # belongs to a\n  \"a\", \"b\",\n]\n");
    doc.set_order(&["b".into(), "a".into()]);
    assert_eq!(
        doc.text(),
        "[project]\norder = [\n  \"b\",\n  # belongs to a\n  \"a\",\n]\n"
    );
    // An element that is no text stays when the others are put in order.
    doc.restore("[project]\norder = [\n  \"a\", # a\n  7, # odd\n  \"b\", # b\n]\n");
    doc.set_order(&["b".into(), "a".into()]);
    let text = doc.text();
    for note in ["\"a\", # a\n", "7, # odd\n", "\"b\", # b\n"] {
        assert_eq!(text.matches(note).count(), 1, "{note}{text}");
    }
    assert_eq!(doc.order(), ["b", "a"]);
}

/// TOML values no setting has.
const ODD: [&str; 11] = [
    "nan",
    "-nan",
    "inf",
    "-0.0",
    "1979-05-27",
    "07:32:00",
    "1979-05-27T07:32:00Z",
    "[1, \"a\", nan, { x = nan }]",
    "{ x = nan }",
    "[]",
    "99999999999",
];

/// Every edit of a preset file that holds them, through Save and reopen. Catches a value unequal to itself taken for an
/// edited one, a rule that is no table read as one, and an edit that drops the text.
#[test]
fn a_preset_with_odd_values_can_be_edited() {
    let head = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n";
    let rule =
        "{ match = { suffix = \"d\" }, subtype = \"diffuse\", overrides = { resize = \"half\" } }";
    let mut opened = 0;
    for odd in ODD {
        for body in [
            format!("rules = [{odd}] # mine\n"),
            format!("rules = [\n  {rule},\n  {odd}, # mine\n  {odd},\n]\n"),
            format!("rules = [\n  {odd}, # mine\n  {rule},\n]\n"),
            format!("rules = [{{ match = {odd}, overrides = {odd} }}, {rule}] # mine\n"),
            format!("rules = [{{ match = {{ suffix = \"n\" }}, overrides = {odd} }}] # mine\n"),
            format!("shiny = {odd} # mine\n[subtypes.diffuse]\nresize = {odd}\nglow = {odd}\n"),
            format!("[subtypes]\ndiffuse = {odd} # mine\nnormal = {odd}\n"),
            format!("[subtypes.diffuse]\nencoder = {odd} # mine\ncolor = {odd}\nalpha = {odd}\n"),
            format!("[suffix_aliases]\nrock = {odd} # mine\n"),
        ] {
            let d = tempfile::tempdir().unwrap();
            let file = d.path().join("mine.toml");
            let text = format!("{head}{body}");
            std::fs::write(&file, &text).unwrap();
            let open = || {
                let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
                pm.select("mine");
                (pm.id() == "mine").then_some(pm)
            };
            let Some(mut pm) = open() else { continue };
            opened += 1;
            assert!(!pm.dirty(), "{text}");
            assert_eq!(pm.toml_text(), text);
            pm.set_field(Subtype::Rmaos, "mips.levels", json!(5));
            pm.set_branch_field(Subtype::Diffuse, "d", "resize", json!("quarter"));
            pm.set_branch_field(Subtype::Normal, "n", "mips.levels", json!(2));
            assert!(pm.toml_text().contains("# mine"), "{}", pm.toml_text());
            if pm.status().is_ok() {
                pm.save().unwrap();
                let now = std::fs::read_to_string(&file).unwrap();
                assert!(now.contains("# mine"), "{now}");
                pm = open().expect("reopened");
                assert!(!pm.dirty(), "{now}");
                let row = pm.row(Subtype::Diffuse).unwrap();
                let branch = row.branches.iter().find(|b| b.suffix == "d").unwrap();
                let half = branch.profile.as_ref().unwrap().resize;
                assert_eq!(half, ResizeMode::Quarter, "{now}");
            }
            pm.clear_branch_field(Subtype::Diffuse, "d", "resize");
            pm.clear_field(Subtype::Rmaos, "mips.levels");
            pm.reset_all();
            let _ = pm.toml_text();
            pm.revert();
            assert!(!pm.dirty());
        }
    }
    assert!(opened > 60, "premise: {opened} opened");
}

/// The same in both project files: every edit that goes through the documents.
#[test]
fn a_project_with_odd_values_can_be_edited() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let root = d.path().join("textures");
    let mut opened = 0;
    for odd in ODD {
        let toml = format!(
            "shiny = {odd} # mine\n[export]\nglow = {odd}\nskip = [\n  {odd}, # mine\n]\n\
             [files.\"g/a.png\"]\nsubtype = \"diffuse\"\nmips = {odd} # mine\nglow = {odd}\n\
             allow = [\n  {odd}, # mine\n]\n[files.\"g/A.png\"]\nformat = {odd} # mine\n[files]\n\"g/b.png\" = {odd} # mine\n"
        );
        let sets = format!(
            "shiny = {odd} # mine\n[project]\nglow = {odd} # mine\norder = [\n  \"g/a\",\n  {odd}, # mine\n]\nno_set = [\n  {odd}, # mine\n]\n\
             intended = [\n  {odd}, # mine\n]\nauto_type = {odd}\nauto_pbr = {odd}\n[[groups]]\nname = \"A\"\nsets = [\n  \"g/a\",\n  {odd}, # mine\n]\nexcluded = {odd} # mine\n\
             [[groups]]\nname = {odd} # mine\n[[sets]]\nid = \"g/a\"\nshader = {odd} # mine\nglow = {odd} # mine\nadd = [\n  {odd}, # mine\n]\n"
        );
        std::fs::write(root.join("sdc.toml"), &toml).unwrap();
        std::fs::write(root.join("sdc-project.toml"), &sets).unwrap();
        m.reload_documents();
        idle(&mut m);
        if m.toml_unusable() || m.sets_doc.as_ref().unwrap().read_only() {
            continue;
        }
        opened += 1;
        let docs = |m: &AppModel| (text_of(m), m.sets_doc.as_ref().unwrap().text());
        let before = docs(&m);
        assert!(before.0.contains("[files.\"g/a.png\"]") && before.1.contains("name = \"A\""));
        let key = ["g/a.png".to_string()];
        m.set_field(&key[0], "resize", json!("half"));
        m.set_field(&key[0], "mips.levels", json!(3));
        m.apply_bulk_edit(&key, "alpha.threshold", BulkOp::Set(json!(90)));
        m.set_shader("g/a", Some(engine::shader::Shader::Glow.into()));
        idle(&mut m);
        m.set_shader("g/a", None);
        m.rename_group("A", "B").unwrap();
        m.move_to_group(&["g/z".into()], GroupTarget::Existing("B".into()))
            .unwrap();
        m.set_reencode(&key, true);
        m.set_reencode(&key, false);
        m.reset_all_settings(&key);
        idle(&mut m);
        while !m.history.undo.is_empty() {
            m.undo();
        }
        idle(&mut m);
        assert_eq!(docs(&m), before);
        m.rename_group("A", "B").unwrap();
        m.save().unwrap();
        let now = std::fs::read_to_string(root.join("sdc-project.toml")).unwrap();
        assert_eq!(now, before.1.replace("name = \"A\"", "name = \"B\""));
    }
    assert!(opened > 6, "premise: {opened} opened");
}

/// Guard A set in the first face's two entries, once under each name. Catches a snapshot that reads the names as two
/// settings, so the other faces keep the old value or get both names.
#[test]
fn guard_a_reaches_the_other_faces_under_either_name() {
    let head = "subtype = \"cubemap\"\nformat = \"bc7\"\ncolor.tag = \"unorm\"\n";
    const A: &str = "alpha.exact_opaque";
    const ALIAS: &str = "encoder.channel_guard.a";
    for name in [A, ALIAS] {
        let d = tempfile::tempdir().unwrap();
        let rest = FACES[1..].iter();
        let rest = rest.map(|f| {
            format!("\n[files.\"g/chrome_e_{f}.png\"]\n{head}{name} = false\nmips.levels = 3\n")
        });
        let text = format!(
            "[files.\"g/chrome_e_px\"]\n{A} = true\n\n[files.\"g/chrome_e_px.png\"]\n{head}{ALIAS} = false\nmips.levels = 3\n{}",
            rest.collect::<String>()
        );
        let mut m = cube(d.path(), &text);
        assert_eq!(on_faces(&m, A), vec![Some(json!(false)); 6], "premise");
        m.set_field(PX, A, json!(true));
        idle(&mut m);
        assert_eq!(on_faces(&m, A), vec![Some(json!(true)); 6], "{name}");
        let now = saved(&mut m, d.path());
        assert!(!now.contains(ALIAS) && !m.toml_unusable(), "{now}");
        assert!(is_cube(&m), "{now}");
        m.clear_field(PX, A);
        idle(&mut m);
        // The entry without the extension decides for the first face again.
        assert_eq!(on_faces(&m, A), vec![Some(json!(true)); 6], "{name}");
        assert_eq!(text_of(&m).matches("mips.levels = 3").count(), 6);
    }
}

fn rock(dir: &Path, sets: &str) -> AppModel {
    let root = dir.join("textures");
    std::fs::create_dir_all(root.join("m")).unwrap();
    for (name, c) in [("rock", [120, 90, 90]), ("rock_n", [128, 128, 255])] {
        image::RgbImage::from_pixel(16, 16, image::Rgb(c))
            .save(root.join(format!("m/{name}.png")))
            .unwrap();
    }
    let entry = |k: &str| format!("[files.\"m/{k}.png\"]\nsubtype = \"pbr_albedo\"\n");
    let toml = format!("{}{}", entry("ROCK"), entry("Rock"));
    std::fs::write(root.join("sdc.toml"), toml).unwrap();
    std::fs::write(root.join("sdc-project.toml"), sets).unwrap();
    let mut m = support::opened_as_the_app(root, dir.join("export"));
    idle(&mut m);
    m
}

/// The two tables of the types from before are apart. Catches a pick that takes out or writes over one that can't be used,
/// and one that changes the shader or the type and has nowhere to keep the old one.
#[test]
fn a_shader_pick_leaves_a_record_table_it_cannot_read() {
    use engine::shader::Shader;
    let docs = |m: &AppModel| (text_of(m), m.sets_doc.as_ref().unwrap().text());
    let refused = |m: &mut AppModel, s: Shader, key: &str| {
        let before = docs(m);
        let steps = m.history.undo.len();
        m.messages.clear();
        m.set_shader("m/rock", Some(s.into()));
        assert_eq!((docs(m), m.history.undo.len()), (before, steps), "{s:?}");
        let said: String = m.messages.entries().map(|e| e.text.clone()).collect();
        assert!(
            said.contains(&format!("\"project.{key}\" in sdc-project.toml")),
            "{said}"
        );
    };
    let d = tempfile::tempdir().unwrap();
    let theirs = "auto_skin = 7 # keep this\n";
    let mut m = rock(d.path(), &format!("[project]\n{theirs}"));
    refused(&mut m, Shader::AdvancedSkin, "auto_skin");
    m.set_shader("m/rock", Some(Shader::Glow.into()));
    idle(&mut m);
    m.save().unwrap();
    let file = d.path().join("textures/sdc-project.toml");
    let now = std::fs::read_to_string(&file).unwrap();
    assert!(
        now.contains(theirs) && now.contains("auto_type = {"),
        "{now}"
    );
    m.set_shader("m/rock", None);
    idle(&mut m);
    m.save().unwrap();
    let now = std::fs::read_to_string(&file).unwrap();
    assert!(now.contains(theirs) && !now.contains("auto_type"), "{now}");

    let d = tempfile::tempdir().unwrap();
    let mut m = rock(d.path(), "[project]\nauto_type = 7 # keep this\n");
    refused(&mut m, Shader::Glow, "auto_type");
    // No type to write, but an entry for it: what 3.6 listed is a record from now on.
    let d = tempfile::tempdir().unwrap();
    let sets = "[project]\nauto_type = 7 # keep this\nauto_pbr = [\"m/rock.png\"]\n[[sets]]\nid = \"m/rock\"\nshader = \"pbr\"\n";
    let mut m = rock(d.path(), sets);
    refused(&mut m, Shader::PbrGrass, "auto_type");
}

/// Catches a type change that looks through every record of a shader pick for a texture that has none.
#[test]
fn a_bulk_type_change_does_not_look_through_the_records() {
    use sdc_gui::model::{hot_calls, Hot};
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a", "u"]);
    let record = |i| format!("\"x/{i}.png\" = {{ now = \"diffuse\", before = \"pbr_albedo\" }}");
    let records: Vec<_> = (0..5000).map(record).collect();
    let sets = format!("[project]\nauto_type = {{ {} }}\n", records.join(", "));
    std::fs::write(d.path().join("textures/sdc-project.toml"), sets).unwrap();
    m.reload_documents();
    idle(&mut m);
    let keys = ["g/a.png".to_string(), "g/u.png".into()];
    let before = hot_calls(Hot::RecordVisits);
    m.apply_bulk_edit(&keys, "subtype", BulkOp::Set(json!("landscape_diffuse")));
    assert_eq!(
        text_of(&m).matches("landscape_diffuse").count(),
        2,
        "{}",
        text_of(&m)
    );
    assert_eq!(hot_calls(Hot::RecordVisits) - before, 0);
    assert_eq!(m.sets_doc.as_ref().unwrap().auto_skin().len(), 5000);
}

/// The same for one entry of those tables. Catches an automatic clean-up that takes out an entry it can't read, and a
/// pick that stores its own over one or beside one that hides it.
#[test]
fn a_shader_pick_leaves_an_entry_it_cannot_read() {
    use engine::shader::Shader;
    let docs = |m: &AppModel| (text_of(m), m.sets_doc.as_ref().unwrap().text());
    let entry =
        |table: &str, v: &str| format!("{table} = {{ \"m/rock.png\" = {v} }} # keep this\n");
    for (table, v) in [
        ("auto_type", "7"),
        ("auto_type", "{ now = \"custom\", before = \"diffuse\" }"),
        ("auto_skin", "7"),
        ("auto_skin", "\"custom\""),
    ] {
        let d = tempfile::tempdir().unwrap();
        let theirs = entry(table, v);
        let mut m = rock(d.path(), &format!("[project]\n{theirs}"));
        for s in [Shader::Glow, Shader::AdvancedSkin] {
            let before = docs(&m);
            let steps = m.history.undo.len();
            m.messages.clear();
            m.set_shader("m/rock", Some(s.into()));
            assert_eq!((docs(&m), m.history.undo.len()), (before, steps), "{s:?}");
            let said: String = m.messages.entries().map(|e| e.text.clone()).collect();
            let place = format!("\"project.{table}.m/rock.png\" in sdc-project.toml");
            assert!(said.contains(&place), "{said}");
        }
        let key = ["m/rock.png".to_string()];
        for st in ["glow", "diffuse"] {
            m.apply_bulk_edit(&key, "subtype", BulkOp::Set(json!(st)));
            idle(&mut m);
            assert!(docs(&m).1.contains(&theirs), "{st}: {}", docs(&m).1);
        }
        m.set_shader("m/rock", None);
        idle(&mut m);
        assert!(docs(&m).1.contains(&theirs), "{}", docs(&m).1);
    }
}
