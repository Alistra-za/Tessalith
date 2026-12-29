mod builder;
use builder::scenes;
use nif::edit::validate::{new_errors, validate, Level, Target, Warning};
use nif::edit::{apply, Op};
use nif::extra::ExtraValue;
use nif::fields::{locate, Field, Value};
use nif::header::Header;
use nif::model::read_model;

fn warnings(b: &[u8]) -> Vec<Warning> {
    validate(&read_model(b).unwrap(), None)
}

/// Writes `v` into `f` of `block`, bypassing the editor (the scenes hold fixed values).
fn put(mut b: Vec<u8>, block: usize, f: Field, v: Value) -> Vec<u8> {
    let h = Header::parse(&b).unwrap();
    let (rel, cur) = locate(&h, &b, block, f).unwrap();
    assert_eq!(cur.bytes().len(), v.bytes().len());
    let at = h.offsets()[block] + rel;
    b[at..at + v.bytes().len()].copy_from_slice(&v.bytes());
    b
}

fn fl(x: f32) -> Value {
    Value::F32(x.to_bits())
}

/// The one warning with this text, checked for level and target.
fn only(w: &[Warning], text: &str, level: Level) -> Warning {
    let hits: Vec<_> = w.iter().filter(|x| x.text == text).collect();
    assert_eq!(hits.len(), 1, "{text:?} in {w:#?}");
    assert_eq!(hits[0].level, level);
    hits[0].clone()
}

fn none(w: &[Warning], text: &str) {
    assert!(w.iter().all(|x| x.text != text), "{text:?} in {w:#?}");
}

#[test]
fn clean_scene_has_no_warnings() {
    assert_eq!(warnings(&scenes::lsp_shape(0, &[])), vec![]);
}

#[test]
fn soft_ranges_warn_outside_and_not_inside() {
    for (f, v, label, lo, hi) in [
        (
            Field::EmissiveMultiple,
            101.0,
            "Emissive Multiple 101",
            0,
            100,
        ),
        (Field::SpecularStrength, -1.0, "Specular Strength -1", 0, 10),
        (Field::Glossiness, 1000.0, "Glossiness 1000", 0, 999),
        (Field::Alpha, 128.5, "Alpha 128.5", 0, 128),
        (Field::Refraction, 1.5, "Refraction 1.5", 0, 1),
    ] {
        let w = warnings(&put(scenes::lsp_shape(0, &[]), 1, f, fl(v)));
        let x = only(&w, &format!("{label} is outside {lo}-{hi}"), Level::Warn);
        assert_eq!(x.target, Target::Field { block: 1, field: f });
        assert!(x.fix.is_none());
        let inside = warnings(&put(scenes::lsp_shape(0, &[]), 1, f, fl(lo as f32)));
        assert!(inside.is_empty(), "{inside:#?}");
    }
}

#[test]
fn trailer_ranges() {
    let w = warnings(&scenes::lsp_shape(1, &[11.0]));
    let x = only(&w, "Env scale 11 is outside 0-10", Level::Warn);
    assert_eq!(
        x.target,
        Target::Field {
            block: 1,
            field: Field::Trailer(0)
        }
    );
    assert!(warnings(&scenes::lsp_shape(1, &[10.0])).is_empty());

    let w = warnings(&scenes::lsp_shape(11, &[4.0, 2.0, 1.0, 1.0, 1.0]));
    only(&w, "MLP thickness 4 is outside 5-500", Level::Warn);
    let x = only(&w, "MLP refraction scale 2 is outside 0-1", Level::Warn);
    assert_eq!(
        x.target,
        Target::Field {
            block: 1,
            field: Field::Trailer(1)
        }
    );
    none(
        &warnings(&scenes::lsp_shape(11, &[5.0, 1.0, 1.0, 1.0, 1.0])),
        "MLP thickness 5 is outside 5-500",
    );

    let w = warnings(&scenes::lsp_shape(7, &[0.0, 1.0]));
    only(&w, "POM passes 0 is outside 1-320", Level::Warn);
    assert!(warnings(&scenes::lsp_shape(7, &[320.0, 1.0])).is_empty());
}

#[test]
fn clamp_mode_over_three_warns() {
    let b = put(
        scenes::lsp_shape(0, &[]),
        1,
        Field::ClampMode,
        Value::U32(4),
    );
    let w = warnings(&b);
    let x = only(&w, "Clamp mode 4 is not 0-3", Level::Warn);
    assert_eq!(
        x.target,
        Target::Field {
            block: 1,
            field: Field::ClampMode
        }
    );
}

#[test]
fn shader_type_twenty_is_an_error_nineteen_is_fine() {
    let w = warnings(&scenes::lsp_shape(20, &[]));
    only(&w, "Shader type 20 is FO4 only", Level::Error);
    none(
        &warnings(&scenes::lsp_shape(19, &[])),
        "Shader type 20 is FO4 only",
    );
}

#[test]
fn blend_modes_eleven_to_fifteen_read_as_one() {
    // flags: blend bit 0, src bits 1-4, dst bits 5-8.
    let w = warnings(&scenes::alpha_shape(1 | (11 << 1) | (15 << 5)));
    let t = |n: u16| format!("Blend mode {n} reads as ONE (invalid)");
    let x = only(&w, &t(11), Level::Warn);
    assert_eq!(
        x.target,
        Target::Field {
            block: 1,
            field: Field::AlphaFlags
        }
    );
    only(&w, &t(15), Level::Warn);
    assert!(warnings(&scenes::alpha_shape(1 | (10 << 1) | (10 << 5))).is_empty());
}

/// Vanilla managers, and the controller that moves their nodes, start at the largest float and stop at the smallest:
/// their clips have the times. Nothing else may.
#[test]
fn a_manager_starts_after_it_stops() {
    let text = "Start is after stop";
    let with = |block: usize, start: f32, stop: f32| {
        let b = put(
            scenes::idle_clip("Idle"),
            block,
            Field::StartTime,
            fl(start),
        );
        warnings(&put(b, block, Field::StopTime, fl(stop)))
    };
    let b = scenes::idle_clip("Idle");
    let h = Header::parse(&b).unwrap();
    assert_eq!(h.kind(14), b"NiControllerManager");
    assert_eq!(h.kind(15), b"NiMultiTargetTransformController");
    for block in [14, 15] {
        none(&with(block, f32::MAX, f32::MIN), text);
        only(&with(block, 2.0, 1.0), text, Level::Warn);
    }
    only(&with(4, f32::MAX, f32::MIN), text, Level::Warn);
}

