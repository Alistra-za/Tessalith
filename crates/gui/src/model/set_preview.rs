//! The live set preview (P1-A, spec §2.3, 02): the Textures view's own 3D panel, showing the selected set on a game
//! mesh patched in memory as PGPatcher 2.3.1 would patch it (`pgpsim`), with this session's encodes of the set's
//! textures. No egui types; `ui::set_preview` draws it.
//!
//! Part 1: per-member preview encodes → DDS bytes served as `FileSource::Memory`, fresh/stale per member, paused
//! during an export. Results come back on this module's own channel, so `worker.rs` needs no new message.
use crate::model::cs_pbr::{self, CsBlock};
use crate::model::items::{ItemKind, ItemStatus, TextureItem};
use crate::model::preview::{extra_inputs_key, DEBOUNCE};
use crate::model::sets::views;
use crate::model::sets::{slot_shown, SetView, SlotFill, SlotKind, SlotShown};
use crate::model::viewport3d::FileSource;
use crate::model::viewport3d::{read_file, Content, Viewport3d};
use crate::model::AppModel;
use crate::model::ResolvedSelection;
use crate::model::SetTarget;
use crate::pgp::prefix::output_rel;
use crate::pgp::writer::EntryInput;
use crate::pgp::writer::{document, entry_node};
use engine::api::CancelToken;
use engine::config::{stores_two_channels, Format, Subtype};
use engine::dds::{
    dds_bytes, dxgi_format, header_bytes, read_dds, resolve_header, DdsDesc, ResolvedHeader,
};
use engine::decode::decode_level_rgba;
use engine::image::Rgba32F;
use engine::manifest::sha256_json;
use engine::policy::{ResolvedJob, SourceStamp};
use engine::session::{pack_key, Session};
use modscan::plugin_store::WinRec;
use modscan::store::{MatchRow, ShapeView, Store, TexKey};
use nif::material::MaterialState;
use nif::path::TexPath;
use pgpsim::{Badge, SimInput, SimResult};
use render3d::builtin::Builtin;
use render3d::{Glint, ParsedNif, ProjectedLayer, ShapeId, Variant};
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

/// Memory ids are process-wide: `FileSource::Memory` compares by id, across encoders.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// D5: the preview's encode size cap. The old `[render3d] set_preview_max` key in `gui.toml` is ignored (Note GJ8).
pub const DEFAULT_CAP: u32 = 2048;
/// Each job can hold a full-size float source and mip chain before the preview cap applies (Note TG1).
/// shortcut: the limit counts jobs, not bytes, so two 16K maps still load together. Maps up to 4K, the usual size, need
/// little beside that. Use a byte budget when a user's preview runs out of memory or starts to page.
const MAX_RUNNING: usize = 2;
pub const WAITS_FOR_EXPORT: &str = "Preview encoding waits for the export to finish";
pub const WAITS_FOR_PLAN: &str =
    "Preview encoding waits until sdc.toml is fixed and the folder is planned again";
const BLOCKED_ERROR: &str = "the texture has an error";
const BLOCKED_NOTHING: &str = "nothing to encode";

/// What a member's bytes are made of: the engine's full export path, or its prepared source chain uncompressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PreviewMode {
    #[default]
    Encoded,
    Source,
}

pub const MODE_LABEL_ENCODED: &str = "Encoded (exact export)";
pub const MODE_LABEL_SOURCE: &str = "Source (faster, no compression)";

impl PreviewMode {
    pub fn other(self) -> PreviewMode {
        match self {
            PreviewMode::Encoded => PreviewMode::Source,
            PreviewMode::Source => PreviewMode::Encoded,
        }
    }
}

/// The renderer's variant for a mode (P1-B contract: `Encoded` <-> `Variant::Encoded`, `Source` <-> `Variant::Source`).
pub fn variant_of(m: PreviewMode) -> Variant {
    match m {
        PreviewMode::Encoded => Variant::Encoded,
        PreviewMode::Source => Variant::Source,
    }
}

pub fn cap_text() -> String {
    format!("Preview at {DEFAULT_CAP} px, export writes full size")
}

/// The canonical render path (`textures/…`, lower case, `/`) of a texture path in any form.
pub fn canon(p: &str) -> String {
    nif::path::canon_texture_str(p).norm
}

/// Where a set the simulation cannot preview (D3) puts its textures: `textures/sdcpreview/<suffix>.dds`.
pub fn plain_path(kind: SlotKind) -> String {
    let s = kind.suffix();
    format!(
        "textures/sdcpreview/{}.dds",
        if s.is_empty() { "d" } else { s }
    )
}

/// What a slot member can give the preview.
#[derive(Debug, Clone)]
pub enum Source {
    Job(Box<ResolvedJob>),
    /// A DDS input: its own bytes (no encode, no cap).
    Dds(PathBuf),
    Blocked(&'static str),
}

/// 02 §2.3, mirroring `preview::classify`: a job to encode (`NeedsDecision` too: the suggested settings), a DDS
/// input's bytes, or nothing (an error, skipped, failed, or a raw map packed into another output).
pub fn source_of(item: &TextureItem) -> Source {
    if item.kind == ItemKind::Dds {
        return Source::Dds(item.input.clone());
    }
    if matches!(item.status, ItemStatus::Error(_)) {
        return Source::Blocked(BLOCKED_ERROR);
    }
    match &item.job {
        Some(job)
            if !matches!(
                item.status,
                ItemStatus::Skipped(_) | ItemStatus::Failed(_) | ItemStatus::PackedInto(_)
            ) =>
        {
            Source::Job(Box::new(job.clone()))
        }
        _ => Source::Blocked(BLOCKED_NOTHING),
    }
}

/// What makes the member's bytes: the profile plus the pack key or the source stamp, plus
/// [`extra_inputs_key`] (`preview.rs`'s private `signature`, re-implemented from pub engine items, 02 §2.4); for a DDS
/// input its path and stamp.
pub fn signature(item: &TextureItem) -> String {
    match &item.job {
        Some(job) if item.kind != ItemKind::Dds => {
            let p = sha256_json(&job.profile).unwrap_or_default();
            let head = match &job.pack {
                Some(pk) => {
                    format!("{p}:{}", pack_key(pk).unwrap_or_default())
                }
                None => format!("{p}:{:?}:{:?}", job.input, job.source),
            };
            let dates = super::job_sources(item).map(|(path, stamp)| undated(stamp, path));
            let dates: String = dates.collect();
            format!("{head}:{}{dates}", extra_inputs_key(job))
        }
        _ => {
            let date = undated(item.stamp, &item.input);
            format!("{:?}:{:?}:{:?}{date}", item.kind, item.input, item.stamp)
        }
    }
}

/// A file dated before 1970 has no `SourceStamp`: its signed date stands in, or another file of the same size would
/// keep the old picture.
fn undated(stamp: Option<SourceStamp>, path: &Path) -> String {
    if stamp.is_some() {
        return String::new();
    }
    let date = std::fs::metadata(path).and_then(|m| m.modified());
    format!(":{:?}", date.ok())
}

/// One filled slot of the selected set: its kind, the member item, what its bytes depend on, and every canonical
/// path the preview serves those bytes under.
#[derive(Debug, Clone, PartialEq)]
pub struct MemberSlot {
    pub kind: SlotKind,
    pub item: String,
    pub job_key: String,
    /// `ItemStatus` as text: a decision changes what is encoded.
    pub status: String,
    pub sig: String,
    pub paths: Vec<String>,
}

/// The set's filled slots (02 §1.1). With the PGPatcher entry (CS and a PBR set): the slot's path in
/// `entry.slots[slotN]` when sdc names it there (a borrowed slot, or a file another set owns, `pbr_export::slots_of`),
/// and for the set's own texture `<prefix>_<suffix>.dds`. The preview shows what the JSON carries (review E1): a
/// linked slot (`v.linked` with an item and a row) serves the linked file at the link's path, keyed by the row the
/// link fills (`Encoder.members` is keyed by kind, so no two slots leave here with one kind); the row's own file is
/// not served then, and neither is an own or borrowed file whose slot holds a link for another kind
/// (`SlotShown::Replaced`). A typed path naming no file pushes nothing: the own file under it keeps only its prefix
/// path and the view reads the game data for the rest. A link with no slot row is served nothing (`rowless_files`).
/// Without the entry (D3): [`plain_path`], no links.
/// Coat and fuzz share slot 7: both claim an explicit slot-7 path, and the later one wins in
/// [`Encoder::memory_sources`].
pub fn member_slots(m: &AppModel, v: &SetView, entry: Option<&EntryInput>) -> Vec<MemberSlot> {
    // The links' files first: each takes its row, and the row's own fill is then left out.
    let mut linked_out: Vec<MemberSlot> = vec![];
    // The plain preview has no entry, even when its SetView carries links.
    if entry.is_some() {
        for link in v.linked.values() {
            let Some(key) = &link.item else {
                continue;
            };
            // shortcut: no SlotKind uses game slot 5, so a link there is known to exist (`rowless_files`) and not drawn.
            // Serve it when members can be keyed by game slot.
            let Some(row) = link.row else {
                continue;
            };
            // Links are unique per game slot and each destination row belongs to one game slot.
            let Some(item) = m.item(key) else {
                continue;
            };
            linked_out.push(MemberSlot {
                kind: row,
                item: key.clone(),
                job_key: item.job_key.clone(),
                status: format!("{:?}", item.status),
                sig: signature(item),
                paths: vec![canon(&link.path)],
            });
        }
    }
    let mut out = vec![];
    for (kind, fill) in &v.slots {
        if matches!(kind, SlotKind::Extra(_)) {
            continue;
        }
        let (key, own) = match fill {
            SlotFill::Own { item } => (item, true),
            SlotFill::Borrowed { item, .. } => (item, false),
            SlotFill::Empty => continue,
        };
        let Some(item) = m.item(key) else {
            continue;
        };
        let shown = slot_shown(v, *kind);
        // Note RG2: a link whose texture is gone shows nothing, not the file under it.
        let gone = matches!(shown, SlotShown::Linked(l) if l.broken.is_some());
        if matches!(shown, SlotShown::Replaced { .. })
            || gone
            || linked_out.iter().any(|s| s.kind == *kind)
        {
            continue;
        }
        let mut paths = vec![];
        match entry {
            None => paths.push(plain_path(*kind)),
            Some(e) => {
                // The XPMF maps and the skin members have no `slotN`: only their own prefix path.
                let n = kind.game_slot();
                let user = n.is_some_and(|n| {
                    v.settings
                        .get(&format!("slot{n}"))
                        .is_some_and(|x| x.is_string())
                });
                let entry_path = n.and_then(|n| e.slots.get(&n));
                if let Some(p) = entry_path.filter(|p| !user && !p.is_empty()) {
                    paths.push(canon(p));
                }
                if let (true, Some(pre)) = (own, &v.prefix) {
                    let p = canon(&output_rel(pre, kind.suffix()).to_string_lossy());
                    if !paths.contains(&p) {
                        paths.push(p);
                    }
                }
            }
        }
        out.push(MemberSlot {
            kind: *kind,
            item: key.clone(),
            job_key: item.job_key.clone(),
            status: format!("{:?}", item.status),
            sig: signature(item),
            paths,
        });
    }
    out.extend(linked_out);
    out
}

/// A copy's memory id and its DDS bytes.
pub type DdsCopy = (u64, Arc<Vec<u8>>);

/// A finished preview encode: a whole DDS (legacy or DX10 header, as export writes it) and its memory id.
#[derive(Debug)]
pub struct Encoded {
    pub id: u64,
    pub dds: Arc<Vec<u8>>,
    pub ms: f64,
    pub rdo_skipped: bool,
    /// A plain built-in shape may need blue supplied under its own memory id (Note TU1).
    pub rebuilt: Option<DdsCopy>,
}

impl Encoded {
    fn new(dds: Vec<u8>, ms: f64, rdo_skipped: bool, rebuilt: Option<Vec<u8>>) -> Encoded {
        let id = || NEXT_ID.fetch_add(1, Ordering::Relaxed);
        Encoded {
            id: id(),
            dds: Arc::new(dds),
            ms,
            rdo_skipped,
            rebuilt: rebuilt.map(|b| (id(), Arc::new(b))),
        }
    }

    /// The bytes a path is served and their memory id: the rebuilt copy where `rebuilt` and there is one.
    fn served(&self, rebuilt: bool) -> (u64, &Arc<Vec<u8>>) {
        match &self.rebuilt {
            Some((id, dds)) if rebuilt => (*id, dds),
            _ => (self.id, &self.dds),
        }
    }
}

#[derive(Debug, Clone)]
pub enum EncState {
    NotEncoded,
    /// Changed: waits for the debounce (or the export); the previous bytes stay on show.
    Stale(Option<Arc<Encoded>>),
    Encoding(Option<Arc<Encoded>>),
    Fresh(Arc<Encoded>),
    Failed(String),
    Blocked(&'static str),
}

impl EncState {
    /// The bytes on show: fresh ones, or the previous ones while stale or encoding.
    pub fn shown(&self) -> Option<&Arc<Encoded>> {
        match self {
            EncState::Stale(e) | EncState::Encoding(e) => e.as_ref(),
            EncState::Fresh(e) => Some(e),
            _ => None,
        }
    }
    /// Nothing more happens until the member changes.
    pub fn settled(&self) -> bool {
        matches!(
            self,
            EncState::Fresh(_) | EncState::Failed(_) | EncState::Blocked(_)
        )
    }
    pub fn label(&self) -> String {
        match self {
            EncState::NotEncoded => "not encoded yet".into(),
            EncState::Stale(_) => "stale".into(),
            EncState::Encoding(_) => "encoding…".into(),
            EncState::Fresh(e) => format!("fresh ({:.0} ms)", e.ms),
            EncState::Failed(m) => format!("failed: {m}"),
            EncState::Blocked(w) => format!("not previewed: {w}"),
        }
    }

    pub fn rdo_notice(&self) -> Option<&'static str> {
        self.shown()
            .filter(|e| e.rdo_skipped)
            .map(|_| super::preview::RDO_SKIPPED)
    }
}

#[derive(Debug)]
pub struct Member {
    pub slot: MemberSlot,
    pub state: EncState,
    source: Source,
    /// Still set while Encoding waits for a slot.
    due: Option<Instant>,
    mode: PreviewMode,
    active: Option<Active>,
    /// A/B: the other mode's Fresh bytes for the current signature (a DDS input: the same bytes).
    alt: Option<Arc<Encoded>>,
    background: Option<Active>,
    /// A failed background encode waits for a member change before retrying.
    alt_err: bool,
}

#[derive(Debug)]
struct Active {
    token: u64,
    cancel: CancelToken,
}

impl Drop for Active {
    fn drop(&mut self) {
        // A worker can outlive its member or even the encoder.
        self.cancel.cancel();
    }
}

struct EncDone {
    kind: SlotKind,
    token: u64,
    mode: PreviewMode,
    result: Result<Encoded, String>,
}

/// What one encode run is for.
#[derive(Clone, Copy)]
struct Run {
    kind: SlotKind,
    token: u64,
    mode: PreviewMode,
}

fn spawn_encode(
    tx: Sender<EncDone>,
    session: Arc<Session>,
    source: Source,
    run: Run,
    cancel: CancelToken,
    running: Arc<()>,
) {
    spawn(
        tx,
        move || {
            let _running = running;
            let t0 = Instant::now();
            let result = encode_member(&session, &source, DEFAULT_CAP, run.mode, &cancel).and_then(
                |(mut dds, rdo_skipped)| {
                    // Note PP: blue and alpha hold the flow, and no shader of the preview reads them so.
                    if holds_hair_flow(&source) {
                        dds = rebuild_blue(&dds)?;
                    }
                    // A/B copies must also work on a shape picked while encodes are paused (TU1).
                    let rebuilt = lacks_blue(run.kind, &source)
                        .then(|| rebuild_blue(&dds))
                        .transpose()?;
                    Ok(Encoded::new(dds, ms(t0), rdo_skipped, rebuilt))
                },
            );
            EncDone {
                kind: run.kind,
                token: run.token,
                mode: run.mode,
                result,
            }
        },
        move |e| EncDone {
            kind: run.kind,
            token: run.token,
            mode: run.mode,
            result: Err(format!("internal error in a preview encode: {e}")),
        },
    );
}

impl Member {
    fn clear_alt(&mut self) {
        self.background = None;
        self.alt = None;
        self.alt_err = false;
    }

    fn needs_alt(&self) -> bool {
        self.alt.is_none()
            && !self.alt_err
            && matches!(self.state, EncState::Fresh(_))
            && !matches!(self.source, Source::Dds(_))
    }

