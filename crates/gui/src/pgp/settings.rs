//! A set's JSON settings, by schema key path (`glint.screen_space_scale`). Colours are float arrays (AG133;
//! older 0–255 integer arrays read as value/255, `rgb_of`). Features and their mutual exclusion (spec §5.4).
use serde_json::Value;

pub type Settings = std::collections::BTreeMap<String, Value>;

/// Glint values a freshly enabled glint starts from (spec §4.3; TruePBR-Manager's widget values, which it then
/// overwrote with zeros). Three moved in Task 14b (DECISIONS AG123): a value outside the observed p1-p99 band is now the
/// observed median.
pub const GLINT_DEFAULTS: [(&str, f64); 4] = [
    ("glint.screen_space_scale", 1.5),
    ("glint.log_microfacet_density", 10.0),
    ("glint.microfacet_roughness", 1.0),
    ("glint.density_randomization", 5.0),
];

/// What a freshly enabled Fuzz starts from (AG133, owner 2026-10-15). In the owner's mod JSONs `fuzz.color` is
/// [0.08, 0.08, 0.08] 231 times, [0.04, 0.04, 0.04] 110 times and [1.25, 1.25, 1.25] 39 times.
pub const FUZZ_COLOR_DEFAULT: [f64; 3] = [0.08, 0.08, 0.08];
pub const FUZZ_WEIGHT_DEFAULT: f64 = 1.0;

/// Note NA5 (owner): the subsurface and coat keys whose unset value PGPatcher takes from a mesh field authored for
/// something else (`subsurface_color` and `coat_color` from the specular colour, `subsurface_opacity` and
/// `coat_strength` from lighting effect 1, `coat_roughness` and `coat_specular_level` from the multilayer parallax
/// thickness and refraction scale). While the feature is on, an unset one is written as this value. In the owner's
/// mod JSONs `subsurface_opacity` is 1 in 7620 of 7621 entries, `coat_strength` 1.0 in 137 of 154, `coat_roughness`
/// 1.0 in 148 of 154 and `coat_specular_level` 0.04 the most common; 0.04 is also CS's texture-set default.
pub const PBR_NUMBER_DEFAULTS: [(&str, f64); 4] = [
    ("subsurface_opacity", 1.0),
    ("coat_specular_level", 0.04),
    ("coat_roughness", 1.0),
    ("coat_strength", 1.0),
];

/// Note NA5: the colours `PBR_NUMBER_DEFAULTS` explains, written white while their feature is on and they are unset
/// (`subsurface_color` is [1, 1, 1] in 7488 of 7574 mod entries; CS's texture-set `coatColor` default is 1).
pub const PBR_WHITE_DEFAULTS: [&str; 2] = ["subsurface_color", "coat_color"];

/// Note NA6 (owner): emissive under PBR works differently from vanilla, and many meshes store a black emissive
/// colour because their vanilla shader could not use one. So an unset emissive colour is written [1, 1, 1, 1] and an
/// unset emissive scale 1 while emissive is live; `MESH_VALUE` asks for the mesh's own instead. In the owner's mod
/// JSONs [1, 1, 1, 1] and 1 are the most common values with emissive on.
pub const EMISSIVE_SCALE_DEFAULT: f64 = 1.0;

/// Note NA6: the stored value that makes a key fall back to the mesh's own value: the writer leaves the key out, so
/// PGPatcher keeps what the mesh has. Offered on `MESH_FALLBACK_KEYS`.
pub const MESH_VALUE: &str = "mesh";
pub const MESH_FALLBACK_KEYS: [&str; 2] = ["emissive_color", "emissive_scale"];

pub fn is_mesh(v: &Value) -> bool {
    v.as_str() == Some(MESH_VALUE)
}

/// Note NA6: key `key` stores `MESH_VALUE` and is one that offers it. Every reader goes through this, so a text key
/// whose value happens to be "mesh" stays a text value.
pub fn mesh_fallback(key: &str, v: &Value) -> bool {
    MESH_FALLBACK_KEYS.contains(&key) && is_mesh(v)
}