#[test]
fn controller_rules() {
    let chain = scenes::free_chain(); // ctrls 1 (var 11) and 2 (var 20), flags 0x48, freq 1, start 0, stop 1
    assert!(warnings(&chain).is_empty());

    let w = warnings(&put(
        chain.clone(),
        1,
        Field::CtrlFlags,
        Value::U16(0x48 | 6),
    ));
    let x = only(&w, "Cycle type 3 is not 0-2", Level::Warn);
    assert_eq!(
        x.target,
        Target::Field {
            block: 1,
            field: Field::CtrlFlags
        }
    );

    for f in [0.0, -1.0] {
        let w = warnings(&put(chain.clone(), 1, Field::Frequency, fl(f)));
        only(&w, "Frequency ≤ 0 freezes the controller", Level::Warn);
    }
    let w = warnings(&put(chain.clone(), 1, Field::StartTime, fl(2.0)));
    let x = only(&w, "Start is after stop", Level::Warn);
    assert_eq!(
        x.target,
        Target::Field {
            block: 1,
            field: Field::StartTime
        }
    );

    let w = warnings(&put(chain.clone(), 1, Field::Variable, Value::U32(13)));
    let x = only(
        &w,
        "Variable 13 is not a known Skyrim value (kept)",
        Level::Warn,
    );
    assert_eq!(
        x.target,
        Target::Field {
            block: 1,
            field: Field::Variable
        }
    );
    // Known values are kept silently; 0 (refraction), 9 and 10 (Specular off here, B-P39/B-P41) and 20 (twice) warn.
    for v in [8, 11, 12, 21, 22, 23] {
        assert!(warnings(&put(chain.clone(), 1, Field::Variable, Value::U32(v))).is_empty());
    }
    for v in [0, 9, 10, 20] {
        let w = warnings(&put(chain.clone(), 1, Field::Variable, Value::U32(v)));
        assert_eq!(w.len(), 1, "{w:#?}");
        assert_eq!(w[0].target, Target::Block { block: 1 });
    }
}

#[test]
fn own_emit_off_with_emissive_colour_warns() {
    let b = put(
        scenes::lsp_shape(0, &[]),
        1,
        Field::EmissiveColor(1),
        fl(0.5),
    );
    let w = warnings(&b);
    only(&w, "No effect in game: Own_Emit is off", Level::Warn);
    // Own_Emit on, or a black colour: nothing.
    let on = put(b, 1, Field::Slsf1, Value::U32(1 << 22));
    none(&warnings(&on), "No effect in game: Own_Emit is off");
}

const EXT: &str = "External_Emittance does not match BSX ExternalEmit";

#[test]
fn external_emittance_mismatch_offers_a_bsx_fix() {
    let b = put(
        scenes::emit_scene("BSX", 0x83, true),
        2,
        Field::Slsf1,
        Value::U32(1 << 29),
    );
    let w = warnings(&b);
    let x = only(&w, EXT, Level::Warn);
    assert_eq!(
        x.target,
        Target::Field {
            block: 2,
            field: Field::Slsf1
        }
    );
    let Some(Op::EditExtra { value, base, .. }) = x.fix.clone() else {
        panic!("{x:#?}")
    };
    assert_eq!(
        (value, base),
        (ExtraValue::Bsx(0x283), ExtraValue::Bsx(0x83))
    );
    // The fix applies and clears the warning.
    let fixed = apply(&b, &[x.fix.unwrap()]).unwrap();
    none(&warnings(&fixed.bytes), EXT);
}

/// Shapes "A" (1) and "B" (3) with lighting shaders 2 and 4, under the root (5) with BSXFlags (0).
fn two_shapes(bsx: u32) -> Vec<u8> {
    use builder::{Nif, W};
    let mut n = Nif::new(100);
    let (x, a, b, r) = (
        n.string("BSX"),
        n.string("A"),
        n.string("B"),
        n.string("Root"),
    );
    n.block("BSXFlags", W::default().i32(x).u32(bsx).0);
    for (name, shader) in [(a, 2), (b, 4)] {
        n.block("BSTriShape", scenes::bstri_named(name, shader, -1));
        n.block(
            "BSLightingShaderProperty",
            scenes::lsp_body(0, &[], -1, &[]),
        );
    }
    let root = scenes::avobj(W::default().i32(r).u32(1).i32(0).i32(-1));
    n.block("NiNode", root.u32(2).i32(1).i32(3).u32(0).0);
    n.roots = vec![5];
    n.bytes()
}

fn externals(b: &[u8]) -> Vec<nif::edit::validate::Warning> {
    warnings(b).into_iter().filter(|w| w.text == EXT).collect()
}

/// The bit says "some lighting shader of this file has the flag": one finding per file, gone after its fix.
#[test]
fn a_mixed_mesh_has_one_external_emittance_finding_and_its_fix_ends_it() {
    let mut b = two_shapes(0x83);
    for shader in [2, 4] {
        b = put(b, shader, Field::Slsf1, Value::U32(1 << 29));
        let w = externals(&b);
        assert_eq!(w.len(), 1, "{w:?}");
        let fixed = apply(&b, &[w[0].fix.clone().unwrap()]).unwrap().bytes;
        assert_eq!(externals(&fixed), []);
    }
    let mixed = put(two_shapes(0x83), 4, Field::Slsf1, Value::U32(1 << 29));
    let w = externals(&mixed);
    assert_eq!(w.len(), 1, "{w:?}");
    let fixed = apply(&mixed, &[w[0].fix.clone().unwrap()]).unwrap().bytes;
    assert_eq!(externals(&fixed), []);
    // The bit alone is no finding.
    assert_eq!(externals(&two_shapes(0x283)), []);
}

/// As in 231 game files: the bit is there for an effect shader, and the lighting shaders lack the flag.
#[test]
fn the_bit_for_an_effect_shader_is_no_finding() {
    let b = two_shapes(0x283);
    let mut doc = nif::write::NifDoc::open(&b).unwrap();
    let mut effect = scenes::effect("textures\\white.dds", "");
    // Name, extra data and controller, then SLSF1.
    effect[15] |= 1 << 5;
    let x = doc.append(b"BSEffectShaderProperty", effect).unwrap();
    let mut shape = doc.block(3).to_vec();
    let at = shape
        .windows(4)
        .position(|w| w == 4i32.to_le_bytes())
        .unwrap();
    shape[at..at + 4].copy_from_slice(&(x as i32).to_le_bytes());
    doc.set_block(3, shape);
    assert_eq!(externals(&doc.bytes()), []);
}

fn bsx_values(b: &[u8]) -> Vec<Option<ExtraValue>> {
    let h = nif::header::Header::parse(b).unwrap();
    let m = nif::model::read_model(b).unwrap();
    (0..h.sizes.len())
        .filter(|i| h.kind(*i) == b"BSXFlags")
        .map(|i| m.extras.get(&(i as u32)).and_then(|x| x.value.clone()))
        .collect()
}

