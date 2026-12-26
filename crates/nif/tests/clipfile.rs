//! The clips of a NIF as JSON (Note KV).
mod builder;
use builder::scenes::{door, moving, Moved, ALONE};
use nif::clipfile::*;
use nif::header::Header;
use nif::keys::{Key as FileKey, KeyGroup, Rotation as Turn, TransformInterp, TransformKeys};
use nif::model::read_model;

fn export_of(b: &[u8]) -> ClipFile {
    export(&Header::parse(b).unwrap(), b, &read_model(b).unwrap()).unwrap()
}

/// `of` as text and back.
fn round(of: &ClipFile) -> ClipFile {
    serde_json::from_str(&serde_json::to_string_pretty(of).unwrap()).unwrap()
}

fn group<T: Clone>(kind: u32, keys: &[(f32, T)]) -> KeyGroup<T> {
    let key = |(time, value): &(f32, T)| FileKey {
        time: *time,
        value: value.clone(),
        forward: (kind == 2).then(|| value.clone()),
        backward: (kind == 2).then(|| value.clone()),
        tbc: (kind == 3).then_some([0.1, 0.2, 0.3]),
    };
    KeyGroup {
        key_type: Some(kind),
        keys: keys.iter().map(key).collect(),
    }
}

fn keyed(rotation: Turn, at: KeyGroup<[f32; 3]>, scale: KeyGroup<f32>) -> TransformKeys {
    TransformKeys {
        rotation,
        translation: at,
        scale,
    }
}

/// The only track of a clip that does this with the door.
fn only(own: TransformInterp, keys: Option<TransformKeys>) -> Track {
    let track: Moved = ("Door", own, keys);
    let file = export_of(&moving(&[("Open", vec![track])]));
    assert_eq!(round(&file), file);
    file.clips[0].tracks[0].clone()
}

fn json(track: &Track) -> serde_json::Value {
    serde_json::to_value(track).unwrap()
}

#[test]
fn a_door_reads_as_expected() {
    let file = export_of(&door(&["Open", "Vanish"], false));
    let still = r#"{"type":"linear","keys":[{"t":0.0,"v":0.0}]}"#;
    // The file's quarter turn is a hair more than 90 degrees.
    let turn = r#"{"type":"linear","keys":[{"t":0.0,"v":0.0},{"t":1.0,"v":90.00000250447816}]}"#;
    let want = format!(
        concat!(
            r#"{{"format":"tessalith-clips-1","clips":["#,
            r#"{{"name":"Open","start":0.0,"stop":1.0,"cycle":"clamp","text_keys":[],"tracks":[{{"node":"Door","#,
            r#""rotation":{{"x":{s},"y":{s},"z":{t}}},"translation":null,"scale":null}}],"other_tracks":0}},"#,
            r#"{{"name":"Vanish","start":0.0,"stop":1.0,"cycle":"clamp","text_keys":[],"tracks":[],"other_tracks":1}}]}}"#
        ),
        s = still,
        t = turn
    );
    assert_eq!(serde_json::to_string(&file).unwrap(), want);
    assert_eq!(round(&file), file);
}

