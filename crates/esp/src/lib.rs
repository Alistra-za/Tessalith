//! Targeted Skyrim SE plugin reader (esp scanner spec §2.1): one plugin's bytes → the facts sdc needs (TXSTs, model
//! paths with alternate textures, MATO flags, EDIDs). Unwanted top-level groups are skipped by size; nothing is ever
//! written. Layouts: xEdit `wbDefinitionsTES5.pas` / `wbDefinitionsCommon.pas` (dev-4.1.6).
pub mod mato;
mod read;
mod records;

pub use mato::{mato_data, MatoData};
pub use read::parse;

/// TES4 header flags.
pub const FLAG_ESM: u32 = 0x1;
pub const FLAG_LOCALIZED: u32 = 0x80;
pub const FLAG_ESL: u32 = 0x200;
/// Record header flag: the record is deleted; whatever data it keeps is not read by the game.
pub const FLAG_DELETED: u32 = 0x20;
/// Record header flag: the data is a u32 decompressed size followed by a zlib stream.
pub const FLAG_COMPRESSED: u32 = 0x0004_0000;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PluginFacts {
    pub name: String,
    /// TES4 record flags as stored.
    pub flags: u32,
    pub masters: Vec<String>,
    pub records: Vec<Rec>,
    /// `"offset 0x…: message"`, in file order. Records read before a fault are kept.
    pub errors: Vec<String>,
}

impl PluginFacts {
    pub fn esm(&self) -> bool {
        self.flags & FLAG_ESM != 0
    }
    pub fn esl(&self) -> bool {
        self.flags & FLAG_ESL != 0
    }
    pub fn localized(&self) -> bool {
        self.flags & FLAG_LOCALIZED != 0
    }
}

/// One record of a wanted type, as this plugin stores it.
#[derive(Debug, Clone, PartialEq)]
pub struct Rec {
    /// High byte = index into the plugin's masters (== masters.len(): the plugin itself).
    pub local_formid: u32,
    pub sig: [u8; 4],
    pub edid: Option<String>,
    pub payload: Payload,
}

/// What a record carries for sdc (spec §2.1). Paths are canonical (`nif::path`): lower case, `/`, `textures/…` or
/// `meshes/…`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Payload {
    /// The record is marked deleted (flag 0x20): it wins over earlier copies and nothing else of it is read.
    pub deleted: bool,
    pub txst: Option<Txst>,
    pub models: Vec<ModelRef>,
    /// MATO DATA flags (u32 at DATA offset 44; bit 0 = Single Pass); `None` when DATA is absent or shorter than 48 bytes.
    pub mato_flags: Option<u32>,
    /// ARMA skin textures (Note GO4): NAM0 (male) and NAM1 (female) TXST local FormIDs, 0 = none.
    pub skin_txst: [u32; 2],
    /// Textures the record names itself, TXST slots aside: (subrecord, canonical path). EFSH `ICON` fill, `ICO2`
    /// particle, `NAM7` holes, `NAM8`/`NAM9` membrane and particle palette; WTHR `?0TX`/`ANAM`..`DNAM` cloud layers;
    /// CLMT `FNAM` sun, `GNAM` sun glare; WATR `NAM2`..`NAM5`, `NNAM`; RACE `TINT`; LENS `FNAM`; WRLD `TNAM`, `UNAM`;
    /// WRLD and CELL `XWEM`; MATO `DNAM` property strings; RACE `ANAM`/`MODL` that name a `.dds` (body textures);
    /// `ICON`/`MICO`/`ICO2` anywhere, unless under
    /// `textures/interface/`.
    pub textures: Vec<([u8; 4], String)>,
    /// Records this one names: (subrecord, local FormID). ARMO `MODL` → ARMA; TXSTs by ARMA `NAM0`/`NAM1`, HDPT
    /// `TNAM`, NPC_ `FTST`, LTEX `TNAM`.
    pub links: Vec<([u8; 4], u32)>,
    /// HDPT `PNAM`, the part type.
    pub part_type: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Txst {
    /// TX00..TX07.
    pub slots: [Option<String>; 8],
    /// A DODT subrecord is present.
    pub decal: bool,
    /// DNAM (xEdit: itU16 — 0x1 No Specular Map, 0x2 Facegen Textures, 0x4 Has Model Space Normal Map).
    pub flags: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelRef {
    /// MODL 0, MOD2..MOD5 2..5, DMDL 6.
    pub slot: u8,
    pub path: String,
    pub alt: Vec<AltTex>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AltTex {
    /// The NIF shape name ("3D Name").
    pub shape_name: String,
    pub txst_local_formid: u32,
    /// "3D Index": the shape the game re-textures (Note GO2); the name is only what the record stores.
    pub index: i32,
}
