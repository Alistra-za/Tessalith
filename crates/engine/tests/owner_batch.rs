//! The owner's approved changes of output bytes (Note SD): one test per row of the batch.
use engine::api::*;
use engine::config::Target;
use engine::policy::ResolvedJob;
use std::path::Path;

#[path = "common/plan_req.rs"]
mod plan_req;
use plan_req::plan_req;

fn put_rgb(root: &Path, rel: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    image::RgbImage::from_fn(16, 16, |x, y| {
        image::Rgb([x as u8 * 9 + 40, y as u8 * 7 + 40, 230])
    })
    .save(p)
    .unwrap();
}

fn plan_in(root: &Path, out: &Path) -> Plan {
    let mut req = BatchRequest::new(vec![root.to_path_buf()], out.to_path_buf(), Target::Cs);
    req.recursive = true;
    plan_req(req)
}

fn job<'a>(plan: &'a Plan, name: &str) -> &'a ResolvedJob {
    plan.jobs
        .iter()
        .find(|j| j.input.ends_with(name))
        .unwrap_or_else(|| panic!("no job for {name}"))
}

fn no_mips(j: &ResolvedJob) -> bool {
    serde_json::to_value(j.profile.mips.levels).unwrap() == "none"
}

/// T37: the built-in `interface` and `sky` rules read the path in the game, so a mod folder of that name above
/// `textures` keeps its mips. A rule of the project's own still matches the input path.
#[test]
fn builtin_ui_and_sky_rules_ignore_folders_above_textures() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("in");
    for rel in [
        "Sky/textures/armor/a_n.png",
        "Interface/textures/armor/b_n.png",
        "textures/sky/c.png",
        "textures/interface/d.png",
        "interface/e.png",
    ] {
        put_rgb(&root, rel);
    }
    let out = d.path().join("out");
    let plan = plan_in(&root, &out);
    assert!(!no_mips(job(&plan, "a_n.png")), "mod folder Sky");
    assert!(!no_mips(job(&plan, "b_n.png")), "mod folder Interface");
    assert!(no_mips(job(&plan, "c.png")));
    assert!(no_mips(job(&plan, "d.png")));
    // No `textures` folder: the input-relative path is the path in the game.
    assert!(no_mips(job(&plan, "e.png")));

    std::fs::write(
        root.join("sdc.toml"),
        "[[rules]]\nmatch = { glob = \"**/sky/**\" }\noverrides = { mips = { levels = \"none\" } }\n",
    )
    .unwrap();
    let plan = plan_in(&root, &out);
    assert!(
        no_mips(job(&plan, "a_n.png")),
        "the project's own rule matches as before"
    );
}
