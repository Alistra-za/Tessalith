//! Windows exe resources for `sdc.exe` (icon + version); the script is shared with `tessalith.exe`.
#[path = "winres.rs"]
mod winres;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=winres.rs");
    winres::embed(
        "sdc",
        "Tessalith command line (sdc)",
        "assets/sdc.ico",
        None,
    );
}
