//! The projects the UI driver runs on, the fake file dialog and the app-level steps (`pick`).

use crate::app_harness::{self, harness, plain_harness, try_settle, H};
use crate::oracles::ORACLES;
use crate::state::{eval_expect, state_json};
use crate::steps::{ui_step, Step};
use crate::support;
use engine::policy::AcceptSuggestions;
use engine::shader::Shader;
use image::{ImageBuffer, Luma, Rgb};
use sdc_gui::model::picker::{PickerBackend, PickerKind, PickerSpec};
use sdc_gui::model::AppModel;
use sdc_gui::settings::GuiSettings;
use std::collections::VecDeque;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub type Fixture = fn(&Path) -> AppModel;

pub const FIXTURES: &[(&str, Fixture)] = &[
    ("demo", demo_opened),
    ("helpers", helpers_opened),
    ("archives", archives_opened),
];

#[allow(
    dead_code,
    reason = "the shared archive builder offers more helpers than this fixture uses"
)]
#[path = "../../../vfs/tests/common/mod.rs"]
mod bsa_fixture;

/// A folder of real `.bsa` files that `archives_files` copies into `bsa/`; only `ui_drive`'s `main` sets it.
static REAL_ARCHIVES: OnceLock<PathBuf> = OnceLock::new();

/// Names the folder whose `.bsa` files the `archives` fixture copies in (it is only read). Set once, before a fixture
/// starts.
#[allow(
    dead_code,
    reason = "only tests/ui_drive/main.rs calls it; ui_proof includes this file too"
)]
pub fn set_real_archives(dir: PathBuf) {
    let _ = REAL_ARCHIVES.set(dir);
}

/// Writes the `archives` fixture's generated files (not the demo project) into a new folder `dir`, for the CLI.
/// Fails when `dir` already exists, so it never writes over a file and two runs never share a folder.
pub fn export_crafted(dir: &Path) -> std::io::Result<()> {
    export_with(dir, None)
}

pub fn export_with(dir: &Path, real: Option<&Path>) -> std::io::Result<()> {
    std::fs::create_dir(dir)?;
    archives_files(dir, real).inspect_err(|_| {
        // only the folder created just above: a refused (existing) folder returned before this
        let _ = std::fs::remove_dir_all(dir);
    })
}

/// What a driver run does with `SDC_ARCHIVES_BSA` and `SDC_ARCHIVES_CRAFTED` (`main` reads them and passes the values).
#[derive(Debug, PartialEq, Eq)]
pub struct ArchivesEnv {
    pub bsa: Option<PathBuf>,
    pub crafted: Option<PathBuf>,
}

/// Only a run of the `archives` fixture uses the variables; any other fixture ignores them, so a variable left set in
/// the shell cannot fail or export from a `demo` run.
pub fn archives_env_plan(
    fixture: &str,
    bsa: Option<std::ffi::OsString>,
    crafted: Option<std::ffi::OsString>,
) -> ArchivesEnv {
    let on = fixture == "archives";
    ArchivesEnv {
        bsa: bsa.filter(|_| on).map(PathBuf::from),
        crafted: crafted.filter(|_| on).map(PathBuf::from),
    }
}

/// The demo project plus the Archives page's inputs: archives in `bsa/`, folders to pack in `pack/`, a destination that
/// already holds files in `dest_existing/` and an empty `out/`. A separate fixture because changing `demo` would move
/// every count the goals pin (Note HN8).
fn archives_opened(dir: &Path) -> AppModel {
    archives_files(dir, REAL_ARCHIVES.get().map(PathBuf::as_path))
        .unwrap_or_else(|e| panic!("the archives fixture: {e}"));
    demo_opened(dir)
}

