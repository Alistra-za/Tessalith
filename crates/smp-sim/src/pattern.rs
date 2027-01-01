//! `<pattern>`: shortcuts in a physics file, written out before anything else reads it. The rules are those of the
//! plugin's `hdtXmlPatternExpander.cpp`: whatever it refuses is an error here, because the piece gets no physics then.
use crate::limits::{self, ATTRIBUTES, PATTERN_VALUE, PATTERN_WORK, WRITTEN_BYTES, XML_BYTES};
use crate::markup::{self, line, Element, Node};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::Write;
use std::io::Read;
use std::path::{Path, PathBuf};

const DEEPEST: usize = 8;
const MOST_ROUNDS: i32 = 10_000;
const MOST_ELEMENTS: usize = 50_000;
/// Tells of each written-out element where in the file it comes from. The plugin refuses files that use this name.
pub const LINE: &str = "_fsmp_ln";

type Res<T> = Result<T, String>;

/// A file of patterns that every physics file can use.
pub struct Shared {
    pub name: String,
    pub text: String,
}

/// What makes a shared file count.
const DEFINES: &[u8] = b"<pattern-default";

/// Whether `bytes`, or what follows them in `rest`, defines a pattern. Keeps no more than a piece of it.
fn defines(mut bytes: Vec<u8>, mut rest: impl Read) -> std::io::Result<bool> {
    loop {
        if bytes.windows(DEFINES.len()).any(|w| w == DEFINES) {
            return Ok(true);
        }
        // The word may stand across two pieces.
        bytes.drain(..bytes.len().saturating_sub(DEFINES.len() - 1));
        if (&mut rest).take(1 << 16).read_to_end(&mut bytes)? == 0 {
            return Ok(false);
        }
    }
}

/// A file of the `patterns` folder. Nothing of one that is too large and defines no pattern: it counts for nothing.
/// `defining`: the bytes so far of those that define one.
fn bounded(path: &Path, defining: &mut usize) -> Res<Vec<u8>> {
    let told = |e: std::io::Error| format!("{}: {e}", path.display());
    let large = |what: &str| {
        let most = XML_BYTES >> 20;
        Err(format!("{}: {what} larger than {most} MB", path.display()))
    };
    let mut file = std::fs::File::open(path).map_err(told)?;
    let mut bytes = vec![];
    let first = (&mut file).take(XML_BYTES as u64 + 1);
    { first }.read_to_end(&mut bytes).map_err(told)?;
    if bytes.len() > XML_BYTES {
        return match defines(bytes, file).map_err(told)? {
            true => large("it is"),
            false => Ok(vec![]),
        };
    }
    if bytes.windows(DEFINES.len()).any(|w| w == DEFINES) {
        *defining += bytes.len();
        if *defining > XML_BYTES {
            return large("the shared pattern files are together");
        }
    }
    Ok(bytes)
}

/// What lies in the game's `patterns` folder, as it takes it: by file name. `folders`: that of each mod, the one that
/// wins last.
pub fn shared(folders: &[PathBuf]) -> Res<Vec<Shared>> {
    let mut files = BTreeMap::new();
    for folder in folders {
        let told = |e: std::io::Error| format!("{}: {e}", folder.display());
        for file in std::fs::read_dir(folder).map_err(told)? {
            let file = file.map_err(told)?.path();
            let xml = file.extension();
            if !xml.is_some_and(|e| e.eq_ignore_ascii_case("xml")) {
                continue;
            }
            // Not `is_file`: one that can't be looked at would leave its name to a mod that loses.
            let known = std::fs::metadata(&file);
            if known
                .map_err(|e| format!("{}: {e}", file.display()))?
                .is_file()
            {
                let name = file.file_name().unwrap_or_default().to_owned();
                // Ears.xml takes the place of ears.xml.
                let small = |n: &OsString| n.to_string_lossy().to_lowercase();
                files.retain(|n, _| small(n) != small(&name));
                files.insert(name, file);
            }
        }
    }
    let mut defining = 0;
    let read = files.into_iter().map(|(name, file)| {
        let bytes = bounded(&file, &mut defining)?;
        let text = String::from_utf8_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
            .into_owned();
        Ok(Shared {
            name: name.to_string_lossy().into_owned(),
            text,
        })
    });
    read.filter(|s| !s.as_ref().is_ok_and(|s| s.text.is_empty()))
        .collect()
}

/// The physics file itself has no name here.
#[derive(Clone, Copy)]
struct File<'a> {
    name: &'a str,
    text: &'a str,
}

