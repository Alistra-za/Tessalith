//! The known name closest to a misspelt one (Note PT): the hint of the CLI's errors and of a skipped setting.
use crate::config::Subtype;
use crate::overrides::{CHANNEL_GUARD_A, FIELD_PATHS};

/// Two edits turn a word shorter than this into most others.
const SHORT: usize = 4;

/// The one name in `known` closest to `word`, or `None`: when none is close, and when two are equally close.
pub fn nearest<'a>(word: &str, known: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let word: Vec<char> = word.chars().collect();
    let most = if word.len() < SHORT {
        1
    } else {
        allowed(word.len())
    };
    // The distance is at least the difference in length, so a name too long or too short is not compared.
    let within = |name: &str, limit: usize| {
        (word.len().abs_diff(name.chars().count()) <= limit)
            .then(|| distance(&word, name))
            .filter(|d| *d <= limit)
    };
    let distance_to = |name: &str| {
        let whole = within(name, most);
        // `bake_clamp` for `mips.bake_clamp`.
        let last = name
            .rsplit_once('.')
            .filter(|_| !word.contains(&'.'))
            .and_then(|(_, segment)| within(segment, 1));
        whole.into_iter().chain(last).min()
    };
    let near: Vec<(usize, &str)> = known
        .into_iter()
        .filter_map(|name| Some((distance_to(name)?, name)))
        .collect();
    let lowest = near.iter().map(|(d, _)| *d).min();
    let mut closest = near.iter().filter(|(d, _)| Some(*d) == lowest);
    match (closest.next(), closest.next()) {
        (Some((_, name)), None) => Some(name),
        _ => None,
    }
}

/// Completing a field prefix takes precedence over spelling correction. Only spelling needs the length guard.
pub fn did_you_mean<'a>(word: &str, known: impl IntoIterator<Item = &'a str>) -> String {
    if word.is_empty() {
        return String::new();
    }
    let mut completions = Vec::new();
    let names = known.into_iter().inspect(|&name| {
        if name != word && name.starts_with(word) && fields().any(|field| field == name) {
            completions.push(name);
        }
    });
    let closest = nearest(word, names);
    if !completions.is_empty() {
        return format!("; did you mean '{}'?", completions.join("', '"));
    }
    closest
        .filter(|_| word.chars().take(SHORT).count() == SHORT)
        .map_or_else(String::new, |name| format!("; did you mean '{name}'?"))
}

/// The largest distance at which a word of `chars` chars still means a name.
pub fn allowed(chars: usize) -> usize {
    (chars / 4).max(2)
}

/// Every field `--set` takes.
pub fn fields() -> impl Iterator<Item = &'static str> {
    FIELD_PATHS.iter().copied().chain([CHANNEL_GUARD_A])
}

/// Every type's id.
pub fn types() -> impl Iterator<Item = &'static str> {
    Subtype::ALL.into_iter().map(Subtype::id)
}

#[cfg(test)]
thread_local! {
    /// The steps `distance` took on this thread.
    static STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The Levenshtein distance, in chars.
fn distance(a: &[char], b: &str) -> usize {
    #[cfg(test)]
    STEPS.set(STEPS.get() + a.len() * b.len());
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codes::Code;

    #[test]
    fn the_nearest_name_is_close_and_alone() {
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
            // 14 chars allow three edits.
            ("encoder.effxxx", "encoder.effort"),
        ] {
            assert_eq!(did_you_mean(word, fields()), said(name), "{word}");
        }
        for word in [
            "target",
            "resize_reference",
            "garbage",
            "weights",
            "tag",
            // Four edits, and 15 chars allow three.
            "encoder.effxxxx",
        ] {
            assert_eq!(did_you_mean(word, fields()), "", "{word}");
        }
        let hint = did_you_mean("alpha", fields());
        for field in fields().filter(|f| f.starts_with("alpha.")) {
            assert!(hint.contains(field), "{hint}");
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

    /// A short word is one edit from its name at most: `skp` means `skip`, `zip` doesn't.
    #[test]
    fn a_short_word_has_a_nearest_name_but_no_hint() {
        let export = ["also", "skip", "names", "legacy"];
        assert_eq!(nearest("skp", export), Some("skip"));
        assert_eq!(nearest("zip", export), None);
        assert_eq!(did_you_mean("skp", export), "");
    }

    /// A word as long as a command line is compared with no name.
    #[test]
    fn a_long_word_costs_no_comparison() {
        STEPS.set(0);
        assert_eq!(nearest(&"z".repeat(8192), fields()), None);
        assert_eq!(STEPS.get(), 0);
        // The longest text that still means the longest field: 26 chars and 8 more.
        assert_eq!(
            nearest("encoder.bc7_flat_toleranceXXXXXXXX", fields()),
            Some("encoder.bc7_flat_tolerance")
        );
        // What one hint costs: `sdc` asks once per dot in the tail of an argument (`cli::errors::field_tail`).
        assert!(STEPS.get() < 30_000, "{}", STEPS.get());
    }
}
