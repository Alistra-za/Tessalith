//! Takes out of `sdc-project.toml`'s document what no reader knows or can use, and lists it (Note PX27), as
//! `engine::config_clean` does for `sdc.toml`. What a key takes and whether it stops an export is `project_schema`'s to say.
use crate::model::sets::LAST_GAME_SLOT;
use crate::pgp::project_schema::{find, keys, ProjectKey, ValueKind as V};
use crate::pgp::schema::REMOVED;
use crate::project::{comment_lines, item_json, remove_element};
use crate::sets_doc::{records_of_picks, slot_no, DiffuseRecord, SlotRef, FILE_NAME, SKIN_KEYS};
use engine::config_clean::Skipped;
use engine::nearest::{did_you_mean, nearest};
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use toml_edit::{Array, DocumentMut, InlineTable, Item, RawString, Table, TableLike, Value};

/// What of an `sdc-project.toml` can't be used.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cleaned {
    /// Taken out of the document: the export goes on without it.
    pub skipped: Vec<Skipped>,
    /// Left in the document: without it an export could write other files than the user wants, so none may run.
    pub stops: Vec<Skipped>,
}

pub fn clean(doc: &mut DocumentMut) -> Cleaned {
    let file = doc.as_table_mut();
    let mut c = Cleaner {
        out: Cleaned::default(),
        torn: torn_records(file),
        paths: BTreeMap::new(),
    };
    // The readers take these lists as `[[sets]]` tables alone.
    for k in keys().iter().filter(|k| matches!(k.value, V::Tables(_))) {
        list_to_tables(file, k.name);
    }
    c.table(file, "", &[], "");
    c.out
}

struct Cleaner {
    out: Cleaned,
    /// See [`torn_records`].
    torn: BTreeSet<String>,
    /// The `slotN` texts of the set at hand, by slot.
    paths: BTreeMap<u8, String>,
}

impl Cleaner {
    /// Cleans the table `table` of [`keys`] at `at`. `owner` ends the texts about it.
    fn table(&mut self, t: &mut dyn TableLike, table: &str, at: &[String], owner: &str) {
        let names: Vec<String> = t.iter().map(|(name, _)| name.to_string()).collect();
        // The slots that some spelling gives, by the reader's own rule.
        let read: HashSet<u8> = match table {
            "sets.borrow" | "sets.txst" | "sets.slot_links" => t
                .iter()
                .filter_map(|e| slot_read(e, table == "sets.slot_links"))
                .collect(),
            _ => HashSet::new(),
        };
        for name in &names {
            let path = child(at, name);
            let Some(k) = find(table, name) else {
                let (stops, why) = unknown(table, name);
                self.fault(t, path, None, why + owner, stops);
                continue;
            };
            let Some(item) = t.get_mut(name) else {
                continue;
            };
            if matches!(k.value, V::Marks) && item.is_array_of_tables() {
                // The reader takes the marks as an inline list alone.
                item.make_value();
            }
            match (&k.value, item) {
                (V::Table(inner) | V::TableWithAKey(inner), item) if item.is_table_like() => {
                    let was = written(item);
                    let Some(sub) = item.as_table_like_mut() else {
                        continue;
                    };
                    let had = !sub.is_empty();
                    self.table(sub, inner, &path, owner);
                    if !sub.is_empty() {
                        continue;
                    }
                    if matches!(k.value, V::Table(_)) {
                        show_empty(item);
                    } else if had {
                        // Its keys are told already.
                        t.remove(name);
                    } else {
                        let why = format!("not a table with a known key{owner}");
                        self.fault(t, path, was, why, k.stops);
                    }
                }
                (V::Tables(inner), Item::ArrayOfTables(tables)) => {
                    for (n, t) in tables.iter_mut().enumerate() {
                        self.entry(t, inner, &child(&path, &n.to_string()));
                    }
                }
                (V::TextMap | V::SkinTypes | V::TypeRecords, item) if item.is_table_like() => {
                    if let Some(t) = item.as_table_like_mut() {
                        self.records(t, k, &path);
                    }
                }
                (V::Tables(_), Item::Value(Value::Array(none))) if none.is_empty() => {}
                (V::Texts | V::Marks, Item::Value(Value::Array(list))) if !k.stops => {
                    self.elements(list, k, &path, owner);
                }
                (kind, item) => {
                    // No table, though JSON has a date as one.
                    let wants_table = matches!(
                        kind,
                        V::Tables(_)
                            | V::Table(_)
                            | V::TableWithAKey(_)
                            | V::TextMap
                            | V::SkinTypes
                            | V::TypeRecords
                    );
                    let v = if wants_table { Json::Null } else { json(item) };
                    let Err(why) = k.accepts(&v) else {
                        continue;
                    };
                    let value = written(item);
                    // Nothing is lost with a spelling the reader passes over for another one.
                    let lost = !slot_no(name).is_some_and(|n| read.contains(&n))
                        && !(matches!(kind, V::SlotLink) && self.counts_for_nothing(name, item));
                    self.fault(t, path, value, why + owner, k.stops && lost);
                }
            }
        }
    }

