//! The walk (spec §2.1): TES4, then top-level groups; a group whose label is not a wanted type is skipped by its
//! size, and so is every nested group inside a wanted one, except a CELL group's block and sub-block groups.
use crate::{records, PluginFacts, Rec, FLAG_COMPRESSED, FLAG_DELETED};
use std::borrow::Cow;
use std::cmp::Ordering::{Equal, Greater, Less};
use std::io::Read;

/// Record and group headers are both 24 bytes.
pub(crate) const HEADER: usize = 24;

/// Nested groups `group_records` enters (the MATO DATA walk); valid files use at most 5.
const MAX_DEPTH: usize = 8;

/// Largest decompressed record accepted (the size field comes from the file).
const MAX_INFLATED: usize = 64 << 20;

pub(crate) fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

pub(crate) fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

pub(crate) fn sig_at(b: &[u8], o: usize) -> [u8; 4] {
    [b[o], b[o + 1], b[o + 2], b[o + 3]]
}

fn sig_str(s: &[u8; 4]) -> String {
    String::from_utf8_lossy(s).into_owned()
}

/// Calls `f` for every subrecord of a record body (6-byte header; `XXXX` sets the next subrecord's u32 size).
/// `Err(offset)`: the subrecord at that offset (in `data`) runs past the end; the ones before it were delivered.
pub(crate) fn each_sub<'a>(
    data: &'a [u8],
    mut f: impl FnMut([u8; 4], &'a [u8]),
) -> Result<(), usize> {
    let mut p = 0;
    let mut big: Option<usize> = None;
    let mut xxxx_at = 0;
    while p + 6 <= data.len() {
        let sig = sig_at(data, p);
        let n = big.take().unwrap_or(u16_at(data, p + 4) as usize);
        let start = p + 6;
        if start + n > data.len() {
            return Err(p);
        }
        if &sig == b"XXXX" {
            if n < 4 {
                return Err(p);
            }
            big = Some(u32_at(data, start) as usize);
            xxxx_at = p;
        } else {
            f(sig, &data[start..start + n]);
        }
        p = start + n;
    }
    if big.is_some() {
        return Err(xxxx_at); // XXXX with no subrecord after it
    }
    if p != data.len() {
        return Err(p);
    }
    Ok(())
}

/// One top-level group: `start..end` is its body (the end is the end of the file for a group that claims more).
pub(crate) struct TopGroup {
    pub label: [u8; 4],
    /// Group type 0 (a top-level group proper).
    pub top: bool,
    pub start: usize,
    pub end: usize,
}

/// The top-level items from `from` (the end of the TES4 record): every group, and a fault `Err("offset 0x…: message")`
/// for each thing that is not one. A group that claims to run past the file is reported, then delivered clipped to
/// the file, and ends the walk; so does a group smaller than its header. Never panics.
pub(crate) fn top_groups(b: &[u8], from: usize, mut f: impl FnMut(Result<TopGroup, String>)) {
    let mut off = from;
    while off < b.len() {
        if off + HEADER > b.len() {
            f(Err(format!(
                "offset {off:#x}: {} trailing bytes",
                b.len() - off
            )));
            break;
        }
        let sig = sig_at(b, off);
        let size = u32_at(b, off + 4) as usize;
        if &sig != b"GRUP" {
            f(Err(format!(
                "offset {off:#x}: {} record outside a group",
                sig_str(&sig)
            )));
            off = off.saturating_add(HEADER + size);
            continue;
        }
        if size < HEADER {
            f(Err(format!(
                "offset {off:#x}: group size {size} is smaller than its header"
            )));
            break;
        }
        let label = sig_at(b, off + 8);
        let top = u32_at(b, off + 12) == 0;
        let gend = off + size;
        if gend > b.len() {
            f(Err(format!(
                "offset {off:#x}: group {} runs past the end of the file",
                sig_str(&label)
            )));
            f(Ok(TopGroup {
                label,
                top,
                start: off + HEADER,
                end: b.len(),
            }));
            break;
        }
        f(Ok(TopGroup {
            label,
            top,
            start: off + HEADER,
            end: gend,
        }));
        off = gend;
    }
}

