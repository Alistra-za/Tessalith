//! NB-28: the textures an entry names, without a shape.
use pgpsim::{named_textures, prepare, Named};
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
