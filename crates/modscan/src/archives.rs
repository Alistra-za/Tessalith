//! Active BSAs in game order (plan 02 §3; engine order tagged [Claim] in 00-decision §3.2).
//!
//! Order (lowest rank first): the vanilla `Skyrim - *.bsa` in the game Data folder (always active, owner rule),
//! then archives named by `sResourceArchiveList`/`sResourceArchiveList2`, then plugin-attached archives in
//! plugin order: the five base masters, `Skyrim.ccc` entries not listed in plugins.txt, then plugins.txt.
use crate::mo2::{Instance, LooseOrigin, OriginKind};
use crate::qtini::Ini;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct ActiveBsa {
    pub path: PathBuf,
    pub providing_mod: Option<String>,
    pub rank: i32,
}

const IMPLICIT: [&str; 5] = [
    "skyrim.esm",
    "update.esm",
    "dawnguard.esm",
    "hearthfires.esm",
    "dragonborn.esm",
];

/// One plugin of the active load order (lowercase file name). `optional`: a `Skyrim.ccc` entry, which the game loads
/// only when the file exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivePlugin {
    pub name: String,
    pub optional: bool,
}

/// The active load order (esp spec §2.2): the five base masters, `Skyrim.ccc` entries absent from plugins.txt, then
/// plugins.txt `*` entries; each name once, at its first place. A plugins.txt that is not there lists nothing; one that
/// can't be read is an error, because without it a plugin's archive loses to another file.
pub fn active_plugins(inst: &Instance) -> std::io::Result<Vec<ActivePlugin>> {
    let game = game_dir(inst);
    let plugins =
        read_text(&inst.profiles.join(&inst.profile).join("plugins.txt"))?.unwrap_or_default();
    let listed: std::collections::HashSet<String> = plugins
        .lines()
        .map(|l| l.trim().trim_start_matches('*').trim().to_ascii_lowercase())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    let ccc: Vec<String> = read_text(&game.join("Skyrim.ccc"))?
        .unwrap_or_default()
        .lines()
        .map(|l| l.trim().to_ascii_lowercase())
        .filter(|l| !l.is_empty() && !listed.contains(l))
        .collect();
    let mut seen = std::collections::HashSet::new();
    Ok(IMPLICIT
        .iter()
        .map(|s| (s.to_string(), false))
        .chain(ccc.into_iter().map(|s| (s, true)))
        .chain(
            plugins
                .lines()
                .filter_map(|l| l.strip_prefix('*'))
                .map(|s| (s.trim().to_ascii_lowercase(), false)),
        )
        .filter(|(n, _)| !n.is_empty() && seen.insert(n.clone()))
        .map(|(name, optional)| ActivePlugin { name, optional })
        .collect())
}

/// Default SSE order of the vanilla archives (lowercase). Other `skyrim - *.bsa` follow alphabetically.
const VANILLA: [&str; 18] = [
    "skyrim - misc.bsa",
    "skyrim - shaders.bsa",
    "skyrim - interface.bsa",
    "skyrim - animations.bsa",
    "skyrim - meshes0.bsa",
    "skyrim - meshes1.bsa",
    "skyrim - sounds.bsa",
    "skyrim - voices_en0.bsa",
    "skyrim - textures0.bsa",
    "skyrim - textures1.bsa",
    "skyrim - textures2.bsa",
    "skyrim - textures3.bsa",
    "skyrim - textures4.bsa",
    "skyrim - textures5.bsa",
    "skyrim - textures6.bsa",
    "skyrim - textures7.bsa",
    "skyrim - textures8.bsa",
    "skyrim - patch.bsa",
];