    /// One table of a list. Without its `Id` nothing in it is read.
    fn entry(&mut self, t: &mut dyn TableLike, table: &str, at: &[String]) {
        let id = keys()
            .iter()
            .find(|k| k.table == table && matches!(k.value, V::Id));
        let mut owner = String::new();
        if let Some(k) = id {
            match t.get(k.name) {
                None => self.out.stops.push(Skipped {
                    cause: child(at, k.name),
                    written: String::new(),
                    ..Skipped::at(
                        FILE_NAME,
                        at.to_vec(),
                        None,
                        format!("\"{}\" is missing", k.name),
                    )
                }),
                Some(name) => {
                    let what = table.trim_end_matches('s');
                    owner = name
                        .as_str()
                        .map_or(owner, |name| format!(" ({what} {name})"));
                }
            }
        }
        self.paths = (1..=LAST_GAME_SLOT)
            .filter_map(|n| Some((n, t.get(&format!("slot{n}"))?.as_str()?.to_owned())))
            .collect();
        self.table(t, table, at, &owner);
    }

    /// Whether the line `name` of `slot_links` is passed over whatever texture it names, because it wasn't stored with the
    /// path its slot has now (Note RG1).
    fn counts_for_nothing(&self, name: &str, line: &Item) -> bool {
        let now = slot_no(name).and_then(|n| self.paths.get(&n));
        let stored = line.as_table_like().and_then(|t| t.get("path")?.as_str());
        now.is_none_or(|now| stored.is_some_and(|s| s != now))
    }

    /// Tessalith's own records, each judged alone: with all of a kind gone, every file of it would count as someone else's.
    fn records(&mut self, t: &mut dyn TableLike, k: &ProjectKey, at: &[String]) {
        let what = match k.value {
            V::SkinTypes => "a diffuse's type",
            V::TypeRecords => "now with before or inferred, each a diffuse's type",
            _ => "a text",
        };
        let bad: Vec<_> = t
            .iter()
            .filter(|(name, item)| k.accepts(&json!({ *name: json(item) })).is_err())
            .map(|(name, item)| (name.to_string(), written(item)))
            .collect();
        for (name, value) in bad {
            let torn = matches!(k.value, V::SkinTypes) && self.torn.contains(&name);
            let why = match torn {
                true => format!(
                    "not {what}, and auto_type has a record of the same file that would count without it; remove both"
                ),
                false => format!("not {what}"),
            };
            self.fault(t, child(at, &name), value, why, torn || k.stops);
        }
    }

    /// The elements of a list that stops nothing, each judged alone, as its reader does: a record or a mark that can be read
    /// counts beside one that can't.
    fn elements(&mut self, list: &mut Array, k: &ProjectKey, at: &[String], owner: &str) {
        let what = match k.value {
            V::Marks => "code, subject and sentence",
            _ => "a text",
        };
        // Without the line break and the comments around it, which are no part of the element.
        let bare = |v: &Value| Item::Value(v.clone().decorated("", ""));
        let bad: Vec<(usize, Item)> = list
            .iter()
            .enumerate()
            .map(|(n, v)| (n, bare(v)))
            .filter(|(_, v)| k.accepts(&json!([json(v)])).is_err())
            .collect();
        for (n, v) in &bad {
            let path = child(at, &n.to_string());
            let why = format!("not {what}{owner}");
            let skipped = Skipped::at(FILE_NAME, path, written(v).as_deref(), why);
            self.out.skipped.push(skipped);
        }
        for (n, _) in bad.iter().rev() {
            remove_element(list, *n);
        }
    }

