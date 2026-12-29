//! `sdc uv`: the UV islands of the meshes that use a texture, written as an 8-bit grayscale image (Note IB).
//! Island texels are 255, the recommended padding around an island 127, texels within padding of two different
//! islands 191, everything else 0.
use crate::args::UvArgs;
use engine::api::EngineError;
use engine::publish::{self, NotWritten};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// Beyond this many tiles on either axis, scan spans instead of testing each tile's squares.
const TILE_CAP: i64 = 16;
/// Island, padding and too-close values of the output image.
const ISLAND: u8 = 255;
const TOO_CLOSE: u8 = 191;
const PADDING: u8 = 127;

/// The padding a texture of this size wants, in texels: 2, or 1/256 of the longer side (512 to 2, 4096 to 16).
pub fn pad_for(w: u32, l: u32) -> u32 {
    (w.max(l) / 256).max(2)
}

// ---- the PATTERN ----

/// A texture path as a modder types it: `\` or `/`, with or without `textures\` and `.dds`, any case; `*` and `?`
/// match inside one path segment.
struct Pattern {
    segs: Vec<String>,
    recursive: bool,
}

impl Pattern {
    fn parse(s: &str, recursive: bool) -> Result<Pattern, String> {
        let mut p = s.trim().replace('\\', "/").to_ascii_lowercase();
        if let Some(x) = p.strip_suffix(".dds") {
            p = x.to_string();
        }
        let mut segs: Vec<String> = p
            .split('/')
            .filter(|x| !x.is_empty())
            .map(String::from)
            .collect();
        if segs.is_empty() {
            return Err("the texture pattern is empty".into());
        }
        if segs[0] != "textures" {
            segs.insert(0, "textures".into());
        }
        Ok(Pattern { segs, recursive })
    }

    /// For a canonical texture path that matches: how many of its leading segments are the pattern's literal folder
    /// part, which the output does not mirror. A pattern matches a file, or the textures in a folder (all below it
    /// with `--recursive`).
    fn matches(&self, tex: &str) -> Option<usize> {
        let t: Vec<&str> = tex.split('/').collect();
        let last = t.last()?.strip_suffix(".dds")?;
        let (n, m) = (t.len(), self.segs.len());
        let fits = |k: usize| (0..k).all(|i| glob(&self.segs[i], t[i]));
        if n == m && fits(m - 1) && glob(&self.segs[m - 1], last) {
            return Some(self.literal(m - 1));
        }
        if n > m && (self.recursive || n == m + 1) && fits(m) {
            return Some(self.literal(m));
        }
        None
    }

    /// The count of leading segments (of the first `k`) without a wildcard.
    fn literal(&self, k: usize) -> usize {
        self.segs[..k]
            .iter()
            .take_while(|s| !s.contains(['*', '?']))
            .count()
    }
}

/// `*` (any run of characters) and `?` (one character) on one segment.
pub(crate) fn glob(pat: &str, s: &str) -> bool {
    let (p, s): (Vec<char>, Vec<char>) = (pat.chars().collect(), s.chars().collect());
    let (mut pi, mut si, mut star, mut mark) = (0, 0, None, 0);
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) && p[pi] != '*' {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = si;
            pi += 1;
        } else if let Some(st) = star {
            pi = st + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

// ---- the meshes ----

enum Source {
    Loose(PathBuf),
    Bsa { archive: PathBuf, norm: String },
}

/// One NIF and the blocks of its shapes that use a texture.
struct ShapeRef {
    source: Source,
    label: String,
    blocks: Vec<u32>,
}

enum Meshes {
    /// Every NIF below a folder, read up front.
    Folder {
        nifs: Vec<(PathBuf, String)>,
        by_tex: BTreeMap<String, BTreeMap<usize, BTreeSet<u32>>>,
    },
    /// The game-winning copies of the GUI's scan.
    Scan(modscan::store::Store),
}

fn nifs_below(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let mut es: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    es.sort_by_key(|e| e.file_name());
    for e in es {
        let p = e.path();
        if p.is_dir() {
            nifs_below(&p, out)?;
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("nif")) {
            out.push(p);
        }
    }
    Ok(())
}

/// A panic inside a NIF reader is that NIF's error, not the run's.
fn guarded<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err("the NIF reader failed on this file".into()))
}

impl Meshes {
    fn folder(dir: &Path) -> Result<Meshes, EngineError> {
        if !dir.is_dir() {
            return Err(EngineError::Usage(format!(
                "--meshes {}: not a folder",
                dir.display()
            )));
        }
        let mut files = vec![];
        nifs_below(dir, &mut files)
            .map_err(|e| EngineError::Usage(format!("--meshes {}: {e}", dir.display())))?;
        let mut nifs = vec![];
        let mut by_tex: BTreeMap<String, BTreeMap<usize, BTreeSet<u32>>> = BTreeMap::new();
        for f in files {
            let label = f.strip_prefix(dir).unwrap_or(&f).display().to_string();
            let scanned = guarded(|| {
                let b = std::fs::read(&f).map_err(|e| e.to_string())?;
                nif::scan::scan(&b).map_err(|e| e.to_string())
            });
            let s = match scanned {
                Ok(s) if s.le_mesh => {
                    err!("{label}: a Skyrim LE mesh, skipped");
                    continue;
                }
                Ok(s) => s,
                Err(e) => {
                    err!("{label}: {e}, skipped");
                    continue;
                }
            };
            nifs.push((f, label));
            for row in &s.shapes {
                let texs: Vec<&str> = match &row.shader {
                    nif::scan::Shader::Lighting(_, slots) => {
                        slots.iter().map(|t| t.norm.as_str()).collect()
                    }
                    nif::scan::Shader::Effect(e) => vec![e.source.norm.as_str()],
                    _ => vec![],
                };
                for t in texs.into_iter().filter(|t| !t.is_empty()) {
                    by_tex
                        .entry(t.to_string())
                        .or_default()
                        .entry(nifs.len() - 1)
                        .or_default()
                        .insert(row.block);
                }
            }
        }
        Ok(Meshes::Folder { nifs, by_tex })
    }

    fn scan(db: Option<&Path>) -> Result<Meshes, EngineError> {
        if let Some(p) = db.filter(|p| !p.is_file()) {
            return Err(EngineError::Usage(format!(
                "--scan {}: no such file",
                p.display()
            )));
        }
        let default = modscan::store::default_path();
        let Some(path) = db
            .map(Path::to_path_buf)
            .or(default)
            .filter(|p| p.is_file())
        else {
            return Err(EngineError::Usage(
                "no scan database: run the Meshes scan in the GUI, or name a mesh folder with --meshes \
                 (a database elsewhere: --scan <db>)"
                    .into(),
            ));
        };
        let store = modscan::store::Store::open_read_only(&path)
            .map_err(|e| EngineError::Usage(format!("{}: {e}", path.display())))?;
        Ok(Meshes::Scan(store))
    }

