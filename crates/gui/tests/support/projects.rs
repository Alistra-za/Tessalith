//! The projects whose export writes more than DDS files and a PGPatcher JSON, one module for each kind.

/// The Community Shaders JSON of a texture set and a material object.
pub mod cs_pbr {
    use super::super as support;
    use sdc_gui::model::cs_pbr::Kind;
    use sdc_gui::model::AppModel;
    use serde_json::json;
    use support::pbr_opened_plain;

    const ROCK: &str = "landscape/rock01";

    pub fn with_blocks(d: &std::path::Path) -> AppModel {
        let mut m = pbr_opened_plain(d);
        m.add_cs_block(ROCK, Kind::Txst);
        m.set_cs_edids(
            ROCK,
            Kind::Txst,
            &["LandscapeRock01".into(), "LandscapeRock01Landscape".into()],
        );
        m.set_cs_value(ROCK, Kind::Txst, "specularLevel", Some(json!(0.02)));
        m.add_cs_block(ROCK, Kind::Mato);
        m.set_cs_edids(ROCK, Kind::Mato, &["SnowMaterialObject1P".into()]);
        m
    }
}

/// Complex materials; `AppModel::set_cm_export` ticks a set's JSON.
pub mod cm {
    use super::super as support;
    use engine::config::Target;
    use image::{ImageBuffer, Rgb, Rgba};
    use sdc_gui::model::AppModel;
    use sdc_gui::settings::GuiSettings;
    use std::path::Path;
    use support::idle;

    /// Opens `<dir>/src` (exports under `<dir>/export`), High suggestions accepted, under `target`.
    pub fn open(dir: &Path, target: Target) -> AppModel {
        let settings = GuiSettings {
            export_folder: Some(dir.join("export")),
            ..GuiSettings::default()
        };
        let mut m = AppModel::new(settings, None, support::session());
        m.accept = engine::policy::AcceptSuggestions::High;
        m.open_folder(dir.join("src"));
        idle(&mut m);
        support::choose_export(&mut m, dir.join("export"));
        if target != Target::Cs {
            m.set_target(target);
            idle(&mut m);
        }
        m
    }

    /// `iron`: diffuse + `_m` with a varying (height) alpha. `bolt`: diffuse + RGB-only `_m`. `axe`: diffuse + `_em` with
    /// a varying alpha. Colourful RGB, so no VAL-M-GRAYSCALE.
    pub fn fixture(dir: &Path, target: Target) -> AppModel {
        let r = dir.join("src/m");
        std::fs::create_dir_all(&r).unwrap();
        let rgb = |x: u32, y: u32| [(x * 4) as u8, (y * 4) as u8, 90u8];
        for base in ["iron", "bolt", "axe"] {
            ImageBuffer::from_fn(64, 64, |x, y| Rgb(rgb(x, y)))
                .save(r.join(format!("{base}.png")))
                .unwrap();
        }
        for name in ["iron_m.png", "axe_em.png"] {
            ImageBuffer::from_fn(64, 64, |x, y| {
                let [a, b, c] = rgb(x, y);
                Rgba([a, b, c, (40 + x * 2) as u8])
            })
            .save(r.join(name))
            .unwrap();
        }
        ImageBuffer::from_fn(64, 64, |x, y| Rgb(rgb(x, y)))
            .save(r.join("bolt_m.png"))
            .unwrap();
        open(dir, target)
    }
}

/// Advanced skin sets, each with its `.csskin.json`.
pub mod cs_skin {
    use super::super as support;
    use image::{ImageBuffer, Rgb};
    use sdc_gui::model::AppModel;
    use sdc_gui::settings::GuiSettings;
    use std::path::Path;
    use support::{idle, session};

    pub fn colour(dir: &Path, name: &str) {
        ImageBuffer::from_fn(64, 64, |x, y| Rgb([(x * 4) as u8, (y * 4) as u8, 90u8]))
            .save(dir.join(name))
            .unwrap();
    }

    /// Advanced skin sets `bases` (diffuse, `_rfaos`, `_wet`, `_detail_n`, all colour) under `<dir>/<folder>`, exported to
    /// `<dir>/export`.
    pub fn skin_project(dir: &Path, folder: &str, bases: &[&str]) -> AppModel {
        let r = dir.join(folder);
        std::fs::create_dir_all(&r).unwrap();
        for base in bases {
            for s in ["", "_rfaos", "_wet", "_detail_n"] {
                colour(&r, &format!("{base}{s}.png"));
            }
        }
        opened_skin(dir)
    }