/// The records of one group body, `start..end`, as `Ok((record start, record end))` (header included). A nested group is
/// skipped by its size, or entered (up to `MAX_DEPTH` levels) when `enter` takes its group type. A fault is delivered as
/// `Err("offset 0x…: message")` and ends the group being walked (not its parent). Never panics.
pub(crate) fn group_records(
    b: &[u8],
    start: usize,
    end: usize,
    depth: usize,
    enter: fn(u32) -> bool,
    f: &mut impl FnMut(Result<(usize, usize), String>),
) {
    let mut p = start;
    while p < end {
        if p + HEADER > end {
            f(Err(format!(
                "offset {p:#x}: truncated header runs past its group"
            )));
            return;
        }
        let sig = sig_at(b, p);
        let size = u32_at(b, p + 4) as usize;
        if &sig == b"GRUP" {
            if size < HEADER || p + size > end {
                f(Err(format!(
                    "offset {p:#x}: nested group size {size} runs past its group"
                )));
                return;
            }
            if enter(u32_at(b, p + 12)) {
                if depth >= MAX_DEPTH {
                    f(Err(format!(
                        "offset {p:#x}: groups nested deeper than {MAX_DEPTH}"
                    )));
                    return;
                }
                group_records(b, p + HEADER, p + size, depth + 1, enter, f);
            }
            p += size;
            continue;
        }
        let rend = p + HEADER + size;
        if rend > end {
            f(Err(format!(
                "offset {p:#x}: {} record size {size} runs past its group",
                sig_str(&sig)
            )));
            return;
        }
        f(Ok((p, rend)));
        p = rend;
    }
}

/// The data (subrecords) of the record at `p..rend`: inflated when flagged. The error names the record.
pub(crate) fn record_data(b: &[u8], p: usize, rend: usize) -> Result<Cow<'_, [u8]>, String> {
    let raw = &b[p + HEADER..rend];
    if u32_at(b, p + 8) & FLAG_COMPRESSED == 0 {
        return Ok(Cow::Borrowed(raw));
    }
    inflate(raw).map(Cow::Owned).map_err(|e| {
        format!(
            "offset {p:#x}: {} {:08X}: {e}",
            sig_str(&sig_at(b, p)),
            u32_at(b, p + 12)
        )
    })
}

/// What one plugin may keep, so a damaged or hostile file cannot take all memory (an allocation failure ends the
/// process). No real plugin comes near: the types read here are tens of thousands of records in `Skyrim.esm`.
#[derive(Clone, Copy)]
struct Caps {
    records: usize,
    /// Model paths and alternate textures together: a compressed record can hold millions.
    entries: usize,
    errors: usize,
    /// Bytes of every EDID, path and shape name kept: one compressed subrecord can be 64 MiB.
    bytes: usize,
}

const CAPS: Caps = Caps {
    records: 1_000_000,
    entries: 1_000_000,
    errors: 100,
    bytes: 128 << 20,
};

/// What is left of the model and alternate-texture cap and of the string bytes, and whether either turned
/// anything away.
pub(crate) struct Room {
    left: usize,
    refused: bool,
    bytes: usize,
    bytes_refused: bool,
    /// Fixed-width fields of the record being read that had another width: (subrecord, its width).
    pub(crate) widths: Vec<([u8; 4], usize)>,
}

impl Room {
    pub(crate) fn take(&mut self) -> bool {
        let ok = self.left > 0;
        self.left -= usize::from(ok);
        self.refused |= !ok;
        ok
    }

    /// `s` if its bytes still fit.
    pub(crate) fn keep(&mut self, s: Option<String>) -> Option<String> {
        let s = s?;
        match self.bytes.checked_sub(s.len()) {
            Some(left) => {
                self.bytes = left;
                Some(s)
            }
            None => {
                self.bytes_refused = true;
                None
            }
        }
    }
}

struct Out {
    facts: PluginFacts,
    caps: Caps,
    room: Room,
    records_full: bool,
}

impl Out {
    fn fault(&mut self, e: String) {
        match self.facts.errors.len().cmp(&self.caps.errors) {
            Less => self.facts.errors.push(e),
            Equal => self.facts.errors.push("more errors are left out".into()),
            Greater => {}
        }
    }
}

/// One plugin's facts. Never panics on bad input; faults go to `errors` with their file offset.
pub fn parse(name: &str, b: &[u8]) -> PluginFacts {
    parse_capped(name, b, CAPS)
}

fn parse_capped(name: &str, b: &[u8], caps: Caps) -> PluginFacts {
    let mut f = PluginFacts {
        name: name.to_string(),
        ..Default::default()
    };
    if b.len() < HEADER || &b[0..4] != b"TES4" {
        f.errors
            .push("offset 0x0: not a plugin (no TES4 header)".into());
        return f;
    }
    let size = u32_at(b, 4) as usize;
    f.flags = u32_at(b, 8);
    let end = HEADER + size;
    if end > b.len() {
        f.errors.push(format!(
            "offset 0x0: TES4 header size {size} runs past the end of the file"
        ));
        return f;
    }
    let mut masters = vec![];
    if let Err(at) = each_sub(&b[HEADER..end], |sig, d| {
        if &sig == b"MAST" {
            if let Some(m) = records::zstring(d) {
                masters.push(m);
            }
        }
    }) {
        f.errors.push(format!(
            "offset {:#x}: TES4 subrecord runs past the header",
            HEADER + at
        ));
    }
    f.masters = masters;
    let mut out = Out {
        facts: f,
        caps,
        room: Room {
            left: caps.entries,
            refused: false,
            bytes: caps.bytes,
            bytes_refused: false,
            widths: vec![],
        },
        records_full: false,
    };
    top_groups(b, end, |g| match g {
        Err(e) => out.fault(e),
        Ok(g) => {
            if g.top && records::wanted(&g.label) {
                walk_group(b, g.start, g.end, &g.label, &mut out);
            }
        }
    });
    out.facts
}

