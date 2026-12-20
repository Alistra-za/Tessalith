//! What Create stores as it is, and the file flags it sets, by a stored name's top-level folder (Note IL6). The
//! stored names here are Create's: `\`-separated and ASCII-lowercased.
use std::collections::HashSet;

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

/// The key a rule, a picked file and a walked file are compared by: components split on `\` or `/`,
/// each ASCII-lowercased, joined with `\`. Err for a name that is empty, has an empty component, a `.` or
/// `..` component, a leading or trailing separator, or a non-ASCII character.
pub fn exclude_key(name: &str) -> Result<String, String> {
    let bad = |why: &str| Err(format!("\"{name}\" {why}"));
    if name.is_empty() {
        return bad("is empty");
    }
    if !name.is_ascii() {
        return bad("is not ASCII");
    }
    if name.starts_with(['\\', '/']) || name.ends_with(['\\', '/']) {
        return bad("starts or ends with a separator");
    }
    let mut key = String::with_capacity(name.len());
    for part in name.split(['\\', '/']) {
        if part.is_empty() {
            return bad("has two separators in a row");
        }
        if part == "." || part == ".." {
            return bad("has a . or .. part");
        }
        if !key.is_empty() {
            key.push('\\');
        }
        key.push_str(part);
    }
    key.make_ascii_lowercase();
    Ok(key)
}

/// The key of a rule: `exclude_key`, except that one trailing separator names the folder and all below it, so
/// `textures\` keys as `textures\**` (Note IW1). Errors quote the rule less that separator, except for a rule that
/// is only one separator, which is quoted as typed.
pub fn rule_key(rule: &str) -> Result<String, String> {
    match rule.strip_suffix(['\\', '/']) {
        // A lone separator keeps its own error, which quotes it as typed.
        Some(folder) if !folder.is_empty() => exclude_key(folder).map(|k| format!("{k}\\**")),
        _ => exclude_key(rule),
    }
}

/// Err (with the rule in the text) for a rule `rule_key` refuses, or one with `**` inside a component (`a**b`).
pub fn check_exclude(rule: &str) -> Result<(), String> {
    let key = rule_key(rule).map_err(|e| format!("the rule {e}"))?;
    if key.split('\\').any(|p| p != "**" && p.contains("**")) {
        return Err(format!(
            "the rule \"{rule}\" has ** inside a part; ** stands alone between separators"
        ));
    }
    Ok(())
}

/// `key` is a walked file's `exclude_key`. True when `key` is in `files`, or a rule of `rules` matches it and
/// no rule of `except` does. All three lists are already checked and keyed.
///
/// In a rule, `*` is any run of characters inside one part, `?` one character inside one part, and a part that is
/// exactly `**` stands for zero or more whole parts. A rule of one part is matched against the key's last part at
/// any depth (`*.psd`, `thumbs.db`); a rule of two or more parts against the whole key (`source\**`).
pub fn excluded(rules: &[String], except: &[String], files: &[String], key: &str) -> bool {
    let hit = |rule: &String| rule_matches(rule, key);
    files.iter().any(|f| f == key) || (rules.iter().any(hit) && !except.iter().any(hit))
}

/// Which list a rule came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleKind {
    Exclude,
    Except,
}

/// Where a one-part rule matched a folder of a walked file: the stored name's first part, or a deeper one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderAt {
    Top,
    Nested,
}

/// One rule's count over a run's walked files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleHit {
    /// The rule as given, before keying.
    pub rule: String,
    pub files: usize,
    pub folder: Option<FolderAt>,
}

/// Every Exclude and Except rule's count, each list in given order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleHits {
    pub exclude: Vec<RuleHit>,
    pub except: Vec<RuleHit>,
}

/// The eligible files a run left out: by an Exclude rule, and picked by hand.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LeftOut {
    pub by_pattern: usize,
    pub picked: usize,
}

/// A walked file's exclusion decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Keep,
    Picked,
    Pattern,
}

impl RuleHits {
    pub(crate) fn new(exclude: &[String], except: &[String]) -> RuleHits {
        let hits = |list: &[String]| {
            list.iter()
                .map(|r| RuleHit {
                    rule: r.clone(),
                    files: 0,
                    folder: None,
                })
                .collect()
        };
        RuleHits {
            exclude: hits(exclude),
            except: hits(except),
        }
    }

