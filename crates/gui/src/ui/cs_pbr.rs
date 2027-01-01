//! The set editor's Community Shaders PBR records (design §4, §6): the PBR Landscape card and the generic
//! "CS PBR records" panel (Note BM). Per kind a block with its template picker, fields, EDID list, warnings
//! and (texture sets) the statics line or the PGPatcher box. Drawing only: every change is a model call made after
//! drawing.
use crate::look::Combo036 as _;
use crate::model::cs_pbr::{
    check_edid, check_text, field_label, fields, pgp_box_text, single_pass_text, statics_text,
    templates, CsBlock, EdidCheck, EntryState, Field, FieldKind, Kind, ScanRecords, Statics,
    StaticsStatus, GLINT_FIELDS, LANDSCAPE_UNREAD, NOT_CHECKED, NO_TXST_USES, PGP_BOX,
    PGP_BOX_UNAVAILABLE,
};
use crate::model::cs_pbr::{
    field_note, mato_synced, shown_set, tick_value, PGP_MAP, SHARED_FIELDS, SINGLE_PASS,
};
use crate::model::cs_pbr_export::{active, check_bindings, MATO_SPECULAR};
use crate::model::sets::{is_json_set, is_pbr_landscape, SetView};
use crate::model::AppModel;
use eframe::egui;
use modscan::store::TexKey;
use serde_json::{json, Value as Json};

pub const SECTION: &str = "CS PBR records";
/// Under the PGPatcher box of a set whose entry matches nothing, so the PGPatcher JSON leaves it out whatever the
/// statics mode says.
pub const NO_ENTRY_NO_MATCH: &str =
    "No PGPatcher entry is written: no match applies (see the Match row).";
/// Note NA2: beside the row of a field whose stored value has the wrong type.
pub const WRONG_TYPE_ROW: &str = "wrong type, not exported; untick to clear it";
/// Note BM: the PBR Landscape card's title.
pub const CARD: &str = "PBR Landscape";
/// Note BM: after the count of texture-set rows the card hides.
pub const HIDDEN_ROWS: &str = "fields Community Shaders' landscape shader does not read are hidden; they show while \"Also write into the PGPatcher JSON\" is on (meshes sharing the texture read them).";

