//! `remove` and `copy`: whole blocks out of a NIF, or from one into another (Note KC).
use super::files::{one, Input};
use super::out::{kept, no_clash, real_output, usage, write, WriteTo};
use super::rows::{Done, Finding, Row, SetState, Usage};
use super::sources::Sources;
use super::{guarded, read, Lookup, Tally};
use nif::blocks::{Changed, Note, Refused};
use nif::edit::validate::validate;
use nif::header::Header;
use nif::model::read_model;
use std::path::Path;

/// `file` without `block` and what only it used. One [`Row::Blocks`].
pub fn remove(
    file: &Path,
    block: u32,
    lookup: &Lookup,
    to: &WriteTo,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    change(&[file], block, lookup, to, row, |b| {
        nif::blocks::remove(&b[0], block)
    })
}

/// `into` with `block` of `from` and all it uses, under the node `under`: its name, or `#` and its block number. The
/// new file has the name of `into`. One [`Row::Blocks`].
pub fn copy(
    from: &Path,
    block: u32,
    into: &Path,
    under: &str,
    lookup: &Lookup,
    to: &WriteTo,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    let under = nif::text::win1252(under).or_else(usage)?;
    change(&[from, into], block, lookup, to, row, |b| {
        nif::blocks::copy(&b[0], block, &b[1], &under)
    })
}

/// `f` on the bytes of `inputs`; the first has `block`, the last is the one that changes.
fn change(
    inputs: &[&Path],
    block: u32,
    lookup: &Lookup,
    to: &WriteTo,
    row: &mut dyn FnMut(Row),
    f: impl FnOnce(&[Vec<u8>]) -> Result<Changed, Refused>,
) -> Result<Done, Usage> {
    let sources = Sources::new(lookup)?;
    let files = inputs.iter().map(|p| one(p, &sources));
    let files = files.collect::<Result<Vec<_>, _>>()?;
    let out = real_output(&to.out, &[])?;
    let last = files.len() - 1;
    no_clash(&to.out, &out, &files[last..], &files, &sources)?;

    let mut tally = Tally::default();
    tally.0.files = 1;
    let mut end = |r: Row| {
        tally.count(&r);
        row(r);
        Ok(std::mem::take(&mut tally).done())
    };
    let failed = |f: &Input, why: String| Row::Failed {
        path: f.path.display().to_string(),
        why,
    };
    let dest = out.join(&files[last].rel);
    // Looked at before the files are read, so that one that appears or changes meanwhile is kept.
    let kept = kept(&out, &dest, to.overwrite);
    let mut bytes = vec![];
    for (i, f) in files.iter().enumerate() {
        let b = f.read();
        if let (0, Ok(Ok(h))) = (i, b.as_ref().map(|b| Header::parse(b))) {
            in_range(&f.path, &h, block)?;
        }
        let good = b.and_then(|b| {
            guarded(|| read_model(&b).map_err(|e| e.to_string()))?;
            Ok(b)
        });
        match good {
            Ok(b) => bytes.push(b),
            Err(why) => return end(failed(f, why)),
        }
    }
    let kept = match kept {
        Ok(k) => k,
        Err(why) => return end(failed(&files[last], why)),
    };
    let result = guarded(|| {
        let (c, refused) = match f(&bytes) {
            Ok(c) => (c, None),
            Err(e) => (Changed::default(), Some(why(&files, &e))),
        };
        let (state, findings) = match refused {
            Some(why) => (SetState::Refused(why), vec![]),
            None => {
                let findings = more_errors(&bytes[last], &c.bytes)?;
                let state = match unreadable(&c.bytes)? {
                    Some(why) => SetState::Refused(why),
                    None => write(to, &dest, kept, &c.bytes, !findings.is_empty())?,
                };
                (state, findings)
            }
        };
        Ok(Row::Blocks {
            path: files[last].path.display().to_string(),
            out: to.out.join(&files[last].rel).display().to_string(),
            state,
            removed: c.removed,
            added: c.added,
            notes: c.notes.iter().map(note).collect(),
            findings,
        })
    });
    end(result.unwrap_or_else(|why| failed(&files[last], why)))
}

/// A block number the file doesn't have can't start a command.
pub(super) fn in_range(file: &Path, h: &Header, block: u32) -> Result<(), Usage> {
    match h.sizes.len() {
        n if (block as usize) < n => Ok(()),
        0 => usage(format!("{}: the file has no blocks", file.display())),
        n => usage(format!(
            "{}: there is no block {block}; the last one is {}",
            file.display(),
            n - 1
        )),
    }
}

fn why(inputs: &[Input], e: &Refused) -> String {
    match e {
        // `copy` reads two files.
        Refused::RawBlock { into, .. } => {
            let file = &inputs[if *into { inputs.len() - 1 } else { 0 }];
            format!("{}: {e}", file.path.display())
        }
        e => e.to_string(),
    }
}

fn note(n: &Note) -> String {
    match n {
        Note::Index3d { shape, was, now } => format!(
            "{shape}: its 3D index was {was} and is {now}; a plugin's alternate textures name a shape by it"
        ),
        Note::NameTwice(name) => twice(name),
    }
}

pub(super) fn twice(name: &str) -> String {
    format!("{name}: more than one block has this name now")
}

/// The first block of a changed file that can't be read. There is none unless this code has a bug.
fn unreadable(b: &[u8]) -> Result<Option<String>, String> {
    let h = Header::parse(b).map_err(|e| e.to_string())?;
    let bad = (0..h.sizes.len()).find_map(|i| Some((i, nif::schema::links(&h, b, i).err()?)));
    Ok(bad.map(|(i, e)| format!("block {i} of the changed file can't be read: {e}")))
}

/// The errors that occur more often than in the source. Compared by text without its numbers, because blocks have other
/// numbers now.
fn more_errors(old: &[u8], new: &[u8]) -> Result<Vec<Finding>, String> {
    let errors = |b: &[u8]| {
        let m = read_model(b).map_err(|e| e.to_string())?;
        let mut f = read::findings(b, &m, &validate(&m, None));
        f.retain(|f| f.error);
        Ok::<_, String>(f)
    };
    let key = |f: &Finding| f.text.replace(|c: char| c.is_ascii_digit(), "");
    let old: Vec<String> = errors(old)?.iter().map(key).collect();
    let mut new = errors(new)?;
    let keys: Vec<String> = new.iter().map(key).collect();
    let count = |v: &[String], k: &String| v.iter().filter(|x| *x == k).count();
    new.retain(|f| {
        let k = key(f);
        count(&keys, &k) > count(&old, &k)
    });
    Ok(new)
}
