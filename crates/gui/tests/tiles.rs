//! Note RJ: what a tile of the Textures column shows for a file that can't be read, and for a name wider than the tile.
use crate::support;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use sdc_gui::model::bottom::{problems, At, Level};
use sdc_gui::model::items::ItemStatus;
use sdc_gui::model::set_groups::GroupTarget;
use sdc_gui::model::AppModel;
use std::path::Path;
use support::*;

/// `textures/clutter` with these good files (`_n` ones flat normals), and these that are no image.
fn folder(dir: &Path, good: &[&str], broken: &[&str]) -> AppModel {
    let c = dir.join("textures/clutter");
    std::fs::create_dir_all(&c).unwrap();
    for n in good {
        if n.ends_with("_n.png") {
            flat(&c.join(n));
        } else {
            colour(&c.join(n), 90);
        }
    }
    for n in broken {
        std::fs::write(c.join(n), b"not a png").unwrap();
    }
    opened_as_the_app(dir.join("textures"), dir.join("export"))
}

fn harness(m: AppModel) -> Harness<'static, AppModel> {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1280.0, 800.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run_steps(4);
    h
}

/// The maps the Problems rows of the set `clutter/<stem>` call missing.
fn missing(m: &AppModel, stem: &str) -> Vec<String> {
    let id = format!("clutter/{stem}");
    problems(m)
        .iter()
        .filter(|p| matches!(&p.at, At::Set { id: i, .. } if *i == id))
        .filter_map(|p| {
            Some(
                p.text
                    .split_once(" needs ")?
                    .1
                    .split_once(';')?
                    .0
                    .to_string(),
            )
        })
        .collect()
}

/// Note RJ4: the tile of a file that can't be read says so in its picture's place. Catches words on every failed or
/// pictureless tile, and a tile told only by its red border.
#[test]
fn an_unreadable_file_says_so_on_its_tile() {
    let d = tempfile::tempdir().unwrap();
    let m = folder(d.path(), &["wall.png", "wall_n.png"], &["broken.png"]);
    assert!(matches!(
        m.item("clutter/broken.png").unwrap().status,
        ItemStatus::Failed(_)
    ));
    let h = harness(m);
    let name = h.get_by_label("broken.png").rect();
    // The picture's box is above the name, as wide as the tile.
    let size = h.state().prefs.tile;
    let of = |name: eframe::egui::Rect| {
        eframe::egui::Rect::from_min_max(
            eframe::egui::pos2(name.center().x - size / 2.0, name.min.y - size),
            eframe::egui::pos2(name.center().x + size / 2.0, name.min.y),
        )
    };
    let text = painted_in(&h, of(name));
    assert!(
        text.contains('⚠') && text.contains("Can't read"),
        "{text:?}"
    );
    let good = painted_in(&h, of(h.get_by_label("wall.png").rect()));
    assert!(!good.contains("Can't read"), "{good:?}");
}

/// Note RJ4: the set doesn't also call the map missing that the unreadable file is; a map with no file in the set is
/// still missing, and the file's own row still blocks. Catches a filter that drops every missing map of such a set, one
/// that knows only the diffuse, and one that drops the file's own row.
#[test]
fn an_unreadable_file_is_not_also_a_missing_map() {
    let d = tempfile::tempdir().unwrap();
    let m = folder(
        d.path(),
        &["wall.png", "door_n.png", "plain.png"],
        &[
            "wall_n.png",
            "door.png",
            "both.png",
            "both_n.png",
            "lone.png",
        ],
    );
    assert_eq!(missing(&m, "wall"), [""; 0], "its _n is there, unreadable");
    assert_eq!(
        missing(&m, "door"),
        [""; 0],
        "its diffuse is there, unreadable"
    );
    assert_eq!(missing(&m, "both"), [""; 0]);
    assert_eq!(missing(&m, "lone"), ["_n"], "no _n is in the set");
    assert_eq!(missing(&m, "plain"), ["_n"], "every file reads");
    for f in ["wall_n", "door", "both", "both_n", "lone"] {
        let key = format!("clutter/{f}.png");
        let own: Vec<_> = problems(&m)
            .iter()
            .filter(|p| p.at == At::Texture(key.clone()))
            .cloned()
            .collect();
        assert_eq!(own.len(), 1, "{key}: {own:?}");
        assert!(own[0].level == Level::Blocks && own[0].text.starts_with("Failed: "));
    }
}

