//! Edit the mip chain in a copy of each finished DDS (Note XC).
use crate::dilate::{Batch, Edit, EditResult, Report};
use crate::files::{dds_inputs, image_dest, stem_of};
use crate::not_written::{print, OVERWRITE_HINT};
use clap::{Args, Subcommand, ValueEnum};
use engine::api::EngineError;
use engine::dds::{read_dds_header, DDS_HEADER_MAX};
use engine::mip_edit::{self, Alpha, Content, Options};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Subcommand)]
pub enum Mip {
    /// Drop larger levels until the DDS fits. The file must already hold that size.
    #[command(
        after_help = "Example  sdc mip resize textures --recursive --max 1024 --out smaller"
    )]
    Resize {
        #[command(flatten)]
        files: Files,
        /// Maximum length of the longer side in pixels (at least 1).
        #[arg(long, value_name = "pixels", value_parser = clap::value_parser!(u32).range(1..))]
        max: u32,
    },
    /// Build missing levels from the smallest one in the DDS.
    #[command(after_help = "Example  sdc mip add leaves.dds --kind colour --alpha cutout")]
    Add(Build),
    /// Keep level 0 and rebuild all smaller levels.
    #[command(after_help = "Example  sdc mip replace rock_n.dds --kind normal")]
    Replace(Build),
}

#[derive(Args)]
pub struct Files {
    /// DDS files, folders or patterns with * and ? within a name.
    #[arg(required = true, value_name = "PATTERN")]
    patterns: Vec<String>,
    /// Include subfolders. Skip resized and mips folders below the pattern.
    #[arg(long)]
    recursive: bool,
    /// Keep folders below the folder you name. For a glob, start before the first wildcard.
    /// Skip this output tree when searching from outside it, even through folder links.
    /// Refuse .. after a wildcard and links in the folders below --out.
    /// By default write beside each input in resized (resize) or mips (add and replace).
    #[arg(long, value_name = "dir")]
    out: Option<PathBuf>,
    /// Replace existing outputs. Inputs are always protected.
    #[arg(long)]
    overwrite: bool,
    /// Show the sizes and mip counts without writing files.
    #[arg(long)]
    dry_run: bool,
}

#[derive(Args)]
pub struct Build {
    #[command(flatten)]
    files: Files,
    /// What the pixels hold. Use msn for model-space normals and data for masks.
    /// Only resize accepts DXT2, DXT4 and DX10 files marked premultiplied.
    #[arg(long, value_enum)]
    kind: Kind,
    /// For colour only. Required when building mips if alpha is below 255 or NaN
    /// at level 0 or, for add, at the smallest existing level.
    /// Use data for a mask or gloss. It averages alpha separately and includes
    /// colour at zero alpha. BC1 rounds to opaque at 128 and transparent black
    /// below it. BC2 rounds to the nearest four-bit value.
    #[arg(long, value_enum)]
    alpha: Option<AlphaArg>,
    /// For cutout only. Alpha above this value passes (default 127).
    #[arg(long)]
    threshold: Option<u8>,
    /// Compression search effort (fast, default or max).
    #[arg(long, default_value = "max", value_parser = mip_edit::parse_effort)]
    effort: engine::config::Effort,
}

#[derive(Clone, Copy, ValueEnum)]
enum Kind {
    Colour,
    Normal,
    Msn,
    Data,
}

#[derive(Clone, Copy, ValueEnum)]
enum AlphaArg {
    Opaque,
    Blend,
    Cutout,
    Data,
}

impl Build {
    /// None means the file must prove its colour is opaque.
    fn content(&self) -> Result<Option<Content>, EngineError> {
        if self.alpha.is_some() && !matches!(self.kind, Kind::Colour) {
            return Err(EngineError::Usage("--alpha needs --kind colour".into()));
        }
        if self.threshold.is_some() && !matches!(self.alpha, Some(AlphaArg::Cutout)) {
            return Err(EngineError::Usage(
                "--threshold needs --alpha cutout".into(),
            ));
        }
        Ok(match self.kind {
            Kind::Colour => self.alpha.map(|alpha| {
                Content::Colour(match alpha {
                    AlphaArg::Opaque => Alpha::Opaque,
                    AlphaArg::Blend => Alpha::Blend,
                    AlphaArg::Data => Alpha::Data,
                    AlphaArg::Cutout => Alpha::Cutout {
                        threshold: self.threshold.unwrap_or(127),
                    },
                })
            }),
            Kind::Normal => Some(Content::Normal),
            Kind::Msn => Some(Content::ModelSpaceNormal),
            Kind::Data => Some(Content::Linear),
        })
    }
}

