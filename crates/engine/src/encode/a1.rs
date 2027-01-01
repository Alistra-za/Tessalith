//! Which BC7 jobs encode with per-block direction weights (A1, Note NL) or with the signed partition estimate (Note
//! PC4), the `bc7e_fixes` name each job records, and the per-block weight tuple.
use super::BLOCK_TEXELS;
use crate::config::{AlphaPolicy, Bc7Weights, Effort, Format, Profile, Subtype};
use crate::policy::ResolvedJob;

/// A row of the admitted-route table (Note NL1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum A1Row {
    PbrNormal,
    CoatNormal,
    /// `normal` with `alpha.policy = remove`; a `normal` with any other policy (`n_spec`) has no row.
    NormalRemove,
}

/// The admitted cells (Note NL1, measured in A1 r2 Task 3). Ultrafast is never admitted.
pub const A1_ADMITTED: [(A1Row, Effort); 9] = [
    (A1Row::PbrNormal, Effort::Fast),
    (A1Row::PbrNormal, Effort::Default),
    (A1Row::PbrNormal, Effort::Max),
    (A1Row::CoatNormal, Effort::Fast),
    (A1Row::CoatNormal, Effort::Default),
    (A1Row::CoatNormal, Effort::Max),
    (A1Row::NormalRemove, Effort::Fast),
    (A1Row::NormalRemove, Effort::Default),
    (A1Row::NormalRemove, Effort::Max),
];

/// The route a BC7 output took, which its `bc7e_fixes` tag names (Notes NL4, PC4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Bc7Route {
    /// Per-block direction weights (an admitted cell).
    Nm,
    /// A packed data map (A1-C14), encoded as `Std` is.
    Pdm,
    /// A data map at Max whose alpha is opaque for certain, or holds data: partitions ranked by the signed estimate
    /// (Notes PC4, PC6).
    PdmSigned,
    #[default]
    Std,
}

impl Bc7Route {
    /// In the order of `encoders_sys::Versions::bc7e_fixes`.
    pub const ALL: [Bc7Route; 4] = [
        Bc7Route::Nm,
        Bc7Route::Pdm,
        Bc7Route::Std,
        Bc7Route::PdmSigned,
    ];

    /// The `bc7e_fixes` name. A route takes the next kernel revision only when its own bytes change, so that only the
    /// files it wrote age.
    pub const fn name(self) -> &'static str {
        match self {
            Bc7Route::Nm => "bc7e-r1-nm",
            Bc7Route::Pdm => "bc7e-r1-pdm",
            Bc7Route::Std => "bc7e-r1-std",
            Bc7Route::PdmSigned => "bc7e-r2-pdm",
        }
    }
}

fn row(p: &Profile) -> Option<A1Row> {
    match p.subtype {
        Subtype::PbrNormal => Some(A1Row::PbrNormal),
        Subtype::CoatNormal => Some(A1Row::CoatNormal),
        Subtype::Normal if p.alpha.policy == AlphaPolicy::Remove => Some(A1Row::NormalRemove),
        _ => None,
    }
}

const TERRAIN: &[u8] = b"textures/terrain/";

/// R2-2: terrain LOD textures are drawn by the land LOD shader, which A1 was not measured for.
// shortcut: reads the game path, so an input moved across a `textures` folder changes the route of the same file; fold
// the terrain classification into the route name if that is ever reported.
fn terrain(game_path: &str) -> bool {
    game_path
        .as_bytes()
        .get(..TERRAIN.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(TERRAIN))
}

const LANDSCAPE: &[u8] = b"textures/landscape/";

/// R2-3: a `normal` under `textures/landscape/` is read by the Landscape shader, which A1 was not measured for. Read
/// from the game path, never the set's shader pick, which only the GUI sends (Note NR12).
fn landscape_normal(row: A1Row, game_path: &str) -> bool {
    row == A1Row::NormalRemove
        && game_path
            .as_bytes()
            .get(..LANDSCAPE.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(LANDSCAPE))
}

