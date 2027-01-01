//! NB-28: the textures an entry names, without a shape.
use nif::path::canon_texture_str;
use pgpsim::{named_textures, prepare, shape_matches, Named};
use serde_json::json;

fn stem(slot: u32, s: &str) -> Named {
    Named::Stem {
        slot,
        stem: s.into(),
    }
}

#[test]
fn every_match_and_slot_key_is_named() {
    let entry = json!({
        "texture": "Architecture\\Stone",
        "match_diffuse": "ignored, texture wins",
        "match_normal": "landscape/rock",
        "path_contains": "Castle\\",
        "match2": "Clutter\\Cup_N.dds",
        "match6": "textures\\a_m.dds",
        "slot1": "Custom\\D.dds",
        "slot4": "",
        "slot8": "textures\\x_s.dds",
        "nif_filter": "chair",
        "match3": 5,
    });
    let default = json!({"path_contains": "not used", "match1": "from\\default.dds"});
    assert_eq!(
        named_textures(&prepare(&entry, &default)),
        [
            stem(0, "architecture/stone"),
            stem(1, "landscape/rock"),
            Named::Fragment("castle/".into()),
            Named::Match {
                slot: 0,
                path: "textures/from/default.dds".into()
            },
            Named::Match {
                slot: 1,
                path: "textures/clutter/cup_n.dds".into()
            },
            Named::Match {
                slot: 5,
                path: "textures/a_m.dds".into()
            },
            Named::Put {
                slot: 0,
                path: "textures/custom/d.dds".into()
            },
            Named::Put {
                slot: 7,
                path: "textures/x_s.dds".into()
            },
        ]
    );
    assert!(named_textures(&json!("not an object")).is_empty());
    assert!(named_textures(&prepare(&json!({"match_diffuse": ""}), &json!(null))).is_empty());
}

/// Whether the simulator matches a shape whose slot `n` holds `raw`.
fn simulated(entry: &serde_json::Value, n: usize, raw: &str) -> bool {
    let mut slots = vec![canon_texture_str(""); n];
    slots.push(canon_texture_str(raw));
    shape_matches(&prepare(entry, &json!(null)), "meshes\\a.nif", &slots)
}

fn matched(slot: u32, path: &str) -> Named {
    Named::Match {
        slot,
        path: path.into(),
    }
}

/// NB-28 review I9: a name is what the simulator would compare, in `/` form.
#[test]
fn match_names_follow_the_simulators_prefix_rule() {
    // (value, the name, a NIF string it matches, one it must not)
    for (value, name, hit, miss) in [
        (
            "rock.dds",
            "textures/rock.dds",
            "textures\\rock.dds",
            "rock.dds",
        ),
        (
            "textures\\rock.dds",
            "textures/rock.dds",
            "Textures\\Rock.dds",
            "textures\\a\\rock.dds",
        ),
        // The prefix test is case-sensitive, and comes before the lower-casing.
        (
            "Textures\\rock.dds",
            "textures/textures/rock.dds",
            "textures\\textures\\rock.dds",
            "textures\\rock.dds",
        ),
        // A `/` is not a `\`.
        (
            "textures/rock.dds",
            "textures/textures/rock.dds",
            "textures\\textures/rock.dds",
            "textures\\rock.dds",
        ),
    ] {
        let entry = json!({ "match1": value });
        assert_eq!(
            named_textures(&prepare(&entry, &json!(null))),
            [matched(0, name)],
            "{value}"
        );
        assert!(simulated(&entry, 0, hit), "{value}: {hit}");
        assert!(!simulated(&entry, 0, miss), "{value}: {miss}");
    }
    // A fragment of separators is still a fragment the simulator tests.
    let entry = json!({"path_contains": "\\"});
    assert_eq!(
        named_textures(&prepare(&entry, &json!(null))),
        [Named::Fragment("/".into())]
    );
    assert!(simulated(&entry, 0, "textures\\rock.dds"));
    // `slotN` lower-cases first, so a mixed-case prefix is not doubled; a `/` still is.
    let entry = json!({"slot2": "Textures\\N.dds", "slot3": "textures/g.dds"});
    let put = |slot, path: &str| Named::Put {
        slot,
        path: path.into(),
    };
    assert_eq!(
        named_textures(&entry),
        [put(1, "textures/n.dds"), put(2, "textures/textures/g.dds")]
    );
}

#[test]
fn every_match_and_slot_number_keeps_its_slot() {
    let mut entry = serde_json::Map::new();
    let mut want = vec![];
    for n in 1..=8u32 {
        entry.insert(format!("match{n}"), json!(format!("m{n}.dds")));
        want.push(matched(n - 1, &format!("textures/m{n}.dds")));
    }
    for n in 1..=8u32 {
        entry.insert(format!("slot{n}"), json!(format!("s{n}.dds")));
        want.push(Named::Put {
            slot: n - 1,
            path: format!("textures/s{n}.dds"),
        });
    }
    assert_eq!(named_textures(&entry.into()), want);
}
