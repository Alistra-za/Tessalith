//! A physics file as the plugin's first reader takes it (pugixml, `parse_full`), which is the one that writes patterns
//! out. It is more forgiving than XML: any number of elements side by side, `--` in comments, a `:` that means nothing.
type Res<T> = Result<T, String>;

pub enum Node {
    Element(Element),
    Text(String, usize),
    Comment(String),
}

pub struct Element {
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub inside: Vec<Node>,
    /// Where it begins in the file.
    pub at: usize,
}

impl Element {
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|a| a.0 == name)
            .map(|a| &a.1[..])
    }

    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.inside.iter().filter_map(|n| {
            if let Node::Element(e) = n {
                Some(e)
            } else {
                None
            }
        })
    }
}

pub fn line(text: &str, at: usize) -> usize {
    1 + text.as_bytes()[..at]
        .iter()
        .filter(|b| **b == b'\n')
        .count()
}

fn space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

fn named(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '-' | '.') || !c.is_ascii()
}

/// With what `&...;` stands for. One that isn't known stays as it is.
fn plain(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let (mut out, mut rest) = (String::new(), &text[..]);
    while let Some(at) = rest.find('&') {
        out += &rest[..at];
        rest = &rest[at..];
        // Not to the next `;`, however far: no name has a `&` in it.
        let end = rest[1..].find(['&', ';']).map(|n| n + 1);
        let known = end.filter(|n| rest.as_bytes()[*n] == b';').and_then(|end| {
            let c = match &rest[1..end] {
                "lt" => '<',
                "gt" => '>',
                "amp" => '&',
                "quot" => '"',
                "apos" => '\'',
                name => {
                    let number = name.strip_prefix('#')?;
                    let hex = number.strip_prefix('x').map(|h| u32::from_str_radix(h, 16));
                    char::from_u32(hex.unwrap_or_else(|| number.parse()).ok()?)?
                }
            };
            Some((c, end + 1))
        });
        let (c, end) = known.unwrap_or(('&', 1));
        out.push(c);
        rest = &rest[end..];
    }
    out + rest
}

/// The whole file, as an element without a name.
pub fn read(text: &str) -> Res<Element> {
    let whole = Element {
        name: String::new(),
        attributes: vec![],
        inside: vec![],
        at: 0,
    };
    let mut open = vec![whole];
    let wrong = |at: usize, what: &str| Err(format!("line {}: {what}", line(text, at)));
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let last = open.last_mut().expect("the whole file is never closed");
        // From after what opens it to before what closes it, and where that ends.
        let until = |open: &str, close: &str| -> Option<Res<(&str, usize)>> {
            let inside = rest.strip_prefix(open)?;
            Some(match inside.find(close) {
                Some(n) => Ok((&inside[..n], at + open.len() + n + close.len())),
                None => Err(format!("line {}: {open} without {close}", line(text, at))),
            })
        };
        if let Some(found) = until("<!--", "-->") {
            let (inside, end) = found?;
            last.inside.push(Node::Comment(inside.into()));
            at = end;
        } else if let Some(found) = until("<![CDATA[", "]]>") {
            let (inside, end) = found?;
            last.inside
                .push(Node::Text(inside.replace("\r\n", "\n"), at));
            at = end;
        } else if let Some(found) = until("<?", "?>") {
            let (inside, end) = found?;
            let word = inside.split(space).next().unwrap_or_default();
            if !last.name.is_empty() && word.eq_ignore_ascii_case("xml") {
                return wrong(at, "<?xml ...?> belongs at the top of a file");
            }
            at = end;
        } else if let Some(found) = until("<!DOCTYPE", ">").filter(|_| last.name.is_empty()) {
            at = found?.1;
        } else if let Some(found) = until("</", ">") {
            let (name, end) = found?;
            if last.name.is_empty() || last.name != name.trim_end_matches(space) {
                return wrong(at, &format!("</{name}> closes nothing"));
            }
            let done = open.pop().expect("there are two");
            open.last_mut()
                .expect("there is one")
                .inside
                .push(Node::Element(done));
            at = end;
        } else if let Some(tag) = rest.strip_prefix('<') {
            let begins = |t: &str| {
                t.starts_with(|c: char| named(c) && !c.is_ascii_digit() && c != '-' && c != '.')
            };
            let cut = |t: &'_ str| t.find(|c| !named(c)).unwrap_or(t.len());
            if !begins(tag) {
                return wrong(at, "a < that begins nothing; write &lt;");
            }
            let (name, mut tag) = tag.split_at(cut(tag));
            let mut e = Element {
                name: name.into(),
                attributes: vec![],
                inside: vec![],
                at,
            };
            let closed = loop {
                let next = tag.trim_start_matches(space);
                if let Some(after) = next.strip_prefix("/>") {
                    tag = after;
                    break true;
                }
                if let Some(after) = next.strip_prefix('>') {
                    tag = after;
                    break false;
                }
                let bad = || wrong(at, &format!("<{name}> isn't written right"));
                if next.len() == tag.len() || !begins(next) {
                    return bad();
                }
                let (key, after) = next.split_at(cut(next));
                let Some(value) = after.trim_start_matches(space).strip_prefix('=') else {
                    return bad();
                };
                let value = value.trim_start_matches(space);
                let Some(quote) = value.chars().next().filter(|c| *c == '"' || *c == '\'') else {
                    return bad();
                };
                let Some((value, after)) = value[1..].split_once(quote) else {
                    return bad();
                };
                // A line's end or a tab counts as a space, one that is written as &#10; doesn't.
                let value = value.replace("\r\n", " ").replace(space, " ");
                e.attributes.push((key.into(), plain(&value)));
                tag = after;
            };
            at = text.len() - tag.len();
            match closed {
                true => last.inside.push(Node::Element(e)),
                false => open.push(e),
            }
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            if open.len() > 1 && !rest[..end].trim_matches(space).is_empty() {
                open.last_mut()
                    .expect("as above")
                    .inside
                    .push(Node::Text(plain(&rest[..end]), at));
            }
            at += end;
        }
    }
    match open.pop() {
        Some(e) if !open.is_empty() => wrong(e.at, &format!("<{}> is never closed", e.name)),
        Some(whole) if whole.elements().next().is_some() => Ok(whole),
        _ => Err("it has no element".into()),
    }
}
