//! Item 22 (DECISIONS AG118-AG120): the size of the DDS a job writes, from the engine's own size rules
//! (`resize::target_dims`, `mips::level_count`, `DdsPixelFormat::level_size`, `resolve_header`). A compressed
//! size is also its video memory, so the totals are labelled "≈ VRAM".
use super::shared_alpha::{input_matches, InputMatch};
use crate::model::items::{virtual_key, ItemKind};
use crate::model::{AppModel, RowOwn};
use crate::project::ProjectDoc;
use engine::config::{Format, Profile, ResizeMode, ResizeRelativeTo};
use engine::dds::{resolve_header, ResolvedHeader};
use engine::policy::ResolvedJob;
use std::collections::HashMap;

/// Magic, the 124-byte header, and the 20-byte DX10 block when the header has one.
const HEADER_LEGACY: u64 = 128;
const HEADER_DX10: u64 = 148;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SizeEst {
    pub format: Format,
    pub width: u32,
    pub height: u32,
    pub mips: u32,
    /// All mip levels, no header.
    pub chain_bytes: u64,
    pub header_bytes: u64,
}

impl SizeEst {
    /// The file size.
    pub fn file_bytes(&self) -> u64 {
        self.chain_bytes + self.header_bytes
    }
}

/// The DDS of a `src`-sized image under `p`.
pub fn estimate(src: (u32, u32), p: &Profile) -> SizeEst {
    estimate_job(src, p, None)
}

/// [`estimate`] for a job: a cube job is six faces of `cube::layout::face_size` (`src` is the source image, or one
/// face's file for a six-file set), each with its own chain.
pub fn estimate_job(src: (u32, u32), p: &Profile, cube: Option<&engine::cube::CubeJob>) -> SizeEst {
    let (w, h) = match cube {
        Some(c) => {
            let f = engine::cube::layout::face_size(p, c.layout, src);
            (f, f)
        }
        None => engine::resize::target_dims(src, p),
    };
    let (w, h) = (w.max(1), h.max(1));
    let mips = engine::mips::level_count(w, h, &p.mips.levels);
    let pf = p.format.pixel_format(p.srgb_tag());
    let faces = if cube.is_some() { 6 } else { 1 };
    let chain_bytes = faces
        * (0..mips)
            .map(|i| pf.level_size((w >> i).max(1), (h >> i).max(1)) as u64)
            .sum::<u64>();
    let header_bytes = match resolve_header(p.format, p.srgb_tag(), p.header) {
        ResolvedHeader::Dx10 => HEADER_DX10,
        _ => HEADER_LEGACY,
    };
    SizeEst {
        format: p.format,
        width: w,
        height: h,
        mips,
        chain_bytes,
        header_bytes,
    }
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static HEADER_READS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static PENDING_ASKS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// `dims_pending_for` calls on this thread (tests: none for a size that is known).
#[cfg(feature = "test-hooks")]
pub fn pending_asks_on_this_thread() -> u32 {
    PENDING_ASKS.with(|c| c.get())
}

/// Header reads `source_dims` made on this thread (tests: the UI thread must make none).
#[cfg(feature = "test-hooks")]
pub fn header_reads_on_this_thread() -> u32 {
    HEADER_READS.with(|c| c.get())
}

/// "5.3 MiB", "148 B".
pub fn human(bytes: u64) -> String {
    const U: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", U[i])
    }
}

/// The source size of an image, from its header only, by the engine's reader (DDS, PSD, KRA/ORA and every
/// `image` format). `None` for an unreadable file or one over MAX_DIM: that texture then shows no estimate.
pub fn source_dims(path: &std::path::Path) -> Option<(u32, u32)> {
    #[cfg(feature = "test-hooks")]
    HEADER_READS.with(|c| c.set(c.get() + 1));
    engine::load::image_size(path).ok()
}

/// A source file and the (size, mtime) stamp the plan read it at.
pub type DimKey = (std::path::PathBuf, Option<(u64, u64)>);

/// Reads one source size from its header (`source_dims`).
pub type DimsReader = fn(&std::path::Path) -> Option<(u32, u32)>;

/// The folder total's key: plan, sets-document and scope revision (`item_in_run` reads all three).
type FolderKey = (u64, u64, u64);

