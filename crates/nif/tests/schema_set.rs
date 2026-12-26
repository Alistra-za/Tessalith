//! One value of a block set by its path (Note KD).
mod builder;
use builder::{scenes, Nif, W};
use nif::header::Header;
use nif::schema::{read, set, text, Node, SetError, Value};
use nif::write::NifDoc;

fn one(kind: &str, bsver: u32, body: Vec<u8>) -> Vec<u8> {
    let mut n = Nif::new(bsver);
    n.string("first");
    n.string("second");
    n.block(kind, body);
    n.bytes()
}

/// Two vertices with a position and a half-float UV, no triangles.
fn vertices() -> Vec<u8> {
    let w = scenes::avobj(scenes::net(0))
        .fs(&[0.0; 4])
        .i32(-1)
        .i32(-1)
        .i32(-1);
    let w = w.u64(5 | 3 << 44).u16(0).u16(2).u32(40);
    let w = w.fs(&[1.0, 2.0, 3.0, 0.0]).u16(0x3C00).u16(0x3800);
    let w = w.fs(&[4.0, 5.0, 6.0, 0.0]).u16(0).u16(0xBC00);
    w.u32(0).0
}

/// `scenes::all()` and what it lacks: an effect shader, vertices, a body, a palette of two, bits that are no number.
fn files() -> Vec<Vec<u8>> {
    let mut v = scenes::all();
    v.push(one(
        "BSEffectShaderProperty",
        100,
        scenes::effect("a.dds", ""),
    ));
    v.push(one("BSTriShape", 100, vertices()));
    v.push(one(
        "bhkRigidBody",
        100,
        scenes::blank("bhkRigidBody", &[], None),
    ));
    let two = W::default()
        .i32(-1)
        .u32(2)
        .sized("A")
        .i32(0)
        .sized("")
        .i32(-1);
    v.push(one("NiDefaultAVObjectPalette", 100, two.0));
    let odd = W::default().i32(1).u32(0x7FC0_0001).0;
    v.push(one("NiFloatExtraData", 100, odd));
    v.push(one("NiFloatExtraData", 83, W::default().i32(-1).f(-0.0).0));
    v.push(scenes::two(83));
    v
}

/// nif.xml has an older Havok's list, which calls the fixed bodies of every static thing "box stabilized".
#[test]
fn motion_types_have_the_engines_names() {
    let file = one(
        "bhkRigidBody",
        100,
        scenes::blank("bhkRigidBody", &[], None),
    );
    let mut d = NifDoc::open(&file).unwrap();
    let mut given = |name: &str, value: &str| {
        let all = nif::schema::leaves(&[], &fields(&d, 0));
        let path = all.iter().map(|l| &l.0).find(|p| p.ends_with(name));
        let path = path.unwrap().clone();
        set(&mut d, 0, &path, value).map_err(|e| e.to_string())?;
        let all = nif::schema::leaves(&[], &fields(&d, 0));
        Ok::<_, String>(all.into_iter().find(|l| l.0 == path).unwrap().1)
    };
    let motion = [
        "0 (INVALID)",
        "1 (DYNAMIC)",
        "2 (SPHERE_INERTIA)",
        "3 (BOX_INERTIA)",
        "4 (KEYFRAMED)",
        "5 (FIXED)",
        "6 (THIN_BOX_INERTIA)",
        "7 (CHARACTER)",
        "8",
        "9",
    ];
    let quality = [
        "0 (FIXED)",
        "1 (KEYFRAMED)",
        "2",
        "3",
        "4 (MOVING)",
        "5",
        "9",
    ];
    for (name, all) in [("Motion System", &motion[..]), ("Quality Type", &quality)] {
        for want in all {
            let (n, _) = want.split_once(" (").unwrap_or((want, ""));
            assert_eq!(given(name, n).as_deref(), Ok(*want), "{name}");
        }
    }
    assert_eq!(given("Motion System", "keyframed").unwrap(), motion[4]);
    // What an older `dump` printed counts by its number; the old name alone is no name.
    assert_eq!(
        given("Motion System", "7 (MO_SYS_FIXED)").unwrap(),
        motion[7]
    );
    assert!(given("Motion System", "MO_SYS_FIXED").is_err());
}

fn fields(d: &NifDoc, block: u32) -> Vec<Node> {
    let b = d.bytes();
    read(&Header::parse(&b).unwrap(), &b, block as usize, usize::MAX).unwrap()
}