/// The value an unset number key of an enabled feature starts from (the card shows it, the writer writes it).
pub fn number_default(key: &str) -> Option<f64> {
    GLINT_DEFAULTS
        .iter()
        .chain(&[("fuzz.weight", FUZZ_WEIGHT_DEFAULT)])
        .chain(&PBR_NUMBER_DEFAULTS)
        .chain(&[("emissive_scale", EMISSIVE_SCALE_DEFAULT)])
        .find(|(k, _)| *k == key)
        .map(|(_, x)| *x)
}

/// The colour an unset colour key of an enabled feature has (the card shows it, the writer writes it): the fuzz
/// colour (AG133), and white for the subsurface and coat colours (NA5) and the emissive colour (NA6).
pub fn rgb_default(key: &str) -> Option<[f64; 3]> {
    if key == "fuzz.color" {
        Some(FUZZ_COLOR_DEFAULT)
    } else {
        (PBR_WHITE_DEFAULTS.contains(&key) || key == "emissive_color").then_some([1.0; 3])
    }
}

/// Note NA1: the value a number key with no default (`number_default`) starts from when it is first set (the JSON
/// editor's + menu, through `start_number`), where 0 would make the key do nothing. In the owner's 1394 mod JSONs
/// `smooth_angle` 75 is the most common. `uv_scale` and `inner_uv_scale` multiply the UVs and `auto_uv` divides by
/// its value, so 1 is neutral.
pub const START_NUMBERS: [(&str, f64); 4] = [
    ("smooth_angle", 75.0),
    ("auto_uv", 1.0),
    ("uv_scale", 1.0),
    ("inner_uv_scale", 1.0),
];

/// Note NA1: the colour a colour key starts from when it is first set. White, except the fuzz colour (AG133).
/// `emissive_color` is [1, 1, 1, 1] in 17 of the 43 emissive-on mod entries that set it (the most common), and
/// `subsurface_color` [1, 1, 1] in 7488 of 7574.
pub fn start_rgb(key: &str) -> [f64; 3] {
    rgb_default(key).unwrap_or([1.0; 3])
}

/// Note NA1: the start value of number key `key`: its default where it has one, else `START_NUMBERS`.
pub fn start_number(key: &str) -> Option<f64> {
    number_default(key).or_else(|| {
        START_NUMBERS
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, x)| *x)
    })
}

/// Note NA1: the values a switch turned on brings with it, stored in the set so the card shows them set. The export
/// already writes a default for an unset one while the feature is on (NA5, NA6), so the fill changes the export only
/// where a stored value is dead.
pub(crate) const COMPANIONS: &[(&str, &[&str])] = &[
    ("emissive", &["emissive_color", "emissive_scale"]),
    ("subsurface", &["subsurface_color", "subsurface_opacity"]),
    (FOLIAGE_KEY, &["subsurface_color", "subsurface_opacity"]),
    (
        "multilayer",
        &[
            "coat_color",
            "coat_strength",
            "coat_roughness",
            "coat_specular_level",
        ],
    ),
];

/// Note NS13: a stored 0 here is a value (a mirror coat, no specular), so the switch fills these only when unset.
const ZERO_IS_A_VALUE: [&str; 2] = ["coat_roughness", "coat_specular_level"];

/// A stored value that makes its feature do nothing: absent, null, a zero number or a colour whose three channels are
/// zero. Any other value (an invalid one included) is the user's and stays. A key that is `ZERO_IS_A_VALUE`
/// (`coat_roughness`, `coat_specular_level`) is dead only when absent or null: its zero is a real choice.
fn dead(v: Option<&Value>, kind: Option<&super::schema::KeyKind>, zero_is_a_value: bool) -> bool {
    use super::schema::KeyKind;
    // A value of the wrong kind for its key (an array where a number belongs, a number where a colour does) is the
    // user's, whatever it holds.
    let colour = matches!(kind, Some(KeyKind::Rgb | KeyKind::Rgba));
    match v {
        None | Some(Value::Null) => true,
        Some(Value::Number(n)) => !colour && !zero_is_a_value && n.as_f64() == Some(0.0),
        // Three real zero channels: a channel that is not a number makes the colour the user's, not black.
        Some(Value::Array(a)) => {
            colour && a.len() >= 3 && a.iter().take(3).all(|c| c.as_f64() == Some(0.0))
        }
        Some(_) => false,
    }
}