/// Per-item sizes by plan revision (`AppModel::items_rev`): the source dimensions are read once per file and
/// kept; the sizes are rebuilt when the revision moves.
#[derive(Default)]
pub struct SizeCache {
    rev: Option<u64>,
    /// By file and the stamp the plan read it at: a changed file is read again.
    dims: HashMap<DimKey, Option<(u32, u32)>>,
    folder: Option<(FolderKey, (u64, usize))>,
    sizes: HashMap<String, Option<SizeEst>>,
    /// The items of `sizes` without a size because their file was not read yet, and that file.
    unread: HashMap<String, DimKey>,
    /// Files sent to the header worker so far (tests).
    pub reads: u32,
    /// Files whose size the worker still has to read, and the ones it has been asked for (answered or in flight).
    pending: Vec<DimKey>,
    asked: std::collections::HashSet<DimKey>,
    running: bool,
    /// The files of the job in flight, and the ones whose job already panicked once (AG127).
    inflight: Vec<DimKey>,
    retried: std::collections::HashSet<DimKey>,
    /// What reads a header; `None` is [`source_dims`] (tests put in one that panics).
    pub reader: Option<DimsReader>,
    /// Rebuilds so far (tests).
    pub builds: u32,
    /// `size_total` calls so far (tests: the header sums the selection once per change, not once per frame).
    pub totals: u32,
    /// Bumped when dims land or the folder is forgotten: a cached total keyed on it follows the sizes.
    landed: u64,
}

impl SizeCache {
    /// The estimate of item `key` for plan revision `rev`.
    pub fn item(&mut self, m: &AppModel, key: &str) -> Option<SizeEst> {
        self.sync(m.items_rev());
        if let Some(e) = self.sizes.get(key) {
            return *e;
        }
        let e = self.build(m, key);
        self.sizes.insert(key.to_string(), e);
        e
    }

    /// Forget every size of the folder that was open. A job in flight still lands (its files are only kept).
    pub fn clear_folder(&mut self) {
        self.dims.clear();
        self.asked.clear();
        self.retried.clear();
        self.pending.clear();
        self.sizes.clear();
        self.folder = None;
        self.rev = None;
        self.landed += 1;
    }

    /// Size results kept (tests).
    pub fn dims_len(&self) -> usize {
        self.dims.len()
    }

    fn sync(&mut self, rev: u64) {
        if self.rev != Some(rev) {
            self.rev = Some(rev);
            self.sizes.clear();
            self.unread.clear();
            self.folder = None;
            self.builds += 1;
        }
    }

    fn build(&mut self, m: &AppModel, key: &str) -> Option<SizeEst> {
        let item = m.item(key)?;
        let job = item.job.as_ref()?;
        if job.assembled() {
            return Some(estimate_job(job.offer.canvas?, &job.profile, None));
        }
        let src = &job.input;
        let stamp = job.source.map(|s| (s.size, s.mtime_ns));
        let k = (src.clone(), stamp);
        if !self.dims.contains_key(&k) {
            // The planner already decoded this file: its analysis has the size, no file is read.
            let known = job
                .source
                .and_then(|st| m.session.as_ref().and_then(|s| s.cache().dims(src, st)));
            match known {
                Some(d) => {
                    self.dims.insert(k.clone(), Some(d));
                }
                None => {
                    self.unread.insert(key.to_string(), k.clone());
                    if self.asked.insert(k.clone()) {
                        self.pending.push(k);
                    }
                    return None;
                }
            }
        }
        Some(estimate_job(
            self.dims[&k]?,
            &job.profile,
            job.cube.as_ref(),
        ))
    }

    /// The size of the image `job` encodes, as far as it is known now; it asks for no read.
    fn source_of(&self, job: &ResolvedJob) -> Option<(u32, u32)> {
        if job.assembled() {
            return job.offer.canvas;
        }
        let k = (job.input.clone(), job.source.map(|s| (s.size, s.mtime_ns)));
        self.dims.get(&k).copied().flatten()
    }

    /// Sum over `keys` (items without an estimate count as 0) and how many had none.
    pub fn total<'a>(
        &mut self,
        m: &AppModel,
        keys: impl IntoIterator<Item = &'a str>,
    ) -> (u64, usize) {
        let (mut sum, mut missing) = (0, 0);
        for k in keys {
            match self.item(m, k) {
                Some(e) => sum += e.file_bytes(),
                None => missing += 1,
            }
        }
        (sum, missing)
    }
}

/// The fields a slot row's size pick writes and its reset clears (Note PA4).
pub(super) const SIZE_FIELDS: [&str; 2] = ["resize", "resize_relative_to"];

/// Why a size pick is off where a shared table would still decide the size after it.
const SIZE_SHARED: &str = "A [files] table in sdc.toml that also matches another texture decides this size. Change it there.";
/// Why a size pick is off where every name of the texture is another's too.
const SIZE_NO_NAME: &str = "sdc.toml has no name for this texture alone, so a size set here would change another texture too.";

/// Whether the `[files]` table spelled exactly `table` sets a size.
pub(super) fn sizes(doc: &ProjectDoc, table: &str) -> bool {
    SIZE_FIELDS
        .iter()
        .any(|f| doc.file_value(table, f).is_some())
}

