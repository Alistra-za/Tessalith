//! The slot rewrite (`applyOnePatchSlots`, 01 §2.3 slot table) and the missing-texture check (01 §1.4).

use crate::json::{flag, get_bool};
use serde_json::{Map, Value};

/// The `slot1`..`slot8` keys, by slot. Eight, not nine: slot 8 (index 8) has no override key (H06: static, so no key
/// string is built per call).
pub(crate) const SLOT_KEYS: [&str; 8] = [
    "slot1", "slot2", "slot3", "slot4", "slot5", "slot6", "slot7", "slot8",
];

/// A `slotN` value as the patch puts it: lower-cased, then `textures\` prepended unless present; empty stays empty.
pub(crate) fn slot_path(v: &str) -> String {
    let mut v = v.to_ascii_lowercase();
    if !v.is_empty() && !v.starts_with("textures\\") {
        v.insert_str(0, "textures\\");
    }
    v
}

/// `applyOnePatchSlots` [Src 1.2.0 TP:865-965; slot 5 as 2.5.0]. `slots` are PGPatcher's lower-cased strings; `mp` is
/// the entry's `matchedPath`, and an empty one is not special (2.5.0 has no guard; Note IO2).
pub(crate) fn apply_slots(slots: &mut [String; 9], e: &Map<String, Value>, mp: &str) {
    if !flag(e, "lock_diffuse") {
        slots[0] = format!("{mp}.dds");
    }
    if !flag(e, "lock_normal") {
        slots[1] = format!("{mp}_n.dds");
    }
    // Only a boolean touches the slot [Src 2.2.0 TP:966, 977].
    if let Some(on) = get_bool(e, "emissive").filter(|_| !flag(e, "lock_emissive")) {
        slots[2] = if on {
            format!("{mp}_g.dds")
        } else {
            String::new()
        };
    }
    if let Some(on) = get_bool(e, "parallax").filter(|_| !flag(e, "lock_parallax")) {
        slots[3] = if on {
            format!("{mp}_p.dds")
        } else {
            String::new()
        };
    }
    // The PBR shader has no cubemap: index 4 is cleared for every entry, and only `slot5` below puts a texture there.
    slots[4] = String::new();
    if !flag(e, "lock_rmaos") {
        slots[5] = format!("{mp}_rmaos.dds");
    }
    if !flag(e, "lock_cnr") {
        let fuzz_tex = e
            .get("fuzz")
            .and_then(Value::as_object)
            .is_some_and(|f| flag(f, "texture"));
        slots[6] = if fuzz_tex {
            format!("{mp}_f.dds")
        } else if flag(e, "coat_normal") {
            format!("{mp}_cnr.dds")
        } else {
            String::new()
        };
    }
    if !flag(e, "lock_subsurface") {
        let s = flag(e, "subsurface_foliage") || flag(e, "subsurface") || flag(e, "coat_diffuse");
        slots[7] = if s {
            format!("{mp}_s.dds")
        } else {
            String::new()
        };
    }
    // slot1..slot8 last: lower-cased, "textures\" prepended unless present, "" clears.
    for (slot, key) in slots.iter_mut().zip(SLOT_KEYS) {
        if let Some(v) = e.get(key).and_then(Value::as_str) {
            *slot = slot_path(v);
        }
    }
}

