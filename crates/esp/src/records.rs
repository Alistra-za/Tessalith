//! Which groups are read, and what each record type contributes (spec §3).
use crate::read::{each_sub, u32_at, Room};
use crate::{mato, AltTex, ModelRef, Payload, Rec, Txst};
use nif::path::{canon_model, canon_texture, is_lod_path};

/// Top-level groups read (spec §3); every other group is skipped by its size. The first row is read for the textures
/// those records name or the TXST they use (Note QK). The other types have a model (WTHR its aurora, WRLD its cloud
/// model; ARMO only MOD2/MOD4), a TXST or MATO DATA; the last rows are the other types with a `wbGenericModel` (MODL + MODS alternate textures; xEdit dev-4.1.6 `wbDefinitionsTES5.pas`: TACT, ANIO, CLMT, IDLM,
/// PROJ, HAZD, EXPL, ADDN, CAMS, ARTO, MATO, LVLN, APPA, SCOL, BPTD). WRLD: only the worldspace records themselves;
/// their children groups (cells, references) are skipped by size (Note GJ7), as are a CELL's reference groups.
const WANTED: [[u8; 4]; 51] = [
    // Read for the textures they name, or the TXST they use; no model.
    *b"LTEX", *b"NPC_", *b"EFSH", *b"WATR", *b"LENS", *b"SPGD", *b"REGN", *b"EYES", *b"CELL",
    *b"TXST", *b"STAT", *b"MSTT", *b"ACTI", *b"FURN", *b"DOOR", *b"CONT", *b"LIGH", *b"MISC",
    *b"TREE", *b"FLOR", *b"GRAS", *b"ARMA", *b"ARMO", *b"WEAP", *b"AMMO", *b"BOOK", *b"INGR",
    *b"ALCH", *b"KEYM", *b"SLGM", *b"SCRL", *b"HDPT", *b"RACE", *b"WTHR", *b"IPCT", *b"WRLD",
    *b"TACT", *b"ANIO", *b"CLMT", *b"IDLM", *b"PROJ", *b"HAZD", *b"EXPL", *b"ADDN", *b"CAMS",
    *b"ARTO", *b"MATO", *b"LVLN", *b"APPA", *b"SCOL", *b"BPTD",
];

pub(crate) fn wanted(label: &[u8; 4]) -> bool {
    WANTED.contains(label)
}

/// The bytes up to the first NUL.
pub(crate) fn until_nul(d: &[u8]) -> &[u8] {
    &d[..d.iter().position(|&c| c == 0).unwrap_or(d.len())]
}

/// A zstring, Windows-1252 (EDID and paths are never localized); `None` when empty.
pub(crate) fn zstring(d: &[u8]) -> Option<String> {
    let s = until_nul(d);
    (!s.is_empty()).then(|| nif::text::lossy(s))
}

/// Model subrecord, its alternate-texture subrecord, and the slot both use (xEdit `wbGenericModel`, `wbMODS`,
/// `wbMO2S`..`wbMO5S`, `wbDMDSs`; DMDL → slot 6, ruling R5).
const MODELS: [([u8; 4], [u8; 4], u8); 6] = [
    (*b"MODL", *b"MODS", 0),
    (*b"MOD2", *b"MO2S", 2),
    (*b"MOD3", *b"MO3S", 3),
    (*b"MOD4", *b"MO4S", 4),
    (*b"MOD5", *b"MO5S", 5),
    (*b"DMDL", *b"DMDS", 6),
];

