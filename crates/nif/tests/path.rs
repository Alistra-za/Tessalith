use nif::path::{canon_mesh, canon_texture, is_facegen};

#[test]
fn odd_paths_table() {
    // (raw, norm, empty, rebased, prefixed, non_dds)
    type Case = (&'static [u8], &'static str, bool, bool, bool, bool);
    let cases: &[Case] = &[
        (
            b"textures\\armor\\iron\\iron_d.dds",
            "textures/armor/iron/iron_d.dds",
            false,
            false,
            false,
            false,
        ),
        (
            b"Textures\\Armor\\Iron_N.DDS",
            "textures/armor/iron_n.dds",
            false,
            false,
            false,
            false,
        ),
        (
            b"Data\\Textures\\x\\a.dds",
            "textures/x/a.dds",
            false,
            true,
            false,
            false,
        ),
        (
            b"C:\\build\\Skyrim\\Data\\textures\\x\\a.dds",
            "textures/x/a.dds",
            false,
            true,
            false,
            false,
        ),
        (
            b"armor\\iron\\iron_d.dds",
            "textures/armor/iron/iron_d.dds",
            false,
            false,
            true,
            false,
        ),
        (
            b"textures/x/a.dds  ",
            "textures/x/a.dds",
            false,
            false,
            false,
            false,
        ),
        (
            b"textures\\x\\a.tga",
            "textures/x/a.tga",
            false,
            false,
            false,
            true,
        ),
        (b"", "", true, false, false, false),
        (b"   ", "", true, false, false, false),
    ];
    for &(raw, norm, empty, rebased, prefixed, non_dds) in cases {
        let t = canon_texture(raw);
        assert_eq!(t.norm, norm, "{:?}", String::from_utf8_lossy(raw));
        assert_eq!(
            (
                t.flags.empty,
                t.flags.rebased,
                t.flags.prefixed,
                t.flags.non_dds
            ),
            (empty, rebased, prefixed, non_dds),
            "{:?}",
            String::from_utf8_lossy(raw)
        );
        assert_eq!(t.raw, nif::text::lossy(raw));
    }
}

#[test]
fn mesh_paths_and_facegen() {
    assert_eq!(
        canon_mesh("Meshes\\Armor\\Iron\\x.NIF"),
        "meshes/armor/iron/x.nif"
    );
    assert!(is_facegen(
        "meshes/actors/character/facegendata/facegeom/skyrim.esm/00013bbd.nif"
    ));
    assert!(is_facegen(
        "textures/actors/character/facegendata/facetint/skyrim.esm/00013bbd.dds"
    ));
    assert!(!is_facegen(
        "meshes/actors/character/character assets/malehead.nif"
    ));
}

/// H10 parity pin: the forms the one-buffer `canon_mesh` must keep: trim, then strip leading separators, then `\` to
/// `/` and ASCII lower case. Whitespace right after a stripped separator stays; non-ASCII capitals stay.
#[test]
fn canon_mesh_forms_table() {
    let cases = [
        ("Meshes\\Armor\\X.NIF", "meshes/armor/x.nif"),
        ("\\Meshes\\A.nif", "meshes/a.nif"),
        ("/Meshes/A.nif", "meshes/a.nif"),
        ("\\\\meshes\\a", "meshes/a"),
        ("/\\/x", "x"),
        ("  \\meshes\\a  ", "meshes/a"),
        ("\u{a0}\u{2003}/meshes/a\t\n", "meshes/a"),
        ("\\ meshes\\a", " meshes/a"),
        ("/  \\ x", "  / x"),
        ("Meshes\\a/B\\c", "meshes/a/b/c"),
        ("my dir\\My File.NIF", "my dir/my file.nif"),
        (
            "\\\u{c9}t\u{e9}\\\u{dc}ber.NIF",
            "\u{c9}t\u{e9}/\u{dc}ber.nif",
        ),
        ("a\\", "a/"),
        ("", ""),
        ("   ", ""),
        ("\\", ""),
        ("\\ ", ""),
    ];
    for (raw, want) in cases {
        assert_eq!(canon_mesh(raw), want, "{raw:?}");
    }
}

#[test]
fn path_flags_bits_round_trip() {
    use nif::path::PathFlags;
    for b in 0u8..16 {
        assert_eq!(PathFlags::from_bits(b).bits(), b);
    }
    let f = nif::path::canon_texture(b"c_n");
    assert_eq!(f.flags.bits(), 4 | 8);
}
