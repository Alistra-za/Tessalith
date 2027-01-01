//! Production uses of built-in identities. A move in either direction needs review.
use std::collections::BTreeSet;
use std::path::Path;

// Relative to crates/. Keep the reason next to the path so a new exception is visible in review.
const ALLOWED: &str = "
cli/src/dilate.rs Standalone name-based normal exclusions
cli/src/verbs.rs Cube inference and generic validation fallback
engine/src/also/mod.rs Skyrim normal priority for derived outputs
engine/src/api/grouping.rs Skin and PBR fuzz sharing
engine/src/api/manual.rs Generic raw input fallback
engine/src/api/plan_sets.rs PBR fuzz roles
engine/src/bake/plan.rs Skyrim normal priority and companion rules
engine/src/checks.rs Height hints for the _p and _m suffixes
engine/src/config.rs Built-in descriptions and Skyrim identities
engine/src/config_clean.rs Diffuse sample for field validation
engine/src/derive/mod.rs Fixed outputs of Skyrim derivations
engine/src/encode/a1.rs Measured normal weighting rows
engine/src/grass.rs Diffuse and normal halves of stacked grass
engine/src/helper/plan.rs Skyrim helper destinations
engine/src/manifest.rs Exhaustive encode versions
engine/src/mip_edit.rs Standalone content choices
engine/src/pack/mod.rs Built-in recipe outputs and RMAOS slot mapping
engine/src/pack/plan.rs Fuzz ownership and prepacked map repairs
engine/src/policy.rs Target fallbacks, shader decisions and loader restrictions
engine/src/rdo/mod.rs Exhaustive measured classes
engine/src/session.rs Hair flow fill identity
engine/src/shader.rs Skyrim roles and automatic retyping
engine/src/suggest.rs Skyrim suffix and vocabulary suggestions
engine/src/type_file.rs Interned custom identities
gui/src/model/auto_record.rs Skin and PBR ownership records
gui/src/model/bottom.rs Grass fix
gui/src/model/bulk.rs Skin albedo reach
gui/src/model/cs_skin_json.rs Advanced Skin sidecar
gui/src/model/fields.rs Automatic BC5 retyping
gui/src/model/format_rule.rs Automatic BC5 retyping
gui/src/model/hair_json.rs Hair and flow sidecar
gui/src/model/input_name.rs Untouched PBR normal after rename
gui/src/model/labels.rs Exhaustive built-in labels and suffixes
gui/src/model/likely.rs Normal and grey pixel guesses
gui/src/model/mod.rs Mesh colour lookup and BC5 retyping
gui/src/model/normal_follow.rs Shader-driven normal edits
gui/src/model/pbr_follow.rs PBR and skin switches
gui/src/model/set_preview.rs Skyrim shader preview inputs
gui/src/model/sets.rs Skyrim slots, sharing and automatic edits
gui/src/model/shared_alpha.rs Cube and normal sharing
gui/src/model/txst_map.rs PBR mesh mapping
gui/src/sets_doc.rs Diffuse and skin ownership records
gui/src/ui/presets.rs RMAOS packing example
gui/src/ui/settings_panel.rs Built-in picker order
gui/src/ui/skin_card.rs Advanced Skin members
";

fn names_variant(source: &str) -> bool {
    // Inline test modules are top-level. Resume at their closing brace so tests
    // can't hide a new decision later in the same file.
    let mut lines = source.lines().peekable();
    while let Some(line) = lines.next() {
        if matches!(line, "#[cfg(test)]" | "#[cfg(all(test, windows))]")
            && lines
                .peek()
                .is_some_and(|next| next.contains("mod ") && next.ends_with(" {"))
        {
            lines.find(|&line| line == "}");
            continue;
        }
        let code = line.split("//").next().unwrap();
        if code.split("Subtype::").skip(1).any(|tail| {
            let tail = tail.trim_start();
            let name = tail
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap();
            tail.starts_with(['*', '{'])
                || (name != "ALL" && name.starts_with(|c: char| c.is_ascii_uppercase()))
        }) {
            return true;
        }
    }
    false
}

#[test]
fn only_reviewed_files_name_builtin_types() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut allowed = BTreeSet::new();
    for line in ALLOWED.trim().lines() {
        let (file, reason) = line.split_once(' ').unwrap();
        assert!(!reason.trim().is_empty() && allowed.insert(file), "{line}");
    }
    let mut unexpected = Vec::new();
    for dir in ["engine/src", "cli/src", "gui/src"] {
        for entry in walkdir::WalkDir::new(root.join(dir)) {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let file = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\\', "/");
            // Out-of-line #[cfg(test)] modules with fixtures.
            if matches!(
                file.as_str(),
                "engine/src/api/current/encode_tests.rs"
                    | "engine/src/api/run/run_tests.rs"
                    | "engine/src/mip_compare.rs"
                    | "engine/src/mip_quality.rs"
                    | "engine/src/mip_edit/reference.rs"
            ) {
                continue;
            }
            if names_variant(&std::fs::read_to_string(path).unwrap())
                && !allowed.remove(file.as_str())
            {
                unexpected.push(file);
            }
        }
    }
    assert!(
        unexpected.is_empty() && allowed.is_empty(),
        "unlisted {unexpected:?}, stale {allowed:?}"
    );
}
