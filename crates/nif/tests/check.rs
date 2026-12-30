//! Parts of `check` and `diff` that the command's tests don't reach (Note OY).
mod builder;

use builder::{scenes, Nif, W};
use nif::diff::{diff, ArrayChange, Change};
use nif::edit::validate::Level;
use nif::header::Header;
use nif::shape_head::ShapeKind;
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

fn weight_arrays(a: &[u8], b: &[u8]) -> Vec<ArrayChange> {
    let found = changed(a, b).into_iter().filter_map(|(_, c)| match c {
        Change::Geometry { arrays, .. } => Some(arrays),
        _ => None,
    });
    found
        .flatten()
        .filter(|a| a.name == "bone weights")
        .collect()
}

/// The skin lists its bones in another order and the vertices follow: each weight is still on the same bone.
#[test]
fn bones_listed_in_another_order_are_no_difference_in_weights() {
    let b = include_bytes!("fixtures/TestNifFile_Skinned_SE.nif");
    let h = Header::parse(b).unwrap();
    let of = |kind: &[u8]| (0..h.sizes.len()).find(|&i| h.kind(i) == kind);
    let shape = of(b"BSTriShape").unwrap() as u32;
    let kind = ShapeKind::from_name(b"BSTriShape").unwrap();
    let s = nif::stored::stored(&h, b, shape, kind).unwrap().unwrap();
    let part = of(b"NiSkinPartition").unwrap() as u32;
    let skin = s.skin.unwrap();
    let mut doc = NifDoc::open(b).unwrap();
    // `set` changes no ref: swap the first two bones' refs in the block.
    let links = nif::schema::links(&h, b, skin as usize).unwrap().refs;
    let at: Vec<usize> = links
        .iter()
        .filter(|l| l.field == "Bones")
        .map(|l| l.at)
        .collect();
    for (to, from) in [(at[0], s.bones[1]), (at[1], s.bones[0])] {
        doc.patch(skin, to, &from.to_le_bytes()).unwrap();
    }
    let mut moved = 0;
    for (v, weights) in s.weights.iter().enumerate() {
        for (k, &(bone, _)) in weights.iter().enumerate() {
            let Some(other) = [1, 0].get(usize::from(bone)) else {
                continue;
            };
            let path = format!("Vertex Data[{v}].Bone Indices[{k}]");
            nif::schema::set(&mut doc, part, &path, &other.to_string()).unwrap();
            moved += 1;
        }
    }
    assert!(moved > 0);
    let got = weight_arrays(b, &doc.bytes());
    assert!(got.is_empty(), "{got:?}");
}

/// Two LE shapes of one name have the same bytes of their own: their numbers are in other blocks.
#[test]
fn of_two_skinned_shapes_with_one_name_the_first_removed_leaves_the_second_itself() {
    let le = include_bytes!("fixtures/optimize_input_LE.nif");
    let mut doc = NifDoc::open(le).unwrap();
    nif::schema::set(&mut doc, 10, "Name", "cylinder_1").unwrap();
    nif::schema::set(&mut doc, 11, "Vertices[0].x", "5").unwrap();
    let two = doc.bytes();
    let one = nif::blocks::remove(&two, 3).unwrap().bytes;
    let numbers = |c: &(u32, Change)| matches!(c.1, Change::Geometry { .. });
    let got = changed(&two, &one);
    assert!(!got.iter().any(numbers), "{got:?}");
}

/// A shape whose read fails in `diff` costs what it may have read, too.
#[test]
fn shapes_that_cant_be_read_use_up_the_budget_of_diff_too() {
    let of = |x: f32| {
        let mut n = Nif::new(100);
        let root = n.string("Root");
        let children: Vec<i32> = (1..=101).collect();
        n.block("NiNode", scenes::node(root, &[], &children));
        for _ in 0..100 {
            let mut body = scenes::bstri_named(-1, -1, -1);
            // The skin, after the name, the flags, the place and the bounding sphere, is a block the file lacks.
            body[88..92].copy_from_slice(&5000i32.to_le_bytes());
            n.block("BSTriShape", body);
        }
        let head = scenes::bstri_named(-1, -1, -1);
        let mut good = W::default().raw(&head[..head.len() - 20]);
        good = good.u64((1 << 44) | 4).u16(1).u16(3).u32(3 * 16 + 6);
        good = good.fs(&[x, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
        good = good.fs(&[0.0, 0.0, 1.0, 0.0]);
        n.block("BSTriShape", good.u16(0).u16(1).u16(2).u32(0).0);
        n.block("NiStringExtraData", vec![0; 8 << 20]);
        n.bytes()
    };
    let d = diff(&of(0.0), &of(0.5)).unwrap();
    let numbers = d
        .blocks
        .iter()
        .any(|b| matches!(b.change, Change::Geometry { .. }));
    assert!(!numbers && d.unchecked, "{d:?}");
}

#[test]
fn a_reference_to_a_removed_block_is_shown_with_its_number_in_the_old_file() {
    let of = |second: i32| {
        let mut n = Nif::new(100);
        let (root, a, b) = (n.string("Root"), n.string("A"), n.string("B"));
        n.block("NiNode", scenes::node(root, &[], &[1, second]));
        n.block("NiNode", scenes::node(a, &[], &[]));
        if second == 2 {
            n.block("NiNode", scenes::node(b, &[], &[]));
        }
        n.bytes()
    };
    let got = changed(&of(2), &of(-1));
    let fields = vec![(
        "Children[1]".to_string(),
        Some("2".to_string()),
        Some("-1".to_string()),
    )];
    assert_eq!(got[0], (0, Change::Fields(fields)), "{got:?}");
}