impl File<'_> {
    fn read(self) -> Res<(Self, Element)> {
        limits::xml(self.text, XML_BYTES)
            .and_then(|()| markup::read(self.text))
            .map(|e| (self, e))
            .map_err(|e| self.told(&e))
    }

    fn told(&self, what: &str) -> String {
        match self.name {
            "" => what.into(),
            name => format!("shared file {name}: {what}"),
        }
    }

    fn wrong<T>(&self, at: usize, what: impl std::fmt::Display) -> Res<T> {
        Err(self.told(&format!("line {}: {what}", line(self.text, at))))
    }
}

struct Def<'a> {
    /// Each with its default.
    params: Vec<(&'a str, Option<&'a str>)>,
    body: &'a Element,
    from: File<'a>,
}

/// The innermost comes last.
type Env<'a> = Vec<(&'a str, String)>;

/// What the text around an element says of it.
#[derive(Clone)]
struct Around<'a> {
    from: File<'a>,
    depth: usize,
    /// The use in the physics file that all of it comes from.
    used: Option<String>,
}

/// A comment without the `--` that only the first reader takes.
fn apart(text: &str) -> String {
    let text = text.replace("--", "- -").replace("--", "- -");
    if text.ends_with('-') {
        text + " "
    } else {
        text
    }
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn too_long() -> String {
    let most = PATTERN_VALUE >> 10;
    format!("a value that the patterns fill in grows past {most} KB")
}

/// `text` with every `${name}`, `${name+1}` and `${name-1}` filled in.
fn filled(text: &str, env: &Env) -> Res<String> {
    let (mut out, mut rest) = (String::new(), text);
    while let Some((before, after)) = rest.split_once("${") {
        let (inside, after) = after
            .split_once('}')
            .ok_or_else(|| format!("${{ without }} in '{text}'"))?;
        let inside = inside.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\x0b');
        let end = inside
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .unwrap_or(inside.len());
        let (name, plus) = inside.split_at(end);
        if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
            return Err(format!("'${{{inside}}}' is no name"));
        }
        let value = env.iter().rev().find(|(n, _)| *n == name).map(|(_, v)| v);
        let value = value.ok_or_else(|| format!("nothing gives '${{{name}}}' a value"))?;
        out += before;
        if plus.is_empty() {
            out += value;
        } else {
            let number = |n: &str, what: &str| {
                n.parse::<i32>()
                    .map_err(|_| format!("in '${{{inside}}}' {what} is no whole number"))
            };
            if !plus.starts_with(['+', '-']) {
                return Err(format!(
                    "'${{{inside}}}' can only add or take away a number"
                ));
            }
            out += &number(value, name)?
                .wrapping_add(number(plus, plus)?)
                .to_string();
        }
        rest = after;
        if out.len() > PATTERN_VALUE {
            return Err(too_long());
        }
    }
    // The literal rest counts too. A text with nothing to fill in is left as long as it is.
    if rest.len() < text.len() && out.len() + rest.len() > PATTERN_VALUE {
        return Err(too_long());
    }
    Ok(out + rest)
}

struct Writer<'a> {
    /// By name, with the author before it, and by version.
    defs: BTreeMap<String, BTreeMap<&'a str, Def<'a>>>,
    notes: Vec<String>,
    /// Where the physics file's lines end.
    ends: Vec<usize>,
    elements: usize,
    work: usize,
    out: String,
}

impl<'a> Writer<'a> {
    /// `bytes`: of what is looked at once more.
    fn spend(&mut self, bytes: usize) -> Res<()> {
        self.work = self.work.saturating_add(bytes + 1);
        if self.work > PATTERN_WORK || self.out.len() > WRITTEN_BYTES {
            return Err("the patterns repeat and use each other more than is taken on".into());
        }
        Ok(())
    }

    fn collect(&mut self, inside: &'a Element, from: File<'a>) -> Res<()> {
        for e in inside.elements() {
            match &e.name[..] {
                "pattern-default" => self.define(e, from)?,
                _ => self.collect(e, from)?,
            }
        }
        Ok(())
    }

