//! The Problems tab (layout v2 A1, A12): one row per problem with its fix in place; the list is rebuilt once per
//! change and only the rows on screen are drawn. Note FC3: every result the user must act on is a row, and its action
//! is the row's button (`Problem::fix`).
use super::review::{apply, fix_buttons, RowPick};
use super::status::{dot, Status};
use crate::model::bottom::{
    bulk_markable, cached_tab_counts, can_hide, count_in_set, counts_as_check, filtered_by,
    flagged, is_hidden, kinds, problems, At, Fix, Level, NameKind, Problem, ProblemsFilter,
    TabCounts, KEEP_ALPHA_HOVER,
};
use crate::model::bulk::MenuAction;
use crate::model::code_text;
use crate::model::items::{alpha_asked, Decision};
use crate::model::meshes::NifTab;
use crate::model::nav::SlotTarget;
use crate::model::sets::{Missing, SlotCommand, SLOT_LOCKED};
use crate::model::shell::ShellRequest;
use crate::model::{Answer, AppModel, SetTarget};
use crate::pgp::settings::feature_key;
use crate::sets_doc::IntendedKey;
use eframe::egui;
use engine::codes::Code;
use engine::shader::SetShader;
use serde_json::json;
use std::sync::Arc;

/// The fix button on a CHAN-NORMAL-LENGTH row (Note DP).
pub const REBUILD_Z: &str = "Rebuild Z";
/// The Undo of an Info row (R-fills-2, Z11); not the header's `Undo`, so the two have distinct names (rule 8.4).
pub const UNDO_ROW: &str = "Undo this change";
/// The `Checks` filter pill (Note FC3: Problems shows one count; checks are a filter of it, rule 6.5).
pub const CHECKS_PILL: &str = "Checks";
/// Review E2: the `Notes ({m})` filter pill; the notes leave the default list unless they have a button (rule 6.5).
pub const NOTES_PILL: &str = "Notes";
/// Note FC3: `Fix path` asks the PGPatcher field `(set id, key)` for focus; the field takes it when drawn.
pub const FOCUS_FIELD: &str = "fix-path-focus";

pub fn status_of(l: Level) -> Status {
    match l {
        Level::Blocks => Status::Blocks,
        Level::Decide | Level::Warning => Status::Warning,
        // Note FC3 (amends CL18): checks are not amber; Info rows are not a status either.
        Level::Check => Status::Check,
        Level::Info => Status::Info,
        Level::Queued => Status::Queued,
    }
}

/// A row's focus id (Note FB9): by what the row is, not where it is, so focus stays on a row while the rows above it
/// leave the list. The mark tells two skipped settings apart that read alike (Note PV).
pub fn row_id(p: &Problem) -> egui::Id {
    egui::Id::unique(("problem-row", p.level, &p.at, &p.text, &p.mark))
}

/// A row's accessible name: where, then what (Note FB9).
pub(super) fn row_name(p: &Problem) -> String {
    format!("{}: {}", link_text(p), p.shown())
}

/// Review E29: room left after a row's sentence, so a row exactly as wide as its content never flips between two
/// widths (rule 3.7).
const ROW_MARGIN: f32 = 8.0;

/// Review E29: the width of a row's dot, link and whole sentence, without the spacing between them, in the row's own
/// font. egui's galley cache keeps this layout from frame to frame, as it keeps the row's.
fn lead_width(ui: &egui::Ui, p: &Problem) -> f32 {
    let width = |t: &str| {
        egui::WidgetText::from(t)
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::FontSelection::Default,
            )
            .size()
            .x
    };
    super::status::DOT_SIZE + width(&link_text(p)) + width(&p.shown())
}

/// The text of a row's link (a plain label for the project), as `row_ui` draws it and `lead_width` measures it.
fn link_text(p: &Problem) -> std::borrow::Cow<'_, str> {
    match &p.at {
        At::AlsoFile(k) => format!("Also: {k}").into(),
        At::Set { id, .. } if id.is_empty() => "Unnamed set".into(),
        _ => row_subject(p).into(),
    }
}

/// Note FM35: the alpha type a texture row that asks only its alpha confirms on Enter. With a sub-type question too,
/// Enter must not answer just one of the two, so there is none there.
fn row_alpha(m: &AppModel, p: &Problem) -> Option<engine::config::AlphaPolicy> {
    match &p.at {
        At::Texture(k) => m.item(k).filter(|i| {
            !i.decisions
                .iter()
                .any(|d| matches!(d, Decision::Subtype { .. }))
        }),
        _ => None,
    }
    .and_then(alpha_asked)
}

/// Whether Enter or Space on the focused row `p` writes a decision (its suggestion, or its alpha), when nothing is off.
fn row_decides(m: &AppModel, p: &Problem) -> bool {
    // Only the row that asks answers: another row of the same texture (a note, a check) asks nothing.
    p.level == Level::Decide
        && matches!(p.at, At::Texture(_))
        && (p.suggested.is_some() || row_alpha(m, p).is_some())
}

/// What a row is about, as its name starts: the texture, file or NIF key, the set id, or "Project".
pub(crate) fn row_subject(p: &Problem) -> &str {
    match &p.at {
        At::Texture(k) | At::File(k) | At::AlsoFile(k) | At::Nif(k) => k.as_str(),
        At::Set { id, .. } => id.as_str(),
        At::Project => "Project",
    }
}

type Rows = Arc<Vec<Problem>>;

/// What the tab draws from one problems build.
#[derive(Clone)]
struct Listed {
    all: Rows,
    filter: Option<ProblemsFilter>,
    name_kind: NameKind,
    hidden_kinds: Vec<Code>,
    rows: Rows,
    checks: usize,
    suggestions: usize,
    /// Rows the hidden kinds take out of this filter's list (Note HC4).
    hidden: usize,
    /// Review E18: the `hidden` rows that are not notes (the empty text).
    hidden_problems: usize,
    /// Any row of the project can be hidden, so `Kinds ▾` shows.
    hideable: bool,
    /// Review E2: the listed rows that are not notes (the empty and first-line texts).
    problem_rows: usize,
    /// Visible NIF problems grouped at their highest severity in the default list.
    nif_group: std::ops::Range<usize>,
    /// Review E2: the set's notes, not hidden, while a set filter is on (the Notes pill and the first line).
    set_notes: Option<usize>,
    /// Note NS6: what **Mark {n} shown as intended** marks, built with the list so a frame only reads its length.
    bulk: Arc<Vec<IntendedKey>>,
}

/// `filtered` at most once per change: keyed on the (cached) problems build, the filter and the hidden kinds. Also
/// whether the `Checks` pill shows (the set's check rows while a Set filter is on, else the project's; K6, review M2),
/// and the project's rows with a suggestion, which "Accept all suggestions" decides (Note FB9).
fn rows(ui: &egui::Ui, model: &AppModel, f: Option<ProblemsFilter>) -> Listed {
    let all = problems(model);
    let kind = model.bottom.name_kind;
    let hidden_kinds = model.hidden_kinds();
    // The tab hover reads the default list even while a filtered list is open.
    let id = egui::Id::unique(("problems-rows", f.is_some()));
    if let Some(l) = ui.data(|d| d.get_temp::<Listed>(id)) {
        if Arc::ptr_eq(&l.all, &all)
            && l.filter == f
            && l.name_kind == kind
            && l.hidden_kinds == hidden_kinds
        {
            return l;
        }
    }
    let out: Rows = filtered_by(model, f.as_ref(), kind);
    // The Checks pill under a set's list or its notes leads to the set's checks, so it counts those.
    let checks = match &f {
        Some(ProblemsFilter::Set(k) | ProblemsFilter::SetNotes(k)) => {
            count_in_set(model, k, kind, counts_as_check)
        }
        _ => flagged(model).check_rows,
    };
    // Review E2: under any set filter the Notes pill leads to the set's notes, so it counts those (hidden left out, as
    // the tab's count); otherwise it reads the tab's count.
    let set_notes = match &f {
        Some(
            ProblemsFilter::Set(k) | ProblemsFilter::SetNotes(k) | ProblemsFilter::SetChecks(k),
        ) => Some(count_in_set(model, k, kind, |p| {
            p.is_note() && !is_hidden(p, &hidden_kinds)
        })),
        _ => None,
    };
    let hidden = out.iter().filter(|p| is_hidden(p, &hidden_kinds)).count();
    let hidden_problems = out
        .iter()
        .filter(|p| !p.is_note() && is_hidden(p, &hidden_kinds))
        .count();
    let mut rows: Rows = if hidden == 0 {
        out
    } else {
        Arc::new(
            out.iter()
                .filter(|p| !is_hidden(p, &hidden_kinds))
                .cloned()
                .collect(),
        )
    };
    let problem_rows = rows.iter().filter(|p| !p.is_note()).count();
    let nif_group = if f.is_none() && !model.nif_problems.is_empty() {
        let problems = &mut Arc::make_mut(&mut rows)[..problem_rows];
        // The worklist already puts NIF blockers before NIF warnings. Keep the first one's position.
        let start = problems
            .iter()
            .position(Problem::is_nif_problem)
            .unwrap_or(problems.len());
        let tail = &mut problems[start..];
        tail.sort_by_key(|p| !p.is_nif_problem());
        start..start + tail.partition_point(Problem::is_nif_problem)
    } else {
        0..0
    };
    let l = Listed {
        bulk: Arc::new(bulk_markable(&rows)),
        set_notes,
        problem_rows,
        nif_group,
        suggestions: all.iter().filter(|p| p.suggested.is_some()).count(),
        hideable: all.iter().any(can_hide),
        all,
        filter: f,
        name_kind: kind,
        hidden_kinds,
        rows,
        checks,
        hidden,
        hidden_problems,
    };
    ui.data_mut(|d| d.insert_temp(id, l.clone()));
    l
}

