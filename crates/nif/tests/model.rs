mod builder;
use builder::scenes;
use nif::model::read_model;

fn read(f: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/fixtures/{f}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[test]
fn shared_alpha_and_set_have_two_users() {
    let m = read_model(&scenes::shared_alpha_and_set()).unwrap(); // shapes "A","B" share alpha 4 and set 3
    let a = m
        .shapes
        .iter()
        .find(|s| s.name.as_deref() == Some("A"))
        .unwrap();
    assert!(m.problems.is_empty(), "{:?}", m.problems);
    assert_eq!(m.alphas[&a.alpha.unwrap()].prop.users.len(), 2);
    let set = m.lighting[&a.shader.unwrap()].texture_set.unwrap();
    assert_eq!(m.texsets[&set].users.len(), 2);
    assert!(m.problems.is_empty(), "{:?}", m.problems);
}

#[test]
fn managed_controllers_are_known() {
    let m = read_model(&scenes::managed_clip()).unwrap();
    assert!(m.managed(7), "flag 0x20 and named by a controlled block");
    assert!(!m.managed(1), "the manager itself is not managed");
    assert!(m.ctrls.contains_key(&7) && m.ctrls.contains_key(&9));
    assert_eq!(m.sequences.len(), 2);
    assert!(m.problems.is_empty(), "{:?}", m.problems);

    let f = read_model(&scenes::free_chain()).unwrap();
    assert_eq!(f.ctrls.keys().copied().collect::<Vec<_>>(), [1, 2]);
    assert!(!f.managed(1) && !f.managed(2));
    assert_eq!(f.interps.len(), 2);
    assert!(f.problems.is_empty(), "{:?}", f.problems);
}

#[test]
fn root_extras_in_list_order_with_null_skipped() {
    let m = read_model(&scenes::root_extras()).unwrap();
    assert_eq!(m.root, Some(7));
    let net = m.root_net.as_ref().unwrap();
    let blocks: Vec<u32> = m.extras_of(net).iter().map(|e| e.block).collect();
    assert_eq!(blocks, [0, 1, 2, 3, 4, 5, 6]);
    assert!(m.problems.is_empty(), "{:?}", m.problems);
}

#[test]
fn fixtures_read_without_problems() {
    for f in [
        "TestNifFile_Skinned_SE.nif",
        "TestNifFile_Furniture_Col_SE.nif",
        "TestNifFile_DeepGraph_SE.nif",
        "TestNifFile_Skinned_Dynamic_SE.nif",
        "TestNifFile_Optimize_LE_to_SE.nif",
    ] {
        let m = read_model(&read(f)).unwrap_or_else(|e| panic!("{f}: {e}"));
        assert!(m.problems.is_empty(), "{f}: {:?}", m.problems);
        assert!(!m.shapes.is_empty(), "{f}");
        assert!(m.root.is_some(), "{f}");
    }
}

#[test]
fn every_scene_reads() {
    for b in scenes::all() {
        assert!(read_model(&b).is_ok());
    }
    assert!(read_model(&[0u8; 8]).is_err());
}

/// Edit runs these on a mod's file on the window's thread: any one garbled byte gives a result or an error, never a
/// panic. A few hundred bytes a scene, three values a byte.
#[test]
fn garbled_bytes_never_panic() {
    use nif::anim::{clip_tracks, free_tracks};
    // The free and the clip tracks that were read.
    let run = |b: &[u8]| {
        let _ = nif::scan::scan(b);
        // These need only the header, so they also run on files `read_model` refuses.
        if let Ok(h) = nif::header::Header::parse(b) {
            for i in 0..h.sizes.len() {
                let _ = nif::schema::links(&h, b, i);
            }
        }
        let Ok(m) = read_model(b) else { return (0, 0) };
        let _ = nif::edit::validate::validate(&m, None);
        let (mut free, mut clip) = (0, 0);
        for &p in m.lighting.keys().chain(m.alphas.keys()) {
            free += free_tracks(&m, b, p).len();
            for s in &m.sequences {
                clip += clip_tracks(&m, b, s.block, p).len();
            }
        }
        (free, clip)
    };
    // The clean scenes reach the track readers.
    assert!(run(&scenes::free_chain()).0 > 0);
    assert!(run(&scenes::alpha_testref()).0 > 0);
    assert!(run(&scenes::idle_clip("Clip")).1 > 0);
    assert!(run(&scenes::managed_pair()).1 > 0);
    for b in [
        scenes::free_chain(),
        scenes::alpha_testref(),
        scenes::idle_clip("Clip"),
        scenes::managed_pair(),
        scenes::root_extras(),
        scenes::shared_alpha_and_set(),
        scenes::keyed_with_glow("BSProceduralLightningController", false),
    ] {
        assert!(read_model(&b).is_ok());
        for at in 0..b.len() {
            for v in [0x00, 0x7F, 0xFF] {
                let mut g = b.clone();
                g[at] = v;
                run(&g);
            }
        }
    }
}

/// v2 C2 (F2): a sequence no manager lists never plays, so the model drops it; with no manager, all stay.
#[test]
fn unlisted_sequence_is_not_live() {
    let b = scenes::managed_clip();
    let h = nif::header::Header::parse(&b).unwrap();
    let mut man = nif::ctrl::read_manager(&h, &b, 1).unwrap();
    man.sequences = vec![2];
    let mut doc = nif::write::NifDoc::open(&b).unwrap();
    doc.set_block(1, nif::clips::encode_manager(&man).unwrap());
    let one = doc.bytes();
    let m = read_model(&one).unwrap();
    assert!(m.problems.is_empty(), "{:?}", m.problems);
    let blocks = |m: &nif::model::NifModel| m.sequences.iter().map(|s| s.block).collect::<Vec<_>>();
    assert_eq!(blocks(&m), [2]);
    assert_eq!(blocks(&read_model(&b).unwrap()), [2, 3]);
    assert_eq!(
        blocks(&read_model(&scenes::managed_pair()).unwrap()),
        [1, 2]
    );
}

/// `n` BSTriShapes (0..n) on one BSLSP (block n).
fn many_shapes(n: i32) -> Vec<u8> {
    let mut b = builder::Nif::new(100);
    for _ in 0..n {
        b.block("BSTriShape", scenes::bstri(n, -1));
    }
    b.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    b.bytes()
}

/// trace 2026-10-28 #43: shape refs are matched to their shapes in one pass, not by a search per shape.
#[test]
fn read_model_is_linear_in_the_shape_count() {
    let m = read_model(&many_shapes(3)).unwrap();
    assert!(m.problems.is_empty(), "{:?}", m.problems);
    let refs: Vec<_> = m
        .shapes
        .iter()
        .map(|s| (s.block, s.shader, s.alpha))
        .collect();
    assert_eq!(
        refs,
        [(0, Some(3), None), (1, Some(3), None), (2, Some(3), None)]
    );
    assert_eq!(m.lighting[&3].prop.users, [0, 1, 2]);

    // 8x the shapes: about 8x the time when linear, far more when quadratic. Best of five each.
    let time = |n: i32| {
        let b = many_shapes(n);
        (0..5)
            .map(|_| {
                let t = std::time::Instant::now();
                assert_eq!(read_model(&b).unwrap().shapes.len(), n as usize);
                t.elapsed().as_secs_f64()
            })
            .fold(f64::INFINITY, f64::min)
    };
    let (small, big) = (time(10_000), time(80_000));
    let ratio = big / small;
    assert!(
        ratio < 24.0,
        "80k shapes took {ratio:.1}x 10k ({big:.3} s vs {small:.3} s)"
    );
}

#[test]
fn a_nibone_root_has_its_object_net() {
    // NiBone adds no fields to NiNode, so renaming the (length-prefixed) header type string keeps the file readable.
    let mut b = scenes::root_extras();
    let old = b"\x06\0\0\0NiNode";
    let at = b.windows(old.len()).position(|w| w == old).unwrap();
    b[at + 4..at + 10].copy_from_slice(b"NiBone");
    let m = read_model(&b).unwrap();
    assert_eq!(m.root, Some(7));
    assert!(m.root_net.is_some());
}
