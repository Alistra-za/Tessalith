//! The artist checks (v2, DECISIONS Note CL): one pure function per check turns the engine's cached check stats
//! into `CHK-*` warnings, gated by the `[checks]` switches. Results live only in `AppModel`'s check maps: never in
//! `TextureItem::warnings` or `SetView::set_warnings`, so they never change "ready" (owner answer 1).
use super::sets::{feature_slots, SlotFill, SlotKind};
use super::AppModel;
use crate::pgp::settings::{feature_on, Feature, Settings};
use crate::settings::ChecksSettings;
use engine::analyse::{Analysis, ChannelStats};
use engine::checks::{BandCounts, CheckStats};
use engine::codes::{Code, Warning};
use engine::config::{ChannelKind, NormalFamily, Subtype};
use engine::policy::ResolvedJob;
use engine::presets::AlphaContent;
use engine::shader::Shader;
use serde_json::Value;
use std::collections::HashMap;

/// Green guess: the flipped curl is under this ratio of the as-stored curl.
pub const GREEN_RATIO: f64 = 0.5;
/// Green guess: below this as-stored curl the map is too flat to judge.
pub const CURL_FLOOR: f64 = 1e-4;
/// Parallax: a share at the clipping codes above this warns.
pub const CLIP_SHARE: f64 = 0.10;
/// Parallax: a share of steep neighbour steps above this warns. 0.01 flagged 7 % of `_p` (CL8).
pub const STEEP_SHARE: f64 = 0.03;
/// Parallax: a height whose max − min is under this many codes uses too little of its range.
pub const RANGE_USE_CODES: f64 = 16.0;
/// Landscape displacement scales further apart than this factor are flagged.
pub const SCALE_FACTOR: f64 = 2.0;

/// The check a `CHK-*` code belongs to; its switch hides it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    LowDetail,
    Green,
    Parallax,
}

/// Every `CHK-*` code's check; `None` for any other code.
pub fn check_of(code: Code) -> Option<Check> {
    Some(match code {
        Code::ChkLowDetail => Check::LowDetail,
        Code::ChkGreenGuess | Code::ChkZSign => Check::Green,
        Code::ChkParallax | Code::ChkParallaxScale => Check::Parallax,
        _ => return None,
    })
}

/// Whether `c`'s switch is on.
pub fn switch_on(on: &ChecksSettings, c: Check) -> bool {
    match c {
        Check::LowDetail => on.low_detail,
        Check::Green => on.green,
        Check::Parallax => on.parallax,
    }
}

/// What a set's height map is judged against (spec, "Parallax height standards").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeightNeutral {
    /// 0.5: vanilla, CPM and PBR parallax.
    Half,
    /// 1.0: the PBR multilayer inner layer (coat parallax); 0 is the maximum recess.
    White,
    /// Vanilla multilayer: the layer alpha is a thickness, not a height.
    NotHeight,
}

/// `resolved` is the set's settings through `auto_flags::resolved`, so a `_cnr`'s auto multilayer counts (X-S1).
pub fn height_neutral(shader: Option<Shader>, resolved: &Settings) -> HeightNeutral {
    match shader {
        Some(Shader::Pbr)
            if feature_on(resolved, Feature::Multilayer)
                && resolved.get("coat_parallax").and_then(Value::as_bool) == Some(true) =>
        {
            HeightNeutral::White
        }
        Some(Shader::Multilayer) => HeightNeutral::NotHeight,
        _ => HeightNeutral::Half,
    }
}

/// `n / d`, 0.0 when `d` is 0.
fn share(n: u64, d: u64) -> f64 {
    if d == 0 {
        0.0
    } else {
        n as f64 / d as f64
    }
}

fn pct(s: f64) -> String {
    format!("{:.0}", s * 100.0)
}

/// Whether a flow is packed into the job's normal (Note PP). Its blue and alpha are the flow, so its checks read
/// `TextureItem::source_normal`.
fn packs_flow(job: &ResolvedJob) -> bool {
    super::helpers::packed_flow(job).is_some()
}

/// Note PQ5: whether the green checks read `job`. A dual-vector normal's blue is not Z; a normal with a packed flow is
/// judged by its source normal's stats.
fn green_checked(job: &ResolvedJob) -> bool {
    matches!(
        job.profile.subtype.normal_family(),
        Some(NormalFamily::Tangent(_) | NormalFamily::ModelSpace)
    ) || packs_flow(job)
}