pub(super) fn nif_problem_count(ui: &egui::Ui, model: &AppModel) -> usize {
    rows(ui, model, None).nif_group.len()
}

/// The `Kinds ▾` menu (Note HC4): one tick per kind of row the project has, unticked when hidden. The menu stays open,
/// so several kinds go in one visit.
fn kinds_menu(ui: &mut egui::Ui, model: &AppModel, hidden_rows: usize) -> Option<Act> {
    use egui::containers::menu::{MenuButton, MenuConfig};
    let label = match hidden_rows {
        0 => "Kinds ▾".to_string(),
        n => format!("Kinds ▾ ({n} hidden)"),
    };
    let config = MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let mut act = None;
    let (button, _) = MenuButton::new(label).config(config).ui(ui, |ui| {
        let hidden = model.hidden_kinds();
        for (code, n) in kinds(model) {
            let mut shown = !hidden.contains(&code);
            // The sentence's first half names the kind; its second half is the fix for one row.
            let what = code_text::code_line(code)
                .split(" — ")
                .next()
                .unwrap_or_default();
            let what = match (code, what) {
                // Note JI6: no sentence (its row words its own text), so its kind is named here.
                (Code::CfgFileUnmatched, _) => "Unmatched [files] entries",
                (_, "" | "Tessalith reported a problem") => code.as_str(),
                (_, w) => w,
            };
            if ui
                .checkbox(&mut shown, format!("{what} ({n})"))
                .on_hover_text(code.as_str())
                .changed()
            {
                act = Some(Act::HideKind(code, !shown));
            }
        }
    });
    button.on_hover_text(
        "Hide kinds of row you don't need in this project. Blocks and questions always show. A hidden row still \
         counts for Ready, and the tab shows how many are hidden.",
    );
    act
}

/// What the list's first lines read: this list's counts, and whether it is a worklist (the default list or a Set
/// filter) or a Notes list.
struct LineCounts {
    worklist: bool,
    notes_list: bool,
    empty: bool,
    hidden: usize,
    hidden_problems: usize,
    problem_rows: usize,
    notes: usize,
}

/// The list's first lines: the hidden line and the plain line, either may be absent.
#[derive(Debug, Default, PartialEq)]
struct FirstLines {
    hidden: Option<String>,
    plain: Option<String>,
}

/// Review E2 (controller ruling 5): the plain line says what the default list holds; drawn above the notes with a
/// button, so those never read as problems. Review E18: while this list has hidden rows, the hidden line names the
/// scope with the project's numbers (the tab's "· N hidden" and the kinds behind them), never a set's, and replaces
/// "No problems. …". The Notes lists keep their own text.
fn first_lines(c: &LineCounts, tab: TabCounts) -> FirstLines {
    let hidden_line = c.worklist && c.hidden > 0 && tab.hidden > 0;
    let hidden = hidden_line.then(|| {
        format!(
            "{} hidden in this project ({}). Hidden rows still count for Ready.",
            code_text::counted(tab.hidden_kinds, "kind", "kinds"),
            code_text::counted(tab.hidden, "row", "rows")
        )
    });
    let plain = if c.empty && c.hidden > 0 {
        // About this list: where it hid no problem row (only notes), "problem" would be false.
        Some(if c.worklist && c.hidden_problems > 0 {
            "Every problem here is hidden. Open Kinds ▾ to show them.".to_string()
        } else {
            "Every row here is hidden — see Kinds".to_string()
        })
    } else if c.worklist && !hidden_line && c.problem_rows == 0 && c.notes > 0 {
        Some(format!(
            "No problems. {NOTES_PILL} ({}) lists what Tessalith did for you.",
            c.notes
        ))
    } else if c.empty {
        Some(
            if c.notes_list {
                "No notes"
            } else {
                "No problems"
            }
            .to_string(),
        )
    } else {
        None
    };
    FirstLines { hidden, plain }
}

/// The row that had keyboard focus and its index: when it leaves the list (its question was answered), focus goes to
/// the row now at that index, or the last one (Review Focus 5).
const ROW_FOCUS: &str = "problems-row-focus";

/// Review E4: a row the set editor's status line asked for (`focus_row`); the tab's next draw takes it.
const FOCUS_FIX: &str = "problems-row-focus-fix";

/// Review E4: the next draw of the row `id` (`row_id`) scrolls to it and moves focus to the first control the row
/// reads among its fix, its second fix and its **Mark as intended** (never its link or Go to set), when that control
/// is enabled. When it is off, or the row has none, the row itself takes focus if Enter and Space on it write nothing
/// (it has no suggestion to accept and asks no alpha); else nothing does. A row not in the list takes no focus.
pub fn focus_row(ctx: &egui::Context, id: egui::Id) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(FOCUS_FIX), id));
}

/// How many widgets `ui`'s layer holds so far this pass.
fn widgets_so_far(ui: &egui::Ui) -> usize {
    ui.ctx()
        .viewport(|v| v.this_pass.widgets.get_layer(ui.layer_id()).count())
}

/// The last widget that can take focus that `ui`'s layer took after its first `from`, enabled or not (a disabled
/// widget keeps its sense), and whether it is enabled.
fn last_focusable_since(ui: &egui::Ui, from: usize) -> Option<(egui::Id, bool)> {
    ui.ctx().viewport(|v| {
        v.this_pass
            .widgets
            .get_layer(ui.layer_id())
            .skip(from)
            .filter(|w| w.sense.is_focusable())
            .last()
            .map(|w| (w.id, w.enabled))
    })
}

/// The Problems tab is not drawn: forget the focused row and a waiting `focus_row`, so coming back never moves focus
/// into the list.
pub fn forget_focus(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        d.remove::<(egui::Id, usize)>(egui::Id::unique(ROW_FOCUS));
        d.remove::<egui::Id>(egui::Id::unique(FOCUS_FIX));
    });
}