/// Writes the generated files. A write error stops the later writes and is returned, naming the path.
fn archives_files(dir: &Path, real: Option<&Path>) -> std::io::Result<()> {
    use bsa_fixture::{build, compressible, noise, Rec};
    let failed = std::cell::RefCell::new(None);
    let put = |rel: &str, bytes: &[u8]| {
        if failed.borrow().is_some() {
            return;
        }
        let p = dir.join(rel);
        // Never over a copied real archive of the same name.
        let r = std::fs::create_dir_all(p.parent().expect("a relative path with a folder"))
            .and_then(|()| std::fs::File::create_new(&p))
            .and_then(|mut f| f.write_all(bytes));
        if let Err(e) = r {
            *failed.borrow_mut() = Some(std::io::Error::new(
                e.kind(),
                format!("{}: {e}", p.display()),
            ));
        }
    };
    std::fs::create_dir_all(dir.join("bsa"))?;
    if let Some(src) = real {
        for e in std::fs::read_dir(src)
            .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", src.display())))?
            .flatten()
        {
            if e.path()
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("bsa"))
            {
                std::fs::copy(e.path(), dir.join("bsa").join(e.file_name())).map_err(|x| {
                    std::io::Error::new(x.kind(), format!("{}: {x}", e.path().display()))
                })?;
            }
        }
    }
    // 7 files like `doc_shots::archives_view`'s StoneWork.bsa: textures LZ4, the rest stored
    let clean: [(&str, &str, usize); 7] = [
        ("meshes\\arch", "wall.nif", 3100),
        ("textures\\arch", "wall.dds", 44_000),
        ("textures\\arch", "wall_n.dds", 44_000),
        ("textures\\plants", "fern.dds", 22_000),
        ("scripts", "a.pex", 700),
        ("scripts", "b.pex", 900),
        ("interface", "menu.swf", 1200),
    ];
    let clean_data: Vec<Vec<u8>> = clean
        .iter()
        .enumerate()
        .map(|(i, (f, _, len))| {
            if f.starts_with("textures") {
                compressible(*len, i as u64 + 1)
            } else {
                noise(*len, i as u64 + 1)
            }
        })
        .collect();
    let clean_recs: Vec<Rec> = clean
        .iter()
        .zip(&clean_data)
        .map(|((f, n, _), data)| Rec {
            folder: f.as_bytes(),
            file: n.as_bytes(),
            data,
            lz4: f.starts_with("textures"),
        })
        .collect();
    put("bsa/clean.bsa", &build(&clean_recs, true, false, 0x3));
    let d = b"payload-0123456789";
    let uni = "\u{dc}n\u{ef}c\u{f6}d\u{e9}_\u{65e5}\u{672c}.dds";
    let names: Vec<(&[u8], &[u8])> = vec![
        (b"textures", b"ok.dds"),
        (b"..\\..\\escape", b"evil.txt"),
        (b"textures\\..\\..\\up", b"evil2.txt"),
        (b"C:\\abs", b"abs.txt"),
        (b"\\rooted", b"r.txt"),
        (b"textures\\dev", b"CON.dds"),
        (b"textures\\dev", b"nul"),
        (b"textures\\dev", b"trail. "),
        (b"textures\\dot.", b"x.dds"),
        (b"textures\\dev", b"a:stream.dds"),
        (b"textures\\Case", b"File.dds"),
        (b"textures\\case", b"file.dds"),
        (b"textures\\dup", b"same.dds"),
        (b"textures\\dup", b"same.dds"),
        (b"textures\\uni", uni.as_bytes()),
        (b"textures\\uni", b"caf\xE9.dds"),
        (b"textures/fwd", b"slash.dds"),
        (b"", b"rootfile.txt"),
        (b"textures\\sep", b"a\\..\\..\\..\\b.txt"),
        (b"textures\\sep", b".."),
        (b"textures\\q", b"what?.dds"),
    ];
    let recs: Vec<Rec> = names
        .iter()
        .map(|(f, n)| Rec {
            folder: f,
            file: n,
            data: d,
            lz4: false,
        })
        .collect();
    put("bsa/hostile.bsa", &build(&recs, false, false, 0x2));
    put("bsa/notabsa.bsa", b"this is not an archive");
    put("bsa/empty.bsa", &build(&[], true, false, 0));
    std::fs::create_dir_all(dir.join("pack/empty"))?;
    std::fs::create_dir_all(dir.join("out"))?;
    for i in 0..3u64 {
        put(
            &format!("pack/texonly/textures/big{i}.dds"),
            &noise(300_000, i + 1),
        );
    }
    put("pack/mixed/meshes/arch/wall.nif", &noise(4000, 11));
    put(
        "pack/mixed/textures/arch/wall.dds",
        &compressible(90_000, 12),
    );
    put(
        "pack/mixed/textures/arch/wall_n.dds",
        &compressible(90_000, 13),
    );
    put(
        &format!("pack/mixed/textures/arch/{uni}"),
        &compressible(9_000, 14),
    );
    put("pack/mixed/sound/fx/hit.wav", &compressible(5000, 15));
    put("pack/mixed/scripts/a.pex", &noise(700, 16));
    put("pack/mixed/interface/thismodsupports.json", b"{}");
    put("pack/mixed/source/art.psd", &noise(2000, 17));
    put("pack/mixed/source/keep.txt", b"keep me");
    put("pack/mixed/readme.txt", b"root level file");
    put("pack/mixed/textures/notes.psd", &noise(500, 18));
    // a destination that already holds archives and a plugin nobody recorded
    put("dest_existing/mixed.bsa", b"someone else's archive");
    put("dest_existing/mixed1.bsa", b"stale numbered archive");
    put(
        "dest_existing/mixed - Textures.bsa",
        b"stale textures archive",
    );
    put("dest_existing/mixed.esp", b"someone else's plugin");
    put("dest_existing/mixed1.esp", b"stale numbered plugin");
    failed.into_inner().map_or(Ok(()), Err)
}

