//! Files that would end the program, hang it or fill its memory are refused with a message (Note QJ). What would end
//! this process or never end runs in one of its own.
use crate::builder::scenes::{avobj, net};
use crate::builder::{Nif, W};
use nif::nodes::{add_node, file, NewNode};
use nif::write::NifDoc;
use smp_sim::build::{build, build_with, System};
use smp_sim::drive::{drive, Motion};
use smp_sim::limits;
use smp_sim::pattern::{shared, Shared};
use smp_sim::system::Solver;
use smp_sim::tree::{Part, Tree};
use std::fmt::Write;
use std::io::Read;
use std::time::{Duration, Instant};

const SKINNED: &[u8] = include_bytes!("../../../nif/tests/fixtures/TestNifFile_Skinned_SE.nif");
const BONES: &str =
    "<bone name='BoneA'/><bone name='BoneB'><mass>1</mass><inertia x='1' y='1' z='1'/></bone>";

/// Runs `case` in a process of its own, which this test alone is started in.
fn alone(name: &str, seconds: u64, case: fn()) {
    if std::env::var_os("SMP_SIM_CHILD").is_some() {
        case();
        println!("ran {name}");
        return;
    }
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([&format!("limits::{name}"), "--exact", "--nocapture"])
        .env("SMP_SIM_CHILD", "1")
        .stdout(std::process::Stdio::piped())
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
    let mut said = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut said)
        .unwrap();
    assert!(said.contains(&format!("ran {name}")), "{said}");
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