    pub fn opened_skin(dir: &Path) -> AppModel {
        opened_skin_at(dir, dir)
    }

    /// The project at `root` (under `dir`), exported to `<dir>/export`.
    pub fn opened_skin_at(dir: &Path, root: &Path) -> AppModel {
        let settings = GuiSettings {
            export_folder: Some(dir.join("export")),
            ..GuiSettings::default()
        };
        let mut m = AppModel::new(settings, None, session());
        m.open_folder(root.to_path_buf());
        idle(&mut m);
        support::choose_export(&mut m, dir.join("export"));
        assert_eq!(m.target, engine::config::Target::Cs);
        m
    }
}

/// Projected materials; the profile needs a block, which `set_block` gives the set of `opened`.
pub mod xpmf {
    use super::super as support;
    use image::{ImageBuffer, Luma, Rgb};
    use sdc_gui::model::cs_pbr::Kind;
    use sdc_gui::model::AppModel;
    use serde_json::Value as Json;
    use std::path::Path;
    use support::idle_long;

    const ID: &str = "landscape/rock01";

    /// As `xpmf_json.rs`: `support::pbr_opened` (rock01 auto PBR Landscape on CS) with a `_noise` and a `_detail` and a
    /// `cs_mato` block `[MatoA, MatoB]`; no `[sets.xpmf]` block yet.
    pub fn opened(dir: &Path) -> AppModel {
        let r = dir.join("textures/landscape");
        std::fs::create_dir_all(&r).unwrap();
        ImageBuffer::from_fn(64, 64, |x, y| Luma([((x + y) * 2) as u8]))
            .save(r.join("rock01_noise.png"))
            .unwrap();
        ImageBuffer::from_pixel(64, 64, Rgb([128u8, 128, 255]))
            .save(r.join("rock01_detail.png"))
            .unwrap();
        let mut m = support::pbr_opened(dir);
        m.add_cs_block(ID, Kind::Mato);
        m.set_cs_edids(ID, Kind::Mato, &["MatoA".into(), "MatoB".into()]);
        idle_long(&mut m);
        m
    }

    pub fn set_block(m: &mut AppModel, b: Option<Json>) {
        let b = b.map(|v| v.as_object().unwrap().clone());
        m.sets_doc.as_mut().unwrap().set_xpmf(ID, b);
        // As the card's edit does: a profile changes who reads a normal (Note SG).
        m.replan();
        idle_long(m);
    }

    /// As `opened`, but the set lives under `textures/pbr/landscape/`, so the Vanilla folder's paths differ from the PBR
    /// folder's (TA12): set `pbr/landscape/rock01`, shader PBR Landscape, with a `cs_mato` block.
    pub const PBR_ID: &str = "pbr/landscape/rock01";

    pub fn opened_pbr_dir(dir: &Path) -> AppModel {
        opened_pbr_dir_with(dir, |_| {})
    }

    /// `opened_pbr_dir` with `extra(<the set's folder>)` run before the folder is opened.
    pub fn opened_pbr_dir_with(dir: &Path, extra: impl FnOnce(&Path)) -> AppModel {
        use engine::config::{GreenConvention, Subtype};
        use sdc_gui::model::Answer;
        let r = dir.join("textures/pbr/landscape");
        std::fs::create_dir_all(&r).unwrap();
        ImageBuffer::from_fn(64, 64, |x, y| Rgb([(x * 4) as u8, (y * 4) as u8, 90u8]))
            .save(r.join("rock01.png"))
            .unwrap();
        ImageBuffer::from_pixel(64, 64, Rgb([128u8, 128, 255]))
            .save(r.join("rock01_normal.png"))
            .unwrap();
        ImageBuffer::from_fn(64, 64, |x, y| Luma([((x + y) * 2) as u8]))
            .save(r.join("rock01_noise.png"))
            .unwrap();
        ImageBuffer::from_pixel(64, 64, Rgb([128u8, 128, 255]))
            .save(r.join("rock01_detail.png"))
            .unwrap();
        extra(&r);
        let settings = sdc_gui::settings::GuiSettings {
            export_folder: Some(dir.join("export")),
            ..Default::default()
        };
        let mut m = AppModel::new(settings, None, support::session());
        m.accept = engine::policy::AcceptSuggestions::None;
        m.open_folder(dir.join("textures"));
        idle_long(&mut m);
        support::choose_export(&mut m, dir.join("export"));
        m.decide(
            "pbr/landscape/rock01.png",
            Answer::Subtype(Subtype::PbrAlbedo),
        );
        m.decide(
            "pbr/landscape/rock01_normal.png",
            Answer::Subtype(Subtype::PbrNormal),
        );
        m.decide(
            "pbr/landscape/rock01_normal.png",
            Answer::Green(GreenConvention::Directx),
        );
        m.set_shader(PBR_ID, Some(engine::shader::Shader::PbrLandscape.into()));
        idle_long(&mut m);
        m.add_cs_block(PBR_ID, Kind::Mato);
        m.set_cs_edids(PBR_ID, Kind::Mato, &["MatoA".into(), "MatoB".into()]);
        idle_long(&mut m);
        m
    }
}