    fn textures(&self) -> Result<Vec<String>, EngineError> {
        match self {
            Meshes::Folder { by_tex, .. } => Ok(by_tex.keys().cloned().collect()),
            Meshes::Scan(s) => s
                .used_texture_paths()
                .map_err(|e| EngineError::Usage(e.to_string())),
        }
    }

    /// The NIFs to read for `tex`.
    fn shapes(&self, tex: &str) -> Result<Vec<ShapeRef>, EngineError> {
        #[cfg(test)]
        if SHAPES_FAIL.with(|f| f.borrow().as_deref() == Some(tex)) {
            return Err(EngineError::Usage("the scan failed".into()));
        }
        match self {
            Meshes::Folder { nifs, by_tex } => Ok(by_tex.get(tex).map_or_else(Vec::new, |m| {
                m.iter()
                    .map(|(&i, blocks)| ShapeRef {
                        source: Source::Loose(nifs[i].0.clone()),
                        label: nifs[i].1.clone(),
                        blocks: blocks.iter().copied().collect(),
                    })
                    .collect()
            })),
            Meshes::Scan(s) => {
                let usage = |e: modscan::ScanError| EngineError::Usage(e.to_string());
                let mut by_copy: BTreeMap<i64, Vec<u32>> = BTreeMap::new();
                for (copy, _, block) in s.winning_shapes_of_texture(tex).map_err(usage)? {
                    by_copy.entry(copy).or_default().push(block);
                }
                let mut out = vec![];
                for (copy, blocks) in by_copy {
                    let Some((p, kind, root, le)) = s.copy_location(copy).map_err(usage)? else {
                        continue;
                    };
                    if le {
                        err!("{p}: a Skyrim LE mesh, skipped");
                        continue;
                    }
                    let source = if kind == modscan::store::KIND_BSA {
                        Source::Bsa {
                            archive: root.into(),
                            norm: p.clone(),
                        }
                    } else {
                        Source::Loose(p.split('/').fold(PathBuf::from(root), |a, x| a.join(x)))
                    };
                    out.push(ShapeRef {
                        source,
                        label: p,
                        blocks,
                    });
                }
                Ok(out)
            }
        }
    }
}

/// An open archive and its entries by canonical name.
type IndexedBsa = (vfs::bsa::Bsa, HashMap<String, usize>);

/// Reads NIF bytes from disk or from a BSA; each archive is indexed once.
#[derive(Default)]
struct Reader {
    bsas: RefCell<HashMap<PathBuf, Result<IndexedBsa, vfs::VfsError>>>,
}

impl Reader {
    fn read(&self, src: &Source) -> Result<Vec<u8>, String> {
        match src {
            Source::Loose(p) => std::fs::read(p).map_err(|e| format!("{}: {e}", p.display())),
            Source::Bsa { archive, norm } => {
                let mut map = self.bsas.borrow_mut();
                let idx = map.entry(archive.clone()).or_insert_with(|| {
                    vfs::bsa::Bsa::open(archive).map(|b| {
                        let names = b
                            .entries
                            .iter()
                            .enumerate()
                            .map(|(i, e)| (e.norm.clone(), i))
                            .collect();
                        (b, names)
                    })
                });
                let (bsa, names) = idx
                    .as_ref()
                    .map_err(|e| format!("{}: cannot open the archive: {e}", archive.display()))?;
                let i = *names
                    .get(norm)
                    .ok_or_else(|| format!("{norm}: not in {}", archive.display()))?;
                bsa.read(&bsa.entries[i])
                    .map_err(|e| format!("{norm} in {}: {e}", archive.display()))
            }
        }
    }
}

// ---- the raster ----

/// A triangle's UVs, or `None` for an index past `uvs` or a non-finite UV.
fn tri_uv(uvs: &[[f32; 2]], t: &[u16; 3]) -> Option<[[f64; 2]; 3]> {
    let mut p = [[0.0; 2]; 3];
    for (q, &k) in p.iter_mut().zip(t) {
        let uv = uvs.get(k as usize)?;
        if !uv[0].is_finite() || !uv[1].is_finite() {
            return None;
        }
        *q = [uv[0] as f64, uv[1] as f64];
    }
    Some(p)
}

/// Texel units. Touching an integer edge alone does not cover the next texel. NIF UVs are half
/// floats, so even at 16384 texels a finite coordinate and the difference of two fit in i64.
fn axis(n: usize, lo: f64, hi: f64) -> [std::ops::Range<usize>; 2] {
    let first = lo.floor() as i64;
    let count = (hi.ceil() as i64 - first) as usize;
    if count >= n {
        return [0..n, 0..0];
    }
    let start = first.rem_euclid(n as i64) as usize;
    let end = start + count;
    [0..end.saturating_sub(n), start..end.min(n)]
}

/// A triangle clipped to a row is convex. The projection of its edge pieces therefore covers one
/// interval, even for a sliver missing the row centre. Scan the shorter axis, starting near the
/// widest cross-section so a full wrapped span usually ends that row immediately (Note TI5).
fn draw_spans(mask: &mut [bool], w: usize, h: usize, p: [[f64; 2]; 3], transpose: bool) {
    let (cols, rows) = if transpose { (h, w) } else { (w, h) };
    let mut t = p.map(|[u, v]| {
        let (x, y) = (u * w as f64, v * h as f64);
        if transpose {
            [y, x]
        } else {
            [x, y]
        }
    });
    t.sort_unstable_by(|a, b| a[1].total_cmp(&b[1]));
    let [a, b, c] = t;
    let start = a[1].floor() as i64;
    let end = c[1].ceil() as i64;
    // shortcut: past 1,048,576 strips even the shorter axis spans at least 64 tiles at 16K,
    // so the wrapped box fills the mask. Only extreme repeats risk hiding padding gaps.
    // Revisit if a real mesh gets a solid mask from a thin diagonal at this scale.
    const MAX_STRIPS: i64 = 1_048_576;
    if end - start > MAX_STRIPS {
        mask.fill(true);
        return;
    }
    let period = rows as i64;
    let mid = (b[1].floor() as i64).min(end - period).max(start);
    let mut changes = Vec::new();
    for base in mid..(mid + period).min(end) {
        let mut painted = 0;
        let y = base.rem_euclid(period) as usize;
        let above = (base..end).step_by(rows);
        let below = (start..base).rev().skip(rows - 1).step_by(rows);
        for r in above.chain(below) {
            let y0 = r as f64;
            let y1 = y0 + 1.0;
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for ([x0, l], [x1, h]) in [(a, b), (b, c), (a, c)] {
                if h <= y0 || l >= y1 || l == h {
                    continue;
                }
                let x = |v| x0 + (v - l) * (x1 - x0) / (h - l);
                let left = if l >= y0 { x0 } else { x(y0) };
                let right = if h <= y1 { x1 } else { x(y1) };
                lo = lo.min(left).min(right);
                hi = hi.max(left).max(right);
            }
            let spans = axis(cols, lo, hi);
            let full = spans[0].len() == cols;
            painted += spans[0].len() + spans[1].len();
            // After one row's worth of writes, accumulate interval endpoints. Even a diagonal
            // crossing both seams thousands of times costs O(unwrapped rows + w*h).
            for span in spans {
                if painted > cols && !full {
                    changes.resize(cols + 1, 0i32);
                    changes[span.start] += 1;
                    changes[span.end] -= 1;
                } else if transpose {
                    for x in span {
                        mask[x * w + y] = true;
                    }
                } else {
                    mask[y * w..][span].fill(true);
                }
            }
            if full {
                changes.clear();
                break;
            }
        }
        let mut active = 0;
        for (x, change) in changes.drain(..).enumerate() {
            active += change;
            if active > 0 {
                mask[if transpose { x * w + y } else { y * w + x }] = true;
            }
        }
    }
}

