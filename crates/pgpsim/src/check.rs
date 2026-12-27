//! PGPatcher 2.x reads a patch key only when it has its JSON type and ignores it otherwise [Src 2.2.0 TP:52-57,
//! 744-1235]; the accessors in `json.rs` do that. The match keys are still read with nlohmann `get<std::string>()`,
//! which throws [Src 2.2.0 TP:242, 256, 265, 280, 534, 594, 608-609, 618]: those are the only type failures left.
use crate::json::flag;
use serde_json::{Map, Value};

/// The match keys 2.x still reads without a type check.
const MATCH_KEYS: &[&str] = &[
    "texture",
    "match_normal",
    "match_diffuse",
    "rename",
    "path_contains",
    "nif_filter",
    "match1",
    "match2",
    "match3",
    "match4",
    "match5",
    "match6",
    "match7",
    "match8",
];

/// `t` carries its article ("a string", "an array").
fn crashes(k: &str, t: &str) -> String {
    format!("{}: {k} is not {t}", crate::CRASHES)
}

/// The first match key that is not a string (a load or `shouldApply` throw).
pub(crate) fn match_key_error(e: &Map<String, Value>) -> Option<String> {
    MATCH_KEYS
        .iter()
        .find(|k| e.get(**k).is_some_and(|v| !v.is_string()))
        .map(|k| crashes(k, "a string"))
}

/// A multilayer entry's `coat_color` that is an object of 3+ keys: `size() >= 3` passes, then `[0]` throws
/// [Src 2.2.0 TP:1108-1110; measured T6].
pub(crate) fn coat_error(e: &Map<String, Value>) -> Option<String> {
    let throws = flag(e, "multilayer")
        && e.get("coat_color")
            .and_then(Value::as_object)
            .is_some_and(|o| o.len() >= 3);
    throws.then(|| crashes("coat_color", "an array"))
}

/// PGPatcher 2.2 `unsignedFromJSON`: `Some` only for a JSON number that is a whole value in 0..=max (an integral
/// float counts). Booleans, strings, fractions, negatives and out-of-range values are `None` (ignored, never thrown).
pub(crate) fn uint_in(v: &Value, max: u32) -> Option<u32> {
    if !v.is_number() {
        return None;
    }
    v.as_f64()
        .filter(|f| f.fract() == 0.0 && (0.0..=f64::from(max)).contains(f))
        .map(|f| f as u32)
}

#[cfg(test)]
mod tests {
    use super::uint_in;
    use serde_json::json;

    #[test]
    fn uint_in_is_unsigned_from_json() {
        assert_eq!(uint_in(&json!(0), 255), Some(0));
        assert_eq!(uint_in(&json!(255), 255), Some(255));
        assert_eq!(
            uint_in(&json!(8.0), 255),
            Some(8),
            "an integral float counts"
        );
        for bad in [
            json!(256),
            json!(-1),
            json!(1.5),
            json!(-0.5),
            json!("8"),
            json!(true),
            json!(null),
        ] {
            assert_eq!(uint_in(&bad, 255), None, "{bad}");
        }
    }
}
