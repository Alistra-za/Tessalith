//! What Create stores as it is, and the file flags it sets, by a stored name's top-level folder (Note IL6). The
//! stored names here are Create's: `\`-separated and ASCII-lowercased.

/// How Create writes its archives: every file an LZ4 frame unless a rule stores it, or every file as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Lz4,
    Stored,
}

/// Top-level folders whose files an LZ4 archive stores as they are (D3).
pub const STORED_FOLDERS: [&str; 7] = [
    "interface",
    "music",
    "scripts",
    "seq",
    "shadersfx",
    "sound",
    "strings",
];

/// A stored name's first path part; `None` for a name in no folder.
fn top(stored_name: &str) -> Option<&str> {
    stored_name.split_once('\\').map(|(t, _)| t)
}

/// True when `stored_name`'s first path part is one of `STORED_FOLDERS`.
pub fn stored_by_rule(stored_name: &str) -> bool {
    top(stored_name).is_some_and(|t| STORED_FOLDERS.contains(&t))
}

/// 0x1 for a name under `meshes\`, 0x2 under `textures\`, 0x18 under `sound\`, OR-ed over the names (D4).
pub fn file_flags<'a>(stored_names: impl Iterator<Item = &'a str>) -> u16 {
    stored_names.fold(0, |flags, n| {
        flags
            | match top(n) {
                Some("meshes") => 0x1,
                Some("textures") => 0x2,
                Some("sound") => 0x18,
                _ => 0,
            }
    })
}

/// True for a stored name under `textures\`.
pub fn is_texture(stored_name: &str) -> bool {
    top(stored_name) == Some("textures")
}
