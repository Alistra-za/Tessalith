//! Item 22 (DECISIONS AG118-AG120): the size of the DDS a job writes, from the engine's own size rules
//! (`resize::target_dims`, `mips::level_count`, `DdsPixelFormat::level_size`, `resolve_header`). A compressed
//! size is also its video memory, so the totals are labelled "≈ VRAM".
use crate::model::AppModel;
use engine::config::{Format, Profile, ResizeMode};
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
    static PENDING_SCANS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// `dims_pending_for` calls on this thread (tests: none for a size that is known).
#[cfg(feature = "test-hooks")]
pub fn pending_scans_on_this_thread() -> u32 {
    PENDING_SCANS.with(|c| c.get())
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
            self.folder = None;
            self.builds += 1;
        }
    }

    fn build(&mut self, m: &AppModel, key: &str) -> Option<SizeEst> {
        let item = m.item(key)?;
        let job = item.job.as_ref()?;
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

impl AppModel {
    /// Note NZ4: the size item `key` would be written at with `resize = mode` and the rest of its settings as planned;
    /// `None` while a source size it needs is unread. It reads no file and clones the profile: for an open list, not
    /// for a row.
    pub fn resized_to(&self, key: &str, mode: ResizeMode) -> Option<(u32, u32)> {
        let dims = |j: &ResolvedJob| {
            let k = (j.input.clone(), j.source.map(|s| (s.size, s.mtime_ns)));
            self.sizes.dims.get(&k).copied().flatten()
        };
        let job = self.item(key)?.job.as_ref()?;
        let mut p = job.profile.clone();
        // The plan resolves `resize_reference` only for a texture that has a `resize` (`resize::plan_references`).
        if mode.is_none() {
            p.resize_reference = None;
        } else if p.resize.is_none() {
            let slot = p.resize_relative_to.slot();
            if let Some(n) = slot.filter(|n| p.subtype.txst_slot() != Some(*n)) {
                let mut maps = self
                    .items
                    .iter()
                    .filter_map(|i| i.job.as_ref())
                    .filter(|j| {
                        j.set_key == job.set_key && j.profile.subtype.txst_slot() == Some(n)
                    });
                p.resize_reference = match (maps.next(), maps.next()) {
                    (Some(one), None) => Some(dims(one)?),
                    (Some(_), Some(_)) => Some((0, 0)),
                    // A kept `.dds` can stand for slot 1 (Note NS19), and only the plan knows its size.
                    (None, _) if n == 1 => return None,
                    (None, _) => Some((0, 0)),
                };
            }
        }
        p.resize = mode;
        let e = estimate_job(dims(job)?, &p, job.cube.as_ref());
        Some((e.width, e.height))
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
        PENDING_SCANS.with(|c| c.set(c.get() + 1));
        let c = &self.sizes;
        if !self.dims_pending() {
            return false;
        }
        let Some(job) = self.item(key).and_then(|i| i.job.as_ref()) else {
            return false;
        };
        let stamp = job.source.map(|s| (s.size, s.mtime_ns));
        // No key is built: this runs every frame the line shows.
        c.pending
            .iter()
            .chain(&c.inflight)
            .any(|(p, s)| *p == job.input && *s == stamp)
    }
}