enum Act {
    Add(Kind),
    /// Note BM16: the card's add, which starts the material object on the shared values.
    AddMato,
    Remove(Kind),
    Value(Kind, String, Option<Json>),
    /// Note BM16: a Shared-section edit.
    Shared(String, Option<Json>),
    /// Note BM16: Sync (true) / Unsync (false) the material object's shared field.
    Sync(&'static str, bool),
    Edids(Kind, Vec<String>),
    Template(Kind, String),
    Statics(Statics),
    Refresh,
}

/// The generic records panel, collapsed, for any CS set but a PBR Landscape set, whose card edits the same blocks
/// (Note BM: hidden there, so the blocks are never edited in two places).
pub fn section(ui: &mut egui::Ui, model: &mut AppModel, v: &SetView) {
    if model.target == engine::config::Target::Cs && !is_pbr_landscape(v) {
        draw(ui, model, v, false);
    }
}

/// Note BM: the PBR Landscape card: the shared fields, the texture set (always shown; the first edit creates the
/// block) with the PGPatcher box in place of the statics choice, and the material object.
pub fn card(ui: &mut egui::Ui, model: &mut AppModel, v: &SetView) {
    if model.target == engine::config::Target::Cs && is_pbr_landscape(v) {
        draw(ui, model, v, true);
    }
}

/// Note BM16: the card's Shared section heading.
pub const SHARED: &str = "Shared (texture set, material object and PGPatcher JSON)";

fn draw(ui: &mut egui::Ui, model: &mut AppModel, v: &SetView, card: bool) {
    let mut acts = vec![];
    let m: &AppModel = model;
    // Once per draw: on Auto the statics status builds the match key and reads the scan. Every row below takes it
    // from here, so one frame asks once.
    let (st, key) = m.statics_and_key(v);
    let frame = Frame {
        card,
        state: m.entry_state_with(v, &st),
        st: &st,
        key: key.as_ref(),
    };
    // Layout v2 A3 (A12): the records panel counts its blocks in the header; the card has no header value.
    let n = [Kind::Txst, Kind::Mato]
        .into_iter()
        .filter(|k| v.cs_block(*k).is_some())
        .count();
    let s = if n == 1 { "" } else { "s" };
    let head = (!card).then(|| egui::RichText::new(format!("{n} record{s}")).weak());
    let title = if card { CARD } else { SECTION };
    // The model's own check, so the card is never enabled while its edits are dropped.
    let off = m.sets_read_only_reason();
    super::group::group(
        ui,
        ("cs-pbr", card, v.id.as_str()),
        title,
        head,
        card,
        |ui| {
            if ui.small_button("Refresh scan").clicked() {
                acts.push(Act::Refresh);
            }
            ui.add_enabled_ui(off.is_none(), |ui| {
                if card {
                    // Note NA7: unset mapped texture-set fields take the PGPatcher entry's values while the file mirrors it.
                    shared(ui, v, Link::of(v, frame.state.mirrors), &mut acts);
                }
                for kind in [Kind::Txst, Kind::Mato] {
                    ui.separator();
                    let always = card && kind == Kind::Txst;
                    match v.cs_block(kind) {
                        None if !always => {
                            if ui.button(format!("Add {}", kind.label())).clicked() {
                                acts.push(if card { Act::AddMato } else { Act::Add(kind) });
                            }
                        }
                        b => block(
                            ui,
                            m,
                            v,
                            frame,
                            kind,
                            b.unwrap_or(&CsBlock::default()),
                            &mut acts,
                        ),
                    }
                }
            })
            .response
            .on_disabled_hover_text(off.as_deref().unwrap_or_default());
        },
    );
    for a in acts {
        match a {
            Act::Add(k) => model.add_cs_block(&v.id, k),
            Act::AddMato => model.add_mato_synced(&v.id),
            Act::Remove(k) => model.remove_cs_block(&v.id, k),
            Act::Value(k, key, x) => model.set_cs_value(&v.id, k, &key, x),
            Act::Shared(key, x) => model.set_shared_value(&v.id, &key, x),
            Act::Sync(f, on) => model.set_mato_synced(&v.id, f, on),
            Act::Edids(k, l) => model.set_cs_edids(&v.id, k, &l),
            Act::Template(k, name) => {
                let _ = model.apply_cs_template(&v.id, k, &name);
            }
            Act::Statics(s) => model.set_cs_statics(&v.id, s),
            Act::Refresh => model.cs_pbr.refresh(),
        }
    }
}

/// Note BM16: the shared fields, shown with the texture set's value and written to every block that follows it.
fn shared(ui: &mut egui::Ui, v: &SetView, link: Link, acts: &mut Vec<Act>) {
    ui.separator();
    ui.strong(SHARED);
    let default = CsBlock::default();
    let b = v.cs_block(Kind::Txst).unwrap_or(&default);
    let mut own = vec![];
    for f in fields(Kind::Txst)
        .iter()
        .filter(|f| SHARED_FIELDS.contains(&f.name))
    {
        field_row(ui, Kind::Txst, f, b, link, &mut own);
    }
    acts.extend(own.into_iter().map(|a| match a {
        Act::Value(_, k, x) => Act::Shared(k, x),
        a => a,
    }));
}

/// Note BM16: a material object's shared field: "shared (above)" with Unsync, or its own row with Sync.
fn mato_shared(ui: &mut egui::Ui, v: &SetView, b: &CsBlock, acts: &mut Vec<Act>) {
    let txst = v.cs_block(Kind::Txst);
    for f in fields(Kind::Mato)
        .iter()
        .filter(|f| SHARED_FIELDS.contains(&f.name))
    {
        if mato_synced(txst, b, f.name) {
            ui.horizontal_wrapped(|ui| {
                ui.weak(format!("{}: shared (above)", field_label(f.name)));
                if ui
                    .small_button("Unsync")
                    .on_hover_text("Give the material object its own value")
                    .clicked()
                {
                    acts.push(Act::Sync(f.name, false));
                }
            });
        } else {
            field_row(ui, Kind::Mato, f, b, Link::NONE, acts);
            if ui
                .small_button(format!("Sync {}", field_label(f.name)))
                .on_hover_text("Use the shared value again")
                .clicked()
            {
                acts.push(Act::Sync(f.name, true));
            }
        }
    }
}

/// What one draw of the CS card reads once: the card flag, the mirror answer, the statics status and the match key it
/// was read with (`AppModel::statics_and_key`).
#[derive(Clone, Copy)]
struct Frame<'a> {
    /// Drawn in the PBR Landscape card, where the texture set has no Remove and the PGPatcher box replaces the
    /// statics choice.
    card: bool,
    state: EntryState,
    st: &'a Option<StaticsStatus>,
    key: Option<&'a TexKey>,
}

