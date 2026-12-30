//! Names and values of scripted edits (Note KB).
mod builder;
use builder::scenes;
use nif::edit::assign::{
    animation_notes, names, object_fields, ops, parse, step, Assignment, Lacks, Step,
};
use nif::edit::{anchor_role, apply, keys_of, Op, Outcome, Role};
use nif::fields::{locate, Field, Value};
use nif::header::Header;
use nif::keys::KeyData;
use nif::model::{read_model, NifModel};
use nif::write::NifDoc;

fn open(b: &[u8]) -> (Header, NifModel) {
    (Header::parse(b).unwrap(), read_model(b).unwrap())
}

fn given(text: &str) -> Assignment {
    parse(text).unwrap_or_else(|e| panic!("{text}: {}", e.text))
}

/// `text` set on a shape or node: the file afterwards.
fn put(b: &[u8], object: u32, text: &str) -> Result<Vec<u8>, Lacks> {
    let (h, m) = open(b);
    match step(&h, b, &m, object, &given(text))? {
        Step::Ops(ops) => {
            let r = apply(b, &ops).unwrap();
            let fine = r.outcomes.iter().all(|o| *o == Outcome::Applied);
            assert!(fine, "{:?}", r.outcomes);
            Ok(r.bytes)
        }
        Step::Values(block, v) => {
            let mut d = NifDoc::open(b).unwrap();
            for (path, value) in v {
                nif::schema::set(&mut d, block, path, &value).unwrap();
            }
            Ok(d.bytes())
        }
    }
}

fn set(b: &[u8], object: u32, text: &str) -> Vec<u8> {
    let out = put(b, object, text).unwrap();
    assert!(out != b, "{text} changes nothing");
    out
}

fn changed(a: &[u8], b: &[u8]) -> Vec<usize> {
    assert_eq!(a.len(), b.len());
    (0..a.len()).filter(|&i| a[i] != b[i]).collect()
}

/// One value per trailer float, none equal to another.
fn trailer(n: usize) -> Vec<f32> {
    (0..n).map(|i| 0.1 + i as f32).collect()
}

const TRAILERS: [(u32, usize); 7] = [(1, 1), (5, 3), (6, 3), (7, 2), (11, 5), (14, 4), (16, 7)];

#[test]
fn every_name_reads_back() {
    let mut files = scenes::all();
    files.extend(TRAILERS.map(|(t, n)| scenes::lsp_shape(t, &trailer(n))));
    files.push(scenes::one_shape_set(&["textures\\a=b.dds", "", "c"]));
    files.extend([83, 100].map(scenes::effects));
    files.push(scenes::turned(&scenes::two(100), 1, scenes::TILTED));
    files.push(all_animated());
    let known = names();
    assert_eq!(known.len(), 9 + 1 + 14 + 25 + 64 + 11 + 3 + 1 + 3 + 13);
    let one_each: std::collections::BTreeSet<_> = known.iter().collect();
    assert_eq!(one_each.len(), known.len());
    let mut seen = std::collections::BTreeSet::new();
    for b in &files {
        let (h, m) = open(b);
        for s in &m.shapes {
            for (name, value) in object_fields(&h, b, &m, s.block) {
                assert!(known.contains(&name), "{name} is not in names()");
                let a = given(&format!("{name}={value}"));
                assert_eq!(a.name, name);
                let out = put(b, s.block, &format!("{name}={value}"));
                assert!(out.unwrap() == *b, "{name}={value}");
                seen.insert(name);
            }
        }
    }
    let missing: Vec<_> = known
        .iter()
        .filter(|n| !n.starts_with("flag.") && !n.starts_with("slot") && *n != "name")
        .filter(|n| !n.starts_with("vertex_") && *n != "eye_data")
        .filter(|n| !seen.contains(*n))
        .collect();
    assert_eq!(missing, Vec::<&String>::new(), "names no fixture shows");
}