/// Checks 4 and 5 of one texture, from its cached stats: `a` is of the job's image, or of the source normal's where
/// [`packs_flow`]. Empty without stats.
pub fn texture_checks(
    job: &ResolvedJob,
    a: &Analysis,
    neutral: HeightNeutral,
    on: &ChecksSettings,
) -> Vec<Warning> {
    let Some(s) = &a.checks else {
        return vec![];
    };
    let st = job.profile.subtype;
    let mut out = vec![];
    if on.green && green_checked(job) {
        // Review E10: Rebuild Z (`reconstruct_z`) writes a blue that points out of the surface, so the check is done.
        if st != Subtype::Msn
            && !s.two_channel
            && s.texels > 0
            && a.channels[2].mean < 0.5
            && !job.profile.channels.reconstruct_z
        {
            out.push(Warning::new(
                Code::ChkZSign,
                format!(
                    "normal: blue averages {:.2}, so most normals point into the surface (Z sign)",
                    a.channels[2].mean
                ),
            ));
        }
        if let Some(c) = s.curl {
            if c.as_stored > CURL_FLOOR
                && c.flipped < GREEN_RATIO * c.as_stored
                && !job.profile.channels.flip_green
            {
                out.push(Warning::new(
                    Code::ChkGreenGuess,
                    "normal: the green channel looks flipped (curl test); if the lighting looks inverted, treat \
                     it as OpenGL (Green direction in the texture's settings)",
                ));
            }
        }
    }
    if on.parallax {
        out.extend(parallax_checks(job, a, s, neutral));
    }
    // Note CO (X-S6): a finding on a generated map says so.
    let stem = job.input.file_stem().unwrap_or_default().to_string_lossy();
    if engine::group::is_generated(&stem) {
        for w in out.iter_mut().filter(|w| w.code == Code::ChkParallax) {
            w.message = format!("generated: {}", w.message);
        }
    }
    out
}

/// Check 5 on a `_p` (R) or a CPM `_m` with parallax on (A). An R8 / BC4 `_p` decodes with A = 255, so A is never
/// read for a `_p`.
fn parallax_checks(
    job: &ResolvedJob,
    a: &Analysis,
    s: &CheckStats,
    neutral: HeightNeutral,
) -> Vec<Warning> {
    let st = job.profile.subtype;
    let cpm = st == Subtype::ComplexMaterial;
    let what = match st {
        Subtype::Height => "_p",
        // CL1 (review M2): without source alpha A reads 1.0 everywhere, so its bands say nothing; the engine's
        // ALPHA-PARALLAX-NO-ALPHA already names that case.
        Subtype::ComplexMaterial
            if job.profile.alpha.parallax == Some(true) && a.alpha != AlphaContent::None =>
        {
            "_m alpha"
        }
        _ => return vec![],
    };
    let Some(h) = st.channel_of(ChannelKind::Height) else {
        return vec![];
    };
    let (c, b): (&ChannelStats, &BandCounts) = (&a.channels[h], &s.bands[h]);
    if neutral == HeightNeutral::NotHeight || s.texels == 0 {
        return vec![];
    }
    let n = s.texels;
    let mut out = vec![];
    let mut warn = |m: String| out.push(Warning::new(Code::ChkParallax, m));
    let used = f64::from(c.max - c.min);
    if used < RANGE_USE_CODES / 255.0 {
        warn(format!(
            "{what} uses only {:.0}/255 of its range: the parallax will look flat",
            used * 255.0
        ));
    }
    match neutral {
        HeightNeutral::Half if share(b.eq0 + b.eq255, n) > CLIP_SHARE => warn(format!(
            "{} % of {what} is clipped at 0 or 255",
            pct(share(b.eq0 + b.eq255, n))
        )),
        HeightNeutral::White if share(b.eq0, n) > CLIP_SHARE => warn(format!(
            "{} % of {what} is clipped at 0, the maximum recess",
            pct(share(b.eq0, n))
        )),
        _ => {}
    }
    if cpm && share(b.le4 + b.ge251, n) > CLIP_SHARE {
        warn(format!(
            "{} % of {what} is at or below 4/255 or at or above 251/255: parallax is off there",
            pct(share(b.le4 + b.ge251, n))
        ));
    }
    if neutral == HeightNeutral::Half && c.mean > 0.75 {
        warn(format!(
            "{what} is mostly white: with a 0.5 neutral it reads as raised everywhere"
        ));
    }
    if let Some(st) = s.steep.filter(|&st| st > STEEP_SHARE) {
        warn(format!(
            "{} % of {what}'s neighbour steps jump by 32/255 or more: expect stretched texels at the edges",
            pct(st)
        ));
    }
    out
}

