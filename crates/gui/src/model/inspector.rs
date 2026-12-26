//! The preset inspector (main spec §9 #3): every resolved field, where it came from, and whether it differs from
//! the base preset's value for the same target and sub-type.
use super::fields::unset_default;
use engine::config::Profile;
use engine::policy::ResolvedJob;
use engine::presets::{leaf_paths, PresetRegistry};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct InspectorRow {
    pub field: String,
    pub value: Value,
    pub provenance: String,
    pub differs_from_base: bool,
}

fn at<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(v, |v, k| v.get(k))
}

/// `p` as the list reads it (Note PU): the bake switch as it is in effect, on the types it does something for only, and
/// without the retired `mips.normal`.
fn shown(p: &Profile) -> Value {
    let mut v = serde_json::to_value(p).unwrap_or_default();
    if let Some(mips) = v.get_mut("mips").and_then(Value::as_object_mut) {
        mips.remove("normal");
        if !p.subtype.receives_variance() {
            mips.remove("variance_bake");
        } else if !mips.contains_key("variance_bake") {
            mips.insert("variance_bake".into(), p.bakes_variance().into());
        }
    }
    v
}

/// What the profile holds under `path` when it stores nothing there. Asked only for what `sdc-base` sets for a type.
fn unset(path: &str) -> Value {
    match path {
        "encoder.bc7_flat_tolerance" => "default".into(),
        path => unset_default(path),
    }
}

/// Adds the path of each leaf of `base` that `now` has nothing for; `at` leads to them. The section asks on every frame, so
/// a path is written out only for those.
fn unstored<'a>(
    base: &'a Value,
    now: Option<&Value>,
    at: &mut Vec<&'a str>,
    out: &mut Vec<String>,
) {
    match (base, now) {
        (Value::Object(m), _) => {
            for (k, v) in m {
                at.push(k);
                unstored(v, now.and_then(|n| n.get(k)), at, out);
                at.pop();
            }
        }
        (Value::Null, _) | (_, Some(_)) => {}
        (_, None) => out.push(at.join(".")),
    }
}

pub fn inspector_rows(job: &ResolvedJob, registry: &PresetRegistry) -> Vec<InspectorRow> {
    let now = shown(&job.profile);
    let base = shown(&registry.base_profile(job.profile.target, job.profile.subtype));
    let mut paths = vec![];
    leaf_paths(&now, "", &mut paths);
    // The profile doesn't store some defaults, which differ where the base has another value.
    let stored = paths.len();
    unstored(&base, Some(&now), &mut vec![], &mut paths);
    if paths.len() > stored {
        paths.sort_unstable();
    }
    paths
        .into_iter()
        .map(|field| {
            let value = at(&now, &field).cloned().unwrap_or_else(|| unset(&field));
            let provenance_field = match field.as_str() {
                "format_requested" => "format",
                field => field,
            };
            InspectorRow {
                differs_from_base: at(&base, &field) != Some(&value),
                provenance: job
                    .provenance
                    .get(provenance_field)
                    .map(ToString::to_string)
                    .unwrap_or_else(|| "builtin".into()),
                value,
                field,
            }
        })
        .collect()
}
