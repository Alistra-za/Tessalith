//! Edit the mip chain in a copy of each finished DDS (Note XC).
use crate::dilate::{Batch, Edit};
use crate::files::{dds_inputs, image_dest, stem_of};
use crate::not_written::{print, OVERWRITE_HINT};
use clap::{Args, Subcommand, ValueEnum};
use engine::api::EngineError;
use engine::dds::{read_dds_header, DdsFile};
use engine::decode::decode_input_level_rgba;
use engine::mip_edit::{self, Alpha, Content};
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
    let mut batch = Batch::new(
        files.overwrite,
        sources.inputs,
        sources.unread,
        sources.code,
    );
    for (src, root) in sources.found {
        if let Err(e) = edit(&command, content, files, &src, &root, folder, &mut batch) {
            batch.error(1, format!("{}: {e}", src.display()));
        }
    }
    let (code, kept) = batch.finish();
    print(&kept, OVERWRITE_HINT);
    Ok(code)
}

// Whole block rows keep the decoder's edge clipping and bound the scratch space
// even when add only needs the last few pixels of a large DDS.
fn require_opaque(dds: &DdsFile, bytes: &[u8], level: usize) -> Result<(), String> {
    if !engine::dds_report::carries_alpha(dds.format) {
        return Ok(());
    }
    let (width, mut remaining, ref range) = dds.levels[level];
    let data = &bytes[dds.payload_offset()..][range.clone()];
    for rows in data.chunks(dds.format.level_size(width, 64)) {
        let h = remaining.min(64);
        let px = decode_input_level_rgba(dds.format, width, h, rows).map_err(|e| e.to_string())?;
        if let Some(p) = px.iter().find(|p| p[3].is_nan() || p[3] < 1.0) {
            let found = if p[3].is_nan() {
                "NaN alpha"
            } else {
                "alpha below 255"
            };
            return Err(format!(
                "level {level} has {found}. Choose --alpha opaque to discard alpha, --alpha blend for smooth transparency, --alpha cutout for holes or --alpha data for a mask or gloss"
            ));
        }
        remaining -= h;
    }
    Ok(())
}

fn edit(
    command: &Mip,
    content: Option<Content>,
    files: &Files,
    src: &Path,
    root: &Path,
    folder: &str,
    batch: &mut Batch,
) -> Result<(), String> {
    let bytes = std::fs::read(src).map_err(|e| e.to_string())?;
    let dds = read_dds_header(&bytes, bytes.len() as u64).map_err(|e| e.to_string())?;
    let old = dds.levels.len();
    let (drop, count, unchanged) = match command {
        Mip::Resize { max, .. } => {
            let n = mip_edit::levels_to_drop(&dds, *max).map_err(|e| e.to_string())?;
            (n, old - n, (n == 0).then_some("already fits"))
        }
        Mip::Add(_) | Mip::Replace(_) => {
            let missing = mip_edit::levels_to_add(&dds).map_err(|e| e.to_string())?;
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
        out!("{}: {sizes}, {reason}", src.display());
        return Ok(());
    }
    if content.is_none() && !matches!(command, Mip::Resize { .. }) {
        require_opaque(&dds, &bytes, 0)?;
        if matches!(command, Mip::Add(_)) && old > 1 {
            require_opaque(&dds, &bytes, old - 1)?;
        }
    }
    let name = match stem_of(src) {
        Ok(stem) => format!("{stem}.dds"),
        Err(e) => {
            batch.error(1, e);
            return Ok(());
        }
    };
    let dest = image_dest(src, root, files.out.as_deref(), folder, &name)?;
    batch.one(src, &dest, || {
        let line = format!("{}: {sizes} -> {}", src.display(), dest.display());
        if files.dry_run {
            return Ok(Edit::Preview(line));
        }
        let content = content.unwrap_or(Content::Colour(Alpha::Opaque));
        let output = match command {
            Mip::Resize { max, .. } => mip_edit::resize(&bytes, *max),
            Mip::Add(_) => mip_edit::add(&bytes, content),
            Mip::Replace(_) => mip_edit::replace(&bytes, content),
        }
        .map_err(|e| (1, format!("{}: {e}", src.display())))?;
        Ok(Edit::Write(output, line))
    });
    Ok(())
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