/// The keys whose scale is more than `SCALE_FACTOR` from the rest: both of a pair, else against the lower median.
/// Scales that are not finite or `<= 0` are left out.
pub fn scale_outliers(scales: &[(String, f64)]) -> Vec<String> {
    let ok: Vec<&(String, f64)> = scales
        .iter()
        .filter(|(_, s)| s.is_finite() && *s > 0.0)
        .collect();
    if ok.len() < 2 {
        return vec![];
    }
    if ok.len() == 2 {
        let (a, b) = (ok[0].1, ok[1].1);
        return if a.max(b) / a.min(b) > SCALE_FACTOR {
            ok.iter().map(|(k, _)| k.clone()).collect()
        } else {
            vec![]
        };
    }
    let mut v: Vec<f64> = ok.iter().map(|(_, s)| *s).collect();
    v.sort_by(f64::total_cmp);
    let m = v[(v.len() - 1) / 2];
    ok.iter()
        .filter(|(_, s)| (s / m).max(m / s) > SCALE_FACTOR)
        .map(|(k, _)| k.clone())
        .collect()
}

/// The check results by item key and by set key, and what they were computed from.
#[derive(Default)]
pub(crate) struct CheckState {
    items: HashMap<String, Vec<Warning>>,
    sets: HashMap<String, Vec<Warning>>,
    /// (plans applied, sets document revision, switches) of the last refresh (K1).
    key: Option<(u64, u64, ChecksSettings)>,
    /// Bumped whenever `items` is replaced by a plan or cleared by a new folder.
    pub plans_applied: u64,
}

fn filled(slots: &std::collections::BTreeMap<SlotKind, SlotFill>, k: SlotKind) -> bool {
    slots.get(&k).is_some_and(SlotFill::is_filled)
}

impl AppModel {
    /// The check results of item `item_key`, Info included.
    pub fn check_warnings(&self, item_key: &str) -> &[Warning] {
        let found = (self.check_state.items.get(item_key)).map_or(&[][..], Vec::as_slice);
        // Note PQ5: results wait for the full plan, but a fast re-plan's retype to a type the green checks skip must not
        // keep offering their fixes (Treat as OpenGL would flip hair's green). A list with a green result is a normal's,
        // which has no other check result, so the whole list goes.
        let stale = found.iter().any(|w| check_of(w.code) == Some(Check::Green))
            && (self.item(item_key).and_then(|i| i.job.as_ref()))
                .is_some_and(|j| !green_checked(j));
        if stale {
            &[]
        } else {
            found
        }
    }

    /// The set-level check results of engine set `set_key` (CHK-PARALLAX-SCALE).
    pub fn set_check_warnings(&self, set_key: &str) -> &[Warning] {
        self.check_state
            .sets
            .get(set_key)
            .map_or(&[], Vec::as_slice)
    }

    /// Change the switches and save them; the next `poll` recomputes the results (no re-plan).
    pub fn set_checks(&mut self, c: ChecksSettings) {
        let refresh = self.settings.checks.low_detail != c.low_detail;
        self.settings.checks = c;
        if refresh {
            self.invalidate_currency();
            self.request_currency();
        }
        self.save_settings();
    }

