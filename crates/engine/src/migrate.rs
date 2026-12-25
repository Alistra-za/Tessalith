//! The checks on a preset's or config's table before it is read (Notes FM, PV, RC): its schema version, and the
//! settings refused by name, `[defaults] packing.fill` and a preset's `[defaults] mips`. Nothing is upgraded in place.
use crate::presets::SCHEMA_VERSION as PRESET_SCHEMA;
use toml::Value;

/// Version of `config.toml` / `sdc.toml`; an absent `schema_version` is 1.
pub const CONFIG_SCHEMA: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MigrateError {
    #[error("missing or invalid {0} (a whole number from 1)")]
    NoVersion(&'static str),
    #[error("{key} {found} is newer than this sdc supports ({current})")]
    Newer {
        key: &'static str,
        found: u32,
        current: u32,
    },
    #[error("defaults.packing.fill: {PROJECT_FILL}")]
    ProjectFill,
    #[error("defaults.mips: {PRESET_MIPS}")]
    PresetMips,
}

/// Why `[defaults] packing.fill` is refused (Note FM16). A profile holds the field, so nothing after this check would.
pub(crate) const PROJECT_FILL: &str = "fills are set per set; delete the [defaults] packing.fill line by hand, then set each fill on its packed output's card";

/// Why a preset's `[defaults] mips` is refused (Note RC). A profile holds the field, so nothing after this check would.
pub(crate) const PRESET_MIPS: &str = "a preset sets its mipmaps in [categories.color], [categories.normal] and [categories.data], not for every texture";

fn toml_version(v: &Value, key: &'static str, absent: Option<u32>) -> Result<u32, MigrateError> {
    match v.get(key) {
        None => absent.ok_or(MigrateError::NoVersion(key)),
        Some(x) => x
            .as_integer()
            .and_then(|i| u32::try_from(i).ok())
            .ok_or(MigrateError::NoVersion(key)),
    }
}

/// The version first: a newer file may use keys this sdc does not know.
fn check(v: Value, from: u32, current: u32) -> Result<Value, MigrateError> {
    let key = "schema_version";
    if from == 0 {
        return Err(MigrateError::NoVersion(key));
    }
    if from > current {
        return Err(MigrateError::Newer {
            key,
            found: from,
            current,
        });
    }
    let fill = v
        .get("defaults")
        .and_then(|d| d.get("packing")?.get("fill"));
    match fill {
        Some(_) => Err(MigrateError::ProjectFill),
        None => Ok(v),
    }
}

/// A preset file's table; `schema_version` is required. `is_root`: it is the built-in base of all, which alone sets
/// mipmaps for every type.
pub fn migrate_preset(v: Value, is_root: bool) -> Result<Value, MigrateError> {
    let from = toml_version(&v, "schema_version", None)?;
    let v = check(v, from, PRESET_SCHEMA)?;
    match v.get("defaults").and_then(|d| d.get("mips")) {
        Some(_) if !is_root => Err(MigrateError::PresetMips),
        _ => Ok(v),
    }
}

/// A config file's table; an absent `schema_version` is 1.
pub fn migrate_config(v: Value) -> Result<Value, MigrateError> {
    let from = toml_version(&v, "schema_version", Some(1))?;
    check(v, from, CONFIG_SCHEMA)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Value {
        Value::Table(toml::from_str(s).unwrap())
    }

    #[test]
    fn presets_need_a_version_and_refuse_a_newer_one() {
        let v1 = t("schema_version = 1\nid = \"x\"");
        let migrate_preset = |v| migrate_preset(v, false);
        assert_eq!(migrate_preset(v1.clone()), Ok(v1));
        assert_eq!(
            migrate_preset(t("id = \"x\"")),
            Err(MigrateError::NoVersion("schema_version"))
        );
        assert_eq!(
            migrate_preset(t("schema_version = 0")),
            Err(MigrateError::NoVersion("schema_version"))
        );
        assert_eq!(
            migrate_preset(t("schema_version = \"1\"")),
            Err(MigrateError::NoVersion("schema_version"))
        );
        assert_eq!(
            migrate_preset(t("schema_version = 2")),
            Err(MigrateError::Newer {
                key: "schema_version",
                found: 2,
                current: 1
            })
        );
    }

    #[test]
    fn configs_default_to_version_1() {
        let none = t("preset = \"cs-quality\"");
        assert_eq!(migrate_config(none.clone()), Ok(none));
        let v1 = t("schema_version = 1");
        assert_eq!(migrate_config(v1.clone()), Ok(v1));
        assert_eq!(
            migrate_config(t("schema_version = 7")),
            Err(MigrateError::Newer {
                key: "schema_version",
                found: 7,
                current: CONFIG_SCHEMA
            })
        );
    }
}
