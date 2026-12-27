//! `convert`: meshes for Skyrim LE as meshes for SE (Note KY).
use super::blocks::{more_errors, unreadable};
use super::files::{collect, Input};
use super::out::{kept, no_clash, real_output, write};
use super::rows::{Done, Row, SetState, Usage, WriteTo};
use super::sources::Sources;
use super::{guarded, Lookup, Tally};
use engine::api::CancelToken;
use engine::publish::is_reparse_point;
use nif::convert::{to_se, Options};
use nif::header::Header;
use nif::model::{read_model, NifModel, ShapeModel};
use nif::shape_head::decode_head;
use std::path::{Path, PathBuf};

/// One [`Row::Convert`] per file. `head_part` says whether skinned shapes are hair, brows and heads, or armour and the
/// like; without it a file whose shaders are those of a head is refused, because a wrong form shows no error anywhere.
pub fn convert(
    inputs: &[PathBuf],
    recursive: bool,
    lookup: &Lookup,
    head_part: Option<bool>,
    to: &WriteTo,
    cancel: &CancelToken,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    let out = real_output(&to.out, inputs)?;
    let sources = Sources::new(lookup)?;
    let mut packed = vec![];
    for dir in inputs.iter().filter(|i| i.is_dir()) {
        archives(dir, recursive, &mut packed);
    }
    let (files, failed) = collect(inputs, recursive, &sources).map_err(|mut e| {
        // The usual form of a mod: a folder with an archive alone.
        if !packed.is_empty() && e.text.starts_with("no .nif file found") {
            let names: Vec<_> = packed
                .iter()
                .take(5)
                .map(|p| p.display().to_string())
                .collect();
            e.text = format!(
                "{}; to convert the meshes in an archive, name it: {}",
                e.text,
                names.join(", ")
            );
        }
        e
    })?;
    no_clash(&to.out, &out, &files, &files, &sources)?;
    let mut tally = Tally::default();
    for r in failed {
        tally.count(&r);
        row(r);
    }
    for path in packed {
        row(Row::Convert {
            path: path.display().to_string(),
            out: String::new(),
            state: SetState::Unchanged,
            head_part: None,
            notes: vec![
                "an archive, which a folder doesn't open; name it to convert its meshes".into(),
            ],
            findings: vec![],
        });
    }
    for file in files {
        if cancel.is_cancelled() {
            tally.0.cancelled = true;
            break;
        }
        let r = guarded(|| one(&file, head_part, to, &out)).unwrap_or_else(|why| {
            let path = file.path.display().to_string();
            Row::Failed { path, why }
        });
        tally.0.files += 1;
        tally.count(&r);
        row(r);
    }
    Ok(tally.done())
}

/// The archives in a folder: their meshes may be for LE too.
fn archives(dir: &Path, recursive: bool, found: &mut Vec<PathBuf>) {
    // A folder that can't be read has a row already.
    let Ok(all) = std::fs::read_dir(dir) else {
        return;
    };
    let mut all: Vec<PathBuf> = all.flatten().map(|e| e.path()).collect();
    all.sort();
    for path in all {
        let Ok(m) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if m.is_dir() {
            if recursive && !is_reparse_point(&m) {
                archives(&path, recursive, found);
            }
        } else if path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("bsa"))
        {
            found.push(path);
        }
    }
}

