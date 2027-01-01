//! Map files beside the program (Note XI). Only a snapshot decides which revision an id names.
use crate::config::{
    ChannelKind, ColorTag, DualVector, Format, NormalFamily, Renorm, Subtype, TangentGroup,
};
use crate::target_file::{
    grouped, line, paths, read_document, BrokenTarget, Problem, TargetProblem,
};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use toml::Spanned;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Values,
    NormalRgb,
    NormalAg,
    TwoVectors,
}

impl Layout {
    pub fn id(self) -> &'static str {
        match self {
            Self::Values => "values",
            Self::NormalRgb => "normal_rgb",
            Self::NormalAg => "normal_ag",
            Self::TwoVectors => "two_vectors",
        }
    }
}

#[derive(Debug)]
pub struct TypeDef {
    pub id: &'static str,
    pub sha256: String,
    pub name: String,
    pub layout: Layout,
    pub channels: [Option<ChannelKind>; 4],
    pub normal_family: Option<NormalFamily>,
    /// An ending on a vector belongs to its first stored component.
    pub from: [Option<String>; 4],
    pub neutral: [Option<u8>; 4],
    pub format: Format,
    pub weights: Option<[u16; 4]>,
    pub variance_bake: bool,
    pub(crate) encodings: Vec<(Format, ColorTag)>,
    pub(crate) defaults: serde_json::Value,
    text: CustomType,
}

struct Identity {
    id: &'static str,
    def: Option<TypeDef>,
}

/// An interned spelling or a revision. A reload cannot mutate an earlier plan.
#[derive(Clone, Copy)]
pub struct CustomType(&'static Identity);

impl CustomType {
    pub fn id(self) -> &'static str {
        self.0.id
    }
    pub const fn definition(self) -> Option<&'static TypeDef> {
        self.0.def.as_ref()
    }
    pub(crate) fn text_key(self) -> Subtype {
        Subtype::Custom(self.definition().map_or(self, |d| d.text))
    }
    fn key(self) -> (&'static str, Option<&'static str>) {
        (self.id(), self.definition().map(|d| d.sha256.as_str()))
    }

    pub(crate) fn unresolved(id: &str) -> Self {
        Self::intern(id, None)
    }

    fn intern(id: &str, def: Option<TypeDef>) -> Self {
        static POOL: Mutex<BTreeMap<&'static str, Vec<CustomType>>> = Mutex::new(BTreeMap::new());
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        let id = pool
            .get_key_value(id)
            .map_or_else(|| &*Box::leak(id.to_owned().into_boxed_str()), |(k, _)| *k);
        let revisions = pool.entry(id).or_default();
        let hash = def.as_ref().map(|d| d.sha256.as_str());
        if let Some(&v) = revisions.iter().find(|c| c.key().1 == hash) {
            return v;
        }
        let c = Self(Box::leak(Box::new(Identity { id, def })));
        revisions.push(c);
        c
    }
}
impl std::fmt::Debug for CustomType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.id())
    }
}
impl PartialEq for CustomType {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}
impl Eq for CustomType {}
impl PartialOrd for CustomType {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for CustomType {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key().cmp(&other.key())
    }
}
impl std::hash::Hash for CustomType {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.key().hash(h)
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Types {
    installed: BTreeMap<&'static str, Subtype>,
    pub broken: Vec<BrokenTarget>,
    folder: PathBuf,
}

impl Types {
    /// A name from a project or a preset is independent of the installed revision.
    pub(crate) fn bind(&self, st: Subtype) -> Option<Subtype> {
        if st.is_custom() {
            self.installed.get(st.id()).copied()
        } else {
            Some(st)
        }
    }

    pub(crate) fn load(folder: &Path) -> Self {
        let mut types = Self {
            folder: folder.into(),
            ..Self::default()
        };
        match paths(folder) {
            Ok(list) => types.load_files(list),
            Err(e) => types.broken.push(BrokenTarget {
                file: folder.into(),
                id: String::new(),
                line: None,
                reason: format!("Check the types folder and its read permissions ({e})."),
            }),
        }
        types
    }