/// The fix of a mesh without the block, applied again or where the block is by now, edits it.
#[test]
fn the_added_bsxflags_are_never_a_second_block() {
    let flag = |b| put(b, 2, Field::Slsf1, Value::U32(1 << 29));
    let bare = flag(scenes::emit_scene("BSX", 0x83, false));
    let fix = externals(&bare)[0].fix.clone().unwrap();
    let twice = apply(&bare, &[fix.clone(), fix.clone()]).unwrap();
    assert_eq!(bsx_values(&twice.bytes).len(), 2, "the orphan and one more");
    // A source that has the block on its root by now keeps its other bits.
    let source = flag(scenes::emit_scene("BSX", 0x83, true));
    let late = apply(&source, &[fix]).unwrap();
    assert_eq!(late.outcomes, [nif::edit::Outcome::Applied]);
    assert_eq!(bsx_values(&late.bytes), [Some(ExtraValue::Bsx(0x283))]);
}

/// A root BSXFlags that can't be read gets the warning without a fix, and a saved fix adds nothing beside it.
#[test]
fn damaged_bsxflags_get_no_fix_and_no_second_block() {
    let flag = |b| put(b, 2, Field::Slsf1, Value::U32(1 << 29));
    let fix = externals(&flag(scenes::emit_scene("BSX", 0x83, false)))[0]
        .fix
        .clone()
        .unwrap();
    let good = flag(scenes::emit_scene("BSX", 0x83, true));
    let mut doc = nif::write::NifDoc::open(&good).unwrap();
    let mut body = doc.block(0).to_vec();
    body.push(0);
    doc.set_block(0, body);
    let bad = doc.bytes();
    let w = externals(&bad);
    assert_eq!(w.len(), 1, "{w:?}");
    assert_eq!(w[0].fix, None);
    let late = apply(&bad, &[fix]).unwrap();
    assert!(
        matches!(late.outcomes[..], [nif::edit::Outcome::Refused(_)]),
        "{:?}",
        late.outcomes
    );
    assert_eq!(bsx_values(&late.bytes).len(), 1);
}

#[test]
fn external_emittance_match_or_no_bsx() {
    // Both clear, and both set: no warning.
    none(&warnings(&scenes::emit_scene("BSX", 0x83, true)), EXT);
    let both = put(
        scenes::emit_scene("BSX", 0x283, true),
        2,
        Field::Slsf1,
        Value::U32(1 << 29),
    );
    none(&warnings(&both), EXT);
}

/// No game mesh has the flag without a BSXFlags block on its root: the warning stays, and its fix adds the block.
#[test]
fn external_emittance_without_bsxflags_offers_to_add_them() {
    let b = put(
        scenes::emit_scene("BSX", 0x83, false),
        2,
        Field::Slsf1,
        Value::U32(1 << 29),
    );
    let fix = only(&warnings(&b), EXT, Level::Warn).fix.clone();
    let Some(Op::AddExtra {
        kind, name, value, ..
    }) = &fix
    else {
        panic!("{fix:?}")
    };
    assert_eq!(
        (&kind[..], &name[..], value),
        ("BSXFlags", "BSX", &ExtraValue::Bsx(0x200))
    );
    let fixed = apply(&b, &[fix.unwrap()]).unwrap();
    assert_eq!(fixed.outcomes, [nif::edit::Outcome::Applied]);
    let after = warnings(&fixed.bytes);
    none(&after, EXT);
    none(&after, "BSXFlags must be named BSX");
}

/// Meshes UI T5b: heel data on the root warns (the game ignores it there); on a later shape it warns that the first
/// shape wins; the first shape's own heel data is fine.
#[test]
fn heel_data_off_a_shape_or_on_a_later_shape_warns() {
    use nif::edit::validate::{HEEL_EARLIER_WINS, HEEL_NOT_ON_SHAPE};
    let w = warnings(&scenes::heel_scene());
    assert_eq!(
        only(&w, HEEL_NOT_ON_SHAPE, Level::Warn).target,
        Target::Extra { block: 6 }
    );
    assert_eq!(
        only(&w, HEEL_EARLIER_WINS, Level::Warn).target,
        Target::Extra { block: 5 }
    );
}

/// T5b review Minors 4 and 7 (controller ruling): a shape the root does not reach does not count as "earlier", and
/// heel data on any block that is not a shape (here an unlinked NiNode) warns.
#[test]
fn heel_data_on_an_orphan_shape_or_a_node() {
    use nif::edit::validate::{HEEL_EARLIER_WINS, HEEL_NOT_ON_SHAPE};
    let w = warnings(&scenes::heel_orphan_scene());
    none(&w, HEEL_EARLIER_WINS);
    assert_eq!(
        only(&w, HEEL_NOT_ON_SHAPE, Level::Warn).target,
        Target::Extra { block: 6 }
    );
}

/// T5b re-review gap: heel data on a shader property warns too (BSTriShape 0 → BSLSP 1 with extra HH_OFFSET 2).
#[test]
fn heel_data_on_a_shader_warns() {
    use builder::{Nif, W};
    use nif::edit::validate::HEEL_NOT_ON_SHAPE;
    let mut n = Nif::new(100);
    let hh = n.string("HH_OFFSET");
    n.block("BSTriShape", scenes::bstri(1, -1));
    n.block(
        "BSLightingShaderProperty",
        scenes::lsp_body(0, &[2], -1, &[]),
    );
    n.block("NiFloatExtraData", W::default().i32(hh).f(6.0).0);
    let w = warnings(&n.bytes());
    assert_eq!(
        only(&w, HEEL_NOT_ON_SHAPE, Level::Warn).target,
        Target::Extra { block: 2 }
    );
}

#[test]
fn bsxflags_must_be_named_bsx() {
    let w = warnings(&scenes::emit_scene("Other", 0x83, true));
    let x = only(&w, "BSXFlags must be named BSX", Level::Error);
    assert_eq!(x.target, Target::Extra { block: 0 });
    none(
        &warnings(&scenes::emit_scene("BSX", 0x83, true)),
        "BSXFlags must be named BSX",
    );
}

#[test]
fn pbr_shape_has_no_warning() {
    let b = put(
        scenes::lsp_shape(0, &[]),
        1,
        Field::Slsf2,
        Value::U32(1 << 23),
    );
    assert!(warnings(&b).is_empty());
}

fn path_warnings(p: &str) -> Vec<Warning> {
    warnings(&scenes::one_shape_set(&[p]))
}

const REL: &str = "Not relative to Data";

#[test]
fn texture_path_clean_and_empty_are_valid() {
    assert!(path_warnings("textures\\a.dds").is_empty());
    assert!(path_warnings("Textures\\A.DDS").is_empty());
    assert!(path_warnings("").is_empty());
}

#[test]
fn texture_path_forward_slash() {
    let w = path_warnings("textures/a.dds");
    let x = only(&w, "Uses / instead of \\", Level::Warn);
    assert_eq!(x.target, Target::Slot { set: 1, slot: 0 });
    assert_eq!(w.len(), 1);
}