#[test]
fn every_name_changes_the_value_it_shows() {
    let mut files = TRAILERS
        .map(|(t, n)| scenes::lsp_shape(t, &trailer(n)))
        .to_vec();
    files.push(scenes::alpha_shape(0x12EC));
    files.push(scenes::one_shape_set(&[
        "a", "b", "c", "d", "e", "f", "g", "h", "i",
    ]));
    // An effect shader without a parent node, so that the shape is block 0.
    let mut n = builder::Nif::new(100);
    n.string("S");
    n.block("BSTriShape", scenes::bstri_named(0, 1, -1));
    n.block("BSEffectShaderProperty", scenes::effect("a.dds", "b.dds"));
    files.push(n.bytes());
    files.push(all_animated());
    let mut done = std::collections::BTreeSet::new();
    for b in &files {
        let (h, m) = open(b);
        let before = object_fields(&h, b, &m, 0);
        for (name, old) in &before {
            if name == "shader_type" || name.starts_with("flag.") {
                continue;
            }
            let new = match name.as_str() {
                n if n.starts_with("slot") => "textures\\new.dds".to_string(),
                "texture_wrap" => "1".into(),
                "alpha.flags" | "alpha.threshold" => "77".into(),
                "lighting_influence" | "env_map_min_lod" => "77".into(),
                "source_texture" | "greyscale_texture" => "textures\\a longer one.dds".into(),
                "rotation" => "10,20,30".into(),
                n if n.starts_with("animate.") && n.ends_with("_color") => "0:0.25/0.5/1".into(),
                n if n.starts_with("animate.") => "0:40.5,3:41.5".into(),
                _ => old
                    .split(',')
                    .enumerate()
                    .map(|(i, _)| format!("{}", 40.5 + i as f32))
                    .collect::<Vec<_>>()
                    .join(","),
            };
            let out = set(b, 0, &format!("{name}={new}"));
            let (h2, m2) = open(&out);
            let want: Vec<_> = before
                .iter()
                .map(|(n, v)| (n.clone(), if n == name { new.clone() } else { v.clone() }))
                .collect();
            assert_eq!(object_fields(&h2, &out, &m2, 0), want, "{name}");
            done.insert(name.clone());
        }
    }
    for n in names() {
        // The vertex names set thousands of values and show none: tests/vertex.rs.
        let vertex = n.starts_with("vertex_") || n == "eye_data";
        if n != "shader_type" && n != "name" && !vertex && !n.starts_with("flag.") {
            assert!(done.contains(&n), "{n} was not tried");
        }
    }
}

#[test]
fn a_value_lands_on_its_own_bytes() {
    let b = scenes::lsp_shape(1, &[1.0]);
    let (h, _) = open(&b);
    let (rel, _) = locate(&h, &b, 1, Field::SpecularStrength).unwrap();
    let out = set(&b, 0, "specular_strength=2.5");
    let at = h.offsets()[1] + rel;
    assert_eq!(out[at..at + 4], 2.5f32.to_le_bytes());
    assert!(changed(&b, &out).iter().all(|i| (at..at + 4).contains(i)));
}

#[test]
fn a_flag_is_one_bit_of_its_own_word() {
    let b = scenes::lsp_shape(0, &[]);
    let word = |b: &[u8], f| match locate(&Header::parse(b).unwrap(), b, 1, f).unwrap().1 {
        Value::U32(v) => v,
        v => panic!("{v:?}"),
    };
    let (one, two) = (word(&b, Field::Slsf1), word(&b, Field::Slsf2));
    let own = set(&b, 0, "flag.Own_Emit=on");
    assert_eq!(word(&own, Field::Slsf1), one ^ (1 << 22));
    assert_eq!(word(&own, Field::Slsf2), two);
    let pbr = set(&b, 0, "flag.truepbr=on");
    assert_eq!(word(&pbr, Field::Slsf1), one);
    assert_eq!(word(&pbr, Field::Slsf2), two ^ (1 << 23));
    let off = set(&own, 0, "flag.own_emit=off");
    assert_eq!(word(&off, Field::Slsf1), one);
}

#[test]
fn slots_count_from_1() {
    let b = scenes::one_shape_set(&["textures\\a.dds", "textures\\a_n.dds"]);
    let out = set(&b, 0, "slot2=textures\\b_n.dds");
    let (_, m) = open(&out);
    let set = &m.texsets[&1].raw.slots;
    assert_eq!(set[0], b"textures\\a.dds");
    assert_eq!(set[1], b"textures\\b_n.dds");
}

