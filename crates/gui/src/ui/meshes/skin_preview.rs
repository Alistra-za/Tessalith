//! The Advanced Skin card (Note GN) under a FaceGen (4) or FaceGen RGB tint (5) shape's card: RFAOS and wetness map
//! picks (Auto / a mod list or project texture) and a wet amount slider, for the 3D preview only.
use crate::model::known_paths::filter_indices;
use crate::model::meshes::skin_preview::{
    project_cut_hint, SkinMap, SkinPick, PROJECT_KEY, PROJECT_LIMIT,
};
use crate::model::meshes::MeshesModel;
use crate::ui::path_picker;
use eframe::egui;
use modscan::store::ShapeView;
use std::sync::Arc;

/// What the card asks for this frame.
pub enum SkinAct {
    Pick(SkinMap, Option<SkinPick>),
    Wet(f32),
}

/// Mod list textures listed at most per filter.
const MOD_LIMIT: usize = 200;
/// How long the project folder's DDS list is reused before it is read again.
const PROJECT_TTL_SECS: f64 = 10.0;

/// The card body for shape `s` (the caller draws the frame). Returns at most one action.
pub fn body(ui: &mut egui::Ui, m: &MeshesModel, s: &ShapeView) -> Option<SkinAct> {
    let mut act = None;
    let r = ui.label(egui::RichText::new("Advanced Skin preview").strong());
    r.on_hover_text(
        "Community Shaders' extra skin textures, for this preview only: nothing is written to the NIF, the \
         project or the game. Resets when another mesh is shown.",
    );
    let e = m.skin_entry(s.block);
    let p = e.map(|e| &e.preview);
    for (map, name, picked) in [
        (SkinMap::Rfaos, "RFAOS", p.and_then(|p| p.rfaos.as_deref())),
        (
            SkinMap::Wetness,
            "Wetness map",
            p.and_then(|p| p.wet_map.as_deref()),
        ),
    ] {
        if let Some(a) = row(ui, m, s, map, name, picked) {
            act = Some(a);
        }
    }
    let mut wet = p.map_or(0.0, |p| p.wet);
    let (r, typed) = crate::ui::number_input::add_box(
        ui,
        egui::Slider::new(&mut wet, 0.0..=1.0)
            .text("Wet amount")
            .custom_parser(crate::ui::number_input::parse_number)
            .update_while_editing(false),
    );
    r.widget_info(|| {
        egui::WidgetInfo::slider(
            true,
            f64::from(wet),
            format!("Wet amount of block {}", s.block),
        )
    });
    r.on_hover_text(
        "Community Shaders' skin wetness: 0 dry, 1 soaked. It stands in for rain or sweat in game.",
    );
    if typed {
        act = Some(SkinAct::Wet(wet));
    }
    act
}

/// One map's row: its name and what the preview uses, then Browse and (when picked) × back to Auto.
fn row(
    ui: &mut egui::Ui,
    m: &MeshesModel,
    s: &ShapeView,
    map: SkinMap,
    name: &str,
    picked: Option<&str>,
) -> Option<SkinAct> {
    let mut act = None;
    let shown = match picked {
        Some(k) => project_rel(k).unwrap_or(k).to_string(),
        None => "Auto".to_string(),
    };
    let block = s.block;
    egui::Sides::new().shrink_left().truncate().show(
        ui,
        |ui| {
            let r = ui.label(format!("{name}: {shown}"));
            // Rule 8.4: every skin card has these rows; the block tells them apart.
            let label = format!("{name} of block {block}: {shown}");
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
            r.on_hover_ui(|ui| {
                ui.label(hover(m, s, map, picked));
            });
        },
        |ui| {
            if picked.is_some() {
                let r = ui.small_button("×").on_hover_text("Back to Auto");
                let label = format!("{name} of block {block}: back to Auto");
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
                if r.clicked() {
                    act = Some(SkinAct::Pick(map, None));
                }
            }
            let b = path_picker::menu(ui, "Browse", |ui| browse(ui, m, (block, map)));
            let label = format!("Browse for the {name} of block {block}");
            b.response
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
            if let Some(Some(p)) = b.inner {
                act = Some(SkinAct::Pick(map, Some(p)));
            }
        },
    );
    act
}