    /// Lists the fault at `path`, whose last step is the key in `t`, and takes the key out unless it stops the export.
    fn fault(
        &mut self,
        t: &mut dyn TableLike,
        path: Vec<String>,
        value: Option<String>,
        why: String,
        stops: bool,
    ) {
        if stops {
            &mut self.out.stops
        } else {
            t.remove(path.last().map_or("", String::as_str));
            &mut self.out.skipped
        }
        .push(Skipped::at(FILE_NAME, path, value.as_deref(), why));
    }
}

/// The files whose `auto_skin` entry can't be read and hides their `auto_type` record. The two are read together
/// (`DiffuseRecord::read`), so without the bad one that record would count, and the type in `[files]` would be Tessalith's
/// to change where it is the user's now.
fn torn_records(file: &Table) -> BTreeSet<String> {
    let [skin, types] = records_of_picks(file);
    let [skin_key, type_key] = SKIN_KEYS.map(|name| find("project", name));
    let good = |k: Option<&ProjectKey>, v: &Value| {
        let v = json!({ "a": json(&Item::Value(v.clone())) });
        k.is_some_and(|k| k.accepts(&v).is_ok())
    };
    let torn = |(file, was): &(&str, &Value)| {
        let facts = types.get(file);
        let left = facts.filter(|v| good(type_key, v));
        !good(skin_key, was)
            && DiffuseRecord::read(Some(was), facts) != DiffuseRecord::read(None, left)
    };
    let torn = skin.iter().filter(torn);
    torn.map(|(file, _)| file.to_string()).collect()
}

/// The filled inline list of tables `name` as `[[name]]` tables in its place, each with the comments beside and above it;
/// what stands behind the last goes above it. Any other value stays.
fn list_to_tables(file: &mut Table, name: &str) {
    let Some(Item::Value(Value::Array(list))) = file.get(name) else {
        return;
    };
    if list.is_empty() || !list.iter().all(Value::is_inline_table) {
        return;
    }
    let text = |raw: Option<&RawString>| raw.and_then(RawString::as_str).unwrap_or("").to_owned();
    let mut above: Vec<String> = list.iter().map(comments_at).collect();
    let behind = text(Some(list.trailing())) + &text(list.decor().suffix());
    if let Some(last) = above.last_mut() {
        comment_lines(&behind, last);
    }
    if let Some(mut key) = file.key_mut(name) {
        above[0].insert_str(0, &text(key.leaf_decor().prefix()));
        key.leaf_decor_mut().clear();
    }
    let Some(item) = file.get_mut(name) else {
        return;
    };
    if let Ok(mut tables) = std::mem::take(item).into_array_of_tables() {
        for (n, (t, above)) in tables.iter_mut().zip(above).enumerate() {
            // Without a prefix it gets the blank line that belongs above a table.
            t.decor_mut().clear();
            if n > 0 || !above.is_empty() {
                let line = if n == 0 { "" } else { "\n" };
                t.decor_mut().set_prefix(format!("{line}{above}"));
            }
        }
        *item = Item::ArrayOfTables(tables);
    }
}

/// The comments that the inline table `v` loses when it becomes a table: around it and around its keys and their values.
/// Those inside a value stay there.
fn comments_at(v: &Value) -> String {
    let mut out = String::new();
    let mut lines = |raw: Option<&RawString>| {
        comment_lines(raw.and_then(RawString::as_str).unwrap_or(""), &mut out);
    };
    lines(v.decor().prefix());
    if let Some(t) = v.as_inline_table() {
        for (name, v) in t {
            for d in t
                .key(name)
                .map(|k| k.leaf_decor())
                .into_iter()
                .chain([v.decor()])
            {
                lines(d.prefix());
                lines(d.suffix());
            }
        }
        lines(Some(t.trailing()));
    }
    lines(v.decor().suffix());
    out
}