/// Top-level files of every loose origin with one of `exts`, by lowercase name → (path, file name as on disk, the
/// highest-priority origin providing it). One `read_dir` per origin. `each` sees every hit, overridden ones too.
pub(crate) fn top_level_files<'a>(
    loose: &'a [LooseOrigin],
    exts: &[&str],
    mut each: impl FnMut(&LooseOrigin, &str),
) -> HashMap<String, (PathBuf, String, &'a LooseOrigin)> {
    let mut best: HashMap<String, (PathBuf, String, &LooseOrigin)> = HashMap::new();
    for o in loose {
        let Ok(rd) = std::fs::read_dir(&o.root) else {
            continue;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let low = name.to_ascii_lowercase();
            // Note IW: follow links like the loose walk does; a broken link or a folder link is not a file.
            if !exts.iter().any(|x| low.ends_with(x))
                || !std::fs::metadata(e.path()).is_ok_and(|m| m.is_file())
            {
                continue;
            }
            each(o, &low);
            if best.get(&low).is_none_or(|b| o.priority > b.2.priority) {
                best.insert(low, (e.path(), name, o));
            }
        }
    }
    best
}

fn read_ini(p: &Path) -> std::io::Result<Option<Ini>> {
    Ok(read_text(p)?.map(|t| Ini::parse(&t)))
}

/// `None` only when the file is not there. Any other failure is an error that names it: taken for empty, another
/// file could win. Decoding is `crate::read_text`.
fn read_text(p: &Path) -> std::io::Result<Option<String>> {
    match crate::read_text(p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        r => r
            .map(Some)
            .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", p.display()))),
    }
}

const ARCHIVE_KEYS: [&str; 2] = ["sResourceArchiveList", "sResourceArchiveList2"];

/// Archive-list entries of `Skyrim.ini` + `SkyrimCustom.ini` in `dir` (later file wins per key); `None` when no
/// file there defines either key.
fn ini_lists_in(dir: &Path) -> std::io::Result<Option<Vec<String>>> {
    let custom = read_ini(&dir.join("skyrimcustom.ini"))?;
    // A custom file that sets both keys leaves the other nothing to say, readable or not.
    let both = custom
        .as_ref()
        .is_some_and(|i| ARCHIVE_KEYS.iter().all(|k| i.get("Archive", k).is_some()));
    let base = match both {
        true => None,
        false => read_ini(&dir.join("skyrim.ini"))?,
    };
    Ok(lists_of(
        &base.into_iter().chain(custom).collect::<Vec<_>>(),
    ))
}

fn lists_of(inis: &[Ini]) -> Option<Vec<String>> {
    let mut any = false;
    let mut out = vec![];
    for key in ARCHIVE_KEYS {
        let mut val = None;
        for ini in inis {
            if let Some(v) = ini.get("Archive", key) {
                val = Some(v);
            }
        }
        any |= val.is_some();
        out.extend(
            val.unwrap_or_default()
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        );
    }
    any.then_some(out)
}

fn game_dir(inst: &Instance) -> PathBuf {
    inst.game_data
        .parent()
        .map_or_else(|| inst.game_data.clone(), Path::to_path_buf)
}

/// The folder holding the game INIs for this profile: the profile itself with `LocalSettings=true`, else
/// `<Documents>\My Games\Skyrim Special Edition` (Documents from the shell, so a OneDrive-redirected folder works).
pub fn ini_dir(inst: &Instance) -> std::io::Result<Option<PathBuf>> {
    let prof = inst.profiles.join(&inst.profile);
    let local = read_ini(&prof.join("settings.ini"))?
        .and_then(|i| i.get("General", "LocalSettings"))
        .is_some_and(|v| v.eq_ignore_ascii_case("true"));
    if local {
        return Ok(Some(prof));
    }
    Ok(documents_dir().map(|d| d.join("My Games").join("Skyrim Special Edition")))
}

#[cfg(windows)]
fn documents_dir() -> Option<PathBuf> {
    crate::win::documents_dir()
}

#[cfg(not(windows))]
fn documents_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Documents"))
}

/// The active archives, informational notes, and the load order they were ranked by, for a caller that needs it too:
/// plugins.txt is read once.
pub type Active = (Vec<ActiveBsa>, Vec<String>, Vec<ActivePlugin>);