    pub(crate) fn load_files(&mut self, paths: Vec<PathBuf>) {
        for (key, files) in grouped(paths) {
            let duplicate = files.len() > 1;
            for (id, file) in files {
                let parsed = if duplicate {
                    Err((
                        None,
                        format!("Rename the files named {key}.toml so their names differ by more than case."),
                    ))
                } else if !crate::shader::SetShader::valid_id(&id) {
                    Err((
                        None,
                        "Rename this file using 1 to 64 characters from a-z, 0-9, _ and -, starting with a letter.".into(),
                    ))
                } else if Subtype::from_id(&id).is_some()
                    || crate::shader::Shader::ALL.iter().any(|s| s.id() == id)
                    || Format::ALL.iter().any(|f| f.id() == id)
                    || matches!(
                        id.as_str(),
                        "alpha"
                            | "cutout"
                            | "mips"
                            | "rdo"
                            | "set"
                            | "file"
                            | "subtype"
                            | "shader"
                            | "true"
                            | "false"
                            | "nan"
                            | "inf"
                    )
                {
                    Err((
                        None,
                        format!("Rename this file. '{id}' is built in or reserved."),
                    ))
                } else {
                    read_document(&file, "type").and_then(|source| parse(&id, &source))
                };
                match parsed {
                    Ok(def) => {
                        let id = def.id;
                        self.installed
                            .insert(id, Subtype::Custom(CustomType::intern(id, Some(def))));
                    }
                    Err((line, reason)) => self.broken.push(BrokenTarget {
                        file,
                        id,
                        line,
                        reason,
                    }),
                }
            }
        }
    }

    pub fn all(&self) -> impl Iterator<Item = Subtype> + '_ {
        Subtype::ALL
            .into_iter()
            .chain(self.installed.values().copied())
    }

    pub fn resolve(&self, id: &str) -> Result<Subtype, String> {
        Subtype::from_id(id)
            .or_else(|| self.installed.get(id).copied())
            .ok_or_else(|| {
                let choices = self.all().map(Subtype::id).collect::<Vec<_>>().join(", ");
                let why = match self.problem(id) {
                    TargetProblem::Missing(m) => {
                        format!("unknown type; {} ({})", m.reason, m.file.display())
                    }
                    broken => format!("Unknown type '{id}'. {broken}"),
                };
                format!("{why} Installed types: {choices}.")
            })
    }

    pub fn problem(&self, id: &str) -> TargetProblem {
        if let Some(e) = self
            .broken
            .iter()
            .find(|e| e.file == self.folder || e.id.eq_ignore_ascii_case(id))
        {
            return TargetProblem::Broken(e.clone());
        }
        TargetProblem::Missing(BrokenTarget {
            file: self.folder.join(format!("{id}.toml")),
            id: id.into(),
            line: None,
            reason: match crate::nearest::nearest(id, self.all().map(Subtype::id)) {
                Some(name) => format!(
                    "did you mean '{name}'? Choose it or install {id}.toml in the types folder."
                ),
                None => {
                    format!("install {id}.toml in the types folder or choose an installed type.")
                }
            },
        })
    }

    pub fn changed(
        &self,
        new: &Self,
        mut reviewed: impl Iterator<Item = Subtype>,
    ) -> Option<PathBuf> {
        reviewed
            .find(|st| st.is_custom() && new.bind(*st) != Some(*st))
            .map(|st| self.folder.join(format!("{}.toml", st.id())))
    }
}

/// Settings remain keyed by spelling, so editing a definition cannot invalidate an open document.
pub fn check_references<E>(
    tables: &BTreeMap<Subtype, serde_json::Value>,
    rules: &[crate::presets::Rule],
    mut check: impl FnMut(Subtype, String) -> Result<(), E>,
) -> Result<(), E> {
    for &st in tables.keys().filter(|s| s.is_custom()) {
        check(st, format!("[subtypes.{}]", st.id()))?;
    }
    for (i, r) in rules.iter().enumerate() {
        if let Some(st) = r.subtype.filter(|s| s.is_custom()) {
            check(st, format!("rules[{i}].subtype"))?;
        }
        for &st in r.matcher.subtypes.iter().filter(|s| s.is_custom()) {
            check(st, format!("rules[{i}].match.subtypes"))?;
        }
    }
    Ok(())
}

/// Single gate for layouts whose pixel path is ready.
pub fn export_error(st: Subtype) -> Option<String> {
    const SUPPORTED: &[Layout] = &[Layout::Values, Layout::NormalRgb];
    if !st.is_custom() {
        return None;
    }
    let Some(d) = st.definition() else {
        return Some(format!(
            "Install {}.toml in the types folder before exporting.",
            st.id()
        ));
    };
    if SUPPORTED.contains(&d.layout) {
        return None;
    }
    let names = SUPPORTED
        .iter()
        .map(|l| l.id())
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!(
        "Type '{}' uses layout '{}', which can't be exported yet. Supported custom layouts: {}.",
        d.id,
        d.layout.id(),
        if names.is_empty() { "none" } else { &names }
    ))
}