enum Act {
    /// The row's texture and its code: a code that maps to a panel field opens that field's group and focuses it.
    Texture(String, Option<&'static str>),
    Affected(std::sync::Arc<[String]>),
    /// The source set and, from Go to set, the slot or file to outline (review E10).
    Set(SetTarget, Option<SlotTarget>),
    File(String),
    AlsoFile(String),
    Pick(RowPick),
    Apply(Fix, At),
    Filter(Option<ProblemsFilter>),
    AcceptAll,
    HideKind(Code, bool),
    /// Review E2: mark a row as intended or take the mark off: its key, on or off, and its name for the undo step.
    Mark(IntendedKey, bool, String),
    /// Note NS6: the keys of the shown rows still to mark (`bulk_markable`).
    MarkMany(Arc<Vec<IntendedKey>>),
    /// Review E10: Change shader…'s pick, for the set (by id).
    Shader(String, SetShader),
}

/// The pill's state and where a click takes the filter: on with a set keeps the set (review M2).
fn checks_pill(f: &Option<ProblemsFilter>) -> (bool, Option<ProblemsFilter>) {
    match f {
        None | Some(ProblemsFilter::Undecided | ProblemsFilter::Notes) => {
            (false, Some(ProblemsFilter::Checks))
        }
        Some(ProblemsFilter::Checks) => (true, None),
        Some(ProblemsFilter::Set(k) | ProblemsFilter::SetNotes(k)) => {
            (false, Some(ProblemsFilter::SetChecks(k.clone())))
        }
        Some(ProblemsFilter::SetChecks(k)) => (true, Some(ProblemsFilter::Set(k.clone()))),
    }
}

/// The Notes pill's state and where a click takes the filter: on with a set keeps the set, as the Checks pill.
fn notes_pill(f: &Option<ProblemsFilter>) -> (bool, Option<ProblemsFilter>) {
    match f {
        None | Some(ProblemsFilter::Undecided | ProblemsFilter::Checks) => {
            (false, Some(ProblemsFilter::Notes))
        }
        Some(ProblemsFilter::Notes) => (true, None),
        Some(ProblemsFilter::Set(k) | ProblemsFilter::SetChecks(k)) => {
            (false, Some(ProblemsFilter::SetNotes(k.clone())))
        }
        Some(ProblemsFilter::SetNotes(k)) => (true, Some(ProblemsFilter::Set(k.clone()))),
    }
}

/// A button with a hover, disabled with `off` as its hover (rule 1.2: the fix in place).
fn button(ui: &mut egui::Ui, text: &str, tip: &str, off: Option<&str>) -> bool {
    let b = ui.add_enabled(off.is_none(), egui::Button::new(text));
    super::off_or_tip(b, off, tip).clicked()
}

/// Review E2: **Mark as intended** on a problem row, **Undo mark** on an intended one, named for the row (rule 8.4)
/// and off with `off` as its hover. `Some` when clicked.
fn mark_button(ui: &mut egui::Ui, p: &Problem, off: Option<&str>) -> Option<Act> {
    let (key, on, row) = mark_click(ui, p, off)?;
    Some(Act::Mark(key, on, row))
}

/// `mark_button`'s click as `AppModel::mark_intended` takes it.
pub(super) fn mark_click(
    ui: &mut egui::Ui,
    p: &Problem,
    off: Option<&str>,
) -> Option<(IntendedKey, bool, String)> {
    let key = p.mark.as_ref()?;
    let (text, tip) = match (p.intended, p.is_note()) {
        (true, _) => ("Undo mark", "Move this row back to Problems."),
        (false, false) => (
            "Mark as intended",
            "Keep it as it is. The row moves to Notes and stops counting against Ready. Undo brings it back.",
        ),
        (false, true) => return None,
    };
    let b = ui.add_enabled(off.is_none(), egui::Button::new(text));
    let tip = match (&p.at, &p.detail) {
        (At::Nif(_), Some(more)) => format!("{tip} {more}").into(),
        _ => std::borrow::Cow::Borrowed(tip),
    };
    b.widget_info(|| {
        let name = format!("{text}: {}", row_name(p));
        egui::WidgetInfo::labeled(egui::Role::Button, off.is_none(), name)
    });
    super::off_or_tip(b, off, &tip)
        .clicked()
        .then(|| (key.clone(), !p.intended, row_name(p)))
}

/// A button that writes to disk: a pointer or AccessKit click only, never Enter or Space on focus (FC5, Notes FC10, KI).
fn click_only_button(
    ui: &mut egui::Ui,
    b: egui::Button,
    name: Option<&str>,
    tip: &str,
    off: Option<&str>,
) -> bool {
    let r = ui.add_enabled(off.is_none(), b);
    if let Some(name) = name {
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, r.enabled(), name));
    }
    super::pointer_click(ui, &super::off_or_tip(r, off, tip))
}

/// What the button of `fix`, one of the row `p`'s fixes, asks for this frame (Note FC3), or `None`. Most ask for the
/// fix; a menu or a picker asks for what was picked in it (Review E10).
fn fix_button(
    ui: &mut egui::Ui,
    m: &AppModel,
    p: &Problem,
    fix: &Fix,
    off: Option<&str>,
    sets_off: Option<&str>,
) -> Option<Act> {
    match fix {
        Fix::ChangeShader(id) => return shader_menu(ui, m, p, id, off.or(sets_off)),
        // Review E10: the undecided rows' own picker, with no default (the warning names no type).
        Fix::SetType(k) => {
            return ui
                .add_enabled_ui(off.is_none(), |ui| {
                    super::review::set_type_button(ui, m, k, None, off.unwrap_or_default())
                })
                .inner
                .map(Act::Pick);
        }
        _ => {}
    }
    fix_click(ui, m, p, fix, off, sets_off).map(|f| Act::Apply(f, p.at.clone()))
}

/// Review E10: **Change shader…** for the set `id`, a menu of the target's shaders by the names the sets column's
/// shader combo shows, the set's own shader selected (picking it again is no edit). Off with `off` as its hover
/// (`set_shader` writes nothing on a read-only project). Scoped by the row `p`: when rows above it leave the list, an
/// open menu closes; it never moves to another row.
fn shader_menu(
    ui: &mut egui::Ui,
    m: &AppModel,
    p: &Problem,
    id: &str,
    off: Option<&str>,
) -> Option<Act> {
    let r = ui.add_enabled_ui(off.is_none(), |ui| {
        ui.push_id(row_id(p), |ui| {
            crate::look::menu_button_036(ui, "Change shader…", |ui| {
                let views = crate::model::sets::views(m);
                let current = views
                    .iter()
                    .find(|v| v.id == id)
                    .and_then(|v| v.shader_choice.as_ref());
                let mut pick = None;
                for s in super::sets_column::shader_choices(m) {
                    let on = current == Some(&s);
                    if super::sets_column::shader_row(ui, m, &s, on, None) {
                        ui.close();
                        pick = (!on).then_some(s);
                    }
                }
                pick
            })
        })
        .inner
    });
    let menu = r.inner;
    // Two rows of one set can both offer it: the row's code tells their names apart (final wave Group 5).
    let name = format!(
        "Change shader for {id} ({})",
        p.code.map_or("", |c| c.as_str())
    );
    menu.response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, off.is_none(), &name));
    if let Some(why) = off {
        menu.response.on_disabled_hover_text(why);
    }
    menu.inner.flatten().map(|s| Act::Shader(id.to_string(), s))
}