#[test]
fn texture_path_absolute() {
    let w = path_warnings("C:\\mods\\textures\\a.dds");
    only(&w, "Absolute path", Level::Warn);
    only(&w, REL, Level::Warn);
    none(&path_warnings("\\a.dds"), "Uses / instead of \\");
    only(
        &path_warnings("\\textures\\a.dds"),
        "Absolute path",
        Level::Warn,
    );
    none(&path_warnings("textures\\a.dds"), "Absolute path");
}

#[test]
fn texture_path_fix_cuts_before_last_textures() {
    let b = scenes::one_shape_set(&["D:\\Mods\\Pack\\Textures\\sub\\a.dds"]);
    let x = only(&warnings(&b), REL, Level::Warn);
    let Some(Op::SetTexturePath {
        slot, path, base, ..
    }) = x.fix.clone()
    else {
        panic!("{x:#?}")
    };
    assert_eq!((slot, path.as_str()), (0, "Textures\\sub\\a.dds"));
    assert_eq!(base, "D:\\Mods\\Pack\\Textures\\sub\\a.dds");
    let fixed = apply(&b, &[x.fix.unwrap()]).unwrap();
    assert!(warnings(&fixed.bytes).is_empty());
}

#[test]
fn texture_path_fix_removes_leading_data() {
    let x = only(&path_warnings("Data\\textures\\a.dds"), REL, Level::Warn);
    let Some(Op::SetTexturePath { path, .. }) = x.fix else {
        panic!()
    };
    assert_eq!(path, "textures\\a.dds");
}

/// H09 parity pin: the owner of a texture set is the first shape of the first lighting property that has one. Here the
/// first user (3) is an orphan and the shaders run against shape order, so the fix anchors on "B" (block 1), not "A".
#[test]
fn texture_path_fix_anchors_on_the_first_shaded_owner() {
    let b = scenes::reversed_owners("Data\\textures\\a.dds");
    let w = warnings(&b);
    let x = only(&w, REL, Level::Warn);
    assert_eq!(x.target, Target::Slot { set: 2, slot: 0 });
    assert_eq!(w.len(), 1, "{w:#?}");
    let Some(Op::SetTexturePath { at, slot, path, .. }) = x.fix.clone() else {
        panic!("{x:#?}")
    };
    assert_eq!((at.block, at.shape.as_deref()), (1, Some("B")));
    assert_eq!((slot, path.as_str()), (0, "textures\\a.dds"));
    let fixed = apply(&b, &[x.fix.unwrap()]).unwrap();
    assert_eq!(fixed.outcomes, vec![nif::edit::Outcome::Applied]);
    // The set is shared, so the fix gives B's shader (4) a copy (block 6); the others keep the original.
    let m = read_model(&fixed.bytes).unwrap();
    let set = |l: u32| m.lighting[&l].texture_set;
    assert_eq!((set(3), set(4), set(5)), (Some(2), Some(6), Some(2)));
    assert_eq!(m.texsets[&6].raw.slots[0], b"textures\\a.dds");
    assert_eq!(m.texsets[&2].raw.slots[0], b"Data\\textures\\a.dds");
    let fnv = fixed.bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &c| {
        (h ^ u64::from(c)).wrapping_mul(0x100_0000_01b3)
    });
    assert_eq!((fixed.bytes.len(), fnv), (789, 14353399278494572862));
}

/// trace 2026-10-28 #44: validate decodes like apply (Windows-1252). The builder writes "é" as UTF-8, so the slot holds
/// the non-ASCII bytes C3 A9; the fix applies without a Conflict and keeps those bytes.
#[test]
fn texture_path_fix_with_a_non_ascii_byte_applies() {
    let b = scenes::one_shape_set(&["Data\\textures\\caf\u{e9}.dds"]);
    let x = only(&warnings(&b), REL, Level::Warn);
    let fixed = apply(&b, &[x.fix.clone().expect("a fix")]).unwrap();
    assert_eq!(fixed.outcomes, vec![nif::edit::Outcome::Applied], "{x:#?}");
    let m = read_model(&fixed.bytes).unwrap();
    assert_eq!(
        m.texsets[&1].raw.slots[0],
        "textures\\caf\u{e9}.dds".as_bytes()
    );
    assert!(warnings(&fixed.bytes).is_empty());
}

/// Fix round 1: validate, apply and rebase decode one way (`text::lossy`, no BOM sniffing). A slot starting with
/// EF BB BF (the builder writes U+FEFF as those bytes) gets a fix whose base is those bytes as Windows-1252, and the
/// fix applies without a Conflict (apply's BOM-sniffing decode dropped them before).
#[test]
fn texture_path_fix_with_leading_bom_bytes_applies() {
    let b = scenes::one_shape_set(&["\u{feff}Data\\textures\\a.dds"]);
    let x = only(&warnings(&b), REL, Level::Warn);
    let Some(Op::SetTexturePath { base, .. }) = &x.fix else {
        panic!("{x:#?}")
    };
    assert_eq!(base, "\u{ef}\u{bb}\u{bf}Data\\textures\\a.dds");
    let fixed = apply(&b, &[x.fix.clone().unwrap()]).unwrap();
    assert_eq!(fixed.outcomes, vec![nif::edit::Outcome::Applied], "{x:#?}");
    let m = read_model(&fixed.bytes).unwrap();
    assert_eq!(m.texsets[&1].raw.slots[0], b"textures\\a.dds");
    // Fix round 3: keep_mine re-reads a stale base the same way, so the kept op applies too.
    let mut stale = x.fix.clone().unwrap();
    if let Op::SetTexturePath { base, .. } = &mut stale {
        *base = "old".into();
    }
    let kept = nif::edit::keep_mine(&b, &[stale], 0).unwrap();
    let Op::SetTexturePath { base, .. } = &kept[0] else {
        panic!("{kept:#?}")
    };
    assert_eq!(base, "\u{ef}\u{bb}\u{bf}Data\\textures\\a.dds");
    let again = apply(&b, &kept).unwrap();
    assert_eq!(again.outcomes, vec![nif::edit::Outcome::Applied]);
}

/// trace 2026-10-28 #44: a BSXFlags whose name has a non-ASCII byte still gets its External_Emittance fix.
#[test]
fn external_emittance_fix_with_a_non_ascii_bsx_name() {
    let b = put(
        scenes::emit_scene("BSX\u{e9}", 0x83, true),
        2,
        Field::Slsf1,
        Value::U32(1 << 29),
    );
    let x = only(&warnings(&b), EXT, Level::Warn);
    let fixed = apply(&b, &[x.fix.clone().expect("a BSX fix")]).unwrap();
    assert_eq!(fixed.outcomes, vec![nif::edit::Outcome::Applied]);
    none(&warnings(&fixed.bytes), EXT);
}

#[test]
fn texture_path_without_a_textures_component_has_no_fix() {
    let x = only(&path_warnings("a.dds"), REL, Level::Warn);
    assert!(x.fix.is_none());
    let x = only(&path_warnings("mytextures\\a.dds"), REL, Level::Warn);
    assert!(x.fix.is_none());
}

