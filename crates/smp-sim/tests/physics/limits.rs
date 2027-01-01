//! Files that would end the program, hang it or fill its memory are refused with a message (Note QJ). What would end
//! this process or never end runs in one of its own.
use crate::builder::scenes::{avobj, net};
use crate::builder::{Nif, W};
use nif::nodes::{add_node, file, NewNode};
use nif::write::NifDoc;
use smp_sim::build::{build, build_with, System};
use smp_sim::pattern::Shared;
use smp_sim::system::Solver;
use smp_sim::tree::{Part, Tree};
use std::fmt::Write;
use std::time::{Duration, Instant};

const SKINNED: &[u8] = include_bytes!("../../../nif/tests/fixtures/TestNifFile_Skinned_SE.nif");
const BONES: &str =
    "<bone name='BoneA'/><bone name='BoneB'><mass>1</mass><inertia x='1' y='1' z='1'/></bone>";

/// Runs `case` in a process of its own, which this test alone is started in.
fn alone(name: &str, seconds: u64, case: fn()) {
    if std::env::var_os("SMP_SIM_CHILD").is_some() {
        return case();
    }
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([&format!("limits::{name}"), "--exact", "--nocapture"])
        .env("SMP_SIM_CHILD", "1")
        .spawn()
        .unwrap();
    let began = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if began.elapsed() > Duration::from_secs(seconds) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("still running after {seconds} s");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "{status}");
}

fn worn(mesh: &[u8]) -> (Tree, Part) {
    let mut nif = file("NiNode", b"root").unwrap();
    let npc = NewNode {
        kind: "NiNode",
        name: b"NPC",
        under: b"",
        at: [0.0; 3],
        holds: &[],
    };
    nif = add_node(&nif, &npc).unwrap().bytes;
    let mut tree = Tree::read(&nif, None).unwrap();
    let part = tree.merge(mesh).unwrap();
    (tree, part)
}

fn made(xml: &str) -> Result<System, String> {
    let (tree, part) = worn(SKINNED);
    build(&tree, &part, xml.as_bytes(), 1.0)
}

fn refused<T>(made: Result<T, String>, word: &str) {
    let why = made.err().expect("it is refused");
    assert!(why.contains(word), "{why}");
}

fn nested(open: &str, close: &str, deep: usize) -> String {
    open.repeat(deep) + &close.repeat(deep)
}

#[test]
fn xml_nested_thousands_deep() {
    alone("xml_nested_thousands_deep", 20, || {
        let xml = format!("<system>{}</system>", nested("<a>", "</a>", 50_000));
        refused(made(&xml), "deep");
    });
}

/// The walk over a collision shape calls itself.
#[test]
fn compound_shapes_nested_thousands_deep() {
    alone("compound_shapes_nested_thousands_deep", 20, || {
        let open = "<shape type='compound'><child>";
        let shape = nested(open, "</child></shape>", 20_000);
        let xml = format!("<system><bone name='BoneA'>{shape}</bone></system>");
        refused(made(&xml), "deep");
    });
}

#[test]
fn a_shared_pattern_file_nested_thousands_deep() {
    alone("a_shared_pattern_file_nested_thousands_deep", 20, || {
        let (tree, part) = worn(SKINNED);
        let text = format!(
            "<pattern-default name='p'><body>{}</body></pattern-default>",
            nested("<a>", "</a>", 50_000)
        );
        let shared = [Shared {
            name: "p.xml".into(),
            text,
        }];
        let xml = b"<system><pattern name='p'/></system>";
        refused(build_with(&tree, &part, xml, &shared, 1.0), "deep");
    });
}

/// As deep as is taken, through as many patterns as the plugin takes, on a thread of the usual size.
#[test]
fn the_deepest_that_is_taken_fits_the_stack() {
    let mut defs = String::new();
    for i in 0..8 {
        let next = if i < 7 {
            format!("<pattern name='p{}'/>", i + 1)
        } else {
            String::new()
        };
        let body = "<a>".repeat(57) + &next + &"</a>".repeat(57);
        write!(
            defs,
            "<pattern-default name='p{i}'><body>{body}</body></pattern-default>"
        )
        .unwrap();
    }
    let xml = format!("<system>{defs}<pattern name='p0'/></system>");
    // Written out it is far deeper than one file may be.
    refused(made(&xml), "deep");
    let xml = format!("<system>{}</system>", nested("<a>", "</a>", 63));
    assert!(made(&xml).is_ok());
}

#[test]
fn a_ring_of_nodes() {
    alone("a_ring_of_nodes", 5, || {
        let mut nif = Nif::new(100);
        let npc = nif.string("NPC");
        for i in 0..300_i32 {
            let name = if i == 0 { npc } else { -1 };
            let body: W = avobj(net(name)).u32(1).i32((i + 1) % 300).u32(0);
            nif.block("NiNode", body.0);
        }
        refused(Tree::read(&nif.bytes(), None), "ring");
    });
}

#[test]
fn repeats_by_the_thousand_in_each_other() {
    alone("repeats_by_the_thousand_in_each_other", 20, || {
        let repeats = "<repeat var='a' count='10000'><repeat var='b' count='10000'><repeat var='c' count='10000'/></repeat></repeat>";
        let xml = format!(
            "<system><pattern-default name='p'><body/></pattern-default>{repeats}</system>"
        );
        refused(made(&xml), "patterns");
    });
}