/// Whether `table`, applied after a size pick's, would change what the pick gives.
fn beats_pick(doc: &ProjectDoc, table: &str) -> bool {
    doc.file_value(table, "resize").is_some()
        || doc
            .file_value(table, "resize_relative_to")
            .is_some_and(|v| v != serde_json::json!(ResizeRelativeTo::Own))
}

/// `AppModel::input_matches`, read on first use.
type Inputs = std::cell::OnceCell<HashMap<String, InputMatch>>;

/// `AppModel::row_owns` by item, at one items and `sdc.toml` revision.
#[derive(Default)]
pub(super) struct OwnCache {
    pub rev: (u64, u64),
    pub rows: HashMap<String, RowOwn>,
    pub inputs: Inputs,
}

/// The `[files]` tables a texture's size is read from and written to (Note PA4).
pub(super) struct SizeTables {
    /// Those that match this texture alone.
    pub own: Vec<String>,
    /// The one a pick writes, in its exact spelling, or why there is none.
    pub write: Result<String, &'static str>,
}

impl AppModel {
    /// The one answer a size pick, its reset and `row_owns` share. The engine applies every table that matches a texture
    /// in key order, so the last one decides; a packed output also matches by its virtual file name. A pick writes the
    /// last table that is the texture's own, else a new one.
    pub(super) fn size_tables(&self, item: &str, inputs: &Inputs) -> SizeTables {
        let mut out = SizeTables {
            own: vec![],
            write: Err(SIZE_NO_NAME),
        };
        let (Some(doc), Some(i)) = (&self.project, self.item(item)) else {
            return out;
        };
        let full = match &i.job {
            Some(j) if i.kind == ItemKind::Packed => virtual_key(&i.key, j),
            _ => i.key.clone(),
        };
        let forms = engine::overrides::KeyForms::of(&full);
        // shortcut: copies every key, once per row and revision; use the key index of `project.rs` once
        // feat/3.6-docs-model is merged.
        let mut all = doc.file_keys();
        all.retain(|k| forms.matches(k));
        all.sort();
        let alone = |k: &String| {
            let inputs = inputs.get_or_init(|| input_matches(self, &self.cube_face_keys()));
            matches!(
                inputs.get(&k.to_lowercase()),
                Some(InputMatch::Full(_) | InputMatch::Stem)
            )
        };
        out.own = all.iter().filter(|k| alone(k)).cloned().collect();
        let new = || [i.key.clone(), full.clone()].into_iter().find(&alone);
        out.write = out
            .own
            .last()
            .cloned()
            .or_else(new)
            .ok_or(SIZE_NO_NAME)
            .and_then(|w| {
                let lost = all.iter().any(|k| *k > w && beats_pick(doc, k));
                if lost {
                    Err(SIZE_SHARED)
                } else {
                    Ok(w)
                }
            });
        out
    }

    /// Note PA4: the size item `key` would be written at with `resize = mode` measured from its own size, and the rest of
    /// its settings as planned; `None` while its source size is unread or not known. It reads no file and clones the profile: for an open list,
    /// not for a row.
    pub fn resized_to(&self, key: &str, mode: ResizeMode) -> Option<(u32, u32)> {
        let job = self.item(key)?.job.as_ref()?;
        let dims = self.sizes.source_of(job)?;
        let mut p = job.profile.clone();
        p.resize_reference = None;
        p.resize = mode;
        let e = estimate_job(dims, &p, job.cube.as_ref());
        Some((e.width, e.height))
    }

    /// Why the engine refuses `resize = mode` on item `key` (`policy::resize_refusal`). With the source size unread it
    /// is judged as one far over the size floor.
    pub fn resize_refused(&self, key: &str, mode: ResizeMode) -> Option<&'static str> {
        let job = self.item(key)?.job.as_ref()?;
        let src = self.sizes.source_of(job).unwrap_or((u32::MAX, u32::MAX));
        engine::policy::resize_refusal(&job.profile, src, mode)
    }

    /// The estimate of item `key`, cached by plan revision.
    pub fn size_of(&mut self, key: &str) -> Option<SizeEst> {
        let mut c = std::mem::take(&mut self.sizes);
        let e = c.item(self, key);
        self.sizes = c;
        self.kick_dims();
        e
    }

    /// Total file bytes over `keys` and how many had no estimate (a source the header reader cannot size).
    pub fn size_total(&mut self, keys: &[String]) -> (u64, usize) {
        self.sizes.totals += 1;
        let mut c = std::mem::take(&mut self.sizes);
        let t = c.total(self, keys.iter().map(String::as_str));
        self.sizes = c;
        self.kick_dims();
        t
    }

    /// The folder's total: every texture that is written, or will be once decided (a job that is Ready or
    /// NeedsDecision) and is in the run. Cached by plan, sets-document and scope revision (`item_in_run` reads all three).
    pub fn folder_size(&mut self) -> (u64, usize) {
        let rev = (self.items_rev(), self.doc_rev(), self.scope_rev);
        if let Some((r, t)) = self.sizes.folder {
            if r == rev {
                return t;
            }
        }
        let keys: Vec<String> = self
            .items
            .iter()
            .filter(|i| {
                i.job.is_some()
                    && self.item_in_run(i)
                    && matches!(
                        i.status,
                        crate::model::items::ItemStatus::Ready
                            | crate::model::items::ItemStatus::NeedsDecision
                    )
            })
            .map(|i| i.key.clone())
            .collect();
        let t = self.size_total(&keys);
        self.sizes.folder = Some((rev, t));
        t
    }
}

