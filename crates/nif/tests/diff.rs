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