    fn define(&mut self, e: &'a Element, from: File<'a>) -> Res<()> {
        let of = |name: &str| e.attribute(name).unwrap_or_default();
        let name = match (of("author"), of("name")) {
            (_, "") => return from.wrong(e.at, "<pattern-default> has no name"),
            ("", name) => name.to_string(),
            (author, name) => format!("{author}.{name}"),
        };
        let (mut params, mut body): (Vec<(&str, _)>, _) = (vec![], None);
        for c in e.elements() {
            match (&c.name[..], c.attribute("name").unwrap_or_default()) {
                ("param", "") => {
                    return from.wrong(c.at, format!("a <param> of pattern '{name}' has no name"))
                }
                ("param", p) if params.iter().any(|q| q.0 == p) => {
                    return from.wrong(
                        c.at,
                        format!("pattern '{name}' has the <param> '{p}' twice"),
                    )
                }
                ("param", _) if params.len() == ATTRIBUTES => {
                    return from.wrong(
                        c.at,
                        format!("pattern '{name}' has more than {ATTRIBUTES} params"),
                    )
                }
                ("param", p) => params.push((p, c.attribute("default"))),
                ("body", _) if body.is_some() => {
                    return from.wrong(c.at, format!("pattern '{name}' has more than one <body>"))
                }
                ("body", _) => body = Some(c),
                (other, _) => {
                    return from.wrong(
                        c.at,
                        format!(
                            "<{other}> doesn't belong in pattern '{name}', only <param> and <body>"
                        ),
                    )
                }
            }
        }
        let Some(body) = body else {
            return from.wrong(e.at, format!("pattern '{name}' has no <body>"));
        };
        let version = of("version");
        let versions = self.defs.entry(name.clone()).or_default();
        if let Some(was) = versions.insert(version, Def { params, body, from }) {
            if was.from.name == from.name {
                return from.wrong(e.at, format!("pattern '{name}' is there twice"));
            }
            let place = |from: &str| {
                if from.is_empty() {
                    "this file".into()
                } else {
                    from.to_string()
                }
            };
            self.notes.push(format!(
                "pattern {name} of {} takes the place of that of {}",
                place(from.name),
                place(was.from.name)
            ));
        }
        Ok(())
    }

    fn write(&mut self, inside: &'a Element, env: &mut Env<'a>, around: &Around<'a>) -> Res<()> {
        let from = around.from;
        let fill =
            |at: usize, text: &str, env: &Env| filled(text, env).or_else(|e| from.wrong(at, e));
        for n in &inside.inside {
            let bytes = match n {
                Node::Comment(text) | Node::Text(text, _) => text.len(),
                Node::Element(c) => {
                    let values = c.attributes.iter().map(|a| a.0.len() + a.1.len());
                    c.name.len() + values.sum::<usize>()
                }
            };
            self.spend(bytes).map_err(|e| from.told(&e))?;
            match n {
                Node::Comment(text) => self.put(format_args!("<!--{}-->", apart(text))),
                Node::Text(text, at) => self.out += &escaped(&fill(*at, text, env)?),
                Node::Element(c) => match &c.name[..] {
                    "pattern-default" => {}
                    "repeat" => {
                        let Some(var) = c.attribute("var").filter(|v| !v.is_empty()) else {
                            return from.wrong(c.at, "<repeat> has no var");
                        };
                        let whole = |name: &str, env: &Env| -> Res<Option<i32>> {
                            let Some(v) = c.attribute(name) else {
                                return Ok(None);
                            };
                            let v = fill(c.at, v, env)?;
                            v.parse().map(Some).or_else(|_| {
                                from.wrong(
                                    c.at,
                                    format!("<repeat>: {name} '{v}' is no whole number"),
                                )
                            })
                        };
                        let Some(count) = whole("count", env)? else {
                            return from.wrong(c.at, "<repeat> has no count");
                        };
                        if !(0..=MOST_ROUNDS).contains(&count) {
                            return from.wrong(
                                c.at,
                                format!("<repeat>: count is 0 to {MOST_ROUNDS}, not {count}"),
                            );
                        }
                        let first = whole("from", env)?.unwrap_or(0);
                        for k in 0..count {
                            self.spend(0).map_err(|e| from.told(&e))?;
                            env.push((var, first.wrapping_add(k).to_string()));
                            self.write(c, env, around)?;
                            env.pop();
                        }
                    }
                    "pattern" => self.apply(c, env, around)?,
                    tag => {
                        self.elements += 1;
                        if self.elements > MOST_ELEMENTS {
                            return from.wrong(
                                c.at,
                                format!("the patterns make more than {MOST_ELEMENTS} elements"),
                            );
                        }
                        // To the reader after this one a name with : is one it doesn't know.
                        let tag = tag.replace(':', "_");
                        self.put(format_args!("<{tag}"));
                        for (name, value) in &c.attributes {
                            let value = escaped(&fill(c.at, value, env)?);
                            // No reader asks for one with a colon, and XML wants to know what it means.
                            if !name.contains(':') {
                                self.put(format_args!(" {name}=\"{value}\""));
                            }
                        }
                        let line = around.used.clone().unwrap_or_else(|| self.line(c));
                        self.put(format_args!(" {LINE}=\"{}\">", escaped(&line)));
                        self.write(c, env, around)?;
                        self.put(format_args!("</{tag}>"));
                    }
                },
            }
        }
        Ok(())
    }

    fn put(&mut self, text: std::fmt::Arguments) {
        self.out.write_fmt(text).expect("a String takes all");
    }