    /// The mode flips. The other copy is Fresh: swap the two states, no work. Otherwise as before the A/B (the
    /// member goes stale, old bytes on show, encodes again), except that the old Fresh bytes are kept as the other
    /// copy and an other-mode encode already running becomes the live one.
    fn flip(&mut self, mode: PreviewMode, now: Instant) {
        self.active = None;
        if let Some(alt) = self.alt.take() {
            self.due = None;
            let old = std::mem::replace(&mut self.state, EncState::Fresh(alt));
            self.alt = match old {
                EncState::Fresh(e) => Some(e),
                _ => None,
            };
            self.mode = mode;
            return;
        }
        let kept = match &self.state {
            EncState::Fresh(e) => Some(e.clone()),
            _ => None,
        };
        if matches!(self.state, EncState::Blocked(_)) {
            return;
        }
        let shown = self.state.shown().cloned();
        self.mode = mode;
        self.active = self.background.take();
        if self.active.is_some() {
            self.due = None;
            self.state = EncState::Encoding(shown);
        } else {
            self.state = EncState::Stale(shown);
            self.due = Some(now);
        }
        self.alt = kept;
        self.alt_err = false;
    }
}

/// The selected set's encodes, one per filled slot.
pub struct Encoder {
    pub members: BTreeMap<SlotKind, Member>,
    mode: PreviewMode,
    /// An export is running (02 §2.3), or `sdc.toml` can't be used (Note PV): nothing starts.
    pub paused: bool,
    next_token: u64,
    /// Each worker keeps a clone even if its member is cancelled or removed.
    running: Arc<()>,
    #[cfg(feature = "test-hooks")]
    hold: bool,
    /// A/B is in use: the user has flipped the mode once this session (kept across sets). Until then only the
    /// shown mode encodes.
    ab: bool,
    /// A member failed since the last drain, or `sync` newly blocked or unblocked one (Note HS5): the scene must be pushed again so the game's
    /// copy of its texture comes back (a Fresh result needs no push, it is swapped in).
    pub scene_dirty: bool,
    tx: Sender<EncDone>,
    rx: Receiver<EncDone>,
}

/// A worker thread whose panic becomes `panicked(text)`: `worker::spawn_guarded` only takes `WorkerMsg`.
pub(crate) fn spawn<M: Send + 'static>(
    tx: Sender<M>,
    f: impl FnOnce() -> M + Send + 'static,
    panicked: impl FnOnce(String) -> M + Clone + Send + 'static,
) {
    let (refused, failed) = (tx.clone(), panicked.clone());
    let spawned = std::thread::Builder::new()
        .name("tessalith-set-preview".into())
        .spawn(move || {
            let msg = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
                .unwrap_or_else(|p| panicked(crate::worker::panic_text(&*p)));
            let _ = tx.send(msg);
        });
    if let Err(e) = spawned {
        let _ = refused.send(failed(format!("no thread could be started: {e}")));
    }
}

pub(crate) fn ms(t0: Instant) -> f64 {
    t0.elapsed().as_secs_f64() * 1000.0
}

/// `v` as IEEE half bits: clamped to the f16 range, round to nearest even, NaN as 0.
pub fn f16_bits(v: f32) -> u16 {
    if v.is_nan() {
        return 0;
    }
    half::f16::from_f32(v.clamp(-65504.0, 65504.0)).to_bits()
}

/// The stored source (Note AQ) as the GPU samples `format`: (r, 0, 0, 1) for one channel, (r, g, 0, 1) for two, no
/// alpha for BC6H; so Source differs from Encoded only by the compression.
fn as_sampled(mut levels: Vec<Rgba32F>, format: Format) -> Vec<Rgba32F> {
    for f in levels.iter_mut().flat_map(|l| l.px.iter_mut()) {
        match format {
            Format::Bc4 | Format::R8 | Format::L16 => *f = [f[0], 0.0, 0.0, 1.0],
            Format::Bc5 | Format::Rg8 => *f = [f[0], f[1], 0.0, 1.0],
            Format::Bc6hUf16 => f[3] = 1.0,
            _ => {}
        }
    }
    levels
}

/// An uncompressed DX10 DDS of `levels` (mip 0 first, tightly packed): `R8G8B8A8_UNORM[_SRGB]`, or
/// `R16G16B16A16_FLOAT` when `hdr`.
pub fn uncompressed_dds(levels: &[Rgba32F], hdr: bool, srgb: bool) -> Result<Vec<u8>, String> {
    let first = levels.first().ok_or("no levels to write")?;
    let desc = DdsDesc {
        width: first.width,
        height: first.height,
        format: if hdr { Format::Rgba16f } else { Format::Rgba8 },
        srgb: srgb && !hdr,
        header: ResolvedHeader::Dx10,
    };
    let mut out = header_bytes(&desc, levels.len() as u32).map_err(|e| e.to_string())?;
    if !hdr {
        // Format::Rgba8 exports BGRA (Note S4). The preview stores RGBA, so only DX10's format word differs.
        let dxgi = engine::dds::DdsPixelFormat::Rgba8 { srgb }.dxgi();
        out[128..132].copy_from_slice(&dxgi.to_le_bytes());
    }
    for l in levels {
        for c in l.px.iter().flatten() {
            if hdr {
                out.extend_from_slice(&f16_bits(*c).to_le_bytes());
            } else {
                out.push((c.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
        }
    }
    Ok(out)
}

/// One member's bytes: in `Encoded` mode the preview encode within `cap`, made into a DDS exactly as
/// `Session::preview_without_rdo` builds it; in `Source` mode the prepared source chain, uncompressed (no
/// BCn encode). A DDS input's own file in both.
pub fn encode(
    session: &Session,
    source: &Source,
    cap: u32,
    mode: PreviewMode,
    cancel: &CancelToken,
) -> Result<Vec<u8>, String> {
    encode_member(session, source, cap, mode, cancel).map(|(dds, _)| dds)
}

fn encode_member(
    session: &Session,
    source: &Source,
    cap: u32,
    mode: PreviewMode,
    cancel: &CancelToken,
) -> Result<(Vec<u8>, bool), String> {
    // A cube is not a set member (Note DT24): it would write six faces as one 2D file.
    if matches!(source, Source::Job(job) if job.cube.is_some()) {
        return Err("A cube is not previewed in a set".to_string());
    }
    match source {
        Source::Job(job) if mode == PreviewMode::Source => {
            let r = session
                .preview_source_stored(job, cap, cancel)
                .map_err(|e| e.to_string())?;
            uncompressed_dds(
                &as_sampled(r.levels, job.profile.format),
                job.profile.format.is_hdr(),
                // As the Encoded file: formats without an _SRGB form (BC4/BC5/R8/RG8) are written UNORM.
                job.profile.srgb_tag()
                    && dxgi_format(job.profile.format, true)
                        != dxgi_format(job.profile.format, false),
            )
            .map(|dds| (dds, false))
        }
        Source::Job(job) => {
            let r = session
                .preview_without_rdo(job, cap, cancel)
                .map_err(|e| e.to_string())?;
            let (width, height) = r.source.dims[r.source.first_level];
            let desc = DdsDesc {
                width,
                height,
                format: r.format,
                srgb: r.srgb,
                header: resolve_header(r.format, r.srgb, job.profile.header),
            };
            dds_bytes(&desc, &r.levels)
                .map(|dds| (dds, r.rdo_skipped))
                .map_err(|e| e.to_string())
        }
        Source::Dds(p) => std::fs::read(p)
            .map(|dds| (dds, false))
            .map_err(|e| format!("{}: {e}", p.display())),
        Source::Blocked(w) => Err(w.to_string()),
    }
}

/// A normal whose stored format has no blue. By the job's format: a Source copy is an RGBA8 DDS. Model-space normals
/// are read as stored in the game.
fn lacks_blue(kind: SlotKind, source: &Source) -> bool {
    kind == SlotKind::Normal
        && matches!(source, Source::Job(job)
            if stores_two_channels(job.profile.format) && job.profile.subtype != Subtype::Msn)
}

/// Note PP: a normal whose blue and alpha are a hair flow, packed by the plan or by hand.
fn holds_hair_flow(source: &Source) -> bool {
    matches!(source, Source::Job(job) if job.profile.subtype == Subtype::HairNormalFlow)
}

/// `dds` with every mip's blue made from red and green, uncompressed.
// shortcut: plain stand-ins and packed hair lack the shader flags to rebuild after filtering. Only these previews
// approximate Z per texel. Revisit when built-ins use the set's shader or the renderer sets HairNormalFlow (TU1).
fn rebuild_blue(dds: &[u8]) -> Result<Vec<u8>, String> {
    let f = read_dds(dds).map_err(|e| e.to_string())?;
    let mut levels = vec![];
    for (width, height, range) in &f.levels {
        let mut px = decode_level_rgba(f.format, *width, *height, &f.data[range.clone()])
            .map_err(|e| e.to_string())?;
        for p in &mut px {
            let (x, y) = (p[0] * 2.0 - 1.0, p[1] * 2.0 - 1.0);
            *p = [
                p[0],
                p[1],
                0.5 + 0.5 * (1.0 - x * x - y * y).max(0.0).sqrt(),
                1.0,
            ];
        }
        levels.push(Rgba32F {
            width: *width,
            height: *height,
            px,
        });
    }
    uncompressed_dds(&levels, false, false)
}

/// SLSF1 bit 12, Model_Space_Normals.
const MODEL_SPACE_NORMALS: u32 = 1 << 12;

/// The member each path is served from, the one choice for scene loads, the texture mirror and swaps. On a path served
/// rebuilt, the member with a rebuilt copy: a second slot can name the normal's output and has only the stored one.
/// Otherwise the later member with bytes on show, as in `memory_sources`.
fn path_owners<'a>(
    members: &'a BTreeMap<SlotKind, Member>,
    rebuilt: Option<&str>,
) -> HashMap<&'a str, &'a Member> {
    let rank = |m: &Member, p: &str| match m.state.shown() {
        None => 0,
        Some(e) if e.rebuilt.is_some() && rebuilt == Some(p) => 2,
        Some(_) => 1,
    };
    let mut out: HashMap<&str, &Member> = HashMap::new();
    for m in members.values() {
        for p in &m.slot.paths {
            if out.get(p.as_str()).is_none_or(|o| rank(m, p) >= rank(o, p)) {
                out.insert(p, m);
            }
        }
    }
    out
}

fn same_bytes(a: &MemberSlot, b: &MemberSlot) -> bool {
    a.item == b.item && a.job_key == b.job_key && a.status == b.status && a.sig == b.sig
}

impl Default for Encoder {
    fn default() -> Self {
        let (tx, rx) = channel();
        Encoder {
            members: BTreeMap::new(),
            mode: PreviewMode::default(),
            paused: false,
            next_token: 0,
            running: Arc::new(()),
            #[cfg(feature = "test-hooks")]
            hold: false,
            ab: false,
            scene_dirty: false,
            tx,
            rx,
        }
    }
}

impl Encoder {
    pub fn mode(&self) -> PreviewMode {
        self.mode
    }

    /// A new mode. The first change puts A/B in use. A member whose other copy is Fresh just swaps (no encode, no
    /// scene push); the rest re-encode as before and keep their old bytes as the other copy. A DDS input has the same
    /// bytes in both modes, so it is left alone.
    pub fn set_mode(&mut self, mode: PreviewMode, now: Instant) {
        if mode == self.mode {
            return;
        }
        self.mode = mode;
        self.ab = true;
        for mem in self.members.values_mut() {
            if matches!(mem.source, Source::Dds(_)) {
                mem.mode = mode;
                continue;
            }
            mem.flip(mode, now);
        }
    }

    /// A/B is in use (the mode has been flipped this session).
    pub fn ab_active(&self) -> bool {
        self.ab
    }

    /// Test seam: `kind` has the other mode's Fresh bytes.
    #[cfg(feature = "test-hooks")]
    pub fn has_alt(&self, kind: SlotKind) -> bool {
        self.members.get(&kind).is_some_and(|m| m.alt.is_some())
    }

    /// Test seam: the generation of `kind`'s other-mode background encode (0 = none).
    #[cfg(feature = "test-hooks")]
    pub fn alt_token_of(&self, kind: SlotKind) -> u64 {
        self.members
            .get(&kind)
            .and_then(|m| m.background.as_ref())
            .map_or(0, |r| r.token)
    }

    /// Test seam: the generation of `kind`'s live encode (0 = none).
    #[cfg(feature = "test-hooks")]
    pub fn token_of(&self, kind: SlotKind) -> u64 {
        self.members
            .get(&kind)
            .and_then(|m| m.active.as_ref())
            .map_or(0, |r| r.token)
    }

    /// Test seam: while held, `pump` does its bookkeeping but starts no worker, so every completion is `inject`ed.
    #[cfg(feature = "test-hooks")]
    pub fn hold_workers(&mut self, on: bool) {
        self.hold = on;
    }

    /// Test seam: delivers a completion as a worker would, so tests control the order.
    #[cfg(feature = "test-hooks")]
    pub fn inject(&self, kind: SlotKind, token: u64, result: Result<(Vec<u8>, f64), String>) {
        self.inject_as(kind, token, self.mode, result);
    }

    /// Test seam: [`Encoder::inject`] for a completion produced under `mode`.
    #[cfg(feature = "test-hooks")]
    pub fn inject_as(
        &self,
        kind: SlotKind,
        token: u64,
        mode: PreviewMode,
        result: Result<(Vec<u8>, f64), String>,
    ) {
        let _ = self.tx.send(EncDone {
            kind,
            token,
            mode,
            result: result.map(|(dds, ms)| Encoded::new(dds, ms, false, None)),
        });
    }

    /// Note PV: `sdc.toml` can't be used: every running encode stops, its old bytes stay on show, and it is due again.
    pub fn stop(&mut self, now: Instant) {
        for mem in self.members.values_mut() {
            if mem.active.take().is_some() || matches!(mem.state, EncState::Encoding(_)) {
                mem.state = EncState::Stale(mem.state.shown().cloned());
                mem.due = Some(now);
            }
            if mem.background.is_some() {
                mem.clear_alt();
            }
        }
    }

    /// Another set: cancel and forget every member.
    pub fn reset(&mut self) {
        self.members.clear();
    }

    /// The set's members now. A new member, or one whose item, status or signature changed, is encoded again: at
    /// once when `immediate` (a new selection), else after [`DEBOUNCE`] (an edit, 02 §2.4), with its old bytes still
    /// on show. A path-only change keeps the bytes. Members that left are cancelled.
    pub fn sync(&mut self, m: &AppModel, slots: Vec<MemberSlot>, now: Instant, immediate: bool) {
        let keep: Vec<SlotKind> = slots.iter().map(|s| s.kind).collect();
        self.members.retain(|k, _| keep.contains(k));
        let due = if immediate { now } else { now + DEBOUNCE };
        for slot in slots {
            let source = m
                .item(&slot.item)
                .map(source_of)
                .unwrap_or(Source::Blocked(BLOCKED_NOTHING));
            let blocked = match &source {
                Source::Blocked(w) => Some(*w),
                _ => None,
            };
            match self.members.get_mut(&slot.kind) {
                Some(mem) if same_bytes(&mem.slot, &slot) && mem.mode == self.mode => {
                    mem.slot = slot
                }
                Some(mem) => {
                    // Newly blocked or unblocked (Note HS5): a blocked member has no bytes and changes the existence check, so push the scene.
                    if blocked.is_some() != matches!(mem.state, EncState::Blocked(_)) {
                        self.scene_dirty = true;
                    }
                    mem.active = None;
                    mem.clear_alt();
                    mem.mode = self.mode;
                    mem.state = match blocked {
                        Some(w) => EncState::Blocked(w),
                        None => EncState::Stale(mem.state.shown().cloned()),
                    };
                    mem.due = blocked.is_none().then_some(due);
                    mem.source = source;
                    mem.slot = slot;
                }
                None => {
                    let kind = slot.kind;
                    self.members.insert(
                        kind,
                        Member {
                            slot,
                            state: blocked.map_or(EncState::NotEncoded, EncState::Blocked),
                            due: blocked.is_none().then_some(due),
                            source,
                            active: None,
                            mode: self.mode,
                            alt: None,
                            background: None,
                            alt_err: false,
                        },
                    );
                }
            }
        }
    }

    /// At most MAX_RUNNING encodes, including cancelled workers still finishing. The rest stay due.
    /// The other A/B mode waits for all shown members to settle.
    pub fn pump(&mut self, session: Option<&Arc<Session>>, now: Instant, paused: bool) {
        self.paused = paused;
        let Some(session) = session else {
            return;
        };
        if paused {
            return;
        }
        let mut free = MAX_RUNNING.saturating_sub(Arc::strong_count(&self.running) - 1);
        #[cfg(feature = "test-hooks")]
        if self.hold {
            free = usize::MAX; // Injected completions have no worker.
        }
        let background = self.ab && self.settled();
        let mode = if background {
            self.mode.other()
        } else {
            self.mode
        };
        for (&kind, mem) in &mut self.members {
            let slot = if background {
                if free == 0 {
                    break;
                }
                if mem.background.is_some() || !mem.needs_alt() {
                    continue;
                }
                &mut mem.background
            } else {
                if mem.due.is_none_or(|d| d > now) {
                    continue;
                }
                // Waiting must not show a stale warning or move the frame on an A/B flip.
                if !matches!(mem.state, EncState::Encoding(_)) {
                    mem.state = EncState::Encoding(mem.state.shown().cloned());
                }
                if free == 0 {
                    continue;
                }
                mem.due = None;
                mem.mode = mode;
                &mut mem.active
            };
            free -= 1;
            self.next_token += 1;
            let token = self.next_token;
            let cancel = CancelToken::default();
            *slot = Some(Active {
                token,
                cancel: cancel.clone(),
            });
            #[cfg(feature = "test-hooks")]
            if self.hold {
                continue;
            }
            spawn_encode(
                self.tx.clone(),
                session.clone(),
                mem.source.clone(),
                Run { kind, token, mode },
                cancel,
                self.running.clone(),
            );
        }
    }

    /// Drains finished encodes. True when a member's bytes changed or it failed. An other-mode copy arriving is not
    /// a change of what is on show (the set preview sends it to the renderer on its own); a failure sets
    /// `scene_dirty`.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(EncDone {
            kind,
            token,
            mode,
            result,
        }) = self.rx.try_recv()
        {
            let Some(mem) = self.members.get_mut(&kind) else {
                continue;
            };
            if mem.background.as_ref().is_some_and(|r| r.token == token) {
                mem.background = None;
                match result {
                    Ok(e) if mode != self.mode => {
                        mem.alt = Some(Arc::new(e));
                    }
                    Ok(_) => {}
                    Err(_) => mem.alt_err = true,
                }
                continue;
            }
            if mem.active.as_ref().is_none_or(|r| r.token != token) {
                continue;
            }
            mem.active = None;
            if mode != self.mode {
                mem.mode = self.mode;
                mem.state = EncState::Stale(mem.state.shown().cloned());
                mem.due = Some(Instant::now());
                changed = true;
                continue;
            }
            mem.state = match result {
                Ok(e) => {
                    let e = Arc::new(e);
                    // A DDS input is the same file in both modes.
                    if matches!(mem.source, Source::Dds(_)) {
                        mem.alt = Some(e.clone());
                    }
                    EncState::Fresh(e)
                }
                Err(e) => {
                    self.scene_dirty = true;
                    EncState::Failed(e)
                }
            };
            changed = true;
        }
        changed
    }

    pub fn settled(&self) -> bool {
        self.members.values().all(|m| m.state.settled())
    }

    /// Work is waiting or running (false while paused: the export keeps the app repainting). Includes the other
    /// mode's background encodes once A/B is in use.
    pub fn busy(&self) -> bool {
        !self.paused && (!self.settled() || self.alt_pending())
    }

    /// An other-mode copy is running or still to be started.
    fn alt_pending(&self) -> bool {
        self.ab && self.members.values().any(Member::needs_alt)
    }

    /// An encode is running (its completion is still to drain).
    fn in_flight(&self) -> bool {
        !self.paused
            && self
                .members
                .values()
                .any(|m| m.active.is_some() || m.background.is_some())
    }

    /// Whether sdc will produce `norm` for this set (a member that can be encoded serves it): PGPatcher's
    /// existence check (01 §1.4) passes for it.
    pub fn produces(&self, norm: &str) -> bool {
        self.members.values().any(|m| {
            !matches!(m.state, EncState::Blocked(_)) && m.slot.paths.iter().any(|p| p == norm)
        })
    }

    /// Canonical path → the member's bytes on show.
    pub fn memory_sources(&self) -> HashMap<String, FileSource> {
        let mut out = HashMap::new();
        for m in self.members.values() {
            if let Some(e) = m.state.shown() {
                for p in &m.slot.paths {
                    out.insert(
                        p.clone(),
                        FileSource::Memory {
                            id: e.id,
                            bytes: e.dds.clone(),
                        },
                    );
                }
            }
        }
        out
    }
}