/// Whether triangle `t` (texel units) and the square [x, x+1] x [y, y+1] overlap with nonzero area: a separating
/// axis test over the box axes and the three edge normals. Touching only is no overlap.
fn overlaps(t: &[[f64; 2]; 3], x: f64, y: f64) -> bool {
    let sq = [[x, y], [x + 1.0, y], [x + 1.0, y + 1.0], [x, y + 1.0]];
    let span = |pts: &[[f64; 2]], a: [f64; 2]| {
        pts.iter()
            .map(|p| p[0] * a[0] + p[1] * a[1])
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), d| {
                (lo.min(d), hi.max(d))
            })
    };
    let axes = [
        [1.0, 0.0],
        [0.0, 1.0],
        [t[1][1] - t[0][1], t[0][0] - t[1][0]],
        [t[2][1] - t[1][1], t[1][0] - t[2][0]],
        [t[0][1] - t[2][1], t[2][0] - t[0][0]],
    ];
    axes.iter().all(|&a| {
        let ((tl, th), (bl, bh)) = (span(t, a), span(&sq, a));
        th > bl && bh > tl
    })
}

/// Marks every texel of the `w` x `l` mask that a triangle overlaps, wrapping UVs outside 0..1.
/// A triangle with a bad index, a non-finite UV or
/// no area is skipped; the count of those comes back.
// shortcut: a per-texel separating-axis test over each triangle's bounding box, so a huge triangle at 16384 is slow;
// upgrade to a scanline span fill if big atlases make `sdc uv` slow.
fn draw_mesh(mask: &mut [bool], w: u32, l: u32, uvs: &[[f32; 2]], tris: &[[u16; 3]]) -> usize {
    let (wf, lf) = (w as f64, l as f64);
    let mut skipped = 0;
    for tri in tris {
        let Some(p) = tri_uv(uvs, tri) else {
            skipped += 1;
            continue;
        };
        let area =
            (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[1][1] - p[0][1]) * (p[2][0] - p[0][0]);
        if area == 0.0 {
            skipped += 1;
            continue;
        }
        let min = |a: usize| p.iter().map(|q| q[a]).fold(f64::INFINITY, f64::min);
        let max = |a: usize| p.iter().map(|q| q[a]).fold(f64::NEG_INFINITY, f64::max);
        let (umin, umax, vmin, vmax) = (min(0), max(0), min(1), max(1));
        let (u0, u1, v0, v1) = (umin.floor(), umax.floor(), vmin.floor(), vmax.floor());
        let wide = u1 - u0 + 1.0 > TILE_CAP as f64;
        let tall = v1 - v0 + 1.0 > TILE_CAP as f64;
        if wide || tall {
            draw_spans(
                mask,
                w as usize,
                l as usize,
                p,
                (umax - umin) * wf < (vmax - vmin) * lf,
            );
            continue;
        }
        for ty in v0 as i64..=v1 as i64 {
            for tx in u0 as i64..=u1 as i64 {
                // The triangle in this tile, in texel units.
                let s = |q: [f64; 2]| [(q[0] - tx as f64) * wf, (q[1] - ty as f64) * lf];
                let t = [s(p[0]), s(p[1]), s(p[2])];
                let lo = |a: usize| t.iter().map(|q| q[a]).fold(f64::INFINITY, f64::min);
                let hi = |a: usize| t.iter().map(|q| q[a]).fold(f64::NEG_INFINITY, f64::max);
                let (x0, x1) = (lo(0).floor().max(0.0), (hi(0).ceil() - 1.0).min(wf - 1.0));
                let (y0, y1) = (lo(1).floor().max(0.0), (hi(1).ceil() - 1.0).min(lf - 1.0));
                let mut y = y0;
                while y <= y1 {
                    let mut x = x0;
                    while x <= x1 {
                        if overlaps(&t, x, y) {
                            mask[y as usize * w as usize + x as usize] = true;
                        }
                        x += 1.0;
                    }
                    y += 1.0;
                }
            }
        }
    }
    skipped
}

/// Labels the 8-connected components of the mask 1..=k (0 off the mask); returns k.
// shortcut: an island across the 0/1 edge of a tiling texture is two islands, as the padding window is not wrapped
// either; upgrade if wrapped layouts need it.
fn label(mask: &[bool], w: usize, l: usize) -> (Vec<u32>, u32) {
    let mut labels = vec![0u32; mask.len()];
    let (mut k, mut stack) = (0u32, vec![]);
    for start in 0..mask.len() {
        if !mask[start] || labels[start] != 0 {
            continue;
        }
        k += 1;
        labels[start] = k;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = ((i % w) as i64, (i / w) as i64);
            for dy in -1..=1i64 {
                for dx in -1..=1i64 {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= w as i64 || ny >= l as i64 {
                        continue;
                    }
                    let j = ny as usize * w + nx as usize;
                    if mask[j] && labels[j] == 0 {
                        labels[j] = k;
                        stack.push(j);
                    }
                }
            }
        }
    }
    (labels, k)
}

/// In place: every `stride`-th element of `v` (a row or a column) becomes `op` over its neighbours within `r`
/// (clamped at the ends). van Herk / Gil-Werman, so linear in the elements whatever `r`.
fn window(v: &mut [u32], stride: usize, r: usize, neutral: u32, op: fn(u32, u32) -> u32) {
    let len = v.len().div_ceil(stride);
    let w = 2 * r + 1;
    let padded = len + 2 * r;
    let at = |i: usize| {
        if i < r || i >= r + len {
            neutral
        } else {
            v[(i - r) * stride]
        }
    };
    // g: op from each block's start up to i; h: op from i to its block's end.
    let mut g = vec![neutral; padded];
    let mut h = vec![neutral; padded];
    for i in 0..padded {
        g[i] = if i % w == 0 {
            at(i)
        } else {
            op(g[i - 1], at(i))
        };
    }
    for i in (0..padded).rev() {
        h[i] = if i % w == w - 1 || i + 1 == padded {
            at(i)
        } else {
            op(h[i + 1], at(i))
        };
    }
    for i in 0..len {
        v[i * stride] = op(h[i], g[i + 2 * r]);
    }
}