/// Answers file dialogs from a queue; an empty queue is Cancel. `asked` records every dialog and its answer.
#[derive(Default)]
pub struct DriverPicker {
    answers: Mutex<VecDeque<PathBuf>>,
    pub asked: Mutex<Vec<String>>,
}

impl DriverPicker {
    pub fn queue(&self, p: PathBuf) {
        self.answers.lock().unwrap().push_back(p);
    }
}

impl PickerBackend for DriverPicker {
    fn pick(&self, spec: &PickerSpec) -> Option<PathBuf> {
        let answer = self.answers.lock().unwrap().pop_front();
        // the backend sees the spec, not the purpose: the title when it has one, else the kind of dialog
        let what = spec.title.unwrap_or(match spec.kind {
            PickerKind::Folder => "folder",
            PickerKind::File { .. } => "file",
            PickerKind::Save { .. } => "save",
        });
        let shown = answer
            .as_ref()
            .map_or("cancel".to_string(), |p| p.display().to_string());
        self.asked.lock().unwrap().push(format!("{what}: {shown}"));
        answer
    }
}

pub struct Run {
    pub dir: PathBuf,
    pub picker: Arc<DriverPicker>,
}

/// The demo project opened as the doc shots open it (cobble on PBR), with the export folder inside `dir`.
fn demo_opened(dir: &Path) -> AppModel {
    let root = app_harness::demo(dir);
    open_project(
        dir,
        root,
        None,
        &[("architecture/stone/cobble", Shader::Pbr)],
    )
}

/// Opens `root` with the export folder inside `dir`, `accept` set before the open when given, then each shader set.
fn open_project(
    dir: &Path,
    root: PathBuf,
    accept: Option<AcceptSuggestions>,
    shaders: &[(&str, Shader)],
) -> AppModel {
    let export = dir.join("export");
    let settings = GuiSettings {
        export_folder: Some(export.clone()),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, support::session());
    if let Some(a) = accept {
        m.accept = a;
    }
    m.open_folder(root);
    assert!(
        m.wait_idle(Duration::from_secs(60)),
        "planning did not finish"
    );
    for (set, shader) in shaders {
        m.set_shader(set, Some((*shader).into()));
    }
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.set_export_folder(export);
    assert!(m.wait_idle(Duration::from_secs(60)));
    m
}