// ---- Part 2: fingerprint, change classification, mesh candidates, PGPatcher simulation, the panel's model ----

pub const NEEDS_CS: &str = "PGPatcher preview needs the CS target and a PBR set";
/// PBR grass design §4.5 (owner D5): the object PBR path stands in for CS's `RunGrass.hlsl`.
pub const GRASS_APPROX: &str = "PBR grass approximated: drawn with the object PBR shader (no wrapped diffuse, wind or grass LOD; micro-shadows still apply).";
pub const JSON_WINS: &str = "Assumes your Tessalith JSON wins over other mods' PGPatcher configs.";
pub const NO_SCAN: &str = "Scan your mods in the Meshes view to preview on a real mesh";
pub const NO_MATCH: &str = "No scanned mesh uses this diffuse";
pub const NO_BUILTIN_MATCH: &str =
    "A built-in shape cannot match this entry's match keys: it shows the plain textures; pick a game mesh";
/// Design §7: the landscape plane's preview-only tiling slider.
pub const TILING: &str = "Tiling (preview only)";
pub const LE_ONLY: &str =
    "Every mesh using this diffuse is an LE mesh, which is not drawn: showing a built-in shape";
/// How often the fingerprint is checked when no input arrived (02 §3.2).
pub const THROTTLE: Duration = Duration::from_millis(200);
/// Rows asked of the scan DB; `shape_matches` (with `nif_filter`) thins them out afterwards.
pub const QUERY_LIMIT: usize = 500;
pub const BUILTINS: [(Builtin, &str); 4] = [
    (Builtin::Sphere, "Sphere"),
    (Builtin::Plane, "Plane"),
    (Builtin::Cube, "Cube"),
    (Builtin::MaterialBall, "Material ball"),
];

pub fn builtin_name(b: Builtin) -> &'static str {
    BUILTINS
        .iter()
        .find(|(x, _)| *x == b)
        .map_or("Built-in", |(_, n)| n)
}

pub fn skip_text(reason: &str) -> String {
    format!("will be skipped: {reason}")
}

pub fn badge_text(key: &str) -> String {
    format!("not previewed: {key}")
}

pub fn count_text(n: usize) -> String {
    if n == 1 {
        "1 mesh uses this diffuse".into()
    } else {
        format!("{n} meshes use this diffuse")
    }
}

/// Everything the preview depends on, for one set (02 §3.2).
#[derive(Debug, Clone, PartialEq)]
pub struct SetFingerprint {
    pub set_key: SetTarget,
    /// `AppModel::scans_finished`: a finished scan may change the meshes and the game's textures.
    pub scans: u64,
    pub label: String,
    /// Design §7 (plan ruling R1): the set has a texture-set block or is PBR Landscape (Note BM), so it is shown on
    /// the plane only.
    pub landscape: bool,
    /// PBR grass design §4.5: the set's pick is `pbr_grass` (the "approximated" badge).
    pub grass: bool,
    /// The set's effective pick is a shader that rebuilds a two-channel normal's blue (Note PB8).
    pub rebuilds_z: bool,
    /// The PGPatcher entry; `None` when the simulation cannot run (not CS, or not a PBR set: D3).
    pub entry: Option<EntryInput>,
    pub prefix: Option<String>,
    pub members: Vec<MemberSlot>,
    /// The canonical paths of `rowless_files`: there for the simulation, though no member serves them.
    pub rowless: Vec<String>,
}

/// `None` when the set is gone.
pub fn fingerprint(m: &AppModel, target: impl Into<SetTarget>) -> Option<SetFingerprint> {
    let target = target.into();
    let all = views(m);
    let v = all.iter().find(|v| target.matches(v) && !v.is_group())?;
    Some(fingerprint_of(m, &target, &all, v))
}

fn fingerprint_of(
    m: &AppModel,
    target: &SetTarget,
    all: &[SetView],
    v: &SetView,
) -> SetFingerprint {
    let entry = super::pbr_export::exports_json(m, v).then(|| {
        let (_, paths) = super::sets::engine_inputs(m);
        let roots = super::sets::output_roots(m);
        super::pbr_export::candidate_entry(m, v, &super::sets::packed_owners(all), &paths, &roots)
            .input
    });
    SetFingerprint {
        set_key: target.clone(),
        scans: m.scans_finished,
        label: v.id.clone(),
        landscape: v.cs_txst.is_some() || super::sets::is_pbr_landscape(v),
        grass: super::sets::is_pbr_grass(v),
        rebuilds_z: v
            .shader
            .as_ref()
            .is_some_and(|p| p.shader.rebuilds_bc5_normal_z()),
        prefix: v.prefix.clone(),
        members: member_slots(m, v, entry.as_ref()),
        rowless: entry
            .as_ref()
            .map_or_else(Vec::new, |_| rowless_files(m, v)),
        entry,
    }
}

/// The paths of the links of `v` on a game slot with no row (5) to a file the project can write. `members` is keyed by
/// row, so these have none.
fn rowless_files(m: &AppModel, v: &SetView) -> Vec<String> {
    let rowless = v.linked.values().filter(|l| l.row.is_none());
    let written = rowless.filter(|l| {
        let item = l.item.as_ref().and_then(|k| m.item(k));
        item.is_some_and(|i| !matches!(source_of(i), Source::Blocked(_)))
    });
    written.map(|l| canon(&l.path)).collect()
}

fn strip_ext(v: &str) -> String {
    match v.rfind('.') {
        Some(i) if !v[i..].contains(['\\', '/']) => v[..i].to_string(),
        _ => v.to_string(),
    }
}

/// The scan-DB key and `nif_filter` of an entry, read from the entry as PGPatcher reads it (`pgpsim::prepare`:
/// default merged, `texture` → `match_diffuse`). The first key set wins, in `prefix::match_mode`'s order:
/// `match_normal`, `path_contains`, `match1..8`, `match_diffuse`. `None`: no match key at all.
pub fn tex_key(entry: &Value, default: &Value) -> Option<(TexKey, Option<String>)> {
    let p = pgpsim::prepare(entry, default);
    let s = |k: &str| {
        p.get(k)
            .and_then(Value::as_str)
            .filter(|v| !v.trim_matches('\\').trim().is_empty())
            .map(str::to_string)
    };
    let stem = |v: String| strip_ext(v.trim_start_matches('\\'));
    let key = if let Some(v) = s("match_normal") {
        TexKey::Suffix {
            slot: 1,
            stem: stem(v),
        }
    } else if let Some(v) = s("path_contains") {
        TexKey::Contains { slot: 0, frag: v }
    } else if let Some((n, v)) = (1..=8u32).find_map(|n| s(&format!("match{n}")).map(|v| (n, v))) {
        TexKey::Exact {
            slot: n - 1,
            path: v,
        }
    } else {
        TexKey::Suffix {
            slot: 0,
            stem: stem(s("match_diffuse")?),
        }
    };
    Some((key, s("nif_filter")))
}

/// What a fingerprint change means (02 §3.2 table, spec §2.3).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Delta {
    /// Another set, or the set switched between simulated and plain (D3): everything again.
    pub set: bool,
    /// A member's bytes change: encode it again and swap it in (a newly blocked or unblocked member pushes the scene, Notes GQ5, HS5).
    pub encode: bool,
    /// The match key or `nif_filter` changed, or a scan finished: query the meshes again (and reload).
    pub requery: bool,
    /// Texture paths changed (prefix, slot paths), or which copy of a normal they serve: rebuild the texture map and
    /// reload.
    pub reload: bool,
    /// Only material keys changed: simulate again, `SetMaterial` for the shapes whose material changed.
    pub material: bool,
}

