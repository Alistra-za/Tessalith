//! CS's Advanced Skin material file, `<texture>.csskin.json` beside a skin's normal or diffuse (Note ON; CS
//! `Skin/Material/Material.cpp`, `Library.cpp`, `Runtime/Renderer.cpp`).
use nif::material::MaterialState;
use nif::text::label;
use serde_json::{Map, Value};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_BC1_UNORM, DXGI_FORMAT_BC2_UNORM,
    DXGI_FORMAT_BC3_UNORM, DXGI_FORMAT_BC5_UNORM, DXGI_FORMAT_BC7_UNORM,
    DXGI_FORMAT_R8G8B8A8_UNORM,
};

const MAX_BYTES: usize = 1024 * 1024;

/// (name in the file, key of the same value in the settings' `DefaultProfile`, minimum, maximum, two-state). CS
/// `Parameters.def` and `Material.cpp` `SettingName`.
const PARAMETERS: [(&str, &str, f32, f32, bool); 22] = [
    ("Roughness", "SkinMainRoughness", 0.0, 1.0, false),
    ("Reflectance", "F0", 0.0, 0.1, false),
    ("Fuzz", "FuzzStrength", 0.0, 2.0, false),
    ("DetailEnabled", "EnableSkinDetail", 0.0, 1.0, true),
    ("DetailStrength", "SkinDetailStrength", -2.0, 2.0, false),
    ("DetailTiling", "SkinDetailTiling", 0.1, 100.0, false),
    ("SSSAmount", "SSSAmount", 0.0, 1.0, false),
    ("Transmission", "Translucency", 0.0, 1.0, false),
    ("TransmissionDepth", "sssWidth", 0.0, 1.0, false),
    ("WetResponse", "WetResponse", 0.0, 1.0, false),
    ("SecondaryRoughness", "SkinSecondRoughness", 0.0, 1.0, false),
    (
        "SpecularTextureMultiplier",
        "SkinSpecularTexMultiplier",
        0.0,
        10.0,
        false,
    ),
    (
        "SecondarySpecularStrength",
        "SecondarySpecularStrength",
        0.0,
        1.0,
        false,
    ),
    (
        "BaseColorMultiplier",
        "BaseColorMultiplier",
        0.0,
        2.0,
        false,
    ),
    (
        "PhysicalMainRoughnessMultiplier",
        "PhysicalMainRoughnessMultiplier",
        0.0,
        2.0,
        false,
    ),
    (
        "PhysicalSecondRoughnessMultiplier",
        "PhysicalSecondRoughnessMultiplier",
        0.0,
        2.0,
        false,
    ),
    (
        "PhysicalSpecularStrength",
        "PhysicalSpecularStrength",
        0.0,
        2.0,
        false,
    ),
    ("ExtraEdgeRoughness", "ExtraEdgeRoughness", 0.0, 1.0, false),
    ("FuzzRoughness", "FuzzRoughness", 0.1, 1.0, false),
    ("FuzzF0", "FuzzF0", 0.0, 0.5, false),
    ("TransmissionEnabled", "UseSSS", 0.0, 1.0, true),
    (
        "BodyTilingMultiplier",
        "BodyTilingMultiplier",
        0.1,
        5.0,
        false,
    ),
];

/// One valid file.
#[derive(Debug, Default)]
pub struct SkinFile {
    /// What the file sets, under the `DefaultProfile` keys.
    pub parameters: Map<String, Value>,
    /// `controls` (t71), `wet` (t74), `detail` (t72) as canonical game paths; None where the file names none.
    pub textures: [Option<String>; 3],
}

impl SkinFile {
    /// CS takes such a file for no override at all (`Material::Empty`).
    fn is_empty(&self) -> bool {
        self.parameters.is_empty() && self.textures.iter().all(Option::is_none)
    }
}

/// CS `IsCompatible`: FaceGen (4) or FaceGen RGB tint (5) without environment map, decal, multilayer parallax or
/// the menu-screen bit (TruePBR's).
pub fn compatible(m: &MaterialState) -> bool {
    matches!(m.shader_type, 4 | 5)
        && m.slsf1 & (1 << 7 | 1 << 26 | 1 << 27) == 0
        && m.slsf2 & (1 << 23 | 1 << 24) == 0
}

/// The file paths CS asks for, the normal's (slot 1) first, then the diffuse's (slot 0).
pub fn candidates(normal: &str, diffuse: &str) -> Vec<String> {
    [normal, diffuse]
        .into_iter()
        .filter_map(|p| Some(format!("{}.csskin.json", p.strip_suffix(".dds")?)))
        .collect()
}

/// The first of `files` that overrides anything.
pub(crate) fn active<'a>(files: impl IntoIterator<Item = &'a SkinFile>) -> Option<&'a SkinFile> {
    files.into_iter().find(|f| !f.is_empty())
}

/// Whether CS loads a `controls`/`wet`/`detail` texture of this format (read as linear); BC5 is for detail only.
pub(crate) fn usable(format: DXGI_FORMAT, detail: bool) -> bool {
    matches!(
        format,
        DXGI_FORMAT_R8G8B8A8_UNORM
            | DXGI_FORMAT_B8G8R8A8_UNORM
            | DXGI_FORMAT_BC1_UNORM
            | DXGI_FORMAT_BC2_UNORM
            | DXGI_FORMAT_BC3_UNORM
            | DXGI_FORMAT_BC7_UNORM
    ) || detail && format == DXGI_FORMAT_BC5_UNORM
}

