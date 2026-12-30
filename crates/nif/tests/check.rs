//! Parts of `check` and `diff` that the command's tests don't reach (Note OY).
use nif::diff::{diff, Change};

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
