//! Vertex colours and eye data of a whole shape (Note KQ), on files nifly wrote.
use nif::edit::vertex::{set, Channel, Eye, VertexError};
use nif::geom::{read_shape, Mesh};
use nif::header::Header;
use nif::write::block_diff;

const FURNITURE: &str = "TestNifFile_Furniture_Col_SE.nif";
const SKINNED: &str = "TestNifFile_Skinned_SE.nif";
const FACE: &str = "TestNifFile_Skinned_Dynamic_SE.nif";

fn file(name: &str) -> Vec<u8> {
    let d = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");
    std::fs::read(format!("{d}{name}")).unwrap()
}

fn mesh(b: &[u8], shape: u32) -> Mesh {
    read_shape(&Header::parse(b).unwrap(), b, shape as usize).unwrap()
}

/// Where the reference to the shader is in the file; the skin's is before it, the description 8 after.
fn shader_at(b: &[u8], shape: u32) -> usize {
    let h = Header::parse(b).unwrap();
    let s = nif::scan::scan(b).unwrap();
    let kind = s
        .shapes
        .iter()
        .find(|s| s.block == shape)
        .unwrap()
        .head
        .kind;
    let at = nif::shape_head::decode_head_at(&h, b, shape as usize, kind);
    at.unwrap().1.shader
}

fn patched(b: &[u8], at: usize, bytes: &[u8]) -> Vec<u8> {
    let mut b = b.to_vec();
    b[at..at + bytes.len()].copy_from_slice(bytes);
    b
}

fn refused(e: Result<Vec<u8>, VertexError>) -> String {
    match e {
        Err(VertexError::Refused(why)) => why,
        e => panic!("{:?}", e.map(|b| b.len())),
    }
}

fn change(b: &[u8], shape: u32, what: Channel) -> Result<Vec<u8>, VertexError> {
    set(b, shape, &what, &|_| true)
}

/// Every value but the colours and the eye data.
fn rest(mut m: Mesh) -> Mesh {
    (m.colors, m.eye) = (vec![], vec![]);
    m
}

/// `shape`'s shader made an eye shader.
fn with_eyes(b: &[u8], shape: u32) -> Vec<u8> {
    use nif::edit::assign::{ops, parse};
    let m = nif::model::read_model(b).unwrap();
    let eye = parse("shader_type=16").unwrap();
    let ops = ops(&Header::parse(b).unwrap(), b, &m, shape, &eye).unwrap();
    nif::edit::apply(b, &ops).unwrap().bytes
}

fn flags_2(b: &[u8], shape: u32) -> u32 {
    let s = nif::scan::scan(b).unwrap();
    let row = s.shapes.iter().find(|s| s.block == shape).unwrap();
    let nif::scan::Shader::Lighting(l, _) = &row.shader else {
        panic!()
    };
    l.slsf2
}

#[test]
fn colours_are_added_and_nothing_else_moves() {
    for (name, shape) in [(FURNITURE, 9), (SKINNED, 3), (FACE, 3)] {
        let b = file(name);
        let before = mesh(&b, shape);
        assert!(before.colors.is_empty(), "premise");
        let new = change(&b, shape, Channel::Color([10, 20, 30])).unwrap();
        let after = mesh(&new, shape);
        assert_eq!(
            after.colors,
            vec![[10, 20, 30, 255]; before.positions.len()]
        );
        assert_eq!(rest(after), before, "{name}");
        assert_ne!(flags_2(&new, shape) & 1 << 5, 0, "{name}: the flag");
        // Alpha alone, on the channel that is there now: the colours stay and no byte moves.
        let faded = change(&new, shape, Channel::Alpha(40)).unwrap();
        assert_eq!(faded.len(), new.len());
        assert_eq!(mesh(&faded, shape).colors[0], [10, 20, 30, 40]);
        assert_eq!(change(&faded, shape, Channel::Alpha(40)).unwrap(), faded);
    }
}

/// The shape, its partition and each part's own copy of the description say the same.
#[test]
fn every_description_changes_together() {
    let b = change(&file(SKINNED), 3, Channel::Color([1, 2, 3])).unwrap();
    // As the game's own skinned shapes with colours.
    let want = 0x7b0008765040b_u64.to_le_bytes();
    let h = Header::parse(&b).unwrap();
    let count = |i: usize| {
        let at = h.offsets[i];
        let body = &b[at..at + h.sizes[i] as usize];
        body.windows(8).filter(|w| **w == want).count()
    };
    assert_eq!(count(3), 1);
    let part = (0..h.sizes.len()).find(|i| h.kind(*i) == b"NiSkinPartition");
    let part = part.unwrap();
    let parts = nif::geom::skin_partition::read_skin_partition(&h, &b, part).unwrap();
    assert_eq!(count(part), 1 + parts.partitions.len());
    // The other shape keeps every byte.
    let changed = block_diff(&file(SKINNED), &b).unwrap();
    assert_eq!(changed.len(), 3, "shape, partition, shader: {changed:?}");
}

