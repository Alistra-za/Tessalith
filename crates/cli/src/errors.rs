//! The error that ends a command (Note PT): the nearest valid name, and the JSON object `--json` adds on stdout.
//!
//! The hints on errors are added here and not where the engine words them, because such a text can also become an event
//! (`CFG-PRESET-SKIPPED`), and the event stream must not change. Only a skipped setting (`engine::config_clean`) carries
//! its hint from the engine.
use engine::api::EngineError;
use engine::codes::Code;
use engine::nearest::{allowed, did_you_mean, fields, types};

/// The end of `key` that can hold a misspelled field and the `.` before it. A key can be as long as a command line, so
/// what is too long to match any field is cut off first.
fn field_tail(key: &str) -> &str {
    let longest = fields().map(str::len).max().unwrap_or(0);
    let most = (longest..)
        .take_while(|n| n - allowed(*n) <= longest)
        .last()
        .unwrap_or(longest);
    let start = key.char_indices().rev().nth(most).map_or(0, |(at, _)| at);
    &key[start..]
}

/// The error for an unknown `--subtype` of `validate` and `presets show`, the one hint those commands give.
pub fn unknown_subtype(id: &str) -> EngineError {
    EngineError::Usage(format!(
        "--subtype {id}: unknown type{}",
        did_you_mean(id, types())
    ))
}

/// `message` with [`did_you_mean`]'s hint at the end of each line that names an unknown word.
pub fn explain(message: &str) -> String {
    message
        .split('\n')
        .map(|line| format!("{line}{}", hint(line)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn field_hint(word: &str, key: &str) -> String {
    if word.is_empty() {
        return String::new();
    }
    let file = key.starts_with("file:");
    let subtype = key.starts_with("subtype:");
    let choices = || {
        fields().filter(|&f| {
            (file || !f.starts_with("helper."))
                && (!subtype || !matches!(f, "subtype" | "reencode"))
        })
    };
    let completions: Vec<_> = choices()
        .filter(|&f| f != word && f.starts_with(word))
        .collect();
    if completions.is_empty() {
        did_you_mean(word, choices())
    } else {
        format!("; did you mean '{}'?", completions.join("', '"))
    }
}

fn hint(line: &str) -> String {
    let codes = || Code::ALL.iter().map(|c| c.as_str());
    // `<open>X<close>` at the end of the line. The last `open`, since the line can quote the argument before it.
    let named = |open: &str, close: &str| Some(line.strip_suffix(close)?.rsplit_once(open)?.1);

    if let Some(x) = named("unknown field '", "'") {
        if let Some(set) = line.strip_prefix("--set '") {
            field_hint(x, set)
        } else {
            did_you_mean(x, fields())
        }
    } else if let Some(x) = named("unknown type '", "'").or_else(|| named("unknown type \"", "\""))
    {
        // The engine quotes a `--set` value as typed, and a TOML string is typed with quotes of its own.
        did_you_mean(x.trim().trim_matches(['"', '\'']), types())
    } else if let Some(x) =
        named("unknown code '", "'").or_else(|| named("--allow ", ": unknown code"))
    {
        did_you_mean(x, codes())
    } else if let Some(set) = named("--set '", "': expected file:<glob>.<field>") {
        // Where the glob ends is unknown, since it can hold dots too, so each `.` is tried.
        let key = engine::overrides::split_set(set).map_or(set, |(key, _)| key);
        let tail = field_tail(key);
        for (at, _) in tail.match_indices('.') {
            let word = &tail[at + 1..];
            let hint = field_hint(word, key);
            let group = word.rsplit_once('.').is_some_and(|(prefix, _)| {
                fields().any(|f| {
                    f.strip_prefix(prefix)
                        .is_some_and(|tail| tail.starts_with('.'))
                })
            });
            if group || !hint.is_empty() {
                return hint;
            }
        }
        String::new()
    } else {
        serde_hint(line).unwrap_or_default()
    }
}

/// Serde's text, which lists the valid names itself: ``unknown field `X`, expected one of `a`, `b` ``, with
/// `` `a` or `b` `` for two names and `` `a` `` for one.
fn serde_hint(line: &str) -> Option<String> {
    let (_, rest) = line
        .split_once("unknown field `")
        .or_else(|| line.split_once("unknown variant `"))?;
    let (word, names) = rest.split_once("`, expected ")?;
    Some(did_you_mean(word, names.split('`').skip(1).step_by(2)))
}

/// Whether `args` hold the `--json` flag. Read from the raw arguments, because clap's own errors come before the flags
/// are parsed.
pub fn wants_json(args: impl IntoIterator<Item = std::ffi::OsString>) -> bool {
    args.into_iter()
        .take_while(|a| a != "--")
        .any(|a| a == "--json")
}

/// The error as the one JSON line that is on stdout after any events.
pub fn object(exit_code: i32, message: &str) -> serde_json::Value {
    serde_json::json!({
        "schema": engine::reports::REPORT_SCHEMA,
        "kind": "error",
        "exit_code": exit_code,
        "message": message,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explain_hints_only_the_line_that_names_the_word() {
        assert_eq!(
            explain(
                "preset parse error: bad.toml: unknown variant `difuse`, expected one of `diffuse`, `glow`\nin `subtypes`"
            ),
            "preset parse error: bad.toml: unknown variant `difuse`, expected one of `diffuse`, `glow`; did you mean 'diffuse'?\nin `subtypes`"
        );
        let hint = explain("--set 'alpha=blend': unknown field 'alpha'");
        for field in fields().filter(|f| f.starts_with("alpha.")) {
            assert!(hint.contains(field), "{hint}");
        }
        for typed in ["nrmal", "\"nrmal\"", "'nrmal'"] {
            let line = format!("--set 'subtype={typed}': unknown type '{typed}'");
            assert_eq!(explain(&line), format!("{line}; did you mean 'normal'?"));
        }
        for other in [
            "",
            "input not found: missing",
            "preset parse error: unknown field 'r'",
            "preset parse error: unknown field `r`, expected one of `format`, `resize`, `resize_floor`",
            "a\nb\n",
            "--set 'mips.bake_clamp=abc': invalid type: string \"abc\", expected f64",
            "--set 'file:**/x.png=1': expected file:<glob>.<field>",
        ] {
            assert_eq!(explain(other), other);
        }
    }

    /// A command line holds up to 32,767 chars, and each `.` of the tail costs a comparison with every field
    /// (`engine::nearest` holds what one costs).
    #[test]
    fn only_the_end_of_a_long_argument_is_compared() {
        let hinted = |key: &str| {
            let line = format!("--set 'file:{key}=1': expected file:<glob>.<field>");
            explain(&line) != line
        };
        let dots = ".".repeat(8192);
        assert!(!hinted(&format!("{dots}z")));
        let long = format!("{dots}mips.bake_clmp");
        assert!(hinted(&long));
        // The longest text that still means the longest field, 26 chars and 8 more, and the `.` before it.
        assert_eq!(field_tail(&long).len(), 35);
        assert!(hinted("x.encoder.bc7_flat_toleranceXXXXXXXX"));
        let unknown = format!("unknown field '{}'", "z".repeat(8192));
        assert_eq!(explain(&unknown), unknown);
    }

    #[test]
    fn the_json_flag_counts_only_before_a_double_dash() {
        let has = |args: &[&str]| wants_json(args.iter().map(std::ffi::OsString::from));
        assert!(has(&["sdc", "convert", "x", "--json"]));
        assert!(!has(&["sdc", "convert", "--", "--json"]));
        assert!(!has(&["sdc", "convert", "x"]));
    }
}