pub fn classify(old: Option<&SetFingerprint>, new: &SetFingerprint, default: &Value) -> Delta {
    let Some(old) =
        old.filter(|o| o.set_key == new.set_key && o.entry.is_some() == new.entry.is_some())
    else {
        return Delta {
            set: true,
            ..Default::default()
        };
    };
    let bytes = |f: &SetFingerprint| {
        f.members
            .iter()
            .map(|s| {
                (
                    s.kind,
                    s.item.clone(),
                    s.job_key.clone(),
                    s.status.clone(),
                    s.sig.clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    let paths = |f: &SetFingerprint| {
        f.members
            .iter()
            .map(|s| (s.kind, s.paths.clone()))
            .collect::<Vec<_>>()
    };
    let mut d = Delta {
        encode: bytes(old) != bytes(new),
        reload: paths(old) != paths(new)
            || old.rowless != new.rowless
            || old.prefix != new.prefix
            || old.rebuilds_z != new.rebuilds_z
            || old.scans != new.scans,
        requery: old.scans != new.scans,
        ..Default::default()
    };
    if let (Some(a), Some(b)) = (&old.entry, &new.entry) {
        let (va, vb) = (entry_node(a).to_value(), entry_node(b).to_value());
        if tex_key(&va, default) != tex_key(&vb, default) {
            d.requery = true;
            d.reload = true;
        }
        if a.slots != b.slots {
            d.reload = true;
        }
        d.material = va != vb && !d.reload;
    }
    d
}

/// One game NIF whose shapes match the entry (02 §5.3), best first.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub load_copy_id: i64,
    /// The game winner (another copy when PGPatcher's output wins in game).
    pub copy_id: i64,
    /// PGPatcher form, as `pgpsim` takes it: `meshes\…`.
    pub nif_path: String,
    pub origin: String,
    pub le_mesh: bool,
    pub derived: bool,
    /// (block, name) of the matching shapes, re-checked with `pgpsim::shape_matches`.
    pub shapes: Vec<(u32, Option<std::sync::Arc<str>>)>,
}

impl Candidate {
    pub fn label(&self) -> String {
        format!(
            "{} · {} · {} matching shape{}{}{}",
            self.nif_path,
            self.origin,
            self.shapes.len(),
            if self.shapes.len() == 1 { "" } else { "s" },
            if self.le_mesh {
                " · LE, not drawn"
            } else {
                ""
            },
            if self.derived {
                " · patched by PGPatcher in game"
            } else {
                ""
            },
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Candidates {
    NotAsked,
    NoStore(String),
    Querying,
    Ready(Vec<Candidate>),
    Error(String),
}

/// Rows → one candidate per copy to load, in row order. `check(load copy, nif path, block)` is the `shape_matches`
/// re-check, which also applies `nif_filter` (with 2.3.1's facegen / ShapeData exception, Note GE10).
pub fn group_rows(rows: &[MatchRow], check: &dyn Fn(i64, &str, u32) -> bool) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = vec![];
    for r in rows {
        let nif = r.nif_path.replace('/', "\\");
        if !check(r.load_copy_id, &nif, r.shape_block) {
            continue;
        }
        match out.iter_mut().find(|c| c.load_copy_id == r.load_copy_id) {
            Some(c) => c.shapes.push((r.shape_block, r.shape_name.clone())),
            None => out.push(Candidate {
                load_copy_id: r.load_copy_id,
                copy_id: r.copy_id,
                nif_path: nif,
                origin: r.origin.clone(),
                le_mesh: r.le_mesh,
                derived: r.derived,
                shapes: vec![(r.shape_block, r.shape_name.clone())],
            }),
        }
    }
    out
}

/// Note AO9: a ground model (a `gnd` token or a stem ending `gnd` or `_go`) or a first-person mesh (`1stperson…`).
pub fn is_ground_or_first_person(nif_path: &str) -> bool {
    let name = nif_path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let stem = name.strip_suffix(".nif").unwrap_or(&name);
    // Whole tokens only (split on `_`, `-`, space and digits), so "signdoor" and "designdetail" are not ground models.
    let gnd_token = stem
        .split(|c: char| c == '_' || c == '-' || c == ' ' || c.is_ascii_digit())
        .any(|t| t == "gnd");
    gnd_token || stem.ends_with("gnd") || stem.ends_with("_go") || stem.starts_with("1stperson")
}

/// Note AO9 (owner): loose meshes before BSA ones, ground and first-person meshes last: loose, BSA, loose ground,
/// BSA ground. A stable sort, so each tier keeps the query's order. Auto takes the first usable one.
pub fn order_candidates(list: &mut [Candidate], bsa: impl Fn(&Candidate) -> bool) {
    list.sort_by_cached_key(|c| (is_ground_or_first_person(&c.nif_path), bsa(c)));
}

/// A stored shape's slots as PGPatcher reads them: the raw string when the store kept it, else the canonical path
/// with backslashes (the same string up to case, which PGPatcher folds).
fn view_slots(v: &ShapeView) -> Vec<TexPath> {
    v.textures
        .iter()
        .zip(&v.raw)
        .map(|(norm, raw)| match (raw, norm) {
            (Some(r), _) => nif::path::canon_texture_str(&r.raw),
            (None, Some(n)) => nif::path::canon_texture_str(&n.replace('/', "\\")),
            (None, None) => nif::path::canon_texture(b""),
        })
        .collect()
}

/// The worker side of a query: its own read-only connection (a `Connection` is not `Sync`; a scan may be writing).
fn query(path: &Path, key: &TexKey, prepared: &Value) -> Result<Vec<Candidate>, String> {
    let store = Store::open_read_only(path).map_err(|e| e.to_string())?;
    let rows = store
        .nifs_using_texture(key, QUERY_LIMIT)
        .map_err(|e| e.to_string())?;
    let cache: RefCell<HashMap<i64, Vec<ShapeView>>> = RefCell::new(HashMap::new());
    let failed: RefCell<Option<String>> = RefCell::new(None);
    let check = |copy: i64, nif: &str, block: u32| -> bool {
        let mut c = cache.borrow_mut();
        let shapes = c.entry(copy).or_insert_with(|| {
            store.shapes_of(copy).unwrap_or_else(|e| {
                *failed.borrow_mut() = Some(e.to_string());
                vec![]
            })
        });
        shapes
            .iter()
            .find(|s| s.block == block)
            .is_some_and(|s| pgpsim::shape_matches(prepared, nif, &view_slots(s)))
    };
    let mut out = group_rows(&rows, &check);
    if let Some(e) = failed.into_inner() {
        return Err(format!("reading the shapes of a mesh: {e}"));
    }
    // A copy that is gone from the scan counts as loose; loading it reports that.
    order_candidates(&mut out, |c| {
        store
            .copy_location(c.load_copy_id)
            .ok()
            .flatten()
            .is_some_and(|(_, kind, _, _)| kind == modscan::store::KIND_BSA)
    });
    Ok(out)
}

/// A game NIF read and parsed for the preview: source materials, the game's copy of every texture its shapes name,
/// and its path in PGPatcher form.
#[derive(Debug, Clone)]
pub struct LoadedNif {
    pub load_copy_id: i64,
    pub nif_path: String,
    pub parsed: ParsedNif,
    pub vfs: HashMap<String, FileSource>,
}

fn load_nif(path: &Path, c: &Candidate) -> Result<LoadedNif, String> {
    let store = Store::open_read_only(path).map_err(|e| e.to_string())?;
    let (p, kind, root, _) = store
        .copy_location(c.load_copy_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("{}: no longer in the scan", c.nif_path))?;
    let bytes = read_file(&FileSource::from_store(kind, &root, &p))?;
    let mut parsed = render3d::parse(&bytes);
    parsed.head_part = store.is_head_part_mesh(&p).unwrap_or(false); // shading only: a failed lookup is body
    let mut vfs = HashMap::new();
    let lit = parsed.shapes.iter().flat_map(|s| s.material.slots.iter());
    let fx = parsed.effects.iter().map(|e| &e.effect);
    for t in lit.chain(fx.flat_map(|e| [&e.source, &e.greyscale])) {
        if t.norm.is_empty() || vfs.contains_key(&t.norm) {
            continue;
        }
        if let Some((k, r)) = store.texture_location(&t.norm).map_err(|e| e.to_string())? {
            vfs.insert(t.norm.clone(), FileSource::from_store(k, &r, &t.norm));
        }
    }
    Ok(LoadedNif {
        load_copy_id: c.load_copy_id,
        nif_path: c.nif_path.clone(),
        parsed,
        vfs,
    })
}

/// What PGPatcher does to one shape of the scene.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Keys the preview cannot show (`smooth_angle`, `auto_uv`, …): the "not previewed" badges.
    Patched {
        badges: Vec<&'static str>,
    },
    /// PGPatcher would skip the shape for this file (01 §1.4); the shape keeps its source material (red badge).
    Skip(String),
    NoMatch,
    /// Note GE14: a loaded JSON PGPatcher 2.3 crashes on stops the whole run; the shape keeps its source material.
    /// The crash lines, one per file, joined.
    Crash(String),
    /// No simulation (D3, or a built-in shape no slot of which can match the entry).
    Plain,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShapeRow {
    pub id: ShapeId,
    /// Shared with the parsed shape (Note GA1).
    pub name: std::sync::Arc<str>,
    pub outcome: Outcome,
    /// What the renderer draws: the patched material, or the source one.
    pub material: MaterialState,
}

impl ShapeRow {
    pub fn text(&self) -> String {
        let name = nif::text::label(&self.name); // Note GA7
        match &self.outcome {
            Outcome::Patched { .. } => format!("{name}: patched as PGPatcher would"),
            Outcome::Skip(r) => format!("{name}: {}", skip_text(r)),
            Outcome::NoMatch => format!("{name}: not matched, original textures"),
            Outcome::Crash(lines) => format!("{name}: not patched. {lines}"),
            Outcome::Plain => format!("{name}: plain textures, no PGPatcher simulation"),
        }
    }
}

/// sdc's one entry on each shape (`pgpsim::simulate`). `exists` gets PGPatcher-form paths.
pub fn simulate_shapes(
    entry: &Value,
    default: &Value,
    nif_path: &str,
    shapes: &[(ShapeId, std::sync::Arc<str>, MaterialState)],
    exists: &dyn Fn(&str) -> bool,
) -> Vec<ShapeRow> {
    shapes
        .iter()
        .map(|(id, name, source)| {
            let r = pgpsim::simulate(&SimInput {
                entry,
                default,
                nif_path,
                source,
                exists,
            });
            let (outcome, material) = match r {
                SimResult::Patched {
                    material, badges, ..
                } => (
                    Outcome::Patched {
                        badges: badges
                            .iter()
                            .map(|b| match b {
                                Badge::NotPreviewed(k) => *k,
                            })
                            .collect(),
                    },
                    material,
                ),
                SimResult::Skip(why) | SimResult::Error(why) => {
                    (Outcome::Skip(why), source.clone())
                }
                SimResult::NoMatch => (Outcome::NoMatch, source.clone()),
            };
            ShapeRow {
                id: *id,
                name: name.clone(),
                outcome,
                material,
            }
        })
        .collect()
}

/// A built-in shape as a shape the entry matches: `builtin_default` with the slot its match key reads set to a
/// path that key matches, and a mesh path that passes `nif_filter`. `None` when no such stand-in matches.
pub fn builtin_source(entry: &Value, default: &Value) -> Option<(MaterialState, String)> {
    let (key, filter) = tex_key(entry, default)?;
    let mut m = MaterialState::builtin_default();
    match &key {
        TexKey::Suffix { slot: 0, stem } => m.set_slot_raw(0, &format!("textures\\{stem}.dds")),
        TexKey::Suffix { slot, stem } => {
            m.set_slot_raw(*slot as usize, &format!("textures\\{stem}_n.dds"))
        }
        TexKey::Contains { slot, frag } => m.set_slot_raw(
            *slot as usize,
            &format!("textures\\{}.dds", frag.trim_matches('\\')),
        ),
        TexKey::Exact { slot, path } => {
            let p = if path.to_ascii_lowercase().starts_with("textures\\") {
                path.clone()
            } else {
                format!("textures\\{path}")
            };
            m.set_slot_raw(*slot as usize, &p)
        }
    }
    let nif = match &filter {
        Some(f) => format!("meshes\\{}\\sdcbuiltin.nif", f.trim_matches('\\')),
        None => "meshes\\sdcbuiltin.nif".to_string(),
    };
    let prepared = pgpsim::prepare(entry, default);
    pgpsim::shape_matches(&prepared, &nif, &m.slots).then_some((m, nif))
}

/// No simulation: `builtin_default` with each member's first path at its vanilla slot (diffuse 0, normal 1,
/// glow/skin 2, height 3).
pub fn plain_material(members: &[MemberSlot]) -> MaterialState {
    let mut m = MaterialState::builtin_default();
    for s in members {
        let slot = match s.kind {
            SlotKind::Diffuse => 0,
            SlotKind::Normal => 1,
            SlotKind::Emissive | SlotKind::SkinSk => 2,
            SlotKind::Height => 3,
            _ => continue,
        };
        if let Some(p) = s.paths.first() {
            m.set_slot_raw(slot, &p.replace('/', "\\"));
        }
    }
    m
}

/// The mesh per set (spec §2.3): the best candidate, a picked NIF, or a built-in shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeshChoice {
    Auto,
    Nif(i64),
    Builtin(Builtin),
}

/// What is drawn now.
#[derive(Debug, Clone, PartialEq)]
pub enum Pick {
    Nif(Candidate),
    Builtin(Builtin),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    Nif(i64),
    Builtin(Builtin),
}

enum SpMsg {
    Queried {
        token: u64,
        result: Result<Vec<Candidate>, String>,
    },
    NifLoaded {
        token: u64,
        result: Result<LoadedNif, String>,
    },
    MatoRead {
        key: MatoKey,
        result: Result<Option<esp::MatoData>, String>,
    },
}

// ---- Part 3: the material-object (MATO) layer (Note GG) ----

pub const MATO_NO_RECORD: &str = "No MATO record in the load order; showing default coverage";
pub const MATO_PBR_ONLY: &str = "The JSON values apply to PBR shapes only.";
/// The toggle's label and hover (Note GG); the toggle shows only for a set with a `cs_mato` block.
pub const MATO_TOGGLE: &str = "Material object layer";
pub const MATO_HOVER: &str = "Shows the snow/ash layer the game draws on statics that use this material object. The material values change PBR shapes only; skinned, parallax and eye shapes draw without the layer.";

pub fn mato_missing_text(path: &str) -> String {
    format!("{path} could not be used; showing a plain fallback")
}

/// (plugin path, its mtime, EDID lower case): what one record read depends on.
type MatoKey = (PathBuf, Option<std::time::SystemTime>, String);

/// How the MATO record's plugin is read (`std::fs::read`; tests gate it).
pub type PluginReader = Arc<dyn Fn(&Path) -> std::io::Result<Vec<u8>> + Send + Sync>;

fn cs_field<'a>(fields: &'a [cs_pbr::Field], name: &str) -> Option<&'a cs_pbr::Field> {
    fields.iter().find(|f| f.name == name)
}

/// `v` as a finite f32 inside `f`'s range (ends included; a field whose range is empty, `lo >= hi`, has none).
fn cs_value(v: &Value, f: Option<&cs_pbr::Field>) -> Option<f32> {
    let x = v.as_f64().map(|v| v as f32).filter(|v| v.is_finite())?;
    let in_range = f.is_none_or(|f| {
        let (lo, hi) = f.range;
        lo >= hi || (lo as f32..=hi as f32).contains(&x)
    });
    in_range.then_some(x)
}

/// Number `name` of `o`, else its CS default in `fields` (a missing, wrong-typed, non-finite or out-of-range value).
fn cs_num(o: &serde_json::Map<String, Value>, fields: &[cs_pbr::Field], name: &str) -> f32 {
    let f = cs_field(fields, name);
    o.get(name)
        .and_then(|v| cs_value(v, f))
        .unwrap_or(f.map_or(0.0, |f| f.default as f32))
}

/// The layer from a `cs_mato` block's values and its record's DATA (design D3, D5). `data` None: SnowMaterialObject1P's
/// coverage (falloff 0.35 / 0.4, noise 48, colour white). A missing, wrong-typed or non-finite field, or one outside
/// the range the cs_mato card uses for it (`MATO_FIELDS`, `GLINT_FIELDS`; Task 3 fix round 1, I3), takes CS's
/// default; the glint is on only when `glintParameters.enabled` is true.
pub fn layer_from_block(
    values: &serde_json::Map<String, Value>,
    data: Option<&esp::MatoData>,
) -> ProjectedLayer {
    let mato = &cs_pbr::MATO_FIELDS;
    // Three finite numbers in range, else the whole field's default.
    let base = cs_field(mato, "baseColorScale");
    let base_color_scale = values
        .get("baseColorScale")
        .and_then(Value::as_array)
        .filter(|a| a.len() == 3)
        .and_then(|a| {
            let c: Vec<f32> = a.iter().map(|x| cs_value(x, base)).collect::<Option<_>>()?;
            Some([c[0], c[1], c[2]])
        })
        .unwrap_or([base.map_or(1.0, |f| f.default as f32); 3]);
    let glint = values
        .get("glintParameters")
        .and_then(Value::as_object)
        .filter(|g| g.get("enabled").and_then(Value::as_bool) == Some(true))
        .map(|g| {
            let n = |k| cs_num(g, &cs_pbr::GLINT_FIELDS, k);
            Glint {
                screen_space_scale: n("screenSpaceScale"),
                log_microfacet_density: n("logMicrofacetDensity"),
                microfacet_roughness: n("microfacetRoughness"),
                density_randomization: n("densityRandomization"),
            }
        });
    // DATA comes from plugin bytes: a non-finite value (or a noise scale whose reciprocal overflows) takes that
    // field's default, so no cbuffer value is NaN or infinite (Note GG2).
    let fin = |x: f32, d: f32| if x.is_finite() { x } else { d };
    let (falloff_scale, falloff_bias, noise_uv_scale, colour) =
        data.map_or((0.35, 0.4, 48.0, [1.0; 3]), |d| {
            let noise = if d.noise_uv_scale <= 0.0 || (1.0 / d.noise_uv_scale).is_finite() {
                fin(d.noise_uv_scale, 48.0)
            } else {
                48.0
            };
            (
                fin(d.falloff_scale, 0.35),
                fin(d.falloff_bias, 0.4),
                noise,
                d.colour.map(|c| fin(c, 1.0)),
            )
        });
    ProjectedLayer {
        falloff_scale,
        falloff_bias,
        noise_uv_scale,
        material_uv_scale: None,
        detail_uv_scale: None,
        colour,
        base_color_scale,
        roughness: cs_num(values, mato, "roughness"),
        specular_level: cs_num(values, mato, "specularLevel"),
        glint,
    }
}

/// One projected texture a profile names (`SetPreview::xpmf_tex`). Equal values need no new scene push.
#[derive(Debug, Clone, PartialEq)]
struct XpmfTex {
    /// The canonical `textures/effects/...` path the layer resolves.
    canonical: &'static str,
    /// The profile's path as written (the grey line names it).
    shown: String,
    /// The same path in canonical form (the lookup key).
    path: String,
    /// The set's own member that writes `path`: its preview path, and the id of the bytes it shows now (a new
    /// encode is a new id, so it cycles the layer).
    own: Option<(String, Option<u64>)>,
}

pub struct SetPreview {
    /// Its own viewport (D2: a second D3D device; the shader cache on disk is shared).
    pub v3: Viewport3d,
    pub enc: Encoder,
    /// Off in `SetPreview::default()` (so `ui::draw`'s test state keeps the existing layout); on from `new`.
    pub enabled: bool,
    pub store_path: Option<PathBuf>,
    pub fp: Option<SetFingerprint>,
    pub candidates: Candidates,
    /// The mesh per set key, this session only (spec §8).
    pub choice: HashMap<SetTarget, MeshChoice>,
    /// Document-only mesh choices belong to this project.
    project: Option<PathBuf>,
    /// Design §7: the landscape plane's tiling, 1.0-3.0 in steps of 0.5; this session only.
    pub tiling: f32,
    pub rows: Vec<ShapeRow>,
    pub notices: Vec<String>,
    /// The NIF read's own notices (warnings, a failed read): dropped when the mesh pick changes.
    nif_notices: Vec<String>,
    /// Set by the panel each frame it draws; `poll` does nothing heavy otherwise.
    pub shown: bool,
    /// Set by the panel on a frame with input: the fingerprint is checked now instead of after `THROTTLE`.
    pub input: bool,
    /// Fingerprint evaluations so far (tests assert an unchanged frame within `THROTTLE` does none).
    pub checks: u32,
    default: Value,
    gone: Option<SetTarget>,
    vfs_err: RefCell<Option<String>>,
    entry: Option<Value>,
    nif: Option<Arc<LoadedNif>>,
    failed: HashSet<i64>,
    on_screen: Option<Shown>,
    sent: BTreeMap<ShapeId, MaterialState>,
    /// Every slot path the last pushed scene's materials named (resolved or not): a JSON-only edit naming another
    /// one needs the push, which runs the VFS lookup.
    pushed_norms: HashSet<String>,
    /// What the viewport's renderer holds of the encoder's bytes: (path, mode) -> `Encoded.id`, and the mode each path
    /// is showing. Rebuilt by every scene push, kept in line by [`SetPreview::sync_textures`] (P1-B A/B).
    tex_sent: HashMap<(String, PreviewMode), u64>,
    tex_active: HashMap<String, PreviewMode>,
    /// Only a plain built-in can need the fallback for one normal path (Note TU1).
    rebuilt: Option<String>,
    want_scene: bool,
    /// The panel was drawn on the last polled frame: a pending scene push only counts as work while it is on screen.
    visible: bool,
    #[cfg(feature = "test-hooks")]
    pub hold_mesh_reads: bool,
    profile_scan: u64,
    querying: Option<u64>,
    loading: Option<(u64, i64)>,
    last_check: Option<Instant>,
    /// `PreviewModel::stopped` on the last poll.
    pub(crate) stopped: bool,
    next: u64,
    store: RefCell<Option<Store>>,
    store_tried: Cell<bool>,
    vfs_cache: RefCell<HashMap<String, Option<FileSource>>>,
    tx: Sender<SpMsg>,
    rx: Receiver<SpMsg>,
    /// The Meshes view's whole-run crash lines (Note GE14, `MeshesModel::pg_crashes`), set by the app.
    crashes: Vec<String>,
    /// Note GG: the material-object layer is on (this session only, like `tiling`).
    pub mato_layer: bool,
    /// The followed set's `cs_mato` block, as last read.
    mato_block: Option<CsBlock>,
    /// The record the block's EDIDs picked (`None`: none), the read it needs, and its DATA once read.
    mato_rec: Option<WinRec>,
    mato_key: Option<MatoKey>,
    mato_data: Option<esp::MatoData>,
    /// A record was picked and its DATA is read or being read (false: default coverage).
    mato_found: bool,
    /// The one plugin read running (each can hold a ~250 MB buffer), and the keys waiting for it, each once, with their
    /// EDID. A finished read is cached under its own key; a queued key no longer picked when its turn comes is skipped.
    mato_running: Option<MatoKey>,
    mato_queue: VecDeque<(MatoKey, String)>,
    mato_cache: HashMap<MatoKey, Option<esp::MatoData>>,
    /// Reads a plugin file (`std::fs::read`; a test seam).
    mato_reader: PluginReader,
    /// The record is to be picked again on the next shown frame (the layer turned on, the set changed).
    mato_due: bool,
    /// The next pick runs even for an unchanged record (the layer turned on): its plugin may have changed on disk.
    mato_repick: bool,
    /// Note GI10: the followed set's XPMF profile (`None`: no block, or one that cannot be built).
    xpmf_doc: Option<serde_json::Map<String, Value>>,
    /// The projected textures the profile names.
    xpmf_tex: Vec<XpmfTex>,
    /// Note GI17: the profile's textures changed with the layer on. The layer is pushed off until the next scene
    /// push, then on again, because the renderer reads the textures only when the layer turns on.
    xpmf_cycle: bool,
    /// The scene is pushed: the layer goes on again with the next `push_layer`, which is still to come.
    xpmf_resume: bool,
    /// What `xpmf_doc` and `xpmf_tex` were built from (the project, the followed set, whether it has a `cs_mato`
    /// block, the shown encodes): an idle frame rebuilds nothing.
    xpmf_key: Option<(std::sync::Weak<ResolvedSelection>, u64)>,
}

impl Default for SetPreview {
    /// No IO and no threads: no store path, disabled.
    fn default() -> SetPreview {
        let mut s = SetPreview::from_settings(None);
        s.enabled = false;
        s
    }
}

impl SetPreview {
    /// `store_path`: the scan DB. Opens nothing until shown.
    pub fn from_settings(store_path: Option<PathBuf>) -> SetPreview {
        let (tx, rx) = channel();
        SetPreview {
            v3: {
                let mut v = Viewport3d::new();
                v.panel = "set_preview";
                v
            },
            enc: Encoder::default(),
            enabled: true,
            store_path,
            fp: None,
            candidates: Candidates::NotAsked,
            choice: HashMap::new(),
            project: None,
            tiling: 1.0,
            rows: vec![],
            notices: vec![],
            nif_notices: vec![],
            shown: false,
            input: false,
            checks: 0,
            gone: None,
            vfs_err: RefCell::new(None),
            default: document(&[]).to_value()["default"].clone(),
            entry: None,
            nif: None,
            failed: HashSet::new(),
            on_screen: None,
            sent: BTreeMap::new(),
            pushed_norms: HashSet::new(),
            tex_sent: HashMap::new(),
            tex_active: HashMap::new(),
            rebuilt: None,
            want_scene: false,
            visible: false,
            #[cfg(feature = "test-hooks")]
            hold_mesh_reads: false,
            profile_scan: 0,
            querying: None,
            loading: None,
            last_check: None,
            stopped: false,
            next: 0,
            store: RefCell::new(None),
            store_tried: Cell::new(false),
            vfs_cache: RefCell::new(HashMap::new()),
            tx,
            rx,
            crashes: vec![],
            mato_layer: false,
            mato_block: None,
            mato_rec: None,
            mato_key: None,
            mato_data: None,
            mato_found: false,
            mato_running: None,
            mato_queue: VecDeque::new(),
            mato_cache: HashMap::new(),
            mato_reader: Arc::new(|p: &Path| std::fs::read(p)),
            mato_due: false,
            mato_repick: false,
            xpmf_doc: None,
            xpmf_tex: vec![],
            xpmf_cycle: false,
            xpmf_resume: false,
            xpmf_key: None,
        }
    }

    /// Note GE14: the whole-run crash lines; a change re-pushes the scene.
    pub fn set_crashes(&mut self, crashes: Vec<String>) {
        if crashes != self.crashes {
            self.crashes = crashes;
            self.want_scene = true;
        }
    }

    /// Note GE14: with a crashing JSON loaded every simulated shape keeps its source material and shows the lines.
    fn crashed(&self, rows: Vec<ShapeRow>, sources: &[MaterialState]) -> Vec<ShapeRow> {
        if self.crashes.is_empty() {
            return rows;
        }
        let lines = self.crashes.join(" ");
        rows.into_iter()
            .zip(sources)
            .map(|(r, src)| ShapeRow {
                outcome: Outcome::Crash(lines.clone()),
                material: src.clone(),
                ..r
            })
            .collect()
    }

    pub fn mode(&self) -> PreviewMode {
        self.enc.mode()
    }

    /// Whether this app can draw a mesh at all. `SdcApp` always enables its preview, so without a graphics device only
    /// `gpu_available` says no.
    pub fn can_draw(&self, m: &AppModel) -> bool {
        self.enabled && m.gpu_available
    }

    /// Encoded / Source (not persisted): only the encodes change, the meshes stay. With both variants encoded this
    /// is a `SetTextureVariant` per path and nothing else; otherwise the new mode encodes as before and its bytes
    /// are swapped in when they land. The viewport cannot take it yet (no load of this scene sent): push the scene.
    pub fn set_mode(&mut self, mode: PreviewMode) {
        if mode == self.enc.mode() {
            return;
        }
        self.enc.set_mode(mode, Instant::now());
        if !self.sync_textures() {
            self.want_scene = true;
        }
    }

    #[cfg(feature = "test-hooks")]
    pub fn pending_mesh_reads(&self) -> (Option<u64>, Option<(u64, i64)>) {
        (self.querying, self.loading)
    }

    #[cfg(feature = "test-hooks")]
    pub fn answer_query(&self, token: u64, candidates: Vec<Candidate>) {
        self.tx
            .send(SpMsg::Queried {
                token,
                result: Ok(candidates),
            })
            .unwrap();
    }

    #[cfg(feature = "test-hooks")]
    pub fn answer_mesh(&self, token: u64, result: Result<LoadedNif, String>) {
        self.tx.send(SpMsg::NifLoaded { token, result }).unwrap();
    }

    /// Test seam: a query and a NIF-load completion carrying `token`, as a worker would send them.
    #[cfg(feature = "test-hooks")]
    pub fn inject_stale(&self, token: u64, error: &str) {
        let _ = self.tx.send(SpMsg::Queried {
            token,
            result: Err(error.into()),
        });
        let _ = self.tx.send(SpMsg::NifLoaded {
            token,
            result: Err(error.into()),
        });
    }

    /// Encodes, queries, NIF reads, the viewport or a scene to send are in flight.
    pub fn busy(&self) -> bool {
        // Hidden, `pump` never runs: waiting (debounced) members are not work until the panel is shown again.
        self.v3.busy()
            || (if self.shown || self.visible {
                self.enc.busy()
            } else {
                self.enc.in_flight()
            })
            || self.querying.is_some()
            || self.loading.is_some()
            || self.mato_running.is_some()
            || (self.xpmf_resume && (self.shown || self.visible))
            || (self.want_scene && !self.enc.paused && (self.shown || self.visible))
    }

    pub fn poll(&mut self, m: &AppModel) {
        self.poll_at(m, Instant::now())
    }

    /// `poll` at a given time (tests drive the debounce and the throttle). Call once per frame.
    pub fn poll_at(&mut self, m: &AppModel, now: Instant) {
        if self.project != m.root {
            self.project.clone_from(&m.root);
            self.choice
                .retain(|target, _| matches!(target, SetTarget::Key(_)));
            self.fp = None;
            self.gone = None;
        }
        let resumed = self.v3.set_profiles_paused(m.scan_store_unsettled);
        if self.profile_scan != m.scans_finished {
            self.profile_scan = m.scans_finished;
            self.v3.refresh_profiles();
            self.last_check = None;
        } else if resumed {
            self.v3.read_profiles(self.store_path.as_deref(), &[]);
        }
        let stopped = m.preview.stopped();
        match (std::mem::replace(&mut self.stopped, stopped), stopped) {
            (false, true) => self.enc.stop(now),
            // The members take the new plan's jobs before anything encodes, or go with the selection.
            (true, false) => {
                self.last_check = None;
                if m.resolved_selection().target.is_none() {
                    self.drop_set();
                }
            }
            _ => {}
        }
        // A finished encode on a scene that is already loaded is swapped in (`sync_textures`); the scene is pushed
        // for a first load and when an encode failed (the game's copy of the texture must come back).
        let changed = self.enc.poll();
        let failed = std::mem::take(&mut self.enc.scene_dirty);
        if changed && (failed || self.on_screen.is_none()) {
            self.want_scene = true;
        }
        self.drain();
        let shown = std::mem::take(&mut self.shown);
        let input = std::mem::take(&mut self.input);
        self.visible = shown;
        if m.group_selected() {
            self.drop_set();
            self.visible = false;
            self.v3.poll();
            return;
        }
        if !shown || !self.enabled {
            self.v3.poll();
            return;
        }
        let active = m.resolved_selection();
        let key = active.target.as_ref();
        let due = input
            || (key != self.fp.as_ref().map(|f| &f.set_key) && key != self.gone.as_ref())
            || self
                .last_check
                .is_none_or(|t| now.duration_since(t) >= THROTTLE);
        if due {
            self.last_check = Some(now);
            if let Some(k) = key {
                self.check(m, &active, k, now);
            }
        }
        // The selection and its inputs must invalidate the old profile before a ready answer can land.
        self.v3.poll();
        let mato_due = std::mem::take(&mut self.mato_due);
        // Every frame with the layer on, so a dragged value shows on the next frame (cached reads; Note GG).
        if due || mato_due || self.mato_layer {
            self.sync_mato(m, &active);
        }
        let paused = stopped || m.export.running.is_some();
        self.enc.pump(m.session.as_ref(), now, paused);
        if self.want_scene && self.enc.settled() && self.querying.is_none() {
            self.push_scene();
        }
        if !self.want_scene && !self.sync_textures() {
            self.want_scene = true;
        }
        for e in std::mem::take(&mut self.v3.swap_errors) {
            self.notice(e);
        }
        let e = self.vfs_err.borrow().clone();
        if let Some(e) = e {
            self.notice(e);
        }
    }

    fn nif_notice(&mut self, n: String) {
        self.nif_notices.push(n.clone());
        self.notice(n);
    }

    fn drop_nif_notices(&mut self) {
        let old = std::mem::take(&mut self.nif_notices);
        self.notices.retain(|n| !old.contains(n));
    }

    fn notice(&mut self, n: String) {
        if !self.notices.contains(&n) {
            self.notices.push(n);
        }
    }

    fn drop_set(&mut self) {
        if self.fp.is_none() {
            return;
        }
        self.enc.reset();
        self.rows.clear();
        self.notices.clear();
        self.nif = None;
        self.sent.clear();
        self.entry = None;
        self.fp = None;
        self.candidates = Candidates::NotAsked;
        self.querying = None;
        self.loading = None;
        self.on_screen = None;
        self.want_scene = false;
        self.v3.set_content(None, false);
    }

    fn check(&mut self, m: &AppModel, active: &ResolvedSelection, key: &SetTarget, now: Instant) {
        self.checks += 1;
        let Some(fp) = active
            .view()
            .map(|v| fingerprint_of(m, key, &active.views, v))
        else {
            // The followed set is gone: drop the scene and remember the key so the next frames settle.
            self.drop_set();
            if self.gone.as_ref() != Some(key) {
                self.gone = Some(key.clone());
            }
            return;
        };
        self.gone = None;
        let d = classify(self.fp.as_ref(), &fp, &self.default);
        let relock = self
            .fp
            .as_ref()
            .is_some_and(|f| f.landscape != fp.landscape);
        if d == Delta::default() && !relock {
            // Only the badge differs (pbr <-> pbr_grass): no rebuild, but keep the new fingerprint.
            if self.fp.as_ref().is_some_and(|f| f.grass != fp.grass) {
                self.fp = Some(fp);
            }
            return;
        }
        if d.set {
            self.forget_mato();
            self.enc.reset();
            self.rows.clear();
            self.notices.clear();
            self.nif_notices.clear();
            self.nif = None;
            self.failed.clear();
            self.sent.clear();
            self.candidates = Candidates::NotAsked;
            self.querying = None;
            self.loading = None;
            self.on_screen = None;
            if self.fp.as_ref().is_none_or(|old| &old.set_key != key) {
                self.v3.set_content(None, false);
            }
        }
        self.entry = fp.entry.as_ref().map(|e| entry_node(e).to_value());
        self.enc.sync(m, fp.members.clone(), now, d.set);
        // A re-encoded member is swapped in when it lands (`sync_textures`); a newly blocked or unblocked one (Note HS5) needs the push now.
        let blocked = std::mem::take(&mut self.enc.scene_dirty);
        self.fp = Some(fp);
        if d.set || d.requery {
            self.requery();
        }
        if d.set || d.reload || relock || blocked {
            self.v3.cancel_profiles();
            self.want_scene = true;
        } else if d.material {
            self.apply_materials();
        }
    }

    fn requery(&mut self) {
        // A scan may have run since: reopen lazily, forget cached lookups.
        self.store_tried.set(false);
        *self.store.borrow_mut() = None;
        self.vfs_cache.borrow_mut().clear();
        *self.vfs_err.borrow_mut() = None;
        self.nif = None;
        // A read still running for the same copy is from before the scan.
        self.loading = None;
        self.drop_nif_notices();
        self.failed.clear();
        self.querying = None;
        self.notices.retain(|n| !n.starts_with("scan database: "));
        let Some(entry) = self.entry.clone() else {
            self.candidates = Candidates::NotAsked;
            return;
        };
        let Some(path) = self.store_path.clone().filter(|p| p.is_file()) else {
            self.candidates = Candidates::NoStore(NO_SCAN.into());
            return;
        };
        let Some((key, _)) = tex_key(&entry, &self.default) else {
            self.candidates = Candidates::Ready(vec![]);
            return;
        };
        self.next += 1;
        let token = self.next;
        self.querying = Some(token);
        self.candidates = Candidates::Querying;
        #[cfg(feature = "test-hooks")]
        if self.hold_mesh_reads {
            return;
        }
        let prepared = pgpsim::prepare(&entry, &self.default);
        spawn(
            self.tx.clone(),
            move || SpMsg::Queried {
                token,
                result: query(&path, &key, &prepared),
            },
            move |e| SpMsg::Queried {
                token,
                result: Err(format!("internal error in the mesh query: {e}")),
            },
        );
    }

    fn drain(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                SpMsg::Queried { token, result } if self.querying == Some(token) => {
                    self.querying = None;
                    match result {
                        Ok(c) => self.candidates = Candidates::Ready(c),
                        Err(e) => self.candidates = Candidates::Error(e),
                    }
                    self.want_scene = true;
                }
                SpMsg::NifLoaded { token, result }
                    if self.loading.is_some_and(|(t, _)| t == token) =>
                {
                    let (_, copy) = self.loading.take().expect("checked above");
                    self.drop_nif_notices();
                    match result {
                        Ok(n) => {
                            for e in n.parsed.errors.iter().chain(&n.parsed.warnings) {
                                self.nif_notice(format!("{}: {e}", n.nif_path));
                            }
                            self.nif = Some(Arc::new(n));
                        }
                        Err(e) => {
                            self.failed.insert(copy);
                            self.nif_notice(e);
                        }
                    }
                    self.want_scene = true;
                }
                SpMsg::MatoRead { key, result } if self.mato_running.as_ref() == Some(&key) => {
                    self.mato_running = None;
                    // A read for a key that is no longer picked is cached for a later pick, never shown.
                    let current = self.mato_key.as_ref() == Some(&key);
                    match result {
                        Ok(d) => {
                            self.mato_cache.insert(key, d);
                            if current {
                                self.mato_data = d;
                                self.mato_found = d.is_some();
                            }
                        }
                        // Counts as no record; not cached, so the next pick reads again.
                        Err(e) if current => {
                            self.mato_found = false;
                            self.notice(e);
                        }
                        Err(_) => {}
                    }
                    if current {
                        self.push_layer();
                    }
                    self.next_mato_read();
                }
                _ => {}
            }
        }
    }

    /// The mesh drawn now: the set's choice when usable, else the best usable candidate, else the sphere.
    pub fn pick(&self) -> Pick {
        let Some(fp) = &self.fp else {
            return Pick::Builtin(Builtin::Sphere);
        };
        if fp.landscape {
            return Pick::Builtin(Builtin::Plane);
        }
        let choice = self
            .choice
            .get(&fp.set_key)
            .copied()
            .unwrap_or(MeshChoice::Auto);
        let list: &[Candidate] = match (&self.candidates, fp.entry.is_some()) {
            (Candidates::Ready(v), true) => v,
            _ => &[],
        };
        let usable = |c: &&Candidate| !c.le_mesh && !self.failed.contains(&c.load_copy_id);
        let best = || list.iter().find(usable);
        let found = match choice {
            MeshChoice::Builtin(b) => return Pick::Builtin(b),
            MeshChoice::Nif(id) => list
                .iter()
                .filter(usable)
                .find(|c| c.load_copy_id == id)
                .or_else(best),
            MeshChoice::Auto => best(),
        };
        found.map_or(Pick::Builtin(Builtin::Sphere), |c| Pick::Nif(c.clone()))
    }

    /// The user's mesh choice for the followed set (`Auto` when none).
    pub fn choice(&self) -> MeshChoice {
        self.fp
            .as_ref()
            .and_then(|fp| self.choice.get(&fp.set_key).copied())
            .unwrap_or(MeshChoice::Auto)
    }

    /// Design §7: a landscape set's tiling. A constant-buffer change only (`SetMaterial`; samplers already WRAP).
    pub fn set_tiling(&mut self, t: f32) {
        let t = (t.clamp(1.0, 3.0) * 2.0).round() / 2.0;
        if t != self.tiling {
            self.tiling = t;
            self.apply_materials();
        }
    }

    /// The tiling on a landscape set's material, applied after the pgpsim patch (pgpsim overwrites `uv_scale`).
    fn tiled(&self, mut m: MaterialState) -> MaterialState {
        if self.fp.as_ref().is_some_and(|f| f.landscape) {
            let [u, v] = m.params.uv_scale;
            m.params.uv_scale = [u * self.tiling, v * self.tiling];
        }
        m
    }

    pub fn choose(&mut self, c: MeshChoice) {
        if let Some(fp) = &self.fp {
            self.v3.cancel_profiles();
            self.choice.insert(fp.set_key.clone(), c);
            self.drop_nif_notices();
            self.want_scene = true;
        }
    }

    /// Opens the UI thread's read-only connection on first use; a failure goes to `vfs_err`.
    fn open_store(&self) {
        if self.store_tried.get() {
            return;
        }
        self.store_tried.set(true);
        if let Some(p) = self.store_path.as_ref().filter(|p| p.is_file()) {
            match Store::open_read_only(p) {
                Ok(st) => *self.store.borrow_mut() = Some(st),
                Err(e) => *self.vfs_err.borrow_mut() = Some(format!("scan database: {e}")),
            }
        }
    }

    /// The game's copy of `norm` (UI-thread read-only connection, opened on first use; lookups cached).
    fn vfs_lookup(&self, norm: &str) -> Option<FileSource> {
        if let Some(hit) = self.vfs_cache.borrow().get(norm) {
            return hit.clone();
        }
        self.open_store();
        if self.vfs_err.borrow().is_some() {
            return None;
        }
        let found = match self
            .store
            .borrow()
            .as_ref()
            .map(|s| s.texture_location(norm))
        {
            Some(Err(e)) => {
                *self.vfs_err.borrow_mut() = Some(format!("scan database: {e}"));
                return None;
            }
            Some(Ok(f)) => f.map(|(k, r)| FileSource::from_store(k, &r, norm)),
            None => None,
        };
        self.vfs_cache
            .borrow_mut()
            .insert(norm.to_string(), found.clone());
        found
    }

    /// PGPatcher's existence check (01 §1.4, TP:348-375). pgpsim calls it for every non-empty slot after its slot
    /// pass, including untouched vanilla slots, `slotN` paths and the cubemap, in PGPatcher form (backslashes, lower
    /// case). True when sdc produces the path (a member that can be encoded, a rowless link) or the game has a winning
    /// copy of it,
    /// loose or in a BSA (`Store::texture_location` over `tex_winner`, which holds BSA origins too). Without this,
    /// a shape that keeps a vanilla slot would come back as `Skip`.
    pub fn exists(&self, pgp_path: &str) -> bool {
        let n = canon(pgp_path);
        // Unknown (a store error) counts as existing: an error must never show a false "will be skipped".
        let rowless = self.fp.as_ref().is_some_and(|f| f.rowless.contains(&n));
        rowless
            || self.enc.produces(&n)
            || self.vfs_lookup(&n).is_some()
            || self.vfs_err.borrow().is_some()
    }

    /// Adds the game's copy of every slot texture of `materials` that `map` lacks (a path PGPatcher wrote that the
    /// source NIF did not name: another mod's `_rmaos`, a `slotN`).
    fn add_vfs(&self, map: &mut HashMap<String, FileSource>, materials: &[&MaterialState]) {
        for t in materials.iter().flat_map(|m| m.slots.iter()) {
            if t.norm.is_empty() || map.contains_key(&t.norm) {
                continue;
            }
            if let Some(src) = self.vfs_lookup(&t.norm) {
                map.insert(t.norm.clone(), src);
            }
        }
        // Note GG: the material-object layer's four global textures, whether or not the layer is on now (it resolves
        // them through this map when it turns on, without a new load).
        for (_, p) in render3d::textures::PROJECTED {
            if !map.contains_key(p) {
                if let Some(src) = self.vfs_lookup(p) {
                    map.insert(p.to_string(), src);
                }
            }
        }
        // Note OT: CS's installed skin detail map, optional.
        let detail = nif::path::CS_SKIN_DETAIL;
        if !map.contains_key(detail) {
            if let Some(src) = self.vfs_lookup(detail) {
                map.insert(detail.into(), FileSource::Optional(Box::new(src)));
            }
        }
        // The skin RFAOS and wetness (GN1) candidates too (render3d resolves only through this map), optional: a
        // failed read is quiet.
        for m in materials {
            let slot = |i: usize| m.slots.get(i).map_or("", |p| p.norm.as_str());
            for c in super::meshes::skin_map_guesses(m.shader_type, slot(1), slot(7)) {
                if map.contains_key(&c) {
                    continue;
                }
                if let Some(src) = self.vfs_lookup(&c) {
                    map.insert(c, FileSource::Optional(Box::new(src)));
                }
            }
        }
    }

    /// The built-in shape's material and row: the entry simulated on a matching stand-in, or the plain textures.
    fn builtin_scene(&mut self) -> (MaterialState, ShapeRow) {
        let name: std::sync::Arc<str> = "Built-in shape".into();
        if let Some(entry) = self.entry.clone() {
            if let Some((src, nif)) = builtin_source(&entry, &self.default) {
                let rows = simulate_shapes(
                    &entry,
                    &self.default,
                    &nif,
                    &[(ShapeId(0), name, src.clone())],
                    &|p| self.exists(p),
                );
                let mut rows = self.crashed(rows, &[src]);
                let mut row = rows.remove(0);
                row.material = self.tiled(row.material);
                return (row.material.clone(), row);
            }
            if !self.notices.iter().any(|n| n == NO_BUILTIN_MATCH) {
                self.notices.push(NO_BUILTIN_MATCH.into());
            }
        }
        let members = self
            .fp
            .as_ref()
            .map(|f| f.members.clone())
            .unwrap_or_default();
        let m = self.tiled(plain_material(&members));
        (
            m.clone(),
            ShapeRow {
                id: ShapeId(0),
                name,
                outcome: Outcome::Plain,
                material: m,
            },
        )
    }

    fn nif_rows(&self, nif: &LoadedNif, entry: &Value) -> Vec<ShapeRow> {
        let shapes: Vec<(ShapeId, std::sync::Arc<str>, MaterialState)> = nif
            .parsed
            .shapes
            .iter()
            .map(|s| (s.id, s.name.clone(), s.material.clone()))
            .collect();
        let rows = simulate_shapes(entry, &self.default, &nif.nif_path, &shapes, &|p| {
            self.exists(p)
        });
        let sources: Vec<MaterialState> = shapes.into_iter().map(|(_, _, m)| m).collect();
        self.crashed(rows, &sources)
    }

    /// Builds the scene and hands it to the viewport: every shape simulated, its material written into the parsed
    /// NIF before `LoadParsed` (no first-load edit burst), textures = the game's copies overlaid by the set's
    /// encodes. A NIF not read yet is read first (off the UI thread); the push repeats when it arrives.
    fn push_scene(&mut self) {
        self.want_scene = false;
        let memory = self.enc.memory_sources();
        self.v3.set_load_variant(variant_of(self.enc.mode()));
        match self.pick() {
            Pick::Builtin(b) => {
                if let (Candidates::Ready(l), Some(fp)) = (&self.candidates, &self.fp) {
                    let auto =
                        !matches!(self.choice.get(&fp.set_key), Some(MeshChoice::Builtin(_)));
                    if auto && !fp.landscape && !l.is_empty() && l.iter().all(|c| c.le_mesh) {
                        self.notice(LE_ONLY.into());
                    }
                }
                let (material, row) = self.builtin_scene();
                let mut textures = memory;
                self.add_vfs(&mut textures, &[&material]);
                self.apply_xpmf_textures(&mut textures);
                let same = self.on_screen == Some(Shown::Builtin(b));
                self.on_screen = Some(Shown::Builtin(b));
                self.rebuilt = self.builtin_fallback(&material).map(str::to_owned);
                self.serve_rebuilt(&mut textures);
                self.next += 1;
                self.v3.set_content(
                    Some(Content::Builtin {
                        key: self.next,
                        shape: b,
                        material: material.clone(),
                        textures: Arc::new(textures),
                    }),
                    same,
                );
                self.pushed_norms = slot_norms(&[&material]);
                self.sent = BTreeMap::from([(ShapeId(0), material)]);
                self.rows = vec![row];
            }
            Pick::Nif(c) => {
                let Some(nif) = self
                    .nif
                    .clone()
                    .filter(|n| n.load_copy_id == c.load_copy_id)
                else {
                    self.start_nif(&c);
                    return;
                };
                let Some(entry) = self.entry.clone() else {
                    return;
                };
                let rows = self.nif_rows(&nif, &entry);
                let mut parsed = nif.parsed.clone();
                for (s, r) in parsed.shapes.iter_mut().zip(&rows) {
                    s.material = r.material.clone();
                }
                let mut textures = nif.vfs.clone();
                self.add_vfs(
                    &mut textures,
                    &rows.iter().map(|r| &r.material).collect::<Vec<_>>(),
                );
                textures.extend(memory);
                self.apply_xpmf_textures(&mut textures);
                let same = self.on_screen == Some(Shown::Nif(c.load_copy_id));
                self.on_screen = Some(Shown::Nif(c.load_copy_id));
                self.rebuilt = None;
                self.next += 1;
                self.v3.set_content(
                    Some(Content::Parsed {
                        key: self.next,
                        nif: Arc::new(parsed),
                        textures: Arc::new(textures),
                    }),
                    same,
                );
                self.pushed_norms =
                    slot_norms(&rows.iter().map(|r| &r.material).collect::<Vec<_>>());
                self.sent = rows.iter().map(|r| (r.id, r.material.clone())).collect();
                self.rows = rows;
            }
        }
        self.v3.read_profiles(self.store_path.as_deref(), &[]);
        self.xpmf_resume |= std::mem::take(&mut self.xpmf_cycle);
        self.reset_tex_mirror();
    }

    /// A built-in without a PBR patch uses type 0 even for Advanced Skin (no CS_SKIN_SHADING).
    fn builtin_fallback<'a>(&self, m: &'a MaterialState) -> Option<&'a str> {
        if !self.fp.as_ref()?.rebuilds_z
            || m.is_pbr()
            || m.shader_type != 0
            || m.slsf1 & MODEL_SPACE_NORMALS != 0
            || !m.drawn()
        {
            return None;
        }
        m.slots
            .get(1)
            .map(|t| t.norm.as_str())
            .filter(|p| !p.is_empty())
    }

    /// Serves the rebuilt copies. After `apply_xpmf_textures`: the game does not rebuild a projected normal (Note IP1),
    /// so the layer keeps the stored one.
    fn serve_rebuilt(&self, textures: &mut HashMap<String, FileSource>) {
        let Some(p) = self.rebuilt.as_deref() else {
            return;
        };
        let owners = path_owners(&self.enc.members, Some(p));
        if let Some(e) = owners.get(p).and_then(|m| m.state.shown()) {
            let (id, bytes) = e.served(true);
            textures.insert(
                p.to_owned(),
                FileSource::Memory {
                    id,
                    bytes: bytes.clone(),
                },
            );
        }
    }

    fn start_nif(&mut self, c: &Candidate) {
        if self.loading.is_some_and(|(_, id)| id == c.load_copy_id) {
            return;
        }
        let Some(path) = self.store_path.clone() else {
            return;
        };
        self.next += 1;
        let token = self.next;
        self.loading = Some((token, c.load_copy_id));
        #[cfg(feature = "test-hooks")]
        if self.hold_mesh_reads {
            return;
        }
        let c = c.clone();
        spawn(
            self.tx.clone(),
            move || SpMsg::NifLoaded {
                token,
                result: load_nif(&path, &c),
            },
            move |e| SpMsg::NifLoaded {
                token,
                result: Err(format!("internal error reading the NIF: {e}")),
            },
        );
    }

    /// After a scene push the renderer holds exactly what `memory_sources` and `serve_rebuilt` served, as the current
    /// mode's variant (`set_load_variant`), and shows it.
    fn reset_tex_mirror(&mut self) {
        self.tex_sent.clear();
        self.tex_active.clear();
        let mode = self.enc.mode();
        for (p, m) in path_owners(&self.enc.members, self.rebuilt.as_deref()) {
            // A path without bytes on show may still be loaded from the game's copy, under the same label.
            self.tex_active.insert(p.to_owned(), mode);
            if let Some(e) = m.state.shown() {
                let (id, _) = e.served(self.rebuilt.as_deref() == Some(p));
                self.tex_sent.insert((p.to_owned(), mode), id);
            }
        }
    }

    /// Brings the renderer's copy of the set's textures in line with the encoder without a scene push (P1-B Task 8):
    /// the shown mode's Fresh bytes as `SwapTexture`; once A/B is in use the other mode's Fresh bytes beside them
    /// (only for a path the renderer already shows: a lone copy would become the shown one) and an empty
    /// `SwapTexture` for a copy that went stale; then `SetTextureVariant` for the shown mode. False when the viewport
    /// cannot take a required command (no load of this scene has been sent yet): the caller pushes the scene.
    fn sync_textures(&mut self) -> bool {
        if self.on_screen.is_none() {
            return true;
        }
        let mode = self.enc.mode();
        let other = mode.other();
        let ab = self.enc.ab_active();
        let owners = path_owners(&self.enc.members, self.rebuilt.as_deref());
        let mut want: Vec<(String, PreviewMode, u64, &Arc<Vec<u8>>)> = vec![];
        let mut stale: Vec<(String, PreviewMode)> = vec![];
        for (&p, m) in &owners {
            let rebuilt = self.rebuilt.as_deref() == Some(p);
            if let EncState::Fresh(e) = &m.state {
                let (id, dds) = e.served(rebuilt);
                want.push((p.to_owned(), mode, id, dds));
            }
            match (&m.alt, ab) {
                (Some(e), true) => {
                    let (id, dds) = e.served(rebuilt);
                    want.push((p.to_owned(), other, id, dds));
                }
                // A stale copy goes, unless it is the one on screen (a flip before the new mode landed keeps
                // showing the old picture until it does).
                _ if self.tex_sent.contains_key(&(p.to_owned(), other))
                    && self.tex_active.get(p) != Some(&other) =>
                {
                    stale.push((p.to_owned(), other))
                }
                _ => {}
            }
        }
        let mut flip: HashSet<String> = HashSet::new();
        for (p, label, id, dds) in want.iter().filter(|w| w.1 == mode) {
            let sent = self.tex_sent.get(&(p.clone(), *label));
            if sent == Some(id) {
                continue;
            }
            let is_new = sent.is_none();
            if !self
                .v3
                .swap_texture(p.clone(), Arc::clone(dds), variant_of(*label))
            {
                return false;
            }
            self.tex_sent.insert((p.clone(), *label), *id);
            // The renderer shows the first texture a path gets.
            self.tex_active.entry(p.clone()).or_insert(*label);
            if is_new {
                flip.insert(p.clone());
            }
        }
        for (p, label, id, dds) in want.iter().filter(|w| w.1 == other) {
            if !self.tex_sent.contains_key(&(p.clone(), mode))
                || self.tex_sent.get(&(p.clone(), *label)) == Some(id)
            {
                continue;
            }
            // Not required: refused now, tried again on the next frame.
            if self
                .v3
                .swap_texture(p.clone(), Arc::clone(dds), variant_of(*label))
            {
                self.tex_sent.insert((p.clone(), *label), *id);
            }
        }
        for key in stale {
            if self
                .v3
                .swap_texture(key.0.clone(), Arc::new(vec![]), variant_of(key.1))
            {
                self.tex_sent.remove(&key);
            }
        }
        for p in owners.into_keys().map(str::to_owned) {
            if !self.tex_sent.contains_key(&(p.clone(), mode)) {
                continue;
            }
            if flip.contains(&p) || self.tex_active.get(&p) != Some(&mode) {
                if !self.v3.set_texture_variant(p.clone(), variant_of(mode)) {
                    return false;
                }
                self.tex_active.insert(p, mode);
            }
        }
        true
    }

    /// A JSON-only change (spec §2.3): simulate again on the stored source materials and send `SetMaterial` for
    /// the shapes whose material changed; a full push when the viewport has not sent a load of this scene yet, or a
    /// normal is now served as another copy.
    fn apply_materials(&mut self) {
        let rows = match self.on_screen {
            Some(Shown::Builtin(_)) => vec![self.builtin_scene().1],
            Some(Shown::Nif(id)) => {
                let Some(entry) = self.entry.clone() else {
                    return;
                };
                match self.nif.clone().filter(|n| n.load_copy_id == id) {
                    Some(nif) => self.nif_rows(&nif, &entry),
                    None => {
                        self.want_scene = true;
                        return;
                    }
                }
            }
            None => {
                self.want_scene = true;
                return;
            }
        };
        if rows.iter().any(|r| {
            self.sent
                .get(&r.id)
                .is_some_and(|old| super::viewport3d::profile_changed(old, &r.material))
        }) || !slot_norms(&rows.iter().map(|r| &r.material).collect::<Vec<_>>())
            .is_subset(&self.pushed_norms)
            || matches!(self.on_screen, Some(Shown::Builtin(_)))
                && self.builtin_fallback(&rows[0].material) != self.rebuilt.as_deref()
        {
            self.v3.cancel_profiles();
            self.want_scene = true;
            return;
        }
        for r in &rows {
            if self.sent.get(&r.id) == Some(&r.material) {
                continue;
            }
            if self.v3.set_material(r.id, r.material.clone()) {
                self.sent.insert(r.id, r.material.clone());
            } else {
                self.want_scene = true;
            }
        }
        self.rows = rows;
    }
}

