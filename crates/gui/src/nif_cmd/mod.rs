//! The NIF commands (`sdc nif`, Note KB): each walks its inputs, hands out one row per file and ends with a [`Done`].
//! No egui and no `AppModel`: the hidden program runs them without a project.
mod blocks;
mod bones;
mod clips;
mod collision;
mod convert;
mod dump;
mod export;
mod files;
pub mod npz;
mod out;
mod pose;
mod read;
mod render;
mod set;
mod shape;
mod sources;
mod textures;
#[cfg(feature = "physics")]
pub mod worn;

pub use blocks::{copy, move_blocks, new, node, order, remove};
pub use clips::{clips, set_clips};
pub use collision::collision;
pub use convert::convert;
pub use dump::dump;
use engine::api::CancelToken;
pub use engine::nif_wire as rows;
pub use engine::nif_wire::{
    CollisionRequest, Lookup, MoveRequest, NodeRequest, RenderRequest, SetRequest, ShapeRequest,
    WriteTo,
};
pub use export::export;
use files::{collect, one, Input};
use nif::edit::validate::validate;
use nif::header::Header;
use nif::model::read_model;
pub use render::render;
use rows::{Done, Row, SetState, Usage};
pub use set::set;
pub use shape::shape;
use sources::Sources;
use std::path::{Path, PathBuf};

/// Runs what `sdc nif` asked for. `cache` is the folder of the compiled shaders.
pub fn run(
    req: rows::NifRequest,
    cache: PathBuf,
    cancel: &CancelToken,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    use rows::NifCommand as C;
    let (at, to) = (&req.lookup, &req.to);
    match req.command {
        C::Info(i) => info(&i.paths, i.recursive, at, cancel, row),
        C::Check {
            inputs: i,
            textures,
        } => check_with(&i.paths, i.recursive, at, textures, cancel, row),
        C::Diff { old, new } => diff(&old, &new, at, row),
        C::Dump { file, block, full } => dump(&file, block, full, at, cancel, row),
        C::Set(set) => {
            let req = SetRequest {
                lookup: at.clone(),
                out: to.out.clone(),
                dry_run: to.dry_run,
                overwrite: to.overwrite,
                allow_errors: to.allow_errors,
                ..set
            };
            self::set(&req, cancel, row)
        }
        C::SetClips { file, from } => set_clips(&file, &from, at, to, row),
        C::Clips(i) => clips(&i.paths, i.recursive, at, to, cancel, row),
        C::Export(i) => export(&i.paths, i.recursive, at, to, cancel, row),
        C::Render(i, asked) => {
            let req = RenderRequest {
                lookup: at.clone(),
                cache,
                ..*asked
            };
            render(&i.paths, i.recursive, &req, to, cancel, row)
        }
        C::Convert { inputs, head_part } => {
            let (paths, below) = (&inputs.paths, inputs.recursive);
            convert(paths, below, at, head_part, to, cancel, row)
        }
        C::Remove { file, block } => remove(&file, block, at, to, row),
        C::Copy {
            from,
            block,
            into,
            under,
        } => copy(&from, block, &into, &under, at, to, row),
        C::New { file, kind, name } => new(&file, &kind, &name, to, row),
        C::Node { file, node: req } => node(&file, &req, at, to, row),
        C::Order {
            file,
            node,
            children,
        } => order(&file, &node, &children, at, to, row),
        C::Collision {
            file,
            collision: req,
        } => collision(&file, &req, at, to, row),
        C::Move { file, moves } => move_blocks(&file, &moves, at, to, row),
        C::Shape { file, shape: req } => shape(&file, &req, at, to, row),
    }
}

/// One [`Row::Info`] per file.
pub fn info(
    inputs: &[PathBuf],
    recursive: bool,
    lookup: &Lookup,
    cancel: &CancelToken,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    let sources = Sources::new(lookup)?;
    each(inputs, recursive, &sources, cancel, row, |_, path, b| {
        Ok(Row::Info(Box::new(read::info(path, b)?)))
    })
}

/// One [`Row::Check`] per file: the editor's warnings, what the geometry and the tree have wrong, the parts of the
/// file that don't read, and the bones that the skeleton has elsewhere (Note OW).
pub fn check(
    inputs: &[PathBuf],
    recursive: bool,
    lookup: &Lookup,
    cancel: &CancelToken,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    check_with(inputs, recursive, lookup, false, cancel, row)
}

/// [`check`]; with `textures` it also lists those that aren't found.
fn check_with(
    inputs: &[PathBuf],
    recursive: bool,
    lookup: &Lookup,
    textures: bool,
    cancel: &CancelToken,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    let mut errors = false;
    // Read once for the inputs, the textures and the skeletons: an MO2 instance takes a while.
    let sources = Sources::new(lookup)?;
    let mut bones = bones::Bones::default();
    let mut done = each(inputs, recursive, &sources, cancel, row, |file, path, b| {
        let m = read_model(b).map_err(|e| e.to_string())?;
        let mut said = validate(&m, None);
        let h = Header::parse(b).map_err(|e| e.to_string())?;
        said.extend(nif::edit::clips::check(&h, b, &m));
        let mut findings = read::findings(b, &m, &said);
        findings.extend(read::found_rows(b, &m, nif::check::check(b)));
        if textures {
            findings.extend(textures::missing(file, b, &sources));
        }
        errors |= findings.iter().any(|f| f.error);
        let (bones, note) = bones.check(file, b, &m, &sources, lookup)?;
        findings.extend(bones);
        let unfound = note.as_ref().is_some_and(|n| n.1);
        let notes = note.into_iter().map(|n| n.0).collect();
        Ok(Row::Check {
            path,
            findings,
            notes,
            unfound,
        })
    })?;
    if errors && done.exit_code == 0 {
        done.exit_code = 4;
    }
    Ok(done)
}