/// Keeps the emptied block `item` in the text. A dotted table, or one that only the header of an inner table names, prints
/// nothing when it is empty; but a reader can ask whether the block is there (`cs_txst` makes a set PBR Landscape).
fn show_empty(item: &mut Item) {
    let hidden = match &*item {
        Item::Table(t) => t.is_dotted() || t.is_implicit(),
        Item::Value(Value::InlineTable(t)) => t.is_dotted(),
        _ => false,
    };
    if hidden {
        *item = Item::Value(Value::InlineTable(InlineTable::new()));
    }
}

/// The slot that the entry `name = item` of `borrow` or `txst`, or of `slot_links` (`link`), gives, as `sets_doc` reads it.
fn slot_read((name, item): (&str, &Item), link: bool) -> Option<u8> {
    #[cfg(feature = "test-hooks")]
    crate::model::hot(crate::model::Hot::CleanedValues);
    let read = match link {
        true => SlotRef::of_item(item).is_some(),
        false => item.is_str(),
    };
    slot_no(name).filter(|_| read)
}

fn child(at: &[String], key: &str) -> Vec<String> {
    at.iter().cloned().chain([key.to_string()]).collect()
}

/// The value of `item`; an object, which only a table takes, where JSON has none.
fn json(item: &Item) -> Json {
    #[cfg(feature = "test-hooks")]
    crate::model::hot(crate::model::Hot::CleanedValues);
    item_json(item).unwrap_or_else(|| json!({}))
}

/// `item` as the user wrote it, without its comments; none for a table with a header.
fn written(item: &Item) -> Option<String> {
    let mut v = item.as_value()?.clone();
    v.decor_mut().clear();
    Some(match v {
        Value::String(s) => s.into_value(),
        v => v.to_string(),
    })
}

/// Whether the unknown `name` in `table` stops an export, and what to say. It does when the name it most likely means does:
/// one of its own table first, then one in the tables below (`export_folder` above `[project]`, `"cm.export"` in quotes).
fn unknown(table: &str, name: &str) -> (bool, String) {
    // Before the nearest name: `env_mapping` is a setting PGPatcher dropped, not a misspelt one.
    if matches!(table, "sets" | "pgp_sections") && REMOVED.contains(&name) {
        return (false, "PGPatcher no longer has it".into());
    }
    let below = |k: &'static ProjectKey| {
        let inner = match table {
            "" => k.table,
            _ => k.table.strip_prefix(table)?.strip_prefix('.')?,
        };
        (!inner.is_empty()).then(|| (format!("{inner}.{}", k.name), k.stops))
    };
    let own = keys().iter().filter(|k| k.table == table);
    let pools: [(bool, Vec<(String, bool)>); 2] = [
        (true, own.map(|k| (k.name.to_string(), k.stops)).collect()),
        (false, keys().iter().filter_map(below).collect()),
    ];
    for (own, pool) in &pools {
        let names = || pool.iter().map(|(n, _)| n.as_str());
        if let Some(near) = nearest(name, names()) {
            let stops = pool.iter().any(|(n, stops)| n == near && *stops);
            let hint = match stops {
                // Also for a name too short for a hint: it says why the export stops.
                true => format!("; did you mean '{near}'?"),
                false if *own => did_you_mean(name, names()),
                false => String::new(),
            };
            return (stops, format!("unknown setting{hint}"));
        }
        // Equally close to several names, so it is none of them for sure (`match`).
        let close: Vec<&str> = pool
            .iter()
            .filter(|(n, stops)| *stops && nearest(name, [n.as_str()]).is_some())
            .map(|(n, _)| n.as_str())
            .collect();
        if !close.is_empty() {
            let close = close.join(", ");
            return (true, format!("unknown setting; close to {close}"));
        }
    }
    (false, "unknown setting".into())
}