fn block(
    ui: &mut egui::Ui,
    m: &AppModel,
    v: &SetView,
    frame: Frame,
    kind: Kind,
    b: &CsBlock,
    acts: &mut Vec<Act>,
) {
    let Frame { card, state, .. } = frame;
    let removable = !(card && kind == Kind::Txst);
    ui.horizontal(|ui| {
        ui.strong(kind.label());
        let r = egui::ComboBox::from_id_salt(("cs-template", kind.key(), v.id.as_str()))
            .selected_text(b.template.clone().unwrap_or_else(|| "Template…".into()))
            .show_ui_036(ui, |ui| {
                for t in templates().iter().filter(|t| t.kind == kind) {
                    let sel = b.template.as_deref() == Some(t.name.as_str());
                    if ui
                        .selectable_label(sel, format!("{} ({})", t.name, t.edids.join(", ")))
                        .clicked()
                    {
                        acts.push(Act::Template(kind, t.name.clone()));
                    }
                }
            })
            .response;
        super::name_input(r, &format!("{} template", kind.label()));
        if removable && ui.small_button("Remove").clicked() {
            acts.push(Act::Remove(kind));
        }
    });
    // Note BM: in the card the box comes first, since it decides which texture-set rows apply.
    let landscape = card && kind == Kind::Txst;
    if landscape {
        pgp_box(ui, m, v, frame, b, acts);
    }
    // Note NA7: `link`: unset mapped fields take the entry's values (the file mirrors it); `pgp`: the entry is written.
    let link = if kind == Kind::Txst {
        Link::of(v, state.mirrors)
    } else {
        Link::NONE
    };
    let pgp = landscape && kind == Kind::Txst && state.written;
    let mut hidden = 0;
    for f in fields(kind) {
        // Note BM16: in the card the shared fields are edited in the Shared section (and below for an unsynced block).
        if card && SHARED_FIELDS.contains(&f.name) {
            continue;
        }
        if landscape
            && !pgp
            && LANDSCAPE_UNREAD.contains(&f.name)
            && !b.values.contains_key(f.name)
            && !b.bad.iter().any(|k| k == f.name)
        {
            hidden += 1;
            continue;
        }
        field_row(ui, kind, f, b, link, acts);
    }
    if card && kind == Kind::Mato {
        mato_shared(ui, v, b, acts);
    }
    if hidden > 0 {
        ui.weak(format!("{hidden} {HIDDEN_ROWS}"));
    }
    for k in &b.bad {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!("{k}: wrong type in sdc-project.toml; not exported"),
        );
    }
    edids(ui, m, v, frame, kind, b, acts);
    if kind == Kind::Txst && !card {
        statics(ui, v, frame, b, acts);
    }
}