/// As deep as is taken: a use at the bottom of the file, and eight patterns that are each as deep as a file may be.
/// The thread has the size of the one that reads physics files.
#[test]
fn the_deepest_that_is_taken_fits_the_stack() {
    alone("the_deepest_that_is_taken_fits_the_stack", 60, || {
        let worker = std::thread::Builder::new().stack_size(2 << 20);
        let run = || {
            let mut defs = String::new();
            for i in 0..8 {
                let next = match i {
                    7 => "<a/>".into(),
                    _ => format!("<pattern name='p{}'/>", i + 1),
                };
                let body = "<a>".repeat(61) + &next + &"</a>".repeat(61);
                write!(
                    defs,
                    "<pattern-default name='p{i}'><body>{body}</body></pattern-default>"
                )
                .unwrap();
            }
            let caller = "<a>".repeat(62) + "<pattern name='p0'/>" + &"</a>".repeat(62);
            // Written out it is far deeper than one file may be.
            let (tree, part) = worn(SKINNED);
            let shared = [Shared {
                name: "p.xml".into(),
                text: defs,
            }];
            let xml = format!("<system>{caller}</system>");
            let end = build_with(&tree, &part, xml.as_bytes(), &shared, 1.0);
            refused(end, "with its patterns written out: its XML is nested");
        };
        worker.spawn(run).unwrap().join().unwrap();
    });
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
        let bone =
            "<pattern-default name='p'><body><bone name='x&amp;y'/></body></pattern-default>";
        let s = made(&format!("<system>{bone}<pattern name='p'/></system>")).unwrap();
        assert!(s.notes[0].contains("no node x&y:"), "{:?}", s.notes);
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

/// Each limit of the look over the XML, from both sides.
#[test]
fn the_look_over_the_xml_stops_where_it_says() {
    let xml = |text: String| limits::xml(&text, limits::XML_BYTES);
    for leaf in ["<a/>", "<a></a>"] {
        let at = |deep: usize| "<a>".repeat(deep - 1) + leaf + &"</a>".repeat(deep - 1);
        assert_eq!(xml(at(64)), Ok(()), "{leaf}");
        refused(xml(at(65)), "deep");
    }
    let tags = |n: usize| format!("<a>{}</a>", "<b/>".repeat(n - 2));
    assert_eq!(xml(tags(200_000)), Ok(()));
    refused(xml(tags(200_001)), "tags");
    let named = |n: usize| {
        let all: String = (0..n).map(|i| format!("<a xmlns:n{i}='u'/>")).collect();
        format!("<system>{all}</system>")
    };
    assert_eq!(xml(named(64)), Ok(()));
    refused(xml(named(65)), "namespaces");
    // What only looks like either is neither.
    let words = "xmlns".repeat(65) + &"<".repeat(200_001);
    assert_eq!(
        xml(format!(
            "<system a='{words}'><!--{words}--><![CDATA[{words}]]><?p {words}?></system>"
        )),
        Ok(())
    );
    let many = |n: usize| (0..n).map(|i| format!(" a{i}=''")).collect::<String>();
    assert_eq!(xml(format!("<a{}/>", many(64))), Ok(()));
    refused(xml(format!("<a{}/>", many(65))), "attributes");
    // Writing patterns out adds one of its own.
    let full = format!(
        "<system><pattern-default name='p'><body><a{}/></body></pattern-default><pattern name='p'/></system>",
        many(64)
    );
    assert!(made(&full).is_ok());
}

#[test]
fn a_value_that_is_too_long_as_it_stands() {
    let long = "x".repeat(70_000);
    let def = format!(
        "<pattern-default name='p'><param name='v' default='{long}'/><body/></pattern-default>"
    );
    refused(
        made(&format!("<system>{def}<pattern name='p'/></system>")),
        "64 KB",
    );
    let def = format!("<pattern-default name='p'><param name='v'/><body><a b='${{v}}{long}'/></body></pattern-default>");
    refused(
        made(&format!("<system>{def}<pattern name='p' v='1'/></system>")),
        "64 KB",
    );
}

#[test]
fn products_and_sums_that_are_no_number() {
    let heavy = "<bone name='BoneA'/><bone name='BoneB'><mass>1e36</mass></bone>";
    refused(made(&format!("<system>{heavy}</system>")), "BoneB");
    let flat = "<bone name='BoneA'><centerOfMassTransform><basis x='1e30' y='0' z='0' w='0'/></centerOfMassTransform></bone>";
    refused(made(&format!("<system>{flat}</system>")), "BoneA");
    let wide = "<bone name='BoneA'><margin-multiplier>2e38</margin-multiplier></bone>";
    let shape = "<per-vertex-shape name='cylinder_1'><margin>2</margin></per-vertex-shape>";
    refused(
        made(&format!("<system>{wide}{shape}</system>")),
        "cylinder_1",
    );

    // The node is far out, and the centre of mass as far again.
    let mut nif = file("NiNode", b"root").unwrap();
    for (name, under, x) in [("NPC", "", 0.0), ("BoneB", "NPC", 2e38)] {
        let node = NewNode {
            kind: "NiNode",
            name: name.as_bytes(),
            under: under.as_bytes(),
            at: [x, 0.0, 0.0],
            holds: &[],
        };
        nif = add_node(&nif, &node).unwrap().bytes;
    }
    let mut tree = Tree::read(&nif, None).unwrap();
    let part = tree.merge(SKINNED).unwrap();
    let far = "<system><bone name='BoneB'><centerOfMassTransform><origin x='2e38' y='0' z='0'/></centerOfMassTransform></bone></system>";
    refused(build(&tree, &part, far.as_bytes(), 1.0), "BoneB");
}

/// The middle of all bodies is a sum of their places.
#[test]
fn bodies_far_out_have_a_middle() {
    let far = "<centerOfMassTransform><origin x='2e38' y='0' z='0'/></centerOfMassTransform>";
    let xml = format!(
        "<system><bone name='BoneA'>{far}</bone><bone name='BoneB'>{far}<mass>1</mass></bone></system>"
    );
    let (tree, part) = worn(SKINNED);
    let system = build(&tree, &part, xml.as_bytes(), 1.0).unwrap();
    let shots = drive(
        &tree,
        &system,
        1.0,
        &Solver::default(),
        Motion::Stand,
        0.1,
        60.0,
    );
    assert!(shots.is_ok(), "{:?}", shots.err());
}

/// Pieces that are worn together count together.
#[test]
fn pieces_that_are_too_much_together() {
    let shape = "<per-vertex-shape name='cylinder_2'/>";
    let xml = format!("<system>{BONES}{}</system>", shape.repeat(129));
    let piece = || made(&xml).unwrap();
    refused(
        System::worn(vec![("a".into(), piece()), ("b".into(), piece())]),
        "collision shapes",
    );
}

#[test]
fn a_file_is_read_up_to_its_limit() {
    let at = std::env::temp_dir().join(format!("smp-sim-read-{}", std::process::id()));
    std::fs::write(&at, vec![b'x'; 1 << 20]).unwrap();
    assert_eq!(limits::read(&at, 1 << 20).map(|b| b.len()), Ok(1 << 20));
    refused(limits::read(&at, (1 << 20) - 1), "larger");
    std::fs::remove_file(&at).unwrap();
}

/// A shared file counts only with a pattern in it, however large it is; those count together.
#[test]
fn shared_files_that_are_too_large() {
    let at = std::env::temp_dir().join(format!("smp-sim-shared-{}", std::process::id()));
    let put = |name: &str, bytes: usize, defines: bool| {
        let mut text = " ".repeat(bytes);
        if defines {
            // Past what is read first.
            text.push_str("<pattern-default name='p'><body/></pattern-default>");
        }
        std::fs::write(at.join(name), text).unwrap();
    };
    let read = || shared(std::slice::from_ref(&at)).map(|s| s.len());
    std::fs::create_dir_all(&at).unwrap();
    put("huge.xml", 5 << 20, false);
    put("small.xml", 10, true);
    assert_eq!(read(), Ok(1));
    put("huge.xml", 5 << 20, true);
    refused(read(), "huge.xml: it is larger");
    put("huge.xml", 3 << 20, true);
    put("small.xml", 3 << 20, true);
    refused(read(), "together larger");
    std::fs::remove_dir_all(&at).unwrap();
}
