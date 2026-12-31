//! The installation, shared by sdc and Tessalith.
pub fn targets_dir() -> Result<std::path::PathBuf, String> {
    std::env::current_exe()
        .map(|exe| exe.with_file_name("targets"))
        .map_err(|e| format!("Cannot locate the targets folder beside the program. {e}"))
}