/// Note NA7: the start of an unset mapped texture-set field's text while the file mirrors the PGPatcher entry.
pub const ENTRY_VALUE: &str = "PGPatcher entry's value, else ";

fn default_text(kind: Kind, f: &Field) -> String {
    match f.kind {
        _ if kind == Kind::Mato && f.name == "specularLevel" => {
            format!("written as {MATO_SPECULAR} (CS default {})", f.default)
        }
        FieldKind::Glint => "CS default: off".into(),
        FieldKind::Rgb => format!("CS default: {0}, {0}, {0}", f.default),
        FieldKind::Num => format!("CS default: {}", f.default),
    }
}

/// Note NA7: the number the PGPatcher entry writes for glint field `name` when nothing sets it (AG123).
fn mirrored_glint(name: &str) -> Option<f64> {
    let (_, pgp) = PGP_MAP
        .iter()
        .find(|(cs, _)| cs.strip_prefix("glintParameters.") == Some(name))?;
    crate::pgp::settings::number_default(pgp)
}

/// A number box for `f`; the caller names it (E28).
fn drag(ui: &mut egui::Ui, x: &mut f64, f: &Field) -> (egui::Response, bool) {
    let was = *x;
    // No egui range: it would clamp a stored value the box was only visited over (Note FO3).
    let (r, typed) = super::number_input::add_box(
        ui,
        egui::DragValue::new(x)
            .speed(0.01)
            .custom_formatter(super::number_input::exact_text::<f64>)
            .custom_parser(super::number_input::parse_number)
            .update_while_editing(false),
    );
    if typed {
        *x = x.clamp(f.range.0, f.range.1);
    }
    (r, typed && *x != was)
}

/// What a texture-set field's block mirrors of the set's PGPatcher entry (Note NA7).
#[derive(Clone, Copy)]
struct Link {
    /// The file mirrors the entry: an unset mapped field is exported as the entry writes it.
    entry: bool,
    /// An unset glint number starts from the entry's value: the entry carries a glint object, which it does only while
    /// glint is live.
    glint: bool,
}

impl Link {
    const NONE: Link = Link {
        entry: false,
        glint: false,
    };

    fn of(v: &SetView, mirrors: bool) -> Link {
        Link {
            entry: mirrors,
            glint: mirrors
                && crate::pgp::writer::live(&v.settings, crate::pgp::settings::Feature::Glint),
        }
    }
}