#[test]
fn numbers_come_back_bit_for_bit() {
    let odd = [
        0.1,
        -0.0,
        f32::MIN,
        f32::MIN_POSITIVE,
        1e-45,
        16_777_216.0,
        f32::from_bits(0xffc0_0000),
        f32::from_bits(0x7f80_0001),
        f32::INFINITY,
    ];
    for v in odd {
        for bits in [v.to_bits(), v.to_bits() ^ 1] {
            let v = f32::from_bits(bits);
            let text = serde_json::to_string(&Num(v)).unwrap();
            let back: Num = serde_json::from_str(&text).unwrap();
            assert_eq!(back.0.to_bits(), bits, "{text}");
        }
    }
    let text = |v| serde_json::to_string(&Num(v)).unwrap();
    assert_eq!(text(0.1), "0.1");
    assert_eq!(text(f32::from_bits(0xffc0_0000)), r#""0xffc00000""#);
    // A spread of all bits, in degrees too.
    let mut bits = 1u32;
    for _ in 0..200_000 {
        bits = bits.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let v = f32::from_bits(bits);
        let text = serde_json::to_string(&(Num(v), Deg(v))).unwrap();
        let (a, b): (Num, Deg) = serde_json::from_str(&text).unwrap();
        assert_eq!((a.0.to_bits(), b.0.to_bits()), (bits, bits), "{text}");
    }
    let refused = |s: &str| serde_json::from_str::<Num>(s).unwrap_err().to_string();
    assert!(refused("1e39").contains("a number a NIF can hold"));
    for s in [r#""0x3f800000""#, r#""1.0""#, r#""0x+fc00000""#, "null"] {
        assert!(refused(s).contains("a number"), "{s}");
    }
}

#[test]
fn an_unknown_word_is_an_error() {
    let of = |clip: &str| {
        let s = format!("{{\"format\": \"tessalith-clips-1\", \"clips\": [\n{clip}\n]}}");
        serde_json::from_str::<ClipFile>(&s)
            .unwrap_err()
            .to_string()
    };
    let e = of(r#"{"name": "Open", "cycle": "clmap"}"#);
    assert!(e.contains("\"clmap\""), "{e}");
    assert!(e.contains("one of loop, reverse, clamp"), "{e}");
    assert!(e.contains("line 2"), "{e}");
    let e = of(r#"{"name": "Open", "track": []}"#);
    assert!(e.contains("unknown field `track`"), "{e}");
    let kind = r#"{"name": "Open", "tracks": [{"node": "Door", "scale": {"type": "cubic"}}]}"#;
    let e = of(kind);
    assert!(e.contains("one of linear, quadratic, tbc, constant"), "{e}");
    let e = of(r#"{"name": "Open", "tracks": [{"node": "Door", "scale": {"held": 1}}]}"#);
    assert!(e.contains("unknown field `held`"), "{e}");
}

#[test]
fn quaternions_and_a_held_rotation_have_a_form() {
    let held = only(
        TransformInterp {
            rotation: [1.0, 0.0, 0.5, 0.0],
            translation: [1.0, 2.0, 3.0],
            scale: 2.0,
            data: -1,
        },
        None,
    );
    let want = serde_json::json!({
        "node": "Door", "rotation": {"hold": [1.0, 0.0, 0.5, 0.0]},
        "translation": {"hold": [1.0, 2.0, 3.0]}, "scale": {"hold": 2.0}
    });
    assert_eq!(json(&held), want);

    let quats = Turn::Quat(group(3, &[(0.5, [1.0, 0.0, 0.0, 0.0])]));
    let at = group(2, &[(0.0, [1.0, 2.0, 3.0])]);
    // The held size beside the keys of others shows; the marker doesn't.
    let own = TransformInterp {
        scale: 1.0,
        ..ALONE
    };
    let got = json(&only(own, Some(keyed(quats, at, KeyGroup::default()))));
    let key = &got["rotation"]["keys"][0];
    assert_eq!(got["rotation"]["type"], "tbc");
    assert_eq!(key["v"], serde_json::json!([1.0, 0.0, 0.0, 0.0]));
    assert!(key["tbc"].is_array() && key.get("forward").is_none());
    let key = &got["translation"]["keys"][0];
    assert_eq!(got["translation"]["type"], "quadratic");
    assert_eq!(key["forward"], key["backward"]);
    assert!(key["forward"].is_array() && key.get("tbc").is_none());
    assert_eq!(got["scale"], serde_json::json!({"hold": 1.0}));

    // An axis without keys is told from one that isn't given.
    let axes = Turn::Xyz([
        KeyGroup::default(),
        KeyGroup::default(),
        group(5, &[(0.0, 1.0)]),
    ]);
    let keys = keyed(axes, KeyGroup::default(), KeyGroup::default());
    let got = json(&only(ALONE, Some(keys)));
    let turn = got["rotation"].as_object().unwrap();
    assert_eq!(turn.len(), 3);
    assert!(turn["x"].is_null() && turn["y"].is_null());
    assert_eq!(got["rotation"]["z"]["type"], "constant");
}

#[test]
fn null_is_not_missing() {
    let of = |s: &str| serde_json::from_str::<Track>(s).unwrap();
    let none = of(r#"{"node": "Door"}"#);
    assert_eq!(
        (none.rotation, none.translation, none.scale),
        (None, None, None)
    );
    let null = of(r#"{"node": "Door", "rotation": null, "translation": null, "scale": null}"#);
    assert_eq!(null.rotation, Some(None));
    assert_eq!(null.translation, Some(None));
    assert_eq!(null.scale, Some(None));
}

#[test]
fn a_minimal_file_reads() {
    let s = r#"{"format": "tessalith-clips-1", "clips": [{"name": "Open", "tracks": [
        {"node": "Door", "rotation": {"z": {"type": "linear", "keys": [{"t": 0, "v": 0}, {"t": 1, "v": 90}]}}}]}]}"#;
    let file: ClipFile = serde_json::from_str(s).unwrap();
    let clip = &file.clips[0];
    assert_eq!((clip.start, clip.stop, clip.cycle), (None, None, None));
    assert_eq!((&clip.text_keys, clip.remove), (&None, false));
    let Some(Some(turn)) = &clip.tracks[0].rotation else {
        panic!("{clip:?}")
    };
    assert_eq!((&turn.x, &turn.y), (&None, &None));
    let z = turn.z.as_ref().unwrap().as_ref().unwrap();
    let last = z.keys.as_ref().unwrap()[1].v;
    assert_eq!(last, Deg(std::f32::consts::FRAC_PI_2));
}

/// Every clip of the game as text and back. `SDC_MESHES` names the folder.
#[test]
#[ignore = "reads the game's meshes"]
fn real_clips_come_back_as_they_were() {
    let Some(dir) = std::env::var_os("SDC_MESHES") else {
        eprintln!("SDC_MESHES isn't set");
        return;
    };
    let (mut files, mut clips, mut tracks) = (0, 0, 0);
    for e in walkdir::WalkDir::new(dir) {
        let e = e.unwrap();
        if e.path()
            .extension()
            .is_none_or(|x| !x.eq_ignore_ascii_case("nif"))
        {
            continue;
        }
        let b = std::fs::read(e.path()).unwrap();
        if !b.windows(20).any(|w| w == b"NiControllerSequence") {
            continue;
        }
        let file = export_of(&b);
        assert_eq!(round(&file), file, "{}", e.path().display());
        files += 1;
        clips += file.clips.len();
        tracks += file.clips.iter().map(|c| c.tracks.len()).sum::<usize>();
    }
    println!("{files} files, {clips} clips, {tracks} tracks");
    assert!(files > 1000);
}