/// A project pick's path under the export folder, from its renderer key.
fn project_rel(key: &str) -> Option<&str> {
    key.strip_prefix(PROJECT_KEY)?.split('|').next()
}

/// The full path in use and where it came from (built only while hovered).
fn hover(m: &MeshesModel, s: &ShapeView, map: SkinMap, picked: Option<&str>) -> String {
    if let Some(k) = picked {
        return match project_rel(k) {
            Some(rel) => format!("Picked from the project: {rel}"),
            None => format!("Picked from the mod list: {k}"),
        };
    }
    // Note GO: a texture set pick's slots are what the 3D view guesses from.
    let slot = |i: usize| match m.txst_pick(s.block) {
        Some((_, t)) => t.get(i).cloned().unwrap_or_default(),
        None => s.textures.get(i).cloned().flatten().unwrap_or_default(),
    };
    let ty = s.shader_type.unwrap_or(0);
    let suffix = match map {
        SkinMap::Rfaos => "_rfaos",
        SkinMap::Wetness => "_wet",
    };
    match m.skin_auto(&slot(1), &slot(7), ty, map) {
        Some(p) if map == SkinMap::Wetness => {
            format!("Auto: {p}\n(used while the wet amount is above 0)")
        }
        Some(p) => format!("Auto: {p}"),
        None => format!(
            "Auto: no {suffix} texture next to the _s or _n map in the mod list, so none: \
             Community Shaders' default"
        ),
    }
}

/// The Browse popup: one filter over the mod list's scanned textures and the project's exported DDS files.
fn browse(ui: &mut egui::Ui, m: &MeshesModel, salt: (u32, SkinMap)) -> Option<SkinPick> {
    let fid = egui::Id::unique(("skin-card-browse-filter", salt));
    let mut q: String = ui.data(|d| d.get_temp(fid)).unwrap_or_default();
    let r = ui.add(
        egui::TextEdit::singleline(&mut q)
            .margin(crate::look::TEXT_EDIT_MARGIN)
            .hint_text("Filter textures")
            .desired_width(360.0),
    );
    crate::ui::name_input(r, "Filter textures");
    ui.data_mut(|d| d.insert_temp(fid, q.clone()));
    // Note IW6: a completed scan changes the list a filter finds.
    let mods = path_picker::cached(
        ui,
        "skin-card-mods",
        (m.scan_rev() as usize, hash(&q)),
        || m.texture_paths(&q, MOD_LIMIT),
    );
    let bucket = (ui.input(|i| i.time) / PROJECT_TTL_SECS) as usize;
    let root = m.nif_export_root.as_deref().map(|p| p.to_string_lossy());
    let mut picked = None;
    egui::ScrollArea::vertical()
        .id_salt(("skin-card-browse-scroll", salt))
        .max_height(320.0)
        .show(ui, |ui| {
            ui.label(egui::RichText::new("Mod list").strong());
            if mods.is_empty() {
                ui.weak("No scanned texture matches.");
            }
            for p in mods.iter() {
                if ui.selectable_label(false, p.as_str()).clicked() {
                    picked = Some(SkinPick::Mod(p.clone()));
                }
            }
            ui.separator();
            let make = || m.project_textures();
            if let Some(p) = project_browse(ui, root.as_deref(), bucket, &q, make) {
                picked = Some(SkinPick::Project(p));
            }
        });
    if picked.is_some() {
        ui.data_mut(|d| d.remove::<String>(fid));
        ui.close();
    }
    picked
}

/// The retained project list: its key, and a generation that rises whenever the list is replaced.
#[derive(Clone)]
struct ProjectList {
    key: (usize, u64),
    generation: u64,
    paths: Arc<Vec<String>>,
}