/// A texture-set field row; `link` says what of the PGPatcher entry an unset field takes.
fn field_row(
    ui: &mut egui::Ui,
    kind: Kind,
    f: &Field,
    b: &CsBlock,
    link: Link,
    acts: &mut Vec<Act>,
) {
    let cur = b.values.get(f.name).filter(|v| shown_set(v));
    // Note NA2: a value of the wrong type is the user's: its row reads as set, and a click only clears it.
    let bad = b.bad.iter().any(|k| k == f.name);
    ui.horizontal_wrapped(|ui| {
        let mut on = cur.is_some() || bad;
        if ui
            .checkbox(&mut on, field_label(f.name))
            .on_hover_text(match field_note(kind, f.name) {
                Some(n) => format!("JSON key: {}. {n}", f.name),
                None => format!("JSON key: {}", f.name),
            })
            .changed()
        {
            acts.push(Act::Value(kind, f.name.into(), on.then(|| tick_value(f))));
        }
        let Some(cur) = cur else {
            if bad {
                ui.colored_label(ui.visuals().warn_fg_color, WRONG_TYPE_ROW);
                return;
            }
            let mapped = PGP_MAP
                .iter()
                .any(|(cs, _)| cs.split('.').next() == Some(f.name));
            if link.entry && mapped {
                ui.weak(format!("{ENTRY_VALUE}{}", default_text(kind, f)));
            } else {
                ui.weak(default_text(kind, f));
            }
            return;
        };
        match f.kind {
            FieldKind::Num => {
                let mut x = cur.as_f64().unwrap_or(f.default);
                // The tick beside it carries the field's name, so the box is its value (rule 8.4).
                let (r, changed) = drag(ui, &mut x, f);
                super::name_input(r, &format!("{} value", field_label(f.name)));
                if changed {
                    acts.push(Act::Value(kind, f.name.into(), Some(json!(x))));
                }
            }
            FieldKind::Rgb => {
                let mut c: Vec<f64> = cur
                    .as_array()
                    .map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect())
                    .unwrap_or_default();
                let mut changed = false;
                for (x, channel) in c.iter_mut().zip(["red", "green", "blue"]) {
                    let name = format!("{} {channel}", field_label(f.name));
                    let (r, typed) = drag(ui, x, f);
                    super::name_input(r, &name);
                    changed |= typed;
                }
                if changed {
                    acts.push(Act::Value(kind, f.name.into(), Some(json!(c))));
                }
            }
            FieldKind::Glint => {
                let mut en = cur.get("enabled").and_then(Json::as_bool).unwrap_or(false);
                if ui.checkbox(&mut en, "enabled").changed() {
                    acts.push(Act::Value(
                        kind,
                        format!("{}.enabled", f.name),
                        Some(json!(en)),
                    ));
                }
                for g in &GLINT_FIELDS {
                    let start = link
                        .glint
                        .then(|| mirrored_glint(g.name))
                        .flatten()
                        .unwrap_or(g.default);
                    let mut x = cur.get(g.name).and_then(Json::as_f64).unwrap_or(start);
                    let l = ui
                        .label(field_label(g.name))
                        .on_hover_text(format!("JSON key: {}.{}", f.name, g.name));
                    let (r, typed) = drag(ui, &mut x, g);
                    r.labelled_by(l.id);
                    if typed {
                        acts.push(Act::Value(
                            kind,
                            format!("{}.{}", f.name, g.name),
                            Some(json!(x)),
                        ));
                    }
                }
            }
        }
    });
}