    /// The exclusion decision for one walked key, counting hits in the same pass; `Picked` wins over an Except rule.
    /// `files` is the picked keys as a set, so a walked file costs one lookup, not a scan of every pick.
    pub(crate) fn decide(
        &mut self,
        rules: &[String],
        except: &[String],
        files: &HashSet<String>,
        key: &str,
    ) -> Decision {
        let picked = files.contains(key);
        // Every rule is tried, without stopping at the first match, so a rule that only overlaps another still counts.
        let mut matched = false;
        for (hit, rule) in self.exclude.iter_mut().zip(rules) {
            if rule_matches(rule, key) {
                hit.files += 1;
                matched = true;
            }
            hit.note_folder(rule, key);
        }
        let mut saved = false;
        // A picked file stays out whatever an Except rule says (IL6), so it saves nothing; only a file an Exclude rule
        // matched and an Except rule could save counts or gives a folder hint.
        let savable = matched && !picked;
        for (hit, rule) in self.except.iter_mut().zip(except) {
            if matched && rule_matches(rule, key) {
                saved = true;
                hit.files += usize::from(savable);
            }
            if savable {
                hit.note_folder(rule, key);
            }
        }
        if picked {
            Decision::Picked
        } else if matched && !saved {
            Decision::Pattern
        } else {
            Decision::Keep
        }
    }

    /// One warning per rule with `files == 0`: Exclude rules first, each list in given order.
    pub fn unmatched(&self) -> Vec<String> {
        let exclude = self.exclude.iter().map(|h| (h, RuleKind::Exclude));
        let except = self.except.iter().map(|h| (h, RuleKind::Except));
        exclude
            .chain(except)
            .filter(|(h, _)| h.files == 0)
            .map(|(h, kind)| {
                let mut w = match kind {
                    RuleKind::Exclude => {
                        format!(
                            "Exclude rule \"{}\" matched no file in a sub-folder",
                            h.rule
                        )
                    }
                    RuleKind::Except => {
                        format!("Except rule \"{}\" matched no excluded file", h.rule)
                    }
                };
                if let Some(hint) = rule_hint(&h.rule, h.folder) {
                    w.push_str("; ");
                    w.push_str(&hint);
                }
                w
            })
            .collect()
    }
}

impl RuleHit {
    /// Records where a one-part rule matches a folder part of `key` (every part but the last); `Top` wins.
    fn note_folder(&mut self, rule: &str, key: &str) {
        if self.folder == Some(FolderAt::Top) || rule.contains('\\') {
            return;
        }
        let Some((folders, _)) = key.rsplit_once('\\') else {
            return;
        };
        let matches = |part: &str| glob(rule.as_bytes(), part.as_bytes());
        let mut parts = folders.split('\\');
        if parts.next().is_some_and(matches) {
            self.folder = Some(FolderAt::Top);
        } else if self.folder.is_none() && parts.any(matches) {
            // Once `Nested`, only a first part can still change the hint.
            self.folder = Some(FolderAt::Nested);
        }
    }
}

/// A folder name (`Top` or `Nested`), then a full path (`:`), then `[` or `]`.
pub fn rule_hint(rule: &str, folder: Option<FolderAt>) -> Option<String> {
    Some(match folder {
        Some(FolderAt::Top) => format!("for a folder, write {rule}\\**"),
        Some(FolderAt::Nested) => format!("for a folder, write **\\{rule}\\**"),
        None if rule.contains(':') => {
            "a rule is a path below the folder being packed, not a full path".into()
        }
        None if rule.contains(['[', ']']) => "only * and ? are wildcards".into(),
        None => return None,
    })
}

fn rule_matches(rule: &str, key: &str) -> bool {
    if rule.contains('\\') {
        parts_match(rule, key)
    } else {
        let last = key.rsplit('\\').next().unwrap_or(key);
        glob(rule.as_bytes(), last.as_bytes())
    }
}