/// Note RJ5: a name wider than its tile is cut in the middle, so its suffix and extension show; the whole name stays
/// the label's name. Catches a cut at the end, and a cut that drops the start.
#[test]
fn a_long_name_keeps_its_suffix_and_extension_on_the_tile() {
    let d = tempfile::tempdir().unwrap();
    let (a, b) = (
        "scan_0001_baked_from_highpoly_zbrush_export.png",
        "scan_0001_baked_from_highpoly_zbrush_export_n.png",
    );
    let mut h = harness(folder(d.path(), &[a, b, "wall.png"], &[]));
    for (name, end) in [(a, "port.png"), (b, "_n.png")] {
        let r = h.get_by_label(name).rect();
        let text = painted_in(&h, r);
        assert!(
            text.starts_with("scan") && text.contains('…') && text.ends_with(end),
            "{name}: {text:?}"
        );
        assert!(r.width() <= h.state().prefs.tile + 0.5, "{r:?}");
    }
    assert_eq!(
        painted_in(&h, h.get_by_label("wall.png").rect()),
        "wall.png"
    );
    h.get_by_label(b).hover();
    h.run_steps(4);
    assert!(
        h.query_all_by_label_contains(&format!("clutter/{b}"))
            .next()
            .is_some(),
        "the hover has the whole name"
    );
}

/// Note RJ4: which map an unreadable file is follows the engine's slot assignment: a Multilayer set's `_i` is its inner
/// layer, though its sub-type is Diffuse, so the diffuse that isn't there is still missing. Catches a match on the
/// sub-type alone.
#[test]
fn an_unreadable_inner_layer_is_not_the_missing_diffuse() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("sdc-project.toml"),
        "schema_version = 1\n[[sets]]\nid = \"clutter/glass\"\nshader = \"multilayer\"\n",
    )
    .unwrap();
    let m = folder(d.path(), &["glass_n.png"], &["glass_i.png"]);
    assert_eq!(missing(&m, "glass"), ["diffuse"]);
}

/// Note RJ5: two long names with one base stay apart by their suffix, whole where it fits and cut inside itself where
/// it doesn't. Catches a tail of a fixed length, the same for both.
#[test]
fn two_long_suffixes_stay_apart_on_the_tiles() {
    let d = tempfile::tempdir().unwrap();
    let base = "scan_0001_baked_from_highpoly";
    let names: Vec<String> = [
        (base, "normalmaterial"),
        (base, "heightmaterial"),
        (base, "normalmaterialfromsubstancepainter"),
        (base, "heightmaterialfromsubstancepainter"),
        // A base of one letter has nothing to cut.
        ("a", "materialfromsubstancepainternormal"),
        ("a", "materialfromsubstancepainterheight"),
    ]
    .iter()
    .map(|(b, s)| format!("{b}_{s}.png"))
    .collect();
    let files: Vec<&str> = names.iter().map(String::as_str).collect();
    let h = harness(folder(d.path(), &files, &[]));
    let shown: Vec<String> = names
        .iter()
        .map(|n| {
            let r = h.get_by_label(n).rect();
            assert!(r.width() <= h.state().prefs.tile + 0.5, "{n}: {r:?}");
            painted_in(&h, r)
        })
        .collect();
    assert!(shown[0].ends_with("_normalmaterial.png"), "{shown:?}");
    assert!(shown[1].ends_with("_heightmaterial.png"), "{shown:?}");
    assert!(shown[..4].iter().all(|s| s.starts_with('s')), "{shown:?}");
    assert!(shown[4..].iter().all(|s| s.starts_with("a_")), "{shown:?}");
    assert!(shown.iter().all(|s| s.ends_with(".png")), "{shown:?}");
    let apart: std::collections::BTreeSet<_> = shown.iter().collect();
    assert_eq!(apart.len(), 6, "{shown:?}");
}

