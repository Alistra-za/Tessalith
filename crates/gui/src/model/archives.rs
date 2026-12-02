//! The Archives view's state (Note IL4): what it shows of a Skyrim SE archive. B1 holds only the shared picker.

/// The Archives view's model, held by `SdcApp` beside the Meshes one.
#[derive(Default)]
pub struct ArchivesModel {
    /// The UI thread's shared picker (`Picker::default`), so one open file dialog blocks every picker button.
    pub picker: super::picker::Picker,
}

impl ArchivesModel {
    /// Takes this frame's worker replies; true when something changed. Runs every frame.
    pub fn poll(&mut self) -> bool {
        false
    }

    /// Work is in flight, so the app keeps frames coming.
    pub fn busy(&self) -> bool {
        false
    }
}