/// Matches the whole key, with a DP row of reachable path prefixes after each rule component.
fn parts_match(rule: &str, key: &str) -> bool {
    let mut patterns = rule.split('\\');
    let mut parts = key.split('\\');
    // Scan the anchored prefix without allocating. A trailing double star matches any remainder.
    loop {
        match patterns.next() {
            Some("**") if patterns.clone().next().is_none() => return true,
            Some("**") => break,
            Some(pattern)
                if parts
                    .next()
                    .is_some_and(|p| glob(pattern.as_bytes(), p.as_bytes())) => {}
            Some(_) => return false,
            None => return parts.next().is_none(),
        }
    }
    // The first double star makes every remaining prefix reachable. A walked key is at most 255 bytes (`check_name`),
    // so at most 128 parts: its row fits on the stack, which `decide` needs once per rule per walked file.
    let len = parts.clone().count() + 1;
    let mut stack = [true; 129];
    let mut heap;
    let reachable: &mut [bool] = if len <= stack.len() {
        &mut stack[..len]
    } else {
        heap = vec![true; len];
        &mut heap
    };
    for pattern in patterns {
        if pattern == "**" {
            for index in 1..reachable.len() {
                reachable[index] |= reachable[index - 1];
            }
        } else {
            // A regular component consumes exactly one part, using the previous row's shorter prefix.
            for (index, part) in (1..reachable.len()).rev().zip(parts.clone().rev()) {
                reachable[index] =
                    reachable[index - 1] && glob(pattern.as_bytes(), part.as_bytes());
            }
            reachable[0] = false;
        }
    }
    reachable[reachable.len() - 1]
}