/// The fix a row's button asks for this frame, or `None`. P8's row has two buttons (Note FC10), so the answer is the
/// fix, not a click.
pub(super) fn fix_click(
    ui: &mut egui::Ui,
    m: &AppModel,
    p: &Problem,
    fix: &Fix,
    off: Option<&str>,
    sets_off: Option<&str>,
) -> Option<Fix> {
    if let Fix::TargetFile {
        path,
        folder,
        used,
        file,
        ..
    } = fix
    {
        let choose = used
            .then(|| fix_click(ui, m, p, &Fix::ChooseMode, off, sets_off))
            .flatten();
        let r = ui.button("Reload");
        r.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Reload {file}"))
        });
        let reload = r
            .on_hover_text("Read types and targets again and keep your project edits")
            .clicked()
            .then_some(Fix::ReloadTargets);
        let label = if *folder {
            "Open folder"
        } else {
            "Open in editor"
        };
        let open = button(ui, label, &path.display().to_string(), None).then(|| fix.clone());
        return choose.or(reload).or(open);
    }
    if let Fix::OpenInEditor(path) = fix {
        // Named for its file: the banner has a Reload of its own (rule 8.4).
        let reload = |ui: &mut egui::Ui| {
            let file = path.file_name().unwrap_or_default().to_string_lossy();
            let r = ui.button("Reload");
            r.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Reload {file}"))
            });
            r.on_hover_text(format!(
                "Read {file} again (asks first when something is unsaved)"
            ))
            .clicked()
            .then_some(Fix::Reload)
        };
        let open = |ui: &mut egui::Ui| {
            let tip = format!("Open {} with its default program", path.display());
            button(ui, "Open in editor", &tip, None).then(|| fix.clone())
        };
        // Reload is the rightmost, in a Problems row (right to left) and in Review's.
        return if ui.layout().prefer_right_to_left() {
            let reload = reload(ui);
            reload.or(open(ui))
        } else {
            let open = open(ui);
            open.or(reload(ui))
        };
    }
    // P26, owner 2026-11-04 (Note FN5): one button per feature, neither a default; right to left, so the row reads
    // in the sentence's order.
    if let Fix::FeatureClash(id, f, b) = fix {
        for g in [b, f] {
            let name = feature_key(*g).trim_end_matches("_on");
            let text = format!("Turn off {name}");
            // FC5: switching off runs on a pointer click only.
            if click_only_button(
                ui,
                egui::Button::new(&text),
                None,
                "Turn this feature off for the set",
                off.or(sets_off),
            ) {
                return Some(Fix::TurnFeatureOff(id.clone(), *g));
            }
        }
        return None;
    }
    if let Fix::RemoveUnmatched(keys) = fix {
        return unmatched_buttons(ui, m, keys, off);
    }
    let slot_off = match fix {
        Fix::Unlink(.., pinned) | Fix::UsePath(.., pinned) => m
            .sets_read_only_reason()
            .or_else(|| pinned.then(|| SLOT_LOCKED.to_string())),
        _ => None,
    };
    let clicked = match fix {
        // Note DU3: a set entry that matches no file is removed in place.
        Fix::RemoveMissing(miss) => {
            let At::Set { id, .. } = &p.at else {
                return None;
            };
            let (label, name) = match miss {
                Missing::NoFilesLeft => ("Delete set", format!("Delete set {id}")),
                _ => (
                    "Remove from set",
                    format!("Remove {} from {id}", miss.text()),
                ),
            };
            // FC5: a removal runs on a pointer click only (a reason click focuses it).
            click_only_button(
                ui,
                egui::Button::new(label),
                Some(&name),
                "Remove this line from sdc-project.toml",
                sets_off,
            )
        }
        Fix::RebuildZ(k) => {
            let on = m
                .project
                .as_ref()
                .and_then(|d| d.effective_value(k, "channels.reconstruct_z"))
                == Some(json!(true));
            // DP7d: after Rebuild Z the exported file is still short until the next export.
            let done = on.then_some(crate::model::bottom::QUEUED_REBUILD_Z);
            let off = off.or(done);
            // Rule 8.4: named for its file, as Turn parallax off is (a CHK-Z-SIGN row adds a second button).
            let file = m.item(k).map_or(k.as_str(), |i| i.name.as_str());
            let name = format!("{REBUILD_Z} for {file}");
            let b = ui.add_enabled(off.is_none(), egui::Button::new(REBUILD_Z));
            b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, off.is_none(), &name));
            super::off_or_tip(
                b,
                off,
                "Rebuild the blue (Z) channel from red and green for this file (channels.reconstruct_z). \
                 Only for normal maps: it replaces the file's blue channel.",
            )
            .clicked()
        }
        Fix::OpenFolder(path) => button(ui, "Open folder", &path.display().to_string(), None),
        Fix::TreatAsOpenGl(_) => button(
            ui,
            "Treat as OpenGL",
            "Flip this normal map's green channel (channels.green_convention = opengl)",
            off,
        ),
        // Asked for by a `FeatureClash` row's buttons (above), never a row's own fix.
        Fix::TurnFeatureOff(..) | Fix::FeatureClash(..) => false,
        Fix::FixPath(..) => button(ui, "Fix path", "Go to the set and its path field", None),
        // Note IN12: the bar shows in Archives, where the project's Undo is off (IL4), so the row's Undo is not drawn.
        Fix::UndoLast if super::header::archives_view_active(ui.ctx()) => false,
        Fix::UndoLast => {
            let tip = format!("Undo: {}", m.undo_label().unwrap_or_default());
            button(ui, UNDO_ROW, &tip, off)
        }
        Fix::ShowNifTab(_, tab, ..) => {
            // The Meshes edit panel's own tab names (`ui/meshes/edit_panel.rs` TABS).
            let name = match tab {
                NifTab::Shader => "Shader",
                NifTab::Alpha => "Alpha",
                NifTab::Controllers => "Controllers",
                NifTab::Extra => "Extra data",
            };
            button(
                ui,
                &format!("Open the {name} tab"),
                "Open this NIF on the tab that holds the field",
                None,
            )
        }
        Fix::ChoosePreset => button(
            ui,
            "Choose preset…",
            "Open the Preset menu and pick an installed preset",
            None,
        ),
        Fix::ChooseMode => button(
            ui,
            "Choose mode…",
            "Open the Settings tab and pick the Mode there",
            None,
        ),
        Fix::ShowAlsoOptions => button(
            ui,
            "Also options…",
            "Open Review's Options and set what is also exported",
            None,
        ),
        // FC5: a removal runs on a pointer click only.
        Fix::UseDefault(path) => {
            let name = format!("Use the default for {}", path.join("."));
            click_only_button(
                ui,
                egui::Button::new("Use the default"),
                Some(&name),
                "Take this text out of sdc.toml. Undo brings it back.",
                off,
            )
        }
        // Drawn above with Open in editor.
        Fix::OpenInEditor(_) | Fix::TargetFile { .. } => false,
        Fix::ReloadTargets => button(ui, "Retry", "Plan again and keep your project edits", None),
        Fix::Reload => button(ui, "Reload", "Read the project files again", None),
        Fix::ClearReadOnly(path) => click_only_button(
            ui,
            egui::Button::new("Clear read-only flag"),
            None,
            &format!("Clear the read-only flag of {}", path.display()),
            None,
        ),
        Fix::TagAsGrass(_) => button(
            ui,
            "Tag as grass",
            "Set its type to Complex grass (subtype = \"complex_grass\" in sdc.toml)",
            off,
        ),
        Fix::StraightAlpha(_) => button(
            ui,
            "Straight alpha",
            "Read this EXR's colour as stored (alpha.exr_straight = true in sdc.toml)",
            off,
        ),
        Fix::RemoveMatch(_, n) => click_only_button(
            ui,
            egui::Button::new("Remove match"),
            None,
            &format!("Remove match{n} from the set's PGPatcher settings"),
            sets_off,
        ),
        // FC5: a removal runs on a pointer click only.
        Fix::Unlink(id, n, _) => click_only_button(
            ui,
            egui::Button::new("Unlink"),
            Some(&format!("Unlink slot {n} of {id}")),
            "Remove the link. The slot goes back to what this set gives.",
            slot_off.as_deref(),
        ),
        Fix::UsePath(set, n, offer, _) => click_only_button(
            ui,
            egui::Button::new(format!("Use {}", offer.now)),
            Some(&format!("Use {} for slot {n} of {set}", offer.now)),
            "Link the slot to this file. It follows the file from then on.",
            slot_off.as_deref(),
        ),
        Fix::UseRecordPaths(_) => button(
            ui,
            "Use new paths",
            "Write the record's current paths to this set's mapping; its outputs follow them",
            sets_off,
        ),
        // Drawn above by `unmatched_buttons`.
        Fix::RemoveUnmatched(_) => false,
        Fix::ParallaxOff(k) => {
            let file = m.item(k).map_or(k.as_str(), |i| i.name.as_str());
            let name = format!("Turn parallax off for {file}");
            // FC5: switching off runs on a pointer click only (a reason click focuses it).
            click_only_button(
                ui,
                egui::Button::new("Turn parallax off"),
                Some(&name),
                "Switch parallax off for this texture. It needs an alpha channel to work.",
                off,
            )
        }
        Fix::ChangeType {
            text,
            name,
            off: own,
            ..
        } => {
            let off = off.or(own.as_deref());
            let b = ui.add_enabled(off.is_none(), egui::Button::new(text));
            b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, off.is_none(), name));
            let tip =
                "Give this texture the type the set's shader reads. Undo brings the old type back.";
            super::off_or_tip(b, off, tip).clicked()
        }
        Fix::RemoveMember { set_id, item } => {
            let file = m.item(item).map_or(item.as_str(), |i| i.name.as_str());
            // Off for `remove_member`'s own refusals only, the sets document's full reason first (as the other set
            // fixes); a read-only `sdc.toml` does not stop it.
            let why = sets_off
                .map(str::to_string)
                .or_else(|| m.remove_member_refusal(set_id, item));
            let name = format!("Remove {file} from {set_id}");
            // FC5: a removal runs on a pointer click only.
            click_only_button(
                ui,
                egui::Button::new("Remove from set"),
                Some(&name),
                // Note JN5: a file another set shares goes to that set, not to No set.
                &format!(
                    "Take {file} out of this set. It goes to No set, or to the first set that shares it."
                ),
                why.as_deref(),
            )
        }
        // Drawn by `fix_button`.
        Fix::ChangeShader(_) | Fix::SetType(_) | Fix::GoToLender(..) => false,
        Fix::ShareInstead { file, kind, .. } => {
            let At::Set { id, .. } = &p.at else {
                return None;
            };
            let short = super::dialogs::short_name(file);
            let slot = kind.slot_number().unwrap_or_default();
            click_only_button(
                ui,
                egui::Button::new(format!("Share {short} instead")),
                Some(&format!("Share {file} instead for slot {slot} of {id}")),
                &format!("Replace this share with {file}, which the other set uses."),
                off.or(sets_off),
            )
        }
        // Owner A1-8: it writes sdc.toml, so a read-only one disables it with its reason; a pointer click only (FC5).
        Fix::ClearRecipe(k) => {
            let out = format!("{}.dds", k.rsplit('/').next().unwrap_or(k));
            // Two rows (a PACK-RECIPE-* and the SHADER-EXTRA-MAP of one output) can both offer it: the row's code
            // tells their names apart (egui-ui-rules 8.4; final wave Group 5).
            let name = format!(
                "Clear the packing recipe of {out} ({})",
                p.code.map_or("", |c| c.as_str())
            );
            let toml = m.toml_read_only_reason();
            let off = toml.as_deref().or(off);
            click_only_button(
                ui,
                egui::Button::new("Clear recipe"),
                Some(&name),
                "Remove packing.recipe from this set's packed entries in sdc.toml. A project or preset recipe can apply next.",
                off,
            )
        }
        Fix::KeepAlpha { table, name } => {
            let why = off.or_else(|| table.as_ref().err().map(String::as_str));
            let b = ui.add_enabled(why.is_none(), egui::Button::new("Keep alpha"));
            b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, why.is_none(), name));
            super::off_or_tip(b, why, KEEP_ALPHA_HOVER).clicked()
        }
        // Note FC14: the hover names the file it rewrites, since the skipped one may be the original.
        Fix::RemoveAliases(file, id) => click_only_button(
            ui,
            egui::Button::new(format!("Remove aliases from {id}")),
            None,
            &format!(
                "Rewrites {} without its suffix_aliases table; its comments and other keys stay",
                file.display()
            ),
            m.export
                .running
                .is_some()
                .then_some(crate::model::also::EXPORT_RUNNING),
        ),
    };
    clicked.then(|| fix.clone())
}