#[test]
fn a_new_type_brings_its_flags() {
    let tint = scenes::lsp_shape(5, &[0.1, 0.2, 0.3]);
    let tint = set(&tint, 0, "flag.FaceGen_RGB_Tint=on");
    let out = set(&tint, 0, "shader_type=default");
    let (h, m) = open(&out);
    let f = object_fields(&h, &out, &m, 0);
    assert!(
        f.contains(&("shader_type".into(), "Default".into())),
        "{f:?}"
    );
    assert!(f.iter().all(|(n, _)| n != "flag.FaceGen_RGB_Tint"), "{f:?}");
    let face = set(&scenes::lsp_shape(0, &[]), 0, "shader_type=4");
    let (h, m) = open(&face);
    let f = object_fields(&h, &face, &m, 0);
    assert!(
        f.contains(&("flag.Facegen_Detail_Map".into(), "on".into())),
        "{f:?}"
    );
    // The other flag word too: a leftover multi-layer parallax flag crashes an Environment Map shader (Note DJ).
    let layers = scenes::lsp_shape(11, &trailer(5));
    let layers = set(&layers, 0, "flag.Multi_Layer_Parallax=on");
    let (h, m) = open(&layers);
    let v = ops(&h, &layers, &m, 0, &given("shader_type=Environment Map")).unwrap();
    assert!(
        v.iter().any(|o| matches!(
            o,
            Op::SetBits {
                field: Field::Slsf2,
                mask: 0x0100_0000,
                value: 0,
                ..
            }
        )),
        "{v:?}"
    );
}

#[test]
fn a_type_is_a_number_or_a_name() {
    for t in ["1", "Environment Map", "environmentmap", "ENVIRONMENT MAP"] {
        assert_eq!(
            given(&format!("shader_type={t}")),
            Assignment {
                name: "shader_type".into(),
                what: nif::edit::assign::What::ShaderType(1),
            }
        );
    }
}

#[test]
fn bad_values_are_refused() {
    for t in [
        "glossiness=nan",
        "glossiness=inf",
        "glossiness=",
        "glossiness=1,2",
        "uv_scale=1",
        "specular_color=1,1",
        "alpha.threshold=256",
        "alpha.flags=65536",
        "texture_wrap=4",
        "shader_type=20",
        "shader_type=FO4 Dismemberment",
        "flag.Own_Emit=yes",
    ] {
        let e = parse(t).expect_err(t);
        assert!(
            e.text.contains(t.split('=').next().unwrap()),
            "{t}: {}",
            e.text
        );
        assert!(
            e.word.is_empty() || t.contains("FO4"),
            "{t}: the name was right"
        );
    }
    for (t, word, known) in [
        ("glosiness=1", "glosiness", "glossiness"),
        ("flag.Own_Emitt=on", "flag.Own_Emitt", "flag.Own_Emit"),
        ("slot0=x", "slot0", "slot1"),
        ("slot10=x", "slot10", "slot1"),
        ("shader_type=Envmap", "Envmap", "Environment Map"),
    ] {
        let e = parse(t).expect_err(t);
        assert_eq!(e.word, word);
        assert!(e.known.iter().any(|k| k == known), "{t}: {:?}", e.known);
    }
    assert!(parse("glossiness").unwrap_err().text.contains('='));
    assert_eq!(given("alpha.flags=0x12EC"), given("alpha.flags=4844"));
}

#[test]
fn what_is_not_there_is_named() {
    let lacks = |b: &[u8], t: &str| put(b, 0, t).unwrap_err();
    let plain = scenes::lsp_shape(0, &[]);
    let field = |n: &str| Lacks::Field(n.into());
    assert_eq!(lacks(&plain, "env_map_scale=1"), field("env_map_scale"));
    assert_eq!(lacks(&plain, "alpha.threshold=1"), Lacks::Alpha);
    assert_eq!(lacks(&plain, "slot1=x"), field("slot1"));
    let two = scenes::one_shape_set(&["a", "b"]);
    assert_eq!(lacks(&two, "slot3=x"), field("slot3"));
    let bare = scenes::alpha_shape(0);
    for t in [
        "glossiness=1",
        "flag.Own_Emit=on",
        "shader_type=1",
        "slot1=x",
        "env_map_scale=1",
    ] {
        assert_eq!(lacks(&bare, t), Lacks::Shader, "{t}");
    }
}

