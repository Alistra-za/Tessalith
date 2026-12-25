//! Takes out of `sdc-project.toml`'s document what no reader knows or can use, and lists it (Note PX27), as
//! `engine::config_clean` does for `sdc.toml`. What a key takes and whether it stops an export is `project_schema`'s to say.
use crate::pgp::project_schema::{find, keys, ProjectKey, ValueKind as V};
use crate::pgp::schema::REMOVED;
use crate::project::item_json;
use crate::sets_doc::FILE_NAME;
use engine::config_clean::Skipped;
use engine::nearest::{did_you_mean, nearest};
use serde_json::{json, Value as Json};
use toml_edit::{DocumentMut, Item, TableLike, Value};

/// What of an `sdc-project.toml` can't be used.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cleaned {
    /// Taken out of the document: the export goes on without it.
    pub skipped: Vec<Skipped>,
    /// Left in the document: without it an export could write other files than the user wants, so none may run.
    pub stops: Vec<Skipped>,
}

pub fn clean(doc: &mut DocumentMut) -> Cleaned {
    let mut out = Cleaned::default();
    let file = doc.as_table_mut();
    // The readers take these lists as `[[sets]]` tables alone.
    for k in keys().iter().filter(|k| matches!(k.value, V::Tables(_))) {
        if !file.get(k.name).is_some_and(Item::is_array) {
            continue;
        }
        // Taken out first: a comment above the key would end up inside the `[[ ]]`.
        let list = file.remove(k.name).unwrap_or_default();
        let tables = list.into_array_of_tables().map(Item::ArrayOfTables);
        file.insert(k.name, tables.unwrap_or_else(|list| list));
    }
    out.table(file, "", &[], "");
    // `cm.glossiness = "x"` alone leaves an empty `cm` in the tree that the text doesn't have, and a block that is there
    // counts even when it is empty.
    if let Ok(read) = doc.to_string().parse() {
        *doc = read;
    }
    out
}

impl Cleaned {
    /// Cleans the table `table` of [`keys`] at `at`. `owner` ends the texts about it.
    fn table(&mut self, t: &mut dyn TableLike, table: &str, at: &[String], owner: &str) {
        let names: Vec<String> = t.iter().map(|(name, _)| name.to_string()).collect();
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
                    if let Some(t) = item.as_table_like_mut() {
                        self.table(t, inner, &path, owner);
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
                    // The reader takes the last spelling it can read, so nothing is lost with this one.
                    let read = names.iter().any(|other| {
                        other != name
                            && find(table, other).is_some_and(|o| std::ptr::eq(o, k))
                            && t.get(other).is_some_and(|i| k.accepts(&json(i)).is_ok())
                    });
                    self.fault(t, path, value, why + owner, k.stops && !read);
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
                None => self.stops.push(Skipped {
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
        self.table(t, table, at, &owner);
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
            self.fault(t, child(at, &name), value, format!("not {what}"), k.stops);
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
            &mut self.stops
        } else {
            t.remove(path.last().map_or("", String::as_str));
            &mut self.skipped
        }
        .push(Skipped::at(FILE_NAME, path, value.as_deref(), why));
    }
}

fn child(at: &[String], key: &str) -> Vec<String> {
    at.iter().cloned().chain([key.to_string()]).collect()
}

/// The value of `item`; an object, which only a table takes, where JSON has none.
fn json(item: &Item) -> Json {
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