/// The card of set `i` of `support::many_sets`, whole inside the Sets column's view.
fn card_shown(h: &Harness<'static, AppModel>, i: usize) -> bool {
    let at = format!(", position {} of ", i + 1);
    let r = h
        .query_all_by_label_contains(&at)
        .next()
        .expect("a card or its stand-in")
        .rect();
    in_sets_column(h, r) && r.min.y > 60.0 && r.max.y < 800.0
}

/// T44 (Note HP5): both **Clear filter** buttons do what any other filter change does: the open set is scrolled to, and
/// with none open, or the open one in a folded group (which stays folded, HF6), the list starts at its top. Catches the
/// cards that matched before kept at the top of the view.
#[test]
fn clear_filter_scrolls_to_the_open_set_or_the_top() {
    let d = tempfile::tempdir().unwrap();
    // The search, the set that is open, whether its group is folded, and the set that must show afterwards.
    let cases = [
        ("leaf004", Some(10), false, 10),
        ("leaf004", Some(80), false, 80),
        ("zzz", Some(80), false, 80),
        ("zzz", None, false, 0),
        ("leaf006", Some(10), true, 0),
        ("zzz", Some(10), true, 0),
    ];
    for (search, open, folded, shows) in cases {
        let mut m = many_sets(d.path(), 100);
        if let Some(i) = open.filter(|_| folded) {
            let id = sdc_gui::model::sets::views(&m)[i].id.clone();
            m.move_to_group(&[id], GroupTarget::New("G".into()))
                .unwrap();
            m.set_group_collapsed("G", true);
        }
        match open {
            Some(i) => {
                let key = sdc_gui::model::sets::views(&m)[i].key.clone();
                m.select_set(&key);
            }
            None => m.selection = sdc_gui::model::Selection::None,
        }
        m.sets_filter.search = search.into();
        let mut h = harness(m);
        h.run();
        assert_eq!(h.state().visible_sets().is_empty(), search == "zzz");
        h.get_by_label("Clear filter").click();
        h.run();
        assert!(!h.state().sets_filter_active(), "premise");
        assert!(card_shown(&h, shows), "{search}, {open:?}");
        let views = sdc_gui::model::sets::views(h.state()).len();
        let held = h.state().group_collapsed("G");
        assert_eq!((views, held), (100, folded), "{search}, {open:?}");
    }
}

/// L25: what a set card costs a frame grows with its members, not with their square. Catches a tile that walks every
/// member for its own letters.
#[test]
fn a_card_walks_its_members_as_often_for_200_as_for_100() {
    use sdc_gui::model::{hot_calls, Hot};
    let walks = |n: usize| {
        let d = tempfile::tempdir().unwrap();
        let mut m = folder(d.path(), &["wall.png", "wall_n.png"], &[]);
        let i = m.sets.iter().position(|s| s.key.ends_with("wall")).unwrap();
        // Members no slot holds: a second file of a kind is a plain tile with its letters.
        let first = m.item("clutter/wall.png").unwrap().clone();
        let mut items = m.items.clone();
        for k in 0..n {
            let mut copy = first.clone();
            copy.key = format!("clutter/wall_x{k}.png");
            copy.name = format!("wall_x{k}.png");
            m.sets[i].members.push(copy.key.clone());
            items.push(copy);
        }
        m.items = items;
        m.invalidate_views();
        let mut h = harness(m);
        assert!(h.query_all_by_label_contains("wall_x99.png").count() > 0);
        let before = hot_calls(Hot::TailWalks);
        h.step();
        hot_calls(Hot::TailWalks) - before
    };
    let (small, large) = (walks(100), walks(200));
    assert!((1..=4).contains(&small), "{small} walks a frame");
    assert_eq!(small, large);
}