#[test]
fn texture_path_extension() {
    let x = only(
        &path_warnings("textures\\a.png"),
        "Not a .dds file",
        Level::Warn,
    );
    assert_eq!(x.target, Target::Slot { set: 1, slot: 0 });
}

#[test]
fn texture_exists_callback() {
    let m = read_model(&scenes::one_shape_set(&["Textures\\Dir/A.DDS", ""])).unwrap();
    let seen = std::cell::RefCell::new(vec![]);
    let f = |p: &str| {
        seen.borrow_mut().push(p.to_string());
        false
    };
    let w = validate(&m, Some(&f));
    only(&w, "Not found in the scanned mods or BSAs", Level::Warn);
    // The canonical key, and never for the empty slot.
    assert_eq!(*seen.borrow(), vec!["textures/dir/a.dds".to_string()]);
    let yes = |_: &str| true;
    none(
        &validate(&m, Some(&yes)),
        "Not found in the scanned mods or BSAs",
    );
    none(&validate(&m, None), "Not found in the scanned mods or BSAs");
}

#[test]
fn unused_texture_sets_are_not_checked() {
    let mut n = builder::Nif::new(100);
    n.block("BSShaderTextureSet", scenes::texset(&["bad.png"]));
    assert!(warnings(&n.bytes()).is_empty());
}

#[test]
fn untouched_source_errors_are_not_new() {
    let src = warnings(&scenes::emit_scene("Other", 0x83, true));
    assert_eq!(src.iter().filter(|w| w.level == Level::Error).count(), 1);
    // Same file edited elsewhere: the source error is not new; warnings never count.
    let edited = warnings(&put(
        scenes::emit_scene("Other", 0x83, true),
        2,
        Field::Glossiness,
        fl(5000.0),
    ));
    assert!(new_errors(&src, &edited).is_empty());
    // A new error is reported, a clean source reports every error.
    let bad = warnings(&scenes::lsp_shape(20, &[]));
    let n = new_errors(&src, &bad);
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].text, "Shader type 20 is FO4 only");
    assert_eq!(new_errors(&[], &edited).len(), 1);
}

const NEEDS_MLP: &str =
    "Shader type 11 needs the Multi_Layer_Parallax flag (SLSF2 24) without PBR.";
const MLP_NOT_11: &str = "Multi_Layer_Parallax (SLSF2 24) is set but the shader type is not 11.";
const MLP_TYPE: &str = nif::edit::validate::MLP_TYPE;
const FIT_SLOPE: &str = "Fit_Slope (SLSF2 12) does nothing without the PBR flag.";