/// One [`Row::Diff`]. Differences are no failure.
pub fn diff(
    old: &Path,
    new: &Path,
    lookup: &Lookup,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    let sources = Sources::new(lookup)?;
    let (old, new) = (&one(old, &sources)?, &one(new, &sources)?);
    let shown = |f: &Input| f.path.display().to_string();
    let read = |f: &Input| {
        let b = f.read()?;
        // Read alone first, so that a file that fails is the one named.
        guarded(|| read_model(&b).map_err(|e| e.to_string()))?;
        Ok(b)
    };
    let failed = |f: &Input, why: String| Row::Failed {
        path: shown(f),
        why,
    };
    let out = match (read(old), read(new)) {
        (Err(why), _) => failed(old, why),
        (_, Err(why)) => failed(new, why),
        (Ok(x), Ok(y)) => match guarded(|| nif::diff::diff(&x, &y).map_err(|e| e.to_string())) {
            Ok(d) => read::diff(shown(old), shown(new), d),
            Err(why) => failed(new, why),
        },
    };
    let mut tally = Tally::default();
    tally.count(&out);
    tally.0.files = 2;
    row(out);
    Ok(tally.done())
}

/// Whether `asked` means the shape or node of this name and block: the name, or `#` and the number.
fn means(asked: &str, name: Option<&str>, block: u32) -> bool {
    let number = asked.strip_prefix('#').and_then(|n| n.parse().ok());
    number == Some(block) || name.is_some_and(|n| !n.is_empty() && n == asked)
}

/// The nodes of a file.
fn nodes(h: &nif::header::Header) -> impl Iterator<Item = u32> + '_ {
    let node = |i: &usize| nif::schema::is_a(h.kind(*i), "NiNode");
    (0..h.sizes.len()).filter(node).map(|i| i as u32)
}

struct Tally(Done);

impl Default for Tally {
    fn default() -> Tally {
        Tally(Done {
            exit_code: 0,
            files: 0,
            failed: 0,
            kept: 0,
            cancelled: false,
        })
    }
}

impl Tally {
    fn count(&mut self, row: &Row) {
        match row {
            Row::Set {
                state: SetState::Refused(_),
                ..
            }
            | Row::Blocks {
                state: SetState::Refused(_),
                ..
            }
            | Row::Convert {
                state: SetState::Refused(_),
                ..
            }
            | Row::Failed { .. } => self.0.failed += 1,
            Row::Set {
                state: SetState::Kept(_),
                ..
            }
            | Row::Blocks {
                state: SetState::Kept(_),
                ..
            }
            | Row::Export {
                state: SetState::Kept(_),
                ..
            }
            | Row::Clips {
                state: SetState::Kept(_),
                ..
            }
            | Row::Convert {
                state: SetState::Kept(_),
                ..
            } => self.0.kept += 1,
            _ => {}
        }
    }

    fn done(mut self) -> Done {
        let d = &mut self.0;
        d.exit_code = i32::from(d.failed + d.kept > 0 || d.cancelled);
        self.0
    }
}

/// A panic inside a NIF reader is that NIF's error, not the command's.
fn guarded<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|p| {
        let why = crate::worker::panic_text(p.as_ref());
        Err(format!("the NIF reader failed on this file: {why}"))
    })
}

/// `f` on the bytes of every file; its error is that file's [`Row::Failed`].
///
/// shortcut: one file at a time; share the files out over threads when a whole mod folder takes too long.
fn each(
    inputs: &[PathBuf],
    recursive: bool,
    sources: &Sources,
    cancel: &CancelToken,
    row: &mut dyn FnMut(Row),
    mut f: impl FnMut(&Input, String, &[u8]) -> Result<Row, String>,
) -> Result<Done, Usage> {
    let (files, failed) = collect(inputs, recursive, sources)?;
    let mut tally = Tally::default();
    for r in failed {
        tally.count(&r);
        row(r);
    }
    for file in files {
        if cancel.is_cancelled() {
            tally.0.cancelled = true;
            break;
        }
        let path = file.path.display().to_string();
        let r = guarded(|| f(&file, path.clone(), &file.read()?))
            .unwrap_or_else(|why| Row::Failed { path, why });
        tally.0.files += 1;
        tally.count(&r);
        row(r);
    }
    Ok(tally.done())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_reader_panic_keeps_its_text() {
        let why = super::guarded::<()>(|| panic!("index {} out of range", 3)).unwrap_err();
        assert_eq!(
            why,
            "the NIF reader failed on this file: index 3 out of range"
        );
    }
}