    /// Recompute the check maps when a plan landed, the sets document changed or a switch moved; then every
    /// cache that reads the results sees the new rows. Its key omits `items_rev` so the refresh cannot re-run itself.
    pub(super) fn refresh_checks(&mut self) -> bool {
        let doc = self
            .sets_doc
            .as_ref()
            .map_or(0, crate::sets_doc::SetsDoc::rev);
        let key = (self.check_state.plans_applied, doc, self.settings.checks);
        if self.check_state.key == Some(key) {
            return false;
        }
        self.check_state.key = Some(key);
        let on = self.settings.checks;
        let views = super::sets::views(self);
        let mut neutral = HashMap::new();
        let mut scales = vec![];
        let mut items: HashMap<String, Vec<Warning>> = HashMap::new();
        for v in views.iter().filter(|v| !v.key.is_empty()) {
            let shader = v
                .shader_choice
                .as_ref()
                .or_else(|| v.shader.as_ref().map(|p| &p.shader))
                .and_then(|s| s.builtin());
            let resolved = super::auto_flags::resolved_for(
                v.json,
                feature_slots(v),
                &v.settings,
                &super::auto_flags::hint(self, v),
            );
            neutral.insert(v.key.as_str(), height_neutral(shader, &resolved));
            if matches!(shader, Some(Shader::Landscape | Shader::PbrLandscape))
                && filled(feature_slots(v), SlotKind::Height)
            {
                // The texture-set block's displacementScale is already overlaid into the set's settings.
                let s = resolved
                    .get("displacement_scale")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0);
                scales.push((v.key.clone(), s));
            }
        }
        for i in &self.items {
            let Some(job) = &i.job else {
                continue;
            };
            let image = if packs_flow(job) {
                &i.source_normal
            } else {
                &i.analysis
            };
            let Some(a) = image else {
                continue;
            };
            let n = i
                .set_key
                .as_deref()
                .and_then(|k| neutral.get(k))
                .copied()
                .unwrap_or(HeightNeutral::Half);
            let ws = texture_checks(job, a, n, &on);
            if !ws.is_empty() {
                items.insert(i.key.clone(), ws);
            }
        }
        let mut sets: HashMap<String, Vec<Warning>> = HashMap::new();
        if on.parallax {
            for k in scale_outliers(&scales) {
                let s = scales.iter().find(|(x, _)| *x == k).map_or(1.0, |p| p.1);
                sets.entry(k).or_default().push(Warning::new(
                    Code::ChkParallaxScale,
                    format!(
                        "displacement scale {s} is more than {SCALE_FACTOR}× from the other landscape sets': heights will not match where they meet"
                    ),
                ));
            }
        }
        self.check_state.items = items;
        self.check_state.sets = sets;
        // Final fix I2: the checks change Problems' rows only; the set views of this plan stay.
        self.rows_changed();
        true
    }
}

/// "Checks: 3 warnings on 1 texture and 1 set; see Problems" (preflight K19).
pub fn summary_text(n: usize, textures: usize, sets: usize) -> String {
    let pl = |c: usize, w: &str| format!("{c} {w}{}", if c == 1 { "" } else { "s" });
    let on = match (textures, sets) {
        (t, 0) => pl(t, "texture"),
        (0, s) => pl(s, "set"),
        (t, s) => format!("{} and {}", pl(t, "texture"), pl(s, "set")),
    };
    format!("Checks: {} on {on}; see Problems", pl(n, "warning"))
}

/// The end-of-export line: the Warning-level check rows in Problems (item, set and export-row results; the
/// Info-level green guess is a row since Note FC3 but is not counted here). `None` when there are none. It covers
/// what this export wrote: once the export has rows, only the textures (and sets with a member) that have one are
/// counted; with no rows it covers the whole project. A texture counts once, whether its rows are keyed by item or
/// by job (CL19).
pub fn checks_summary(m: &AppModel) -> Option<String> {
    use super::bottom::{counts_as_check, problems, At};
    use std::collections::HashSet;
    let exported: HashSet<&str> = m
        .export
        .rows
        .iter()
        .filter(|r| !r.also)
        .map(|r| r.job_key.as_str())
        .collect();
    let all = m.export.rows.is_empty();
    // Final review M7: one map, not a scan of the items per File row (reversed, so the first item wins, as `find` did).
    let item_of: HashMap<&str, &str> = m
        .items
        .iter()
        .rev()
        .map(|i| (i.job_key.as_str(), i.key.as_str()))
        .collect();
    let wrote = |item: &str| {
        all || m
            .item(item)
            .is_some_and(|i| exported.contains(i.job_key.as_str()))
    };
    let views = super::sets::views(m);
    let (mut textures, mut sets) = (HashSet::new(), HashSet::new());
    let mut n = 0;
    // The green guess is an engine Info result that FC3 lists as a row for its button; it is not a warning. A marked
    // result is a note, as the Checks pill counts it (`counts_as_check`, final fix wave A6).
    let warning = |p: &&super::bottom::Problem| {
        counts_as_check(p) && p.code != Some(engine::codes::Code::ChkGreenGuess)
    };
    for p in problems(m).iter().filter(warning) {
        match &p.at {
            At::Texture(k) if wrote(k) => {
                textures.insert((false, k.clone()));
            }
            At::File(j) => {
                textures.insert((
                    false,
                    item_of.get(j.as_str()).copied().unwrap_or(j).to_string(),
                ));
            }
            At::AlsoFile(j) => {
                textures.insert((true, j.clone()));
            }
            At::Set { key, .. }
                if views
                    .iter()
                    .any(|v| &v.key == key && v.members.iter().any(|k| wrote(k))) =>
            {
                sets.insert(key.clone());
            }
            _ => continue,
        }
        n += 1;
    }
    (n > 0).then(|| summary_text(n, textures.len(), sets.len()))
}