/// The records of one wanted top-level group, `start..end`. A fault ends this group, never the plugin.
fn walk_group(b: &[u8], start: usize, end: usize, label: &[u8; 4], f: &mut Out) {
    // Interior cells lie in block (2) and sub-block (3) groups; their reference groups, WRLD children and any other
    // nested group are not wanted (spec §2.1): skipped by size.
    // shortcut: exterior cells' XWEM is not read (the NB-28 count found none); enter WRLD children if a list has some.
    let cells = label == b"CELL";
    let enter: fn(u32) -> bool = match cells {
        true => |ty| matches!(ty, 2 | 3),
        false => |_| false,
    };
    group_records(b, start, end, 0, enter, &mut |r| match r {
        Ok((p, rend)) if !cells || sig_at(b, p) == *b"CELL" => read_record(b, p, rend, f),
        Ok(_) => {}
        Err(e) => f.fault(e),
    });
}

/// One record at `p..rend` of a group: inflated if needed, read into `f.records`; a fault is an error, never a panic.
fn read_record(b: &[u8], p: usize, rend: usize, f: &mut Out) {
    if f.facts.records.len() >= f.caps.records {
        if !std::mem::replace(&mut f.records_full, true) {
            let max = f.caps.records;
            f.fault(format!(
                "offset {p:#x}: more than {max} records; the rest are left out"
            ));
        }
        return;
    }
    let sig = sig_at(b, p);
    let formid = u32_at(b, p + 12);
    let mut rec = Rec {
        local_formid: formid,
        sig,
        edid: None,
        payload: Default::default(),
    };
    // The header alone says so: a deleted record keeps its place, so that the copy before it does not come back, even
    // when its body cannot be read.
    if u32_at(b, p + 8) & FLAG_DELETED != 0 {
        rec.payload.deleted = true;
        f.facts.records.push(rec);
        return;
    }
    let data = match record_data(b, p, rend) {
        Ok(d) => d,
        Err(e) => {
            f.fault(e);
            return;
        }
    };
    let (was_cut, bytes_were_cut) = (f.room.refused, f.room.bytes_refused);
    let read = records::read(&mut rec, &data, &mut f.room);
    for (sub, n) in std::mem::take(&mut f.room.widths) {
        f.fault(format!(
            "offset {p:#x}: {} {formid:08X}: {} is {n} bytes, not 4",
            sig_str(&sig),
            sig_str(&sub)
        ));
    }
    if let Err(at) = read {
        f.fault(format!(
            "offset {p:#x}: {} {formid:08X}: subrecord at +{at:#x} runs past the record",
            sig_str(&sig)
        ));
    }
    if f.room.refused && !was_cut {
        let max = f.caps.entries;
        f.fault(format!(
            "offset {p:#x}: more than {max} model paths, texture paths, links and alternate textures; the rest are left out"
        ));
    }
    if f.room.bytes_refused && !bytes_were_cut {
        let max = f.caps.bytes;
        f.fault(format!(
            "offset {p:#x}: more than {max} bytes of names and paths; some are left out"
        ));
    }
    f.facts.records.push(rec);
}

