//! The field-level diff (Note KB).
mod builder;
use builder::scenes;
use nif::diff::{diff, BlockChange, Change, NifDiff};
use nif::edit::apply;
use nif::edit::assign::{ops, parse};
use nif::header::Header;
use nif::model::read_model;
use nif::write::NifDoc;

fn set(b: &[u8], shape: u32, text: &str) -> Vec<u8> {
    let (h, m) = (Header::parse(b).unwrap(), read_model(b).unwrap());
    let ops = ops(&h, b, &m, shape, &parse(text).unwrap()).unwrap();
    assert!(!ops.is_empty());
    apply(b, &ops).unwrap().bytes
}

fn field(name: &str, was: Option<&str>, now: Option<&str>) -> nif::diff::FieldChange {
    (name.into(), was.map(String::from), now.map(String::from))
}

fn only(d: NifDiff) -> BlockChange {
    assert_eq!(d.blocks.len(), 1, "{d:?}");
    d.blocks.into_iter().next().unwrap()
}

#[test]
fn the_same_file_has_no_difference() {
    for b in scenes::all() {
        assert_eq!(diff(&b, &b), Ok(NifDiff::default()));
    }
}

#[test]
fn an_edited_field_is_named_with_both_values() {
    let b = scenes::lsp_shape(1, &[1.0]);
    let c = only(diff(&b, &set(&b, 0, "env_map_scale=0.5")).unwrap());
    assert_eq!((c.block, c.kind.as_str()), (1, "BSLightingShaderProperty"));
    let want = vec![field("env_map_scale", Some("1"), Some("0.5"))];
    assert_eq!(c.change, Change::Fields(want));
}

#[test]
fn a_flag_reads_on_or_absent() {
    let b = scenes::lsp_shape(0, &[]);
    let on = set(&b, 0, "flag.Own_Emit=on");
    let row = |was, now| Change::Fields(vec![field("flag.Own_Emit", was, now)]);
    assert_eq!(only(diff(&b, &on).unwrap()).change, row(None, Some("on")));
    assert_eq!(only(diff(&on, &b).unwrap()).change, row(Some("on"), None));
}

#[test]
fn a_path_of_another_length_is_still_one_field() {
    let b = scenes::one_shape_set(&["textures\\a.dds", "textures\\a_n.dds"]);
    let c = only(diff(&b, &set(&b, 0, "slot2=textures\\longer\\b_n.dds")).unwrap());
    assert_eq!(c.block, 1);
    let was = Some("textures\\a_n.dds");
    let want = vec![field("slot2", was, Some("textures\\longer\\b_n.dds"))];
    assert_eq!(c.change, Change::Fields(want));
}

#[test]
fn bytes_without_a_name_are_never_left_out() {
    // The controller reference of a lighting shader has no name here.
    let b = scenes::lsp_shape(0, &[]);
    let mut doc = NifDoc::open(&b).unwrap();
    let size = doc.block(1).len() as u32;
    doc.patch(1, 12, &7i32.to_le_bytes()).unwrap();
    let c = only(diff(&b, &doc.bytes()).unwrap());
    let want = Change::Bytes {
        was: size,
        now: size,
    };
    assert_eq!((c.block, c.change), (1, want));
    // A type nothing here reads, with another size.
    let raw = |body: Vec<u8>| scenes::one_block_nif("bhkBoxShape", body);
    let c = only(diff(&raw(vec![1; 8]), &raw(vec![1; 9])).unwrap());
    assert_eq!(c.kind, "bhkBoxShape");
    assert_eq!(c.change, Change::Bytes { was: 8, now: 9 });
}

#[test]
fn added_removed_and_replaced_blocks() {
    let b = scenes::lsp_shape(0, &[]);
    let mut doc = NifDoc::open(&b).unwrap();
    let name = doc.string(b"PG_IGNORE").unwrap();
    let body = [name.to_le_bytes().as_slice(), &[1]].concat();
    let at = doc.append(b"NiBooleanExtraData", body).unwrap();
    let more = doc.bytes();
    let d = diff(&b, &more).unwrap();
    assert_eq!(d.strings_added, ["PG_IGNORE"]);
    assert_eq!(d.strings_removed, Vec::<String>::new());
    let c = only(d);
    assert_eq!((c.block, c.kind.as_str()), (at, "NiBooleanExtraData"));
    assert_eq!(c.change, Change::Added);
    let d = diff(&more, &b).unwrap();
    assert_eq!(d.strings_removed, ["PG_IGNORE"]);
    let c = only(d);
    assert_eq!(
        (c.kind.as_str(), c.change),
        ("NiBooleanExtraData", Change::Removed)
    );
    let raw = |kind: &str| scenes::one_block_nif(kind, vec![1; 8]);
    let c = only(diff(&raw("bhkBoxShape"), &raw("bhkListShape")).unwrap());
    assert_eq!(c.kind, "bhkListShape");
    let was = "bhkBoxShape".to_string();
    assert_eq!(c.change, Change::Kind { was });
}

#[test]
fn a_file_that_does_not_read_is_an_error() {
    let b = scenes::lsp_shape(0, &[]);
    assert!(diff(&b, &b[..b.len() - 9]).is_err());
    assert!(diff(b"no nif", &b).is_err());
}