#[test]
fn each_side_gets_its_eye() {
    let b = file(FACE);
    let not_eyes = change(&b, 3, Channel::Eye(Eye::Sides)).unwrap_err();
    assert!(matches!(not_eyes, VertexError::Lacks(_)), "{not_eyes:?}");
    let mut b = with_eyes(&b, 3);
    // The cylinder stands on one side: its first vertex goes to the other.
    let [x, y, z] = mesh(&b, 3).positions[0];
    let bytes: Vec<u8> = [x, y, z].iter().flat_map(|v| v.to_le_bytes()).collect();
    let from = Header::parse(&b).unwrap().offsets[3];
    let at = b[from..].windows(12).position(|w| w == bytes).unwrap();
    b[from + at..from + at + 4].copy_from_slice(&(-x).to_le_bytes());
    let before = mesh(&b, 3);
    let new = change(&b, 3, Channel::Eye(Eye::Sides)).unwrap();
    let after = mesh(&new, 3);
    let left = |x: f32| if x < 0.0 { 0.0 } else { 1.0 };
    let want: Vec<f32> = before.positions.iter().map(|p| left(p[0])).collect();
    assert!(want.contains(&0.0) && want.contains(&1.0), "premise");
    assert_eq!(after.eye, want);
    assert_eq!(rest(after), before);
    // As the game's eyes: 0x55a and the place of the eye data.
    let h = Header::parse(&new).unwrap();
    let head = nif::scan::scan(&new).unwrap().shapes.remove(0).head;
    assert_eq!(
        (h.kind(3), head.vertex_desc),
        (&b"BSDynamicTriShape"[..], Some(0x55a06030210047))
    );
    // Colours go in before it.
    let both = change(&new, 3, Channel::Color([9, 8, 7])).unwrap();
    let both = mesh(&both, 3);
    assert_eq!((both.eye.clone(), both.colors[0]), (want, [9, 8, 7, 255]));
    assert_eq!(rest(both), before);
    let all = change(&new, 3, Channel::Eye(Eye::All(0.5))).unwrap();
    assert!(mesh(&all, 3).eye.iter().all(|e| *e == 0.5));
}

/// Two shapes on one partition change together, or not at all.
#[test]
fn a_shared_partition_is_changed_for_both_or_refused() {
    let mut b = file(SKINNED);
    let h = Header::parse(&b).unwrap();
    // Both shapes name one skin: the reference is before those of shader and alpha.
    let skin_at = |i: u32| {
        let kind = nif::scan::scan(&b).unwrap().shapes[0].head.kind;
        let (_, at) = nif::shape_head::decode_head_at(&h, &b, i as usize, kind).unwrap();
        at.shader - 4
    };
    let (a, c) = (skin_at(3), skin_at(9));
    b.copy_within(a..a + 4, c);
    let red = Channel::Color([200, 0, 0]);
    let refused = set(&b, 3, &red, &|s| s == 3).unwrap_err();
    assert_eq!(refused, VertexError::Shared(9));
    let new = set(&b, 3, &red, &|_| true).unwrap();
    assert_eq!(mesh(&new, 3).colors, mesh(&new, 9).colors);
    assert_eq!(set(&new, 9, &red, &|_| true).unwrap(), new);
}

/// A `BSDynamicTriShape` without a skin has positions of its own and no records: there is nothing to put colours in.
#[test]
fn a_face_shape_without_a_skin_is_refused() {
    let mut b = file(FACE);
    let h = Header::parse(&b).unwrap();
    let kind = nif::scan::scan(&b).unwrap().shapes[0].head.kind;
    let (_, at) = nif::shape_head::decode_head_at(&h, &b, 3, kind).unwrap();
    b[at.shader - 4..at.shader].copy_from_slice(&(-1i32).to_le_bytes());
    assert!(!mesh(&b, 3).positions.is_empty(), "premise");
    let e = change(&b, 3, Channel::Color([1, 1, 1])).unwrap_err();
    assert_eq!(
        e,
        VertexError::Lacks("has no vertex data beside its positions".into())
    );
}