fn with_missing(bytes: u64, missing: usize) -> String {
    match missing {
        0 => human(bytes),
        n => format!("{} (+{n} unsized)", human(bytes)),
    }
}

impl AppModel {
    /// "≈ VRAM: selection 4.0 MiB · folder 120.0 MiB" (the selection part only when `selection` has items): the
    /// header's and the bulk panel's line (DECISIONS AG119).
    pub fn vram_text(&mut self, selection: &[String]) -> String {
        let (f, fm) = self.folder_size();
        let folder = format!("folder {}", with_missing(f, fm));
        if selection.is_empty() {
            return format!("≈ VRAM: {folder}");
        }
        let (s, sm) = self.size_total(selection);
        format!("≈ VRAM: selection {} · {folder}", with_missing(s, sm))
    }
}

impl AppModel {
    /// Sends the files whose size the plan did not give to a worker, one job at a time (the heatmap pattern); the
    /// totals say "(+N unsized)" until it lands.
    fn kick_dims(&mut self) {
        let c = &mut self.sizes;
        if c.running || c.pending.is_empty() {
            return;
        }
        let todo = std::mem::take(&mut c.pending);
        c.running = true;
        c.reads += todo.len() as u32;
        c.inflight.clone_from(&todo);
        let read = c.reader.unwrap_or(source_dims);
        crate::worker::spawn_guarded(self.tx.clone(), "dims", move |tx| {
            let dims = todo
                .into_iter()
                .map(|k| {
                    let d = read(&k.0);
                    (k, d)
                })
                .collect();
            let _ = tx.send(crate::worker::WorkerMsg::Dims(dims));
        });
    }

    pub(super) fn dims_landed(&mut self, dims: Vec<(DimKey, Option<(u32, u32)>)>) {
        let c = &mut self.sizes;
        c.running = false;
        c.inflight.clear();
        c.dims.extend(dims);
        // Estimates built without them are rebuilt.
        c.rev = None;
        c.folder = None;
        c.landed += 1;
        self.kick_dims();
    }

    /// Changes whenever sizes land; part of the key of the cached VRAM text.
    pub fn sizes_rev(&self) -> u64 {
        self.sizes.landed
    }

    /// AG127: the files of a panicked job are asked again once, at the next plan; a second panic leaves them
    /// unsized for the session, with a note.
    pub(super) fn dims_panicked(&mut self) {
        let c = &mut self.sizes;
        c.running = false;
        let mut gave_up = 0;
        for k in std::mem::take(&mut c.inflight) {
            if c.retried.insert(k.clone()) {
                c.asked.remove(&k);
            } else {
                c.dims.insert(k, None);
                gave_up += 1;
            }
        }
        if gave_up > 0 {
            self.messages.log(
                crate::model::messages::Severity::Warning,
                format!(
                    "The size of {gave_up} source file(s) could not be read; they stay unsized"
                ),
            );
        }
    }

    /// A header job is in flight or waiting: the app keeps frames coming until it lands.
    pub fn dims_pending(&self) -> bool {
        self.sizes.running || !self.sizes.pending.is_empty()
    }

    /// The source of item `key` is waiting for, or in, a header job (a size that failed to read is neither).
    pub fn dims_pending_for(&self, key: &str) -> bool {
        #[cfg(feature = "test-hooks")]
        PENDING_ASKS.with(|c| c.set(c.get() + 1));
        let c = &self.sizes;
        // Every row without a size asks on every frame, so this looks up and never walks the files that wait. A file
        // that was asked for and has no answer is waiting; one whose job panicked is no longer asked for.
        c.unread
            .get(key)
            .is_some_and(|k| c.asked.contains(k) && !c.dims.contains_key(k))
    }
}
