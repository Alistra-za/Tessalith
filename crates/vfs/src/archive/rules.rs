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

/// Err (with the rule in the text) for a rule `exclude_key` refuses, or one with `**` inside a component (`a**b`).
pub fn check_exclude(rule: &str) -> Result<(), String> {
    let key = exclude_key(rule).map_err(|e| format!("the rule {e}"))?;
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
    // The first double star makes every remaining prefix reachable.
    let mut reachable = vec![true; parts.clone().count() + 1];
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