pub fn run(command: Mip) -> Result<i32, EngineError> {
    let (files, folder, content) = match &command {
        Mip::Resize { files, .. } => (files, "resized", None),
        Mip::Add(b) | Mip::Replace(b) => (&b.files, "mips", b.content()?),
    };
    let sources = dds_inputs(
        &files.patterns,
        files.recursive,
        &["resized", "mips"],
        files.out.as_deref(),
    )?;
    // An unresolved input could depend on a path an earlier edit creates.
    let serial = sources.unread.is_some();
    let mut batch = Batch::new(
        files.overwrite,
        sources.inputs,
        sources.unread,
        sources.code,
    );
    let mut pending = sources
        .found
        .into_iter()
        .map(|(src, root)| Job::new(src, root, &command, content))
        .peekable();
    let mut group = Group::default();
    while pending.len() > 0 {
        let work = |job| edit(&command, content, files, folder, job, &batch);
        if serial || pending.len() == 1 {
            let result = work(pending.next().unwrap());
            batch.report(result);
            continue;
        }
        group.fill(&mut pending, files, folder);
        let results = std::thread::scope(|scope| {
            let mut jobs = group.jobs.drain(..);
            let first = jobs.next().unwrap();
            let workers: Vec<_> = jobs.map(|job| scope.spawn(move || work(job))).collect();
            let mut results = Vec::with_capacity(workers.len() + 1);
            results.push(work(first));
            results.extend(workers.into_iter().map(|w| w.join().unwrap()));
            results
        });
        for result in results {
            batch.report(result);
        }
    }
    let (code, kept) = batch.finish();
    print(&kept, OVERWRITE_HINT);
    Ok(code)
}

const MAX_FILES: usize = 4;
const MEMORY: u64 = 1024 * 1024 * 1024;

struct Job {
    src: PathBuf,
    root: PathBuf,
    estimate: u64,
}

impl Job {
    fn new(src: PathBuf, root: PathBuf, command: &Mip, content: Option<Content>) -> Self {
        // If the probe fails, run alone and let the worker report any read error.
        let estimate = estimate(&src, command, content).unwrap_or(u64::MAX);
        Self {
            src,
            root,
            estimate,
        }
    }
}

impl Files {
    fn dest(&self, src: &Path, root: &Path, folder: &str) -> Result<PathBuf, (i32, String)> {
        let stem = stem_of(src).map_err(|e| (1, e))?;
        image_dest(
            src,
            root,
            self.out.as_deref(),
            folder,
            &format!("{stem}.dds"),
        )
        .map_err(|e| (1, format!("{}: {e}", src.display())))
    }
}

// The file may change while queued. Only the memory estimate survives this probe.
fn estimate(src: &Path, command: &Mip, content: Option<Content>) -> Option<u64> {
    let mut file = File::open(src).ok()?;
    let len = file.metadata().ok()?.len();
    let buffers = len.saturating_mul(2);
    if matches!(command, Mip::Resize { .. }) {
        return Some(buffers);
    }
    let mut header = [0; DDS_HEADER_MAX];
    let head = &mut header[..len.min(DDS_HEADER_MAX as u64) as usize];
    file.read_exact(head).ok()?;
    let dds = read_dds_header(head, len).ok()?;
    let &(w, h, _) = if matches!(command, Mip::Add(_)) {
        dds.levels.last()?
    } else {
        dds.levels.first()?
    };
    // A 4K BC7 measured 163 MiB in strips. Allow 192 MiB including
    // both DDS buffers, and budget for a full float image and scratch
    // when the dimensions or a possible transparent fill require it.
    let fill = matches!(
        content,
        Some(Content::Colour(Alpha::Blend | Alpha::Cutout { .. }))
    );
    let per_pixel = if fill || !w.is_multiple_of(2) || !h.is_multiple_of(2) || h <= 16 {
        40
    } else {
        10
    };
    Some(buffers.saturating_add((u64::from(w) * u64::from(h)).saturating_mul(per_pixel)))
}

#[derive(Default)]
struct Group {
    jobs: Vec<Job>,
    bytes: u64,
    keys: Vec<String>,
}

impl Group {
    fn fill(
        &mut self,
        pending: &mut std::iter::Peekable<impl Iterator<Item = Job>>,
        files: &Files,
        folder: &str,
    ) {
        self.keys.clear();
        self.bytes = 0;
        while self.jobs.len() < MAX_FILES {
            let Some(job) = pending.next_if(|job| self.admit(job, files, folder)) else {
                break;
            };
            self.jobs.push(job);
        }
    }