    /// Of an element in the physics file.
    fn line(&self, e: &Element) -> String {
        (1 + self.ends.partition_point(|end| *end < e.at)).to_string()
    }

    fn apply(&mut self, e: &'a Element, outer: &Env<'a>, around: &Around<'a>) -> Res<()> {
        let from = around.from;
        let (name, version) = (
            e.attribute("name").unwrap_or_default(),
            e.attribute("version").unwrap_or_default(),
        );
        if name.is_empty() {
            return from.wrong(e.at, "<pattern> has no name");
        }
        let Some(versions) = self.defs.get(name) else {
            let hint = "nor in the loose folders SKSE\\Plugins\\hdtSkinnedMeshConfigs\\patterns";
            return from.wrong(e.at, format!("there is no pattern '{name}' here, {hint}"));
        };
        let def = match (versions.get(version), versions.len()) {
            (Some(d), _) => d,
            (None, _) if !version.is_empty() => {
                return from.wrong(e.at, format!("pattern '{name}' has no version '{version}'"))
            }
            (None, 1) => versions.values().next().expect("there is one"),
            _ => {
                return from.wrong(
                    e.at,
                    format!("pattern '{name}' has several versions; say which with version="),
                )
            }
        };
        if around.depth == DEEPEST {
            return from.wrong(
                e.at,
                format!(
                    "more than {DEEPEST} patterns inside each other; does '{name}' use itself?"
                ),
            );
        }
        // The body sees only these, not what is around the use.
        let mut env: Env = vec![];
        for (param, default) in &def.params {
            let value = match (e.attribute(param), default) {
                (Some(v), _) => filled(v, outer).or_else(|why| from.wrong(e.at, why))?,
                (None, Some(d)) => d.to_string(),
                (None, None) => {
                    return from.wrong(e.at, format!("pattern '{name}' needs '{param}'"))
                }
            };
            if value.len() > PATTERN_VALUE {
                return from.wrong(e.at, too_long());
            }
            env.push((param, value));
        }
        let known = |a: &str| a == "name" || a == "version" || def.params.iter().any(|p| p.0 == a);
        if let Some((a, _)) = e.attributes.iter().find(|a| !known(&a.0)) {
            return from.wrong(e.at, format!("pattern '{name}' knows no '{a}'"));
        }
        let inner = Around {
            from: def.from,
            depth: around.depth + 1,
            used: around
                .used
                .clone()
                .or_else(|| Some(format!("{} (pattern {name})", self.line(e)))),
        };
        let body = def.body;
        let bytes = env.iter().map(|p| p.1.len() + 1).sum();
        self.spend(bytes).map_err(|e| from.told(&e))?;
        self.write(body, &mut env, &inner)
    }
}

/// The physics file `text` with its patterns written out, and what there is to tell. None: it has none.
pub fn expand(text: &str, shared: &[Shared]) -> Res<(Option<String>, Vec<String>)> {
    if !text.contains("<pattern") {
        return Ok((None, vec![]));
    }
    let shared = shared
        .iter()
        .filter(|s| s.text.contains("<pattern-default"));
    let mut all = vec![];
    let mut bytes = 0;
    for s in shared {
        bytes += s.text.len();
        if bytes > XML_BYTES {
            let most = XML_BYTES >> 20;
            return Err(format!(
                "the shared pattern files are together larger than {most} MB"
            ));
        }
        all.push(
            File {
                name: &s.name,
                text: &s.text,
            }
            .read()?,
        );
    }
    let own = File { name: "", text };
    all.push(own.read()?);
    let mut w = Writer {
        defs: BTreeMap::new(),
        notes: vec![],
        ends: text.match_indices('\n').map(|(at, _)| at).collect(),
        elements: 0,
        work: 0,
        out: String::new(),
    };
    for (from, whole) in &all {
        if let Some(e) = kept(whole) {
            return from.wrong(e.at, format!("the plugin keeps the names {LINE} and _fsmp_pat for itself and refuses the file"));
        }
        w.collect(whole, *from)?;
    }
    let around = Around {
        from: own,
        depth: 0,
        used: None,
    };
    w.write(&all[all.len() - 1].1, &mut vec![], &around)?;
    // The word stood in a comment only: the plugin takes the file as it is.
    Ok(((!w.defs.is_empty()).then_some(w.out), w.notes))
}

/// An element with a name that the plugin puts there itself.
fn kept(e: &Element) -> Option<&Element> {
    let own = |e: &&Element| e.attribute(LINE).is_some() || e.attribute("_fsmp_pat").is_some();
    e.elements()
        .find_map(|c| Some(c).filter(own).or_else(|| kept(c)))
}