/// The finished image: pixels (row 0 at v = 0), the island count and the number of too-close texels.
struct Image {
    pixels: Vec<u8>,
    islands: u32,
    too_close: u64,
}

/// Islands 255; a texel off every island within `pad` (Chebyshev) of one island 127, of two or more 191.
// shortcut: the mask, labels, window min and max and pixels cost about 12 bytes per texel (several GB at 16384 x
// 16384); upgrade to tiles or u16 labels if the largest sizes are wanted on small machines.
fn paint(mask: &[bool], w: u32, l: u32, pad: u32) -> Image {
    let (w, l, pad) = (w as usize, l as usize, pad as usize);
    let (labels, islands) = label(mask, w, l);
    // Window min and max of the labels over rows, then columns: the minimum ignores empty texels (u32::MAX) and the
    // maximum has 0 for them, so a differing minimum and maximum means two or more islands.
    let mut lo: Vec<u32> = labels
        .iter()
        .map(|&x| if x == 0 { u32::MAX } else { x })
        .collect();
    let mut hi = labels.clone();
    for y in 0..l {
        window(&mut lo[y * w..(y + 1) * w], 1, pad, u32::MAX, u32::min);
        window(&mut hi[y * w..(y + 1) * w], 1, pad, 0, u32::max);
    }
    for x in 0..w {
        window(&mut lo[x..], w, pad, u32::MAX, u32::min);
        window(&mut hi[x..], w, pad, 0, u32::max);
    }
    let mut too_close = 0;
    let pixels = (0..labels.len())
        .map(|i| {
            if labels[i] != 0 {
                ISLAND
            } else if hi[i] == 0 {
                0
            } else if lo[i] != hi[i] {
                too_close += 1;
                TOO_CLOSE
            } else {
                PADDING
            }
        })
        .collect();
    Image {
        pixels,
        islands,
        too_close,
    }
}

// ---- the command ----

