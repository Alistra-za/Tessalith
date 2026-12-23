//! Names and values of scripted edits (Note KB).
mod builder;
use builder::scenes;
use nif::edit::assign::{names, ops, parse, shape_fields, Assignment, Lacks};
use nif::edit::{apply, Op, Outcome};
use nif::fields::{locate, Field, Value};
use nif::header::Header;
use nif::model::{read_model, NifModel};

fn open(b: &[u8]) -> (Header, NifModel) {
    (Header::parse(b).unwrap(), read_model(b).unwrap())
}

fn given(text: &str) -> Assignment {
    parse(text).unwrap_or_else(|e| panic!("{text}: {}", e.text))
}

/// `text` set on `shape`: the file afterwards.
fn set(b: &[u8], shape: u32, text: &str) -> Vec<u8> {
    let (h, m) = open(b);
    let ops = ops(&h, b, &m, shape, &given(text)).unwrap();
    assert!(!ops.is_empty(), "{text} changes nothing");
    let r = apply(b, &ops).unwrap();
    assert!(
        r.outcomes.iter().all(|o| *o == Outcome::Applied),
        "{:?}",
        r.outcomes
    );
    r.bytes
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
    let known = names();
    assert_eq!(known.len(), 9 + 1 + 14 + 25 + 64);
    let mut seen = std::collections::BTreeSet::new();
    for b in &files {
        let (h, m) = open(b);
        for s in &m.shapes {
            for (name, value) in shape_fields(&h, b, &m, s.block) {
                assert!(known.contains(&name), "{name} is not in names()");
                let a = given(&format!("{name}={value}"));
                assert_eq!(a.name, name);
                assert_eq!(ops(&h, b, &m, s.block, &a), Ok(vec![]), "{name}={value}");
                seen.insert(name);
            }
        }
    }
    let missing: Vec<_> = known
        .iter()
        .filter(|n| !n.starts_with("flag.") && !n.starts_with("slot") && !seen.contains(*n))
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
    let mut done = std::collections::BTreeSet::new();
    for b in &files {
        let (h, m) = open(b);
        let before = shape_fields(&h, b, &m, 0);
        for (name, old) in &before {
            if name == "shader_type" || name.starts_with("flag.") {
                continue;
            }
            let new = match name.as_str() {
                n if n.starts_with("slot") => "textures\\new.dds".to_string(),
                "texture_wrap" => "1".into(),
                "alpha.flags" | "alpha.threshold" => "77".into(),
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
            assert_eq!(shape_fields(&h2, &out, &m2, 0), want, "{name}");
            done.insert(name.clone());
        }
    }
    for n in names() {
        if n != "shader_type" && !n.starts_with("flag.") {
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
    let f = shape_fields(&h, &out, &m, 0);
    assert!(
        f.contains(&("shader_type".into(), "Default".into())),
        "{f:?}"
    );
    assert!(f.iter().all(|(n, _)| n != "flag.FaceGen_RGB_Tint"), "{f:?}");
    let face = set(&scenes::lsp_shape(0, &[]), 0, "shader_type=4");
    let (h, m) = open(&face);
    let f = shape_fields(&h, &face, &m, 0);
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
    let lacks = |b: &[u8], t: &str| {
        let (h, m) = open(b);
        ops(&h, b, &m, 0, &given(t)).unwrap_err()
    };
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
    let (h, m) = open(&b);
    assert_eq!(shape_fields(&h, &b, &m, 0), []);
}