/// `(path, value)` of everything that is no struct and no array, parts of bit fields too.
fn leaves(v: &[Node], up: &str, out: &mut Vec<(String, Value)>) {
    for (i, n) in v.iter().enumerate() {
        let path = match (n.name, up) {
            ("", _) => format!("{up}[{i}]"),
            (name, "") => name.to_string(),
            (name, up) => format!("{up}.{name}"),
        };
        match &n.value {
            Value::Struct(v) | Value::Array { items: v, .. } => leaves(v, &path, out),
            Value::Bitfield { members, .. } => {
                out.extend(
                    members
                        .iter()
                        .map(|(n, v)| (format!("{path}.{n}"), v.clone())),
                );
            }
            v => out.push((path, v.clone())),
        }
    }
}

fn all(d: &NifDoc, block: u32) -> Vec<(String, Value)> {
    let mut v = vec![];
    leaves(&fields(d, block), "", &mut v);
    v
}

fn node(value: Value) -> Node {
    Node {
        name: "",
        ty: "",
        at: 0,
        len: 0,
        value,
    }
}

#[test]
fn a_value_given_as_it_is_printed_changes_nothing() {
    let mut n = 0;
    for b in files() {
        let mut d = NifDoc::open(&b).unwrap();
        for block in 0..d.len() {
            for (path, value) in all(&d, block) {
                let Some(t) = text(d.strings(), &node(value.clone())) else {
                    continue;
                };
                match set(&mut d, block, &path, &t) {
                    Ok(changed) => assert!(!changed, "{path}={t}"),
                    Err(SetError::Link) => assert!(matches!(value, Value::Ref { .. })),
                    Err(e) => panic!("{path}={t}: {e}"),
                }
                n += 1;
            }
        }
        assert!(d.bytes() == b);
    }
    assert!(n > 2000, "{n}");
}

#[test]
fn another_value_changes_that_one_or_nothing() {
    let (mut done, mut refused) = (0, 0);
    for b in files() {
        for block in 0..NifDoc::open(&b).unwrap().len() {
            let before = all(&NifDoc::open(&b).unwrap(), block);
            for (i, (path, value)) in before.iter().enumerate() {
                let new = match value {
                    Value::Ref { .. } => "0",
                    Value::Str(_) | Value::Bytes(_) => "a new text",
                    Value::Named { raw: 1, .. } => "0",
                    v if text(&[], &node(v.clone())).as_deref() == Some("1") => "0",
                    _ => "1",
                };
                let mut d = NifDoc::open(&b).unwrap();
                match set(&mut d, block, path, new) {
                    Err(_) => {
                        assert!(d.bytes() == b, "{path}");
                        refused += 1;
                    }
                    Ok(changed) => {
                        assert!(changed, "{path}={new}");
                        let after = all(&d, block);
                        assert_eq!(after.len(), before.len(), "{path}");
                        for (k, (a, b)) in after.iter().zip(&before).enumerate() {
                            // The length of the text goes with it.
                            let own = k == i || (matches!(value, Value::Bytes(_)) && k + 1 == i);
                            assert!(
                                own != (format!("{a:?}") == format!("{b:?}")),
                                "{path}: {a:?}"
                            );
                        }
                        done += 1;
                    }
                }
            }
        }
    }
    assert!(done > 1000 && refused > 500, "{done} {refused}");
}

fn value(d: &NifDoc, path: &str) -> String {
    let v = all(d, 0);
    let v = v
        .iter()
        .find(|x| x.0 == path)
        .unwrap_or_else(|| panic!("no {path} in {v:?}"));
    text(d.strings(), &node(v.1.clone())).unwrap_or_default()
}

#[test]
fn each_kind_of_value_is_taken() {
    let b = one(
        "BSEffectShaderProperty",
        100,
        scenes::effect("a.dds", "g.dds"),
    );
    let mut d = NifDoc::open(&b).unwrap();
    let long = "textures\\".repeat(30) + "b.dds";
    for (path, new, field, now) in [
        ("name", "second", "Name", "second"),
        ("Name", "A new name", "Name", "A new name"),
        ("source texture", &*long, "Source Texture.Value", &*long),
        // Behind the longer text.
        ("BASE_COLOR_SCALE", "2.5", "Base Color Scale", "2.5"),
        ("Greyscale_Texture.Value", "", "Greyscale Texture.Value", ""),
        ("Source Texture", "x", "Source Texture.Value", "x"),
        ("Base Color", "0.5, 0.25,1,0", "Base Color.g", "0.25"),
        ("uv offset.v", "-1e-3", "UV Offset.v", "-0.001"),
        ("LightingInfluence", "0x10", "Lighting Influence", "16"),
        (
            "Shader Flags 2",
            "17",
            "Shader Flags 2",
            "17 (ZBuffer_Write, Double_Sided)",
        ),
        (
            "Shader Flags 2",
            "33 (ZBuffer_Write, Vertex_Colors)",
            "Shader Flags 2",
            "33 (ZBuffer_Write, Vertex_Colors)",
        ),
        (
            "Texture Clamp Mode",
            "0",
            "Texture Clamp Mode",
            "0 (CLAMP_S_CLAMP_T)",
        ),
        (
            "Texture Clamp Mode",
            "wrap_s_wrap_t",
            "Texture Clamp Mode",
            "3 (WRAP_S_WRAP_T)",
        ),
    ] {
        assert_eq!(set(&mut d, 0, path, new), Ok(true), "{path}={new}");
        assert_eq!(value(&d, field), now, "{path}={new}");
        assert_eq!(set(&mut d, 0, path, new), Ok(false), "{path}={new}");
    }
    assert_eq!(value(&d, "Base Color.r"), "0.5");
    // One new string, and the old ones where they were.
    let s: Vec<&[u8]> = d.strings().iter().map(Vec::as_slice).collect();
    assert_eq!(s, [&b"first"[..], b"second", b"A new name"]);
    // A text keeps its spaces.
    assert_eq!(set(&mut d, 0, "Name", " A new name"), Ok(true));
    assert_eq!(value(&d, "Name"), " A new name");
}