type Value = Spanned<toml::Value>;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    schema_version: Value,
    name: Value,
    layout: Value,
    format: Value,
    weights: Option<Value>,
    variance_bake: Option<Value>,
    r: Option<Spanned<Lane>>,
    g: Option<Spanned<Lane>>,
    b: Option<Spanned<Lane>>,
    a: Option<Spanned<Lane>>,
    normal: Option<Spanned<Lane>>,
    rg: Option<Spanned<Lane>>,
    ba: Option<Spanned<Lane>>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lane {
    kind: Option<Value>,
    from: Option<Value>,
    neutral: Option<Value>,
}

fn holds(f: Format, n: usize) -> bool {
    use Format::*;
    match f {
        R8 | Bc4 | L16 => n <= 1,
        Rg8 | Bc5 => n <= 2,
        Bc1 | Rgb8 => n <= 3,
        Bc3 | Bc7 | Rgba8 => true,
        Bc6hUf16 | Rgba16f => false,
    }
}

fn parse(id: &str, source: &str) -> Result<TypeDef, Problem> {
    use ChannelKind::*;
    let text = crate::presets::without_bom(source);
    let bad =
        |span: std::ops::Range<usize>, fix: &str| (Some(line(text, span.start)), fix.to_owned());
    let doc: Document = toml::from_str(text).map_err(|e| {
        let m = e.message();
        let why = if m.starts_with("missing field") {
            format!("Add the {m}.")
        } else if m.starts_with("unknown field") {
            format!("Remove or correct the {m}.")
        } else {
            format!("Fix the TOML here. {m}")
        };
        bad(e.span().unwrap_or_default(), &why)
    })?;
    if doc.schema_version.get_ref().as_integer() != Some(1) {
        return Err(bad(doc.schema_version.span(), "Set schema_version = 1."));
    }
    let name = doc
        .name
        .get_ref()
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| bad(doc.name.span(), "Give name some quoted text."))?;
    let layout = match doc.layout.get_ref().as_str() {
        Some("values") => Layout::Values,
        Some("normal_rgb") => Layout::NormalRgb,
        Some("normal_ag") => Layout::NormalAg,
        Some("two_vectors") => Layout::TwoVectors,
        _ => {
            return Err(bad(
                doc.layout.span(),
                "Use layout = \"values\", \"normal_rgb\", \"normal_ag\" or \"two_vectors\".",
            ))
        }
    };
    let weights = doc
        .weights
        .map(|v| {
            let err = || {
                bad(
                    v.span(),
                    "Set weights to four whole numbers from 1 to 65535.",
                )
            };
            let a = v
                .get_ref()
                .as_array()
                .filter(|a| a.len() == 4)
                .ok_or_else(err)?;
            let mut w = [0; 4];
            for (n, x) in w.iter_mut().zip(a) {
                *n = x
                    .as_integer()
                    .and_then(|x| u16::try_from(x).ok())
                    .filter(|&n| n > 0)
                    .ok_or_else(err)?;
            }
            Ok::<_, Problem>(w)
        })
        .transpose()?;
    let mut channels = [None; 4];
    let mut from = [const { None }; 4];
    let mut neutral = [None; 4];
    let mut vectors = [Renorm::Flat; 2];
    let lanes = [doc.r, doc.g, doc.b, doc.a, doc.normal, doc.rg, doc.ba];
    let (allowed, required, fix) = match layout {
        Layout::Values => (
            0b0001111,
            0,
            "For values use at least one of [r], [g], [b], [a].",
        ),
        Layout::NormalRgb => (
            0b0011000,
            0b0010000,
            "For normal_rgb use [normal] and optionally [a].",
        ),
        Layout::NormalAg => (
            0b0010101,
            0b0010000,
            "For normal_ag use [normal] and optionally [r] and [b].",
        ),
        Layout::TwoVectors => (
            0b1100000,
            0b1100000,
            "For two_vectors supply both [rg] and [ba].",
        ),
    };
    let mut present = 0;
    for (i, lane) in lanes.into_iter().enumerate() {
        let Some(lane) = lane else { continue };
        if allowed & (1 << i) == 0 {
            return Err(bad(lane.span(), fix));
        }
        present |= 1 << i;
        let pos = [
            0,
            1,
            2,
            3,
            if layout == Layout::NormalAg { 3 } else { 0 },
            0,
            2,
        ][i];
        let l = lane.get_ref();
        if let Some(f) = &l.from {
            let suffix = f
                .get_ref()
                .as_str()
                .filter(|s| crate::target_file::valid_ending(s))
                .ok_or_else(|| {
                    bad(
                        f.span(),
                        "Set from to an ending such as \"_detail\" using letters, digits and _.",
                    )
                })?;
            from[pos] = Some(suffix.to_ascii_lowercase());
        }
        if let Some(v) = &l.neutral {
            if i >= 4 {
                return Err(bad(v.span(), "Remove neutral from a vector table."));
            }
            neutral[i] = Some(
                v.get_ref()
                    .as_integer()
                    .and_then(|n| u8::try_from(n).ok())
                    .ok_or_else(|| bad(v.span(), "Set neutral to a whole number from 0 to 255."))?,
            );
        }
        if i == 4 {
            if let Some(k) = &l.kind {
                return Err(bad(k.span(), "Remove kind from [normal]."));
            }
            channels[pos] = Some(TangentX);
            channels[1] = Some(TangentY);
            if layout == Layout::NormalRgb {
                channels[2] = Some(TangentZ);
            }
            continue;
        }
        let kind = l.kind.as_ref().and_then(|k| k.get_ref().as_str());
        let span = || l.kind.as_ref().map_or_else(|| lane.span(), Spanned::span);
        if i >= 5 {
            vectors[i - 5] = match kind {
                Some("normal") => Renorm::RebuiltZ,
                Some("direction") => Renorm::Flat,
                _ => return Err(bad(span(), "Set kind to \"normal\" or \"direction\".")),
            };
            channels[pos] = Some(TangentX);
            channels[pos + 1] = Some(TangentY);
        } else {
            channels[i] = Some(match kind {
                Some("data") => Data,
                Some("roughness") => Roughness,
                Some("gloss") => Glossiness,
                Some("metallic") => Metallic,
                Some("height") => Height,
                Some("opacity") => Opacity,
                _ => return Err(bad(
                    span(),
                    "Set kind to data, roughness, gloss, metallic, height or opacity in quotes.",
                )),
            });
        }
    }
    if present == 0 || present & required != required {
        return Err(bad(doc.layout.span(), fix));
    }
    let normal_family = match layout {
        Layout::Values => None,
        Layout::NormalRgb => Some(NormalFamily::Tangent(
            channels[3].map_or(TangentGroup::Xyz, TangentGroup::XyzA),
        )),
        Layout::NormalAg => Some(NormalFamily::Tangent(TangentGroup::Xy)),
        Layout::TwoVectors => Some(NormalFamily::Dual(DualVector {
            first: vectors[0],
            second: vectors[1],
        })),
    };
    let mut variance_bake = false;
    if let Some(v) = doc.variance_bake {
        variance_bake = v
            .get_ref()
            .as_bool()
            .ok_or_else(|| bad(v.span(), "Use true or false for variance_bake."))?;
        if variance_bake && !channels.iter().flatten().any(|k| k.bake().is_some()) {
            return Err(bad(
                v.span(),
                "Turn variance_bake off or add a roughness or gloss lane.",
            ));
        }
    }
    let n = channels.iter().rposition(Option::is_some).unwrap() + 1;
    let encodings: Vec<_> = Format::ALL
        .into_iter()
        .filter(|&f| holds(f, n))
        .map(|f| (f, ColorTag::Unorm))
        .collect();
    let format = encodings
        .iter()
        .find(|(f, _)| Some(f.id()) == doc.format.get_ref().as_str())
        .map(|p| p.0)
        .ok_or_else(|| {
            bad(
                doc.format.span(),
                &format!(
                    "Choose a format that holds every declared channel: {}.",
                    encodings
                        .iter()
                        .map(|(f, _)| f.id())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )
        })?;
    let text = CustomType::unresolved(id);
    let guard = channels.map(|lane| lane.is_some_and(ChannelKind::keeps_extremes));
    Ok(TypeDef {
        id: text.id(),
        name: name.into(),
        layout,
        channels,
        from,
        neutral,
        format,
        weights,
        variance_bake,
        normal_family,
        sha256: crate::publish::sha256_hex(source.as_bytes()),
        text,
        encodings,
        defaults: serde_json::json!({
            "format": format,
            "color": {"content": "linear", "tag": "unorm"},
            "alpha": {"policy": "data", "exr_straight": true, "exact_opaque": guard[3]},
            "encoder": {"channel_guard": {
                "r": guard[0], "g": guard[1], "b": guard[2]
            }},
        }),
    })
}