    fn admit(&mut self, job: &Job, files: &Files, folder: &str) -> bool {
        let total = self.bytes.saturating_add(job.estimate);
        if !self.jobs.is_empty() && total > MEMORY {
            return false;
        }
        // Only a scheduling hint. Run all guards again after the read and
        // XC3's alpha check. A short name may first exist after another write.
        let start = self.keys.len();
        if let Ok(path) = files.dest(&job.src, &job.root, folder) {
            // A dangling link can start resolving when another job writes.
            if !path.is_symlink() {
                self.keys.extend(crate::not_written::keys(&path));
            }
        }
        let (old, new) = self.keys.split_at(start);
        let alone = new.is_empty() || new.iter().any(|k| k.contains('~'));
        if !self.jobs.is_empty()
            && (alone || new.iter().any(|a| old.iter().any(|b| overlaps(a, b))))
        {
            return false;
        }
        self.bytes = if alone { u64::MAX } else { total };
        true
    }
}

fn overlaps(a: &str, b: &str) -> bool {
    let (short, long) = if a.len() < b.len() { (a, b) } else { (b, a) };
    long.strip_prefix(short)
        .is_some_and(|tail| tail.is_empty() || tail.starts_with('/'))
}

fn edit(
    command: &Mip,
    content: Option<Content>,
    files: &Files,
    folder: &str,
    job: Job,
    batch: &Batch,
) -> EditResult {
    let src = &job.src;
    let fail = |e: String| (1, format!("{}: {e}", src.display()));
    let bytes = std::fs::read(src).map_err(|e| fail(e.to_string()))?;
    let dds = read_dds_header(&bytes, bytes.len() as u64).map_err(|e| fail(e.to_string()))?;
    let old = dds.levels.len();
    let (drop, count, unchanged) = match command {
        Mip::Resize { max, .. } => {
            let n = mip_edit::levels_to_drop(&dds, *max).map_err(|e| fail(e.to_string()))?;
            (n, old - n, (n == 0).then_some("already fits"))
        }
        Mip::Add(_) | Mip::Replace(_) => {
            let missing = mip_edit::levels_to_add(&dds).map_err(|e| fail(e.to_string()))?;
            let full = old + missing;
            let done = full == 1 || (missing == 0 && matches!(command, Mip::Add(_)));
            (0, full, done.then_some("already complete"))
        }
    };
    let (w, h, _) = dds.levels[drop];
    let unit = |n| if n == 1 { "mip" } else { "mips" };
    let sizes = format!(
        "{}x{} ({old} {}) -> {w}x{h} ({count} {})",
        dds.width,
        dds.height,
        unit(old),
        unit(count)
    );
    // A no-op has no output to claim, even if an earlier run wrote one here.
    if let Some(reason) = unchanged {
        return Ok(Report::Line(format!(
            "{}: {sizes}, {reason}",
            src.display()
        )));
    }
    // XC3 asks before destination checks, including on a preview. Retain the
    // first box so a successful check need not decode the same pixels again.
    let prepared = match command {
        Mip::Add(b) | Mip::Replace(b)
            if content.is_none() && engine::dds_report::carries_alpha(dds.format) =>
        {
            let rebuild = matches!(command, Mip::Replace(_));
            if files.dry_run {
                mip_edit::check_opaque(&bytes, rebuild).map_err(|e| fail(e.to_string()))?;
                None
            } else {
                Some(
                    mip_edit::prepare_opaque(&bytes, rebuild, Options::new(b.effort))
                        .map_err(|e| fail(e.to_string()))?,
                )
            }
        }
        _ => None,
    };
    let dest = files.dest(src, &job.root, folder)?;
    batch.try_one(src, &dest, || {
        let line = format!("{}: {sizes} -> {}", src.display(), dest.display());
        if files.dry_run {
            return Ok(Edit::Preview(line));
        }
        let content = content.unwrap_or(Content::Colour(Alpha::Opaque));
        let output = if let Some(edit) = prepared {
            edit.finish()
        } else {
            match command {
                Mip::Resize { max, .. } => mip_edit::resize(&bytes, *max),
                Mip::Add(b) => mip_edit::add(&bytes, content, Options::new(b.effort)),
                Mip::Replace(b) => mip_edit::replace(&bytes, content, Options::new(b.effort)),
            }
        }
        .map_err(|e| (1, format!("{}: {e}", src.display())))?;
        Ok(Edit::Write(output, line))
    })
}