/// u32 decompressed size + zlib stream → the record data.
fn inflate(raw: &[u8]) -> Result<Vec<u8>, String> {
    if raw.len() < 4 {
        return Err("compressed record shorter than its size field".into());
    }
    let want = u32_at(raw, 0) as usize;
    if want > MAX_INFLATED {
        return Err(format!(
            "bad zlib stream: declared size {want} is over the {MAX_INFLATED} cap"
        ));
    }
    // Capacity follows the compressed size, not the header: a lying header cannot make a big allocation up front.
    let mut out = Vec::with_capacity(want.min(raw.len().saturating_mul(8)));
    // take(want + 1): a stream that inflates past its declared size stops there and is an error, not an OOM.
    flate2::read::ZlibDecoder::new(&raw[4..])
        .take(want as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| format!("bad zlib stream: {e}"))?;
    if out.len() != want {
        // Longer than declared: the read stopped at want + 1, so the true size is unknown.
        let or_more = if out.len() > want { " or more" } else { "" };
        return Err(format!(
            "bad zlib stream: inflates to {} bytes{or_more}, header says {want}",
            out.len()
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod cap_tests {
    use super::*;
    #[path = "../../../tests/common/mod.rs"]
    mod b;

    const SMALL: Caps = Caps {
        records: 3,
        entries: 4,
        errors: 2,
        bytes: 1000,
    };

    fn stat(subs: &[Vec<u8>]) -> Vec<u8> {
        b::rec(b"STAT", 1, subs)
    }

    fn read_stats(records: &[Vec<u8>]) -> PluginFacts {
        let p = b::plugin(0, &[], &[b::top(b"STAT", records)]);
        parse_capped("a.esp", &p, SMALL)
    }

    fn entries(f: &PluginFacts) -> usize {
        let models = f.records.iter().flat_map(|r| &r.payload.models);
        models.map(|m| 1 + m.alt.len()).sum()
    }

    #[test]
    fn records_past_the_cap_are_left_out_and_said_once() {
        let f = read_stats(&vec![stat(&[]); 3]);
        assert_eq!((f.records.len(), f.errors.len()), (3, 0), "{:?}", f.errors);
        let f = read_stats(&vec![stat(&[]); 9]);
        assert_eq!(f.records.len(), 3);
        assert_eq!(f.errors.len(), 1, "{:?}", f.errors);
        assert!(
            f.errors[0].contains("more than 3 records"),
            "{:?}",
            f.errors
        );
    }

    #[test]
    fn model_paths_and_alternate_textures_share_one_cap() {
        let modl = b::sub(b"MODL", &b::zstr("a.nif"));
        let one = b::sub(b"MODS", &b::alt(&[("s", 7, 0)]));
        let two = b::sub(b"MODS", &b::alt(&[("s", 7, 0), ("t", 7, 1)]));
        let two_models = stat(&[modl.clone(), modl.clone()]);
        // Exactly full is not cut.
        let f = read_stats(&[two_models.clone(), stat(&[modl.clone(), one])]);
        assert_eq!((entries(&f), f.errors.len()), (4, 0), "{:?}", f.errors);
        let f = read_stats(&[two_models.clone(), stat(&[modl.clone(), two])]);
        assert_eq!((entries(&f), f.errors.len()), (4, 1), "{:?}", f.errors);
        let f = read_stats(&[two_models.clone(), two_models.clone(), two_models]);
        assert_eq!((entries(&f), f.records.len()), (4, 3));
        assert_eq!(f.errors.len(), 1, "{:?}", f.errors);
        assert!(f.errors[0].contains("more than 4 model"), "{:?}", f.errors);
    }

    #[test]
    fn every_kept_string_counts_against_one_byte_cap() {
        let caps = Caps {
            records: 100,
            entries: 100,
            errors: 10,
            bytes: 40,
        };
        let path = b::zstr("abcdefgh.dds");
        let kinds: [(&[u8; 4], Vec<Vec<u8>>); 5] = [
            (b"STAT", vec![b::edid("abcdefghijkl")]),
            (b"TXST", vec![b::sub(b"TX00", &path)]),
            (b"STAT", vec![b::sub(b"MODL", &b::zstr("abcdefgh.nif"))]),
            (b"RACE", vec![b::sub(b"ANAM", &b::zstr("abcdefgh.nif"))]),
            (
                b"STAT",
                vec![
                    b::sub(b"MODL", &b::zstr("a.nif")),
                    b::sub(b"MODS", &b::alt(&[("abcdefghijklmnop", 7, 0)])),
                ],
            ),
        ];
        for (sig, subs) in kinds {
            let records = vec![b::rec(sig, 1, &subs); 6];
            let p = b::plugin(0, &[], &[b::top(sig, &records)]);
            let f = parse_capped("a.esp", &p, caps);
            let kept: usize = f.records.iter().map(strings).sum();
            assert!(kept > 0 && kept <= 40, "{sig:?} {subs:?}: {kept}");
            assert_eq!(f.errors.len(), 1, "{:?}", f.errors);
            assert!(f.errors[0].contains("more than 40 bytes"), "{:?}", f.errors);
        }
    }

    fn strings(r: &Rec) -> usize {
        let len = |s: &Option<String>| s.as_ref().map_or(0, String::len);
        let slots = r.payload.txst.iter().flat_map(|t| &t.slots);
        let models = r
            .payload
            .models
            .iter()
            .map(|m| m.path.len() + m.alt.iter().map(|a| a.shape_name.len()).sum::<usize>());
        len(&r.edid) + slots.map(len).sum::<usize>() + models.sum::<usize>()
    }

    #[test]
    fn errors_past_the_cap_are_one_line() {
        // A subrecord header that claims more than the record holds.
        let bad = b::rec_raw(b"STAT", 1, 0, b"EDID\xff\x00");
        let f = read_stats(&vec![bad; 9]);
        assert_eq!(f.errors.len(), 3, "{:?}", f.errors);
        assert!(f.errors[2].contains("left out"), "{:?}", f.errors);
    }
}
