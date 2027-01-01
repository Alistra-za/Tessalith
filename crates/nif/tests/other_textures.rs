//! NB-28: the textures a mesh names outside texture sets and effect shaders.
mod builder;
use builder::scenes::net;
use builder::{Nif, W};
use nif::scan::scan;

fn sky(path: &str) -> Vec<u8> {
    net(-1)
        .u32(0)
        .u32(0)
        .fs(&[0.0, 0.0, 1.0, 1.0])
        .sized(path)
        .u32(0)
        .0
}

/// `external` 1: the file is loaded by name; 0: the pixels are in the NIF.
fn source(name: i32, external: u8) -> Vec<u8> {
    net(-1)
        .u8(external)
        .i32(name)
        .i32(-1)
        .raw(&W::default().u32(6).u32(2).u32(3).0)
        .u8(1)
        .u8(1)
        .u8(0)
        .0
}

#[test]
fn sky_and_source_texture_paths_are_read_with_their_block() {
    let mut n = Nif::new(100);
    let flip = n.string("Effects\\Flip.dds");
    let embedded = n.string("embedded.dds");
    let tga = n.string("textures\\old.tga");
    n.block("BSSkyShaderProperty", sky("Textures\\Sky\\Stars.dds"));
    n.block("NiSourceTexture", source(flip, 1));
    n.block("NiSourceTexture", source(embedded, 0));
    n.block("NiSourceTexture", source(tga, 1));
    n.block("BSSkyShaderProperty", sky(""));
    let s = scan(&n.bytes()).unwrap();
    assert_eq!(s.problems, Vec::<String>::new());
    let got: Vec<_> = s
        .textures
        .iter()
        .map(|t| (t.block, &*t.kind, t.path.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            (0, "BSSkyShaderProperty", "textures/sky/stars.dds"),
            (1, "NiSourceTexture", "textures/effects/flip.dds"),
        ]
    );
}

#[test]
fn a_source_texture_that_does_not_decode_is_a_problem() {
    let mut n = Nif::new(100);
    n.block("NiSourceTexture", vec![0, 0, 0]);
    let s = scan(&n.bytes()).unwrap();
    assert!(s.textures.is_empty());
    assert_eq!(s.problems.len(), 1, "{:?}", s.problems);
}

/// NB-28 review I8: a subclass of `NiSourceTexture` names a file the same way.
#[test]
fn a_source_cube_map_is_a_source_texture() {
    let mut n = Nif::new(100);
    let cube = n.string("textures\\cubemaps\\sky_e.dds");
    n.block("NiSourceCubeMap", source(cube, 1));
    let s = scan(&n.bytes()).unwrap();
    assert_eq!(s.problems, Vec::<String>::new());
    let got: Vec<_> = s
        .textures
        .iter()
        .map(|t| (&*t.kind, t.path.as_str()))
        .collect();
    assert_eq!(got, [("NiSourceCubeMap", "textures/cubemaps/sky_e.dds")]);
}