/// The 01 §1.4 check [Src 1.2.0 TP:348-375]: every non-empty slot after the slot pass must be a file in the
/// VFS. Returns the first that is not. `exists` receives the lower-cased string.
pub(crate) fn first_missing(slots: &[String; 9], exists: &dyn Fn(&str) -> bool) -> Option<String> {
    slots
        .iter()
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
        .find(|s| !exists(s))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Map, Value};
    use std::cell::RefCell;

    const MP: &str = "textures\\pbr\\landscape\\rock01";

    fn obj(v: Value) -> Map<String, Value> {
        match v {
            Value::Object(m) => m,
            other => panic!("not an object: {other}"),
        }
    }

    fn source() -> [String; 9] {
        [
            "textures\\landscape\\rock01_d.dds",
            "textures\\landscape\\rock01_n.dds",
            "textures\\landscape\\rock01_g.dds",
            "textures\\landscape\\rock01_p.dds",
            "textures\\cubemaps\\shiny_e.dds",
            "textures\\landscape\\rock01_m.dds",
            "textures\\landscape\\rock01_i.dds",
            "textures\\landscape\\rock01_b.dds",
            "textures\\landscape\\rock01_x.dds",
        ]
        .map(String::from)
    }

    fn mp(suffix: &str) -> String {
        format!("{MP}{suffix}")
    }

    fn run(entry: Value) -> [String; 9] {
        let mut s = source();
        apply_slots(&mut s, &obj(entry), MP);
        s
    }

    #[test]
    fn bare_entry_writes_diffuse_normal_rmaos_and_clears_4_6_7() {
        let src = source();
        let want = [
            mp(".dds"),
            mp("_n.dds"),
            src[2].clone(),
            src[3].clone(),
            String::new(),
            mp("_rmaos.dds"),
            String::new(),
            String::new(),
            src[8].clone(),
        ];
        assert_eq!(run(json!({})), want);
    }

    #[test]
    fn emissive_and_parallax_follow_their_keys() {
        let on = run(json!({"emissive": true, "parallax": true}));
        assert_eq!(on[2], mp("_g.dds"));
        assert_eq!(on[3], mp("_p.dds"));
        let off = run(json!({"emissive": false, "parallax": false}));
        assert_eq!(off[2], "");
        assert_eq!(off[3], "");
    }

    #[test]
    fn locks_keep_the_source_but_not_slot_5() {
        let got = run(json!({
            "lock_diffuse": true, "lock_normal": true, "emissive": true, "lock_emissive": true,
            "parallax": false, "lock_parallax": true, "lock_rmaos": true, "coat_normal": true,
            "lock_cnr": true, "subsurface": true, "lock_subsurface": true
        }));
        let mut want = source();
        want[4] = String::new();
        assert_eq!(got, want);
    }

    /// IO2: 2.5.0 removed `cubemap` and `lock_cubemap`; slot 5 (index 4) is cleared whatever they say.
    #[test]
    fn the_removed_cubemap_keys_are_ignored_and_slot_5_is_cleared() {
        assert_eq!(
            run(json!({"cubemap": "Textures\\Cubemaps\\Ice_E.dds"}))[4],
            ""
        );
        assert_eq!(
            run(json!({"cubemap": "x.dds", "lock_cubemap": true}))[4],
            ""
        );
    }

    /// IO2: only a string `slot5` puts a texture there, lower-cased with `textures\` added; `""` clears; a
    /// non-string leaves the clear. `lock_cubemap` changes nothing.
    #[test]
    fn slot5_is_the_only_way_to_a_slot_5_texture() {
        let tex = "textures\\effects\\black.dds";
        assert_eq!(run(json!({"slot5": "Effects\\Black.dds"}))[4], tex);
        assert_eq!(
            run(json!({"slot5": "Effects\\Black.dds", "lock_cubemap": true}))[4],
            tex
        );
        assert_eq!(
            run(json!({"slot5": "TEXTURES\\Effects\\Black.dds", "cubemap": "x.dds"}))[4],
            tex
        );
        assert_eq!(run(json!({"slot5": ""}))[4], "");
        assert_eq!(run(json!({"slot5": 5}))[4], "");
    }

    #[test]
    fn slot_6_cnr_and_fuzz_texture_fuzz_wins() {
        assert_eq!(run(json!({"coat_normal": true}))[6], mp("_cnr.dds"));
        assert_eq!(
            run(json!({"coat_normal": true, "fuzz": {"texture": true}}))[6],
            mp("_f.dds")
        );
        assert_eq!(run(json!({"fuzz": {"texture": false}}))[6], "");
        assert_eq!(run(json!({"fuzz": {}}))[6], "");
    }

    #[test]
    fn slot_7_s_from_any_of_three_keys() {
        for k in ["subsurface_foliage", "subsurface", "coat_diffuse"] {
            assert_eq!(run(json!({ k: true }))[7], mp("_s.dds"), "{k}");
        }
        assert_eq!(
            run(json!({"subsurface": false, "coat_diffuse": false}))[7],
            ""
        );
    }

    #[test]
    fn slot_n_overrides_last_lower_cased_with_prefix_and_empty_clears() {
        let got = run(json!({
            "emissive": true,
            "slot1": "Landscape\\Custom_D.dds",
            "slot3": "",
            "slot5": "textures\\black.dds",
            "slot8": "TEXTURES\\X_S.dds",
            "slot9": "textures\\nine.dds"
        }));
        assert_eq!(got[0], "textures\\landscape\\custom_d.dds");
        assert_eq!(got[2], "");
        assert_eq!(got[4], "textures\\black.dds");
        assert_eq!(got[7], "textures\\x_s.dds");
        assert_eq!(got[8], source()[8]);
    }

    #[test]
    fn an_empty_prefix_applies_every_rule_as_upstream_has_no_guard() {
        let src = source();
        let mut s = source();
        apply_slots(&mut s, &obj(json!({})), "");
        let want = [
            ".dds".to_string(),
            "_n.dds".to_string(),
            src[2].clone(),
            src[3].clone(),
            String::new(),
            "_rmaos.dds".to_string(),
            String::new(),
            String::new(),
            src[8].clone(),
        ];
        assert_eq!(
            s, want,
            "slot 5 is cleared and the prefix is just the suffix"
        );
        let mut s = source();
        apply_slots(
            &mut s,
            &obj(json!({"slot1": "A.dds", "slot5": "B.dds"})),
            "",
        );
        assert_eq!(s[0], "textures\\a.dds");
        assert_eq!(s[4], "textures\\b.dds");
    }

    #[test]
    fn missing_check_asks_every_non_empty_slot_lower_cased() {
        let mut slots = run(json!({}));
        slots[4] = "Textures\\Cubemaps\\Ice_E.dds".to_string();
        let seen = RefCell::new(Vec::new());
        let exists = |p: &str| {
            seen.borrow_mut().push(p.to_string());
            true
        };
        assert_eq!(first_missing(&slots, &exists), None);
        let src = source();
        let want = vec![
            mp(".dds"),
            mp("_n.dds"),
            src[2].clone(),
            src[3].clone(),
            "textures\\cubemaps\\ice_e.dds".to_string(),
            mp("_rmaos.dds"),
            src[8].clone(),
        ];
        assert_eq!(*seen.borrow(), want);
    }

    #[test]
    fn missing_check_reports_the_first_missing_slot() {
        let slots = run(json!({}));
        let rmaos = mp("_rmaos.dds");
        let exists = |p: &str| p != rmaos && p != source()[8];
        assert_eq!(first_missing(&slots, &exists), Some(rmaos.clone()));
    }
}
