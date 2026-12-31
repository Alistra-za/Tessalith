//! Note PX: what became of each file an export was to write, for the callers that count and list them.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Dds,
    // A borrowed slot's copy for vanilla.
    Copy,
    PgPatcher,
    CsPbr,
    ComplexMaterial,
    Xpmf,
    CsSkin,
    Hair,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileState {
    // DDS only: the engine does not say whether it was created or replaced.
    Written,
    Created,
    Replaced,
    // It held these bytes already.
    Current,
    // Not Tessalith's, or not readable, so it was left as it is.
    Kept,
    Failed,
    Cancelled,
}

impl FileState {
    pub fn is_failure(self) -> bool {
        matches!(self, Self::Kept | Self::Failed | Self::Cancelled)
    }
}

impl From<crate::publish::Written> for FileState {
    fn from(w: crate::publish::Written) -> Self {
        use crate::publish::Written;
        match w {
            Written::Created => Self::Created,
            Written::Replaced => Self::Replaced,
            Written::Adopted => Self::Current,
        }
    }
}

/// One file an export wrote, left or could not write. Serialising one whose `path` is not valid Unicode is an error:
/// convert the path first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileOutcome {
    pub kind: FileKind,
    /// The set the file is for; `None` for a file of several sets, or when no set is known.
    pub set: Option<String>,
    pub path: PathBuf,
    pub state: FileState,
    /// Why it is a failure.
    pub why: Option<String>,
}

/// The three forms of an export row that can report an intentional DDS skip.
pub enum ExportRow<'a> {
    Unmade(&'a crate::unmade::Unmade),
    Planned(FileKind, &'a crate::inventory::OutputState),
    Finished(&'a FileOutcome),
}

impl ExportRow<'_> {
    /// A refusal or failure can carry the same text. Only DDS rows (including Also) can skip.
    pub fn skipped_existing(self) -> bool {
        use crate::inventory::OutputState;
        let reason = match self {
            Self::Unmade(u) if u.why == crate::unmade::Why::LeftOut => &u.reason,
            Self::Planned(FileKind::Dds, OutputState::Kept(why)) => why,
            Self::Finished(FileOutcome {
                kind: FileKind::Dds,
                state: FileState::Kept,
                why: Some(why),
                ..
            }) => why,
            _ => return false,
        };
        reason == crate::api::SKIPPED_EXISTING
    }
}

impl FileOutcome {
    pub fn is_failure(&self) -> bool {
        self.state.is_failure() && !ExportRow::Finished(self).skipped_existing()
    }

    pub fn new(kind: FileKind, set: Option<&str>, path: &Path, state: FileState) -> Self {
        Self {
            kind,
            set: set.map(str::to_owned),
            path: path.to_path_buf(),
            state,
            why: None,
        }
    }

    pub fn because(self, why: impl Into<String>) -> Self {
        Self {
            why: Some(why.into()),
            ..self
        }
    }
}

/// A set without its file, or without its entry in a file of several sets. There may be no path to name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Omission {
    pub kind: FileKind,
    pub set: String,
    pub why: String,
    /// `false` only for a set the user excluded or switched off.
    pub failure: bool,
}

impl Omission {
    pub fn failure(kind: FileKind, set: &str, why: impl Into<String>) -> Self {
        Self {
            kind,
            set: set.to_owned(),
            why: why.into(),
            failure: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_that_is_not_unicode_is_an_error_not_a_panic() {
        #[cfg(windows)]
        let name = {
            use std::os::windows::ffi::OsStringExt;
            std::ffi::OsString::from_wide(&[0xD800])
        };
        #[cfg(not(windows))]
        let name = {
            use std::os::unix::ffi::OsStringExt;
            std::ffi::OsString::from_vec(vec![0xff])
        };
        let o = FileOutcome::new(FileKind::Hair, None, Path::new(&name), FileState::Created);
        assert!(serde_json::to_string(&o).is_err());
    }

    #[test]
    fn the_names_on_the_wire() {
        let o = FileOutcome::new(
            FileKind::PgPatcher,
            Some("a/b"),
            Path::new("x.json"),
            FileState::Kept,
        )
        .because("changed");
        let text = serde_json::to_string(&o).unwrap();
        assert_eq!(
            text,
            r#"{"kind":"pg_patcher","set":"a/b","path":"x.json","state":"kept","why":"changed"}"#
        );
        assert_eq!(serde_json::from_str::<FileOutcome>(&text).unwrap(), o);
    }

    #[test]
    fn every_kind_and_state_has_its_name_on_the_wire() {
        use {FileKind as K, FileState as S};
        let kinds = [
            (K::Dds, "dds"),
            (K::Copy, "copy"),
            (K::PgPatcher, "pg_patcher"),
            (K::CsPbr, "cs_pbr"),
            (K::ComplexMaterial, "complex_material"),
            (K::Xpmf, "xpmf"),
            (K::CsSkin, "cs_skin"),
            (K::Hair, "hair"),
        ];
        for (kind, name) in kinds {
            assert_eq!(serde_json::to_value(kind).unwrap(), name);
            let back: K = serde_json::from_value(name.into()).unwrap();
            assert_eq!(back, kind);
        }
        let states = [
            (S::Written, "written"),
            (S::Created, "created"),
            (S::Replaced, "replaced"),
            (S::Current, "current"),
            (S::Kept, "kept"),
            (S::Failed, "failed"),
            (S::Cancelled, "cancelled"),
        ];
        for (state, name) in states {
            assert_eq!(serde_json::to_value(state).unwrap(), name);
            let back: S = serde_json::from_value(name.into()).unwrap();
            assert_eq!(back, state);
        }
        for failure in [true, false] {
            let o = Omission {
                failure,
                ..Omission::failure(K::CsSkin, "a/b", "no diffuse")
            };
            let text = serde_json::to_string(&o).unwrap();
            let want = format!(
                r#"{{"kind":"cs_skin","set":"a/b","why":"no diffuse","failure":{failure}}}"#
            );
            assert_eq!(text, want);
            assert_eq!(serde_json::from_str::<Omission>(&text).unwrap(), o);
        }
    }

    #[test]
    fn a_file_not_as_the_export_wants_it_is_a_failure() {
        use FileState::*;
        let all = [Written, Created, Replaced, Current, Kept, Failed, Cancelled];
        let failures: Vec<_> = all.into_iter().filter(|s| s.is_failure()).collect();
        assert_eq!(failures, [Kept, Failed, Cancelled]);
    }
}