/// Whether `dds` is one 2D texture of at most CS's 512 MiB (`Skin/Editor/Files.cpp`, `Runtime/Textures.cpp`): an
/// array would otherwise bind its first slice.
pub(crate) fn single_2d(dds: &[u8]) -> bool {
    dds.len() <= 512 << 20
        && texcore::dds::read_dds_header(dds, dds.len() as u64)
            .is_ok_and(|f| !f.is_cubemap && f.dx10.is_none_or(|d| d.array_size <= 1))
}

/// The file as a whole, or why CS ignores it.
pub fn parse(bytes: &[u8]) -> Result<SkinFile, String> {
    if bytes.len() > MAX_BYTES {
        return Err("the material file exceeds 1 MiB".into());
    }
    let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
    let text = strip_comments(text.strip_prefix('\u{feff}').unwrap_or(text))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if v.get("format").and_then(Value::as_str) != Some("CommunityShaders.SkinMaterial") {
        return Err("\"format\" must be \"CommunityShaders.SkinMaterial\"".into());
    }
    if v.get("version").and_then(Value::as_f64) != Some(1.0) {
        return Err("unsupported material file version".into());
    }
    let object = |k: &str| match v.get(k) {
        None => Ok(None),
        Some(Value::Object(o)) => Ok(Some(o)),
        Some(_) => Err(format!("\"{k}\" must be an object")),
    };
    let mut out = SkinFile::default();
    for (name, value) in object("parameters")?.into_iter().flatten() {
        let &(_, key, min, max, two_state) = PARAMETERS
            .iter()
            .find(|p| p.0 == name)
            .ok_or_else(|| format!("unknown parameter: {}", label(name)))?;
        let n = match value {
            Value::Bool(b) if two_state => Some(f32::from(u8::from(*b))),
            v => v.as_f64().map(|n| n as f32),
        }
        .filter(|n| (min..=max).contains(n) && (!two_state || *n == 0.0 || *n == 1.0))
        .ok_or_else(|| format!("{name} must be within {min} - {max}"))?;
        out.parameters.insert(key.to_string(), f64::from(n).into());
    }
    for (name, value) in object("textures")?.into_iter().flatten() {
        let i = ["controls", "wet", "detail"]
            .iter()
            .position(|t| t == name)
            .ok_or_else(|| format!("unknown texture input: {}", label(name)))?;
        let path = value
            .as_str()
            .ok_or_else(|| format!("{name} must be a resource path"))?;
        out.textures[i] = texture_path(path)?;
    }
    if let Some(a) = v.get("authoredFor") {
        let hash = a.get("hash").and_then(Value::as_str).unwrap_or("");
        if hash.len() != 16
            || !hash.bytes().all(|b| b.is_ascii_hexdigit())
            || a.get("size").and_then(Value::as_u64).is_none()
        {
            return Err("authoredFor must hold a size and a 16-digit hexadecimal hash".into());
        }
    }
    Ok(out)
}

/// CS `NormalizeTexturePath`; an empty path is None.
fn texture_path(path: &str) -> Result<Option<String>, String> {
    let mut p = path.to_ascii_lowercase().replace('\\', "/");
    if let Some(rest) = p.strip_prefix("data/") {
        p = rest.to_string();
    }
    if p.is_empty() {
        return Ok(None);
    }
    let segment_ok = |s: &str| {
        let stem = s.split('.').next().unwrap_or(s);
        let device = matches!(stem, "con" | "prn" | "aux" | "nul")
            || stem.len() == 4
                && (stem.starts_with("com") || stem.starts_with("lpt"))
                && matches!(stem.as_bytes()[3], b'1'..=b'9');
        !s.is_empty()
            && !s.ends_with(['.', ' '])
            && !s.contains(['<', '>', '"', '|', '?', '*'])
            && !device
    };
    if p.starts_with("textures/")
        && p.ends_with(".dds")
        && p.len() <= 1024
        && !p.contains(|c: char| c == ':' || c < ' ')
        && p.split('/').all(segment_ok)
    {
        Ok(Some(p))
    } else {
        Err(format!(
            "not a DDS resource inside textures/: {}",
            label(path)
        ))
    }
}

/// `//` and `/* */` outside strings become a space (CS parses with comments ignored).
fn strip_comments(s: &str) -> Result<String, String> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    let mut string = false;
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('\\', _) if string => {
                out.push(c);
                out.extend(chars.next());
            }
            ('"', _) => {
                string = !string;
                out.push(c);
            }
            ('/', Some('/')) if !string => {
                while chars.next_if(|c| !matches!(c, '\n' | '\r')).is_some() {}
                out.push(' ');
            }
            ('/', Some('*')) if !string => {
                chars.next();
                let mut star = false;
                loop {
                    let c = chars.next().ok_or("unterminated comment")?;
                    if star && c == '/' {
                        break;
                    }
                    star = c == '*';
                }
                out.push(' ');
            }
            _ => out.push(c),
        }
    }
    Ok(out)
}