/// The Browse popup's project part: `make`'s list (`project_textures`), the hint when the walk was cut, the rows `q`
/// finds, the pick. Apart from `browse` so a test can feed a list without 20,001 files.
/// Caches: the list by (`bucket`, `root`), replaced when the 10 s bucket (expiry, Note GN2) or the root changes; the
/// rows by (list generation, `q`), so a replaced list of any length shows its own rows.
pub fn project_browse(
    ui: &mut egui::Ui,
    root: Option<&str>,
    bucket: usize,
    q: &str,
    make: impl FnOnce() -> Vec<String>,
) -> Option<String> {
    let id = egui::Id::unique("skin-card-project");
    let key = (bucket, hash(&root));
    let list = match ui.data(|d| d.get_temp::<ProjectList>(id)) {
        Some(l) if l.key == key => l,
        old => {
            let generation = old.map_or(1, |o| o.generation + 1);
            let l = ProjectList {
                key,
                generation,
                paths: Arc::new(make()),
            };
            ui.data_mut(|d| d.insert_temp(id, l.clone()));
            l
        }
    };
    project_section(ui, root.is_some(), &list.paths, list.generation, q)
}

/// The rows of `project` that `q` finds, kept per (`generation`, `q`): an unchanged pair is not filtered again.
fn project_section(
    ui: &mut egui::Ui,
    has_root: bool,
    project: &[String],
    generation: u64,
    q: &str,
) -> Option<String> {
    ui.label(egui::RichText::new("Project (Textures export folder)").strong());
    let cut = project_cut_hint(project.len());
    // Under the popup's own id: each skin card keeps its rows.
    let hid = ui.scope_id().with("skin-card-project-hits");
    // Behind an `Arc`, so a hit clones a pointer, not the query text.
    let hits = match ui.data(|d| d.get_temp::<Arc<Hits>>(hid)) {
        Some(h) if h.generation == generation && h.q == q => h,
        _ => {
            #[cfg(feature = "test-hooks")]
            PROJECT_FILTERS.with(|n| n.set(n.get() + 1));
            // The walk holds one name past the limit to tell it was cut; that one is not listed.
            let h = Arc::new(Hits {
                generation,
                q: q.to_string(),
                rows: filter_indices(
                    &project[..project.len().min(PROJECT_LIMIT)],
                    q,
                    path_picker::LIMIT,
                ),
            });
            ui.data_mut(|d| d.insert_temp(hid, h.clone()));
            h
        }
    };
    let hits = &hits.rows;
    if !has_root {
        ui.weak("No Textures export folder is set.");
    } else if hits.is_empty() {
        ui.weak(cut.unwrap_or("No exported DDS matches."));
    } else if let Some(hint) = cut {
        ui.weak(hint);
    }
    let mut picked = None;
    for &i in hits {
        if ui.selectable_label(false, project[i].as_str()).clicked() {
            picked = Some(project[i].clone());
        }
    }
    picked
}

/// The rows a query found in one list generation. Its `Clone` copies the query text, so a test build counts it.
#[cfg_attr(not(feature = "test-hooks"), derive(Clone))]
struct Hits {
    generation: u64,
    q: String,
    rows: Vec<usize>,
}

#[cfg(feature = "test-hooks")]
impl Clone for Hits {
    fn clone(&self) -> Self {
        HIT_CLONES.with(|n| n.set(n.get() + 1));
        Hits {
            generation: self.generation,
            q: self.q.clone(),
            rows: self.rows.clone(),
        }
    }
}

/// Deep copies of a kept hit record this thread made (a settled popup makes none).
#[cfg(feature = "test-hooks")]
pub fn project_hit_clones() -> usize {
    HIT_CLONES.with(std::cell::Cell::get)
}

/// Full filter passes over the project list this thread ran (a settled popup runs none).
#[cfg(feature = "test-hooks")]
pub fn project_filters() -> usize {
    PROJECT_FILTERS.with(std::cell::Cell::get)
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static PROJECT_FILTERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static HIT_CLONES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn hash(v: &impl std::hash::Hash) -> u64 {
    use std::hash::{BuildHasher, BuildHasherDefault};
    BuildHasherDefault::<std::collections::hash_map::DefaultHasher>::default().hash_one(v)
}
