//! Hair in motion in the Meshes view (Note QF): a strand of three bones, made here, on a skeleton of two.
#[path = "../../nif/tests/builder/mod.rs"]
mod builder;
#[path = "../../modscan/tests/common/mod.rs"]
mod common;
#[path = "../../esp/tests/common/mod.rs"]
mod esps;
use crate::support;
use builder::hkx::{Pack, REST};
use builder::scenes::{lsp, net, texset};
use builder::{scenes, Nif, W};
use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::meshes::physics::Role;
use sdc_gui::model::meshes::MeshesModel;
use sdc_gui::model::picker::{PickerBackend, PickerSpec};
use sdc_gui::model::viewport3d::{Content, V3Cmd, V3Reply};
use sdc_gui::settings::MeshesSettings;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

const HEAD: &str = "NPC Head [Head]";
const FEMALE: &str = "meshes/actors/character/character assets female/skeleton_female";
const XML: &str = "SKSE/Plugins/hdtSkinnedMeshConfigs/strand.xml";
const PATTERNS: &str = "SKSE/Plugins/hdtSkinnedMeshConfigs/patterns/strand.xml";
/// Where the last bone is in the file, and before anything has moved.
const TIP: [f32; 3] = [0.0, -5.0, 102.0];
/// How far above the head the rest pose has `EAR`, which no physics moves. The skeleton's .nif and the mesh have it at 3.
const UP: f32 = 7.0;
const EAR: &str = "Ear";

fn placed(name: i32, at: [f32; 3], children: &[i32]) -> Vec<u8> {
    in_size(1.0, name, at, children)
}

fn in_size(size: f32, name: i32, at: [f32; 3], children: &[i32]) -> Vec<u8> {
    let turn = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    let w = net(name).u32(14).fs(&at).fs(&turn).f(size).i32(-1);
    let w = children
        .iter()
        .fold(w.u32(children.len() as u32), |w, c| w.i32(*c));
    w.u32(0).0
}

fn skeleton() -> Vec<u8> {
    let mut n = Nif::new(100);
    let [root, npc, head, ear] = ["skeleton.nif", "NPC", HEAD, EAR].map(|s| n.string(s));
    n.block("NiNode", placed(root, [0.0; 3], &[1]));
    n.block("NiNode", placed(npc, [0.0; 3], &[2]));
    // Not where the .hkx has it.
    n.block("NiNode", placed(head, [0.0, 0.0, 50.0], &[3]));
    n.block("NiNode", placed(ear, [0.0, 0.0, 3.0], &[]));
    n.bytes()
}

fn rest_pose() -> Vec<u8> {
    let mut up = REST;
    up[2] = 120.0;
    let mut ear = REST;
    ear[2] = UP;
    let mut p = Pack::default();
    p.skeleton("NPC", &[("NPC", -1, REST), (HEAD, 0, up), (EAR, 1, ear)]);
    p.bytes()
}

/// The ear, with an extra data block.
fn carrying(name: i32, extra: i32) -> Vec<u8> {
    let turn = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    let w = W::default().i32(name).u32(1).i32(extra).i32(-1);
    let w = w.u32(14).fs(&[0.0, 0.0, 3.0]).fs(&turn).f(1.0).i32(-1);
    w.u32(0).u32(0).0
}

