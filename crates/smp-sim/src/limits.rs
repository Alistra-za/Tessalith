//! How much a file may ask of the physics, all in one place. A limit refuses with a message; it never cuts a file short.
//! Each stands far above what mods have: behind it is the largest found in a list of 2,005 mods (loose files, 2026-12-31).

use crate::pattern::LINE;
use std::io::Read;
use std::path::Path;

/// A skeleton's .nif or .hkx. 2,927,050 and 162,736.
pub const ACTOR_BYTES: usize = 64 << 20;
/// A physics file, and the shared pattern files together. 261,655.
pub const XML_BYTES: usize = 4 << 20;
/// A physics file with its patterns written out. 11,447.
pub const WRITTEN_BYTES: usize = 16 << 20;
/// Each `<`, so tags and comments. 6,976.
pub const XML_TAGS: usize = 200_000;
/// The XML readers and the walks over them call themselves. 5.
pub const XML_DEPTH: usize = 64;
/// Of one element, and the params of one pattern. 4.
pub const ATTRIBUTES: usize = 64;
/// Bytes and rounds that writing the patterns out may take. No file of the list repeats anything.
pub const PATTERN_WORK: usize = 10_000_000;
/// A value with its `${...}` filled in.
pub const PATTERN_VALUE: usize = 64 << 10;
/// Of one skinned shape. Two that touch take this squared times 64 bytes. 126.
pub const SHAPE_BONES: usize = 1024;
/// Collision shapes of a physics file. 20.
pub const SHAPES: usize = 256;
/// 596.
pub const BONES: usize = 10_000;
/// 481.
pub const JOINTS: usize = 10_000;
/// Of all collision shapes of a file. 79,302.
pub const POINTS: usize = 500_000;
/// Of all collision shapes of a file. 89,012.
pub const TRIANGLES: usize = 500_000;
/// Of all skinned shapes of a mesh. 166,847.
pub const MESH_POINTS: usize = 2_000_000;

/// The file's bytes, if it has no more than `most`: asked of the open file, and read no further should it grow.
pub fn read(path: &Path, most: usize) -> Result<Vec<u8>, String> {
    let told = |e: std::io::Error| e.to_string();
    let large = || format!("it is larger than {} MB", most >> 20);
    let file = std::fs::File::open(path).map_err(told)?;
    if file.metadata().map_err(told)?.len() > most as u64 {
        return Err(large());
    }
    let mut bytes = vec![];
    file.take(most as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(told)?;
    if bytes.len() > most {
        return Err(large());
    }
    Ok(bytes)
}

/// Looks over `text` before a reader does that calls itself for every level.
pub fn xml(text: &str, most_bytes: usize) -> Result<(), String> {
    if text.len() > most_bytes {
        return Err(format!("it is larger than {} MB", most_bytes >> 20));
    }
    let (mut depth, mut tags, mut namespaces, mut rest) = (0usize, 0, 0, text);
    while let Some(at) = rest.find('<') {
        rest = &rest[at..];
        tags += 1;
        if tags > XML_TAGS {
            return Err(format!("it has more than {XML_TAGS} tags and comments"));
        }
        let skip = |open: &str, close: &str| {
            let inside = rest.strip_prefix(open)?;
            Some(
                inside
                    .find(close)
                    .map_or("", |n| &inside[n + close.len()..]),
            )
        };
        let other = skip("<!--", "-->")
            .or_else(|| skip("<![CDATA[", "]]>"))
            .or_else(|| skip("<?", "?>"))
            .or_else(|| skip("<!", ">"));
        if let Some(after) = other {
            rest = after;
        } else if let Some(after) = skip("</", ">") {
            depth = depth.saturating_sub(1);
            rest = after;
        } else {
            let (mut quote, mut attributes, mut end) = (None, 0, None);
            for (i, c) in rest.bytes().enumerate() {
                match (quote, c) {
                    (Some(q), c) if c == q => quote = None,
                    (Some(_), _) => {}
                    (None, b'"' | b'\'') => quote = Some(c),
                    (None, b'=') => {
                        let before = rest[..i].trim_ascii_end();
                        let name = before.rsplit(|c: char| c.is_ascii_whitespace()).next();
                        let name = name.unwrap_or_default();
                        // Writing patterns out adds this one to every element.
                        attributes += usize::from(name != LINE);
                        // The reader compares each namespace with those above it.
                        namespaces += usize::from(name == "xmlns" || name.starts_with("xmlns:"));
                        if attributes > ATTRIBUTES {
                            break;
                        }
                    }
                    (None, b'>') => {
                        end = Some(i);
                        break;
                    }
                    _ => {}
                }
            }
            if attributes > ATTRIBUTES {
                return Err(format!("an element has more than {ATTRIBUTES} attributes"));
            }
            if namespaces > ATTRIBUTES {
                return Err(format!("it names more than {ATTRIBUTES} namespaces"));
            }
            // A tag without an end: the reader stops there too.
            let Some(end) = end else { break };
            // The same for `<a/>` as for `<a></a>`.
            if depth == XML_DEPTH {
                return Err(format!("its XML is nested more than {XML_DEPTH} deep"));
            }
            if !rest[..end].ends_with('/') {
                depth += 1;
            }
            rest = &rest[end + 1..];
        }
    }
    Ok(())
}