/// Note JI6: the unmatched-entries row's `Entries ▾` (each entry still in `[files]`, with its own Remove) and
/// `Remove all`, right to left so they read in that order. Decided each frame, not cached with the row: Remove all reads
/// the project's mode and the plan state, and is offered only in the mode the entries were checked in (`model.target`,
/// the last full plan's) while no full plan is out. Each entry's Remove waits on `off` as every row's fix does.
fn unmatched_buttons(
    ui: &mut egui::Ui,
    m: &AppModel,
    keys: &[String],
    off: Option<&str>,
) -> Option<Fix> {
    let doc = m.project.as_ref();
    let all_off = m
        .toml_read_only_reason()
        .or_else(|| {
            let doc = doc?;
            let now = match (doc.target(), m.target_rules.as_ref()) {
                (Some(t), None) if t == m.target => return None,
                (Some(t), _) => code_text::target_name(t),
                (None, _) => {
                    let text = doc.target_text()?;
                    if text.parse().ok() == Some(m.target_id()) {
                        return None;
                    }
                    text
                }
            };
            Some(format!(
                "Checked in {}; the project is now {now}. Wait for the plan.",
                m.planned_mode_name()
            ))
        })
        .or_else(|| off.map(str::to_string))
        // Ruling 3.3: a partial shown while the full plan (which alone replaces the entries) is still out.
        .or_else(|| {
            m.full_plan_pending()
                .then(|| "Wait for the plan to finish".to_string())
        });
    let b = ui.add_enabled(all_off.is_none(), egui::Button::new("Remove all"));
    let all = match &all_off {
        Some(why) => b.on_disabled_hover_text(why),
        None => b.on_hover_ui(|ui| {
            ui.label(format!(
                "Removes these [files] entries: {}",
                keys.join(", ")
            ));
        }),
    }
    .clicked();
    // Final review I4: the entries still in `[files]` (none in the empty document left by an `sdc.toml` that isn't TOML); with
    // none, `Entries ▾` is off with Remove all's reason rather than opening on nothing.
    // A lookup per unmatched key, not a copy of every `[files]` key: this runs on each frame the row is drawn.
    let listed: Vec<&String> = keys
        .iter()
        .filter(|k| m.project.as_ref().is_some_and(|d| d.has_file_key(k)))
        .collect();
    let menu = ui.add_enabled_ui(!listed.is_empty(), |ui| {
        super::path_picker::menu(ui, "Entries ▾", |ui| {
            let mut pick = None;
            egui::ScrollArea::vertical()
                .max_height(240.0)
                .show(ui, |ui| {
                    for k in &listed {
                        ui.horizontal(|ui| {
                            ui.label(*k);
                            let b = ui.add_enabled(off.is_none(), egui::Button::new("Remove"));
                            let name = format!("Remove {k}");
                            b.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::Button, off.is_none(), &name)
                            });
                            let b = super::off_or_tip(b, off, "Remove this entry from sdc.toml");
                            if b.clicked() {
                                pick = Some((*k).clone());
                            }
                        });
                    }
                });
            if pick.is_some() {
                ui.close();
            }
            pick
        })
    });
    let one = menu.inner.inner.flatten();
    if listed.is_empty() {
        let why = all_off
            .as_deref()
            .unwrap_or("No entry is left in sdc.toml's [files]");
        menu.inner.response.on_disabled_hover_text(why);
    }
    if all {
        return Some(Fix::RemoveUnmatched(keys.to_vec()));
    }
    one.map(|k| Fix::RemoveUnmatched(vec![k]))
}

/// Final fix wave C4: what every row of one draw reads.
struct RowsIn<'a> {
    m: &'a AppModel,
    list: &'a [Problem],
    off: Option<&'a str>,
    sets_off: Option<&'a str>,
    mark_off: Option<&'a str>,
    /// The row `focus_row` asked for, taken on this draw, and its index.
    fix_focus: Option<(egui::Id, usize)>,
}

/// Final fix wave C4: what the rows of one draw write.
struct RowsOut {
    act: Option<Act>,
    /// The focused row and its index.
    focus_now: Option<(egui::Id, usize)>,
    /// Final fix wave A1: a row measured for the first time that is narrower than the list.
    sizing: bool,
}