/// Notes PC4, PC6: the signed partition estimate is measured at Max on `rmaos`, generic data and the complex `_m` with
/// data in alpha, and on opaque `rmaos` and generic data. `skin_rfaos` and the opaque `_m` take it on the same estimate,
/// unmeasured. The kernel takes it only in a linear encode with equal R, G and B weights. An RDO level keeps the stock
/// route, as Note NR2 has it for `Nm` (the complex `_m` has no RDO class, so `encoder.rdo` leaves it signed).
fn signed(p: &Profile, effort: Effort, opaque_or_data: bool) -> bool {
    p.format == Format::Bc7
        && effort == Effort::Max
        && matches!(
            p.subtype,
            Subtype::Rmaos | Subtype::SkinRfaos | Subtype::ComplexMaterial | Subtype::GenericData
        )
        && opaque_or_data
        && !p.encoder.perceptual
        && matches!(p.encoder.bc7_weights, None | Some(Bc7Weights::Linear))
        && crate::rdo::lambda(p).is_none()
}

/// The route `job` takes at `effort`: `PdmSigned` where [`signed`] holds, else [`unsigned_route_at`].
pub fn route_at(job: &ResolvedJob, effort: Effort) -> Bc7Route {
    profile_route(
        &job.profile,
        &job.game_path,
        effort,
        job.opaque_alpha || job.data_alpha,
    )
}

/// The route `job` takes at `effort` without the signed estimate: what 3.5.0 recorded for a job that takes it now.
///
/// Notes NL1, NL4: `Nm` for an admitted (row, effort) cell under the job conditions (BC7, not perceptual, not under
/// `textures/terrain/`, not a `normal` under `textures/landscape/`; any target, Note NR3b), else `Pdm` for a BC7
/// `rmaos`, `skin_rfaos` or `complex_material`, else `Std` (every non-BC7 output included). A cell whose RDO has a level is `Std`: RDO over the weighted route overran the angle budget
/// (Note NR2).
pub(crate) fn unsigned_route_at(job: &ResolvedJob, effort: Effort) -> Bc7Route {
    profile_route(&job.profile, &job.game_path, effort, false)
}

/// A finished DDS has no game path. Its retained alpha is opaque or data.
pub(crate) fn profile_route(
    p: &Profile,
    game_path: &str,
    effort: Effort,
    opaque_or_data: bool,
) -> Bc7Route {
    if signed(p, effort, opaque_or_data) {
        return Bc7Route::PdmSigned;
    }
    if p.format != Format::Bc7 {
        return Bc7Route::Std;
    }
    let admitted = row(p)
        .is_some_and(|r| A1_ADMITTED.contains(&(r, effort)) && !landscape_normal(r, game_path))
        && !p.encoder.perceptual
        && crate::rdo::lambda(p).is_none()
        && !terrain(game_path);
    if admitted {
        Bc7Route::Nm
    } else if matches!(
        p.subtype,
        Subtype::Rmaos | Subtype::SkinRfaos | Subtype::ComplexMaterial
    ) {
        Bc7Route::Pdm
    } else {
        Bc7Route::Std
    }
}

/// The route `job` encodes with, at its own effort. Runs once per file; the export records the value it encoded with.
pub fn route(job: &ResolvedJob) -> Bc7Route {
    route_at(job, job.profile.encoder.effort)
}

/// The tuple's alpha weight N: an `alphaN` setting's N, else 1 (O5: `linear` and unset give 1).
pub(super) fn alpha_n(p: &Profile) -> u32 {
    p.encoder.bc7_weights.map_or(1, |w| w.weights()[3])
}

/// Q16 fixed point for the unit components.
const Q: u64 = 65_536;
/// The squared length of 16 unit vectors summed in Q16: the arithmetic mean's normaliser.
const MEAN_NORM_SQUARED: u64 = (BLOCK_TEXELS as u64 * Q).pow(2);

/// `|value| / sqrt(squared_norm)` in Q16, rounded half up, with `value`'s sign. Integer only, so every CPU agrees.
fn unit_component(value: i32, squared_norm: u64) -> i64 {
    let numerator = (u64::from(value.unsigned_abs()) * Q).pow(2);
    let floor = (numerator / squared_norm).isqrt();
    let rounded = floor + u64::from(4 * numerator >= squared_norm * (2 * floor + 1).pow(2));
    i64::from(value.signum()) * rounded as i64
}