#[test]
fn parts_and_elements_are_named_too() {
    let alpha = scenes::net(0).u16(0xED).u8(128).0;
    let b = one("NiAlphaProperty", 100, alpha);
    let mut d = NifDoc::open(&b).unwrap();
    assert_eq!(set(&mut d, 0, "Flags.Alpha Blend", "0"), Ok(true));
    assert_eq!(value(&d, "Threshold"), "128");
    let raw = |d: &NifDoc| match &fields(d, 0)
        .iter()
        .find(|n| n.name == "Flags")
        .unwrap()
        .value
    {
        Value::Bitfield { raw, .. } => *raw,
        v => panic!("{v:?}"),
    };
    assert_eq!(raw(&d), 0xEC);
    // One bit has no room for 2, and four have none for 16.
    for (path, v) in [
        ("Flags.Alpha Blend", "2"),
        ("Flags.Source Blend Mode", "16"),
    ] {
        assert!(
            matches!(set(&mut d, 0, path, v), Err(SetError::Value(_))),
            "{path}"
        );
    }
    assert_eq!(set(&mut d, 0, "Flags", "237"), Ok(true));
    assert_eq!(raw(&d), 0xED);

    let b = one("BSShaderTextureSet", 100, scenes::texset(&["a", "b", "c"]));
    let mut d = NifDoc::open(&b).unwrap();
    assert_eq!(set(&mut d, 0, "Textures[1]", "longer"), Ok(true));
    let got = [
        "Textures[0].Value",
        "Textures[1].Value",
        "Textures[2].Value",
    ]
    .map(|p| value(&d, p));
    assert_eq!(got, ["a", "longer", "c"]);
    let b = one("BSTriShape", 100, vertices());
    let mut d = NifDoc::open(&b).unwrap();
    assert_eq!(set(&mut d, 0, "Vertex Data[1].UV", "0.5,-2"), Ok(true));
    assert_eq!(value(&d, "Vertex Data[1].UV.v"), "-2");
    assert_eq!(value(&d, "Vertex Data[0].UV.u"), "1");
}

fn no(kind: &str, body: Vec<u8>, path: &str, v: &str) -> SetError {
    let b = one(kind, 100, body);
    let mut d = NifDoc::open(&b).unwrap();
    let e = set(&mut d, 0, path, v).unwrap_err();
    assert!(d.bytes() == b, "{path}");
    e
}

#[test]
fn a_value_the_layout_depends_on_is_refused() {
    let bare = || scenes::bstri(-1, -1);
    let part = |f: &str| no("BSTriShape", vertices(), f, "1");
    for f in [
        "Vertex Desc",
        "Vertex Desc.Vertex Data Size",
        "Data Size",
        "Num Vertices",
    ] {
        assert_eq!(part(f), SetError::Layout, "{f}");
    }
    // The size check alone can't see these.
    assert_eq!(
        no("BSTriShape", bare(), "Vertex Desc", "1"),
        SetError::Layout
    );
    let particles = scenes::blank("NiParticleSystem", &[], None);
    assert_eq!(
        no("NiParticleSystem", particles, "Vertex Desc", "1"),
        SetError::Layout
    );
    assert_eq!(
        no(
            "BSLightingShaderProperty",
            scenes::lsp(0, -1),
            "Shader Type",
            "2"
        ),
        SetError::Layout
    );
    let geo = || scenes::blank("NiTriShapeData", &[], None);
    for (f, v) in [
        ("Has Normals", "1"),
        ("BS Data Flags", "1"),
        ("Num Vertices", "1"),
    ] {
        assert_eq!(no("NiTriShapeData", geo(), f, v), SetError::Layout, "{f}");
    }
    assert_eq!(
        no("NiNode", scenes::node(0, &[], &[-1]), "Num Children", "0"),
        SetError::Layout
    );
    let e = scenes::effect("a.dds", "");
    assert_eq!(
        no("BSEffectShaderProperty", e, "Source Texture.Length", "4"),
        SetError::Layout
    );
}