/// The non-empty slot paths of `materials`.
fn slot_norms(materials: &[&MaterialState]) -> HashSet<String> {
    materials
        .iter()
        .flat_map(|m| m.slots.iter())
        .filter(|t| !t.norm.is_empty())
        .map(|t| t.norm.clone())
        .collect()
}

/// Note GI10: the profile's `falloffScale`, `falloffBias` and `noiseUVScale` replace the record's values, and (Note IO3)
/// `materialUVScale` and `detailUVScale` set the two tile sizes. A key that is missing, not a finite number, or (for
/// the noise and tile scales) not above 0 keeps the value `layer` has.
pub fn apply_profile(layer: &mut ProjectedLayer, doc: &serde_json::Map<String, Value>) {
    let num = |k: &str| {
        doc.get(k)
            .and_then(Value::as_f64)
            .map(|x| x as f32)
            .filter(|x| x.is_finite())
    };
    if let Some(x) = num("falloffScale") {
        layer.falloff_scale = x;
    }
    if let Some(x) = num("falloffBias") {
        layer.falloff_bias = x;
    }
    if let Some(x) = num("noiseUVScale").filter(|x| *x > 0.0 && (1.0 / x).is_finite()) {
        layer.noise_uv_scale = x;
    }
    // A tile size the renderer cannot use leaves the layer's own (none), as the record has no such value.
    let tile = |k: &str| num(k).filter(|x| *x > 0.0);
    layer.material_uv_scale = tile("materialUVScale").or(layer.material_uv_scale);
    layer.detail_uv_scale = tile("detailUVScale").or(layer.detail_uv_scale);
}