#[test]
fn every_block_type_names_its_fields() {
    let body = scenes::blank("bhkRigidBody", &[], None);
    let mut n = builder::Nif::new(100);
    n.string("x");
    n.block("bhkRigidBody", body);
    n.block("BSShaderTextureSet", scenes::texset(&["a"]));
    let b = n.bytes();
    let changed = |sets: &[(&str, &str)]| {
        let mut d = NifDoc::open(&b).unwrap();
        for (path, v) in sets {
            assert_eq!(nif::schema::set(&mut d, 0, path, v), Ok(true));
        }
        only(diff(&b, &d.bytes()).unwrap()).change
    };
    let mass = "Rigid Body Info.Mass";
    let want = Change::Fields(vec![field(mass, Some("0"), Some("5"))]);
    assert_eq!(changed(&[(mass, "5")]), want);
    // The effect shader and the transform by the names `set` has.
    let fx = scenes::effects(100);
    let mut d = NifDoc::open(&fx).unwrap();
    nif::schema::set(&mut d, 3, "Base Color Scale", "2").unwrap();
    nif::schema::set(&mut d, 0, "Name", "Top").unwrap();
    let d = diff(&fx, &d.bytes()).unwrap();
    let fields = |i: usize| d.blocks[i].change.clone();
    assert_eq!(
        fields(0),
        Change::Fields(vec![field("name", Some("Root"), Some("Top"))])
    );
    let want = vec![field("base_color_scale", Some("1"), Some("2"))];
    assert_eq!(fields(1), Change::Fields(want));
}

/// A rewritten list of numbers is no list of names to read.
#[test]
fn many_changes_stay_bytes() {
    let ints = |v: i32| {
        let mut w = builder::W::default().i32(-1).u32(40);
        for _ in 0..40 {
            w = w.i32(v);
        }
        let mut n = builder::Nif::new(100);
        n.block("NiIntegersExtraData", w.0);
        n.bytes()
    };
    let c = only(diff(&ints(1), &ints(2)).unwrap()).change;
    assert_eq!(c, Change::Bytes { was: 168, now: 168 });
}

/// Before a long list and at its end.
#[test]
fn a_change_beside_many_numbers_is_named() {
    const N: usize = 250_000;
    let ints = |grow: i32, last: i32| {
        let mut w = builder::W::default().i32(grow).u32(N as u32);
        for _ in 1..N {
            w = w.i32(7);
        }
        let mut n = builder::Nif::new(100);
        n.string("a");
        n.string("b");
        n.block("NiIntegersExtraData", w.i32(last).0);
        n.bytes()
    };
    let c = only(diff(&ints(0, 7), &ints(1, 7)).unwrap()).change;
    assert_eq!(c, Change::Fields(vec![field("Name", Some("a"), Some("b"))]));
    let c = only(diff(&ints(0, 7), &ints(0, 8)).unwrap()).change;
    let last = format!("Data[{}]", N - 1);
    assert_eq!(c, Change::Fields(vec![field(&last, Some("7"), Some("8"))]));
}

/// `values` as NiFloatsExtraData; `name` is string 0.
fn floats(name: &str, values: &[f32]) -> Vec<u8> {
    let mut n = builder::Nif::new(100);
    let name = n.string(name);
    let w = builder::W::default().i32(name).u32(values.len() as u32);
    n.block("NiFloatsExtraData", w.fs(values).0);
    n.bytes()
}

#[test]
fn a_zero_that_changes_its_sign_is_named() {
    let c = only(diff(&floats("a", &[-0.0, 1.0]), &floats("a", &[0.0, 1.0])).unwrap()).change;
    assert_eq!(
        c,
        Change::Fields(vec![field("Data[0]", Some("-0"), Some("0"))])
    );
    let c = only(diff(&floats("a", &[-0.0, 1.0]), &floats("a", &[0.0, 2.0])).unwrap()).change;
    assert!(matches!(c, Change::Fields(f) if f.len() == 2));
}

#[test]
fn another_text_under_the_same_number_is_named() {
    let c = only(diff(&floats("a", &[1.0]), &floats("b", &[2.0])).unwrap()).change;
    let want = [
        field("Name", Some("a"), Some("b")),
        field("Data[0]", Some("1"), Some("2")),
    ];
    let Change::Fields(f) = c else {
        panic!("{c:?}")
    };
    assert!(f.len() == 2 && want.iter().all(|w| f.contains(w)), "{f:?}");
}

#[test]
fn a_longer_list_shows_what_is_new() {
    let c = only(diff(&floats("a", &[1.0]), &floats("a", &[1.0, 2.0])).unwrap()).change;
    let Change::Fields(f) = c else {
        panic!("{c:?}")
    };
    assert!(
        f.len() == 2 && f.contains(&field("Data[1]", None, Some("2"))),
        "{f:?}"
    );
}

/// 32 fields are listed, 33 are not, and a long list isn't put into words to find that out.
#[test]
fn more_than_32_fields_are_bytes() {
    let of = |n: usize, len: usize| {
        let mut v = vec![1.0; len];
        v[..n].fill(2.0);
        diff(&floats("a", &vec![1.0; len]), &floats("a", &v)).unwrap()
    };
    assert!(matches!(only(of(32, 40)).change, Change::Fields(f) if f.len() == 32));
    assert!(matches!(only(of(33, 40)).change, Change::Bytes { .. }));
    assert!(matches!(
        only(of(250_000, 250_000)).change,
        Change::Bytes { .. }
    ));
}