/// Seen in a real mesh: the alpha ref of a shape names a lighting shader.
#[test]
fn a_ref_to_the_wrong_type_shows_nothing() {
    let mut n = builder::Nif::new(100);
    let s = n.string("S");
    n.block("BSTriShape", scenes::bstri_named(s, 2, 1));
    n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    n.block("NiAlphaProperty", {
        let net = nif::net::encode_net(-1, &[], -1);
        [net.as_slice(), &[0xED, 0, 128]].concat()
    });
    let b = n.bytes();
    let names: Vec<String> = fields(&b, 0).into_iter().map(|f| f.0).collect();
    assert_eq!(names, ["translation", "rotation", "scale"]);
}

fn fields(b: &[u8], object: u32) -> Vec<(String, String)> {
    let (h, m) = open(b);
    object_fields(&h, b, &m, object)
}

fn shows(b: &[u8], object: u32, name: &str) -> Option<String> {
    fields(b, object)
        .into_iter()
        .find(|f| f.0 == name)
        .map(|f| f.1)
}

#[test]
fn an_effect_shader_takes_its_own_names_and_the_shared_ones() {
    for bsver in [83, 100] {
        let b = scenes::effects(bsver);
        let read = |b: &[u8]| nif::props::decode_effect(&Header::parse(b).unwrap(), b, 3).unwrap();
        let was = read(&b);
        let mut out = b.clone();
        for text in [
            "source_texture=textures\\another one.dds",
            "uv_offset=0.5,0.25",
            "uv_scale=2,3",
            "texture_wrap=1",
            "lighting_influence=7",
            "env_map_min_lod=8",
            "falloff_start_angle=0.9",
            "falloff_stop_angle=0.8",
            "falloff_start_opacity=0.7",
            "falloff_stop_opacity=0.6",
            "base_color=0.1,0.2,0.3,0.4",
            "base_color_scale=1.5",
            "soft_falloff_depth=9",
            "flag.Double_Sided=on",
            "flag.Own_Emit=on",
            "flag.ZBuffer_Write=off",
        ] {
            out = set(&out, 1, text);
        }
        let now = read(&out);
        let p = &now.params;
        assert_eq!((p.uv_offset, p.uv_scale), ([0.5, 0.25], [2.0, 3.0]));
        let bytes = (
            p.texture_clamp_mode,
            p.lighting_influence,
            p.env_map_min_lod,
        );
        assert_eq!(bytes, (1, 7, 8));
        assert_eq!(p.falloff, [0.9, 0.8, 0.7, 0.6]);
        assert_eq!(
            (p.base_color, p.base_color_scale),
            ([0.1, 0.2, 0.3, 0.4], 1.5)
        );
        assert_eq!(p.soft_falloff_depth, 9.0);
        assert_eq!(
            (now.slsf1, now.slsf2),
            (was.slsf1 | 1 << 22, was.slsf2 & !1 | 1 << 4)
        );
        assert_eq!(
            shows(&out, 1, "source_texture").unwrap(),
            "textures\\another one.dds"
        );
        assert_eq!(now.greyscale, was.greyscale);
        // The other shape of the same shader shows it, the one with a lighting shader doesn't.
        assert_eq!(shows(&out, 2, "base_color_scale").as_deref(), Some("1.5"));
        assert_eq!(shows(&out, 4, "base_color_scale"), None);
    }
}

#[test]
fn a_shader_of_the_other_kind_lacks_it() {
    let b = scenes::effects(100);
    let lacks = |object, text: &str| put(&b, object, text).unwrap_err();
    for text in [
        "glossiness=5",
        "shader_type=1",
        "slot1=a.dds",
        "env_map_scale=1",
    ] {
        let name = text.split('=').next().unwrap().to_string();
        assert_eq!(lacks(1, text), Lacks::Field(name), "{text}");
    }
    assert_eq!(
        lacks(4, "base_color=1,1,1,1"),
        Lacks::Field("base_color".into())
    );
    assert_eq!(lacks(1, "alpha.flags=1"), Lacks::Alpha);
    // A shape without any shader, and a node.
    let bare = scenes::managed_clip_and_bare_shape();
    let e = |text: &str| put(&bare, 12, text).unwrap_err();
    assert_eq!(
        (e("base_color_scale=1"), e("glossiness=1")),
        (Lacks::Shader, Lacks::Shader)
    );
    assert_eq!(lacks(0, "glossiness=1"), Lacks::Field("glossiness".into()));
    assert_eq!(
        lacks(0, "flag.Own_Emit=on"),
        Lacks::Field("flag.Own_Emit".into())
    );
    assert_eq!(lacks(3, "scale=1"), Lacks::Field("scale".into()));
}