/// One Problems row, `c.list[i]`: its focus frame and keys, then its dot, link, sentence and buttons.
fn row_ui(ui: &mut egui::Ui, c: &RowsIn, i: usize, out: &mut RowsOut) {
    let (m, p) = (c.m, &c.list[i]);
    // Note FB9: the row is focusable (registered first, it takes no click from its cells); Enter or Space accepts its
    // suggestion and moves to the next row. A row without one ignores both, and no row's fix runs from a key (Review
    // Focus 3).
    let rect = egui::Rect::from_min_size(
        ui.cursor().min,
        egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
    );
    let rid = row_id(p);
    let row = ui.interact(rect, rid, egui::Sense::focusable_noninteractive());
    row.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Unknown, true, row_name(p)));
    if row.has_focus() {
        // Once a frame: the next row takes focus in this same frame and sees the same key press.
        let first = out.focus_now.replace((rid, i)).is_none();
        if row.gained_focus() {
            row.scroll_to_me(None);
        }
        let stroke = ui.visuals().selection.stroke;
        ui.painter()
            .rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Inside);
        let alpha = row_alpha(m, p);
        // Consumed only when the row acts, so the Grid's Enter (open the preview) never sees it too.
        let acting = first && c.off.is_none() && row_decides(m, p);
        let pressed = acting
            && ui.input_mut(|k| {
                k.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                    || k.consume_key(egui::Modifiers::NONE, egui::Key::Space)
            });
        if let (true, At::Texture(k)) = (pressed, &p.at) {
            let k = k.clone();
            out.act = p
                .suggested
                .map(|st| RowPick::Decide(k.clone(), st))
                .or(alpha.map(|a| RowPick::Answer(k, Answer::Alpha(a))))
                .map(Act::Pick);
            // The last row keeps focus: no wrap to the top.
            if let Some(next) = c.list.get(i + 1) {
                ui.memory_mut(|mem| mem.request_focus(row_id(next)));
            }
        }
    }
    // Review E2: a row marked as intended shows it (only the Notes list holds one).
    let status = if p.intended {
        Status::Intended
    } else {
        status_of(p.level)
    };
    // Review E29: the row is as wide as its whole sentence and last frame's buttons, so on a wide window the buttons
    // follow the sentence. Unknown on a row's first frame, or wider than the list: the full width, where the fix
    // buttons are laid out first and the sentence is cut to the room left (I2). Every frame goes through the same
    // wrapper, so the row's ids do not change when the width becomes known.
    let w_key = rid.with("buttons-w");
    let stored: Option<f32> = ui.data(|d| d.get_temp(w_key));
    let full = ui.available_width();
    let gaps = 3.0 * ui.spacing().item_spacing.x;
    let width = stored.map_or(full, |b| {
        (lead_width(ui, p) + gaps + b + ROW_MARGIN).min(full)
    });
    // Match the focus rect and the virtual row height. The scroll area adds the item spacing.
    let size = egui::vec2(width, ui.spacing().interact_size.y);
    let ((l, r), buttons) = ui
        .allocate_ui(size, |ui| {
            let mut buttons = 0.0;
            let sides = egui::Sides::new().shrink_left().truncate().show(
                ui,
                |ui| {
                    let mut a = None;
                    dot(ui, status);
                    let link = link_text(p);
                    if let Some(Fix::TargetFile { keys, file, .. }) = p
                        .fix
                        .as_ref()
                        .filter(|f| matches!(f, Fix::TargetFile{keys,..} if !keys.is_empty()))
                    {
                        let label = format!("Select textures for {file}");
                        if ui
                            .link(file)
                            .accessible_name(&label)
                            .on_hover_text(label)
                            .clicked()
                        {
                            a = Some(Act::Affected(keys.clone()));
                        }
                    } else if matches!(p.at, At::Project) {
                        ui.label(link.as_ref());
                    } else if ui.link(link.as_ref()).clicked() {
                        a = match &p.at {
                            At::Texture(k) => {
                                let field = p.code.and_then(|c| {
                                    crate::model::panel_groups::problem_field(c.as_str(), &p.text)
                                });
                                Some(Act::Texture(k.clone(), field))
                            }
                            At::Set { key, id } => Some(Act::Set(SetTarget::of(key, id), None)),
                            At::File(k) => Some(Act::File(k.clone())),
                            At::AlsoFile(k) => Some(Act::AlsoFile(k.clone())),
                            // A NIF's link opens it, as its fix does.
                            At::Nif(_) => p.fix.clone().map(|f| Act::Apply(f, p.at.clone())),
                            At::Project => None,
                        };
                    }
                    // Note FB8: a sentence that names the action; the engine's text and the code are the hover.
                    let mut text = egui::RichText::new(&*p.shown());
                    // Note FC3: check and Info rows are drawn weak.
                    if status.weak() {
                        text = text.weak();
                    }
                    ui.add(egui::Label::new(text).truncate()).on_hover_ui(|ui| {
                        ui.label(&p.text);
                        if let Some(d) = &p.detail {
                            ui.label(d);
                        }
                        if let Some(c) = p.codes_text() {
                            ui.weak(c);
                        }
                    });
                    a
                },
                |ui| {
                    // Right to left: the last widget added is the leftmost.
                    // Note FL: a carried block or ask row's fix waits for the full plan.
                    let off = if p.carried {
                        m.fix_off_for(p)
                    } else {
                        c.off.map(str::to_string)
                    };
                    // Review E2, E10: the row reads, left to right, fix, second fix, Mark as intended, Go to set. The
                    // layout is right to left, so Go to set is drawn first.
                    let mut a = None;
                    if let At::Set { key, id } = &p.at {
                        if !matches!(p.fix, Some(Fix::ShareInstead { .. })) {
                            let mut r = ui.button("Go to set");
                            let mut target = SetTarget::of(key, id);
                            if let Some(Fix::GoToLender(to, lender)) = &p.fix {
                                let name = format!("Go to {lender}");
                                r.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::Role::Button,
                                        r.enabled(),
                                        &name,
                                    )
                                });
                                r = r.on_hover_text(name);
                                target = to.clone();
                            }
                            if r.clicked() {
                                a = Some(Act::Set(target, p.target.clone()));
                            }
                        }
                    }
                    // Review E4: the widgets from here to the fix are Mark, the second fix and the fix; the last one
                    // that can take focus is the leftmost, the first the row reads.
                    let from = c
                        .fix_focus
                        .filter(|(id, _)| *id == rid)
                        .map(|_| widgets_so_far(ui));
                    if let Some(mark) = mark_button(ui, p, c.mark_off) {
                        a = Some(mark);
                    }
                    for fix in [&p.second_fix, &p.fix].into_iter().flatten() {
                        if let Some(f) = fix_button(ui, m, p, fix, off.as_deref(), c.sets_off) {
                            a = Some(f);
                        }
                    }
                    // The leftmost takes focus only when enabled: focus never passes to Mark because a fix is off.
                    // With none to take it, the row does, unless a key on it would decide.
                    if let Some(from) = from {
                        let to = match last_focusable_since(ui, from) {
                            Some((id, true)) => Some(id),
                            _ => (!row_decides(m, p)).then_some(rid),
                        };
                        if let Some(id) = to {
                            ui.memory_mut(|mem| mem.request_focus(id));
                        }
                    }
                    if let (At::Texture(k), Level::Decide) = (&p.at, p.level) {
                        if let Some(pick) = fix_buttons(ui, m, k, off.as_deref()) {
                            a = Some(Act::Pick(pick));
                        }
                    }
                    buttons = ui.min_rect().width();
                    a
                },
            );
            (sides, buttons)
        })
        .inner;
    // A row whose buttons changed (a fix applied, a plan landed) is drawn once more with the new width.
    if stored.is_none_or(|b| (b - buttons).abs() > 0.5) {
        ui.data_mut(|d| d.insert_temp(w_key, buttons));
        ui.ctx().request_repaint();
        // Final fix wave A1: on its first measure a row that would move was drawn at the full width; that pass is not
        // shown (`tab`). A row at the full width already, or one whose buttons changed, is.
        out.sizing |= stored.is_none() && lead_width(ui, p) + gaps + buttons + ROW_MARGIN < full;
    }
    if let Some(a) = l.or(r) {
        out.act = Some(a);
    }
}

