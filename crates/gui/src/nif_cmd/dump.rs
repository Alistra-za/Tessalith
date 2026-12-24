//! `dump`: every field of every block (Note KC).
use super::blocks::in_range;
use super::files::collect;
use super::rows::{Done, DumpField, Row, Usage};
use super::{guarded, named_files, Tally};
use engine::api::CancelToken;
use nif::header::Header;
use nif::schema::{read, Node, Value};
use nif::text::lossy;
use std::path::Path;

/// Elements shown of an array, unless all are asked for.
const FIRST: usize = 32;

/// One [`Row::Block`] per block, or only for `block`. A block that can't be read is a row with the reason.
pub fn dump(
    file: &Path,
    block: Option<u32>,
    full: bool,
    cancel: &CancelToken,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    named_files(&[file])?;
    collect(&[file.to_path_buf()], false)?;
    let path = file.display().to_string();
    let mut tally = Tally::default();
    tally.0.files = 1;
    let head = guarded(|| {
        let b = std::fs::read(file).map_err(|e| e.to_string())?;
        let h = Header::parse(&b).map_err(|e| e.to_string())?;
        h.check_file_length(&b).map_err(|e| e.to_string())?;
        Ok((b, h))
    });
    let (b, h) = match head {
        Ok(x) => x,
        Err(why) => {
            let r = Row::Failed { path, why };
            tally.count(&r);
            row(r);
            return Ok(tally.done());
        }
    };
    if let Some(n) = block {
        in_range(file, &h, n)?;
    }
    let max = if full { usize::MAX } else { FIRST };
    let one = block.map(|n| n as usize);
    for i in (0..h.sizes.len()).filter(|i| one.is_none_or(|n| n == *i)) {
        if cancel.is_cancelled() {
            tally.0.cancelled = true;
            break;
        }
        let nodes = guarded(|| read(&h, &b, i, max).map_err(|e| e.to_string()));
        let (raw, fields) = match nodes {
            Ok(v) => (None, v.into_iter().map(|n| field(&h, n)).collect()),
            Err(why) => (Some(why), vec![]),
        };
        row(Row::Block {
            path: path.clone(),
            block: i as u32,
            kind: lossy(h.kind(i)),
            raw,
            fields,
        });
    }
    Ok(tally.done())
}

fn field(h: &Header, n: Node) -> DumpField {
    let at = n.at as u32;
    let (value, len, fields) = match n.value {
        Value::Struct(v) => (None, None, v.into_iter().map(|n| field(h, n)).collect()),
        Value::Array { len, items } => {
            let items = items.into_iter().map(|n| field(h, n)).collect();
            (None, Some(len as u32), items)
        }
        Value::Bytes(b) => (Some(lossy(&b)), Some(b.len() as u32), vec![]),
        Value::Bitfield { raw, members } => {
            let part = |(name, v): (&str, Value)| DumpField {
                name: name.to_string(),
                kind: String::new(),
                at,
                value: plain(h, &v),
                len: None,
                fields: vec![],
            };
            let parts = members.into_iter().map(part).collect();
            (Some(raw.to_string()), None, parts)
        }
        v => (plain(h, &v), None, vec![]),
    };
    DumpField {
        name: n.name.to_string(),
        kind: n.ty.to_string(),
        at,
        value,
        len,
        fields,
    }
}

fn plain(h: &Header, v: &Value) -> Option<String> {
    Some(match v {
        Value::Int(v) => v.to_string(),
        Value::Uint(v) => v.to_string(),
        Value::Float(v) => v.to_string(),
        Value::Ref { to, .. } => {
            let to = usize::try_from(*to).ok()?;
            format!("{to} ({})", lossy(h.kind(to)))
        }
        Value::Str(i) => lossy(h.string(*i)?),
        Value::Named { raw, names } => match names.is_empty() {
            true => raw.to_string(),
            false => format!("{raw} ({})", names.join(", ")),
        },
        Value::Bytes(_) | Value::Bitfield { .. } | Value::Struct(_) | Value::Array { .. } => {
            return None
        }
    })
}