fn slsf_scene(shader_type: u32, slsf2: u32) -> Vec<Warning> {
    let trailer: &[f32] = match shader_type {
        11 => &[5.0, 1.0, 1.0, 1.0, 1.0],
        1 => &[1.0],
        16 => &[1.3, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        _ => &[],
    };
    let b = put(
        scenes::lsp_shape(shader_type, trailer),
        1,
        Field::Slsf2,
        Value::U32(slsf2),
    );
    warnings(&b)
}

#[test]
fn slsf_type_11_without_mlp_flag_warns_when_not_pbr() {
    let w = slsf_scene(11, 0);
    let x = only(&w, NEEDS_MLP, Level::Warn);
    assert_eq!(
        x.target,
        Target::Field {
            block: 1,
            field: Field::Slsf2
        }
    );
    none(&slsf_scene(11, 1 << 24), NEEDS_MLP);
    none(&slsf_scene(11, 1 << 23), NEEDS_MLP);
}

#[test]
fn slsf_mlp_flag_on_other_type_warns() {
    // without PBR it is the Note DK error instead
    let x = only(
        &slsf_scene(0, (1 << 24) | (1 << 23)),
        MLP_NOT_11,
        Level::Warn,
    );
    assert_eq!(
        x.target,
        Target::Field {
            block: 1,
            field: Field::Slsf2
        }
    );
    none(&slsf_scene(11, 1 << 24), MLP_NOT_11);
}

#[test]
fn slsf_mlp_flag_off_type_11_is_an_error_with_a_fix() {
    // Note DJ: Environment Map with SLSF2 24 (no PBR) crashed in game; cleared, it drew fine. Note DK: every type.
    for t in [0, 2, 4] {
        only(&slsf_scene(t, 1 << 24), MLP_TYPE, Level::Error);
        none(&slsf_scene(t, 1 << 24), MLP_NOT_11);
    }
    let w = slsf_scene(1, (1 << 24) | 1);
    let x = only(&w, MLP_TYPE, Level::Error);
    match x.fix {
        Some(Op::SetBits {
            field: Field::Slsf2,
            mask,
            value: 0,
            base,
            ..
        }) => assert_eq!((mask, base), (1 << 24, (1 << 24) | 1)),
        ref f => panic!("{f:?}"),
    }
    none(&w, MLP_NOT_11);
    // a source that already has it still blocks export
    assert_eq!(new_errors(&w, &w).len(), 1);
    // PBR: bit 24 is the two-layer coat
    none(&slsf_scene(1, (1 << 24) | (1 << 23)), MLP_TYPE);
    none(&slsf_scene(11, 1 << 24), MLP_TYPE);
}

#[test]
fn glow_map_on_an_eye_shader_warns_with_a_fix() {
    use nif::edit::validate::GLOW_ON_EYE;
    let w = slsf_scene(16, 1 << 6);
    let x = only(&w, GLOW_ON_EYE, Level::Warn);
    assert!(matches!(
        x.fix,
        Some(Op::SetBits {
            field: Field::Slsf2,
            mask: 64,
            value: 0,
            ..
        })
    ));
    assert!(new_errors(&w, &w).is_empty(), "never blocks");
    none(&slsf_scene(2, 1 << 6), GLOW_ON_EYE);
}

#[test]
fn eye_env_mapping_off_the_eye_shader_warns_with_a_fix() {
    use nif::edit::validate::EYE_ENV_TYPE;
    let scene = |ty, trailer: &[f32]| {
        warnings(&put(
            scenes::lsp_shape(ty, trailer),
            1,
            Field::Slsf1,
            Value::U32((1 << 17) | (1 << 7)),
        ))
    };
    let w = scene(1, &[1.0]);
    let x = only(&w, EYE_ENV_TYPE, Level::Warn);
    assert!(matches!(
        x.fix,
        Some(Op::SetBits {
            field: Field::Slsf1,
            mask: 0x20000,
            value: 0,
            ..
        })
    ));
    assert!(new_errors(&w, &w).is_empty(), "never blocks");
    only(&scene(0, &[]), EYE_ENV_TYPE, Level::Warn);
    none(
        &scene(16, &[1.3, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
        EYE_ENV_TYPE,
    );
}

#[test]
fn a_type_change_off_11_clears_the_mlp_flag() {
    use nif::edit::validate::type_slsf2_fix;
    assert_eq!(
        type_slsf2_fix(1, (1 << 24) | 1).map(|f| (f.0, f.1)),
        Some((1 << 24, 0))
    );
    assert_eq!(
        type_slsf2_fix(0, 1 << 24).map(|f| (f.0, f.1)),
        Some((1 << 24, 0))
    );
    assert_eq!(type_slsf2_fix(11, 1 << 24), None);
    assert_eq!(type_slsf2_fix(1, 0), None);
    assert_eq!(type_slsf2_fix(1, (1 << 24) | (1 << 23)), None, "PBR coat");
}
#[test]
fn slsf_fit_slope_without_pbr_warns() {
    let x = only(&slsf_scene(0, 1 << 12), FIT_SLOPE, Level::Warn);
    assert_eq!(
        x.target,
        Target::Field {
            block: 1,
            field: Field::Slsf2
        }
    );
    none(&slsf_scene(0, (1 << 12) | (1 << 23)), FIT_SLOPE);
}

#[test]
fn slsf_vanilla_lighting_bits_do_not_warn() {
    for t in [0, 11] {
        let f2 = (1 << 25) | (1 << 26) | (1 << 27) | (1 << 30) | if t == 11 { 1 << 24 } else { 0 };
        let w = slsf_scene(t, f2);
        assert!(w.is_empty(), "{w:#?}");
    }
    // PBR type 11 without bit 24 is common.
    assert!(slsf_scene(11, 1 << 23).is_empty());
}

// ---- v2 B4: authored keys ----

use nif::keys::{Key, KeyData, KeyGroup};

/// New errors after a SetKeys of `keys` (type `key_type`) on var 11 of `keyed_pair(Share::No, [1, 2])`.
fn key_errors(key_type: Option<u32>, keys: Vec<Key<f32>>) -> Vec<Warning> {
    key_errors_on(
        scenes::keyed_pair(scenes::Share::No, [1, 2]),
        key_type,
        keys,
    )
}

/// Same, on the keyed_pair-shaped file `b`.
fn key_errors_on(b: Vec<u8>, key_type: Option<u32>, keys: Vec<Key<f32>>) -> Vec<Warning> {
    use nif::edit::validate::validate_ops;
    use nif::edit::{anchor_role, Outcome, Owner, Role};
    let m = read_model(&b).unwrap();
    let role = Role::Ctrl {
        owner: Owner::Shader,
        class: "BSLightingShaderPropertyFloatController".into(),
        var: Some(11),
        nth: 0,
    };
    let base = nif::keys::read_data(&Header::parse(&b).unwrap(), &b, 6).unwrap();
    let ops = vec![Op::SetKeys {
        at: anchor_role(&m, Some(0), role).unwrap(),
        clip: None,
        clip_name: None,
        keys: KeyData::Float(KeyGroup { key_type, keys }),
        base,
    }];
    let r = apply(&b, &ops).unwrap();
    assert_eq!(
        r.outcomes,
        vec![Outcome::Applied],
        "validation never refuses"
    );
    let mut edited = warnings(&r.bytes);
    edited.extend(validate_ops(&ops));
    new_errors(&warnings(&b), &edited)
}

fn k(time: f32, extra: Option<f32>, tbc: bool) -> Key<f32> {
    Key {
        time,
        value: 1.0,
        forward: extra,
        backward: extra,
        tbc: tbc.then_some([0.0, 0.0, 0.0]),
    }
}

fn error(text: &str) -> Vec<Warning> {
    vec![Warning {
        level: Level::Error,
        target: Target::Block { block: 2 },
        text: text.into(),
        fix: None,
    }]
}

#[test]
fn decreasing_times_block_export() {
    let lin = |t: &[f32]| t.iter().map(|&t| k(t, None, false)).collect();
    assert_eq!(
        key_errors(Some(1), lin(&[0.0, 2.0, 1.0])),
        error("Key times must not decrease")
    );
    assert_eq!(key_errors(Some(1), lin(&[0.0, 1.0, 1.0])), vec![]);
    let tbc = vec![k(0.0, None, true), k(1.0, None, true)];
    assert_eq!(
        key_errors(Some(3), tbc),
        error("Only linear and quadratic keys can be authored")
    );
    let quad = vec![k(0.0, Some(0.5), false), k(1.0, Some(0.5), false)];
    assert_eq!(key_errors(Some(2), quad), vec![]);
    assert_eq!(key_errors(None, vec![]), vec![]);
}

/// Ruling B-P29: NaN or infinite authored times, values and tangents block export.
#[test]
fn non_finite_keys_block_export() {
    let finite = || error("Key values must be finite numbers");
    let lin = |t: &[f32]| t.iter().map(|&t| k(t, None, false)).collect();
    // NaN hides the decrease from every adjacent comparison
    assert_eq!(key_errors(Some(1), lin(&[0.0, f32::NAN, -1.0])), finite());
    assert_eq!(key_errors(Some(1), lin(&[0.0, f32::INFINITY])), finite());
    assert_eq!(
        key_errors(Some(1), lin(&[f32::NEG_INFINITY, f32::INFINITY])),
        finite()
    );
    let mut v = k(0.0, None, false);
    v.value = f32::NAN;
    assert_eq!(key_errors(Some(1), vec![v]), finite());
    let mut q = k(0.0, Some(0.5), false);
    q.backward = Some(f32::INFINITY);
    assert_eq!(key_errors(Some(2), vec![q]), finite());

    // an untouched source curve with a NaN value is never checked
    let mut b = scenes::keyed_pair(scenes::Share::No, [1, 2]);
    let at = Header::parse(&b).unwrap().offsets()[7] + 12; // data 7, key 0 value
    b[at..at + 4].copy_from_slice(&f32::NAN.to_le_bytes());
    assert_eq!(key_errors_on(b, Some(1), lin(&[0.0, 1.0])), vec![]);
}

/// Only the keys that are exported are checked: a SetKeys that a later SetKeys on the same (controller, clip)
/// replaced never errors; another clip's SetKeys still does.
#[test]
fn superseded_set_keys_are_not_checked() {
    use nif::edit::validate::validate_ops;
    use nif::edit::{Anchor, Role};
    let op = |clip: Option<u32>, times: &[f32]| Op::SetKeys {
        at: Anchor {
            block: 2,
            kind: "BSLightingShaderPropertyFloatController".into(),
            shape: None,
            role: Role::Shape,
        },
        clip,
        clip_name: None,
        keys: KeyData::Float(KeyGroup {
            key_type: Some(1),
            keys: times.iter().map(|&t| k(t, None, false)).collect(),
        }),
        base: KeyData::Float(KeyGroup {
            key_type: Some(1),
            keys: vec![],
        }),
    };
    let bad = op(None, &[0.0, -1.0]);
    assert_eq!(validate_ops(&[bad.clone(), op(None, &[0.0, 1.0])]), vec![]);
    assert_eq!(
        validate_ops(&[bad, op(Some(8), &[0.0, 1.0])]),
        error("Key times must not decrease")
    );
    let nan = op(None, &[0.0, f32::NAN]);
    assert_eq!(validate_ops(&[nan, op(None, &[0.0, 1.0])]), vec![]);
}

/// B-P41 (final review minor 6): AddController's frequency, start and stop are authored like its keys.
#[test]
fn add_controller_times_must_be_finite() {
    use nif::edit::validate::validate_ops;
    use nif::edit::{Anchor, Role};
    let op = |freq: f32, start: f32, stop: f32| Op::AddController {
        at: Anchor {
            block: 1,
            kind: "BSLightingShaderProperty".into(),
            shape: None,
            role: Role::Shader,
        },
        class: "BSLightingShaderPropertyFloatController".into(),
        var: Some(11),
        keys: KeyData::Float(KeyGroup {
            key_type: Some(1),
            keys: vec![],
        }),
        flags: 0x48,
        freq,
        start,
        stop,
    };
    assert_eq!(validate_ops(&[op(1.0, 0.0, 1.0)]), vec![]);
    for (f, a, b) in [
        (f32::NAN, 0.0, 1.0),
        (1.0, f32::INFINITY, 1.0),
        (1.0, 0.0, f32::NEG_INFINITY),
    ] {
        let w = validate_ops(&[op(f, a, b)]);
        assert_eq!(w.len(), 1, "{w:#?}");
        assert_eq!(w[0].text, "Controller times must be finite numbers");
        assert_eq!(w[0].level, Level::Error);
        assert_eq!(w[0].target, Target::Block { block: 1 });
    }
}

// ---- B-P39: guards from the B9 in-game controller check ----

const ENV_PBR: &str = "Env map scale crashes the game on PBR materials.";
const SPEC_OFF: &str = "This controller has no effect: Specular is off when the mesh loads.";
const TEST_OFF: &str = "This controller has no effect: alpha test is off.";
const REFRACTION: &str = "Refraction strength has no visible effect in game.";
const SLSF1_SPECULAR: u32 = 1;
const PBR: u32 = 1 << 23;
const LSCF: &str = "BSLightingShaderPropertyFloatController";
const LSCC: &str = "BSLightingShaderPropertyColorController";

/// BSLSP (0, slsf1 0x8000_0000 = Specular off, slsf2 1) with a chain of `ctrls` (class, var) at blocks 1, 2, ...
fn chain_of(ctrls: &[(&str, u32)]) -> Vec<u8> {
    let mut n = builder::Nif::new(100);
    n.block(
        "BSLightingShaderProperty",
        scenes::lsp_body(1, &[], 1, &[1.0]),
    );
    for (i, (class, var)) in ctrls.iter().enumerate() {
        let next = if i + 1 < ctrls.len() {
            i as i32 + 2
        } else {
            -1
        };
        let tail = builder::W::default().i32(-1).u32(*var);
        n.block(class, scenes::ctrl_body(next, 0x48, 0, tail));
    }
    n.bytes()
}

#[test]
fn env_map_scale_on_pbr_is_an_error_that_is_always_new() {
    let b = put(scenes::free_chain(), 1, Field::Variable, Value::U32(8));
    none(&warnings(&b), ENV_PBR);
    let pbr = put(b, 0, Field::Slsf2, Value::U32(1 | PBR));
    let w = warnings(&pbr);
    let x = only(&w, ENV_PBR, Level::Error);
    assert_eq!(x.target, Target::Block { block: 1 });
    // A source that already had it still blocks: the game crashes either way.
    let n = new_errors(&w, &w);
    assert_eq!(n.len(), 1, "{n:#?}");
    assert_eq!(n[0].text, ENV_PBR);
}

#[test]
fn specular_controllers_without_the_specular_flag_warn() {
    // B-P41 (B9 I6-R10Z, CM22): glossiness does nothing there too.
    for (class, var) in [(LSCF, 9), (LSCF, 10), (LSCC, 0)] {
        let b = chain_of(&[(class, var)]);
        let x = only(&warnings(&b), SPEC_OFF, Level::Warn);
        assert_eq!(x.target, Target::Block { block: 1 });
        let on = put(
            b.clone(),
            0,
            Field::Slsf1,
            Value::U32(0x8000_0000 | SLSF1_SPECULAR),
        );
        none(&warnings(&on), SPEC_OFF);
        // PBR reads these as specular level, roughness scale and coat / subsurface colour.
        none(
            &warnings(&put(b, 0, Field::Slsf2, Value::U32(1 | PBR))),
            SPEC_OFF,
        );
    }
    // Emissive colour is not in the rule.
    none(&warnings(&chain_of(&[(LSCC, 1)])), SPEC_OFF);
}

#[test]
fn testref_without_alpha_test_warns() {
    let b = scenes::alpha_testref(); // flags 0x00ED: blend on, test off
    let x = only(&warnings(&b), TEST_OFF, Level::Warn);
    assert_eq!(x.target, Target::Block { block: 1 });
    let on = put(b, 0, Field::AlphaFlags, Value::U16(0x00ED | 1 << 9));
    none(&warnings(&on), TEST_OFF);
}

#[test]
fn refraction_strength_controller_warns() {
    let w = warnings(&chain_of(&[(LSCF, 0)]));
    let x = only(&w, REFRACTION, Level::Warn);
    assert_eq!(x.target, Target::Block { block: 1 });
    assert!(w.iter().all(|w| w.level == Level::Warn));
}

#[test]
fn two_controllers_on_one_variable_warn_on_the_one_that_does_not_play() {
    let w = warnings(&chain_of(&[(LSCF, 11), (LSCF, 20), (LSCF, 11)]));
    let x = only(
        &w,
        "Two controllers drive Emissive multiple: only the last one plays.",
        Level::Warn,
    );
    assert_eq!(x.target, Target::Block { block: 1 });
    // Same variable number, other class: different values.
    assert!(warnings(&chain_of(&[(LSCF, 0), (LSCC, 0)]))
        .iter()
        .all(|w| !w.text.starts_with("Two controllers")));
    // The label is the PBR one.
    let pbr = put(
        chain_of(&[(LSCF, 9), (LSCF, 9)]),
        0,
        Field::Slsf2,
        Value::U32(1 | PBR),
    );
    only(
        &warnings(&pbr),
        "Two controllers drive Specular level: only the last one plays.",
        Level::Warn,
    );
}

/// B-P40 (B9 I6-R10Z): the specular permutation is chosen at load, so a strength of 0 then stays non-specular.
#[test]
fn specular_controllers_on_zero_strength_warn() {
    const ZERO: &str = "This controller has no effect: specular strength is 0 when the mesh loads.";
    for (class, var) in [(LSCF, 9), (LSCF, 10), (LSCC, 0)] {
        let on = put(
            chain_of(&[(class, var)]),
            0,
            Field::Slsf1,
            Value::U32(0x8000_0000 | SLSF1_SPECULAR),
        );
        none(&warnings(&on), ZERO);
        let zero = put(on, 0, Field::SpecularStrength, fl(0.0));
        let x = only(&warnings(&zero), ZERO, Level::Warn);
        assert_eq!(x.target, Target::Block { block: 1 });
        none(&warnings(&zero), SPEC_OFF);
        none(
            &warnings(&put(zero, 0, Field::Slsf2, Value::U32(1 | PBR))),
            ZERO,
        );
    }
    // Flag off and strength 0: the flag warning alone.
    let off = put(chain_of(&[(LSCF, 10)]), 0, Field::SpecularStrength, fl(0.0));
    only(&warnings(&off), SPEC_OFF, Level::Warn);
    none(&warnings(&off), ZERO);
}

#[test]
fn emissive_multiple_up_to_100_is_quiet() {
    // Real mods use values up to 100 (corpus max); 0-10 was nif.xml's editing range, not a game limit.
    let w = warnings(&put(
        scenes::lsp_shape(0, &[]),
        1,
        Field::EmissiveMultiple,
        fl(42.0),
    ));
    assert!(w.is_empty(), "{w:#?}");
}

// ---- Note CS: SLSF1 bits that need a shader type (owner) ----

const SKIN_TINT: &str =
    "Skin tint flag needs the Skin Tint shader type: the game crashes otherwise.";
const FACEGEN_DETAIL: &str =
    "FaceGen detail flag needs the Face Tint or Skin Tint shader type: the mesh renders black otherwise.";
const HAIR_SOFT: &str = nif::edit::validate::HAIR_SOFT_TYPE;
const FACE_TINT: &str =
    "Face Tint shader type needs the FaceGen detail flag: the face renders wrong otherwise.";

/// `lsp_shape(shader_type)` with SLSF1 = `slsf1`.
fn typed(shader_type: u32, slsf1: u32) -> Vec<u8> {
    let trailer: &[f32] = if shader_type == 5 { &[1.0; 3] } else { &[] };
    put(
        scenes::lsp_shape(shader_type, trailer),
        1,
        Field::Slsf1,
        Value::U32(slsf1),
    )
}

#[test]
fn type_bound_flags_are_errors_with_a_one_click_fix_that_always_blocks() {
    let slsf1 = 1 << 31;
    for (ty, bits, text, value) in [
        (0, 1 << 21, SKIN_TINT, 0),
        (4, (1 << 21) | (1 << 10), SKIN_TINT, 0),
        (0, 1 << 10, FACEGEN_DETAIL, 0),
        (2, 1 << 10, FACEGEN_DETAIL, 0),
        (4, 0, FACE_TINT, 1 << 10),
        (0, 1 << 18, HAIR_SOFT, 0),
        (2, 1 << 18, HAIR_SOFT, 0),
    ] {
        let b = typed(ty, slsf1 | bits);
        let w = warnings(&b);
        let x = only(&w, text, Level::Error);
        assert_eq!(
            x.target,
            Target::Field {
                block: 1,
                field: Field::Slsf1
            }
        );
        let Some(Op::SetBits {
            field,
            mask,
            value: v,
            base,
            ..
        }) = x.fix.clone()
        else {
            panic!("{x:#?}")
        };
        let bit = match text {
            SKIN_TINT => 1 << 21,
            HAIR_SOFT => 1 << 18,
            _ => 1 << 10,
        };
        assert_eq!(
            (field, mask, v, base),
            (Field::Slsf1, bit, value, slsf1 | bits)
        );
        // The fix applies and clears it; an untouched source still blocks export.
        let fixed = apply(&b, &[x.fix.unwrap()]).unwrap();
        none(&warnings(&fixed.bytes), text);
        assert!(
            new_errors(&w, &w).iter().any(|n| n.text == text),
            "{ty} {text}"
        );
    }
    // The matching pairs are clean.
    // CS3: Skin Tint may carry the detail flag (9 mod shapes, fine in game).
    for (ty, bits) in [
        (5, 1 << 21),
        (4, 1 << 10),
        (5, 0),
        (0, 0),
        (5, 1 << 10),
        (5, (1 << 10) | (1 << 21)),
    ] {
        let w = warnings(&typed(ty, slsf1 | bits));
        for t in [SKIN_TINT, FACEGEN_DETAIL, FACE_TINT] {
            none(&w, t);
        }
    }
}

#[test]
fn a_type_change_fixes_the_flags_it_needs() {
    use nif::edit::validate::type_flag_errors;
    let f = |ty, slsf1| -> Vec<(u32, u32)> {
        type_flag_errors(ty, slsf1)
            .into_iter()
            .map(|e| (e.0, e.1))
            .collect()
    };
    assert_eq!(f(0, 1 << 21), vec![(1 << 21, 0)]);
    assert_eq!(f(4, 1 << 21), vec![(1 << 21, 0), (1 << 10, 1 << 10)]);
    assert_eq!(f(5, 1 << 10), vec![]);
    assert_eq!(f(1, 1 << 10), vec![(1 << 10, 0)]);
    assert_eq!(f(5, 1 << 21), vec![]);
    // Note DK: Hair_Soft_Lighting only on Hair Tint
    assert_eq!(f(0, 1 << 18), vec![(1 << 18, 0)]);
    assert_eq!(f(6, 1 << 18), vec![]);
    use nif::edit::validate::{type_flag_lock, HAIR_SOFT_TYPE};
    assert_eq!(type_flag_errors(1, 1 << 18)[0].2, HAIR_SOFT_TYPE);
    assert!(type_flag_lock(0, 18).is_some());
    assert!(type_flag_lock(6, 18).is_none());
    let notice: Vec<_> = type_flag_errors(0, 1 << 21)
        .into_iter()
        .map(|e| e.3)
        .collect();
    assert_eq!(
        notice,
        vec!["Skin tint flag cleared: it needs the Skin Tint shader type."]
    );
}

/// S-P2: shape "S" (0) on a clean BSLSP (1), plus an orphan BSLSP (2) of type 0 with the skin tint flag.
fn orphan_skin_tint() -> Vec<u8> {
    let mut n = builder::Nif::new(100);
    let s = n.string("S");
    n.block("BSTriShape", scenes::bstri_named(s, 1, -1));
    n.block(
        "BSLightingShaderProperty",
        scenes::lsp_body(0, &[], -1, &[]),
    );
    n.block(
        "BSLightingShaderProperty",
        scenes::lsp_body(0, &[], -1, &[]),
    );
    put(
        n.bytes(),
        2,
        Field::Slsf1,
        Value::U32((1 << 31) | (1 << 21)),
    )
}

#[test]
fn an_orphan_shader_with_a_type_bound_flag_is_not_an_error() {
    let w = warnings(&orphan_skin_tint());
    none(&w, SKIN_TINT);
    assert!(new_errors(&w, &w).is_empty(), "{w:#?}");
}