/// A hair set with a flow map, packed or not.
pub mod hair {
    use super::super as support;
    use engine::config::Target;
    use sdc_gui::model::AppModel;
    use std::path::Path;
    use support::opened_as_the_app;

    /// `helper.role` of `<stem>_flow.png` in `folder`, and an uncompressed `_n`, whose pixels say which layout it has.
    pub fn entries(folder: &str, stem: &str, packed: bool) -> String {
        let role = if packed { "hairflow" } else { "none" };
        format!(
            "[files.\"{folder}{stem}_flow.png\"]\nhelper.role = \"{role}\"\n{}",
            uncompressed(folder, stem)
        )
    }

    pub fn uncompressed(folder: &str, stem: &str) -> String {
        format!("[files.\"{folder}{stem}_n.png\"]\nformat = \"rgba8\"\n")
    }

    pub fn px(path: &Path, c: [u8; 3]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image::ImageBuffer::from_pixel(64, 64, image::Rgb(c))
            .save(path)
            .unwrap();
    }

    /// `<stem>.png`, `<stem>_n.png` and, with `flow`, `<stem>_flow.png` in `folder`. The normal's blue and alpha are 255; the
    /// flow points along X, so a packed alpha is 128.
    pub fn textures(folder: &Path, stem: &str, flow: bool) {
        support::colour(&folder.join(format!("{stem}.png")), 90);
        px(&folder.join(format!("{stem}_n.png")), [128, 128, 255]);
        if flow {
            px(&folder.join(format!("{stem}_flow.png")), [255, 128, 0]);
        }
    }

    /// `textures/hair/x` with its flow, opened at `textures`, exports to `export`.
    pub fn project(dir: &Path, packed: bool) -> AppModel {
        let root = dir.join("textures");
        textures(&root.join("hair"), "x", true);
        open(dir, &root, &entries("hair/", "x", packed))
    }

    pub fn open(dir: &Path, root: &Path, toml: &str) -> AppModel {
        std::fs::write(root.join("sdc.toml"), toml).unwrap();
        let m = opened_as_the_app(root.to_path_buf(), dir.join("export"));
        assert_eq!(m.target, Target::Cs);
        m
    }
}

/// A mod folder; `AppModel::set_also_tick` adds the Vanilla and CM folders.
pub mod also {
    use super::super as support;
    use image::{ImageBuffer, Rgb, Rgba};
    use sdc_gui::model::AppModel;
    use std::path::Path;

    pub fn png(path: &Path, px: [u8; 4]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        ImageBuffer::from_pixel(16, 16, Rgba(px))
            .save(path)
            .unwrap();
    }

    /// `<tmp>/mods/Mod`: a PBR set `textures/pbr/arm/steel`, a plain set `textures/clutter/cup` and a complex-material
    /// candidate `textures/clutter/iron` (+ `_m`); exports go to `<tmp>/out`. Opened as the app opens a folder.
    pub fn project(d: &Path) -> AppModel {
        let m = d.join("mods/Mod");
        let t = m.join("textures");
        png(&t.join("pbr/arm/steel.png"), [200, 200, 200, 255]);
        png(&t.join("pbr/arm/steel_n.png"), [128, 128, 255, 255]);
        png(&t.join("pbr/arm/steel_rmaos.png"), [128, 255, 200, 255]);
        let c = t.join("clutter");
        std::fs::create_dir_all(&c).unwrap();
        ImageBuffer::from_fn(16, 16, |x, y| {
            Rgb([(x * 16) as u8, (y * 16) as u8, ((x + y) * 8) as u8])
        })
        .save(c.join("cup.png"))
        .unwrap();
        png(&c.join("cup_n.png"), [128, 128, 255, 255]);
        support::opened_as_the_app(m, d.join("out"))
    }
}