fn edids(
    ui: &mut egui::Ui,
    m: &AppModel,
    v: &SetView,
    frame: Frame,
    kind: Kind,
    b: &CsBlock,
    acts: &mut Vec<Act>,
) {
    let entries = m.sets_doc.as_ref().map(|d| d.entries()).unwrap_or_default();
    let refused = check_bindings(entries.iter().filter(active(m)));
    let recs = m.scan_records();
    let scanned = recs.as_ref().ok().filter(|r| !r.of(kind).is_empty());
    ui.label("EDIDs (the file names, exact case):");
    for (i, e) in b.edids.iter().enumerate() {
        ui.horizontal_wrapped(|ui| {
            ui.monospace(e);
            if ui
                .small_button("×")
                .on_hover_text("Remove this EDID")
                .clicked()
            {
                let mut l = b.edids.clone();
                l.remove(i);
                acts.push(Act::Edids(kind, l));
            }
            if let Some(why) = refused.get(&(v.id.clone(), kind, e.clone())) {
                ui.colored_label(ui.visuals().error_fg_color, format!("not written: {why}"));
            }
            if let Some(r) = scanned {
                let c = check_edid(kind, e, r.of(kind));
                if let Some(t) = check_text(&c) {
                    ui.colored_label(ui.visuals().warn_fg_color, t);
                }
                if let EdidCheck::Case(exact) = &c {
                    if ui.small_button(format!("Use {exact}")).clicked() {
                        let mut l = b.edids.clone();
                        l[i].clone_from(exact);
                        acts.push(Act::Edids(kind, l));
                    }
                }
            }
        });
    }
    if scanned.is_none() {
        ui.weak(NOT_CHECKED);
    }
    // A list the file can't take takes no write, so the typed text must stay.
    let list = format!("{}.edids", kind.key());
    let open = (m.sets_doc.as_ref()).is_none_or(|d| d.path_open(&v.id, &list));
    if !open {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!(
                "edids can't be written under [sets.{}] in sdc-project.toml (something else is in the way), so no EDID can be added; correct it there",
                kind.key()
            ),
        );
    }
    let id = ui.make_persistent_id(("cs-edid-text", kind.key(), v.id.as_str()));
    let mut text: String = ui.data_mut(|d| d.get_temp(id).unwrap_or_default());
    ui.horizontal(|ui| {
        super::name_input(
            crate::look::text_box(ui, egui::TextEdit::singleline(&mut text)),
            "EDID to add",
        );
        let add = ui.add_enabled(open, egui::Button::new("Add EDID"));
        if add.clicked() && !text.trim().is_empty() {
            let mut l = b.edids.clone();
            l.push(text.trim().to_string());
            acts.push(Act::Edids(kind, l));
            text.clear();
        }
    });
    let suggestions: Vec<(String, String)> = match kind {
        Kind::Txst => match frame.key.map(|k| m.scan_facts(k)) {
            Some(Ok(f)) => {
                if f.txst_edids.is_empty() && !f.plugins_unread && !m.records_unknown() {
                    ui.weak(NO_TXST_USES);
                }
                f.txst_edids
                    .iter()
                    .map(|e| (e.clone(), e.clone()))
                    .collect()
            }
            _ => vec![],
        },
        Kind::Mato => scanned
            .map(|r| mato_picks(r, &text, false))
            .unwrap_or_default(),
    };
    ui.data_mut(|d| d.insert_temp(id, text));
    let new: Vec<_> = suggestions
        .into_iter()
        .filter(|(e, _)| !b.edids.contains(e))
        .collect();
    if !new.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.weak("From the scan:");
            for (e, label) in new {
                let pick = egui::Button::new(format!("+ {label}")).small();
                if ui.add_enabled(open, pick).clicked() {
                    let mut l = b.edids.clone();
                    l.push(e);
                    acts.push(Act::Edids(kind, l));
                }
            }
        });
    }
}

/// The MATO picker's rows, (EDID, `EDID · plugin · single-pass`): the scan's material objects whose EDID contains
/// `typed` (any case), at most 50. `single_pass` keeps only the single-pass ones (the XPMF card, Note GI).
pub(super) fn mato_picks(r: &ScanRecords, typed: &str, single_pass: bool) -> Vec<(String, String)> {
    let q = typed.to_lowercase();
    r.mato
        .iter()
        .filter(|w| !single_pass || w.mato_flags.is_some_and(|f| f & SINGLE_PASS != 0))
        .filter(|w| w.edid.to_lowercase().contains(&q))
        .take(50)
        .map(|w| {
            let label = format!(
                "{} · {} · {}",
                w.edid,
                w.plugin,
                single_pass_text(w.mato_flags)
            );
            (w.edid.clone(), label)
        })
        .collect()
}

/// Note BM6: ticked = the set's PGPatcher entry is written (`pgp_written`). A click stores always/never; "Back to
/// auto" clears it. A set that is not a PGPatcher JSON set (its colour map is not `pbr_albedo`) gets the box off and
/// disabled, with the reason (review I2).
fn pgp_box(
    ui: &mut egui::Ui,
    m: &AppModel,
    v: &SetView,
    frame: Frame,
    b: &CsBlock,
    acts: &mut Vec<Act>,
) {
    let json = is_json_set(v, m.target);
    let st = frame.st;
    // Export leaves out an entry that matches nothing, whatever the statics mode says (the status line says so).
    let matches = super::super::model::pbr_export::exports_json(m, v);
    // The box shows and edits the stored preference; the status line below says what export writes.
    let mut on = frame.state.written;
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(json, egui::Checkbox::new(&mut on, PGP_BOX))
            .changed()
        {
            acts.push(Act::Statics(if on {
                Statics::Always
            } else {
                Statics::Never
            }));
        }
        if json && b.statics != Statics::Auto && ui.small_button("Back to auto").clicked() {
            acts.push(Act::Statics(Statics::Auto));
        }
    });
    if !json {
        ui.colored_label(ui.visuals().warn_fg_color, PGP_BOX_UNAVAILABLE);
        return;
    }
    if matches {
        ui.weak(pgp_box_text(st.as_ref()));
    } else {
        ui.weak(NO_ENTRY_NO_MATCH);
    }
    meshes(ui, v, st.as_ref());
}