#[test]
fn shapes_and_nodes_have_a_transform() {
    for bsver in [83, 100] {
        let b = scenes::two(bsver);
        for object in [0, 1] {
            assert_eq!(shows(&b, object, "translation").as_deref(), Some("0,0,0"));
            assert_eq!(shows(&b, object, "rotation").as_deref(), Some("0,0,0"));
            assert_eq!(shows(&b, object, "scale").as_deref(), Some("1"));
            let out = set(&b, object, "translation=1.5,-2,3");
            let out = set(&out, object, "scale=0.5");
            let out = set(&out, object, "rotation=0,0,90");
            let h = Header::parse(&out).unwrap();
            let at = h.offsets[object as usize] + 16;
            let f: Vec<f32> = out[at..at + 52]
                .chunks(4)
                .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
                .collect();
            // Row by row, as NifSkope shows it: a turn about z.
            let want = [
                1.5, -2.0, 3.0, 0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.5,
            ];
            assert_eq!(f, want);
            assert_eq!(shows(&out, object, "rotation").as_deref(), Some("0,0,90"));
            // Nothing else moved.
            assert!(changed(&b, &out).iter().all(|i| (at..at + 52).contains(i)));
        }
    }
}

fn product(a: [f32; 9], b: [f32; 9]) -> [f32; 9] {
    std::array::from_fn(|i| (0..3).map(|k| a[i / 3 * 3 + k] * b[k * 3 + i % 3]).sum())
}

/// The matrix of shape 1 after `rotation=<text>`.
fn matrix(text: &str) -> [f32; 9] {
    let out = put(
        &scenes::turned(&scenes::two(100), 1, scenes::TILTED),
        1,
        &format!("rotation={text}"),
    );
    let out = out.unwrap();
    let at = Header::parse(&out).unwrap().offsets[1] + 28;
    std::array::from_fn(|i| f32::from_le_bytes(out[at + 4 * i..][..4].try_into().unwrap()))
}

fn near(a: [f32; 9], b: [f32; 9]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 2e-6)
}