/// [`Active`] with the INI folder of [`ini_dir`].
pub fn active_bsas(inst: &Instance, loose: &[LooseOrigin]) -> std::io::Result<Active> {
    active_bsas_with(inst, loose, ini_dir(inst)?.as_deref())
}

/// Active BSAs, reading the game INIs from `ini_dir` (`None`: no INI folder). If neither INI there defines an
/// archive list, `<game dir>\Skyrim_Default.ini` is used; if that has none either, a note says so (vanilla and
/// plugin archives are still ranked).
pub fn active_bsas_with(
    inst: &Instance,
    loose: &[LooseOrigin],
    ini_dir: Option<&Path>,
) -> std::io::Result<Active> {
    // `.bsa` files in the game Data origin, lowercase.
    let mut data = vec![];
    let idx = top_level_files(loose, &[".bsa"], |o, low| {
        if o.kind == OriginKind::GameData {
            data.push(low.to_string());
        }
    });
    let mut notes = vec![];
    let mut out: Vec<ActiveBsa> = vec![];
    let mut taken: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut push = |file: &str, out: &mut Vec<ActiveBsa>| {
        let low = file.to_ascii_lowercase();
        if taken.contains(&low) {
            return;
        }
        if let Some((path, _, o)) = idx.get(&low) {
            taken.insert(low);
            let rank = out.len() as i32;
            out.push(ActiveBsa {
                path: path.clone(),
                providing_mod: Some(o.name.clone()).filter(|m| m != "Data"),
                rank,
            });
        }
    };

    // 1. Vanilla archives present in the game Data folder: always active, default SSE order, then the rest.
    let mut vanilla: Vec<&String> = data.iter().filter(|n| n.starts_with("skyrim - ")).collect();
    vanilla.sort_by_key(|n| {
        (
            VANILLA.iter().position(|v| v == n).unwrap_or(VANILLA.len()),
            *n,
        )
    });
    for n in vanilla {
        push(n, &mut out);
    }

    // 2. INI archive lists add further archives in their listed order.
    let game = game_dir(inst);
    let lists = match ini_dir.map(ini_lists_in).transpose()?.flatten() {
        Some(l) => Some(l),
        None => read_ini(&game.join("Skyrim_Default.ini"))?.and_then(|i| lists_of(&[i])),
    };
    match lists {
        Some(l) => {
            for f in l {
                push(&f, &mut out);
            }
        }
        None => notes.push(format!(
            "no sResourceArchiveList in {} or Skyrim_Default.ini; only vanilla and plugin archives are ranked",
            ini_dir.map_or_else(|| "(no INI folder)".into(), |d| d.display().to_string())
        )),
    }

    // 3. Plugin-attached archives: base masters, Skyrim.ccc entries absent from plugins.txt, plugins.txt.
    // Only a plugin that is on disk is loaded, and attaches its archives.
    let plugins = crate::plugins::plugin_files(loose);
    let active = active_plugins(inst)?;
    for p in active.iter().filter(|p| plugins.contains_key(&p.name)) {
        let stem = p
            .name
            .rsplit_once('.')
            .map_or(p.name.as_str(), |x| x.0)
            .to_string();
        push(&format!("{stem}.bsa"), &mut out);
        push(&format!("{stem} - textures.bsa"), &mut out);
    }
    Ok((out, notes, active))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Trace-debug #24: a BOM must not hide the first section of Skyrim.ini.
    #[test]
    fn ini_lists_read_past_a_bom_and_an_ansi_byte() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("Skyrim.ini"),
            b"\xEF\xBB\xBF[Archive]\nsResourceArchiveList=A.bsa, B.bsa\n[Other]\nsName=Caf\xE9\n",
        )
        .unwrap();
        assert_eq!(ini_lists_in(d.path()).unwrap().unwrap(), ["A.bsa", "B.bsa"]);
    }
}