/// One block's weights `[q_r, q_g, q_b, 100·N]` (Note NL2): each texel's RGB read as a signed direction
/// `2·byte − 255`, made unit, summed per channel as `S_c`; `q_c = max(5, round(100·(1 − (S_c / 16)²)))`. A channel
/// the block's directions agree on gets a low weight. Runs once per block.
pub(super) fn tuple(block: &[[u8; 4]], alpha_n: u32) -> [u32; 4] {
    debug_assert_eq!(block.len(), BLOCK_TEXELS);
    let mut sum = [0i64; 3];
    for &[r, g, b, _] in block {
        let signed = [r, g, b].map(|byte| 2 * i32::from(byte) - 255);
        // Each value is odd, so the norm is never 0.
        let squared_norm = signed.iter().map(|v| v.pow(2) as u64).sum();
        for (total, value) in sum.iter_mut().zip(signed) {
            *total += unit_component(value, squared_norm);
        }
    }
    let [r, g, b] = sum.map(|component| {
        let v = component.unsigned_abs().pow(2);
        ((100 * (MEAN_NORM_SQUARED - v) + MEAN_NORM_SQUARED / 2) / MEAN_NORM_SQUARED).max(5) as u32
    });
    [r, g, b, alpha_n * 100]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hand values (A1 r1 Task 1, `a1_weights.rs`): flat, two opposite halves, and a mixed block at alpha 16.
    #[test]
    fn tuple_hand_values() {
        let flat = [128, 128, 255, 255];
        assert_eq!(tuple(&[flat; 16], 1), [100, 100, 5, 100]);
        let mut block = [flat; 16];
        block[8..].fill([127, 127, 0, 255]);
        assert_eq!(tuple(&block, 1), [100, 100, 100, 100]);
        block[8..].fill([255, 128, 128, 0]);
        assert_eq!(tuple(&block, 16), [75, 100, 75, 1600]);
        // Red is 99.49994 by direct floating point, which rounds to 99; the Q16 sum is the rule and gives 100.
        assert_eq!(tuple(&[[135, 144, 232, 255]; 16], 1), [100, 98, 5, 100]);
    }

    #[test]
    fn names_are_the_encoders_crates() {
        assert_eq!(
            Bc7Route::ALL.map(Bc7Route::name),
            encoders_sys::versions().bc7e_fixes
        );
    }

    /// Note PC6: perceptual keeps a job off the signed route, whichever fact it has. Validation refuses perceptual on all
    /// four types (`MixedPacked`), so no planned job can show it; the job is built by hand. Catches the perceptual
    /// condition of `signed` dropped.
    #[test]
    fn a_perceptual_job_never_takes_the_signed_route() {
        use crate::config::Target;
        use crate::discover::{InputFile, InputKind};
        use crate::policy::JobStatus;
        let input = InputFile {
            path: "a.png".into(),
            rel: "a.png".into(),
            game_path: "textures/a/x.png".into(),
            output: "a.dds".into(),
            kind: InputKind::Image,
            real_rel: None,
        };
        let registry = crate::presets::PresetRegistry::builtin().unwrap();
        for subtype in [
            Subtype::Rmaos,
            Subtype::SkinRfaos,
            Subtype::ComplexMaterial,
            Subtype::GenericData,
        ] {
            for (opaque_alpha, data_alpha) in [(true, false), (false, true), (true, true)] {
                let mut profile = registry.profile("cs-max", Target::Cs, subtype).unwrap();
                profile.format = Format::Bc7;
                profile.encoder.effort = Effort::Max;
                let mut job = ResolvedJob::from_input(&input, "x", profile, JobStatus::Ready);
                (job.opaque_alpha, job.data_alpha) = (opaque_alpha, data_alpha);
                let what = format!("{subtype:?} {opaque_alpha} {data_alpha}");
                assert_eq!(route(&job), Bc7Route::PdmSigned, "{what}: premise");
                job.profile.encoder.perceptual = true;
                assert_ne!(route(&job), Bc7Route::PdmSigned, "{what}");
            }
        }
    }

    #[test]
    fn terrain_is_a_prefix_of_the_game_path() {
        for (path, want) in [
            ("textures/terrain/tamriel/tamriel.4.0.0_n.dds", true),
            ("Textures/Terrain/x_n.dds", true),
            ("textures/terrainx/x_n.dds", false),
            ("textures/landscape/x_n.dds", false),
            ("textures/terrain", false),
            ("x/textures/terrain/x_n.dds", false),
        ] {
            assert_eq!(terrain(path), want, "{path}");
        }
    }
}