/// Every matrix must come back from the angles that are shown for it, NifSkope's way round.
#[test]
fn a_rotation_comes_back_from_its_angles() {
    assert!(near(matrix("10,20,30"), scenes::TILTED));
    // About x, y and z, by a quarter.
    let x = [1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0];
    let y = [0.0, 0.0, 1.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0];
    let z = [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    assert_eq!(
        (matrix("90,0,0"), matrix("0,90,0"), matrix("0,0,90")),
        (x, y, z)
    );
    // All 24 quarter turns, and each a little off.
    let mut all = vec![[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]];
    let mut i = 0;
    while i < all.len() {
        for t in [x, y, z] {
            // No -0, which would count as another one.
            let m = product(all[i], t).map(|v| v + 0.0);
            if !all.contains(&m) {
                all.push(m);
            }
        }
        i += 1;
    }
    assert_eq!(all.len(), 24);
    let off = matrix("0.01,0.02,0.03");
    let slightly: Vec<_> = all.iter().map(|m| product(*m, off)).collect();
    // One step below 1, where NifSkope still takes the arc tangent of nothing.
    let pole = [0.0, 0.0, 0.99999994, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    for m in all
        .into_iter()
        .chain(slightly)
        .chain([scenes::TILTED, pole])
    {
        let b = scenes::turned(&scenes::two(100), 1, m);
        let text = shows(&b, 1, "rotation").unwrap_or_else(|| panic!("{m:?}"));
        assert!(
            near(matrix(&text), m),
            "{m:?} as {text}: {:?}",
            matrix(&text)
        );
        // Given as shown it changes no bit.
        assert!(put(&b, 1, &format!("rotation={text}")).unwrap() == b);
    }
}

/// Rounding noise beside a quarter turn about y must not turn the angles by a quarter as well.
#[test]
fn a_noisy_quarter_turn_keeps_its_direction() {
    for noise in [1e-5, -1e-5, 1e-4, 3e-6] {
        for m in [
            [0.0, 0.0, 1.0, 0.0, 1.0, noise, -1.0, 0.0, 0.0],
            [0.0, 0.0, -1.0, 0.0, 1.0, noise, 1.0, 0.0, 0.0],
            [0.0, -noise, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, noise],
        ] {
            let b = scenes::turned(&scenes::two(100), 1, m);
            let text = shows(&b, 1, "rotation").unwrap();
            let back = matrix(&text);
            let off = m
                .iter()
                .zip(back)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            assert!(off <= 2.0 * noise.abs(), "{m:?} as {text}: {back:?}");
        }
    }
}

/// A block that can't be read fails, whichever value of it is asked for.
#[test]
fn a_turn_of_an_unreadable_block_is_no_lack() {
    let b = scenes::two(100);
    let mut d = NifDoc::open(&b).unwrap();
    let longer = [d.block(1), &[0]].concat();
    d.set_block(1, longer);
    let b = d.bytes();
    let (h, m) = open(&b);
    for text in ["rotation=0,0,90", "scale=2"] {
        assert!(
            matches!(step(&h, &b, &m, 1, &given(text)), Ok(Step::Values(1, _))),
            "{text}"
        );
    }
}

#[test]
fn what_is_no_rotation_is_not_shown_as_one() {
    let two = scenes::two(100);
    for m in [
        [2.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        // mirrored, skewed, nothing, no number
        [-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        [1.0, 0.1, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        [0.0; 9],
        [f32::NAN; 9],
    ] {
        let b = scenes::turned(&two, 1, m);
        assert_eq!(shows(&b, 1, "rotation"), None, "{m:?}");
        assert_eq!(shows(&b, 1, "scale").as_deref(), Some("1"));
        // It can be replaced.
        assert!(set(&b, 1, "rotation=0,0,0") == two);
    }
}

#[test]
fn new_values_are_checked_before_a_file_is_read() {
    let bad = |text: &str| parse(text).unwrap_err().text;
    for text in [
        "translation=1,2",
        "translation=1,2,x",
        "rotation=1,2,NaN",
        "scale=1,2",
        "scale=inf",
        "base_color=1,1,1",
        "lighting_influence=256",
        "env_map_min_lod=1.5",
        "name=",
    ] {
        let name = text.split('=').next().unwrap();
        assert!(
            bad(text).contains(&format!("{name} takes")),
            "{text}: {}",
            bad(text)
        );
    }
    assert_eq!(given("NAME= Two words").name, "name");
}

#[test]
fn vertex_names_take_bytes_sides_or_a_number() {
    use nif::edit::assign::What;
    use nif::edit::vertex::{Channel, Eye};
    let what = |s: &str| parse(s).map(|a| a.what).map_err(|e| e.text);
    let is = |s: &str, c: Channel| assert_eq!(what(s), Ok(What::Vertex(c)), "{s}");
    is("vertex_color=255, 0,7", Channel::Color([255, 0, 7]));
    is("Vertex_Alpha=128", Channel::Alpha(128));
    is("eye_data=Sides", Channel::Eye(Eye::Sides));
    is("eye_data=0.25", Channel::Eye(Eye::All(0.25)));
    for bad in [
        "vertex_color=1,2",
        "vertex_color=1,2,3,4",
        "vertex_color=1,2,256",
        "vertex_color=0.5,0.5,0.5",
        "vertex_alpha=",
        "vertex_alpha=-1",
        "eye_data=left",
        "eye_data=nan",
    ] {
        assert!(what(bad).unwrap_err().contains(" takes "), "{bad}");
    }
}

/// "S" (0) -> BSLSP (1) and NiAlphaProperty (2), below the root node (3).
fn rooted() -> Vec<u8> {
    let mut n = builder::Nif::new(100);
    let (root, s) = (n.string("Root"), n.string("S"));
    n.block("BSTriShape", scenes::bstri_named(s, 1, 2));
    n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    let alpha = builder::W::default().raw(&nif::net::encode_net(-1, &[], -1));
    n.block("NiAlphaProperty", alpha.u16(4844).u8(128).0);
    n.block("NiNode", scenes::node(root, &[], &[0]));
    n.roots = vec![3];
    n.bytes()
}

const ANIMATED: [&str; 13] = [
    "refraction_strength",
    "env_map_scale",
    "glossiness",
    "specular_strength",
    "emissive_multiple",
    "shader_alpha",
    "uv_offset.u",
    "uv_scale.u",
    "uv_offset.v",
    "uv_scale.v",
    "specular_color",
    "emissive_color",
    "alpha.threshold",
];

fn line(name: &str) -> String {
    match name.ends_with("_color") {
        true => format!("animate.{name}=0:1/0/0.5,1.5:0/1/0"),
        false => format!("animate.{name}=0:0.5,1:2,2:0.5"),
    }
}

fn all_animated() -> Vec<u8> {
    ANIMATED.iter().fold(rooted(), |b, n| set(&b, 0, &line(n)))
}

#[test]
fn a_new_animation_is_a_looping_controller_and_is_shown_as_it_was_given() {
    for name in ANIMATED {
        let text = line(name);
        let b = set(&rooted(), 0, &text);
        let (_, m) = open(&b);
        let [c] = m.ctrls.values().collect::<Vec<_>>()[..] else {
            panic!("{name}");
        };
        let end = if name.ends_with("_color") { 1.5 } else { 2.0 };
        assert_eq!(
            (c.flags, c.start, c.stop, c.frequency),
            (0x48, 0.0, end, 1.0)
        );
        let (field, value) = text.split_once('=').unwrap();
        assert_eq!(shows(&b, 0, field).as_deref(), Some(value), "{name}");
        assert!(put(&b, 0, &text).unwrap() == b, "{name} again");
        let none = set(&b, 0, &format!("animate.{name}=none"));
        let (_, m) = open(&none);
        let of = |p: &nif::model::PropModel| p.ctrls.len();
        let left: usize = m.lighting.values().map(|l| of(&l.prop)).sum::<usize>()
            + m.alphas.values().map(|a| of(&a.prop)).sum::<usize>();
        assert_eq!((left, shows(&none, 0, field)), (0, None), "{name}");
        assert!(put(&none, 0, &format!("animate.{name}=none")).unwrap() == none);
    }
}

#[test]
fn keys_replace_those_of_the_controller_that_is_there() {
    let b = set(&rooted(), 0, "animate.emissive_multiple=0:1,1:2");
    let now = set(&b, 0, "animate.emissive_multiple=0.5:3,4:5,6:1");
    let (_, m) = open(&now);
    let [c] = m.ctrls.values().collect::<Vec<_>>()[..] else {
        panic!("one controller");
    };
    // The times of the controller go with the keys: else the game would cut them off.
    assert_eq!((c.start, c.stop), (0.5, 6.0));
    let shown = shows(&now, 0, "animate.emissive_multiple");
    assert_eq!(shown.as_deref(), Some("0.5:3,4:5,6:1"));
}

/// Keys with tangents print as times and values, and those given back change nothing.
#[test]
fn a_curve_that_is_shown_stays_as_it_is() {
    let b = scenes::keyed_pair(scenes::Share::No, [2, 2]);
    let shown = shows(&b, 0, "animate.emissive_multiple").expect("shown");
    assert!(put(&b, 0, &format!("animate.emissive_multiple={shown}")).unwrap() == b);
}

#[test]
fn what_is_no_animation_is_refused_in_the_editor_s_words() {
    let why = |t: &str| parse(t).unwrap_err().text;
    assert!(why("animate.scale=0:1").contains("no such field"));
    assert!(why("animate.glossiness=1:1,0:2").contains("Key times must not decrease"));
    assert!(why("animate.glossiness=0:inf").contains("finite"));
    for bad in ["", "1", "0:1,", "0:1/2/3", "a:1"] {
        let t = format!("animate.glossiness={bad}");
        assert!(why(&t).contains("seconds:number"), "{t}: {}", why(&t));
    }
    assert!(why("animate.emissive_color=0:1").contains("r/g/b"));
    // An effect shader's values are not the editor's to animate.
    let e = scenes::effects(100);
    assert_eq!(
        put(&e, 1, "animate.glossiness=0:1"),
        Err(Lacks::Field("lighting shader".into()))
    );
}

/// Seen in real meshes: keys written into the controller's own interpolator, which the clip never plays.
#[test]
fn a_value_that_a_clip_drives_is_not_animated_beside_it() {
    let b = scenes::managed_clip();
    let shape = open(&b).1.shapes[0].block;
    let want = Lacks::Managed("animate.emissive_multiple".into());
    assert_eq!(put(&b, shape, &line("emissive_multiple")), Err(want));
    assert_eq!(shows(&b, shape, "animate.emissive_multiple"), None);
}

/// `rooted` with two controllers of the emissive multiple; the second plays.
fn twice_animated() -> Vec<u8> {
    let b = set(&rooted(), 0, "animate.emissive_multiple=0:1,1:2");
    let (_, m) = open(&b);
    let c = m.ctrls.values().next().expect("one");
    let add = Op::AddController {
        at: anchor_role(&m, Some(0), Role::Shader).expect("a shader"),
        class: c.class.to_string(),
        var: c.var,
        keys: keys_of(&b, &m, c.block, None).expect("keys"),
        flags: 0x48,
        freq: 1.0,
        start: 0.0,
        stop: 1.0,
    };
    apply(&b, &[add]).unwrap().bytes
}

fn chain(b: &[u8]) -> Vec<u32> {
    let (_, m) = open(b);
    let l = m.lighting.values().next().expect("a shader");
    l.prop.ctrls.clone()
}

#[test]
fn of_several_controllers_the_last_gets_the_keys_and_none_takes_all() {
    let b = twice_animated();
    let [first, last] = chain(&b)[..] else {
        panic!("two");
    };
    let now = set(&b, 0, "animate.emissive_multiple=0:5,1:6");
    let (_, m) = open(&now);
    let value = |c| match keys_of(&now, &m, c, None).unwrap() {
        KeyData::Float(g) => g.keys[0].value,
        k => panic!("{k:?}"),
    };
    assert_eq!((value(first), value(last)), (1.0, 5.0));
    let none = set(&b, 0, "animate.emissive_multiple=none");
    assert_eq!(chain(&none), Vec::<u32>::new());
}

/// `rooted`'s controller with `flags`, `frequency` and a stop time of `stop`.
fn altered(flags: u16, frequency: f32, stop: f32) -> Vec<u8> {
    let b = set(&rooted(), 0, "animate.emissive_multiple=0:1,2:2");
    let mut d = NifDoc::open(&b).unwrap();
    let c = chain(&b)[0];
    d.patch(c, 4, &flags.to_le_bytes()).unwrap();
    d.patch(c, 6, &frequency.to_le_bytes()).unwrap();
    d.patch(c, 18, &stop.to_le_bytes()).unwrap();
    d.bytes()
}

fn kept(b: &[u8], text: &str) -> Vec<String> {
    let (h, m) = open(b);
    animation_notes(&h, b, &m, 0, &given(text))
}

/// What a line says must come true, or be said not to.
#[test]
fn what_a_controller_keeps_is_told_and_one_that_is_off_is_switched_on() {
    let line = "animate.emissive_multiple=0:1,2:2";
    assert_eq!(kept(&altered(0x48, 1.0, 2.0), line), Vec::<String>::new());
    let slow = altered(0x4C, 4.0, 2.0);
    let said = kept(&slow, line).join("\n");
    assert!(
        said.contains("frequency of 4") && said.contains("plays once"),
        "{said}"
    );
    assert!(put(&slow, 0, line).unwrap() == slow, "nothing to change");
    let said = kept(&altered(0x4A, 1.0, 0.5), line).join("\n");
    assert!(
        said.contains("there and back") && said.contains("cut off"),
        "{said}"
    );
    // Off, and cut off: the line that would play is not there.
    let off = altered(0x40, 1.0, 0.5);
    assert_eq!(shows(&off, 0, "animate.emissive_multiple"), None);
    assert!(kept(&off, line).join("\n").contains("switched off"));
    let on = set(&off, 0, line);
    let (_, m) = open(&on);
    let c = &m.ctrls[&chain(&on)[0]];
    assert_eq!((c.flags, c.start, c.stop), (0x48, 0.0, 2.0));
    assert_eq!(
        shows(&on, 0, "animate.emissive_multiple").as_deref(),
        Some("0:1,2:2")
    );
}