/// The projected texture slots a profile fills: (canonical path the layer resolves, the profile key).
const XPMF_TEXTURES: [(u32, &str); 4] = [
    (3, "diffuseTexture"),
    (8, "normalTexture"),
    (10, "detailNormalTexture"),
    (11, "noiseTexture"),
];

/// The textures the profile names, without their own members.
fn xpmf_textures(doc: &serde_json::Map<String, Value>) -> Vec<XpmfTex> {
    XPMF_TEXTURES
        .iter()
        .filter_map(|(reg, key)| {
            let path = doc.get(*key)?.as_str().filter(|s| !s.is_empty())?;
            let (_, canonical) = render3d::textures::PROJECTED
                .iter()
                .find(|(r, _)| r == reg)?;
            Some(XpmfTex {
                canonical,
                shown: path.to_string(),
                path: super::xpmf_json::texture_key(path, '/'),
                own: None,
            })
        })
        .collect()
}

/// Note GG: the material-object layer.
impl SetPreview {
    /// The "Material object layer" toggle. Turning it on picks the record again on the next shown frame (its plugin
    /// may have changed: a new mtime is a new read); until its DATA is read the layer shows default coverage.
    pub fn set_mato_layer(&mut self, on: bool) {
        if on != self.mato_layer {
            self.mato_layer = on;
            self.mato_due = true;
            self.mato_repick = on;
            self.push_layer();
        }
    }