#[cfg(test)]
#[test]
fn file_link_resolved_inside_out_stays_protected() {
    use engine::dds::{dds_bytes, DdsDesc, Format, ResolvedHeader};
    use std::fs;
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let out = root.join("out");
    fs::create_dir(&out).unwrap();
    let make = |v| {
        dds_bytes(
            &DdsDesc {
                width: 8,
                height: 8,
                format: Format::Rgba8,
                srgb: false,
                header: ResolvedHeader::Dx10,
            },
            &[vec![v; 256], vec![v; 64]],
        )
        .unwrap()
    };
    let target = out.join("rock.dds");
    let alias = root.join("alias.dds");
    let original = make(42);
    fs::write(&target, &original).unwrap();
    fs::write(root.join("rock.dds"), make(210)).unwrap();
    if let Err(e) = std::os::windows::fs::symlink_file(&target, &alias) {
        assert_eq!(e.raw_os_error(), Some(1314), "{e}");
        // Without the symlink privilege, share the bytes with a hard link and
        // supply the path that canonicalize would return for a symlink.
        fs::hard_link(&target, &alias).unwrap();
        crate::files::hook::FILE_LINK.set(Some((alias, target.clone())));
    }
    let code = run(Mip::Resize {
        max: 4,
        files: Files {
            patterns: vec![root.to_string_lossy().into_owned()],
            recursive: false,
            out: Some(out.clone()),
            overwrite: true,
            dry_run: false,
        },
    })
    .unwrap();
    assert_eq!(fs::read(&target).unwrap(), original);
    assert_eq!(code, 1);
    assert_eq!(
        fs::read(out.join("alias.dds")).unwrap(),
        mip_edit::resize(&original, 4).unwrap()
    );
}

#[cfg(test)]
fn check_rewritten_input(width: u32, height: u32) {
    use engine::config::Effort;
    use engine::dds::{dds_bytes, DdsDesc, Format, ResolvedHeader};
    use std::fs;

    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("stone.dds");
    let command = Mip::Add(Build {
        files: Files {
            patterns: vec![],
            recursive: false,
            out: None,
            overwrite: false,
            dry_run: false,
        },
        kind: Kind::Data,
        alpha: None,
        threshold: None,
        effort: Effort::Fast,
    });
    let Mip::Add(build) = &command else {
        unreachable!()
    };
    let content = Content::Linear;
    // A 148-byte probe of a legacy file includes the first 20 bytes of pixels.
    let texture = |width, height, pixel: [u8; 4]| {
        dds_bytes(
            &DdsDesc {
                width,
                height,
                format: Format::Rgba8,
                srgb: false,
                header: ResolvedHeader::Legacy,
            },
            &[pixel.repeat((width * height) as usize)],
        )
        .unwrap()
    };
    fs::write(&src, texture(8, 4, [12, 76, 140, 255])).unwrap();
    let job = Job::new(src.clone(), d.path().to_path_buf(), &command, Some(content));
    let replacement = texture(width, height, [239, 8, 93, 67]);
    fs::write(&src, &replacement).unwrap();
    let batch = Batch::new(false, [src].into(), None, 0);
    edit(&command, Some(content), &build.files, "mips", job, &batch).unwrap();
    let expected = mip_edit::add(&replacement, content, Options::new(Effort::Fast)).unwrap();
    assert_eq!(fs::read(d.path().join("mips/stone.dds")).unwrap(), expected);
}

#[test]
fn rewritten_input_same_length() {
    check_rewritten_input(4, 8);
    check_rewritten_input(8, 4);
}

#[test]
fn rewritten_input_longer() {
    check_rewritten_input(8, 8);
}

#[test]
fn rewritten_input_shorter() {
    check_rewritten_input(4, 4);
}

#[test]
fn groups_stop_at_the_file_memory_and_output_limits() {
    let files = Files {
        patterns: Vec::new(),
        recursive: true,
        out: Some("out".into()),
        overwrite: true,
        dry_run: false,
    };
    let sizes = |items: &[(&str, u64)]| {
        let mut pending = items
            .iter()
            .map(|&(name, estimate)| Job {
                src: Path::new("src").join(name),
                root: "src".into(),
                estimate,
            })
            .peekable();
        let mut group = Group::default();
        let mut sizes = Vec::new();
        while pending.len() > 0 {
            group.fill(&mut pending, &files, "mips");
            sizes.push(group.jobs.len());
            group.jobs.clear();
        }
        sizes
    };
    assert_eq!(
        sizes(&[
            ("a.dds", 1),
            ("b.dds", 1),
            ("c.dds", 1),
            ("d.dds", 1),
            ("e.dds", 1)
        ]),
        [4, 1]
    );
    assert_eq!(
        sizes(&[
            ("a.dds", MEMORY - 1),
            ("b.dds", 1),
            ("c.dds", 1),
            ("d.dds", u64::MAX),
            ("e.dds", 1)
        ]),
        [2, 1, 1, 1]
    );
    assert_eq!(
        sizes(&[
            ("a.dds", 1),
            ("A.dds", 1),
            ("a.dds/b.dds", 1),
            ("a.dds2.dds", 1)
        ]),
        [1, 1, 2]
    );
}