/// Whether companion `key` stored as `v` is dead (`dead` by the key's schema kind and zero rule): the one test the
/// visible value (`enable_fills`) and the raw stored value (`SetsDoc::fillable`) both go through.
pub(crate) fn key_is_dead(key: &str, v: Option<&Value>) -> bool {
    let kind = super::schema::spec(key).map(|s| s.kind);
    dead(v, kind.as_ref(), ZERO_IS_A_VALUE.contains(&key))
}

/// Note NA1: the edits that go with `edits` when one turns a switch on: each companion key of that switch whose value
/// in `own` (the set's settings) is dead and that `edits` does not set itself gets its start value. `unreadable`
/// names the keys whose stored value is the user's although `own` lacks it (a texture-set value of the wrong type):
/// they are never filled.
pub fn enable_fills(
    edits: &[(String, Option<Value>)],
    own: &Settings,
    unreadable: &[&str],
) -> Vec<(String, Option<Value>)> {
    let mut out: Vec<(String, Option<Value>)> = vec![];
    for &(switch, keys) in COMPANIONS {
        if !edits
            .iter()
            .any(|(k, v)| k == switch && *v == Some(Value::Bool(true)))
        {
            continue;
        }
        for &key in keys {
            // By the key's schema kind, so a number with no start value is left alone, never given a colour, and a
            // value of the wrong kind stays.
            let kind = super::schema::spec(key).map(|s| s.kind);
            let taken = edits.iter().chain(&out).any(|(k, _)| k == key);
            if taken || unreadable.contains(&key) || !key_is_dead(key, own.get(key)) {
                continue;
            }
            let v = match kind {
                Some(super::schema::KeyKind::Number(_)) => {
                    start_number(key).map(|x| serde_json::json!(x))
                }
                Some(super::schema::KeyKind::Rgb | super::schema::KeyKind::Rgba) => {
                    Some(serde_json::json!(start_rgb(key)))
                }
                _ => None,
            };
            if let Some(v) = v {
                out.push((key.to_string(), Some(v)));
            }
        }
    }
    out
}

/// The largest a colour channel may be (AG133): above 1.0 is real (fuzz.color 1.25 in 39 mod JSONs).
pub const RGB_MAX: f64 = 10.0;

/// A stored colour's channels as floats (AG133). Colours are stored as floats now; a colour whose channels are all
/// integers is the 0-255 form older projects stored, and reads as value/255. `None`: not an array of three or more.
pub fn rgb_of(v: &Value) -> Option<[f64; 3]> {
    let a = v.as_array().filter(|a| a.len() >= 3)?;
    let legacy = rgb_is_legacy(v);
    Some([0, 1, 2].map(|i| {
        let x = a[i].as_f64().unwrap_or(0.0);
        if legacy {
            x / 255.0
        } else {
            x
        }
    }))
}

/// What the writer accepts as a colour: an array whose first three channels are all numbers (NW10).
pub fn rgb_valid(v: &Value) -> bool {
    v.as_array()
        .is_some_and(|a| a.len() >= 3 && a.iter().take(3).all(Value::is_number))
}

/// Colour key `key` holds something the writer leaves out (NW10): a value that is not `rgb_valid` (a mesh fallback
/// aside), or a table, which the TOML reader flattens to `<key>.<child>` settings with no `<key>` of its own.
pub fn rgb_malformed(own: &Settings, key: &str) -> bool {
    match own.get(key).filter(|v| !v.is_null()) {
        Some(v) => !mesh_fallback(key, v) && !rgb_valid(v),
        None => {
            let child = format!("{key}.");
            own.range(child.clone()..)
                .next()
                .is_some_and(|(k, _)| k.starts_with(&child))
        }
    }
}

