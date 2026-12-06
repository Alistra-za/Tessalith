//! "About Tessalith…": the copyright line, the no-warranty line and the licence link (GPL-3 section 5(d)), the
//! third-party licences of the two encoder forks, and the link to the source this build was made from (owner rulings
//! O2 and O6). The dialog holds no state; Enter, Esc and Close all close it.
use super::dialogs::{dialog, Role};
use crate::model::shell::ShellRequest;
use crate::model::AppModel;
use eframe::egui;
use std::sync::OnceLock;

/// The Tools entry (and the no-project More entry) that opens this dialog.
pub const ABOUT_ITEM: &str = "About Tessalith…";
pub const ABOUT_TITLE: &str = "About Tessalith";
pub const THIRD_PARTY_HEADING: &str = "Third-party licences";
pub const CLOSE: &str = "Close";
pub const COPYRIGHT: &str = "Copyright (C) 2026 Tessalith contributors";
pub const NO_WARRANTY: &str = "Tessalith comes with no warranty.";
pub const LICENCE_LABEL: &str = "GPL-3.0-or-later licence";
pub const BC7_NOTICE: &str = "BC7 uses Tessalith's fork of Binomial LLC's bc7e. The original code is under Apache License 2.0.";
pub const BC6H_NOTICE: &str = "BC6H uses Tessalith's fork of Intel's ISPC Texture Compressor. The original code is under the MIT licence.";
pub const FORKS_NOTICE: &str = "Tessalith distributes its modifications under GPL-3.0-or-later. The release ZIP includes the full notices and licence texts in THIRD_PARTY_NOTICES.md and LICENSES/.";
pub const RELEASE_SOURCE: &str = "Source for this release";
pub const BUILD_SOURCE: &str = "Source for this build";
pub const SOURCE_UNAVAILABLE: &str = "Source revision unavailable";

/// The repository's address; every link in the dialog starts here or at the GNU fallback.
pub const REPO: &str = "https://github.com/Alistra-za/Tessalith";
/// The licence text when no source revision is known, so the licence link still leads somewhere.
pub const GNU_GPL3: &str = "https://www.gnu.org/licenses/gpl-3.0.html";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub label: &'static str,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct About {
    pub licence: Link,
    /// `None`: the build knows neither a release tag nor a commit.
    pub source: Option<Link>,
}

/// The source revision `commit` names: the hexadecimal SHA without the provenance `-dirty` suffix, or `None` for
/// `unknown` and anything that is not a SHA.
fn clean_commit(commit: &str) -> Option<&str> {
    let sha = commit.strip_suffix("-dirty").unwrap_or(commit);
    (!sha.is_empty() && sha.bytes().all(|b| b.is_ascii_hexdigit())).then_some(sha)
}

/// What the dialog links for a build made with release tag `tag` (empty when untagged) and embedded commit `commit`.
/// A tagged build points at its tag. An untagged one points at its commit, so a dev or pre-tag alpha build still names
/// the source it was made from (owner ruling O2).
pub fn about(tag: &str, commit: &str) -> About {
    let (reference, source) = if !tag.is_empty() {
        (Some(tag), Some((RELEASE_SOURCE, tag)))
    } else {
        let sha = clean_commit(commit);
        (sha, sha.map(|s| (BUILD_SOURCE, s)))
    };
    About {
        licence: Link {
            label: LICENCE_LABEL,
            url: match reference {
                Some(r) => format!("{REPO}/blob/{r}/LICENSE"),
                None => GNU_GPL3.to_string(),
            },
        },
        source: source.map(|(label, r)| Link {
            label,
            url: format!("{REPO}/tree/{r}"),
        }),
    }
}

/// This build's links, worked out once: the tag `build.rs` embedded and the commit the engine embedded.
pub fn current() -> &'static About {
    static ABOUT: OnceLock<About> = OnceLock::new();
    ABOUT.get_or_init(|| about(env!("SDC_RELEASE_TAG"), engine::manifest::engine_commit()))
}

/// A link that opens in the browser through the model's shell queue (the GUI has no `links` feature, AG34).
fn link(ui: &mut egui::Ui, shell: &mut Vec<ShellRequest>, l: &Link) {
    let r = ui.link(l.label).on_hover_ui(|ui| {
        ui.label(&l.url);
    });
    if r.clicked() {
        shell.push(ShellRequest::Url(l.url.clone()));
    }
}

pub fn draw(ctx: &egui::Context, model: &mut AppModel) {
    draw_with(ctx, model, current());
}

/// [`draw`] for the given links (tests pass each build kind).
pub fn draw_with(ctx: &egui::Context, model: &mut AppModel, about: &About) {
    let shell = &mut model.shell;
    let (k, clicked) = dialog(
        ctx,
        "about",
        true,
        420.0,
        ABOUT_TITLE,
        &[(CLOSE, Role::Default, true)],
        |ui| {
            ui.label(COPYRIGHT);
            ui.label(NO_WARRANTY);
            link(ui, shell, &about.licence);
            ui.add_space(ui.spacing().item_spacing.y);
            ui.strong(THIRD_PARTY_HEADING);
            ui.label(BC7_NOTICE);
            ui.label(BC6H_NOTICE);
            ui.label(FORKS_NOTICE);
            ui.add_space(ui.spacing().item_spacing.y);
            match &about.source {
                Some(l) => link(ui, shell, l),
                None => {
                    ui.weak(SOURCE_UNAVAILABLE);
                }
            }
        },
    );
    if clicked.is_some() || k.cancel || k.enter {
        model.dialog = None;
    }
}