pub fn tab(ui: &mut egui::Ui, model: &mut AppModel) {
    // The count comes from the same cached build as the list (K6), not a count per frame.
    let Listed {
        rows: list,
        checks,
        suggestions,
        hidden,
        hidden_problems,
        hideable,
        problem_rows,
        nif_group,
        set_notes,
        bulk,
        ..
    } = rows(ui, model, model.bottom.filter.clone());
    // Review E2: the set's notes under a set filter, else the tab's own cached count; neither scans a row on a
    // settled frame. Read once a frame (review E18): the first lines read it too.
    let tab_counts = cached_tab_counts(model);
    let notes = set_notes.unwrap_or(tab_counts.notes);
    let off = model.fix_off();
    let sets_off = model.sets_read_only_reason();
    let mark_off = model.mark_off_reason();
    let mut act = None;
    let label =
        |k: &String| crate::model::bottom::cached_scope_label(model, k, model.bottom.name_kind);
    let (pill_on, pill_to) = checks_pill(&model.bottom.filter);
    let (notes_on, notes_to) = notes_pill(&model.bottom.filter);
    if model.bottom.filter.is_some()
        || checks > 0
        || notes > 0
        || suggestions > 0
        || hideable
        || !bulk.is_empty()
    {
        ui.horizontal(|ui| {
            // Note FB9 (owner amendment A): the project's suggestions, one undo step; written by Save.
            if suggestions > 0 {
                let b = ui
                    .add_enabled(
                        off.is_none(),
                        egui::Button::new(format!("Accept all suggestions ({suggestions})")),
                    )
                    .on_hover_text(if model.bottom.filter.is_some() {
                        "Set every texture in the whole project that has a suggested type to it, not only the \
                         listed ones; the others stay listed"
                    } else {
                        "Set every texture that has a suggested type to it; the others stay listed"
                    })
                    .on_disabled_hover_text(off.as_deref().unwrap_or_default());
                if b.clicked() {
                    act = Some(Act::AcceptAll);
                }
            }
            // The chip and what its × leaves (the Checks pill stays as it is).
            let chip = match &model.bottom.filter {
                Some(ProblemsFilter::Undecided) => Some(("Undecided only ×".to_string(), None)),
                Some(ProblemsFilter::Set(k)) => Some((format!("Set: {} ×", label(k)), None)),
                Some(ProblemsFilter::SetChecks(k)) => {
                    Some((format!("Set: {} ×", label(k)), Some(ProblemsFilter::Checks)))
                }
                Some(ProblemsFilter::SetNotes(k)) => {
                    Some((format!("Set: {} ×", label(k)), Some(ProblemsFilter::Notes)))
                }
                None | Some(ProblemsFilter::Checks | ProblemsFilter::Notes) => None,
            };
            if let Some((text, back)) = chip {
                if ui.button(text).clicked() {
                    act = Some(Act::Filter(back));
                }
            }
            // Note FC3 (CL18 amended): one count, on the tab; checks are a filter pill of it (rule 6.5).
            if checks > 0 || pill_on {
                let r = ui
                    .add(egui::Button::selectable(pill_on, CHECKS_PILL).frame_when_inactive(true))
                    .on_hover_text("Show only the artist checks' rows");
                if r.clicked() {
                    act = Some(Act::Filter(pill_to.clone()));
                }
            }
            // Review E2: kept while on, as Checks, so a filter with no note left can still be turned off.
            if notes > 0 || notes_on {
                let r = ui
                    .add(
                        egui::Button::selectable(notes_on, format!("{NOTES_PILL} ({notes})"))
                            .frame_when_inactive(true),
                    )
                    .on_hover_text(
                        "Rows that need nothing from you: what a default did, and rows you marked as intended. \
                         They never count against Ready. Notes with a button also show in the main list.",
                    );
                if r.clicked() {
                    act = Some(Act::Filter(notes_to.clone()));
                }
            }
            if hideable {
                if let Some(a) = kinds_menu(ui, model, hidden) {
                    act = Some(a);
                }
            }
            // Note NS6: a pointer click only, so Enter on the focused button marks nothing.
            if !bulk.is_empty()
                && click_only_button(
                    ui,
                    egui::Button::new(format!("Mark {} shown as intended", bulk.len())),
                    None,
                    "Marks the problem rows shown now. Each one stops counting against Ready; Undo mark on a row \
                     brings it back.",
                    mark_off.as_deref(),
                )
            {
                act = Some(Act::MarkMany(bulk.clone()));
            }
        });
    }
    let lines = first_lines(
        &LineCounts {
            worklist: matches!(model.bottom.filter, None | Some(ProblemsFilter::Set(_))),
            notes_list: matches!(
                model.bottom.filter,
                Some(ProblemsFilter::Notes | ProblemsFilter::SetNotes(_))
            ),
            empty: list.is_empty(),
            hidden,
            hidden_problems,
            problem_rows,
            notes,
        },
        tab_counts,
    );
    if let Some(text) = lines.hidden {
        // Wraps at a narrow window, so the whole sentence stays on screen and in its name (rule 3.4).
        ui.add(egui::Label::new(egui::RichText::new(text).weak()).wrap());
    }
    if let Some(text) = lines.plain {
        ui.weak(text);
    }
    let row_h = ui.spacing().interact_size.y;
    let nif_problems = nif_group.len();
    let heading = (!nif_group.is_empty()).then_some(nif_group.start);
    let m = &*model;
    // Review Focus 5: the focused row left the list (its question was answered) and egui dropped the focus, so the
    // row now at its index takes it, or the last row.
    let focus_key = egui::Id::unique(ROW_FOCUS);
    let last: Option<(egui::Id, usize)> = ui.data(|d| d.get_temp(focus_key));
    let focused = ui.memory(|mem| mem.focused());
    if let (None, Some((rid, i)), Some(end)) = (focused, last, list.len().checked_sub(1)) {
        if !list.iter().any(|p| row_id(p) == rid) {
            let to = row_id(&list[i.min(end)]);
            ui.memory_mut(|mem| mem.request_focus(to));
        }
    }
    // Review E4: a row `focus_row` asked for, taken on this draw: scrolled to the top of the list, so it is drawn.
    let fix_key = egui::Id::unique(FOCUS_FIX);
    let taken = ui.data_mut(|d| {
        let id = d.get_temp::<egui::Id>(fix_key);
        d.remove::<egui::Id>(fix_key);
        id
    });
    let fix_focus = taken.and_then(|id| list.iter().position(|p| row_id(p) == id).map(|i| (id, i)));
    // Note RB2: a low panel has less room than egui's 64 px least scroll height.
    let mut area = egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .min_scrolled_height(0.0);
    if let Some((_, i)) = fix_focus {
        let display_row = i + usize::from(heading.is_some_and(|h| h <= i));
        area =
            area.vertical_scroll_offset(display_row as f32 * (row_h + ui.spacing().item_spacing.y));
    }
    let rows_in = RowsIn {
        m,
        list: &list[..],
        off: off.as_deref(),
        sets_off: sets_off.as_deref(),
        mark_off: mark_off.as_deref(),
        fix_focus,
    };
    let mut out = RowsOut {
        act,
        focus_now: None,
        sizing: false,
    };
    area.show_rows(
        ui,
        row_h,
        list.len() + usize::from(heading.is_some()),
        |ui, range| {
            for i in range {
                if heading == Some(i) {
                    let text = format!("From the NIF you are editing ({nif_problems})");
                    ui.add_sized(
                        [ui.available_width(), row_h],
                        egui::Label::new(egui::RichText::new(text).strong())
                            .halign(egui::Align::Min)
                            .truncate(),
                    );
                } else {
                    let row = i - usize::from(heading.is_some_and(|h| h < i));
                    row_ui(ui, &rows_in, row, &mut out);
                }
            }
        },
    );
    let RowsOut {
        act,
        focus_now,
        sizing,
    } = out;
    // Final fix wave A1: the pass that measured a new row's buttons is discarded, as egui's `Grid` does on its first
    // measure, so the row is first shown with its buttons in place. The next pass reads the stored widths and asks
    // for none (egui allows at most `max_passes`). The `focus_row` this pass took and removed is put back, so the kept
    // pass reads it too (the focus request and scroll offset this pass made are in egui's memory already).
    if sizing {
        ui.ctx().request_discard("Problems row width");
        if let Some(id) = taken.filter(|_| ui.ctx().will_discard()) {
            ui.data_mut(|d| d.insert_temp(fix_key, id));
        }
    }
    // Kept while a row has focus, and over the frame its row leaves the list (egui drops the focus at that frame's
    // end; the next frame moves it, so ask for that frame).
    let keep = focus_now.or(last.filter(|(rid, _)| focused == Some(*rid)));
    if keep.is_some() && focus_now.is_none() {
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| {
        if let Some(v) = keep {
            d.insert_temp(focus_key, v);
        } else {
            d.remove::<(egui::Id, usize)>(focus_key);
        }
    });
    // Every click-through lands in the Textures view.
    match act {
        Some(Act::Affected(keys)) => super::navigate(ui.ctx(), model, move |_, model| {
            model.select_affected(&keys);
        }),
        Some(Act::Texture(k, field)) => super::navigate(ui.ctx(), model, move |ctx, model| {
            model.select_linked_item(&k);
            super::header::set_meshes_view(ctx, false);
            // Once, on the click: the request and the group's forced open come after `select_item`, which clears any
            // older request.
            if let Some(field) = field {
                model.go_to_field(&k, field, ctx.cumulative_pass_nr());
            }
        }),
        Some(Act::Set(target, slot)) => {
            let views = crate::model::sets::views(model);
            match views.iter().find(|v| target.matches(v)) {
                Some(set) => {
                    let set = super::set_editor::SetRef::of(set);
                    super::set_editor::go_to_set(ui.ctx(), model, set, slot);
                }
                // Gone at the click already: the editor says so.
                None => super::navigate(ui.ctx(), model, move |_, m| m.go_to_target(target, slot)),
            }
        }
        Some(Act::File(k)) => super::navigate(ui.ctx(), model, move |ctx, m| {
            m.select_job(&k);
            super::header::set_meshes_view(ctx, false);
        }),
        Some(Act::AlsoFile(k)) => {
            let file = model
                .export
                .also_outputs
                .get(&k)
                .map(std::path::PathBuf::from)
                .or_else(|| model.also_file(&k));
            match file {
                Some(f) => {
                    if let Err(e) = model.reveal(&f) {
                        model.status_line = e;
                    }
                }
                None => model.status_line = format!("{k} is not on disk"),
            }
        }
        Some(Act::Pick(r @ RowPick::Select(_))) => {
            super::navigate(ui.ctx(), model, move |_, m| apply(m, r))
        }
        Some(Act::Pick(r)) => apply(model, r),
        Some(Act::Apply(fix, at)) => run_fix(ui.ctx(), model, fix, at),
        Some(Act::Filter(f)) => model.bottom.filter = f,
        Some(Act::AcceptAll) => model.accept_all_suggestions(),
        Some(Act::HideKind(code, hide)) => model.set_kind_hidden(code, hide),
        Some(Act::Mark(key, on, row)) => model.mark_intended(key, on, &row),
        Some(Act::MarkMany(rows)) => model.mark_intended_many(&rows),
        Some(Act::Shader(id, s)) => model.set_shader(&id, Some(s)),
        None => {}
    }
}

