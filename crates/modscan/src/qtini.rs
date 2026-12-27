//! Minimal reader for Qt QSettings INI files as MO2 writes them (plan 02 §1.3).
use std::collections::HashMap;

pub struct Ini(HashMap<(String, String), String>);

fn unquote(v: &str) -> String {
    let v = v.trim();
    let v = v
        .strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .unwrap_or(v);
    let Some(v) = v
        .strip_prefix("@ByteArray(")
        .and_then(|x| x.strip_suffix(')'))
    else {
        return unescape_plain(v);
    };
    // Qt's reader: `\xHH` -> that byte, `\\` -> `\`, `""` is the separator Qt writes after an escape; every other
    // char is its own UTF-8. MO2 stores QString::toUtf8, so decode as UTF-8 (Windows-1252 if the bytes are not).
    let (mut bytes, cs, mut i) = (
        Vec::new(),
        v.replace("\"\"", "").chars().collect::<Vec<_>>(),
        0,
    );
    while i < cs.len() {
        let hex = |k: usize| cs.get(i + k).and_then(|c| c.to_digit(16));
        let c = cs[i];
        let next = cs.get(i + 1).copied();
        if c == '\\' && next == Some('x') && hex(2).is_some() {
            let n = if hex(3).is_some() { 2 } else { 1 };
            bytes.push((1..=n).fold(0, |a, k| a * 16 + hex(1 + k).unwrap()) as u8);
            i += 2 + n;
        } else if c == '\\' && next == Some('\\') {
            bytes.push(b'\\');
            i += 2;
        } else {
            bytes.extend(c.encode_utf8(&mut [0; 4]).as_bytes());
            i += 1;
        }
    }
    String::from_utf8(bytes).unwrap_or_else(|e| nif::text::lossy(e.as_bytes()))
}

/// A plain (not `@ByteArray`) value: `\\` is one backslash, and `\x` + up to four hex digits is a UTF-16 unit, as
/// Qt 5 writes a QString's non-ASCII letters.
fn unescape_plain(v: &str) -> String {
    let cs: Vec<char> = v.chars().collect();
    let (mut units, mut i) = (Vec::<u16>::new(), 0);
    while i < cs.len() {
        let hex: Vec<u32> = cs[i..]
            .iter()
            .skip(2)
            .take(4)
            .map_while(|c| c.to_digit(16))
            .collect();
        match (cs[i], cs.get(i + 1)) {
            ('\\', Some('x')) if !hex.is_empty() => {
                units.push(hex.iter().fold(0, |a, d| a * 16 + d) as u16);
                i += 2 + hex.len();
            }
            (c, next) => {
                units.extend_from_slice(c.encode_utf16(&mut [0; 2]));
                i += 1 + usize::from(c == '\\' && next == Some(&'\\'));
            }
        }
    }
    String::from_utf16_lossy(&units)
}

impl Ini {
    pub fn parse(text: &str) -> Ini {
        let mut map = HashMap::new();
        let mut section = String::from("General");
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if let Some(s) = line.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
                section = s.to_string();
            } else if let Some((k, v)) = line.split_once('=') {
                map.insert(
                    (section.to_ascii_lowercase(), k.trim().to_ascii_lowercase()),
                    unquote(v),
                );
            }
        }
        Ini(map)
    }
    pub fn get(&self, section: &str, key: &str) -> Option<String> {
        self.0
            .get(&(section.to_ascii_lowercase(), key.to_ascii_lowercase()))
            .cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(raw: &str) -> String {
        Ini::parse(&format!("[General]\ngamePath={raw}\n"))
            .get("General", "gamePath")
            .unwrap()
    }

    /// MO2 2.4 and older write a plain QString's non-ASCII letters as `\x` + its UTF-16 unit (T87).
    #[test]
    fn a_plain_value_decodes_qt_escapes() {
        assert_eq!(value(r"D:/Mod\xe9s/mods"), "D:/Mod\u{e9}s/mods");
        // Outside the BMP: two units, one letter.
        assert_eq!(value(r"D:/\xd83d\xde00"), "D:/\u{1f600}");
        // A doubled backslash before an `x` is a folder separator, not an escape.
        assert_eq!(value(r"D:\\xe9\\mods"), r"D:\xe9\mods");
    }

    /// Fixtures follow Qt's `iniEscapedString` / reader rules (qsettings.cpp): bytes >= 0x80 inside a byte array
    /// are `\xHH`, a backslash is doubled, and a hex digit right after an escape is split off with `""` (the
    /// value is then quoted).
    #[test]
    fn bytearray_decodes_like_qt() {
        assert_eq!(value(r"@ByteArray(C:\\Mods\\Cafe)"), r"C:\Mods\Cafe");
        assert_eq!(value(r"@ByteArray(C:\\Mods\\Caf\xc3\xa9)"), r"C:\Mods\Café");
        assert_eq!(value(r"@ByteArray(C:\\Mods\\Café)"), r"C:\Mods\Café");
        // raw text is never re-interpreted: this is a real folder name, not mojibake
        assert_eq!(value(r"@ByteArray(C:\\Mods\\Ã©)"), r"C:\Mods\Ã©");
        assert_eq!(
            value(r#""@ByteArray(C:\\Mods\\Caf\xc3\xa9""a)""#),
            r"C:\Mods\Caféa"
        );
        // bytes that are not UTF-8 fall back to Windows-1252
        assert_eq!(value(r"@ByteArray(C:\\Caf\xe9)"), r"C:\Café");
        assert_eq!(value(r"@ByteArray(C:\\it\x92s)"), "C:\\it\u{2019}s");
    }
}
