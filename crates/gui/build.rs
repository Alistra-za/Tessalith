//! Windows exe resources for `tessalith.exe` (the script is shared with `sdc.exe`) and the release tag the About box links to.
#[path = "../cli/winres.rs"]
mod winres;

use std::env;

/// The release tag the About box links to, from `SDC_RELEASE_TAG`. Empty for a build that is not a tagged release.
/// A value outside a tag's characters fails the build: the tag becomes a URL, and a wrong one would ship unseen.
fn release_tag() -> String {
    let tag = env::var("SDC_RELEASE_TAG").unwrap_or_default();
    let tag = tag.trim();
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+');
    assert!(
        tag.chars().all(ok),
        "SDC_RELEASE_TAG {tag:?} holds characters a release tag does not"
    );
    tag.to_string()
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../cli/winres.rs");
    println!("cargo:rerun-if-env-changed=SDC_RELEASE_TAG");
    println!("cargo:rustc-env=SDC_RELEASE_TAG={}", release_tag());
    winres::embed(
        "tessalith",
        "Tessalith texture converter",
        "assets/tessalith.ico",
        // `engine::command_wire::PROTOCOL`; `the_resource_names_the_protocol` holds the two together.
        Some(1),
    );
}
