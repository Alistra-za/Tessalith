//! The error that ends a command (Note PT): the nearest valid name, and the JSON object `--json` adds on stdout.
//!
//! The hints are added here and not where the engine words its errors, because such a text can also become an event
//! (`CFG-PRESET-SKIPPED`), and the event stream must not change.
use engine::codes::Code;
use engine::config::Subtype;
use engine::overrides::FIELD_PATHS;

/// `; did you mean 'x'?` for the one name in `known` closest to `word`, or nothing: when none is close, and when two
/// are equally close.
pub fn did_you_mean<'a>(word: &str, known: impl IntoIterator<Item = &'a str>) -> String {
    let word: Vec<char> = word.chars().collect();
    // Two edits turn a word this short into most others.
    if word.len() < 4 {
        return String::new();
    }
    let limit = (word.len() / 4).max(2);
    let distance_to = |name: &str| {
        let whole = Some(distance(&word, name)).filter(|d| *d <= limit);
        // `bake_clamp` for `mips.bake_clamp`.
        let last = name
            .rsplit_once('.')
            .filter(|_| !word.contains(&'.'))
            .map(|(_, segment)| distance(&word, segment))
            .filter(|d| *d <= 1);
        whole.into_iter().chain(last).min()
    };
    let near: Vec<(usize, &str)> = known
        .into_iter()
        .filter_map(|name| Some((distance_to(name)?, name)))
        .collect();
    let lowest = near.iter().map(|(d, _)| *d).min();
    let mut closest = near.iter().filter(|(d, _)| Some(*d) == lowest);
    match (closest.next(), closest.next()) {
        (Some((_, name)), None) => format!("; did you mean '{name}'?"),
        _ => String::new(),
    }
}

/// The Levenshtein distance, in chars.
fn distance(a: &[char], b: &str) -> usize {
    let mut row: Vec<usize> = (0..=a.len()).collect();
    for (j, cb) in b.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = j + 1;
        for (i, ca) in a.iter().enumerate() {
            let replaced = diagonal + usize::from(*ca != cb);
            diagonal = row[i + 1];
            row[i + 1] = replaced.min(diagonal + 1).min(row[i] + 1);
        }
    }
    row[a.len()]
}

/// `message` with [`did_you_mean`]'s hint at the end of each line that names an unknown word.
pub fn explain(message: &str) -> String {
    message
        .split('\n')
        .map(|line| format!("{line}{}", hint(line)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn hint(line: &str) -> String {
    let fields = || FIELD_PATHS.iter().copied();
    let types = || Subtype::ALL.into_iter().map(Subtype::id);
    let codes = || Code::ALL.iter().map(|c| c.as_str());
    // `<open>X<close>` at the end of the line. The last `open`, since the line can quote the argument before it.
    let named = |open: &str, close: &str| Some(line.strip_suffix(close)?.rsplit_once(open)?.1);

    if let Some(x) = named("unknown field '", "'") {
        did_you_mean(x, fields())
    } else if let Some(x) = named("unknown type '", "'")
        .or_else(|| named("unknown type \"", "\""))
        .or_else(|| named("--subtype ", ": unknown type"))
    {
        did_you_mean(x, types())
    } else if let Some(x) =
        named("unknown code '", "'").or_else(|| named("--allow ", ": unknown code"))
    {
        did_you_mean(x, codes())
    } else if let Some(set) = named("--set 'file:", "': expected file:<glob>.<field>") {
        // Where the glob ends is unknown, since it can hold dots too, so each `.` is tried.
        let key = set.split_once('=').map_or(set, |(key, _)| key);
        key.match_indices('.')
            .map(|(at, _)| did_you_mean(&key[at + 1..], fields()))
            .find(|h| !h.is_empty())
            .unwrap_or_default()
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

/// The error as one JSON line on stdout, after any events.
pub fn object(exit_code: i32, message: &str) {
    out!(
        "{}",
        serde_json::json!({
            "schema": engine::reports::REPORT_SCHEMA,
            "kind": "error",
            "exit_code": exit_code,
            "message": message,
        })
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_name_is_close_and_alone() {
        let fields = || FIELD_PATHS.iter().copied();
        let types = || Subtype::ALL.into_iter().map(Subtype::id);
        let codes = || Code::ALL.iter().map(|c| c.as_str());
        let said = |name: &str| format!("; did you mean '{name}'?");
        for (word, name) in [
            ("mips.bake_clmp", "mips.bake_clamp"),
            ("bake_clamp", "mips.bake_clamp"),
            ("bake_clmp", "mips.bake_clamp"),
            ("colour.tag", "color.tag"),
            ("color_tag", "color.tag"),
            ("effort", "encoder.effort"),
            ("rezise", "resize"),
        ] {
            assert_eq!(did_you_mean(word, fields()), said(name), "{word}");
        }
        for word in [
            "target",
            "resize_reference",
            "garbage",
            "weights",
            "alpha",
            "tag",
        ] {
            assert_eq!(did_you_mean(word, fields()), "", "{word}");
        }
        for (word, name) in [
            ("nrmal", "normal"),
            ("rmaso", "rmaos"),
            ("difuse", "diffuse"),
        ] {
            assert_eq!(did_you_mean(word, types()), said(name), "{word}");
        }
        for word in ["nope", "albedo", "hair", "no_such_subtype"] {
            assert_eq!(did_you_mean(word, types()), "", "{word}");
        }
        assert_eq!(did_you_mean("DIM-SMAL", codes()), said("DIM-SMALL"));
        for word in ["NOPE", "NOT-A-CODE", "CHK-RANGE", "LOSS-ALPHA"] {
            assert_eq!(did_you_mean(word, codes()), "", "{word}");
        }
        let formats = ["bc1", "bc3", "bc4", "bc5", "bc6h_uf16", "bc7", "rgba8"];
        assert_eq!(did_you_mean("bc9", formats), "");
        // Two names at the same distance, long enough to match either.
        assert_eq!(did_you_mean("slot9", ["slot1", "slot2"]), "");
        let mips = ["levels", "filter", "bake_clamp", "coverage"];
        assert_eq!(did_you_mean("bake_clmp", mips), said("bake_clamp"));
    }

    #[test]
    fn explain_hints_only_the_line_that_names_the_word() {
        assert_eq!(
            explain(
                "preset parse error: bad.toml: unknown variant `difuse`, expected one of `diffuse`, `glow`\nin `subtypes`"
            ),
            "preset parse error: bad.toml: unknown variant `difuse`, expected one of `diffuse`, `glow`; did you mean 'diffuse'?\nin `subtypes`"
        );
        assert_eq!(
            explain("--subtype nrmal: unknown type"),
            "--subtype nrmal: unknown type; did you mean 'normal'?"
        );
        for other in [
            "",
            "input not found: missing",
            "a\nb\n",
            "--set 'mips.bake_clamp=abc': invalid type: string \"abc\", expected f64",
            "--set 'file:**/x.png=1': expected file:<glob>.<field>",
        ] {
            assert_eq!(explain(other), other);
        }
    }

    #[test]
    fn the_json_flag_counts_only_before_a_double_dash() {
        let has = |args: &[&str]| wants_json(args.iter().map(std::ffi::OsString::from));
        assert!(has(&["sdc", "convert", "x", "--json"]));
        assert!(!has(&["sdc", "convert", "--", "--json"]));
        assert!(!has(&["sdc", "convert", "x"]));
    }
}