/// The demo plus a `props/crate` set whose helpers dock on the cards (Note HN, Decision 1). A second fixture because
/// changing `demo` would move every count the goals and journeys pin. Suggestions are accepted (High) so the raw maps
/// become helpers, as in `helper_panel.rs`.
fn helpers_opened(dir: &Path) -> AppModel {
    let root = app_harness::demo(dir);
    let props = root.join("props");
    std::fs::create_dir_all(&props).unwrap();
    let save = |name: &str, f: &dyn Fn(u32, u32) -> [u8; 3]| {
        ImageBuffer::from_fn(128, 128, |x, y| Rgb(f(x, y)))
            .save(props.join(name))
            .unwrap();
    };
    save("crate.png", &|x, y| [x as u8, y as u8, 90]);
    save("crate_cnr.png", &|_, _| [128, 128, 255]);
    for n in ["roughness", "opacity", "metallic"] {
        ImageBuffer::from_fn(128, 128, |x, _| Luma([x as u8]))
            .save(props.join(format!("crate_{n}.png")))
            .unwrap();
    }
    std::fs::write(
        root.join("sdc.toml"),
        "[files.\"props/crate_roughness.png\"]\nhelper.fills = [\"rmaos.r\", \"cnr.a\"]\n\n\
         [files.\"props/crate_opacity.png\"]\nhelper.role = \"opacity\"\n\n\
         [files.\"props/crate_metallic.png\"]\nhelper.fills = []\n",
    )
    .unwrap();
    open_project(
        dir,
        root,
        Some(AcceptSuggestions::High),
        &[
            ("architecture/stone/cobble", Shader::Pbr),
            ("props/crate", Shader::Pbr),
        ],
    )
}

/// The fixture called `name`, or an error listing the known ones.
pub fn lookup(name: &str) -> Result<Fixture, String> {
    FIXTURES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, f)| *f)
        .ok_or_else(|| {
            let known: Vec<&str> = FIXTURES.iter().map(|(n, _)| *n).collect();
            format!("unknown fixture \"{name}\"; known: {}", known.join(", "))
        })
}

/// Build the fixture in `dir` and start the app on it; `wgpu` false skips the GPU (no `render()`).
pub fn start(fixture: &str, dir: &Path, wgpu: bool) -> Result<(H, Run), String> {
    start_with(fixture, dir, if wgpu { harness } else { plain_harness })
}

/// `start` with the harness `make` builds.
pub fn start_with(fixture: &str, dir: &Path, make: fn(AppModel) -> H) -> Result<(H, Run), String> {
    let m = lookup(fixture)?(dir);
    let picker = Arc::new(DriverPicker::default());
    m.picker.set_backend(picker.clone());
    let mut h = make(m);
    h.state_mut().shell_log = Some(vec![]);
    settled(&mut h, 10)?;
    Ok((
        h,
        Run {
            dir: dir.to_path_buf(),
            picker,
        },
    ))
}

/// An `Expect` or `Check` step against the model as it is now; `Some(note)` is a check that could not decide.
pub fn evaluate(h: &H, step: &Step) -> Result<Option<String>, String> {
    let m = &h.state().model;
    match step {
        Step::Expect {
            fact,
            equals,
            contains,
            absent,
        } => eval_expect(
            &state_json(m),
            fact,
            equals.as_ref(),
            contains.as_ref(),
            *absent,
        )
        .map(|()| None),
        Step::Check { name } => match ORACLES.iter().find(|(n, _)| n == name) {
            Some((_, f)) => f(m),
            None => {
                let known: Vec<&str> = ORACLES.iter().map(|(n, _)| *n).collect();
                Err(format!(
                    "unknown check \"{name}\"; known: {}",
                    known.join(", ")
                ))
            }
        },
        _ => Err("not an expect or check step".into()),
    }
}

/// A timeout is the step's failure, so its frame and `run.json` are still written.
pub fn settled(h: &mut H, frames: usize) -> Result<(), String> {
    let idle = try_settle(h, frames);
    idle.then_some(())
        .ok_or_else(|| "model still busy after 60 s".into())
}

/// Run one step. `Some(note)` is text the caller reports beside the step.
pub fn app_step(h: &mut H, run: &Run, step: &Step) -> Result<Option<String>, String> {
    match step {
        Step::Pick { path } => {
            let p = Path::new(path);
            if p.is_absolute()
                || p.has_root()
                || p.components().any(|c| matches!(c, Component::ParentDir))
            {
                return Err(format!(
                    "pick path \"{path}\" must be relative and inside the fixture folder"
                ));
            }
            run.picker.queue(run.dir.join(p));
        }
        Step::Settle { frames } => {
            settled(h, *frames)?;
        }
        Step::Expect { .. } | Step::Check { .. } => return evaluate(h, step),
        other => {
            ui_step(h, other)?;
            settled(h, 2)?;
        }
    }
    Ok(None)
}
