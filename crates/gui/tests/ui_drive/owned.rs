//! What the UI driver may delete and write in `--out` (file-safety plan, Task 20). The driver keeps a manifest of the
//! files it wrote, each with its hash, in `run.json`'s `owned` field. A later run deletes a listed file only when it
//! is a plain name inside `out` that still hashes to its listed value, through `engine::publish::remove_if`, and
//! writes every file through `engine::publish::publish`: a name that is not listed is never replaced, and a listed
//! one only while it still holds the bytes the driver wrote. `run.json` is the driver's own record like the manifest
//! (a hand edit that claims another file is outside the threat model, spec FS-T1), and it is replaced through the
//! same rule, using the hash of the copy `clear` read. Known limit (triage fs-t20 C2): a `run.json` another tool wrote
//! with an `owned` list of [name, sha256] pairs is taken as this driver's record.
use engine::publish::{link_at, publish, remove_if, sha256_hex, Claim, Outcome, Removed, Written};
use std::path::Path;

const RUN_JSON: &str = "run.json";
const STEPS: &str = "steps.jsonl";

/// The files the driver wrote into `out`: (plain file name, sha256 of what it wrote).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manifest {
    pub files: Vec<(String, String)>,
}

/// A name that is one plain path element: no separator, drive or stream colon, not `.` or `..`, and no trailing dot
/// or space (Windows reads `01.png.` as `01.png`).
fn plain(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', ':'])
        && !name.ends_with(['.', ' '])
}

/// The `owned` field for run.json. `run.json` itself is never in it: its hash cannot be inside it.
pub fn record(m: &Manifest) -> serde_json::Value {
    let rows: Vec<_> = m.files.iter().filter(|(n, _)| n != RUN_JSON).collect();
    serde_json::json!(rows)
}

fn read_record(out: &Path) -> Option<(Vec<(String, String)>, String)> {
    let path = out.join(RUN_JSON);
    if link_at(&path).ok()? {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    let doc: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let rows = doc
        .get("owned")?
        .as_array()?
        .iter()
        .filter_map(|r| {
            let r = r.as_array()?;
            Some((
                r.first()?.as_str()?.to_string(),
                r.get(1)?.as_str()?.to_string(),
            ))
        })
        .collect();
    Some((rows, sha256_hex(&bytes)))
}

/// Deletes what the last run wrote into `out` and returns what is still listed: a file that was edited, replaced by a
/// link or could not be read stays on disk and stays in the manifest. Anything not listed is left alone, as is a
/// listed name that is not a plain name inside `out`. `run.json` is not deleted; the manifest holds its hash so that
/// [`write_frame`] can replace it.
pub fn clear(out: &Path) -> Manifest {
    let mut kept = Manifest::default();
    let Some((rows, run_json)) = read_record(out) else {
        return kept;
    };
    if let Ok(root) = out.canonicalize() {
        for (name, sha256) in rows {
            if name == RUN_JSON || !plain(&name) {
                continue;
            }
            let path = out.join(&name);
            match path.canonicalize() {
                Ok(real) if real.parent() == Some(root.as_path()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Ok(_) => continue,
                Err(_) => {
                    kept.files.push((name, sha256));
                    continue;
                }
            }
            if !matches!(
                remove_if(&path, &sha256),
                Ok(Removed::Removed | Removed::Absent)
            ) {
                kept.files.push((name, sha256));
            }
        }
    }
    kept.files.push((RUN_JSON.to_string(), run_json));
    kept
}

/// Writes `bytes` to `out/name`. A name that is not in the manifest is published no-clobber: a file already there is
/// kept and the `Err` names it. A listed name is replaced only while it still hashes to its listed value. A written
/// file is listed with the hash of `bytes`.
pub fn write_frame(out: &Path, name: &str, bytes: &[u8], m: &mut Manifest) -> Result<(), String> {
    if !plain(name) {
        return Err(format!("{name} is not a plain file name"));
    }
    let path = out.join(name);
    let listed = m.files.iter().position(|(n, _)| n == name);
    let claim = Claim {
        recorded_sha256: listed.map(|i| m.files[i].1.as_str()),
        ..Claim::default()
    };
    match publish(&path, bytes, &claim, None).map_err(|e| e.to_string())? {
        Outcome::NotWritten(nw) => Err(nw.to_string()),
        // Equal bytes already there are not claimed unless the name was listed.
        Outcome::Done {
            kind: Written::Adopted,
            ..
        } if listed.is_none() => Ok(()),
        Outcome::Done { sha256, .. } => {
            match listed {
                Some(i) => m.files[i].1 = sha256,
                None => m.files.push((name.to_string(), sha256)),
            }
            Ok(())
        }
    }
}

/// Copies the script (`text`, as read from `script`) into `out/steps.jsonl` through [`write_frame`], unless `script`
/// is that file already.
pub fn copy_script(out: &Path, script: &Path, text: &str, m: &mut Manifest) -> Result<(), String> {
    let copy = out.join(STEPS);
    // The same file only when both resolve and agree: after `clear` removed a script that was read from `out` itself,
    // neither resolves, and the text read before is written again (FS-C116).
    if let (Ok(a), Ok(b)) = (std::fs::canonicalize(script), std::fs::canonicalize(&copy)) {
        if a == b {
            return Ok(());
        }
    }
    write_frame(out, STEPS, text.as_bytes(), m)
}