    /// Test seam: reads the MATO record's plugin with `r` instead of `std::fs::read`.
    #[cfg(feature = "test-hooks")]
    pub fn set_plugin_reader(&mut self, r: PluginReader) {
        self.mato_reader = r;
    }

    fn forget_mato(&mut self) {
        self.mato_rec = None;
        self.mato_key = None;
        self.mato_data = None;
        self.mato_found = false;
        self.mato_due = true;
    }

    /// The preview path under which the set's own member that writes `want` (a canonical Data-relative path) is
    /// served, so a profile naming this project's output shows this session's bytes before anything is exported.
    fn own_member(&self, m: &AppModel, root: &Path, want: &str) -> Option<(String, Option<u64>)> {
        let mem = self.enc.members.values().find(|mem| {
            m.item(&mem.slot.item)
                .and_then(|i| i.job.as_ref())
                .and_then(|j| super::xpmf_json::data_rel(root, &j.output))
                .is_some_and(|r| super::xpmf_json::output_key(&r) == want)
        })?;
        let path = mem.slot.paths.first()?.clone();
        Some((path, mem.state.shown().map(|e| e.id)))
    }

    /// A number that changes whenever a member shows other bytes (or members come and go).
    fn shown_rev(&self) -> u64 {
        self.enc.members.values().fold(0u64, |a, mem| {
            let id = mem.state.shown().map_or(0, |e| e.id);
            a.wrapping_add(id.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(1))
        })
    }

    /// The text a projected path is shown as in a grey line: the profile's path when the profile named it.
    fn xpmf_shown<'a>(&'a self, canonical: &'a str) -> &'a str {
        self.xpmf_tex
            .iter()
            .find(|t| t.canonical == canonical)
            .map_or(canonical, |t| t.shown.as_str())
    }

    /// Note GI10: each projected texture the profile names is served from the set's own member that writes it
    /// (this session's bytes), else the load order's copy of the profile's path. A path neither has is removed from
    /// the map, so the layer shows its plain fallback and the grey line names the profile's path (`xpmf_shown`).
    fn apply_xpmf_textures(&self, textures: &mut HashMap<String, FileSource>) {
        for t in &self.xpmf_tex {
            let src = t
                .own
                .as_ref()
                .and_then(|(o, _)| textures.get(o).cloned())
                .or_else(|| textures.get(&t.path).cloned())
                .or_else(|| self.vfs_lookup(&t.path));
            match src {
                Some(s) => {
                    textures.insert(t.canonical.to_string(), s);
                }
                None => {
                    textures.remove(t.canonical);
                }
            }
        }
    }

    /// The followed set's block, and with the layer on its record (design D3): the first EDID of `edids` the scan
    /// has as a winning MATO (ASCII case-insensitive, as `esp::mato_data` matches it). Then the layer is pushed.
    fn sync_mato(&mut self, m: &AppModel, active: &Arc<ResolvedSelection>) {
        let shown = self.shown_rev();
        let changed = self
            .xpmf_key
            .as_ref()
            .is_none_or(|(owner, rev)| owner.as_ptr() != Arc::as_ptr(active) || *rev != shown);
        if changed {
            self.xpmf_key = Some((Arc::downgrade(active), shown));
            let v = active.view().filter(|_| self.fp.is_some());
            self.mato_block = v.and_then(|v| v.cs_mato.as_deref()).cloned();
            self.xpmf_doc = v
                .filter(|_| self.mato_block.is_some())
                .and_then(|v| super::xpmf_json::preview_profile(m, &v.id));
            let root = m.output_root();
            let tex: Vec<XpmfTex> = self
                .xpmf_doc
                .as_ref()
                .map(xpmf_textures)
                .unwrap_or_default();
            let tex = tex
                .into_iter()
                .map(|t| XpmfTex {
                    own: self.own_member(m, &root, &t.path),
                    ..t
                })
                .collect();
            if tex != self.xpmf_tex {
                // The scene's texture map holds them: push it again, and turn the layer off and on if it is on.
                self.xpmf_tex = tex;
                self.want_scene = true;
                // Also right after a cycle's scene push (`xpmf_resume`): the layer is still off, but the new map is not
                // pushed yet, so a layer turned on now would read the old one.
                self.xpmf_cycle |= self.v3.projected().is_some() || self.xpmf_resume;
            }
        }
        if let (true, Some(b)) = (self.mato_layer, &self.mato_block) {
            // A scan read error is no record (the CS PBR card reports scan errors).
            let rec = m.scan_records().ok().and_then(|r| {
                b.edids.iter().find_map(|e| {
                    r.mato
                        .iter()
                        .find(|w| w.edid.eq_ignore_ascii_case(e))
                        .cloned()
                })
            });
            if std::mem::take(&mut self.mato_repick) || rec != self.mato_rec {
                self.pick_record(rec);
            }
        }
        self.push_layer();
    }

    /// The DATA of `rec`: from the cache, else read from its plugin on a worker (Skyrim.esm is ~250 MB).
    fn pick_record(&mut self, rec: Option<WinRec>) {
        self.mato_rec.clone_from(&rec);
        self.mato_key = None;
        self.mato_data = None;
        self.mato_found = false;
        let Some(w) = rec else {
            return;
        };
        self.open_store();
        let path = match (self.vfs_err.borrow().clone(), self.store.borrow().as_ref()) {
            (Some(e), _) => Err(e),
            (None, Some(s)) => s
                .plugin_path(&w.plugin)
                .map_err(|e| format!("scan database: {e}")),
            (None, None) => Ok(None),
        };
        let path = match path {
            Ok(Some(p)) => p,
            Ok(None) => return,
            Err(e) => return self.notice(e),
        };
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        let key: MatoKey = (path, mtime, w.edid.to_ascii_lowercase());
        self.mato_key = Some(key.clone());
        if let Some(d) = self.mato_cache.get(&key) {
            self.mato_data = *d;
            self.mato_found = d.is_some();
            return;
        }
        // Pending: counts as found. A key running or queued is not queued again.
        self.mato_found = true;
        if self.mato_running.as_ref() != Some(&key)
            && self.mato_queue.iter().all(|(k, _)| *k != key)
        {
            self.mato_queue.push_back((key, w.edid));
            self.next_mato_read();
        }
    }

    /// Starts the first queued read whose key is still picked, unless a read is running (one at a time).
    fn next_mato_read(&mut self) {
        if self.mato_running.is_some() {
            return;
        }
        let Some((key, edid)) = std::iter::from_fn(|| self.mato_queue.pop_front())
            .find(|(k, _)| self.mato_key.as_ref() == Some(k))
        else {
            return;
        };
        self.mato_running = Some(key.clone());
        let (same, read) = (key.clone(), self.mato_reader.clone());
        spawn(
            self.tx.clone(),
            move || {
                let result = read(&key.0)
                    .map(|b| esp::mato_data(&b, &edid))
                    .map_err(|e| format!("{}: {e}", key.0.display()));
                SpMsg::MatoRead { key, result }
            },
            move |e| SpMsg::MatoRead {
                key: same,
                result: Err(format!("internal error reading the MATO record: {e}")),
            },
        );
    }

    /// The layer the renderer should have: on, and the set has a block. The viewport sends only a change.
    fn push_layer(&mut self) {
        // shortcut: the four textures are resolved only when the layer turns on (ruling a), so a rescan while it is on
        // shows after the user turns it off and on; upgrade: push None then Some after the scene push a requery
        // makes (Note GI17 does that for an XPMF profile's texture changes).
        if !self.mato_layer {
            self.xpmf_cycle = false;
            self.xpmf_resume = false;
        }
        let want = self
            .mato_block
            .as_ref()
            .filter(|_| self.mato_layer && !self.xpmf_cycle)
            .map(|b| {
                let mut l = layer_from_block(&b.values, self.mato_data.as_ref());
                if let Some(d) = &self.xpmf_doc {
                    apply_profile(&mut l, d);
                }
                l
            });
        self.v3.set_projected_layer(want);
        self.xpmf_resume &= self.xpmf_cycle;
    }

    /// The picked MATO record's `noiseUVScale` when it is usable (finite and above 0, as the layer takes it), for the
    /// XPMF card's Override (M8).
    pub fn mato_noise_uv_scale(&self) -> Option<f32> {
        let x = self.mato_data.as_ref()?.noise_uv_scale;
        (x.is_finite() && x > 0.0).then_some(x)
    }

    /// The followed set has a `cs_mato` block (as of the last sync): the toggle shows only then.
    pub fn mato_available(&self) -> bool {
        self.mato_block.is_some()
    }

    /// The grey lines under the toggle (design D3, D4, D6); none while the layer is off or the set has no block.
    pub fn mato_lines(&self) -> Vec<String> {
        if !self.mato_layer || self.mato_block.is_none() {
            return vec![];
        }
        let mut out = vec![];
        if !self.mato_found {
            out.push(MATO_NO_RECORD.to_string());
        }
        if self.rows.iter().any(|r| !r.material.is_pbr()) {
            out.push(MATO_PBR_ONLY.to_string());
        }
        out.extend(
            self.v3
                .projected_missing
                .iter()
                .map(|p| mato_missing_text(self.xpmf_shown(p))),
        );
        out
    }
}