#[test]
fn what_is_no_single_value_is_refused() {
    let fx = || scenes::effect("a.dds", "");
    let kind = "BSEffectShaderProperty";
    assert_eq!(no(kind, fx(), "Controller", "0"), SetError::Link);
    assert_eq!(
        no("BSTriShape", vertices(), "Vertex Data", "1"),
        SetError::Many
    );
    let palette = || W::default().i32(-1).u32(1).sized("A").i32(0).0;
    assert_eq!(
        no("NiDefaultAVObjectPalette", palette(), "Objs[0]", "1"),
        SetError::Many
    );
    // A size beside its three bytes: they are set one by one.
    let bytes = || W::default().i32(0).u32(3).u8(1).u8(2).u8(3).0;
    let e = no("NiBinaryExtraData", bytes(), "Binary Data", "3,1,2,4");
    assert_eq!(e, SetError::Many);
    for (path, bad) in [
        ("Base Color Scale", "NaN"),
        ("Base Color Scale", "inf"),
        ("Base Color Scale", "1e39"),
        ("Base Color Scale", ""),
        ("Base Color", "1,2,3"),
        ("Base Color", "1,2,3,x"),
        ("Lighting Influence", "256"),
        ("Lighting Influence", "-1"),
        ("Shader Flags 1", "Specular"),
        ("Shader Flags 1", "33 (Specular"),
        ("Texture Clamp Mode", "no such mode"),
        ("Name", "\u{4e00}"),
        ("Source Texture", "\u{4e00}"),
    ] {
        let e = no(kind, fx(), path, bad);
        assert!(matches!(e, SetError::Value(_)), "{path}={bad}: {e:?}");
    }
    let half = no("BSTriShape", vertices(), "Vertex Data[0].UV.u", "100000");
    assert!(matches!(half, SetError::Value(_)));
}

#[test]
fn a_wrong_path_gives_the_names_there_are() {
    let b = one("BSEffectShaderProperty", 100, scenes::effect("a.dds", ""));
    let mut d = NifDoc::open(&b).unwrap();
    let mut at = |path: &str| match set(&mut d, 0, path, "1").unwrap_err() {
        SetError::Path(p) => (p.at, p.known),
        e => panic!("{path}: {e:?}"),
    };
    let (what, known) = at("Base Colour");
    assert_eq!(what, "Base Colour");
    assert!(known.contains(&"Base Color".to_string()));
    let (what, known) = at("Base Color.x");
    assert_eq!(
        (&*what, known.join(" ")),
        ("Base Color.x", "r g b a".to_string())
    );
    for bad in [
        "",
        ".",
        "Name.x",
        "Name[0]",
        "Base Color[0]",
        "Extra Data List[0]",
        "Base Color[",
        "[0]",
    ] {
        at(bad);
    }
    assert_eq!(set(&mut d, 1, "Name", "x"), Err(SetError::NoBlock(1)));
    let b = one("SomethingElse", 100, vec![1]);
    let mut d = NifDoc::open(&b).unwrap();
    assert!(matches!(set(&mut d, 0, "Name", "x"), Err(SetError::Raw(_))));
}

/// A bool that is neither 0 nor 1 stays as it is, and takes words.
#[test]
fn a_bool_is_a_byte() {
    let manager = scenes::ctrl_body(-1, 0, -1, W::default().u8(2).u32(0).i32(-1));
    let b = one("NiControllerManager", 100, manager);
    let mut d = NifDoc::open(&b).unwrap();
    assert_eq!(value(&d, "Cumulative"), "2");
    assert_eq!(set(&mut d, 0, "Cumulative", "2"), Ok(false));
    for (v, now) in [("on", "1"), ("False", "0"), ("true", "1"), ("off", "0")] {
        assert_eq!(set(&mut d, 0, "Cumulative", v), Ok(true), "{v}");
        assert_eq!(value(&d, "Cumulative"), now);
    }
    for v in ["2", "255", "-1", "yes", ""] {
        let e = set(&mut d, 0, "Cumulative", v);
        assert!(matches!(e, Err(SetError::Value(_))), "{v}: {e:?}");
    }
    assert_eq!(set(&mut d, 0, "Cumulative", "1"), Ok(true));
}