/// A file that doesn't hold what it says is refused; it must not be made worse.
#[test]
fn an_unusual_description_is_refused() {
    let b = file(FURNITURE);
    let h = Header::parse(&b).unwrap();
    let kind = nif::scan::scan(&b).unwrap().shapes[0].head.kind;
    let (_, at) = nif::shape_head::decode_head_at(&h, &b, 9, kind).unwrap();
    let desc = at.alpha + 4;
    for (byte, value) in [(1, 0x55), (6, 0xff), (0, 0x0f), (0, 0), (5, 0xff)] {
        let mut bad = b.clone();
        bad[desc + byte] = value;
        let e = change(&bad, 9, Channel::Color([1, 1, 1]));
        assert!(e.is_err(), "byte {byte}");
    }
    assert!(change(&b, 0, Channel::Alpha(1)).is_err(), "a node");
    assert!(
        change(&b, 9999, Channel::Alpha(1)).is_err(),
        "no such block"
    );
    let le = file("TestNifFile_Animated_LE.nif");
    assert!(change(&le, 50, Channel::Alpha(1)).is_err(), "an LE mesh");
}

/// The numbers in the head disagree with the data: nothing may be written over what follows it.
#[test]
fn a_shape_whose_numbers_disagree_is_refused() {
    let why = |b: &[u8], shape: u32| refused(change(b, shape, Channel::Color([1, 1, 1])));
    let (numbers, layout) = ("the shape's numbers don't fit", "their layout is not one");
    let b = file(FURNITURE);
    let desc = shader_at(&b, 9) + 8;
    let size = u32::from_le_bytes(b[desc + 12..desc + 16].try_into().unwrap());
    let e = why(&patched(&b, desc + 12, &(size + 4).to_le_bytes()), 9);
    assert!(e.contains(numbers), "{e}");
    // A skin beside data of its own: which of the two the game takes is not known.
    let e = why(&patched(&b, desc - 12, &1i32.to_le_bytes()), 9);
    assert!(e.contains(numbers), "{e}");
    // A face shape has positions of its own, so it can look whole with an empty description. The last one has
    // tangents without normals: readers leave them out, so every later place would be wrong.
    let face = file(FACE);
    let desc = shader_at(&face, 3) + 8;
    for odd in [0u64, 0x0400_0000_0000_0000, 0x0001_1000_0040_0005] {
        let e = why(&patched(&face, desc, &odd.to_le_bytes()), 3);
        assert!(e.contains(layout), "{e}");
    }
}

/// Eye data doesn't get into a shape without an eye shader through the vertices it shares.
#[test]
fn eye_data_stays_out_of_the_other_shape() {
    let b = with_eyes(&file(FACE), 3);
    let skin = shader_at(&b, 3) - 4;
    let shared = patched(&b, shader_at(&b, 9) - 4, &b[skin..skin + 4]);
    refused(change(&shared, 3, Channel::Eye(Eye::Sides)));
    let both = with_eyes(&shared, 9);
    change(&both, 3, Channel::Eye(Eye::Sides)).unwrap();
}

#[test]
fn a_shape_says_whether_it_has_the_channel() {
    let b = file(SKINNED);
    let red = Channel::Color([1, 1, 1]);
    assert!(!nif::edit::vertex::has(&b, 3, &red));
    let new = change(&b, 3, red.clone()).unwrap();
    assert!(nif::edit::vertex::has(&new, 3, &red));
    assert!(!nif::edit::vertex::has(&new, 9, &red));
    assert!(!nif::edit::vertex::has(&new, 3, &Channel::Eye(Eye::Sides)));
}

#[test]
fn each_vertex_gets_its_own_value() {
    let se = file("TestNifFile_Skinned_SE.nif");
    let had = change(&se, 9, Channel::Color([1, 2, 3])).unwrap();
    let of = |i: usize| [i as u8, (2 * i) as u8, (3 * i) as u8, 255 - i as u8];
    let colors: Vec<[u8; 4]> = (0..136).map(of).collect();
    for b in [&se, &had] {
        let out = change(b, 9, Channel::Colors(colors.clone())).unwrap();
        assert_eq!(mesh(&out, 9).colors, colors);
        assert_eq!(rest(mesh(&out, 9)), rest(mesh(b, 9)));
        assert_eq!(mesh(&out, 3), mesh(b, 3));
    }
    let dynamic = file("TestNifFile_Skinned_Dynamic_SE.nif");
    let b = with_eyes(&dynamic, 3);
    let eyes: Vec<f32> = (0..136).map(|i| i as f32 / 7.0).collect();
    let out = change(&b, 3, Channel::Eye(Eye::Each(eyes.clone()))).unwrap();
    assert_eq!(mesh(&out, 3).eye, eyes);
}

#[test]
fn a_list_of_another_length_is_refused() {
    let b = file("TestNifFile_Skinned_SE.nif");
    for n in [0, 135, 137] {
        let e = refused(change(&b, 3, Channel::Colors(vec![[0; 4]; n])));
        assert!(
            e.contains("136") && e.contains(&format!("values for {n}")),
            "{e}"
        );
    }
}
