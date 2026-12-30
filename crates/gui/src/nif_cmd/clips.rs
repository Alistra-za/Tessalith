//! `clips`: the clips of each NIF as JSON, and the way back of `set --clips` (Note KV).
use super::blocks::change;
use super::export::beside;
use super::out::usage;
use super::rows::{ClipRow, Done, Row, Usage, WriteTo};
use super::Lookup;
use engine::api::CancelToken;
use nif::clipfile::{self, ClipFile};
use nif::header::Header;
use nif::model::read_model;
use nif::text::label;
use std::path::{Path, PathBuf};

/// One [`Row::Clips`] per file, which becomes `<name>.clips.json` at the same place below the output folder.
pub fn clips(
    inputs: &[PathBuf],
    recursive: bool,
    lookup: &Lookup,
    to: &WriteTo,
    cancel: &CancelToken,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    let ext = "clips.json";
    beside(ext, (inputs, recursive), lookup, to, cancel, row, |b| {
        let h = Header::parse(b).map_err(|e| e.to_string())?;
        let m = read_model(b).map_err(|e| e.to_string())?;
        let file = clipfile::export(&h, b, &m)?;
        let clips = file.clips.iter().map(|c| ClipRow {
            name: c.name.clone(),
            tracks: c.tracks.len(),
            other_tracks: c.other_tracks,
        });
        let clips: Vec<ClipRow> = clips.collect();
        let notes = m.sequences.iter().filter_map(|s| {
            let why = s.bad_text_keys.as_deref()?;
            let name = label(s.name.as_deref().unwrap_or_default());
            Some(format!("\"{name}\": its text keys can't be read ({why})"))
        });
        let notes = notes.collect();
        let text = (!clips.is_empty()).then(|| text(&file)).transpose()?;
        let row = |path, out, state| Row::Clips {
            path,
            out,
            state,
            clips,
            notes,
        };
        Ok((text, row))
    })
}

/// A line for each clip, track and key. No string has these starts in it: a quote inside one has a `\` before it.
fn text(file: &ClipFile) -> Result<Vec<u8>, String> {
    let mut s = serde_json::to_string(file).map_err(|e| e.to_string())?;
    for (start, gap) in [("name", "  "), ("node", "    "), ("t", "      ")] {
        let start = format!("{{\"{start}\":");
        s = s.replace(&start, &format!("\n{gap}{start}"));
    }
    Ok((s + "\n").into_bytes())
}

/// `file` with the clips of the JSON `from`; what that doesn't name stays. One [`Row::Blocks`].
pub fn set_clips(
    file: &Path,
    from: &Path,
    lookup: &Lookup,
    to: &WriteTo,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    let shown = from.display();
    let b = std::fs::read(from).or_else(|e| usage(format!("{shown}: {e}")))?;
    // Windows' own editors may put this mark in front.
    let b = b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b);
    let clips: ClipFile = serde_json::from_slice(b).or_else(|e| usage(format!("{shown}: {e}")))?;
    change(&[file], None, lookup, to, row, |b| {
        nif::edit::clips::apply(&b[0], &clips)
    })
}