/// Head (1) at 120, One (2) to Three (4) and the ear (10) below it, and a triangle (5) with a corner on each of the three.
/// Its last one hangs on another node named "three" (11), and a skin takes the first of a name. The head has another size
/// here than in the skeleton, whose head it becomes. The ear has a physics file too, which the game doesn't look at.
fn hair(names_physics: bool, head: &str) -> Vec<u8> {
    let mut n = Nif::new(100);
    let [root, head, one, two, three, shape] =
        ["hair.nif", head, "One", "Two", "Three", "Strand"].map(|s| n.string(s));
    let [ear, twin] = [EAR, "three"].map(|s| n.string(s));
    let named = n.string("HDT Skinned Mesh Physics Object");
    let xml = n.string(&XML.replace('/', "\\"));
    let other = n.string("SKSE\\Plugins\\other.xml");
    let below = [0.0, 0.0, -6.0];
    let extra: &[i32] = if names_physics { &[13] } else { &[] };
    n.block("NiNode", scenes::node(root, extra, &[1, 5]));
    n.block(
        "NiNode",
        in_size(1.5, head, [0.0, 0.0, 120.0], &[2, 10, 11]),
    );
    n.block("NiNode", placed(one, [0.0, -5.0, -6.0], &[3]));
    n.block("NiNode", placed(two, below, &[4]));
    n.block("NiNode", placed(three, below, &[]));
    let w = scenes::avobj(net(shape))
        .fs(&[0.0; 4])
        .i32(6)
        .i32(8)
        .i32(-1);
    let w = w.u64((0x41 << 44) | 7).u16(1).u16(3).u32(3 * 28 + 6);
    let corners = [[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let w = corners.iter().enumerate().fold(w, |w, (bone, at)| {
        let w = w.fs(at).f(0.0);
        // 1.0 as a half float, then the bones.
        w.u16(0x3C00).u16(0).u32(0).u32(bone as u32)
    });
    n.block("BSTriShape", w.u16(0).u16(1).u16(2).u32(0).0);
    let w = W::default().i32(7).i32(-1).i32(0).u32(4);
    n.block("NiSkinInstance", w.i32(2).i32(3).i32(11).i32(10).0);
    let still = |w: W| {
        let w = w.fs(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
        w.fs(&[0.0; 3]).f(1.0)
    };
    let w = still(W::default()).u32(4).u8(0);
    let w = (0..4).fold(w, |w, _| still(w).fs(&[0.0; 4]).u16(0));
    n.block("NiSkinData", w.0);
    n.block("BSLightingShaderProperty", lsp(0, 9));
    n.block("BSShaderTextureSet", texset(&["textures\\red.dds"]));
    n.block("NiNode", carrying(ear, 12));
    n.block("NiNode", placed(twin, [0.0, 40.0, 0.0], &[]));
    n.block("NiStringExtraData", W::default().i32(named).i32(other).0);
    if names_physics {
        n.block("NiStringExtraData", W::default().i32(named).i32(xml).0);
    }
    n.bytes()
}

fn physics() -> String {
    let bone =
        |n: &str| format!("<bone name='{n}'><mass>1</mass><inertia x='20' y='20' z='20'/></bone>");
    let joint = |b: &str, a: &str| format!("<pattern name='joint' of='{b}' on='{a}'/>");
    format!(
        "<system><bone name='{HEAD}'/>{}{}{}{}{}{}<per-vertex-shape name='Body'/></system>",
        bone("One"),
        bone("Two"),
        bone("Three"),
        joint("One", HEAD),
        joint("Two", "One"),
        joint("Three", "Two")
    )
}

const JOINT: &str =
    "<patterns><pattern-default name='joint'><param name='of'/><param name='on'/><body>
    <generic-constraint bodyA='${of}' bodyB='${on}'><frameInB><origin x='0' y='0' z='0'/></frameInB>
    <linearLowerLimit x='0' y='0' z='0'/><linearUpperLimit x='0' y='0' z='0'/>
    <angularLowerLimit x='-1' y='-1' z='-1'/><angularUpperLimit x='1' y='1' z='1'/>
    </generic-constraint></body></pattern-default></patterns>";

struct Stand {
    d: tempfile::TempDir,
    m: MeshesModel,
    cmds: Receiver<V3Cmd>,
    /// The height that the ear was sent to last.
    ear: f32,
    /// Loads get no answer yet; the last one.
    slow: bool,
    loading: Option<u64>,
}

impl Stand {
    /// Mod C wins over B, and B over A, which has the mesh. What a lower mod has of a file is no such file at all.
    fn new(change: impl FnOnce(&dyn Fn(&str, &str, Option<&[u8]>))) -> Stand {
        let d = common::instance_fixture("+C\n+B\n+A\n");
        let put = |of: &str, rel: &str, bytes: Option<&[u8]>| {
            let p = d.path().join("mods").join(of).join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            match bytes {
                Some(b) => std::fs::write(p, b).unwrap(),
                None => std::fs::remove_file(p).unwrap(),
            }
        };
        put("A", "meshes/hair.nif", Some(&hair(true, HEAD)));
        put("A", &format!("{FEMALE}.nif"), Some(b"no mesh"));
        put("B", &format!("{FEMALE}.nif"), Some(&skeleton()));
        put("C", &format!("{FEMALE}.hkx"), Some(&rest_pose()));
        put("A", XML, Some(b"no physics"));
        put("B", XML, Some(physics().as_bytes()));
        put("A", PATTERNS, Some(b"no pattern"));
        put("C", PATTERNS, Some(JOINT.as_bytes()));
        change(&put);
        let mut m = Stand::program(&d, MeshesSettings::default());
        m.use_instance(d.path().to_path_buf(), "Default".into());
        scan(&mut m);
        Stand::with(d, m)
    }

    fn program(d: &tempfile::TempDir, settings: MeshesSettings) -> MeshesModel {
        let mut m = MeshesModel::new(Some(d.path().join("scan.db")), settings);
        m.procs = sdc_gui::model::meshes::no_procs;
        m.activate_with(None);
        m
    }

    /// The program is closed and started again: it has the same scan, and the settings as they were left.
    fn started_again(mut self) -> Stand {
        let settings = self.m.take_settings().expect("changed settings");
        let m = Stand::program(&self.d, settings);
        Stand::with(self.d, m)
    }

    /// With the hair picked in the list.
    fn with(d: tempfile::TempDir, mut m: MeshesModel) -> Stand {
        let a = m.mods.iter().find(|r| r.name == "A").unwrap().id;
        m.select_mod(a);
        let hair = m.nifs.iter().find(|n| n.path.ends_with("hair.nif"));
        m.select_nif(hair.unwrap().copy_id);
        while m.poll_card_ctrls() {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(m.error, None);
        let cmds = m.v3.attach_test_thread();
        Stand {
            d,
            m,
            cmds,
            ear: 0.0,
            slow: false,
            loading: None,
        }
    }

    /// A drawn frame; where the tip was sent to in it.
    fn frame(&mut self, dt: f32) -> Option<[f32; 3]> {
        self.m.tick_physics(dt);
        self.m.v3.request_frame(64, 64);
        let mut tip = None;
        for c in self.cmds.try_iter() {
            match c {
                V3Cmd::SetPlaces { places, .. } => {
                    let bones = places[0].bones.as_ref().expect("a skin");
                    tip = Some(std::array::from_fn(|k| bones[2][k][3]));
                    self.ear = bones[3][2][3];
                }
                V3Cmd::Load { id, .. } | V3Cmd::LoadParsed { id, .. } => self.loading = Some(id),
                _ => {}
            }
        }
        if let Some(id) = self.loading.take_if(|_| !self.slow) {
            self.m.v3.handle(V3Reply::Loaded {
                id,
                report: Default::default(),
                bounds: Some(([0.0; 3], 1.0)),
            });
        }
        tip
    }

    /// Frames that take no time until nothing is on its way any more; all that was sent to the view.
    fn settle(&mut self) -> Vec<[f32; 3]> {
        let t = Instant::now();
        let mut tips = vec![];
        loop {
            tips.extend(self.frame(0.0));
            let p = self.m.physics.as_ref().expect("the physics is open");
            assert!(!p.playing);
            if !p.busy() {
                return tips;
            }
            assert!(t.elapsed() < Duration::from_secs(60), "no answer");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn open(change: impl FnOnce(&dyn Fn(&str, &str, Option<&[u8]>))) -> (Stand, Vec<[f32; 3]>) {
        let mut s = Stand::new(change);
        s.frame(0.0);
        s.m.open_physics();
        let tips = s.settle();
        (s, tips)
    }

    fn error(&self) -> &str {
        self.m
            .physics
            .as_ref()
            .unwrap()
            .error
            .as_deref()
            .unwrap_or_default()
    }

    fn play(&mut self) {
        self.m.physics.as_mut().unwrap().play();
    }

    fn restart(&mut self) {
        let setup = self.m.physics_setup.clone();
        self.m.physics.as_mut().unwrap().restart(&setup);
    }

    /// Plays so many frames and pauses; the farthest that the tip was from its start.
    fn played(&mut self, frames: usize) -> f32 {
        self.played_from(TIP, frames, |_| {})
    }

    /// The same from another start. `soon`: what happens after ten frames, while it plays.
    fn played_from(
        &mut self,
        start: [f32; 3],
        frames: usize,
        soon: impl Fn(&mut MeshesModel),
    ) -> f32 {
        self.play();
        let mut tips = vec![];
        for n in 0..frames {
            if n == 10 {
                soon(&mut self.m);
            }
            tips.extend(self.frame(1.0 / 60.0));
            std::thread::sleep(Duration::from_millis(1));
        }
        self.m.physics.as_mut().unwrap().playing = false;
        tips.extend(self.settle());
        tips.iter().map(|t| off(*t, start)).fold(0.0, f32::max)
    }

    /// The skeleton that the physics took is that of the mod `of`.
    fn has_the_skeleton_of(&self, of: &str) {
        assert_eq!(self.error(), "");
        let p = self.m.physics.as_ref().unwrap();
        let found = p.files[Role::Skeleton as usize].as_deref().unwrap();
        let own = self.own(of, &format!("{FEMALE}.nif"));
        assert!(same(found, &own), "{found:?}");
    }

    fn own(&self, of: &str, rel: &str) -> PathBuf {
        self.d.path().join("mods").join(of).join(rel)
    }
}

fn scan(m: &mut MeshesModel) {
    m.request_scan();
    assert!(m.take_request());
    m.start();
    let t = Instant::now();
    m.poll();
    while m.scanning() || m.poll_card_ctrls() {
        assert!(t.elapsed() < Duration::from_secs(60), "scan did not end");
        std::thread::sleep(Duration::from_millis(5));
        m.poll();
    }
}

fn off(tip: [f32; 3], start: [f32; 3]) -> f32 {
    (0..3)
        .map(|k| (tip[k] - start[k]).powi(2))
        .sum::<f32>()
        .sqrt()
}

fn same(a: &Path, b: &Path) -> bool {
    a.canonicalize().unwrap() == b.canonicalize().unwrap()
}

#[test]
fn each_file_is_the_one_that_the_game_loads() {
    let (s, tips) = Stand::open(|_| {});
    assert_eq!(s.error(), "");
    let p = s.m.physics.as_ref().unwrap();
    let all = [
        (Role::Physics, "B", XML.to_string()),
        (Role::Skeleton, "B", format!("{FEMALE}.nif")),
        (Role::Pose, "C", format!("{FEMALE}.hkx")),
    ];
    for (role, of, rel) in all {
        let found = p.files[role as usize].as_deref().unwrap();
        assert!(same(found, &s.own(of, &rel)), "{role:?}: {found:?}");
    }
    assert!(
        p.notes.iter().any(|n| n.contains("no skinned shape Body")),
        "{:?}",
        p.notes
    );
    assert!(tips.len() == 1 && off(tips[0], TIP) < 0.01, "{tips:?}");
    // The rest pose, not the skeleton's .nif, says where the bones are.
    assert!((s.ear - (120.0 + UP)).abs() < 0.01, "{}", s.ear);
}

#[test]
fn play_moves_the_bones_and_restart_begins_again() {
    let (mut s, start) = Stand::open(|_| {});
    // Paused, it stays there and sends nothing more.
    assert_eq!((s.frame(1.0), s.frame(1.0)), (None, None));
    assert!(s.played(120) > 2.0);
    assert_eq!(s.frame(1.0), None);
    s.restart();
    assert_eq!(s.settle(), start);
    assert!(s.played(60) > 0.1);
}

/// The turn isn't over before anyone has seen it.
#[test]
fn time_stands_still_until_the_view_has_loaded() {
    let mut s = Stand::new(|_| {});
    s.frame(0.0);
    s.slow = true;
    s.m.open_physics();
    let t = Instant::now();
    while !s.m.physics.as_ref().unwrap().ready() {
        assert!(t.elapsed() < Duration::from_secs(60) && s.error().is_empty());
        s.frame(0.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(s.played(120), 0.0);
    s.slow = false;
    s.frame(0.0);
    assert!(s.played(120) > 2.0);
}

/// Shaders that are still compiled leave the picture from before on screen.
#[test]
fn time_stands_still_behind_the_old_picture() {
    let (mut s, _) = Stand::open(|_| {});
    let frame = sdc_gui::model::viewport3d::Frame {
        width: 1,
        height: 1,
        rgba: vec![0; 4],
        id: s.m.v3.render_sent_for_test(),
    };
    s.m.v3.handle(V3Reply::Frame {
        frame: Arc::new(frame),
        timing: Default::default(),
    });
    s.slow = true;
    s.m.set_physics_actor(false);
    // The mesh as it was is loaded first.
    while !s.m.physics.as_ref().unwrap().ready() {
        s.frame(0.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    s.m.v3.handle(V3Reply::Loaded {
        id: s.loading.take().unwrap(),
        report: render3d::LoadReport {
            shapes: 1,
            pending: 1,
            ..Default::default()
        },
        bounds: Some(([0.0; 3], 1.0)),
    });
    assert_eq!(s.played(120), 0.0);
    s.m.v3.handle(V3Reply::Effects {
        drawing: 1,
        waiting: 0,
    });
    s.m.v3.handle(V3Reply::Shapes(vec![]));
    assert!(s.played(120) > 2.0);
}

/// Another profile is chosen or the mods are put in another order, and not scanned yet: the mesh on screen is still one
/// of the old. It stays so when the program starts again.
#[test]
fn the_files_come_from_the_load_order_of_the_scan() {
    let mut s = Stand::new(|put| {
        put("..", "profiles/Other/modlist.txt", Some(b"+A\n"));
    });
    s.frame(0.0);
    let default = s.d.path().join("profiles/Default/modlist.txt");
    std::fs::write(default, "+A\n+C\n").unwrap();
    s.m.open_physics();
    s.settle();
    s.has_the_skeleton_of("B");
    s.m.use_instance(s.d.path().to_path_buf(), "Other".into());
    s.m.open_physics();
    s.settle();
    s.has_the_skeleton_of("B");
    let mut s = s.started_again();
    assert!(s.m.source_text().ends_with("profile Other"));
    s.frame(0.0);
    s.m.open_physics();
    s.settle();
    s.has_the_skeleton_of("B");
    // From the next scan on it is the other one, whose only mod has no rest pose.
    scan(&mut s.m);
    let mut s = Stand::with(s.d, s.m);
    s.frame(0.0);
    s.m.open_physics();
    s.settle();
    let gone = "skeleton_female.hkx isn't found";
    assert!(s.error().contains(gone), "{}", s.error());
}

#[test]
fn wind_blows_the_strand() {
    let (mut s, _) = Stand::open(|_| {});
    let calm = s.played(50);
    s.restart();
    s.settle();
    // While it plays: a restart would take the wind along by itself.
    let windy = s.played_from(TIP, 50, |m| {
        m.physics_setup.wind = 1.0;
        let setup = m.physics_setup.clone();
        m.physics.as_mut().unwrap().set_wind(&setup);
    });
    assert!((calm - windy).abs() > 0.5, "{calm} {windy}");
}

#[test]
fn closing_or_another_content_ends_it() {
    let (mut s, _) = Stand::open(|_| {});
    assert!(matches!(s.m.v3.content(), Some(Content::Parsed { .. })));
    s.m.close_physics();
    assert!(s.m.physics.is_none() && matches!(s.m.v3.content(), Some(Content::Mesh(_))));
    s.m.open_physics();
    s.settle();
    s.m.open_edit();
    assert!(s.m.edit.is_some() && s.m.physics.is_none());
    let content = s.m.v3.content().cloned();
    s.frame(0.0);
    assert!(s.m.physics.is_none() && s.m.v3.content() == content.as_ref());
    s.m.close_edit();
    s.m.open_physics();
    s.m.v3.set_mesh(None);
    s.frame(0.0);
    assert!(s.m.physics.is_none() && s.m.v3.content().is_none());
}

/// A mesh may hang on a bone that only the skeleton has. It stands where the file has it all the same.
#[test]
fn a_mesh_without_the_bone_it_hangs_on_moves_too() {
    let (mut s, tips) = Stand::open(|put| put("A", "meshes/hair.nif", Some(&hair(true, "Wig"))));
    assert_eq!(s.error(), "");
    // The wig is a node of its own, so its size counts here: one and a half times as far from the head.
    let start = [0.0, -7.5, 93.0];
    assert!(tips.len() == 1 && off(tips[0], start) < 0.01, "{tips:?}");
    assert!(s.played_from(start, 120, |_| {}) > 2.0);
}

/// An Edit that can't open leaves the mesh as it was before the physics, not read anew.
#[test]
fn a_refused_edit_gives_the_mesh_back() {
    let mut s = Stand::new(|_| {});
    s.frame(0.0);
    let before = s.m.v3.content().cloned();
    s.m.open_physics();
    s.settle();
    std::fs::remove_file(s.own("A", "meshes/hair.nif")).unwrap();
    s.m.open_edit();
    assert!(s.m.edit.is_none() && s.m.error.is_some() && s.m.physics.is_none());
    let (Some(Content::Mesh(a)), Some(Content::Mesh(b))) = (&before, s.m.v3.content()) else {
        panic!("no mesh");
    };
    assert!(Arc::ptr_eq(a, b));
}

/// Another page than Meshes draws nothing here.
#[test]
fn a_scan_without_the_mesh_ends_it() {
    let (mut s, _) = Stand::open(|_| {});
    std::fs::remove_file(s.own("A", "meshes/hair.nif")).unwrap();
    s.m.request_scan();
    assert!(s.m.take_request());
    s.m.start();
    let t = Instant::now();
    s.m.poll();
    while s.m.scanning() || s.m.selected_nif.is_some() {
        assert!(t.elapsed() < Duration::from_secs(60), "scan did not end");
        std::thread::sleep(Duration::from_millis(5));
        s.m.poll();
    }
    assert!(s.m.physics.is_none());
}

/// A copy that the scan couldn't read has no 3D frame, whose tick would end it.
#[test]
fn picking_an_unreadable_mesh_ends_it() {
    let (s, _) = Stand::open(|put| put("A", "meshes/bad.nif", Some(b"no mesh")));
    let bad = s.m.nifs.iter().find(|n| n.path.ends_with("bad.nif"));
    let bad = bad.unwrap().copy_id;
    let mut h = window(s.m, 1400.0);
    assert!(h.state().physics.is_some());
    h.state_mut().select_nif(bad);
    h.run_steps(2);
    assert!(h.state().shown_unreadable() && h.state().physics.is_none());
}

/// The texture set that is worn in the view is the one that its card names.
#[test]
fn a_picked_texture_set_stays_named() {
    const DIRT: u32 = 0xABC;
    let slots = esps::sub(b"TX00", &esps::zstr("dirt.dds"));
    let set = esps::rec(b"TXST", DIRT, &[esps::edid("Dirt"), slots]);
    let esm = esps::plugin(esp::FLAG_ESM, &[], &[esps::top(b"TXST", &[set])]);
    let mut s = Stand::new(|put| {
        put("..", "Game/Data/Skyrim.esm", Some(&esm));
        put("..", "profiles/Default/plugins.txt", Some(b""));
    });
    let shape = s.m.shapes[0].block;
    s.m.set_txst(shape, Some(DIRT)).unwrap();
    let before = s.m.txst_pick(shape).map(|(f, slots)| (f, slots.to_vec()));
    assert!(before.is_some());
    s.frame(0.0);
    s.m.open_physics();
    s.settle();
    assert!(matches!(s.m.v3.content(), Some(Content::Parsed { .. })));
    let now = s.m.txst_pick(shape).map(|(f, slots)| (f, slots.to_vec()));
    assert_eq!(now, before);
}

/// Without a renderer the view takes no places, and nothing asks for one frame after another.
#[test]
fn a_failed_renderer_stops_it() {
    let (mut s, _) = Stand::open(|_| {});
    s.play();
    s.m.v3.handle(V3Reply::Failed("gone".into()));
    s.frame(1.0 / 60.0);
    s.restart();
    s.settle();
    let p = s.m.physics.as_ref().unwrap();
    assert!(!p.playing && !p.busy());
    let h = window(s.m, 1400.0);
    for (name, off) in [("Play", true), ("Restart", true), ("Actor", false)] {
        let is = h.get_by_label(name).accesskit_node().is_disabled();
        assert_eq!(is, off, "{name}");
    }
}

struct Answer(PathBuf);

impl PickerBackend for Answer {
    fn pick(&self, _: &PickerSpec) -> Option<PathBuf> {
        Some(self.0.clone())
    }
}

/// A file that isn't there is named, and one that the user chooses takes its place.
#[test]
fn a_missing_file_can_be_chosen() {
    let hkx = format!("{FEMALE}.hkx");
    let (mut s, tips) = Stand::open(|put| {
        put("C", &format!("{FEMALE}.hkx"), None);
        put("A", "meshes/hair.nif", Some(&hair(false, HEAD)));
    });
    assert!(
        tips.is_empty() && s.error().contains("skeleton_female.hkx isn't found"),
        "{}",
        s.error()
    );
    assert!(matches!(s.m.v3.content(), Some(Content::Mesh(_))));
    let mine = s.d.path().join("mine");
    std::fs::create_dir_all(&mine).unwrap();
    std::fs::write(mine.join("rest.hkx"), rest_pose()).unwrap();
    std::fs::write(mine.join("strand.xml"), physics()).unwrap();
    let choose = |s: &mut Stand, role: Role, file: &str| {
        let p = s.m.physics.as_ref().unwrap();
        p.picker.set_backend(Arc::new(Answer(mine.join(file))));
        p.pick(&egui::Context::default(), role, false);
        let t = Instant::now();
        while s.m.physics.as_ref().unwrap().picker.busy() {
            assert!(t.elapsed() < Duration::from_secs(60), "no answer");
            std::thread::sleep(Duration::from_millis(1));
        }
        let tips = s.settle();
        (tips.len(), s.error().to_string())
    };
    assert_eq!(
        choose(&mut s, Role::Pose, "rest.hkx"),
        (0, "This mesh names no physics file. Choose one.".into())
    );
    assert_eq!(
        choose(&mut s, Role::Physics, "strand.xml"),
        (1, String::new())
    );
    // The male skeleton has places of its own; the physics file stays chosen.
    s.m.set_physics_actor(true);
    s.settle();
    assert!(
        s.error()
            .contains("character assets\\skeleton.nif isn't found"),
        "{}",
        s.error()
    );
    // Answers that come after a switch: the other actor's bones don't count, the physics file does.
    let gone = hkx.replace('/', "\\");
    std::fs::write(mine.join("other.xml"), physics()).unwrap();
    for (role, file) in [
        (Role::Skeleton, "rest.hkx"),
        (Role::Pose, "rest.hkx"),
        (Role::Physics, "other.xml"),
    ] {
        s.m.set_physics_actor(true);
        s.settle();
        let p = s.m.physics.as_ref().unwrap();
        p.picker.set_backend(Arc::new(Answer(mine.join(file))));
        p.pick(&egui::Context::default(), role, true);
        s.m.set_physics_actor(false);
        let t = Instant::now();
        while s.m.physics.as_ref().unwrap().picker.busy() {
            assert!(t.elapsed() < Duration::from_secs(60), "no answer");
            std::thread::sleep(Duration::from_millis(1));
        }
        s.settle();
        assert!(s.error().contains(&gone), "{role:?}: {}", s.error());
        let files = &s.m.physics.as_ref().unwrap().files;
        let took = files.iter().flatten().any(|f| f.starts_with(&mine));
        assert!(!took, "{role:?}: {files:?}");
    }
    // What was chosen counts until the physics is closed.
    assert_eq!(choose(&mut s, Role::Pose, "rest.hkx"), (1, String::new()));
    let p = s.m.physics.as_ref().unwrap();
    let xml = p.files[Role::Physics as usize].as_deref().unwrap();
    assert!(xml.ends_with("other.xml"), "{xml:?}");
    s.m.close_physics();
    s.m.open_physics();
    s.settle();
    assert!(s.error().contains(&gone), "{}", s.error());
}

fn window(m: MeshesModel, w: f32) -> Harness<'static, MeshesModel> {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(w, 800.0))
        .build_ui_state(
            |ui, m: &mut MeshesModel| sdc_gui::ui::meshes::show(ui, m),
            m,
        );
    h.run_steps(3);
    h
}

/// Rule 3.1: the controls stay inside the centre column, about 150 px wide at 1100 px.
#[test]
fn the_controls_fit_the_centre_column() {
    for w in [1100.0, 1600.0] {
        let (s, _) = Stand::open(|_| {});
        let mut h = window(s.m, w);
        let column = support::panel(&h.ctx, "meshes-3d-physics").x_range();
        let left = support::panel(&h.ctx, "meshes-tree").max.x;
        assert!(
            column.min >= left - 0.5 && column.max <= w + 0.5,
            "{column:?}"
        );
        for name in ["Physics", "Play", "Restart", "Motion", "Wind", "Actor"] {
            let r = h.get_by_label(name).rect().x_range();
            assert!(
                r.min >= column.min - 0.5 && r.max <= column.max + 0.5,
                "{w} px, {name}: {r:?} outside {column:?}"
            );
        }
        assert_eq!(h.query_all_by_label("Change…").count(), 3);
        h.get_by_label("Play").click();
        h.run_steps(3);
        assert!(h.state().physics.as_ref().unwrap().playing);
        h.get_by_label("Pause").click();
        h.run_steps(3);
        assert!(!h.state().physics.as_ref().unwrap().playing);
        h.get_by_label("Physics").click();
        h.run_steps(3);
        assert!(h.state().physics.is_none() && h.query_by_label("Play").is_none());
        h.state_mut().open_edit();
        h.run_steps(3);
        assert!(h.query_by_label("Physics").is_none());
    }
}

/// Pictures of a real mesh in motion, to look at. `SDC_SMP_DATA`: a folder laid out like Data with a skeleton in it,
/// `SDC_SMP_MESH`: the end of the mesh's path, `SDC_SMP_XML`: its physics file if it names none that is there,
/// `SDC_SMP_OUT`: where the pictures go. `SDC_SMP_MALE`, set to anything: on the male skeleton.
#[test]
#[ignore = "needs the owner's mod files and a D3D11 device"]
fn real_meshes_are_drawn_in_motion() {
    let var = |n: &str| std::env::var_os(n).map(PathBuf::from);
    let (Some(data), Some(mesh), Some(out)) =
        (var("SDC_SMP_DATA"), var("SDC_SMP_MESH"), var("SDC_SMP_OUT"))
    else {
        eprintln!("skipped: SDC_SMP_DATA, SDC_SMP_MESH and SDC_SMP_OUT are not all set");
        return;
    };
    let d = tempfile::tempdir().unwrap();
    let mut m = MeshesModel::new(Some(d.path().join("scan.db")), MeshesSettings::default());
    m.procs = sdc_gui::model::meshes::no_procs;
    m.v3.cache_dir = Some(d.path().join("shaders"));
    m.activate_with(None);
    m.use_folder(data);
    m.request_scan();
    if m.take_request() {
        m.start();
    }
    let t = Instant::now();
    m.poll();
    while m.scanning() || m.mods.is_empty() {
        assert!(t.elapsed() < Duration::from_secs(60), "scan did not end");
        std::thread::sleep(Duration::from_millis(5));
        m.poll();
    }
    let folder = m.mods[0].id;
    m.select_mod(folder);
    let mesh = mesh.to_string_lossy().to_lowercase();
    let row = m
        .nifs
        .iter()
        .find(|n| n.path.to_lowercase().ends_with(&mesh));
    m.select_nif(row.unwrap().copy_id);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, m: &mut MeshesModel| {
                m.poll();
                sdc_gui::ui::meshes::show(ui, m)
            },
            m,
        );
    let wait = |h: &mut Harness<MeshesModel>, seconds: f32| {
        let t = Instant::now();
        while t.elapsed().as_secs_f32() < seconds {
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait(&mut h, 2.0);
    h.state_mut().open_physics();
    if var("SDC_SMP_MALE").is_some() {
        h.state_mut().set_physics_actor(true);
    }
    wait(&mut h, 2.0);
    if let Some(xml) = var("SDC_SMP_XML") {
        let p = h.state().physics.as_ref().unwrap();
        p.picker.set_backend(Arc::new(Answer(xml)));
        let male = h.state().physics_setup.male;
        p.pick(&h.ctx, Role::Physics, male);
        wait(&mut h, 2.0);
    }
    let p = h.state().physics.as_ref().unwrap();
    println!("{:?} {:?} {:#?}", p.error, p.files, p.notes);
    assert!(p.ready() && p.error.is_none());
    std::fs::create_dir_all(&out).unwrap();
    h.get_by_label("Play").click();
    // The actor stands for a second.
    let frames = |h: &mut Harness<MeshesModel>, n: usize| {
        for _ in 0..n {
            h.step();
            std::thread::sleep(Duration::from_millis(15));
        }
    };
    frames(&mut h, 60);
    for n in 0..8 {
        frames(&mut h, 6);
        h.render()
            .unwrap()
            .save(out.join(format!("{n}.png")))
            .unwrap();
    }
    assert!(h.state().physics.as_ref().unwrap().playing);
}

/// bug-261: the same for a texture set worn by the mesh in motion.
#[test]
fn a_failed_scan_takes_the_picked_texture_set_off_the_moving_mesh() {
    const DIRT: u32 = 0xABC;
    let slots = esps::sub(b"TX00", &esps::zstr("dirt.dds"));
    let set = esps::rec(b"TXST", DIRT, &[esps::edid("Dirt"), slots]);
    let esm = esps::plugin(esp::FLAG_ESM, &[], &[esps::top(b"TXST", &[set])]);
    let mut s = Stand::new(|put| {
        put("..", "Game/Data/Skyrim.esm", Some(&esm));
        put("..", "profiles/Default/plugins.txt", Some(b""));
    });
    let shape = s.m.shapes[0].block;
    s.m.set_txst(shape, Some(DIRT)).unwrap();
    s.frame(0.0);
    s.m.open_physics();
    s.settle();
    assert!(s.m.txst_pick(shape).is_some(), "premise");
    let e = std::io::Error::other("disk");
    s.m.finish_scan_for_test(Err(modscan::ScanError::Io(e)));
    s.frame(0.0);
    assert!(s.m.txst_pick(shape).is_none());
    let Some(Content::Mesh(spec)) = s.m.v3.content() else {
        panic!("not the mesh at rest");
    };
    assert!(spec.txst.is_empty());
}

/// bug-261: a failed shape read takes the texture set off the mesh in motion too.
#[test]
fn a_failed_shape_read_takes_the_texture_set_off_the_moving_mesh() {
    const DIRT: u32 = 0xABC;
    let slots = esps::sub(b"TX00", &esps::zstr("dirt.dds"));
    let set = esps::rec(b"TXST", DIRT, &[esps::edid("Dirt"), slots]);
    let esm = esps::plugin(esp::FLAG_ESM, &[], &[esps::top(b"TXST", &[set])]);
    let mut s = Stand::new(|put| {
        put("..", "Game/Data/Skyrim.esm", Some(&esm));
        put("..", "profiles/Default/plugins.txt", Some(b""));
    });
    let shape = s.m.shapes[0].block;
    s.m.set_txst(shape, Some(DIRT)).unwrap();
    s.frame(0.0);
    s.m.open_physics();
    s.settle();
    rusqlite::Connection::open(s.d.path().join("scan.db"))
        .unwrap()
        .execute_batch("DROP TABLE shape")
        .unwrap();
    s.m.set_view_source(true);
    s.frame(0.0);
    assert!(s.m.error.is_some() && s.m.shapes.is_empty(), "premise");
    let Some(Content::Mesh(spec)) = s.m.v3.content() else {
        panic!("not the mesh at rest");
    };
    assert!(spec.txst.is_empty());
}

/// bug-261: with no texture set picked, a failed scan leaves the mesh in motion.
#[test]
fn a_failed_scan_leaves_an_unpicked_mesh_in_motion() {
    let (mut s, _) = Stand::open(|_| {});
    let e = std::io::Error::other("disk");
    s.m.finish_scan_for_test(Err(modscan::ScanError::Io(e)));
    s.frame(0.0);
    assert!(s.m.physics.as_ref().is_some_and(|p| p.ready()));
    assert!(matches!(s.m.v3.content(), Some(Content::Parsed { .. })));
}

/// A file that asks too much is refused in one line that names it, and the mesh stays as it was (Note QJ).
#[test]
fn a_refused_file_is_named_and_the_mesh_stays() {
    let deep = "<a>".repeat(50_000) + &"</a>".repeat(50_000);
    let deep = format!("<system>{deep}</system>");
    let (s, tips) = Stand::open(|put| put("B", XML, Some(deep.as_bytes())));
    let why = s.error();
    assert!(
        why.contains("strand.xml: ") && why.contains("deep"),
        "{why}"
    );
    assert!(!why.contains('\n') && tips.is_empty(), "{why}");
    assert!(matches!(s.m.v3.content(), Some(Content::Mesh(_))));
}

/// A skeleton far larger than any is not read.
#[test]
fn a_skeleton_that_is_too_large_is_not_read() {
    let mut s = Stand::new(|_| {});
    let skeleton = s.own("B", &format!("{FEMALE}.nif"));
    let open = std::fs::OpenOptions::new().write(true).open(skeleton);
    open.unwrap().set_len(65 << 20).unwrap();
    s.frame(0.0);
    s.m.open_physics();
    s.settle();
    let why = s.error();
    assert!(
        why.contains("skeleton_female.nif: it is larger than 64 MB"),
        "{why}"
    );
}

/// The view is seen from the bone that the joints hang on, which needs a size: the node above it has none here.
#[test]
fn a_node_without_a_size_to_see_from_is_told_and_the_mesh_stays() {
    let mut n = Nif::new(100);
    let [root, npc, above, head] = ["skeleton.nif", "NPC", "Above", HEAD].map(|s| n.string(s));
    n.block("NiNode", placed(root, [0.0; 3], &[1]));
    n.block("NiNode", placed(npc, [0.0; 3], &[2]));
    n.block("NiNode", in_size(0.0, above, [0.0; 3], &[3]));
    n.block("NiNode", placed(head, [0.0, 0.0, 50.0], &[]));
    let flat = n.bytes();
    let (s, tips) = Stand::open(|put| put("B", &format!("{FEMALE}.nif"), Some(&flat)));
    let why = s.error();
    assert!(
        why.contains("has no size") && why.contains("skeleton"),
        "{why}"
    );
    assert!(tips.is_empty());
    assert!(matches!(s.m.v3.content(), Some(Content::Mesh(_))));
}

/// The same when it is the mesh that has the bone without a size.
#[test]
fn a_bone_of_the_mesh_without_a_size_is_told_and_the_mesh_stays() {
    let mut flat = hair(true, HEAD);
    let size = 1.5_f32.to_le_bytes();
    let at: Vec<usize> = (0..flat.len() - 3)
        .filter(|i| flat[*i..i + 4] == size)
        .collect();
    assert_eq!(at.len(), 1, "the head's size");
    flat[at[0]..at[0] + 4].fill(0);
    let (s, tips) = Stand::open(|put| put("A", "meshes/hair.nif", Some(&flat)));
    let why = s.error();
    assert!(
        why.contains("hair.nif: the node") && why.contains("has no size"),
        "{why}"
    );
    assert!(tips.is_empty());
    assert!(matches!(s.m.v3.content(), Some(Content::Mesh(_))));
}

/// A name from the file can hold a line's end.
#[test]
fn an_error_stays_on_one_line() {
    let xml = "<system><pattern name='bad&#10;name'/></system>";
    let (s, _) = Stand::open(|put| put("B", XML, Some(xml.as_bytes())));
    let why = s.error();
    assert!(
        why.contains("bad name") && !why.contains(['\r', '\n']),
        "{why:?}"
    );
}
