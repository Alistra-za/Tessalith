//! Parts of `check` and `diff` that the command's tests don't reach (Note OY).
mod builder;

use builder::{scenes, Nif};
use nif::diff::{diff, ArrayChange, Change};
use nif::edit::validate::Level;
use nif::header::Header;
use nif::write::NifDoc;

/// Only what a conversion really changed: the rounding of UVs and normals and the order of triangles are no difference.
#[test]
fn an_le_mesh_and_its_se_one_differ_in_no_numbers() {
    let le = include_bytes!("fixtures/optimize_input_LE.nif");
    let se = nif::convert::to_se(le, &Default::default()).unwrap().bytes;
    let d = diff(le, &se).unwrap();
    assert!(
        d.blocks
            .iter()
            .any(|b| matches!(b.change, Change::Kind { .. })),
        "{d:?}"
    );
    let numbers = |c: &Change| matches!(c, Change::Geometry { .. });
    assert!(!d.blocks.iter().any(|b| numbers(&b.change)), "{d:?}");
}

/// Real skins: their weights add up and their partitions stay inside, so neither rule may fire.
#[test]
fn real_skins_have_nothing_astray() {
    for b in [
        &include_bytes!("fixtures/TestNifFile_Skinned_SE.nif")[..],
        &include_bytes!("fixtures/TestNifFile_Skinned_Dynamic_SE.nif")[..],
        &include_bytes!("fixtures/optimize_input_LE.nif")[..],
    ] {
        let found = nif::check::check(b);
        let skin = |t: &str| t.contains("weights") || t.contains("partitions");
        assert!(!found.iter().any(|f| skin(&f.warning.text)), "{found:?}");
    }
}

/// Every block that differs, with what kind of change it is.
fn changed(a: &[u8], b: &[u8]) -> Vec<(u32, Change)> {
    let d = diff(a, b).unwrap();
    d.blocks.into_iter().map(|c| (c.block, c.change)).collect()
}

#[test]
fn a_node_moved_under_a_new_node_of_its_type_is_itself() {
    let of = |hinge: bool| {
        let mut n = Nif::new(100);
        let (root, held, over) = (n.string("Root"), n.string("Furniture"), n.string("Hinge"));
        let child = if hinge { 2 } else { 1 };
        n.block("NiNode", scenes::node(root, &[], &[child]));
        n.block("NiNode", scenes::node(held, &[], &[]));
        if hinge {
            n.block("NiNode", scenes::node(over, &[], &[1]));
        }
        n.bytes()
    };
    let got = changed(&of(false), &of(true));
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(matches!(got[0], (0, Change::Fields(_))), "{got:?}");
    assert_eq!(got[1], (2, Change::Added));
}

#[test]
fn of_two_shapes_with_one_name_the_one_with_the_same_number_is_it() {
    let of = |first: &str| {
        let mut n = Nif::new(100);
        let (root, a, new) = (n.string("Root"), n.string("A"), n.string(first));
        n.block("NiNode", scenes::node(root, &[], &[1, 2]));
        n.block("BSTriShape", scenes::bstri_named(new, -1, -1));
        n.block("BSTriShape", scenes::bstri_named(a, 3, -1));
        n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
        n.string("B");
        n.bytes()
    };
    let got = changed(&of("A"), &of("B"));
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(matches!(got[0], (1, Change::Fields(_))), "{got:?}");
}

/// Both sum to 1, so only the bones tell them apart.
#[test]
fn weights_moved_to_another_bone_are_told() {
    let b = include_bytes!("fixtures/TestNifFile_Skinned_SE.nif");
    let h = Header::parse(b).unwrap();
    let part = (0..h.sizes.len()).find(|&i| h.kind(i) == b"NiSkinPartition");
    let part = part.unwrap() as u32;
    let mut doc = NifDoc::open(b).unwrap();
    for v in 0..20 {
        for (field, value) in [
            ("Bone Weights[0]", "0.5"),
            ("Bone Weights[1]", "0.5"),
            ("Bone Weights[2]", "0"),
            ("Bone Weights[3]", "0"),
            ("Bone Indices[0]", "0"),
            ("Bone Indices[1]", "1"),
        ] {
            let path = format!("Vertex Data[{v}].{field}");
            nif::schema::set(&mut doc, part, &path, value).unwrap();
        }
    }
    let got = changed(b, &doc.bytes());
    let weights = |c: &Change| match c {
        Change::Geometry { arrays, .. } => {
            arrays.iter().find(|a| a.name == "bone weights").cloned()
        }
        _ => None,
    };
    let found: Option<ArrayChange> = got.iter().find_map(|(_, c)| weights(c));
    let found = found.unwrap_or_else(|| panic!("{got:?}"));
    assert!(found.largest.is_some_and(|l| l >= 0.4), "{found:?}");
}

fn texts(b: &[u8]) -> Vec<String> {
    let found = nif::check::check(b);
    found.into_iter().map(|f| f.warning.text).collect()
}

#[test]
fn a_child_listed_many_times_is_one_finding_with_a_count() {
    let mut n = Nif::new(100);
    let (root, child) = (n.string("Root"), n.string("Child"));
    n.block("NiNode", scenes::node(root, &[], &[1; 5000]));
    n.block("NiNode", scenes::node(child, &[], &[]));
    let got = texts(&n.bytes());
    assert_eq!(got.len(), 1, "{}", got.len());
    assert!(
        got[0].starts_with("4999 ") && got[0].contains("child twice"),
        "{got:?}"
    );
}

/// A read that fails costs what it may have read, so many shapes can't each read one large block for nothing.
#[test]
fn shapes_whose_geometry_cant_be_read_use_up_the_budget() {
    let mut n = Nif::new(83);
    let root = n.string("Root");
    let children: Vec<i32> = (1..=100).collect();
    n.block("NiNode", scenes::node(root, &[], &children));
    for _ in 0..100 {
        let (kind, mut body) = scenes::shape(83, -1, -1, -1);
        // The data is a block the file doesn't have.
        // Name, extra data, controller, flags, place, rotation, scale, collision: then the data.
        let data = 72;
        body[data..data + 4].copy_from_slice(&5000i32.to_le_bytes());
        n.block(kind, body);
    }
    n.block("NiStringExtraData", vec![0; 8 << 20]);
    let got = texts(&n.bytes());
    let failed = got.iter().filter(|t| t.contains("can't be read")).count();
    assert!(failed > 0 && failed < 100, "{failed}");
    assert!(
        got.iter().any(|t| t.contains("too much geometry")),
        "{got:?}"
    );
}

/// Such a shape counts triangles and has no data for them: not empty by its own account, as one hair of the game's.
#[test]
fn a_shape_that_counts_triangles_it_has_no_data_for_is_an_error() {
    let mut n = Nif::new(100);
    let root = n.string("Root");
    n.block("NiNode", scenes::node(root, &[], &[1]));
    let mut shape = scenes::bstri_named(-1, 2, -1);
    // Num Triangles and Num Vertices, before the two data sizes.
    let at = shape.len() - 12;
    shape[at..at + 4].copy_from_slice(&[1, 0, 3, 0]);
    n.block("BSTriShape", shape);
    n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    let found = nif::check::check(&n.bytes());
    let drawn = found.iter().find(|f| f.warning.text.starts_with("Nothing"));
    assert!(
        drawn.is_some_and(|f| f.warning.level == Level::Error),
        "{found:?}"
    );
}
