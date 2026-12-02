//! Create's per-folder rules (Note IL6): what an LZ4 archive stores as it is, and the header's file flags.
use vfs::archive::{excluded, file_flags, is_texture, stored_by_rule, STORED_FOLDERS};

#[test]
fn rules_follow_the_stock_folders() {
    for n in [
        r"sound\fx\hit.wav",
        r"music\x.xwm",
        r"scripts\a.pex",
        r"interface\a.swf",
        r"strings\a.strings",
        r"seq\a.seq",
        r"shadersfx\a.fxp",
    ] {
        assert!(stored_by_rule(n), "{n} is stored");
    }
    // A folder that only starts like a stored one, or is not one, is LZ4.
    for n in [
        r"meshes\a.nif",
        r"textures\a.dds",
        r"lodsettings\a.lod",
        r"soundfx\a.wav",
        r"source\a.psc",
    ] {
        assert!(!stored_by_rule(n), "{n} is LZ4");
    }
    assert_eq!(STORED_FOLDERS.len(), 7);

    let names = [r"meshes\a.nif", r"textures\a.dds", r"sound\a.wav"];
    assert_eq!(file_flags(names.into_iter()), 0x1B);
    assert_eq!(file_flags([names[0]].into_iter()), 0x1, "meshes");
    assert_eq!(file_flags([names[1]].into_iter()), 0x2, "textures");
    assert_eq!(file_flags([names[2]].into_iter()), 0x18, "sound");
    assert_eq!(file_flags([r"scripts\a.pex"].into_iter()), 0);

    assert!(is_texture(r"textures\a\b.dds"));
    assert!(is_texture(r"textures\x.png"));
    assert!(!is_texture(r"texturesx\a.dds"));
    assert!(!is_texture(r"meshes\textures\a.dds"));
}

#[test]
fn repeated_double_stars_match_within_the_deadline() {
    let rule = format!("{}end", "**\\".repeat(12));
    let prefix = "part\\".repeat(23);
    let (send, recv) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rules = [rule];
        let miss = excluded(&rules, &[], &[], &format!("{prefix}other"));
        let hit = excluded(&rules, &[], &[], &format!("{prefix}end"));
        send.send((miss, hit)).unwrap();
    });
    assert_eq!(
        recv.recv_timeout(std::time::Duration::from_secs(5)),
        Ok((false, true)),
        "both 24-component paths must be decided within five seconds"
    );
}