#[cfg(test)]
thread_local! {
    /// Test seam: the texture whose `Meshes::shapes` fails, as a scan database query can.
    static SHAPES_FAIL: RefCell<Option<String>> = const { RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    static RENDER_START: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

/// Test seam: run `f` in `run_inner` after the destination was observed and before the texture is rendered.
#[cfg(test)]
#[must_use = "the hook is removed when this guard drops"]
pub struct RenderHook;

#[cfg(test)]
impl Drop for RenderHook {
    fn drop(&mut self) {
        RENDER_START.with(|h| *h.borrow_mut() = None);
    }
}

#[cfg(test)]
pub fn on_render_start(f: impl Fn() + 'static) -> RenderHook {
    RENDER_START.with(|h| *h.borrow_mut() = Some(Box::new(f)));
    RenderHook
}

fn render_start() {
    #[cfg(test)]
    RENDER_START.with(|h| {
        if let Some(f) = &*h.borrow() {
            f();
        }
    });
}

/// Exit codes: 0 every matched texture written; 1 some wrote nothing (no triangles, the file exists without
/// `--overwrite`, it changed while the mask was rendered, an earlier texture's mask is the same file under another
/// case or separator, or the texture's path is unsafe or runs through a link under `--out`); 2 a usage error, including a pattern that matches no
/// texture; 3 a write failed. Files kept are listed after the run.
pub fn run(a: UvArgs) -> Result<i32, EngineError> {
    let mut kept = vec![];
    let result = collect(a, &mut kept);
    // The list is printed even when a later texture's scan failed: the exit code is still that error's.
    crate::not_written::print(&kept, crate::not_written::OVERWRITE_HINT);
    result
}

/// Where a texture's mask goes: the folders of `segs` below `base`, under `out_root`. The texture path comes from a
/// NIF, so the whole path (the pattern's folders too) is checked, and a part like `..` or `c:` is refused rather than
/// written outside `--out`. A folder already under `out_root` that is a link is refused too (`files::below`).
fn mask_path(out_root: &Path, segs: &[&str], base: usize, stem: &str) -> Result<PathBuf, String> {
    let name = format!("{stem}_uvmask.png");
    vfs::archive::safe_rel(&segs[..segs.len() - 1].join("/"), &name).map_err(|e| e.to_string())?;
    Ok(crate::files::below(out_root, &segs[base..segs.len() - 1])?.join(name))
}

/// The run itself; `kept` fills as it goes, so a failure part way leaves the refusals so far in it.
fn collect(a: UvArgs, kept: &mut Vec<NotWritten>) -> Result<i32, EngineError> {
    let (w, l) = match (a.s, a.w, a.l) {
        (Some(s), ..) => (s, s),
        (None, Some(w), Some(l)) => (w, l),
        _ => return Err(EngineError::Usage("give --s N, or --w W --l L".into())),
    };
    let pat = Pattern::parse(&a.pattern, a.recursive).map_err(EngineError::Usage)?;
    let meshes = match &a.meshes {
        Some(dir) => Meshes::folder(dir)?,
        None => Meshes::scan(a.scan.as_deref())?,
    };
    let matched: Vec<(String, usize)> = meshes
        .textures()?
        .into_iter()
        .filter_map(|t| pat.matches(&t).map(|b| (t, b)))
        .collect();
    if matched.is_empty() {
        return Err(EngineError::Usage(format!(
            "no texture matches {}: the pattern is a texture path, with or without textures\\ and .dds; \
             a folder needs --recursive for what is below it",
            a.pattern
        )));
    }
    let out_root = a.out.clone().unwrap_or_else(|| PathBuf::from("."));
    let pad = pad_for(w, l);
    let reader = Reader::default();
    let mut code = 0;
    // The first texture written to a mask path keeps it, and a refusal covers its aliases, as in `sdc dilate`.
    let mut claims = crate::not_written::Claims::default();
    for (tex, base) in matched {
        let segs: Vec<&str> = tex.split('/').collect();
        let stem = segs[segs.len() - 1].trim_end_matches(".dds");
        let dest = match mask_path(&out_root, &segs, base, stem) {
            Ok(d) => d,
            Err(why) => {
                err!("{tex}: {why}, skipped");
                code = code.max(1);
                continue;
            }
        };
        // Before the claims, which would list the folder as a file kept.
        if let Err((c, m)) = crate::dilate::folder_at(&dest) {
            err!("{m}");
            code = code.max(c);
            continue;
        }
        let src = Path::new(&tex);
        if claims.skip(src, &dest, kept) {
            code = code.max(1);
            continue;
        }
        if dest.exists() && !a.overwrite {
            let nw = crate::not_written::existing(&dest);
            claims.kept(&dest, src, &nw);
            kept.push(nw);
            code = code.max(1);
            continue;
        }
        // Looked at once, before the render: what `write_output` judges the file against (spec C4, review r2 I2).
        let first = publish::observe(&dest);
        render_start();
        let mut mask = vec![false; w as usize * l as usize];
        let (mut nifs, mut drawn) = (0, 0);
        // shortcut: each texture re-reads and re-parses its NIFs (no parse cache); cache the parsed NIFs if a
        // `--recursive` run over many textures proves slow.
        for s in meshes.shapes(&tex)? {
            let read = reader.read(&s.source).and_then(|b| {
                let h = nif::header::Header::parse(&b).map_err(|e| e.to_string())?;
                Ok((b, h))
            });
            let (bytes, header) = match read {
                Ok(x) => x,
                Err(e) => {
                    err!("{}: {e}, skipped", s.label);
                    continue;
                }
            };
            nifs += 1;
            for &b in &s.blocks {
                match guarded(|| {
                    nif::geom::read_shape(&header, &bytes, b as usize).map_err(|e| e.to_string())
                }) {
                    Ok(m) => {
                        let skipped = draw_mesh(&mut mask, w, l, &m.uvs, &m.triangles);
                        drawn += m.triangles.len() - skipped;
                        if skipped > 0 {
                            err!(
                                "{}: block {b}: {skipped} triangles with no UVs, bad UVs or no area skipped",
                                s.label
                            );
                        }
                    }
                    Err(e) => err!("{}: block {b}: {e}, skipped", s.label),
                }
            }
        }
        if drawn == 0 {
            err!("{tex}: no meshes with UV triangles, nothing written");
            code = code.max(1);
            continue;
        }
        let img = paint(&mask, w, l, pad);
        // A write failure is this texture's (exit 3); the rest are still written, as `sdc dilate` does.
        let written = crate::files::encode_png(&img.pixels, w, l, image::ExtendedColorType::L8)
            .and_then(|bytes| {
                crate::dilate::write_output(&dest, &bytes, a.overwrite, false, first)
            });
        match written {
            Ok(None) => claims.wrote(&dest, src),
            Ok(Some(nw)) => {
                claims.kept(&dest, src, &nw);
                kept.push(nw);
                code = code.max(1);
                continue;
            }
            Err(e) => {
                err!("{}: {e}", dest.display());
                code = code.max(3);
                continue;
            }
        }
        out!(
            "wrote {}: islands {}, pad {pad}, too close {}, meshes {nifs}",
            dest.display(),
            img.islands,
            img.too_close
        );
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::publish::{NotWrittenReason, Observation};

    /// Catches the plain join: a texture path from a NIF (`..`, a drive, a trailing dot, a device name) must not
    /// leave `--out`.
    #[test]
    fn a_texture_path_cannot_leave_out() {
        let out = Path::new("out");
        for segs in [
            &["textures", "..", "..", "Mods", "x.dds"][..],
            &["textures", "c:", "x.dds"],
            &["textures", "a.", "x.dds"],
            &["textures", "nul", "x.dds"],
        ] {
            assert!(mask_path(out, segs, 1, "x").is_err(), "{segs:?}");
        }
        assert_eq!(
            mask_path(out, &["textures", "armor", "x.dds"], 1, "x").unwrap(),
            out.join("armor").join("x_uvmask.png")
        );
        assert_eq!(
            mask_path(out, &["textures", "x.dds"], 1, "x").unwrap(),
            out.join("x_uvmask.png")
        );
    }

    /// Catches a check over only the mirrored folders: a `..` in the pattern's literal folders is refused too.
    #[test]
    fn a_dotdot_in_the_pattern_folders_is_refused() {
        let out = Path::new("out");
        assert!(mask_path(out, &["textures", "..", "x.dds"], 2, "x").is_err());
    }

    /// Catches a join that follows a link under `--out`: the folder is a junction to somewhere else.
    #[test]
    fn a_link_under_out_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let (out, elsewhere) = (d.path().join("out"), d.path().join("elsewhere"));
        std::fs::create_dir_all(&out).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(out.join("armor"))
            .arg(&elsewhere)
            .output();
        if !made.is_ok_and(|o| o.status.success()) {
            eprintln!("skipped: a junction cannot be created here");
            return;
        }
        let segs = ["textures", "armor", "x.dds"];
        let why = mask_path(&out, &segs, 1, "x").unwrap_err();
        assert!(why.contains("link"), "{why}");
        std::fs::create_dir_all(out.join("plain")).unwrap();
        assert!(mask_path(&out, &["textures", "plain", "x.dds"], 1, "x").is_ok());
    }

    fn mask_of(w: u32, l: u32, uvs: &[[f32; 2]], tris: &[[u16; 3]]) -> Vec<bool> {
        let mut m = vec![false; (w * l) as usize];
        draw_mesh(&mut m, w, l, uvs, tris);
        m
    }

    /// Texels x0..x1 by y0..y1 of a 512 square as a two-triangle quad (all multiples of 1/512).
    fn quad(x0: u32, x1: u32, y0: u32, y1: u32) -> (Vec<[f32; 2]>, Vec<[u16; 3]>) {
        let f = |v: u32| v as f32 / 512.0;
        (
            vec![
                [f(x0), f(y0)],
                [f(x1), f(y0)],
                [f(x1), f(y1)],
                [f(x0), f(y1)],
            ],
            vec![[0, 1, 2], [0, 2, 3]],
        )
    }

    fn at(img: &Image, w: u32, x: u32, y: u32) -> u8 {
        img.pixels[(y * w + x) as usize]
    }

    #[test]
    fn the_pad_follows_the_longer_side() {
        assert_eq!(
            [512, 1024, 2048, 4096, 8192].map(|s| pad_for(s, s)),
            [2, 4, 8, 16, 32]
        );
        assert_eq!(pad_for(2048, 4096), 16);
        assert_eq!(pad_for(64, 64), 2);
    }

    #[test]
    fn a_sliver_narrower_than_a_texel_is_still_drawn() {
        // 0.3 texels wide, 100 tall, inside texel column 10: the old centre test marked nothing.
        let (a, b) = (10.2 / 512.0, 10.5 / 512.0);
        let m = mask_of(
            512,
            512,
            &[[a, 0.0], [b, 0.0], [a, 100.0 / 512.0]],
            &[[0, 1, 2]],
        );
        assert!(m[10] && m[50 * 512 + 10], "the column is marked");
        assert_eq!(m.iter().filter(|&&t| t).count(), 100, "one texel per row");
    }

    #[test]
    fn a_triangle_only_touching_a_texel_does_not_mark_it() {
        // The right triangle (0,0) (2,0) (0,2) in texels: the texel (1,1) touches the hypotenuse along an edge only.
        let f = |v: f32| v / 512.0;
        let m = mask_of(
            512,
            512,
            &[[0.0, 0.0], [f(2.0), 0.0], [0.0, f(2.0)]],
            &[[0, 1, 2]],
        );
        let on: Vec<_> = (0..512 * 3)
            .filter(|&i| m[i])
            .map(|i| (i % 512, i / 512))
            .collect();
        assert_eq!(on, [(0, 0), (1, 0), (0, 1)]);
    }

    #[test]
    fn uvs_past_1_wrap_and_bad_triangles_are_skipped() {
        let (uvs, tris) = quad(128, 256, 128, 256);
        let shifted: Vec<[f32; 2]> = uvs.iter().map(|p| [p[0] + 1.0, p[1] - 2.0]).collect();
        assert_eq!(
            mask_of(512, 512, &uvs, &tris),
            mask_of(512, 512, &shifted, &tris)
        );
        let mut m = vec![false; 512 * 512];
        let skipped = draw_mesh(
            &mut m,
            512,
            512,
            &[[0.0, 0.0], [f32::NAN, 0.0], [0.0, 1.0], [0.5, 0.5]],
            &[[0, 1, 2], [0, 2, 9], [3, 3, 3]],
        );
        assert_eq!((skipped, m.iter().any(|&t| t)), (3, false));
    }

    #[test]
    fn eight_connected_texels_are_one_island() {
        let mut m = vec![false; 16];
        for (x, y) in [(0, 0), (1, 1), (3, 3)] {
            m[y * 4 + x] = true;
        }
        assert_eq!(label(&m, 4, 4).1, 2);
    }

    #[test]
    fn one_island_has_a_padding_band_of_exactly_pad_texels() {
        let (uvs, tris) = quad(128, 256, 128, 256);
        let img = paint(&mask_of(512, 512, &uvs, &tris), 512, 512, 2);
        assert_eq!((img.islands, img.too_close), (1, 0));
        // Inside 255, the two texels around it 127, then 0; corners follow the Chebyshev square.
        assert_eq!(at(&img, 512, 128, 128), 255);
        assert_eq!(at(&img, 512, 255, 255), 255);
        for x in [126, 127, 256, 257] {
            assert_eq!(at(&img, 512, x, 200), 127, "x {x}");
            assert_eq!(at(&img, 512, 200, x), 127, "y {x}");
        }
        assert_eq!(at(&img, 512, 257, 257), 127);
        for x in [125, 258] {
            assert_eq!(at(&img, 512, x, 200), 0, "x {x}");
        }
        assert_eq!(at(&img, 512, 258, 258), 0);
        assert!(img.pixels.iter().all(|&p| [0, 127, 255].contains(&p)));
    }

    #[test]
    fn islands_closer_than_two_pads_get_191_between_and_far_ones_do_not() {
        let build = |gap: u32| {
            let (u1, t1) = quad(128, 256, 128, 256);
            let (u2, t2) = quad(256 + gap, 384 + gap, 128, 256);
            let mut m = vec![false; 512 * 512];
            draw_mesh(&mut m, 512, 512, &u1, &t1);
            draw_mesh(&mut m, 512, 512, &u2, &t2);
            paint(&m, 512, 512, 2)
        };
        // A gap of 3 texels (256..259): texel 257 is 2 from both islands.
        let near = build(3);
        assert_eq!(near.islands, 2);
        assert_eq!(at(&near, 512, 256, 200), 127);
        assert_eq!(at(&near, 512, 257, 200), 191);
        assert_eq!(at(&near, 512, 258, 200), 127);
        // Rows 126..=257 (the islands' rows 128..256 widened by the pad), one column.
        assert_eq!(near.too_close, 132);
        // A gap of 4 is two pads: no texel is within pad of both.
        let far = build(4);
        assert_eq!(far.too_close, 0);
        assert!(!far.pixels.contains(&191));
    }

    #[test]
    fn the_window_is_clamped_at_the_image_edge() {
        // An island at the left edge: no padding appears on the right edge (no wrap).
        let (uvs, tris) = quad(0, 8, 100, 108);
        let img = paint(&mask_of(512, 512, &uvs, &tris), 512, 512, 2);
        assert_eq!(at(&img, 512, 8, 104), 127);
        assert_eq!(at(&img, 512, 511, 104), 0);
    }

    #[test]
    fn the_window_is_the_min_over_the_neighbourhood() {
        let src = [5u32, 1, 7, 3, 9, 2, 8, 6, 4];
        // r past the row length too
        for r in 0..12 {
            let mut v = src;
            window(&mut v, 1, r, u32::MAX, u32::min);
            for i in 0..src.len() {
                let want = src[i.saturating_sub(r)..=(i + r).min(src.len() - 1)]
                    .iter()
                    .copied()
                    .min()
                    .unwrap();
                assert_eq!(v[i], want, "r {r} i {i}");
            }
        }
        // A column: stride 3 over a 3x3 grid touches only column 0.
        let mut g = [9u32, 0, 0, 1, 0, 0, 5, 0, 0];
        window(&mut g, 3, 1, u32::MAX, u32::min);
        assert_eq!(g, [1, 0, 0, 1, 0, 0, 1, 0, 0]);
        // The same for the maximum, with a column longer than the radius at stride 2.
        let mut m = [1u32, 9, 4, 9, 2, 9, 8, 9, 3, 9];
        window(&mut m, 2, 5, 0, u32::max);
        assert_eq!(m, [8, 9, 8, 9, 8, 9, 8, 9, 8, 9]);
    }

    #[test]
    fn the_axis_wraps_into_the_mask() {
        let wrapped = |n: usize, lo: f64, hi: f64| {
            axis(n, lo * n as f64, hi * n as f64)
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
        };
        assert_eq!(wrapped(8, 0.9, 1.2), vec![0, 1, 7]);
        assert_eq!(wrapped(8, 0.0, 0.25), vec![0, 1]);
        // a sliver inside one texel marks it; a span ending on a texel edge does not mark the next
        assert_eq!(wrapped(8, 0.1, 0.12), vec![0]);
        assert_eq!(wrapped(8, 0.25, 0.5), vec![2, 3]);
        assert_eq!(wrapped(4, 3.0, 4.1), vec![0, 1, 2, 3]);
        assert_eq!(wrapped(4, 0.0, 1.0), vec![0, 1, 2, 3]);
    }

    #[test]
    fn a_trim_strip_repeating_in_u_marks_only_its_band() {
        // 4 tiles wide, texel rows 51.2..102.4 of 512: rows 51..=102
        let uvs = [[0.0, 0.1], [4.0, 0.1], [4.0, 0.2], [0.0, 0.2]];
        let m = mask_of(512, 512, &uvs, &[[0, 1, 2], [0, 2, 3]]);
        assert_eq!(m.iter().filter(|&&t| t).count(), 52 * 512);
        assert!(m[60 * 512 + 100] && !m[200 * 512 + 100]);
    }

    #[test]
    fn extreme_diagonal_finishes_with_a_conservative_wrapped_box() {
        let uv = [
            [-65504.0, -65504.0],
            [65504.0, 65504.0],
            [0.0, 1.0 / 1024.0],
        ];
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mask = mask_of(4096, 4096, &uv, &[[0, 1, 2]]);
            tx.send(mask).unwrap();
        });
        let mask = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("unbounded strip scan");
        // Both wrapped extents span the full sheet, including every exact diagonal texel.
        assert!(mask.iter().all(|&covered| covered));
    }

    #[test]
    fn wide_slanted_triangles_wrap_only_their_covered_texels() {
        for uv in [
            [[0.0, 0.0], [17.0, 1.0], [17.0, 1.02]],
            [[1.0, 0.0], [-0.015625, -17.0], [0.0, -17.0]],
            [[0.0, 0.0], [17.0, 17.0], [17.0, 17.125]],
        ] {
            let (w, h) = (48, 32);
            let got = mask_of(w, h, &uv, &[[0, 1, 2]]);
            let mut want = vec![false; got.len()];
            for ty in -17..=17 {
                for tx in -1..=17 {
                    let t = uv.map(|[u, v]| {
                        [
                            (f64::from(u) - f64::from(tx)) * f64::from(w),
                            (f64::from(v) - f64::from(ty)) * f64::from(h),
                        ]
                    });
                    for y in 0..h {
                        for x in 0..w {
                            want[(y * w + x) as usize] |= overlaps(&t, f64::from(x), f64::from(y));
                        }
                    }
                }
            }
            assert!(want.contains(&true) && want.contains(&false), "{uv:?}");
            assert_eq!(
                got.iter().zip(&want).position(|(a, b)| a != b),
                None,
                "{uv:?}"
            );
        }
    }

    #[test]
    fn a_long_trim_strip_past_the_cap_marks_its_band_not_the_whole_mask() {
        // 301 tiles in u (past TILE_CAP), one in v
        let uvs = [[0.0, 0.1], [300.0, 0.1], [300.0, 0.2], [0.0, 0.2]];
        let m = mask_of(512, 512, &uvs, &[[0, 1, 2], [0, 2, 3]]);
        assert_eq!(m.iter().filter(|&&t| t).count(), 52 * 512);
        assert!(m[60 * 512 + 100] && !m[200 * 512 + 100]);
    }

    #[test]
    fn a_tiling_triangle_past_the_cap_on_both_axes_fills_the_image() {
        let m = mask_of(
            512,
            512,
            &[[0.0, 0.0], [40.0, 0.0], [0.0, 40.0]],
            &[[0, 1, 2]],
        );
        assert!(m.iter().all(|&t| t));
    }

    #[test]
    fn patterns_match_files_and_folders() {
        let p = |s: &str, r| Pattern::parse(s, r).unwrap();
        let t = "textures/harry2135/fantasyseries6/fs6_arrow_ir.dds";
        for s in [
            "Harry2135\\FantasySeries6\\FS6_Arrow_IR",
            "textures/harry2135/fantasyseries6/fs6_arrow_ir.dds",
            "harry2135/fantasyseries6/fs6_*",
            "harry2135/fantasyseries6/fs6_arrow_i?",
            "Harry2135\\FantasySeries6",
            "harry2135/fantasy*/",
        ] {
            assert!(p(s, false).matches(t).is_some(), "{s}");
        }
        assert_eq!(
            p("harry2135/fantasyseries6/fs6_arrow_ir", false).matches(t),
            Some(3)
        );
        assert_eq!(p("harry2135", false).matches(t), None);
        assert_eq!(p("harry2135", true).matches(t), Some(2));
        assert_eq!(
            p("harry2135/fantasyseries6/fs6_*", false).matches(t),
            Some(3)
        );
        assert_eq!(p("harry2135/other", true).matches(t), None);
        assert_eq!(p("fs6_arrow_ir", false).matches(t), None);
        assert!(Pattern::parse("  ", false).is_err());
    }

    // The NIF team's test builder (inline-module `path` is relative to `src/uv/tests/`), for a mesh `run_inner` reads.
    #[allow(
        clippy::allow_attributes_without_reason,
        reason = "the NIF team's test helper; its own allows are theirs, and their crates do not opt in to the workspace lints"
    )]
    #[path = "../../../../nif/tests/builder/mod.rs"]
    mod builder;

    /// A NIF whose one BSTriShape quad covers UV box 0.25..0.5 and uses texture `tex` in slot 0. UVs are halves.
    fn wall_nif(tex: &str) -> Vec<u8> {
        wall_nif_raw(tex.as_bytes())
    }

    /// `wall_nif` with the texture path as the bytes the NIF stores (read back as Windows-1252, not UTF-8).
    fn wall_nif_raw(tex: &[u8]) -> Vec<u8> {
        use builder::scenes::{avobj, lsp, net};
        // 0.25 and 0.5 as half floats
        let (q, h) = (0x3400u16, 0x3800u16);
        let w = avobj(net(-1)).fs(&[0.0; 4]).i32(-1).i32(1).i32(-1);
        let mut w = w.u64(5 | (3u64 << 44)).u16(2).u16(4).u32(92);
        for (u, v) in [(q, q), (h, q), (h, h), (q, h)] {
            w = w.fs(&[0.0; 4]).u16(u).u16(v);
        }
        for i in [0u16, 1, 2, 0, 2, 3] {
            w = w.u16(i);
        }
        let mut n = builder::Nif::new(100);
        n.block("BSTriShape", w.u32(0).0);
        n.block("BSLightingShaderProperty", lsp(0, 2));
        let texset = builder::W::default().u32(1).u32(tex.len() as u32).raw(tex);
        n.block("BSShaderTextureSet", texset.0);
        n.bytes()
    }

    /// `sdc uv wall --s 512` over `<root>/meshes`, writing to `<root>/out`.
    fn wall_run(root: &Path, overwrite: bool) -> UvArgs {
        let meshes = root.join("meshes");
        std::fs::create_dir_all(&meshes).unwrap();
        std::fs::write(meshes.join("wall.nif"), wall_nif("textures/wall.dds")).unwrap();
        UvArgs {
            pattern: "wall".into(),
            recursive: false,
            s: Some(512),
            w: None,
            l: None,
            meshes: Some(meshes),
            scan: None,
            out: Some(root.join("out")),
            overwrite,
        }
    }

    /// Catches `exists()` then `write_atomic` for a new mask: the file that appeared during the render is replaced.
    #[test]
    fn a_mask_that_appears_while_rendering_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let dest = d.path().join("wall_uvmask.png");
        let q = dest.clone();
        let _h = publish::on_before_swap(&dest, move || std::fs::write(&q, b"late").unwrap());
        let r =
            crate::dilate::write_output(&dest, b"mask", false, false, Observation::Absent).unwrap();
        assert_eq!(r.unwrap().reason, NotWrittenReason::AppearedDuringExport);
        assert_eq!(std::fs::read(&dest).unwrap(), b"late");
    }

    /// Catches a command that observes the destination after rendering (a helper given `first` cannot show it):
    /// `--overwrite` would then replace a file that changed since the command began.
    #[test]
    fn an_overwrite_target_changed_while_rendering_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let dest = d.path().join("out").join("wall_uvmask.png");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, b"old").unwrap();
        let q = dest.clone();
        let _h = on_render_start(move || std::fs::write(&q, b"new").unwrap());
        assert_eq!(run(wall_run(d.path(), true)).unwrap(), 1);
        assert_eq!(std::fs::read(&dest).unwrap(), b"new");
    }

    /// Catches a folder at the output taken for a file to retry with `--overwrite` (exit 1, a listed row): it is a
    /// write failure, exit 3, and nothing is listed.
    #[test]
    fn a_folder_at_the_output_is_a_write_error_not_a_listed_file() {
        let d = tempfile::tempdir().unwrap();
        let dest = d.path().join("out").join("wall_uvmask.png");
        std::fs::create_dir_all(&dest).unwrap();
        let mut kept = vec![];
        assert_eq!(collect(wall_run(d.path(), false), &mut kept).unwrap(), 3);
        assert!(kept.is_empty(), "{kept:?}");
        assert!(dest.is_dir());
    }

    /// Catches a `?` that drops the refusals gathered so far when a later texture's scan query fails.
    #[test]
    fn refusals_before_a_scan_error_are_still_collected() {
        let d = tempfile::tempdir().unwrap();
        let meshes = d.path().join("meshes");
        std::fs::create_dir_all(&meshes).unwrap();
        for t in ["a", "b"] {
            std::fs::write(
                meshes.join(format!("{t}.nif")),
                wall_nif(&format!("textures/{t}.dds")),
            )
            .unwrap();
        }
        let out = d.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("a_uvmask.png"), b"mine").unwrap();
        SHAPES_FAIL.with(|f| *f.borrow_mut() = Some("textures/b.dds".into()));
        let mut a = wall_run(d.path(), false);
        a.pattern = "*".into();
        let mut kept = vec![];
        let r = collect(a, &mut kept);
        SHAPES_FAIL.with(|f| *f.borrow_mut() = None);
        assert!(r.is_err(), "{r:?}");
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert!(kept[0].path.ends_with("a_uvmask.png"), "{kept:?}");
    }

    /// FS-C25 for `uv` (T910 review): the texture keys `textures/É` and `textures/é` render one mask file on NTFS.
    /// Under `--overwrite` the second must not replace the foreign file the first refused, and both are listed.
    /// Catches `uv` judging each destination on its own, with no refusal claims.
    #[test]
    fn a_uv_refusal_protects_a_unicode_case_alias() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("\u{c9}.txt"), b"x").unwrap();
        if !out.join("\u{e9}.txt").exists() {
            eprintln!("skipped: the temp folder does not fold Unicode case");
            return;
        }
        let meshes = d.path().join("meshes");
        std::fs::create_dir_all(&meshes).unwrap();
        // NIF strings are Windows-1252: 0xC9 is `É`, 0xE9 is `é`.
        for (n, t) in [("a", b"textures/\xc9.dds"), ("b", b"textures/\xe9.dds")] {
            std::fs::write(meshes.join(format!("{n}.nif")), wall_nif_raw(t)).unwrap();
        }
        let textures = Meshes::folder(&meshes).unwrap().textures().unwrap();
        assert!(
            textures.len() == 2 && textures.iter().any(|t| t.contains('\u{c9}')),
            "guard: two texture keys {textures:?}"
        );
        let foreign = out.join("\u{c9}_uvmask.png");
        let q = foreign.clone();
        let _h = on_render_start(move || std::fs::write(&q, b"foreign").unwrap());
        let a = UvArgs {
            pattern: "*".into(),
            recursive: false,
            s: Some(512),
            w: None,
            l: None,
            meshes: Some(meshes),
            scan: None,
            out: Some(out.clone()),
            overwrite: true,
        };
        let mut kept = vec![];
        let code = collect(a, &mut kept).unwrap();
        assert!(std::fs::read(&foreign).unwrap() == b"foreign", "kept");
        assert_eq!(code, 1);
        let rows: Vec<_> = kept.iter().map(|k| (k.path.clone(), &k.reason)).collect();
        let appeared = &NotWrittenReason::AppearedDuringExport;
        assert_eq!(
            rows,
            [
                (foreign, appeared),
                (out.join("\u{e9}_uvmask.png"), appeared)
            ]
        );
    }

    /// The masks of `textures/É` and `textures/é` share a claim, and a case-sensitive folder holds both names. Catches
    /// the claim judged first: the folder at the second would be listed as a file to overwrite (exit 1).
    #[cfg(windows)]
    #[test]
    fn a_folder_at_the_output_is_exit_3_though_its_claim_is_held() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        let _ = std::process::Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&out)
            .arg("enable")
            .output();
        let theirs = out.join("\u{c9}_uvmask.png");
        std::fs::write(&theirs, b"theirs").unwrap();
        // fsutil can refuse with exit code zero, so the second name proves the folder holds both.
        if let Err(e) = std::fs::create_dir(out.join("\u{e9}_uvmask.png")) {
            eprintln!("skipped: case-sensitive folders unavailable ({e})");
            return;
        }
        let meshes = d.path().join("meshes");
        std::fs::create_dir_all(&meshes).unwrap();
        // NIF strings are Windows-1252: 0xC9 is `É`, 0xE9 is `é`.
        for (n, t) in [("a", b"textures/\xc9.dds"), ("b", b"textures/\xe9.dds")] {
            std::fs::write(meshes.join(format!("{n}.nif")), wall_nif_raw(t)).unwrap();
        }
        let a = UvArgs {
            pattern: "*".into(),
            recursive: false,
            s: Some(512),
            w: None,
            l: None,
            meshes: Some(meshes),
            scan: None,
            out: Some(out),
            overwrite: false,
        };
        let mut kept = vec![];
        assert_eq!(collect(a, &mut kept).unwrap(), 3);
        let rows: Vec<_> = kept.iter().map(|k| k.path.clone()).collect();
        assert_eq!(rows, [theirs]);
    }

    /// The untouched path still writes (an `--overwrite` over an unchanged file replaces it), so the guard above
    /// is not a command that never writes.
    #[test]
    fn an_overwrite_target_that_did_not_change_is_replaced() {
        let d = tempfile::tempdir().unwrap();
        let dest = d.path().join("out").join("wall_uvmask.png");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, b"old").unwrap();
        assert_eq!(run(wall_run(d.path(), true)).unwrap(), 0);
        assert!(std::fs::read(&dest).unwrap().starts_with(b"\x89PNG"));
    }
}