/// Every channel is an integer: the 0-255 form of projects before AG133.
pub fn rgb_is_legacy(v: &Value) -> bool {
    v.as_array()
        .is_some_and(|a| a.iter().take(3).all(|c| c.is_i64() || c.is_u64()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Feature {
    Emissive,
    Parallax,
    Subsurface,
    Hair,
    Multilayer,
    Glint,
    Fuzz,
}

/// The settings key that turns each feature on.
pub const FEATURE_KEYS: [(Feature, &str); 7] = [
    (Feature::Emissive, "emissive"),
    (Feature::Parallax, "parallax"),
    (Feature::Subsurface, "subsurface"),
    (Feature::Hair, "hair"),
    (Feature::Multilayer, "multilayer"),
    (Feature::Glint, "glint_on"),
    (Feature::Fuzz, "fuzz_on"),
];

pub fn feature_key(f: Feature) -> &'static str {
    FEATURE_KEYS
        .iter()
        .find(|(g, _)| *g == f)
        .map(|(_, k)| *k)
        .expect("every feature has a key")
}

pub fn feature_on(s: &Settings, f: Feature) -> bool {
    s.get(feature_key(f))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// Pairs that cannot both be on (owner, 2026-10-10). The relation is symmetric.
const EXCLUSIVE: [(Feature, Feature); 10] = {
    use Feature::*;
    [
        (Hair, Multilayer),
        (Hair, Glint),
        (Hair, Fuzz),
        (Hair, Emissive),
        (Hair, Parallax),
        (Hair, Subsurface),
        (Multilayer, Subsurface),
        (Multilayer, Glint),
        (Multilayer, Fuzz),
        (Glint, Fuzz),
    ]
};

/// The feature, currently on, that rules `f` out; `None` when `f` may be turned on. The control for `f` is greyed
/// with "off: <feature> is on" while this is `Some`.
pub fn blocked_by(s: &Settings, f: Feature) -> Option<Feature> {
    EXCLUSIVE.iter().find_map(|&(a, b)| {
        if a == f && feature_on(s, b) {
            Some(b)
        } else if b == f && feature_on(s, a) {
            Some(a)
        } else {
            None
        }
    })
}

/// PBR grass design §4.3 (rulings R2, R3): the settings a `pbr_grass` set shows, checks and exports: the keys the
/// grass shader ignores are dropped. Subsurface for an `_s` comes from the auto flags, which switch on no key this
/// view drops (`SsHint::grass`, DECISIONS AS8).
pub fn grass_view(s: &mut Settings) {
    s.retain(|k, _| !super::schema::grass_ignores(k));
}

/// The TruePBR card's Subsurface selector (owner, 2026-10-14; DECISIONS AG101): `subsurface` is Standard,
/// `subsurface_foliage` is Foliage, and both stored is a conflict that is shown, never rewritten.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubMode {
    Off,
    Standard,
    Foliage,
    Conflict,
}

pub const FOLIAGE_KEY: &str = "subsurface_foliage";

pub fn sub_mode(s: &Settings) -> SubMode {
    let on = |k| s.get(k).and_then(Value::as_bool) == Some(true);
    match (on("subsurface"), on(FOLIAGE_KEY)) {
        (false, false) => SubMode::Off,
        (true, false) => SubMode::Standard,
        (false, true) => SubMode::Foliage,
        (true, true) => SubMode::Conflict,
    }
}

/// Whether the "Subsurface settings" group (colour, opacity) applies: both kinds read `SubsurfaceColor` and
/// `Thickness` (CS `PBR.hlsli:174-187`). Hair and multilayer rule it out.
pub fn subsurface_group_open(s: &Settings) -> bool {
    sub_mode(s) != SubMode::Off && blocked_by(s, Feature::Subsurface).is_none()
}

/// The settings edits for choosing `mode` (`None` removes the key). It never stores both keys. Off stores an
/// explicit `subsurface: false` while the set has an `_s` (`auto_s`), so the auto value stays off (AJ8); the writer
/// still writes no `false` (OnlyTrue).
pub fn sub_edits(mode: SubMode, auto_s: bool) -> Vec<(&'static str, Option<Value>)> {
    let t = Some(Value::Bool(true));
    match mode {
        SubMode::Standard => vec![("subsurface", t), (FOLIAGE_KEY, None)],
        SubMode::Foliage => vec![(FOLIAGE_KEY, t), ("subsurface", None)],
        _ => vec![
            ("subsurface", auto_s.then_some(Value::Bool(false))),
            (FOLIAGE_KEY, None),
        ],
    }
}