fn meshes(ui: &mut egui::Ui, v: &SetView, st: Option<&StaticsStatus>) {
    if let Some(StaticsStatus::Used(paths)) = st {
        egui::CollapsingHeader::new("Meshes")
            .id_salt(("cs-statics", v.id.as_str()))
            .show(ui, |ui| {
                for p in paths.iter() {
                    ui.monospace(p);
                }
            });
    }
}

/// Why the statics choice is off on a shared set (Note HG4).
pub const SHARED_NO_PGP: &str = "A shared set has no diffuse, so it writes no PGPatcher entry.";

fn statics(ui: &mut egui::Ui, v: &SetView, frame: Frame, b: &CsBlock, acts: &mut Vec<Act>) {
    ui.horizontal(|ui| {
        ui.label("PGPatcher entry for statics:");
        for (s, name) in [
            (Statics::Auto, "auto"),
            (Statics::Always, "always"),
            (Statics::Never, "never"),
        ] {
            let r = ui.add_enabled(!v.shared, egui::Button::selectable(b.statics == s, name));
            let r = r.on_disabled_hover_text(SHARED_NO_PGP);
            if r.clicked() && b.statics != s {
                acts.push(Act::Statics(s));
            }
        }
    });
    // A shared set has no diffuse, so no PGPatcher entry: the status line would claim one.
    if v.shared {
        ui.weak(SHARED_NO_PGP);
        return;
    }
    let st = frame.st;
    match st {
        Some(s @ (StaticsStatus::Unused | StaticsStatus::Unsettled)) => {
            ui.weak(statics_text(s));
        }
        Some(s) => {
            ui.label(statics_text(s));
        }
        None => {}
    }
    meshes(ui, v, st.as_ref());
}

/// Note BM (review 7): the TruePBR panel's header on a PBR Landscape set.
pub const PGP_PANEL: &str = "PGPatcher JSON settings";
/// Kept short: an Extend-wrapped title wider than the 300 px panel widens every group below it.
pub const PGP_PANEL_OFF: &str = "PGPatcher JSON settings (not written)";
pub const PGP_PANEL_OFF_NOTE: &str =
    "Not written: tick 'Also write into the PGPatcher JSON' above.";
pub const PGP_PANEL_NOTE: &str =
    "Roughness, specular, displacement, subsurface, coat and glint are the texture set's values above.";

/// The set's TruePBR (PGPatcher) panel. On a PBR Landscape set it sits under "PGPatcher JSON settings": open with a
/// note while the entry is written, collapsed and marked "not written" while it is not (never hidden: slots
/// and the unmapped keys stay editable).
pub fn pgp_panel(ui: &mut egui::Ui, model: &mut AppModel, v: &SetView) {
    if model.target != engine::config::Target::Cs || !is_pbr_landscape(v) {
        return super::pgp_fields::panel_of(ui, model, v);
    }
    let on = model.pgp_written(v);
    let title = if on { PGP_PANEL } else { PGP_PANEL_OFF };
    super::group::group_with(
        ui,
        ("pgp-panel", on, v.id.as_str()),
        title,
        None,
        on,
        super::pgp_fields::focus_request(ui.ctx()).is_some_and(|(s, k)| s == v.id && k == "rename"),
        |ui| {
            ui.weak(if on {
                PGP_PANEL_NOTE
            } else {
                PGP_PANEL_OFF_NOTE
            });
            super::pgp_fields::panel_of(ui, model, v);
        },
    );
}