/// Each pattern hands the next one its value ten times.
#[test]
fn a_value_that_grows_through_patterns() {
    alone("a_value_that_grows_through_patterns", 20, || {
        let mut defs = String::new();
        for i in 0..8 {
            let v = "${v}".repeat(10);
            let body = if i < 7 {
                format!("<pattern name='p{}' v='{v}'/>", i + 1)
            } else {
                "<a v='${v}'/>".into()
            };
            write!(defs, "<pattern-default name='p{i}'><param name='v'/><body>{body}</body></pattern-default>").unwrap();
        }
        let xml = format!("<system>{defs}<pattern name='p0' v='0123456789'/></system>");
        refused(made(&xml), "patterns");
    });
}

/// The patterns' reader looked for the `;` of each `&` to the end of the text.
#[test]
fn a_text_of_ampersands() {
    alone("a_text_of_ampersands", 20, || {
        let xml = format!(
            "<system><!--<pattern--><a>{}</a></system>",
            "&".repeat(3_000_000)
        );
        assert!(made(&xml).is_err());
    });
}

#[test]
fn a_file_that_is_too_large() {
    let xml = format!("<system>{}</system>", " ".repeat(5 << 20));
    refused(made(&xml), "4 MB");
    let xml = format!("<system>{}</system>", "<a/>".repeat(200_001));
    refused(made(&xml), "tags");
    let many: String = (0..65).map(|i| format!(" a{i}=''")).collect();
    refused(made(&format!("<system><a{many}/></system>")), "attributes");
}

/// The skinned fixture with `bones` bones in each skin, all on one node.
fn boned(bones: u32) -> Vec<u8> {
    let mut doc = NifDoc::open(SKINNED).unwrap();
    for b in 0..doc.len() {
        let old = doc.block(b).to_vec();
        let count = |at: usize| u32::from_le_bytes(old[at..at + 4].try_into().unwrap()) as usize;
        let mut new;
        match doc.kind(b) {
            b"NiSkinInstance" | b"BSDismemberSkinInstance" => {
                new = old[..12].to_vec();
                new.extend(bones.to_le_bytes());
                for i in 0..bones {
                    let at = 16 + 4 * (i as usize % count(12));
                    new.extend(&old[at..at + 4]);
                }
                new.extend(&old[16 + 4 * count(12)..]);
            }
            b"NiSkinData" => {
                new = old[..52].to_vec();
                new.extend(bones.to_le_bytes());
                new.push(0);
                // The first bone's turn, place, size and ball, and no weights.
                for _ in 0..bones {
                    new.extend(&old[57..125]);
                    new.extend(0u16.to_le_bytes());
                }
            }
            _ => continue,
        }
        doc.set_block(b, new);
    }
    doc.bytes()
}

const TOUCHING: &str =
    "<per-triangle-shape name='cylinder_1'><margin>3</margin></per-triangle-shape>
    <per-vertex-shape name='cylinder_2'><margin>3</margin></per-vertex-shape>";

#[test]
fn touching_shapes_with_tens_of_thousands_of_bones() {
    alone(
        "touching_shapes_with_tens_of_thousands_of_bones",
        60,
        || {
            let mut nif = file("NiNode", b"root").unwrap();
            let npc = NewNode {
                kind: "NiNode",
                name: b"NPC",
                under: b"",
                at: [0.0; 3],
                holds: &[],
            };
            nif = add_node(&nif, &npc).unwrap().bytes;
            let mut tree = Tree::read(&nif, None).unwrap();
            let system = tree.merge(&boned(50_000)).and_then(|part| {
                let xml = format!("<system>{BONES}{TOUCHING}</system>");
                let system = build(&tree, &part, xml.as_bytes(), 1.0)?;
                system.world(&Solver::default()).step(1.0 / 60.0);
                Ok(system)
            });
            refused(system, "bones");
        },
    );
}

#[test]
fn more_than_a_physics_file_may_make() {
    let shape = "<per-vertex-shape name='cylinder_2'/>";
    let xml = format!("<system>{BONES}{}</system>", shape.repeat(257));
    refused(made(&xml), "collision shapes");
    let joint = "<generic-constraint bodyA='BoneB' bodyB='BoneA'/>";
    let xml = format!("<system>{BONES}{}</system>", joint.repeat(10_001));
    refused(made(&xml), "joints");
}

/// A sphere around what a bone moves, that is no number, would go into the search for contacts.
#[test]
fn a_bone_with_a_ball_that_is_no_number() {
    let mut doc = NifDoc::open(SKINNED).unwrap();
    for b in 0..doc.len() {
        if doc.kind(b) == b"NiSkinData" {
            // The first bone's ball stands after its turn, place and size.
            doc.patch(b, 57 + 52 + 12, &f32::NAN.to_le_bytes()).unwrap();
        }
    }
    let (tree, part) = worn(&doc.bytes());
    let xml = format!("<system>{BONES}{TOUCHING}</system>");
    let system = build(&tree, &part, xml.as_bytes(), 1.0).unwrap();
    assert!(system.meshes.is_empty(), "{:?}", system.notes);
}

#[test]
fn values_that_come_out_as_no_number() {
    let xml = "<system><bone name='BoneA'/><bone name='BoneB'><mass>1e-40</mass></bone></system>";
    refused(made(xml), "BoneB");
    // Each is a number, their sum isn't.
    let bones = "<bone name='BoneA'/><bone name='BoneB'><mass>1</mass>
        <centerOfMassTransform><origin x='3e38' y='0' z='0'/></centerOfMassTransform></bone>";
    let joint = "<generic-constraint bodyA='BoneB' bodyB='BoneA'><frameInA><origin x='-3e38' y='0' z='0'/></frameInA>
        </generic-constraint>";
    refused(made(&format!("<system>{bones}{joint}</system>")), "joint");
}