/// Fills `rec` from its subrecords; subrecords not listed in spec §3 are skipped without allocating.
pub(crate) fn read(rec: &mut Rec, data: &[u8], room: &mut Room) -> Result<(), usize> {
    let kind = rec.sig;
    let edid = &mut rec.edid;
    let p = &mut rec.payload;
    // The model each slot's alternate textures belong to; `None` after a model that is left out.
    let mut current = [None; 7];
    each_sub(data, |sig, d| {
        if &sig == b"EDID" {
            *edid = room.keep(zstring(d));
            return;
        }
        link(p, &kind, &sig, d, room);
        if &kind != b"TXST" {
            record_textures(p, &kind, &sig, d, room);
        }
        match &kind {
            b"TXST" => txst(p, &sig, d, room),
            b"RACE" => race(p, &sig, d, room),
            b"HDPT" if &sig == b"PNAM" => p.part_type = word(&sig, d, room),
            b"MATO" if &sig == b"DATA" => {
                p.mato_flags = (d.len() >= mato::DATA_LEN).then(|| u32_at(d, mato::FLAGS_AT))
            }
            // xEdit `wbRecord(ARMA…)`: NAM0 / NAM1 male / female skin texture (TXST FormID).
            // shortcut: NAM2 / NAM3 skin-texture swap lists (FLST) are not read, read them if a preview needs them.
            b"ARMA" if &sig == b"NAM0" || &sig == b"NAM1" => {
                p.skin_txst[usize::from(sig[3] - b'0')] = word(&sig, d, room).unwrap_or(0);
            }
            _ => {}
        }
        // Skyrim ARMO MODL is an ARMA FormID (one per armature), not a path; world models are MOD2/MOD4 (ruling F-2).
        // ARMA MODL is an additional race FormID (Note GO5).
        if &kind != b"RACE" && !(matches!(&kind, b"ARMO" | b"ARMA") && &sig == b"MODL") {
            model(p, &mut current, &sig, d, room);
        }
    })
}

fn tex_path(d: &[u8]) -> Option<String> {
    let t = canon_texture(until_nul(d));
    (!t.norm.is_empty() && !is_lod_path(&t.norm)).then_some(t.norm)
}

fn model_path(d: &[u8]) -> Option<String> {
    let m = canon_model(until_nul(d));
    (!m.is_empty() && !is_lod_path(&m)).then_some(m)
}

/// TXST (xEdit `wbRecord(TXST…)`): TX00..TX07, DODT presence, DNAM itU16 flags.
fn txst(p: &mut Payload, sig: &[u8; 4], d: &[u8], room: &mut Room) {
    let t = p.txst.get_or_insert_with(Txst::default);
    match sig {
        [b'T', b'X', b'0', n @ b'0'..=b'7'] => {
            t.slots[usize::from(*n - b'0')] = room.keep(tex_path(d))
        }
        b"DODT" => t.decal = true,
        b"DNAM" if d.len() >= 2 => t.flags = u16::from_le_bytes([d[0], d[1]]),
        _ => {}
    }
}

/// xEdit `wbArmorAddon`/`wbHeadPart`/`wbNPC_`/`wbLandscapeTexture`: the FormIDs in [`Payload::links`].
fn link(p: &mut Payload, kind: &[u8; 4], sig: &[u8; 4], d: &[u8], room: &mut Room) {
    let to = match (kind, sig) {
        (b"ARMO", b"MODL") => (d.len() >= 4).then(|| u32_at(d, 0)),
        // The skin fields are reported where `read` takes them.
        (b"ARMA", b"NAM0" | b"NAM1") => (d.len() == 4).then(|| u32_at(d, 0)),
        (b"HDPT" | b"LTEX", b"TNAM") | (b"NPC_", b"FTST") => word(sig, d, room),
        _ => None,
    };
    if let Some(to) = to.filter(|&to| to != 0) {
        if room.take() {
            p.links.push((*sig, to));
        }
    }
}

/// A field that is four bytes wide, as it is in every plugin counted (NB-28 review I14). Another width is reported
/// and the field counts as absent.
fn word(sig: &[u8; 4], d: &[u8], room: &mut Room) -> Option<u32> {
    if d.len() == 4 {
        return Some(u32_at(d, 0));
    }
    room.widths.push((*sig, d.len()));
    None
}

/// The subrecords of [`Payload::textures`], from a count over the vanilla masters and a large modlist (NB-28 A4).
fn record_textures(p: &mut Payload, kind: &[u8; 4], sig: &[u8; 4], d: &[u8], room: &mut Room) {
    let icon = matches!(sig, b"ICON" | b"MICO" | b"ICO2");
    let named = icon
        || match kind {
            b"EFSH" => matches!(sig, b"NAM7" | b"NAM8" | b"NAM9"),
            b"WTHR" => sig[1..] == *b"0TX" || matches!(sig, b"ANAM" | b"BNAM" | b"CNAM" | b"DNAM"),
            b"CLMT" => matches!(sig, b"FNAM" | b"GNAM"),
            b"WATR" => matches!(sig, b"NAM2" | b"NAM3" | b"NAM4" | b"NAM5" | b"NNAM"),
            b"RACE" => sig == b"TINT",
            b"LENS" => sig == b"FNAM",
            b"WRLD" => matches!(sig, b"TNAM" | b"UNAM" | b"XWEM"),
            b"CELL" => sig == b"XWEM",
            b"MATO" => sig == b"DNAM",
            _ => false,
        };
    if !named {
        return;
    }
    let found = match kind {
        b"MATO" => dds_strings(d),
        _ => vec![until_nul(d)],
    };
    for raw in found {
        let Some(path) = tex_path(raw).filter(|t| t.ends_with(".dds")) else {
            continue;
        };
        if icon && path.starts_with("textures/interface/") {
            continue;
        }
        if let Some(path) = room.keep(Some(path)).filter(|_| room.take()) {
            p.textures.push((*sig, path));
        }
    }
}