impl SetPreview {
    #[cfg(feature = "test-hooks")]
    pub fn new(store_path: Option<PathBuf>, cap: u32) -> SetPreview {
        assert_eq!(cap, DEFAULT_CAP);
        Self::from_settings(store_path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::viewport3d::{V3Cmd, V3Reply};
    use nif::material::SLSF2_TRUE_PBR;
    use render3d::ParsedShape;

    const N: &str = "textures/pbr/x/rock_n.dds";
    /// SLSF1 bit 12, Model_Space_Normals.
    const MSN: u32 = 1 << 12;

    /// A shape of type `shader_type` with `N` as its normal.
    fn shape(shader_type: u32, slsf1: u32, slsf2: u32) -> MaterialState {
        let mut m = MaterialState::builtin_default();
        m.shader_type = shader_type;
        m.slsf1 |= slsf1;
        m.slsf2 |= slsf2;
        m.set_slot_raw(1, &N.replace('/', "\\"));
        m
    }

    fn encoded(id: u64) -> Arc<Encoded> {
        Arc::new(Encoded {
            id,
            dds: Arc::new(vec![id as u8]),
            ms: 1.0,
            rdo_skipped: false,
            rebuilt: Some((id + 1, Arc::new(vec![id as u8 + 1]))),
        })
    }

    #[test]
    fn source_headers_match_the_engine_except_for_rgba_byte_order() {
        use engine::dds::{header_bytes, ResolvedHeader};
        let levels = [Rgba32F::new(6, 4, [0.25; 4]), Rgba32F::new(3, 2, [0.5; 4])];
        for (format, srgb, dxgi) in [
            (Format::Rgba8, false, 28u32),
            (Format::Rgba8, true, 29),
            (Format::Rgba16f, false, 10),
        ] {
            let desc = DdsDesc {
                width: 6,
                height: 4,
                format,
                srgb,
                header: ResolvedHeader::Dx10,
            };
            for n in 1..=2 {
                let bytes = uncompressed_dds(&levels[..n], format.is_hdr(), srgb).unwrap();
                let mut expected = header_bytes(&desc, n as u32).unwrap();
                expected[128..132].copy_from_slice(&dxgi.to_le_bytes());
                assert_eq!(&bytes[..148], expected);
            }
        }
    }

    fn four_due(now: Instant, other: bool) -> Encoder {
        let mut enc = Encoder {
            ab: other,
            ..Default::default()
        };
        for kind in SlotKind::ALL.into_iter().take(4) {
            enc.members.insert(
                kind,
                Member {
                    slot: MemberSlot {
                        kind,
                        item: N.into(),
                        job_key: N.into(),
                        status: "Ready".into(),
                        sig: "s".into(),
                        paths: vec![N.into()],
                    },
                    state: if other {
                        EncState::Fresh(encoded(10))
                    } else {
                        EncState::NotEncoded
                    },
                    source: Source::Blocked("no"),
                    due: (!other).then_some(now),
                    active: None,
                    mode: PreviewMode::Encoded,
                    alt: None,
                    background: None,
                    alt_err: false,
                },
            );
        }
        enc
    }

    #[test]
    fn four_due_encodes_all_finish_in_either_mode() {
        let session = Arc::new(Session::new().unwrap());
        for other in [false, true] {
            let now = Instant::now();
            let mut enc = four_due(now, other);
            assert_eq!(enc.members.len(), 4);
            while enc.busy() {
                assert!(now.elapsed() < Duration::from_secs(60));
                enc.pump(Some(&session), now, false);
                enc.poll();
                std::thread::yield_now();
            }
            assert!(enc.members.values().all(|m| if other {
                m.alt_err
            } else {
                matches!(m.state, EncState::Failed(_))
            }));
        }
    }

    #[test]
    fn four_due_members_wait_for_cancelled_workers_to_exit() {
        let now = Instant::now();
        let mut enc = four_due(now, false);
        let session = Arc::new(Session::new().unwrap());
        let (_first, second) = (enc.running.clone(), enc.running.clone());
        enc.pump(Some(&session), now, false);
        assert!(enc.members.values().all(|m| m.active.is_none()
            && m.due == Some(now)
            && matches!(m.state, EncState::Encoding(_))));
        drop(second);
        enc.pump(Some(&session), now, false);
        assert_eq!(
            enc.members.values().filter(|m| m.active.is_some()).count(),
            1
        );
        enc.stop(now);
        assert!(enc
            .members
            .values()
            .all(|m| m.due == Some(now) && matches!(m.state, EncState::Stale(_))));
    }

    #[test]
    fn four_due_background_copies_start_two_and_keep_the_others_pending() {
        let now = Instant::now();
        let mut enc = four_due(now, true);
        enc.pump(Some(&Arc::new(Session::new().unwrap())), now, false);
        assert_eq!(
            enc.members
                .values()
                .filter(|m| m.background.is_some())
                .count(),
            2
        );
        assert!(enc.busy());
    }

    fn loaded(id: i64, materials: Vec<MaterialState>) -> Arc<LoadedNif> {
        let shapes = materials
            .into_iter()
            .enumerate()
            .map(|(i, material)| ParsedShape {
                id: ShapeId(i as u32 + 1),
                name: "Rock".into(),
                mesh: Default::default(),
                world: [[0.0; 4]; 3],
                material,
            })
            .collect();
        Arc::new(LoadedNif {
            load_copy_id: id,
            nif_path: r"meshes\x\rock.nif".into(),
            parsed: ParsedNif {
                shapes,
                ..Default::default()
            },
            vfs: HashMap::new(),
        })
    }

    /// A pushed preview of a mesh with `materials` (an entry that matches none of them, so each stays as given). Its one
    /// member serves `N`: Encoded bytes 10 with the rebuilt copy 11, Source bytes 20 with 21.
    fn on_mesh(rebuilds_z: bool, materials: Vec<MaterialState>) -> SetPreview {
        let entry = EntryInput {
            derived_match: r"y\other".into(),
            ..Default::default()
        };
        let slot = MemberSlot {
            kind: SlotKind::Normal,
            item: "x/rock_n.png".into(),
            job_key: "textures/pbr/x/rock_n.dds".into(),
            status: "Ready".into(),
            sig: "s".into(),
            paths: vec![N.into()],
        };
        let mut s = SetPreview::from_settings(None);
        s.entry = Some(entry_node(&entry).to_value());
        s.fp = Some(SetFingerprint {
            set_key: "k".into(),
            scans: 0,
            label: "x/rock".into(),
            landscape: false,
            grass: false,
            rebuilds_z,
            entry: Some(entry),
            prefix: None,
            rowless: vec![],
            members: vec![slot.clone()],
        });
        let candidate = |id, nif_path: &str| Candidate {
            load_copy_id: id,
            copy_id: id,
            nif_path: nif_path.into(),
            origin: "m".into(),
            le_mesh: false,
            derived: false,
            shapes: vec![],
        };
        s.candidates = Candidates::Ready(vec![
            candidate(1, r"meshes\x\rock.nif"),
            candidate(2, r"meshes\x\boulder.nif"),
        ]);
        s.enc.members.insert(
            SlotKind::Normal,
            Member {
                slot,
                state: EncState::Fresh(encoded(10)),
                source: Source::Blocked("not encoded in this test"),
                due: None,
                active: None,
                mode: PreviewMode::Encoded,
                alt: Some(encoded(20)),
                background: None,
                alt_err: false,
            },
        );
        s.nif = Some(loaded(1, materials));
        s.push_scene();
        s
    }

    /// The id of the bytes the pushed scene serves as `N`.
    fn served(s: &SetPreview) -> u64 {
        let textures = match s.v3.content() {
            Some(Content::Parsed { textures, .. } | Content::Builtin { textures, .. }) => textures,
            c => panic!("{c:?}"),
        };
        match textures.get(N) {
            Some(FileSource::Memory { id, .. }) => *id,
            t => panic!("{t:?}"),
        }
    }

    /// `served` in both modes; the scene is pushed again for each.
    fn served_in_both(s: &mut SetPreview) -> [u64; 2] {
        let a = served(s);
        s.set_mode(PreviewMode::Source);
        s.push_scene();
        let b = served(s);
        s.set_mode(PreviewMode::Encoded);
        s.push_scene();
        [a, b]
    }

    #[test]
    fn csskin_set_skips_a_cancelled_scan() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("scan.db");
        let _store = Store::open(&db).unwrap();
        let mut m = AppModel::new(Default::default(), None, Arc::new(Session::new().unwrap()));
        let mut s = on_mesh(false, vec![shape(5, 0, 0)]);
        s.store_path = Some(db);
        m.scan_started();
        s.poll(&m);
        m.scan_finished(false, false);
        s.poll(&m);
        s.push_scene();
        assert!(!s.v3.busy(), "no profile read from a cancelled scan");
    }

    /// Note ON: the set preview's map gets the skin's `.csskin.json` and the textures it names.
    #[test]
    fn the_game_files_of_a_skin_shape_include_its_material_file() {
        use modscan::store::{OriginSpec, KIND_MOD};
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("scan.db");
        let json = "textures/pbr/x/rock_n.csskin.json";
        let wet = "textures/w.dds";
        let file = d.path().join(json);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(
            &file,
            br#"{"format":"CommunityShaders.SkinMaterial","version":1,"textures":{"wet":"textures/w.dds"}}"#,
        )
        .unwrap();
        let mut store = Store::open(&db).unwrap();
        let origin = store
            .upsert_origin(&OriginSpec {
                kind: KIND_MOD,
                name: "Rocks".into(),
                root: d.path().to_string_lossy().into_owned(),
                parent: None,
                priority: 0,
                derived_by: None,
                derived_state: None,
            })
            .unwrap();
        let ids = store.path_ids(&[json, wet]).unwrap();
        store
            .set_textures(&ids.into_iter().map(|id| (id, (origin, 1))).collect())
            .unwrap();

        let mut s = on_mesh(false, vec![shape(5, 0, 0)]);
        s.store_path = Some(db);
        s.store_tried.set(false);
        s.vfs_cache.borrow_mut().clear();
        s.push_scene();
        assert!(
            !s.vfs_cache.borrow().contains_key(json),
            "profile queried on the window thread"
        );
        let Some(Content::Parsed { textures, .. }) = s.v3.content() else {
            panic!()
        };
        assert!(!textures.contains_key(json) && !textures.contains_key(wet));
        let cmds = s.v3.attach_test_thread();
        let rendered = |s: &mut SetPreview| {
            let deadline = Instant::now() + Duration::from_secs(30);
            while s.v3.busy() {
                assert!(Instant::now() < deadline);
                s.v3.poll();
                std::thread::yield_now();
            }
            s.v3.request_frame(64, 64);
            cmds.try_iter()
                .find_map(|cmd| match cmd {
                    V3Cmd::LoadParsed { textures, .. } => Some(textures),
                    _ => None,
                })
                .unwrap()
        };
        let mut m = AppModel::new(Default::default(), None, Arc::new(Session::new().unwrap()));
        let map = rendered(&mut s);
        assert_eq!(
            read_file(&map[json]).unwrap(),
            std::fs::read(&file).unwrap()
        );
        assert!(map.contains_key(wet), "{:?}", map.keys());
        assert!(map.contains_key(N), "the set's own normal stays");
        s.push_scene();
        assert!(!s.v3.busy(), "a rebuild started a second read");
        assert_eq!(rendered(&mut s)[json], map[json]);

        std::fs::write(
            &file,
            br#"{"format":"CommunityShaders.SkinMaterial","version":1,"parameters":{"Fuzz":0.4}}"#,
        )
        .unwrap();
        s.push_scene();
        m.scan_started();
        s.poll(&m);
        m.scan_finished(false, true);
        s.poll(&m);
        let kept = rendered(&mut s);
        assert_ne!(kept[json], map[json], "the pause kept the old profile");
        assert_eq!(
            read_file(&kept[json]).unwrap(),
            std::fs::read(&file).unwrap()
        );
        assert!(!kept.contains_key(wet));
        std::fs::write(&file, b"{}").unwrap();
        m.scan_finished(true, false);
        s.poll(&m);
        s.push_scene();
        let next = rendered(&mut s);
        assert_eq!(
            read_file(&next[json]).unwrap(),
            std::fs::read(file).unwrap()
        );
        assert!(!next.contains_key(wet));
    }

    /// Note OT: the set preview's map gets the installed Community Shaders' skin detail map.
    #[test]
    fn the_game_files_include_the_installed_skin_detail_map() {
        let s = SetPreview::from_settings(None);
        let detail = nif::path::CS_SKIN_DETAIL;
        let src = FileSource::Loose("detail.dds".into());
        s.vfs_cache
            .borrow_mut()
            .insert(detail.to_string(), Some(src.clone()));
        let mut map = HashMap::new();
        s.add_vfs(&mut map, &[&shape(5, 0, 0)]);
        assert!(map.get(detail) == Some(&FileSource::Optional(Box::new(src))));
    }

    const STORED: [u64; 2] = [10, 20];

    #[test]
    fn the_stored_normal_stays_where_the_shader_reads_blue() {
        let pbr = || shape(0, 0, SLSF2_TRUE_PBR);
        let msn = || shape(0, MSN, SLSF2_TRUE_PBR);
        let hidden = || MaterialState {
            hidden: true,
            ..msn()
        };
        let other = || {
            let mut m = msn();
            m.set_slot_raw(1, r"textures\x\other_n.dds");
            m
        };
        let table = [
            ("a PBR shape", true, vec![pbr()]),
            ("a model-space shape", true, vec![msn()]),
            ("a regular set that borrows the normal", false, vec![pbr()]),
            ("no TruePBR flag", true, vec![shape(0, 0, 0)]),
            ("a PBR and a model-space shape", true, vec![pbr(), msn()]),
            ("a model-space and a PBR shape", true, vec![msn(), pbr()]),
            (
                "the model-space shape is not drawn",
                true,
                vec![pbr(), hidden()],
            ),
            (
                "the model-space shape reads another normal",
                true,
                vec![pbr(), other()],
            ),
        ];
        let wrong: Vec<_> = table
            .into_iter()
            .filter_map(|(what, pick, materials)| {
                let got = served_in_both(&mut on_mesh(pick, materials));
                (got != STORED).then_some((what, got))
            })
            .collect();
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    #[test]
    fn a_face_shape_gets_stored_normals_with_or_without_skin_shading() {
        for shader_type in [4, 5, 6] {
            let mut s = on_mesh(true, vec![shape(shader_type, 0, 0)]);
            assert_eq!(
                served_in_both(&mut s),
                STORED,
                "type {shader_type}, features on"
            );
            s.v3.features_on = false;
            s.push_scene();
            assert_eq!(served_in_both(&mut s), STORED, "type {shader_type}, off");
        }
    }

    /// One poll of the shown panel with no folder open: only what the preview itself follows can change.
    fn poll(s: &mut SetPreview) {
        let session = Arc::new(Session::new().unwrap());
        let m = AppModel::new(crate::settings::GuiSettings::default(), None, session);
        s.shown = true;
        s.poll_at(&m, Instant::now());
    }

    /// The pushed scene is loaded by a stand-in render thread, so edits and swaps are sent to it and not pushed. Its
    /// commands after the load.
    fn load(s: &mut SetPreview) -> Receiver<V3Cmd> {
        let cmds = s.v3.attach_test_thread();
        s.v3.request_frame(64, 64);
        let id = cmds
            .try_iter()
            .find_map(|c| match c {
                V3Cmd::LoadParsed { id, .. } => Some(id),
                _ => None,
            })
            .expect("a LoadParsed");
        s.v3.handle(V3Reply::Loaded {
            id,
            report: Default::default(),
            bounds: None,
        });
        cmds
    }

    #[test]
    fn a_new_mesh_pick_or_toggle_keeps_the_stored_normal() {
        let pbr = || vec![shape(0, 0, SLSF2_TRUE_PBR)];
        for (i, mode) in [PreviewMode::Encoded, PreviewMode::Source]
            .into_iter()
            .enumerate()
        {
            let start = |materials| {
                let mut s = on_mesh(true, materials);
                s.set_mode(mode);
                s.push_scene();
                assert_eq!(served(&s), STORED[i], "{mode:?}");
                let cmds = load(&mut s);
                (s, cmds)
            };
            let (mut s, _cmds) = start(pbr());
            s.nif = Some(loaded(2, vec![shape(0, MSN, SLSF2_TRUE_PBR)]));
            s.choose(MeshChoice::Nif(2));
            poll(&mut s);
            assert_eq!(s.on_screen, Some(Shown::Nif(2)), "premise");
            assert_eq!(served(&s), STORED[i], "another mesh, {mode:?}");
            // A material change that names the same paths, so no new slot pushes the scene.
            let (mut s, _cmds) = start(pbr());
            s.nif = Some(loaded(1, vec![shape(0, MSN, SLSF2_TRUE_PBR)]));
            s.apply_materials();
            poll(&mut s);
            assert_eq!(served(&s), STORED[i], "a material change, {mode:?}");
            // The Community Shaders features toggle, on a face shape.
            let (mut s, _cmds) = start(vec![shape(4, 0, 0)]);
            s.v3.set_features(false);
            poll(&mut s);
            assert_eq!(served(&s), STORED[i], "features off, {mode:?}");
            s.v3.set_features(true);
            poll(&mut s);
            assert_eq!(served(&s), STORED[i], "features on, {mode:?}");
            // On a PBR shape the toggle changes no copy, so it pushes nothing.
            let (mut s, _cmds) = start(pbr());
            let pushed = s.next;
            s.v3.set_features(false);
            poll(&mut s);
            assert_eq!(s.next, pushed, "no push, {mode:?}");
        }
    }

    /// Note IP1: the game does not rebuild a projected normal, so a profile naming the set's own normal gets the
    /// same stored copy as the PBR shape.
    #[test]
    fn a_projected_normal_keeps_the_stored_copy() {
        let (_, canonical) = render3d::textures::PROJECTED
            .into_iter()
            .find(|(register, _)| *register == 8)
            .unwrap();
        let mut s = on_mesh(true, vec![shape(0, 0, SLSF2_TRUE_PBR)]);
        s.xpmf_tex = vec![XpmfTex {
            canonical,
            shown: N.into(),
            path: N.into(),
            own: Some((N.into(), Some(10))),
        }];
        s.push_scene();
        let Some(Content::Parsed { textures, .. }) = s.v3.content() else {
            panic!("{:?}", s.v3.content())
        };
        assert!(matches!(
            textures.get(canonical),
            Some(FileSource::Memory { id: 10, .. })
        ));
        assert_eq!(served(&s), 10);
    }

    /// A typed `slot4` that names the normal's own output: the Height member serves `N` too, has only stored copies
    /// (30 and 40) and comes after the normal.
    fn add_height(s: &mut SetPreview) {
        let stored = |id| {
            let mut e = Arc::into_inner(encoded(id)).unwrap();
            e.rebuilt = None;
            Arc::new(e)
        };
        let normal = &s.enc.members[&SlotKind::Normal];
        let height = Member {
            slot: MemberSlot {
                kind: SlotKind::Height,
                ..normal.slot.clone()
            },
            state: EncState::Fresh(stored(30)),
            source: normal.source.clone(),
            due: None,
            active: None,
            mode: normal.mode,
            alt: Some(stored(40)),
            background: None,
            alt_err: false,
        };
        s.enc.members.insert(SlotKind::Height, height);
        s.push_scene();
    }

    #[derive(Debug, PartialEq)]
    enum Sent {
        Bytes(Vec<u8>, Variant),
        Show(Variant),
    }

    /// What was sent for `N` since the last call, in order: the renderer refuses to show a copy that has not arrived.
    fn sent(cmds: &Receiver<V3Cmd>) -> Vec<Sent> {
        cmds.try_iter()
            .filter_map(|c| match c {
                V3Cmd::SwapTexture {
                    path,
                    bytes,
                    variant,
                } if path == N => Some(Sent::Bytes(bytes.to_vec(), variant)),
                V3Cmd::SetTextureVariant { path, variant } if path == N => {
                    Some(Sent::Show(variant))
                }
                _ => None,
            })
            .collect()
    }

    /// The renderer must receive the other mode's stored bytes before the flip, and keep them while stale.
    #[test]
    fn a_flip_on_a_loaded_scene_swaps_in_the_stored_normal() {
        let mut s = on_mesh(true, vec![shape(0, 0, SLSF2_TRUE_PBR)]);
        assert_eq!(served(&s), STORED[0]);
        let cmds = load(&mut s);
        assert!(s.sync_textures());
        assert_eq!(sent(&cmds), [], "the scene holds these");
        s.set_mode(PreviewMode::Source);
        assert_eq!(
            sent(&cmds),
            [
                Sent::Bytes(vec![20], Variant::Source),
                Sent::Show(Variant::Source)
            ]
        );
        let normal = s.enc.members.get_mut(&SlotKind::Normal).unwrap();
        normal.state = EncState::Stale(normal.state.shown().cloned());
        assert!(s.sync_textures());
        assert_eq!(sent(&cmds), [], "nothing new to show");
    }

    /// The later slot wins a shared path on both tangent-space and model-space shapes.
    #[test]
    fn a_shared_path_served_as_stored_goes_to_the_later_slot() {
        for flags in [0, MSN] {
            let mut s = on_mesh(true, vec![shape(0, flags, SLSF2_TRUE_PBR)]);
            add_height(&mut s);
            assert_eq!(served(&s), 30);
            let cmds = load(&mut s);
            assert!(s.sync_textures());
            s.set_mode(PreviewMode::Source);
            assert_eq!(
                sent(&cmds),
                [
                    Sent::Bytes(vec![40], Variant::Source),
                    Sent::Show(Variant::Source)
                ]
            );
        }
    }
}
