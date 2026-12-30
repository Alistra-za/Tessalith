//! "Make marker cube…" (cubemap GUI step, Task 6): the dialog's draft and the write. Both go through
//! `engine::cube::marker`, so the bytes and the overwrite guard are those of `sdc cubemap-marker`.
use super::messages::Severity;
use super::picker::{PickerKind, PickerPurpose, PickerSpec};
use super::{AppModel, Dialog};
use eframe::egui;
use engine::cube::marker::{alpha_of, write_marker, MarkerOverwrite};
use engine::publish::NotWritten;
use std::path::Path;

/// What the dialog edits: the raw RGB codes (F0 = (code/255)^1.6 in CS) and the optional roughness (off = alpha 255).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MarkerDraft {
    pub rgb: [u8; 3],
    pub roughness: Option<f64>,
    /// The file the last Save kept, as the dialog shows it (FS-C: the hash shown is the hash an Overwrite is bound to).
    /// Cleared when the dialog opens and when a write succeeds or fails outright.
    pub kept: Option<NotWritten>,
}

/// The engine's result, one to one: `Kept` carries the engine's refusal (a file Tessalith did not write).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkerOutcome {
    Written,
    Kept(NotWritten),
    Failed(String),
}

/// Write the marker cube for `d` at `path`, as `sdc cubemap-marker` does.
pub fn make_marker(path: &Path, d: &MarkerDraft) -> MarkerOutcome {
    let alpha = match alpha_of(d.roughness) {
        Ok(a) => a,
        Err(e) => return MarkerOutcome::Failed(e),
    };
    match write_marker(path, d.rgb, alpha, MarkerOverwrite::No) {
        Ok(Ok(())) => MarkerOutcome::Written,
        Ok(Err(nw)) => MarkerOutcome::Kept(nw),
        Err(e) => MarkerOutcome::Failed(e),
    }
}

/// The Save dialog's default name.
pub const MARKER_FILE: &str = "marker_e.dds";

impl AppModel {
    /// The menu entry: open the dialog.
    pub fn open_marker_dialog(&mut self) {
        self.marker_generation += 1;
        self.dialog = Some(Dialog::MakeMarker);
        self.marker_note = None;
        self.marker.kept = None;
    }

    /// The dialog's Overwrite: replace the kept file, but only the bytes whose hash the dialog showed.
    /// The hash goes all the way to publication (`MarkerOverwrite::Approved`), so a file changed since the note, or
    /// during this write, is kept. An `Err` also becomes the dialog's note and the dialog stays open; a refusal
    /// replaces the kept file with what was seen then, so the next Overwrite is bound to the new note.
    pub fn overwrite_marker(&mut self) -> Result<(), String> {
        // FS-C73: the approval belongs to the open dialog that shows the note.
        if self.dialog != Some(Dialog::MakeMarker) {
            self.marker.kept = None;
            return Err("The marker dialog is not open.".into());
        }
        let Some((path, Some(sha))) = self
            .marker
            .kept
            .as_ref()
            .map(|nw| (nw.path.clone(), nw.disk_sha256.clone()))
        else {
            return Err("There is no kept file with a known hash to overwrite.".into());
        };
        let result = alpha_of(self.marker.roughness).and_then(|alpha| {
            write_marker(
                &path,
                self.marker.rgb,
                alpha,
                MarkerOverwrite::Approved(sha),
            )
        });
        let (sev, text, out) = match result {
            Ok(Ok(())) => {
                self.marker.kept = None;
                self.marker_note = None;
                self.dialog = None;
                let text = format!("Wrote marker cube: {}", path.display());
                self.status_line.clone_from(&text);
                self.messages.notify(Severity::Info, text);
                return Ok(());
            }
            Ok(Err(nw)) => {
                let text = nw.to_string();
                self.marker.kept = Some(nw);
                (Severity::Warning, text.clone(), text)
            }
            Err(e) => {
                self.marker.kept = None;
                let text = format!("Could not write the marker cube: {e}");
                (Severity::Error, text.clone(), text)
            }
        };
        self.status_line.clone_from(&text);
        self.marker_note = Some((sev, text.clone()));
        self.messages.notify(sev, text);
        Err(out)
    }

    /// The dialog's Save…: ask for the file, starting in `<project textures>\cubemaps` (else the textures folder).
    pub fn pick_marker_file(&self, ctx: &egui::Context) -> bool {
        let dir = self.root.as_ref().map(|r| {
            let c = r.join("cubemaps");
            if c.is_dir() {
                c
            } else {
                r.clone()
            }
        });
        let kind = PickerKind::Save {
            file_name: MARKER_FILE,
            filters: &[("DDS texture", &["dds"])],
            dir,
        };
        self.pick(
            ctx,
            PickerPurpose::MakeMarker(self.marker_generation),
            PickerSpec {
                title: Some("Save marker cube"),
                kind,
                ..PickerSpec::folder()
            },
        )
    }

    /// A finished Save dialog: write, report, and close the dialog only when the file was written (a kept or failed
    /// write leaves it open to pick another name).
    pub fn marker_picked(&mut self, path: &Path, generation: u64) {
        // Closing cancels the Save even if the user has already opened another marker dialog (DT33, VY2).
        if self.dialog != Some(Dialog::MakeMarker) || self.marker_generation != generation {
            return;
        }
        let (sev, text) = match make_marker(path, &self.marker) {
            MarkerOutcome::Written => {
                self.dialog = None;
                self.marker.kept = None;
                (
                    Severity::Info,
                    format!("Wrote marker cube: {}", path.display()),
                )
            }
            MarkerOutcome::Kept(nw) => {
                let text = nw.to_string();
                self.marker.kept = Some(nw);
                (Severity::Warning, text)
            }
            MarkerOutcome::Failed(e) => {
                self.marker.kept = None;
                (
                    Severity::Error,
                    format!("Could not write the marker cube: {e}"),
                )
            }
        };
        self.status_line.clone_from(&text);
        self.marker_note = (sev != Severity::Info).then(|| (sev, text.clone()));
        self.messages.notify(sev, text);
    }
}