/// The strings of MATO property data that end in `.dds`: a u32 length, then that many bytes. The data around them is
/// binary, so a string is taken wherever a length delimits printable bytes with that end.
fn dds_strings(d: &[u8]) -> Vec<&[u8]> {
    (0..d.len().saturating_sub(4))
        .filter_map(|i| {
            let s = d.get(i + 4..)?.get(..u32_at(d, i) as usize)?;
            let s = s.strip_suffix(b"\0").unwrap_or(s);
            (dds(s) && s.iter().all(|&c| c >= 32)).then_some(s)
        })
        .collect()
}

fn dds(s: &[u8]) -> bool {
    s.len() > 4 && s[s.len() - 4..].eq_ignore_ascii_case(b".dds")
}

fn model(
    p: &mut Payload,
    current: &mut [Option<usize>; 7],
    sig: &[u8; 4],
    d: &[u8],
    room: &mut Room,
) {
    for (m, s, slot) in MODELS {
        let current = &mut current[usize::from(slot)];
        if sig == &m {
            *current = None;
            if let Some(path) = room.keep(model_path(d)).filter(|_| room.take()) {
                *current = Some(p.models.len());
                p.models.push(ModelRef {
                    slot,
                    path,
                    alt: vec![],
                });
            }
            return;
        }
        if sig == &s {
            if let Some(i) = *current {
                p.models[i].alt.extend(alt_textures(d, room));
            }
            return;
        }
    }
}

/// xEdit `wbAlternateTexture` in a `wbArrayS(…, -1)`: u32 count, then per entry a `wbLenString` 3D name (u32
/// length, no terminator), the TXST FormID (u32) and the 3D index (s32). The prefix widths are not verified against
/// `wbInterface.pas` (plan Task 2); the builder and these tests pin them. A short entry ends the list; TXST 0 is no swap.
fn alt_textures(d: &[u8], room: &mut Room) -> Vec<AltTex> {
    let mut out = vec![];
    if d.len() < 4 {
        return out;
    }
    let n = u32_at(d, 0) as usize;
    let mut p = 4;
    for _ in 0..n {
        if p + 4 > d.len() {
            break;
        }
        let name_end = p + 4 + u32_at(d, p) as usize;
        if name_end + 8 > d.len() {
            break;
        }
        let txst = u32_at(d, name_end);
        if txst != 0 {
            let Some(shape_name) =
                room.keep(Some(nif::text::lossy(until_nul(&d[p + 4..name_end]))))
            else {
                break;
            };
            if !room.take() {
                break;
            }
            out.push(AltTex {
                shape_name,
                txst_local_formid: txst,
                index: u32_at(d, name_end + 4) as i32,
            });
        }
        p = name_end + 8;
    }
    out
}

/// RACE (ruling R4; xEdit `wbRecord(RACE…)`): ANAM (skeletal models) and MODL (body and head data) → model (slot 0),
/// or, for a `.dds` (a body texture), a record texture.
fn race(p: &mut Payload, sig: &[u8; 4], d: &[u8], room: &mut Room) {
    if !matches!(sig, b"ANAM" | b"MODL") {
        return;
    }
    let raw = until_nul(d).trim_ascii_end();
    if dds(raw) {
        if let Some(path) = room.keep(tex_path(raw)).filter(|_| room.take()) {
            p.textures.push((*sig, path));
        }
    } else if let Some(path) = room.keep(model_path(d)).filter(|_| room.take()) {
        p.models.push(ModelRef {
            slot: 0,
            path,
            alt: vec![],
        });
    }
}