/// One part against a pattern of literal bytes, `?` (one byte) and `*` (any run); both are ASCII.
fn glob(pattern: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t) = (0, 0);
    // The last `*` seen, and the text position it was tried from.
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some(b'*') => {
                star = Some((p, t));
                p += 1;
            }
            Some(&c) if c == b'?' || c == text[t] => {
                p += 1;
                t += 1;
            }
            _ => match star {
                // Let the last `*` take one more byte.
                Some((sp, st)) => {
                    star = Some((sp, st + 1));
                    p = sp + 1;
                    t = st + 1;
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == b'*')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(list: &[&str]) -> Vec<String> {
        list.iter().map(|r| exclude_key(r).unwrap()).collect()
    }

    fn none() -> HashSet<String> {
        HashSet::new()
    }

    fn given(list: &[&str]) -> Vec<String> {
        list.iter().map(|r| r.to_string()).collect()
    }

    #[test]
    fn decide_counts_and_decides_in_one_pass() {
        let exclude = ["*.psd", r"source\**", "textures", "archive"];
        let except = [r"source\keep.txt"];
        let picked = [r"source\keep.txt"];
        let (rules, saves, files) = (keys(&exclude), keys(&except), keys(&picked));
        let set: HashSet<String> = files.iter().cloned().collect();
        let mut hits = RuleHits::new(&given(&exclude), &given(&except));
        let mut decide = |key: &str| {
            let d = hits.decide(&rules, &saves, &set, key);
            assert_eq!(
                d != Decision::Keep,
                excluded(&rules, &saves, &files, key),
                "{key}"
            );
            d
        };
        assert_eq!(decide(r"source\keep.txt"), Decision::Picked);
        assert_eq!(decide(r"source\art.psd"), Decision::Pattern);
        assert_eq!(decide(r"textures\a.dds"), Decision::Keep);
        assert_eq!(decide(r"meshes\archive\wall.nif"), Decision::Keep);
        fn counts(list: &[RuleHit]) -> Vec<(&str, usize, Option<FolderAt>)> {
            list.iter()
                .map(|h| (h.rule.as_str(), h.files, h.folder))
                .collect()
        }
        // `source\art.psd` counts for both rules it matches; the picked `keep.txt` counts for `source\**` only.
        assert_eq!(
            counts(&hits.exclude),
            [
                ("*.psd", 1, None),
                (r"source\**", 2, None),
                ("textures", 0, Some(FolderAt::Top)),
                ("archive", 0, Some(FolderAt::Nested)),
            ]
        );
        assert_eq!(counts(&hits.except), [(r"source\keep.txt", 0, None)]);
        let hint = rule_hint("archive", Some(FolderAt::Nested)).unwrap();
        assert_eq!(hint, r"for a folder, write **\archive\**");
        assert_eq!(
            hits.unmatched(),
            [
                r#"Exclude rule "textures" matched no file in a sub-folder; for a folder, write textures\**"#,
                r#"Exclude rule "archive" matched no file in a sub-folder; for a folder, write **\archive\**"#,
                r#"Except rule "source\keep.txt" matched no excluded file"#,
            ]
        );

        // The hinted form excludes the file; the `Top` form would not.
        let wall = r"meshes\archive\wall.nif";
        let mut fed = RuleHits::new(&given(&[r"**\archive\**"]), &[]);
        let nested = keys(&[r"**\archive\**"]);
        assert_eq!(fed.decide(&nested, &[], &none(), wall), Decision::Pattern);
        assert_eq!(fed.exclude[0].files, 1);
        let top = keys(&[r"archive\**"]);
        let mut fed = RuleHits::new(&given(&[r"archive\**"]), &[]);
        assert_eq!(fed.decide(&top, &[], &none(), wall), Decision::Keep);
    }

    /// H05 cost check by derivation (D1): 10,000 entries and 1,000 picks. Each `decide` is one set lookup for the pick,
    /// not a scan of the 1,000 picked keys (9,500,500 string comparisons over the loop before), and every ordinary
    /// rule is still tried, so a picked file still counts for the rules it matches.
    #[test]
    fn decide_over_many_entries_and_picks() {
        let key = |i: usize| {
            format!(
                r"meshes\g{}\f{i}.{}",
                i % 50,
                ["txt", "psd"][usize::from(i.is_multiple_of(7))]
            )
        };
        let rules = keys(&["*.psd"]);
        let saves = keys(&[r"g1\**"]);
        let files: Vec<String> = (0..10_000usize).filter(|i| i % 10 == 3).map(key).collect();
        assert_eq!(files.len(), 1000);
        let set: HashSet<String> = files.into_iter().collect();
        let mut hits = RuleHits::new(&given(&["*.psd"]), &given(&[r"g1\**"]));
        let mut seen = [0usize; 3];
        for i in 0..10_000 {
            let d = hits.decide(&rules, &saves, &set, &key(i));
            seen[d as usize] += 1;
        }
        let psd = (0..10_000usize).filter(|i| i.is_multiple_of(7)).count();
        let picked = (0..10_000usize).filter(|i| i % 10 == 3).count();
        let pattern = (0..10_000usize)
            .filter(|i| i.is_multiple_of(7) && i % 10 != 3)
            .count();
        assert_eq!((seen[1], seen[2]), (picked, pattern));
        assert_eq!(seen[0], 10_000 - picked - pattern);
        assert_eq!(hits.exclude[0].files, psd);
        // `g1\**` has two parts and matches a whole key, so it saves nothing here.
        assert_eq!(hits.except[0].files, 0);
    }

    #[test]
    fn a_nested_folder_becomes_top_when_a_later_file_has_it_first() {
        let rules = keys(&["art"]);
        let mut hits = RuleHits::new(&given(&["art"]), &[]);
        hits.decide(&rules, &[], &none(), r"meshes\art\a.nif");
        assert_eq!(hits.exclude[0].folder, Some(FolderAt::Nested));
        hits.decide(&rules, &[], &none(), r"art\b.nif");
        assert_eq!(hits.exclude[0].folder, Some(FolderAt::Top));
        hits.decide(&rules, &[], &none(), r"meshes\art\c.nif");
        assert_eq!(hits.exclude[0].folder, Some(FolderAt::Top));
    }

    #[test]
    fn an_except_hint_comes_only_from_files_an_exclude_rule_matched() {
        let (rules, saves) = (keys(&["*.psd"]), keys(&["textures"]));
        let mut hits = RuleHits::new(&given(&["*.psd"]), &given(&["textures"]));
        let art = r"meshes\textures\art.psd";
        for key in [r"textures\wall.dds", art] {
            hits.decide(&rules, &saves, &none(), key);
        }
        assert_eq!(
            hits.unmatched(),
            [
                r#"Except rule "textures" matched no excluded file; for a folder, write **\textures\**"#
            ]
        );
        // The hinted rule saves the file.
        let hinted = keys(&[r"**\textures\**"]);
        let mut fed = RuleHits::new(&given(&["*.psd"]), &given(&[r"**\textures\**"]));
        assert_eq!(fed.decide(&rules, &hinted, &none(), art), Decision::Keep);
        assert_eq!(fed.except[0].files, 1);
    }

    #[test]
    fn hints_come_in_order() {
        assert_eq!(
            rule_hint("textures", Some(FolderAt::Top)).as_deref(),
            Some(r"for a folder, write textures\**")
        );
        // A folder hint first, then a full path, then a bracket.
        assert_eq!(
            rule_hint("c:[x", Some(FolderAt::Top)).as_deref(),
            Some(r"for a folder, write c:[x\**")
        );
        assert_eq!(
            rule_hint(r"C:\[x", None).as_deref(),
            Some("a rule is a path below the folder being packed, not a full path")
        );
        assert_eq!(
            rule_hint("x]", None).as_deref(),
            Some("only * and ? are wildcards")
        );
        assert_eq!(rule_hint("*.psd", None), None);
    }
}