/// `apply_fix`, for a fix that leads to another panel once the docked tool lets go of its field.
pub(super) fn run_fix(ctx: &egui::Context, model: &mut AppModel, fix: Fix, at: At) {
    match fix {
        Fix::FixPath(target, field) => {
            // Taken now: a plan can give the row's key away while the field commits.
            let views = crate::model::sets::views(model);
            let set = views
                .iter()
                .find(|v| target.matches(v))
                .map(super::set_editor::SetRef::of);
            super::navigate(ctx, model, move |ctx, m| {
                let target = match set {
                    Some(s) => {
                        let Some(now) = s.resolve_or_notify(m) else {
                            return;
                        };
                        now
                    }
                    None => target,
                };
                apply_fix(ctx, m, Fix::FixPath(target, field), at);
            });
        }
        Fix::ShowNifTab(..) | Fix::ChoosePreset | Fix::ChooseMode => {
            super::navigate(ctx, model, move |ctx, m| apply_fix(ctx, m, fix, at));
        }
        _ => apply_fix(ctx, model, fix, at),
    }
}

/// What a row's fix button does (Note FC3). Only the writes named in Review Focus 3 write, and only from this click.
fn apply_fix(ctx: &egui::Context, model: &mut AppModel, fix: Fix, at: At) {
    match fix {
        Fix::RemoveMissing(miss) => {
            if let At::Set { id, .. } = at {
                if let Err(why) = model.remove_missing(&id, &miss) {
                    model.status_line = why;
                }
            }
        }
        Fix::RebuildZ(k) => model.set_field(&k, "channels.reconstruct_z", json!(true)),
        Fix::OpenFolder(p) => model.shell.push(ShellRequest::Open(p)),
        Fix::TreatAsOpenGl(k) => {
            model.decide(&k, Answer::Green(engine::config::GreenConvention::Opengl))
        }
        Fix::TurnFeatureOff(id, f) => model.turn_feature_off(&id, f),
        // Its buttons ask for `TurnFeatureOff` (`fix_button`).
        Fix::FeatureClash(..) => {}
        Fix::FixPath(target, field) => {
            model.go_to_target(target, None);
            let active = model.resolved_selection();
            let id = active.view().map(|v| v.id.clone());
            if let Some(id) = id {
                super::set_editor::focus_set_field(ctx, model, &id, &field);
            }
        }
        Fix::UndoLast => model.undo(),
        Fix::ShowNifTab(p, t, f, on) => model.nif_tab_request = Some((p, t, f, on)),
        Fix::ChoosePreset => {
            super::header::set_meshes_view(ctx, false);
            model.choose_preset = Some(ctx.cumulative_pass_nr());
        }
        Fix::ChooseMode => {
            super::header::set_meshes_view(ctx, false);
            model.open_settings_tab();
        }
        Fix::ShowAlsoOptions => model.show_also_options(),
        Fix::UseDefault(path) => model.use_default(&path),
        // Note FC10: each writes from this click only (Review Focus 3); a refusal goes to the status line.
        Fix::OpenInEditor(p) => model.shell.push(ShellRequest::Open(p)),
        Fix::TargetFile { path, folder, .. } => {
            let path = if folder && !path.is_dir() {
                path.parent().unwrap_or(&path).to_owned()
            } else {
                path
            };
            model.shell.push(ShellRequest::Open(path));
        }
        Fix::ReloadTargets => model.replan(),
        Fix::Reload => model.request_reload(),
        Fix::ClearReadOnly(p) => {
            if let Err(why) = model.clear_read_only_flag(&p) {
                model.status_line = why;
            }
        }
        Fix::TagAsGrass(k) => model.tag_as_grass(&k),
        Fix::StraightAlpha(k) => model.set_field(&k, "alpha.exr_straight", json!(true)),
        Fix::RemoveMatch(id, n) => model.set_json_value(&id, &format!("match{n}"), None),
        Fix::Unlink(set, n, _) => model.menu_picked(MenuAction::Slot {
            set,
            n,
            cmd: SlotCommand::RemoveSlotKey,
        }),
        Fix::UsePath(set, n, offer, _) => model.menu_picked(MenuAction::UsePath { set, n, offer }),
        Fix::UseRecordPaths(id) => {
            if let Err(why) = model.use_record_paths(&id) {
                model.status_line = why;
            }
        }
        Fix::RemoveAliases(file, _) => {
            if let Err(why) = model.remove_preset_aliases(&file) {
                model.status_line = why;
            }
        }
        Fix::RemoveUnmatched(keys) => model.remove_unmatched_keys(&keys),
        Fix::ParallaxOff(k) => model.set_field(&k, "alpha.parallax", json!(false)),
        Fix::ChangeType { item, to, .. } => model.set_field(&item, "subtype", json!(to)),
        Fix::RemoveMember { set_id, item } => {
            if let Err(why) = model.remove_member(&set_id, &item) {
                model.status_line = why;
            }
        }
        // Their buttons ask for `Act::Shader` and `Act::Pick` (`fix_button`).
        Fix::ChangeShader(_) | Fix::SetType(_) | Fix::GoToLender(..) => {}
        Fix::ShareInstead {
            item,
            from,
            kind,
            existing,
            ..
        } => {
            if let At::Set { id, .. } = at {
                if let Err(why) = model.replace_borrow(&item, &from, &id, kind, &existing) {
                    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("share-refused"), why));
                }
            }
        }
        Fix::ClearRecipe(k) => model.clear_packing_recipe(&k),
        Fix::KeepAlpha { table, .. } => {
            if let (At::Texture(key), Ok(table)) = (at, table) {
                if let Err(why) = model.keep_alpha_shown(&key, Some(&table)) {
                    model.status_line = why;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Review E18 fix round 1, item 1: a Set filter whose only hidden row is a note with a button, while another set
    /// hides problem rows. The empty text is about this list, which hid no problem, so it is the plain hidden-rows
    /// text; the hidden line keeps the project's numbers. End to end: `problems_notes::
    /// a_sets_hidden_note_with_a_button_keeps_the_hidden_rows_text`.
    #[test]
    fn first_line_empty_text_follows_this_lists_hidden_problems() {
        let set = LineCounts {
            worklist: true,
            notes_list: false,
            empty: true,
            hidden: 1,
            hidden_problems: 0,
            problem_rows: 0,
            notes: 0,
        };
        let project = TabCounts {
            problems: 0,
            hidden: 2,
            notes: 0,
            hidden_kinds: 1,
        };
        let lines = first_lines(&set, project);
        assert_eq!(
            lines.plain.as_deref(),
            Some("Every row here is hidden — see Kinds"),
            "this list hid no problem row"
        );
        assert_eq!(
            lines.hidden.as_deref(),
            Some("1 kind hidden in this project (2 rows). Hidden rows still count for Ready.")
        );
        let hid_a_problem = LineCounts {
            hidden_problems: 1,
            ..set
        };
        assert_eq!(
            first_lines(&hid_a_problem, project).plain.as_deref(),
            Some("Every problem here is hidden. Open Kinds ▾ to show them.")
        );
    }
}