fn one(file: &Input, head_part: Option<bool>, to: &WriteTo, out: &Path) -> Result<Row, String> {
    let dest = out.join(&file.rel);
    // Looked at before the file is read, so that one that appears or changes meanwhile is kept.
    let kept = kept(out, &dest, to.overwrite)?;
    let b = file.read()?;
    let h = Header::parse(&b).map_err(|e| e.to_string())?;
    let mut notes = vec![];
    let row = |state, head_part, notes, findings| {
        Ok(Row::Convert {
            path: file.path.display().to_string(),
            out: to.out.join(&file.rel).display().to_string(),
            state,
            head_part,
            notes,
            findings,
        })
    };
    // Before the rest is read: FaceGen files for SE often have bytes behind their end.
    if h.bsver == 100 {
        return row(SetState::Unchanged, None, notes, vec![]);
    }
    let m = read_model(&b).map_err(|e| e.to_string())?;
    let skinned =
        |s: &&ShapeModel| decode_head(&h, &b, s.block as usize, s.kind).is_ok_and(|s| s.skinned);
    let skinned: Vec<&ShapeModel> = m.shapes.iter().filter(skinned).collect();
    let form = match form(&m, &skinned, file, head_part, &mut notes) {
        Ok(form) => form,
        Err(why) => return row(SetState::Refused(why), None, notes, vec![]),
    };
    let head_part = form.unwrap_or(false);
    let c = match to_se(&b, &Options { head_part }) {
        Ok(c) => c,
        Err(why) => return row(SetState::Refused(why), form, notes, vec![]),
    };
    notes.extend(c.notes);
    notes.extend(others(&h));
    if let Some(why) = unreadable(&c.bytes)? {
        return row(SetState::Refused(why), form, notes, vec![]);
    }
    let findings = more_errors(&b, &c.bytes)?;
    let state = write(to, &dest, kept, &c.bytes, !findings.is_empty())?;
    row(state, form, notes, findings)
}

/// Whether the skinned shapes of a file are head parts; none without any. The error asks for an answer.
fn form(
    m: &NifModel,
    skinned: &[&ShapeModel],
    file: &Input,
    given: Option<bool>,
    notes: &mut Vec<String>,
) -> Result<Option<bool>, String> {
    if skinned.is_empty() {
        return Ok(None);
    }
    let named = |s: &&ShapeModel| s.name.as_deref().unwrap_or("a shape").to_string();
    // Face Tint, Hair Tint and Eye: 456 of the game's 462 skinned shapes with one are head parts.
    let of_head = |s: &&&ShapeModel| {
        let lit = s.shader.and_then(|s| m.lighting.get(&s));
        lit.is_some_and(|l| [4, 6, 16].contains(&l.lighting.shader_type))
    };
    let shape = skinned.iter().find(of_head).map(named);
    let game = file.game_path();
    let facegen = game.contains("facegendata/facegeom/");
    let rel = file.rel.to_string_lossy().to_lowercase();
    let path = game.strip_prefix("meshes/").map_or(rel, String::from);
    let words = ["hair", "brow", "beard", "scar", "head", "mouth", "eyes"];
    let tells = |n: &str| {
        let n = n.to_lowercase().replace("chair", "");
        words.iter().any(|w| n.contains(w))
    };
    // A shape is named so in many a horse and goblin, so its name counts in the folder of the game's own heads alone.
    let body = path.contains("actors/character/character assets");
    let part = skinned.iter().map(named).find(|n| body && tells(n));
    let telling = match tells(&path) {
        true => Some("its path".to_string()),
        false => part.map(|n| format!("the name of its shape {n}")),
    };
    let like = shape.is_some() || facegen || telling.is_some();
    match given {
        Some(true) if !like => notes.push(
            "nothing in it looks like hair, brows or a head, and --head-part made it a head part"
                .into(),
        ),
        Some(false) if like => notes.push(
            "it looks like hair, brows or a head, and --no-head-part made it a plain mesh".into(),
        ),
        None if facegen => return Ok(Some(true)),
        None if like => {
            let why = match shape {
                Some(shape) => format!("{shape} has the shader of a face, hair or eyes"),
                None => {
                    let what = telling.unwrap_or_default();
                    format!("{what} sounds like hair, brows or a head")
                }
            };
            return Err(format!(
                "{why}: say --head-part for hair, brows and heads, or --no-head-part for armour and the like"
            ));
        }
        _ => {}
    }
    Ok(Some(given.unwrap_or(false)))
}

/// Files the mesh names that aren't converted.
fn others(h: &Header) -> Vec<String> {
    let ends = |s: &String, x: &str| s.trim_end().to_lowercase().ends_with(x);
    let all = h.strings.iter().map(|s| nif::text::lossy(s));
    let of = all.filter(|s| ends(s, ".hkx") || ends(s, ".tri")).take(5);
    let told = |s: String| {
        let why = if ends(&s, ".hkx") {
            "; one for LE doesn't work in SE"
        } else {
            ""
        };
        format!(
            "it names {}, which isn't converted{why}",
            nif::text::label(&s)
        )
    };
    of.map(told).collect()
}
