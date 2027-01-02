//! Pure field logic for the settings panel (M3a spec §2.4): labels, options, locks, provenance.
use engine::config::*;
use engine::pack::ChannelSource;
use engine::policy::{JobStatus, Need, Provenance, ResolvedJob};
use engine::presets::AlphaContent;
use engine::suggest::Confidence;
use serde_json::Value;

/// The format and tag checked against the author's allowed choices (Note NH).
pub(crate) fn requested_pair(profile: &Profile) -> (Format, ColorTag) {
    let format = if profile.stores_bc3_colour_as_bc1() {
        Format::Bc3
    } else {
        profile.format
    };
    (format, profile.color.tag)
}

pub(crate) const BC3_STORAGE_LABEL: &str = "BC1 (from BC3)";

/// The editable fields, with the label each row shows (Note JI3: the drawer's DDS header and Size rows included). The
/// panel draws them by group (`panel_groups::panel_group`, in `PanelGroup::ALL` order), in this order within a group.
pub const FIELDS: [(&str, &str); 24] = [
    ("subtype", "Texture type"),
    // Note IA2: shown only for `msn` (`hidden_reason`).
    (MSN_SOURCE, "Baked in"),
    ("alpha.policy", "Alpha"),
    ("alpha.threshold", "Threshold"),
    ("alpha.compare", "Comparison"),
    ("alpha.keep_hidden_color", "Keep hidden colour"),
    ("mips.coverage", "Coverage"),
    // Note FM: shown only for BC1 (`hidden_reason`).
    ("encoder.bc1_alpha", "1-bit alpha"),
    ("alpha.parallax", "Enable parallax"),
    // Notes PU, PS4: both shown only for a type a bake can write (`hidden_reason`).
    (VARIANCE_BAKE, "Variance bake"),
    (BAKE_LIMIT, "Bake limit"),
    ("mips.normal_base", "Normal base level"),
    ("format", "Format"),
    // Note LQ2: the colour rows sit in Compression; this is their place in the `FIELDS` order.
    ("color.tag", "DDS tag"),
    ("color.content", "Input content"),
    ("encoder.effort", "Effort"),
    (WEIGHTING, "BC7 weighting"),
    // Note NF4: BC1 and BC3 pick Perceptual or Channel weighted here (`hidden_reason`), as BC7 does in its row.
    (BC1_WEIGHTING, BC1_WEIGHTING_LABEL),
    ("encoder.rdo", "Archive size"),
    // Task 6g (Note LR, LR8): R, G, B and A in one row, over `GUARD_FIELDS`.
    (CHANNEL_GUARD, "Channel guard"),
    ("header", "DDS header"),
    // Note JI3: the Size group (`panel_groups::panel_group`).
    ("resize", "Resize"),
    ("resize_relative_to", "Relative to"),
    ("resize_floor", "Size floor"),
];

pub(crate) const RDO_LEVELS: [(RdoLevel, &str, &str); 4] = [
    (RdoLevel::Off, "off", "Off"),
    (RdoLevel::Light, "light", "Light"),
    (RdoLevel::Balanced, "balanced", "Balanced"),
    (RdoLevel::Strong, "strong", "Strong"),
];

pub(crate) fn rdo_id(level: RdoLevel) -> &'static str {
    RDO_LEVELS[level as usize].1
}

pub(crate) fn rdo_label(level: RdoLevel) -> &'static str {
    RDO_LEVELS[level as usize].2
}

pub(crate) const RDO_HELP: &str = "Makes textures pack smaller in a BSA for a small, measured quality loss. Balanced stops where more loss stops paying off. Off writes the textures as before.";

/// The model-space normal's baker row (Note IA2), in the Normal map group.
pub const MSN_SOURCE: &str = "channels.msn_source";

/// The switch of the normal-variance bake (Note PU), on the texture whose roughness or gloss it writes. Its default is the
/// type's own, so its value is read through `Profile::bakes_variance`, never from the serialised profile.
pub const VARIANCE_BAKE: &str = "mips.variance_bake";

/// The limit on what the normal-variance bake adds (Note PS4), on the texture whose roughness or gloss it writes.
pub const BAKE_LIMIT: &str = "mips.bake_clamp";

/// Hover text of the BC1/BC3 weighting row's Perceptual entry (FM42, Note NF4) and of the preset editor's BC7
/// Perceptual tick.
pub const PERCEPTUAL_HOVER: &str =
    "On: colour error is weighted by luma (Rec.709), so brightness keeps more detail and colour a little less. Colour maps without data alpha only";

/// The BC7 weighting row (DECISIONS Note CP): one dropdown over `encoder.perceptual` and `encoder.bc7_weights`.
pub const WEIGHTING: &str = "encoder.bc7_weights";

/// The Channel guard row (Note LR, LR8): four ticks over `GUARD_FIELDS`. A row id like `WEIGHTING`: never written to
/// `[files]` itself, and not in `all_fields`.
pub const CHANNEL_GUARD: &str = "encoder.channel_guard";

/// The Channel guard row's four fields, in the order of its ticks (R, G, B, A), with the label each has in the bulk
/// panel and Copy settings. A is `alpha.exact_opaque`, where the engine stores it. Kept in `all_fields` so lookups,
/// bulk labels and Copy settings keep every field, as `SEARCH_FIELDS` is (Note JI4, FM44).
pub const GUARD_FIELDS: [(&str, &str); 4] = [
    ("encoder.channel_guard.r", "Channel guard R"),
    ("encoder.channel_guard.g", "Channel guard G"),
    ("encoder.channel_guard.b", "Channel guard B"),
    ("alpha.exact_opaque", "Channel guard A"),
];

/// A hand-written spelling of the A field that the same entry must not keep beside `alpha.exact_opaque` (the engine
/// refuses two keys that disagree; `overrides::CHANNEL_GUARD_A`).
pub const GUARD_A_ALIAS: &str = "encoder.channel_guard.a";

/// The tick letters, in `GUARD_FIELDS` order.
pub const GUARD_LETTERS: [&str; 4] = ["R", "G", "B", "A"];

/// Hover of the A tick (owner, BC7-O29 (c)).
pub const GUARD_A_HOVER: &str = "On: fully opaque 4x4 blocks decode as exactly 255 in BC7, and blocks whose alpha is 0 throughout as exactly 0. Where only part of a block is 0 or 255, the encoder keeps it when it can, ahead of R, G and B.";

/// Hover of the R, G and B ticks.
pub const GUARD_RGB_HOVER: &str = "On: where this channel is exactly 0 or exactly 255 across part of a block, BC7 keeps that value wherever the encoder can. With several channels on, A wins, then G, then B, then R.";

/// Help of the Channel guard row, on its label and its `?` (owner, BC7-O30): one guarded channel at a time, the
/// priority order, and what a channel guarded flat at 255 costs another.
pub const GUARD_HELP: &str = "Keeps a channel's flat 0 or 255 exact in BC7 where the encoder can, such as G for metalness in an _rmaos. Tick the one channel you need exact: the design assumes one guarded channel at a time, and if you tick several you sort out the trade-offs yourself. When blocks clash, the priority is A, then G, then B, then R. A channel guarded flat at 255 can stop texels of another channel reaching the opposite end, an exact 0.";

/// Why the A tick of a complex `_m` or an env mask written as BC7 cannot be turned off (`ALPHA-EXACT-OFF-M`).
pub const GUARD_A_LOCK: &str = "this map keeps alpha 0 and 255 exact wherever the encoder can, and opaque alpha exactly 255: PGPatcher and ENB read it (ALPHA-EXACT-OFF-M)";

pub(crate) const FIXED_BY_TYPE: &str = "fixed for this type";

/// A stays off for a normal's X in alpha. A BC7 complex material or env mask keeps it on once enabled.
pub fn guard_channel_lock(p: &Profile, channel: char) -> Option<&'static str> {
    if channel == 'A' && p.subtype.info().normal_ag() {
        return Some(FIXED_BY_TYPE);
    }
    (channel == 'A' && p.format == Format::Bc7 && p.subtype.is_m_map() && p.alpha.exact_opaque)
        .then_some(GUARD_A_LOCK)
}

/// The BC7 weighting row's options: the row's value, its label, its hover text.
pub const WEIGHTING_OPTIONS: [(&str, &str, &str); 8] = [
    ("linear", "Linear", "Linear: every channel counts the same (the default)."),
    (
        "perceptual",
        "Perceptual",
        "Perceptual: bc7e's own weights, colour error as the eye sees it; colour maps without data alpha only.",
    ),
    (
        "alpha2",
        "Alpha ×2",
        "Alpha ×2: a light lean towards alpha accuracy, for little colour cost.",
    ),
    (
        "alpha4",
        "Alpha ×4",
        "Alpha ×4: a moderate lean towards alpha accuracy, between ×2 and ×8.",
    ),
    (
        "alpha8",
        "Alpha ×8",
        "Alpha ×8: favours alpha accuracy over colour; an alternative to BC3 for delicate alpha. On colour it costs about 1 dB of RGB per 2 dB of alpha gained.",
    ),
    (
        "alpha16",
        "Alpha ×16",
        "Alpha ×16 gives alpha errors sixteen times the weight of each RGB channel.",
    ),
    (
        "alpha32",
        "Alpha ×32",
        "Alpha ×32: stronger alpha priority than ×16, for alpha that matters more than colour; a small alpha gain over ×16 for more colour cost.",
    ),
    (
        "alpha64",
        "Alpha ×64",
        "Alpha ×64: the strongest alpha priority; alpha first, colour last.",
    ),
];

/// The BC1/BC3 weighting row (Note NF4): one dropdown over `encoder.perceptual` and `encoder.bc1_weights`, as the BC7
/// row is over `encoder.bc7_weights`.
pub const BC1_WEIGHTING: &str = "encoder.bc1_weights";

/// The BC1/BC3 weighting row's label, in `FIELDS` and the preset editor (a direct read there, every frame).
pub const BC1_WEIGHTING_LABEL: &str = "BC1/BC3 weighting";

/// The BC1/BC3 weighting row's options: the row's value, its label, its hover text.
pub const BC1_WEIGHTING_OPTIONS: [(&str, &str, &str); 3] = [
    ("linear", "Linear", "Linear: every channel counts the same (the default)."),
    ("perceptual", "Perceptual", PERCEPTUAL_HOVER),
    (
        "channel",
        "Channel weighted",
        "Channel weighted: for packed maps of three or more channels, such as _rmaos. Usually keeps more roughness and AO detail, at the cost of metallic accuracy.",
    ),
];

/// Why Channel weighted cannot be picked on BC1 with 1-bit alpha: the engine ignores the weights there (Note NF4).
pub const BC1_CHANNEL_LOCK: &str = "1-bit alpha BC1 keeps the plain or perceptual weights";

/// Why Channel weighted cannot be picked outside a packed map of three or more channels (Note NR4).
pub const BC1_CHANNEL_PACKED_LOCK: &str =
    "Channel weighted is only for packed maps of three or more channels, such as _rmaos";

/// Whether `field` is one of the two weighting rows (BC7's, Note CP; BC1/BC3's, Note NF4): a dropdown over
/// `encoder.perceptual` and the row's own weights field, which is also the row's id.
pub fn is_weighting(field: &str) -> bool {
    field == WEIGHTING || field == BC1_WEIGHTING
}

/// The `'static` id of the weighting row `field` (`is_weighting`); BC7's for any other field.
pub fn weighting_row_id(field: &str) -> &'static str {
    if field == BC1_WEIGHTING {
        BC1_WEIGHTING
    } else {
        WEIGHTING
    }
}

/// The weighting row `field`'s options (`is_weighting`); BC7's for any other field.
pub fn weighting_options(field: &str) -> &'static [(&'static str, &'static str, &'static str)] {
    if field == BC1_WEIGHTING {
        &BC1_WEIGHTING_OPTIONS
    } else {
        &WEIGHTING_OPTIONS
    }
}

/// Whether the weighting row `row` applies to format `f`: BC1/BC3's to BC1 and BC3, BC7's to BC7. It hides elsewhere.
pub fn weighting_applies(row: &str, f: Format) -> bool {
    if row == BC1_WEIGHTING {
        matches!(f, Format::Bc1 | Format::Bc3)
    } else {
        f == Format::Bc7
    }
}

/// The weighting row `p`'s format shows: BC1/BC3's on BC1 and BC3, else BC7's (hidden off BC7).
pub fn weighting_row(p: &Profile) -> &'static str {
    if weighting_applies(BC1_WEIGHTING, p.format) {
        BC1_WEIGHTING
    } else {
        WEIGHTING
    }
}

/// Why the weighting option `v` cannot be picked for `p`: Perceptual keeps the old Perceptual row's lock; Channel
/// weighted (only BC1/BC3's row has it) is off on BC1 with 1-bit alpha.
pub fn weighting_option_lock(target: Target, p: &Profile, v: &str) -> Option<&'static str> {
    match v {
        "perceptual" => field_lock(target, p, "encoder.perceptual"),
        "channel" => (!p.bc1_channel_subtype())
            .then_some(BC1_CHANNEL_PACKED_LOCK)
            .or_else(|| p.bc1_one_bit_alpha().then_some(BC1_CHANNEL_LOCK)),
        _ => None,
    }
}

/// The hover when Alpha is Cutout or Blend, or Data over an alpha that is not empty (Note NR5).
pub const LANDSCAPE_BC1_LOCK: &str =
    "Landscape BC1 needs Alpha set to Remove, or to Data with an alpha that is empty or all white";
/// The hover when Data holds and a swizzle makes the alpha, and it is not empty.
pub const LANDSCAPE_BC1_SWIZZLE_LOCK: &str =
    "The swizzle makes the alpha. Landscape BC1 needs Alpha set to Remove, or an alpha that is empty or all white";

/// Note NR5: why BC1 cannot be picked for the landscape diffuse `job`: its alpha is the snow mask, so BC1 needs it
/// removed or the written alpha gone, the engine's own test (`policy::alpha_gone`, which FMT-LANDSCAPE-BC1 reads, so
/// a swizzle's alpha is judged by its colour lane). `alpha_is_gone` is not used: it holds back an alpha from elsewhere,
/// but a helper fills only a diffuse, albedo or skin albedo (`helper::plan::accepts`) and a recipe is no landscape
/// diffuse, so only a swizzle can reach this type. The reason names the cause: the policy, the swizzle, or (Data, an
/// unread source, `analysis` `None`) `NO_SOURCE_FACTS`; an unread source is locked unless the alpha is removed.
pub fn landscape_bc1_lock(
    job: &ResolvedJob,
    analysis: Option<&engine::analyse::Analysis>,
    pick: Format,
) -> Option<&'static str> {
    let p = &job.profile;
    if !p.subtype.is_landscape_diffuse()
        || pick != Format::Bc1
        || p.alpha.policy == AlphaPolicy::Remove
        || analysis.is_some_and(|a| engine::policy::alpha_gone(p, a))
    {
        return None;
    }
    let swizzled = p
        .channels
        .swizzle
        .as_deref()
        .is_some_and(|s| s.chars().nth(3) != Some('a'));
    Some(match (p.alpha.policy, analysis) {
        (AlphaPolicy::Data, None) => NO_SOURCE_FACTS,
        (AlphaPolicy::Data, Some(_)) if swizzled => LANDSCAPE_BC1_SWIZZLE_LOCK,
        _ => LANDSCAPE_BC1_LOCK,
    })
}

/// Note NC5 (P5): why BC6H is not offered on a colour map whose source Tessalith has no facts for yet (no plan has
/// landed, or a derived job).
pub const NO_SOURCE_FACTS: &str = "Tessalith hasn't read this source yet";

/// Note NC5: why the format `pick` cannot be picked for a texture of sub-type `st` under `target` whose source facts
/// are `source` and `alpha`: FMT-BC6H-SOURCE's message (`engine::policy::bc6h_source_fault`, the one rule), or
/// `NO_SOURCE_FACTS` where the rule applies and a fact is missing. `st` is the sub-type as the document stands.
pub fn format_option_lock(
    target: Target,
    st: Subtype,
    source: Option<&engine::image::SourceInfo>,
    alpha: Option<AlphaContent>,
    pick: Format,
) -> Option<String> {
    use engine::policy::bc6h_source_fault;
    match (source, alpha) {
        (Some(info), Some(a)) => bc6h_source_fault(st, target, pick, info, a).map(|f| f.reason()),
        // P5: the rule's own scope, asked with the source it refuses most (8-bit, varying alpha): no second copy of
        // which types, targets and formats it covers.
        _ => bc6h_source_fault(st, target, pick, &UNREAD_SOURCE, AlphaContent::Varying)
            .map(|_| NO_SOURCE_FACTS.to_string()),
    }
}

/// The source `format_option_lock` asks the rule about when a texture has no facts yet.
const UNREAD_SOURCE: engine::image::SourceInfo = engine::image::SourceInfo {
    bit_depth: 8,
    channels: 4,
    has_alpha: true,
    is_float: false,
    stored_half: false,
    reread: false,
};

/// What picking `pick` on the weighting row `row` writes into a texture's own entry, as (`encoder.perceptual`, the
/// row's weights field); `None` clears that key. `p` is the texture's resolved profile, `own_*` its own values. `p` is
/// `None` where no profile proves what is inherited: then both fields are written (Note PB6).
/// Note CP10: an inherited perceptual or weighting is overridden explicitly (`perceptual = false`, weights
/// `"linear"`); with nothing inherited, Linear clears both. An own `false` / `"linear"` is such an override, so it
/// stands for an inherited value. Perceptual sets `true` and clears the weights.
pub fn weighting_writes(
    row: &str,
    pick: &str,
    p: Option<&Profile>,
    own_p: Option<&Value>,
    own_w: Option<&Value>,
) -> (Option<Value>, Option<Value>) {
    let inherited_p = match own_p {
        None => p.is_none_or(|p| p.encoder.perceptual),
        Some(v) => p.is_none() || *v == Value::Bool(false),
    };
    let inherited_w = (row == WEIGHTING && p.is_some_and(|p| p.subtype.is_custom()))
        || match own_w {
            None if row == BC1_WEIGHTING => p
                .and_then(|p| p.encoder.bc1_weights)
                .is_some_and(|w| w != engine::config::Bc1Weights::Linear),
            None => p
                .and_then(|p| p.encoder.bc7_weights)
                .is_some_and(|w| w != engine::config::Bc7Weights::Linear),
            Some(v) => v.as_str() == Some("linear"),
        };
    match pick {
        "perceptual" => (Some(Value::Bool(true)), None),
        "linear" if inherited_p || inherited_w => {
            (Some(Value::Bool(false)), Some(Value::from("linear")))
        }
        "linear" => (None, None),
        w => (
            inherited_p.then_some(Value::Bool(false)),
            Some(Value::from(w)),
        ),
    }
}

/// Show the active pick, falling back to the type file's RGBA weights or equal weights.
/// A Channel pick 1-bit alpha makes inert still shows as
/// Channel (Note NF4: ENC-BC1-WEIGHTS-IGNORED says why).
pub fn weighting_value(row: &str, p: &Profile) -> Value {
    use engine::config::Bc1Weights;
    if p.encoder.perceptual {
        return Value::from("perceptual");
    }
    if row == BC1_WEIGHTING {
        // The serde names, as `BC1_WEIGHTING_OPTIONS` lists them; a new variant fails to compile here.
        return Value::from(match p.encoder.bc1_weights {
            None | Some(Bc1Weights::Linear) => "linear",
            Some(Bc1Weights::Channel) => "channel",
        });
    }
    if let Some(w) = p.encoder.bc7_weights {
        return serde_json::json!(w);
    }
    if let Some([r, g, b, a]) = p.subtype.definition().and_then(|d| d.weights) {
        return Value::from(format!("{r}, {g}, {b}, {a}"));
    }
    Value::from("linear")
}

/// The encoder search fields, which the Effort row writes on the formats that read them (Note JI4). Kept in
/// `all_fields` so lookups, bulk labels and Copy settings (FM44) keep every field.
pub const SEARCH_FIELDS: [(&str, &str); 2] = [
    ("encoder.bc45_search_radius", "BC4/BC5 search radius"),
    ("encoder.bc1_search", "BC1/BC3 search"),
];

/// Note JI4: the Effort row on a BC3 texture, which reads both search fields. A row id like `WEIGHTING`: never
/// written to `[files]` itself, and not in `all_fields`.
pub const BC3_SEARCH: &str = "encoder.bc3_search";

/// Spec goal 4, BC3 row: (choice, encoder.bc1_search, encoder.bc45_search_radius).
pub const BC3_CHOICES: [(&str, &str, &str); 3] = [
    ("fast", "fast", "fast"),
    ("default", "default", "default"),
    ("max", "default", "max"),
];

/// Note JI4: the BC3 row's value for a pair no `BC3_CHOICES` entry names (shown, never written).
pub const BC3_CUSTOM: &str = "custom";

/// Note JI4: why the Effort row is greyed on a format no encoder search reads.
pub const NO_SEARCH: &str = "this format has no search setting";

/// Note JI4: every field the Effort row can write (`effort_field`'s answers).
pub const EFFORT_FIELDS: [&str; 4] = [
    "encoder.effort",
    "encoder.bc45_search_radius",
    "encoder.bc1_search",
    BC3_SEARCH,
];

/// Note JI4: the field the Effort row writes for `p`'s format, or `None` where no encoder search runs.
pub fn effort_field(p: &Profile) -> Option<&'static str> {
    match p.format {
        Format::Bc7 | Format::Bc6hUf16 => Some("encoder.effort"),
        Format::Bc4 | Format::Bc5 => Some("encoder.bc45_search_radius"),
        Format::Bc1 => Some("encoder.bc1_search"),
        Format::Bc3 => Some(BC3_SEARCH),
        _ => None,
    }
}

/// The (bc1_search, radius) pair `p` resolves to, as serde names.
pub fn bc3_pair(p: &Profile) -> (&'static str, &'static str) {
    (
        match p.encoder.bc1_search {
            Bc1Search::Fast => "fast",
            Bc1Search::Default => "default",
        },
        match p.encoder.bc45_search_radius {
            SearchRadius::Fast => "fast",
            SearchRadius::Default => "default",
            SearchRadius::Max => "max",
        },
    )
}

pub(crate) fn bc3_choice(bc1: &str, radius: &str) -> Option<&'static str> {
    BC3_CHOICES
        .iter()
        .find_map(|&(id, b, r)| (b == bc1 && r == radius).then_some(id))
}

pub(crate) fn effort_id(field: &str, p: &Profile) -> &'static str {
    let (bc1, radius) = bc3_pair(p);
    match field {
        "encoder.bc1_search" => bc1,
        "encoder.bc45_search_radius" => radius,
        BC3_SEARCH => bc3_choice(bc1, radius).unwrap_or(BC3_CUSTOM),
        _ => match p.encoder.effort {
            engine::config::Effort::Ultrafast => "ultrafast",
            engine::config::Effort::Fast => "fast",
            engine::config::Effort::Default => "default",
            engine::config::Effort::Max => "max",
        },
    }
}

/// Note NS9: what the bulk Effort row's `rung` ("fast", "default" or "max") writes on `p`: its `effort_field` and the
/// value that field takes (on BC3 the `BC3_CHOICES` id of the rung). `Err` is the reason the texture is skipped.
pub fn effort_write(p: &Profile, rung: &str) -> Result<(&'static str, Value), String> {
    let field = effort_field(p).ok_or_else(|| NO_SEARCH.to_string())?;
    let Some((id, _)) = super::labels::effort_choice(field, rung) else {
        let name = super::labels::effort_choice("encoder.effort", rung).map_or(rung, |c| c.1);
        return Err(format!("{} has no {name}", format_name(p.format)));
    };
    let id = if field == BC3_SEARCH {
        BC3_CHOICES
            .iter()
            .find(|c| c.0 == id)
            .and_then(|&(_, bc1, radius)| bc3_choice(bc1, radius))
            .ok_or_else(|| format!("BC3 has no {rung}"))?
    } else {
        id
    };
    Ok((field, Value::from(id)))
}

/// Note JI4: the texture panel's Effort row, labelled "Effort" on every format, over the field `effort_field` names.
/// On BC3 its value is the `BC3_CHOICES` choice the pair matches, else `"custom"`; its provenance is the radius's when
/// the radius is not `default`, else the BC1 search's when that is not, else the radius's (spec 4.5), and either
/// field in the texture's own entry marks it edited.
pub fn effort_view(target: Target, job: &ResolvedJob) -> FieldView {
    let Some(field) = effort_field(&job.profile) else {
        let mut v = views_of(&[("encoder.effort", "Effort")], target, job).remove(0);
        v.lock = Some(NO_SEARCH);
        return v;
    };
    if field != BC3_SEARCH {
        return views_of(&[(field, "Effort")], target, job).remove(0);
    }
    let (bc1, radius) = bc3_pair(&job.profile);
    let value = Value::from(bc3_choice(bc1, radius).unwrap_or(BC3_CUSTOM));
    let (bc1_f, radius_f) = ("encoder.bc1_search", "encoder.bc45_search_radius");
    let decided_by = if radius != "default" {
        radius_f
    } else if bc1 != "default" {
        bc1_f
    } else {
        radius_f
    };
    let prov = |f: &str| job.provenance.get(f).map(ToString::to_string);
    FieldView {
        field: BC3_SEARCH,
        label: "Effort",
        value,
        provenance: prov(decided_by).unwrap_or_else(|| "builtin".into()),
        edited: [bc1_f, radius_f]
            .iter()
            .any(|f| prov(f).as_deref() == Some("project_file")),
        lock: None,
    }
}

/// The cubemap section's fields in display order (Note DT7), in the groups `ui::cube_section` draws them in.
pub const CUBE_FIELDS: [(&str, &str); 16] = [
    ("cubemap.layout", "Layout"),
    ("cubemap.face_size", "Face size"),
    ("cubemap.vcross_negz_rotate", "Turn -Z upright"),
    ("cubemap.yaw", "Yaw"),
    ("cubemap.mirror", "Mirror east and west"),
    ("cubemap.face_rotate", "Face rotation"),
    ("cubemap.face_flip", "Face flip"),
    ("cubemap.exposure", "Exposure"),
    ("cubemap.brightness", "Brightness"),
    ("cubemap.contrast", "Contrast"),
    ("cubemap.midtones", "Midtones"),
    ("cubemap.saturation", "Saturation"),
    ("cubemap.tint", "Tint"),
    ("cubemap.highlight_clamp", "Highlight clamp"),
    ("cubemap.style", "Style"),
    ("cubemap.blur", "Blur"),
];

/// The cubemap section's field views (value, provenance, own entry, lock).
pub fn cube_views(target: Target, job: &ResolvedJob) -> Vec<FieldView> {
    views_of(&CUBE_FIELDS, target, job)
}

/// The mip level count: the Mipmaps group's tick box, and its Levels row under it (Note JI3).
pub const LEVELS_FIELD: (&str, &str) = ("mips.levels", "Levels");
/// The mip filter: a live combo in the basic Mipmaps group, each option locked by `filter_option_lock`.
pub const FILTER_FIELD: (&str, &str) = ("mips.filter", "Filter");

/// The mip filters a picker lists, in order, with their labels.
pub const FILTER_OPTIONS: [(MipFilter, &str); 4] = [
    (MipFilter::Box, "Box"),
    (MipFilter::Tent, "Tent"),
    (MipFilter::Mitchell, "Mitchell"),
    (MipFilter::Kaiser, "Kaiser"),
];
pub const EDGE_FIELD: (&str, &str) = ("mips.edge", "Edge");

/// "BC7": the one format-name table (AG130); `format_label` and the output size line read it.
pub fn format_name(format: Format) -> &'static str {
    match format {
        Format::Bc1 => "BC1",
        Format::Bc3 => "BC3",
        Format::Bc7 => "BC7",
        Format::Bc4 => "BC4",
        Format::Bc5 => "BC5",
        Format::Bc6hUf16 => "BC6H",
        Format::Rgba8 => "RGBA8",
        Format::Rgb8 => "RGB8",
        Format::R8 => "R8",
        Format::L16 => "L16",
        Format::Rg8 => "RG8",
        Format::Rgba16f => "RGBA16F",
    }
}

/// Note NZ7: the bits per pixel an open Format list shows beside `format`, of the DDS that is written: BC3 under a `p`
/// whose alpha is removed is stored as BC1 (Note NH). `None` is a list that names no one profile (a bulk edit). It clones
/// `p`: for an open list, not for a row.
pub fn bpp(format: Format, p: Option<&Profile>) -> usize {
    let stored = p.map_or(format, |p| {
        let mut p = p.clone();
        p.format = format;
        engine::policy::resolve_bc3_storage(&mut p);
        p.format
    });
    // 4x4 texels: one block, or 16 pixels.
    stored.pixel_format(false).level_size(4, 4) * 8 / 16
}

/// "BC7 · sRGB": the name and what the format stores.
pub fn format_label(format: Format, tag: ColorTag) -> String {
    let space = if tag == ColorTag::Srgb {
        "sRGB"
    } else {
        "linear"
    };
    let what = match format {
        Format::Bc1 | Format::Bc3 | Format::Bc7 => space.to_string(),
        Format::Bc4 => "linear (one channel)".into(),
        Format::Bc5 => "linear (two channels)".into(),
        // Note NC5: what BC6H and RGBA16F hold (linear or sRGB-encoded values) follows the sub-type and content, not
        // the format and tag this label knows, so it names the storage alone.
        Format::Bc6hUf16 => "half float".into(),
        Format::Rgba8 => format!("{space} (uncompressed)"),
        // Note FM38: written with a legacy header, which cannot carry the _SRGB tag, so always linear.
        Format::Rgb8 => "linear (uncompressed)".into(),
        Format::R8 => "linear (one channel, uncompressed)".into(),
        Format::L16 => "linear (one channel, 16-bit, uncompressed)".into(),
        Format::Rg8 => "linear (two channels, uncompressed)".into(),
        Format::Rgba16f => "half float (uncompressed)".into(),
    };
    format!("{} · {what}", format_name(format))
}

/// Note PA6: what a closed Format dropdown shows of [`format_label`]: the name and the space, without the description in
/// brackets, so one long description does not widen the column.
pub fn closed_format_label(format: Format, tag: ColorTag) -> String {
    let mut l = format_label(format, tag);
    l.truncate(l.find(" (").unwrap_or(l.len()));
    l
}

/// Appended to the label of a current value a picker keeps although the engine does not allow it.
pub const NOT_VALID: &str = " (not valid for this map)";

/// The (format, tag) pairs a format picker lists for `p` under `target`, labelled (owner, 2026-10-13): the pairs
/// the GUI allows (`format_rule::allowed`: the engine's, BC4, R8 or L16 for a grey map, Note VW), then the current
/// pair, marked `NOT_VALID`, when it is not one of them (only until the settled plan fixes it, or in a read-only
/// project, Note JG3).
pub fn encoding_options(target: Target, p: &Profile) -> Vec<((Format, ColorTag), String)> {
    options_as(p.subtype, target.into(), p, true)
}

/// Why an edit that reads the plan is off while one is out.
pub const PLAN_WAIT: &str = "Wait for the plan to finish";

/// [`encoding_options`] with the list of sub-type `st` in place of `p`'s own.
fn options_as(
    st: Subtype,
    target: super::Mode<'_>,
    p: &Profile,
    l16: bool,
) -> Vec<((Format, ColorTag), String)> {
    let cur = requested_pair(p);
    let allowed = super::format_rule::allowed(st, target);
    let stray = (!allowed.contains(&cur))
        .then(|| (cur, format!("{}{NOT_VALID}", format_label(cur.0, cur.1))));
    allowed
        .into_iter()
        .filter(|(f, _)| *f != Format::L16 || l16)
        .map(|(f, t)| ((f, t), format_label(f, t)))
        .chain(stray)
        .collect()
}

/// Note IP3: `format` on a Keep normal drops Z, which is CFG-INVALID and would lock the Normal base row, so a texture's
/// own picker does not offer it.
pub fn keeps_length(p: &Profile, format: Format) -> bool {
    p.mips.normal_base == NormalBase::Keep && p.subtype.needs_unit_base(format)
}

/// Whether the written alpha can hold more than the source's own: a swizzle fills it from a colour channel or with 0
/// (`ops::swizzle`), or a helper does (Note DY): of a loose texture (`fill`) or of a packed output, where it is the A
/// channel's source. The analysis says nothing about such an alpha.
fn alpha_from_elsewhere(job: &ResolvedJob) -> bool {
    let lane = job.profile.channels.swizzle.as_deref();
    let packed = job
        .pack
        .as_ref()
        .is_some_and(|p| matches!(p.channels[3], ChannelSource::Source { .. }));
    job.fill.is_some()
        || packed
        || lane.is_some_and(|s| !matches!(s.chars().nth(3), Some('a' | '1')))
}

/// Note NZ1: whether the facts of the plain `normal` `job` let a pick of BC5 or RG8 make it a `pbr_normal`: its set's
/// shader rebuilds Z, no set whose shader does not reads it (`read_by_non_pbr`, set on every sub-type), it would not be
/// on Keep as that type, and no alpha is lost. No shader pick or an unread source is no offer. The pickers and the write
/// guard ask `AppModel::retype_for`, which also reads the documents.
pub fn retypes_for_two_channels(job: &ResolvedJob, alpha: Option<AlphaContent>) -> bool {
    let p = &job.profile;
    p.subtype == Subtype::Normal
        && p.target == Target::Cs
        && !job.read_by_non_pbr
        && job.offer.unit_as_pbr_normal
        && job
            .shader
            .as_ref()
            .is_some_and(|s| s.shader.rebuilds_bc5_normal_z())
        && alpha.is_some_and(|a| {
            p.alpha.policy == AlphaPolicy::Remove
                || (a != AlphaContent::Varying && !alpha_from_elsewhere(job))
        })
}

/// Depth limits the offer only. An explicit L16 stays editable even on an 8-bit source (VW).
pub(super) fn offers_l16(p: &Profile, source: Option<&engine::image::SourceInfo>) -> bool {
    p.format == Format::L16 || source.is_some_and(|s| s.bit_depth > 8)
}

/// The pairs one texture's own Format pickers list (the set row and the texture panel): `encoding_options`, the
/// two-channel pairs when `retypes` (`AppModel::retype_for`), less what `hides_format` leaves out, the uncompressed colour
/// format that does not fit (`uncompressed_colour`), and BC1 or BC3 by what becomes of the alpha (Note PA1): no BC1 while
/// a `data` alpha is kept, and no BC3 where the alpha is gone. A colour type
/// gets no format of one or two channels (Note PA5). The current format stays listed. An offer, not a validity rule: the write guard and the bulk and Presets lists do not read it.
pub fn texture_encodings<'a>(
    target: impl Into<super::Mode<'a>>,
    job: &ResolvedJob,
    analysis: Option<&engine::analyse::Analysis>,
    source: Option<&engine::image::SourceInfo>,
    retypes: bool,
) -> Vec<((Format, ColorTag), String)> {
    let p = &job.profile;
    let cur = requested_pair(p).0;
    let st = if retypes {
        Subtype::PbrNormal
    } else {
        p.subtype
    };
    let mut all = options_as(st, target.into(), p, offers_l16(p, source));
    let gone = alpha_is_gone(job, analysis);
    let colour = uncompressed_colour(p, &all, gone);
    all.retain(|((f, _), _)| {
        let unfit = match f {
            Format::Rgba8 | Format::Rgb8 => *f != colour,
            Format::Bc1 => !gone && p.alpha.policy == AlphaPolicy::Data,
            Format::Bc3 => gone,
            Format::Bc4 | Format::Bc5 | Format::R8 | Format::L16 | Format::Rg8 => {
                p.subtype.category() == Category::Color
            }
            _ => false,
        };
        *f == cur || !(unfit || hides_format(job, *f))
    });
    all
}

/// Whether nothing is lost by a format without alpha (`policy::alpha_gone`). An unread source counts as an alpha kept,
/// and so does one from elsewhere unless it is removed (Note NZ2).
fn alpha_is_gone(job: &ResolvedJob, analysis: Option<&engine::analyse::Analysis>) -> bool {
    let p = &job.profile;
    analysis.is_some_and(|a| {
        p.alpha.policy == AlphaPolicy::Remove
            || (engine::policy::alpha_gone(p, a) && !alpha_from_elsewhere(job))
    })
}

/// Note NZ2: the one uncompressed colour format worth offering under `p`, of those in `list`: RGB8 where it loses
/// nothing, else RGBA8. RGB8 stores no alpha (FMT-RGB8-ALPHA), no `_SRGB` tag (FM38) and no DX10 header.
fn uncompressed_colour(p: &Profile, list: &[((Format, ColorTag), String)], gone: bool) -> Format {
    let has = |f, t| list.iter().any(|(e, _)| *e == (f, t));
    let srgb = p.color.tag == ColorTag::Srgb
        || (has(Format::Rgba8, ColorTag::Srgb) && !has(Format::Rgba8, ColorTag::Unorm));
    if gone && !srgb && p.header != HeaderForm::Dx10 && has(Format::Rgb8, ColorTag::Unorm) {
        Format::Rgb8
    } else {
        Format::Rgba8
    }
}

/// Notes IP2, IR, NZ: whether `job`'s own pickers and write guard leave `format` out: a Keep normal (`keeps_length`), or
/// BC5 or RG8 on a `pbr_normal` read by a shader that does not rebuild Z from it (`Shader::rebuilds_bc5_normal_z`): its
/// own set's, or a borrower's through a shared Normal slot (`read_by_non_pbr`, Note NP3). Runs per Format
/// option on every frame, so it reads flags on the job only. The Presets editor has no set, so it uses the
/// profile-only rule. A plain `normal` takes a two-channel format only as a `pbr_normal`, whose base
/// `retypes_for_two_channels` has judged, so its own base hides none.
pub fn hides_format(job: &ResolvedJob, format: Format) -> bool {
    let p = &job.profile;
    if p.subtype == Subtype::Normal && stores_two_channels(format) {
        return false;
    }
    keeps_length(p, format)
        || (p.subtype.is_pbr_normal()
            && stores_two_channels(format)
            && p.target == Target::Cs
            && (job.read_by_non_pbr
                || job
                    .shader
                    .as_ref()
                    .is_some_and(|s| !s.shader.rebuilds_bc5_normal_z())))
}

/// The Format choices of a profile alone, with no texture: one per format in `encoding_options`' order, labelled by its
/// name alone. Its value keeps the current tag when the format allows it, else takes the format's first allowed pair;
/// the current format's value is the current pair, marked `NOT_VALID` when it is a stray, so the combo still shows it.
pub fn format_choices(target: Target, p: &Profile) -> Vec<((Format, ColorTag), String)> {
    let cur = requested_pair(p);
    // The current format stays listed so the combo still shows it.
    let all: Vec<_> = encoding_options(target, p)
        .into_iter()
        .filter(|((f, _), _)| *f == cur.0 || !keeps_length(p, *f))
        .collect();
    format_list(cur, &all)
}

/// The texture panel's Format choices (Notes HI11, HI12): `texture_encodings` as `format_choices` lists them.
pub fn texture_format_choices<'a>(
    target: impl Into<super::Mode<'a>>,
    job: &ResolvedJob,
    analysis: Option<&engine::analyse::Analysis>,
    source: Option<&engine::image::SourceInfo>,
    retypes: bool,
) -> Vec<((Format, ColorTag), String)> {
    format_list(
        requested_pair(&job.profile),
        &texture_encodings(target, job, analysis, source, retypes),
    )
}

fn format_list(
    cur: (Format, ColorTag),
    all: &[((Format, ColorTag), String)],
) -> Vec<((Format, ColorTag), String)> {
    let stray = all.iter().any(|(e, l)| *e == cur && l.ends_with(NOT_VALID));
    let pairs: Vec<_> = all.iter().map(|(e, _)| *e).collect();
    one_per_format(cur, &pairs, stray).collect()
}

pub(crate) fn one_per_format(
    cur: (Format, ColorTag),
    pairs: &[(Format, ColorTag)],
    stray: bool,
) -> impl Iterator<Item = ((Format, ColorTag), String)> + '_ {
    pairs.iter().enumerate().filter_map(move |(i, &(f, _))| {
        if pairs[..i].iter().any(|(x, _)| *x == f) {
            return None;
        }
        let value = if f == cur.0 {
            cur
        } else {
            super::format_rule::pair_for(pairs, f, cur.1).unwrap_or((f, cur.1))
        };
        let mark = if f == cur.0 && stray { NOT_VALID } else { "" };
        Some((value, format!("{}{mark}", format_name(f))))
    })
}

/// True when the alpha is tested: `cutout`, `cutout_blend`, and `blend` stored as BC1 1-bit alpha (Note FM20).
pub fn is_cutout(p: &Profile) -> bool {
    match p.alpha.policy {
        AlphaPolicy::Cutout | AlphaPolicy::CutoutBlend => true,
        AlphaPolicy::Blend => p.bc1_one_bit_alpha(),
        AlphaPolicy::Data | AlphaPolicy::Remove => false,
    }
}

/// A field the panel leaves out entirely for this profile (coverage outside the cutout policies).
pub fn field_hidden(p: &Profile, field: &str) -> bool {
    hidden_reason(p, field).is_some()
}

/// Why `field_hidden` leaves `field` out, per field (bulk reports it as the skip reason), or `None`.
pub fn hidden_reason(p: &Profile, field: &str) -> Option<&'static str> {
    if p.subtype.is_custom()
        && (matches!(
            field,
            "alpha.threshold" | "alpha.compare" | "encoder.bc1_alpha" | "encoder.rdo"
        ) || (field == "mips.normal_base" && p.subtype.normal_family().is_none()))
    {
        return Some(FIXED_BY_TYPE);
    }
    match field {
        "alpha.keep_hidden_color" if p.subtype.is_cubemap() => {
            Some("cubemaps always fill transparent areas before filtering")
        }
        "alpha.keep_hidden_color" if !p.alpha_weighted_mips() => {
            Some("used only by cutout, blend and cutout + blend")
        }
        "mips.coverage" if !is_cutout(p) => Some("used only by cutout and cutout + blend"),
        MSN_SOURCE if p.subtype.normal_family() != Some(NormalFamily::ModelSpace) => {
            Some("model-space normal (msn) only")
        }
        VARIANCE_BAKE | BAKE_LIMIT if p.subtype.is_custom() && !p.subtype.receives_variance() => {
            Some("requires a roughness or gloss channel")
        }
        "alpha.parallax" if p.subtype.is_custom() => Some(FIXED_BY_TYPE),
        VARIANCE_BAKE | BAKE_LIMIT if !p.subtype.receives_variance() => {
            Some("roughness, coat and complex material textures only")
        }
        // Note CP: the weights reach bc7e only; the engine warns ENC-WEIGHTS-IGNORED anywhere else.
        WEIGHTING if !weighting_applies(WEIGHTING, p.format) => Some("BC7 only"),
        // Note NF4: channel weights reach plain BC1 and BC3's colour half; elsewhere ENC-BC1-WEIGHTS-IGNORED.
        BC1_WEIGHTING if !weighting_applies(BC1_WEIGHTING, p.format) => Some("BC1 and BC3 only"),
        // Task 6g: the guard reaches bc7e only (the engine ignores it silently elsewhere, LR8); its four fields
        // are hidden and skipped by a bulk write alike.
        CHANNEL_GUARD
        | "encoder.channel_guard.r"
        | "encoder.channel_guard.g"
        | "encoder.channel_guard.b"
        | "alpha.exact_opaque"
            if p.format != Format::Bc7 =>
        {
            Some("BC7 only")
        }
        "encoder.bc1_alpha" if p.stores_bc3_colour_as_bc1() => {
            Some("alpha is removed from the BC3 request")
        }
        "encoder.bc1_alpha" if p.format != Format::Bc1 => Some("BC1 only"),
        "alpha.parallax" if !p.subtype.is_complex_material() => Some("complex material _m only"),
        // DECISIONS AH2: an explicit `remove` writes 255, so parallax has nothing to switch.
        "alpha.parallax" if p.alpha.policy == AlphaPolicy::Remove => Some("alpha removed: 255"),
        _ => None,
    }
}

/// Why Normal base level is locked where the output always starts from unit length: the level is in use, only not a
/// choice, so the group's header names it (`panel_groups::summary`).
pub const UNIT_BASE_LOCKS: [&str; 2] = [
    "Advanced Skin detail always starts from unit length",
    "This format drops Z and needs a unit normal",
];

/// The label of Normal base level's `renormalize`.
pub const UNIT_BASE_LABEL: &str = "Renormalise to unit length";

/// Whether `job`'s BC5 is the `pbr_normal` default (Note SG), not a format somebody chose.
fn default_bc5(job: &ResolvedJob) -> bool {
    job.profile.subtype.is_pbr_normal()
        && job.profile.format == Format::Bc5
        && matches!(job.provenance.get("format"), Some(Provenance::Shader(_)))
}

/// Why a field cannot be changed for this profile, or `None`.
pub fn field_lock(target: Target, p: &Profile, field: &str) -> Option<&'static str> {
    let cutout = is_cutout(p);
    match field {
        "color.content" | "color.tag" if p.subtype.is_custom() => Some(FIXED_BY_TYPE),
        "color.tag" if p.format == Format::Bc6hUf16 => Some("BC6H has no _SRGB form"),
        "color.tag" if p.format == Format::Rgba16f => Some("float formats have no _SRGB form"),
        "color.tag" if matches!(p.format, Format::R8 | Format::Rg8) => {
            Some("R8 and RG8 have no _SRGB form")
        }
        "color.tag" if p.format == Format::L16 => Some("L16 has no _SRGB form"),
        "color.tag" if p.format == Format::Rgb8 => Some("RGB8 has no _SRGB form"),
        // Note JI4: the Effort row's lock where no encoder search runs.
        "encoder.effort" if !p.format.is_block() => Some(NO_SEARCH),
        "encoder.perceptual" if !p.format.is_block() => {
            Some("no encoder runs for uncompressed formats")
        }
        "color.tag" if target != Target::Cs => Some("_SRGB is only written under cs"),
        "encoder.perceptual"
            if !(p.subtype.category() == Category::Color
                && p.alpha.policy != AlphaPolicy::Data
                && matches!(p.format, Format::Bc1 | Format::Bc3 | Format::Bc7)) =>
        {
            Some("perceptual is only for colour without data alpha, on BC1, BC3 or BC7")
        }
        "alpha.threshold" | "alpha.compare" if !cutout => {
            Some("used only by cutout and cutout + blend")
        }
        "mips.normal_base"
            if p.subtype.info().dual_vector().is_some()
                || (p.subtype.is_custom() && p.subtype.always_unit_base(p.format)) =>
        {
            Some(FIXED_BY_TYPE)
        }
        "alpha.exr_straight" if p.subtype.is_custom() => Some(FIXED_BY_TYPE),
        "alpha.policy" if p.subtype.is_custom() && p.alpha.policy == AlphaPolicy::Data => {
            Some(FIXED_BY_TYPE)
        }
        "mips.normal_base" if p.subtype.category() != Category::Normal => Some("normal maps only"),
        "mips.normal_base" if p.subtype.is_skin_detail() => Some(UNIT_BASE_LOCKS[0]),
        "mips.normal_base" if p.subtype.always_unit_base(p.format) => Some(UNIT_BASE_LOCKS[1]),
        "encoder.bc45_search_radius" if !matches!(p.format, Format::Bc4 | Format::Bc5) => {
            Some("BC4 and BC5 only")
        }
        "encoder.bc1_search" if !matches!(p.format, Format::Bc1 | Format::Bc3) => {
            Some("BC1 and BC3 only")
        }
        // Note CP (fix round 1, I2), NF4: shown for a format it does not apply to, a weighting row is locked.
        WEIGHTING | BC1_WEIGHTING => hidden_reason(p, field),
        CHANNEL_GUARD => hidden_reason(p, CHANNEL_GUARD),
        // The row's ticks lock one by one (`guard_channel_lock`): only A, only while on.
        "alpha.exact_opaque" => guard_channel_lock(p, 'A'),
        _ => None,
    }
}

/// Why a field's value changes nothing for `p`, shown in place of its provenance (final review, GUI M3). The rows
/// are never locked, so Copy settings still carries them (Note FM44).
pub fn no_effect_reason(p: &Profile, field: &str) -> Option<&'static str> {
    match field {
        "alpha.keep_hidden_color" if p.bc1_one_bit_alpha() => Some(BC1_HIDDEN_REASON),
        "encoder.rdo" => engine::rdo::no_level_reason(p),
        "resize" | "resize_relative_to" | "resize_floor" if p.subtype.is_cubemap() => {
            Some("no effect on a cubemap: Face size sizes it")
        }
        "resize_relative_to" | "resize_floor" if p.resize == ResizeMode::None => {
            Some("no effect while Resize is None")
        }
        _ => cube_idle(p, field),
    }
}

/// Why the Mip filter and Edge change no pixel of a cubemap: it has its own face resampling and mip levels (Note LZ2).
/// The rows stay editable.
pub fn cube_idle(p: &Profile, field: &str) -> Option<&'static str> {
    (p.subtype.is_cubemap() && matches!(field, "mips.filter" | "mips.edge"))
        .then_some("no effect on a cubemap")
}

/// The Bake limit's reason while Variance bake is off (Note PU).
pub const BAKE_OFF: &str = "no effect while Variance bake is off";

/// Whether the engine takes the limit: outside (0, 1] it is an error, whatever the switch says.
pub fn bake_limit_in_range(limit: f64) -> bool {
    limit > 0.0 && limit <= 1.0
}

/// Why the Bake limit changes nothing now, shown in place of its provenance (Notes PS4, PU). A value out of range comes
/// first: it is the error that stops the export, and the row stays so it can be fixed. The switch comes next, because a
/// texture that is off has no `BakeJob` either. A `_cnr` bakes its own normal and so never has a `BakeJob`.
/// `mips` is the output's level count, `None` while its size is not known.
pub fn bake_limit_idle(job: &ResolvedJob, field: &str, mips: Option<u32>) -> Option<&'static str> {
    if field != BAKE_LIMIT {
        return None;
    }
    let p = &job.profile;
    if !bake_limit_in_range(p.mips.bake_clamp) {
        return Some("out of range: use more than 0, up to 1");
    }
    if !p.bakes_variance() {
        return Some(BAKE_OFF);
    }
    if !p.subtype.info().self_bakes() {
        let Some(b) = &job.bake else {
            return Some("no effect: no normal map bakes into this texture");
        };
        // `NormalVariance::add_at` is 0 where a texel covers at most one normal texel.
        return mips
            .is_some_and(|n| i64::from(n) - 1 + i64::from(b.shift) < 1)
            .then_some("no effect: the normal map is too small for these mipmaps");
    }
    if p.alpha.policy != AlphaPolicy::Data {
        Some("no effect: the alpha is not kept as data")
    } else if mips.unwrap_or_else(|| engine::mips::level_count(2, 2, &p.mips.levels)) == 1 {
        Some("no effect: the texture has no smaller mipmaps")
    } else {
        None
    }
}

/// Hover text of the "Enable parallax" check box (DECISIONS AH2).
pub const PARALLAX_HOVER: &str = "Off writes alpha 0: complex material on, parallax off";

pub const KEEP_HIDDEN_HOVER: &str = "Keep the colour in fully transparent areas when another mesh or shape uses them without transparency. Pale or dark edges can show at a distance.";

const BC1_HIDDEN_REASON: &str = "BC1 with 1-bit alpha cannot store colour in transparent texels";

pub(crate) fn keep_hidden_hover(p: &Profile) -> &'static str {
    static BC1: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| format!("{KEEP_HIDDEN_HOVER}\n{BC1_HIDDEN_REASON}."));
    if p.bc1_one_bit_alpha() {
        &BC1
    } else {
        KEEP_HIDDEN_HOVER
    }
}

/// Hover text of the "1-bit alpha" check box (Note FM).
pub const BC1_ALPHA_HOVER: &str =
    "On: texels below the alpha threshold become fully transparent, the rest stay solid. Off: BC1 is opaque";

/// Why a complex `_m` cannot turn parallax on (DECISIONS AH2): its source has no alpha channel. Read from the
/// resolve's analysis fact, or its ALPHA-PARALLAX-NO-ALPHA warning once the texture's own entry turned it on.
pub fn parallax_lock(job: &ResolvedJob) -> Option<&'static str> {
    let no_alpha = job
        .provenance
        .get("alpha.parallax")
        .is_some_and(|p| p.to_string() == "analysis:no-alpha")
        || job
            .warnings
            .iter()
            .any(|w| w.code == engine::codes::Code::AlphaParallaxNoAlpha);
    no_alpha.then_some("the source has no alpha channel: alpha 0 is written")
}

/// Note PP: the fields a flow packed into the normal decides; the engine drops the file's own values of the last three.
pub const FLOW_FIELDS: [&str; 4] = [
    "subtype",
    "alpha.policy",
    "alpha.exr_straight",
    "alpha.exact_opaque",
];

/// Why a packed normal's [`FLOW_FIELDS`] are off. The panel's hover names the file ([`packed_hover`]).
pub const PACKED_LOCK: &str = "set by the flow packed into this texture";

/// Note PU: why a packed output takes no Texture type: its recipe decides it, and the engine never reads the entry's.
pub const PACKED_TYPE: &str = "the type comes from what is packed into this texture";

/// Why a hand-picked Hair normal + flow's alpha fields are off.
pub const FLOW_ALPHA_LOCK: &str = "blue and alpha hold the hair flow";

/// The disabled hover of a field [`PACKED_LOCK`] holds.
pub fn packed_hover(flow: &std::path::Path) -> String {
    let name = flow.file_name().unwrap_or_default().to_string_lossy();
    format!("Set by {name}, packed into this texture.")
}

/// [`PACKED_LOCK`] where a packed flow decides `field`. No edit reaches such a field, a reset included: the file's own
/// value is not used now and applies again once the flow is not packed.
pub fn packed_lock(job: &ResolvedJob, field: &str) -> Option<&'static str> {
    let own = FLOW_FIELDS.contains(&field) || field == GUARD_A_ALIAS;
    (own && super::helpers::packed_flow(job).is_some()).then_some(PACKED_LOCK)
}

/// Note PP: why `field` is off on a normal that holds a hair flow. A hand-picked type keeps its own Texture type row, and
/// its Alpha row too while an entry's policy is not the type's Data, so that error can be fixed there.
pub fn flow_lock(job: &ResolvedJob, field: &str) -> Option<&'static str> {
    let p = &job.profile;
    packed_lock(job, field).or((p.subtype.is_packed_hair()
        && FLOW_FIELDS[1..].contains(&field)
        && (field != "alpha.policy" || p.alpha.policy == AlphaPolicy::Data))
        .then_some(FLOW_ALPHA_LOCK))
}

/// Why no texture can be given type `st`: the target does not have it. One that a rule or an earlier target gave the type
/// is refused too: an entry of its own would keep it there (Note PP).
pub fn type_lock(target: Target, st: Subtype) -> Option<&'static str> {
    super::Mode::from(target).lock(st)
}

/// The DDS header row's choices: (value, label).
pub const HEADER_OPTIONS: [(&str, &str); 3] = [
    ("auto", "Auto"),
    ("dx10", "DX10 extended header"),
    ("legacy", "Legacy FourCC"),
];

/// Note PP: why a packed normal cannot take header form `v`: its format has no legacy one, and the engine drops it.
pub fn packed_header_lock(job: &ResolvedJob, v: &Value) -> Option<&'static str> {
    use engine::dds::{resolve_header, HeaderForm, ResolvedHeader};
    let p = &job.profile;
    let legacy = HeaderForm::Legacy;
    (super::helpers::packed_flow(job).is_some()
        && *v == serde_json::json!(legacy)
        && resolve_header(p.format, p.srgb_tag(), legacy) != ResolvedHeader::Legacy)
        .then_some("this format has no legacy header")
}

#[derive(Debug, Clone, PartialEq)]
pub struct FieldView {
    pub field: &'static str,
    pub label: &'static str,
    pub value: Value,
    pub provenance: String,
    /// The value comes from this texture's own `[files]` entry (so it can be reset).
    pub edited: bool,
    pub lock: Option<&'static str>,
}

/// The texture panel's rows: `FIELDS`, the Effort row over the field the format reads (Note JI4).
pub fn field_views(target: Target, job: &ResolvedJob) -> Vec<FieldView> {
    let mut views = views_of(&FIELDS, target, job);
    if let Some(v) = views.iter_mut().find(|v| v.field == "encoder.effort") {
        *v = effort_view(target, job);
    }
    views
}

/// The mip level count's view (value `"full"`, `"none"` or a number).
pub fn levels_view(target: Target, job: &ResolvedJob) -> FieldView {
    views_of(&[LEVELS_FIELD], target, job).remove(0)
}

/// The mip filter's view.
pub fn filter_view(target: Target, job: &ResolvedJob) -> FieldView {
    views_of(&[FILTER_FIELD], target, job).remove(0)
}

/// Note FC10 (BQ15): the Alpha group's `alpha.exr_straight` row, shown only for an OpenEXR source (the one format
/// it applies to), so it is not in `FIELDS` (bulk edits and the other panels never list it).
pub const EXR_STRAIGHT_FIELD: (&str, &str) = ("alpha.exr_straight", "Straight alpha");

/// Note RJ18: the row under Format of a normal whose green can be turned. Not in `FIELDS`: the bulk panel has a Green
/// row of its own.
pub const GREEN_FIELD: (&str, &str) = ("channels.green_convention", "Green direction");

/// Hover text of the EXR "Straight alpha" tick box, and its row's help.
pub const EXR_STRAIGHT_HOVER: &str =
    "On: the colour is read as stored. Off: it is divided by alpha, as OpenEXR stores premultiplied colour";

/// Help of the Helper tick row (Note HI9), which has no field of its own.
pub const HELPER_HELP: &str = "A helper fills a channel of another texture, such as an AO map packed into an RMAOS or a mask into a diffuse's alpha. Tick it, then pick a role.";

/// `field_help("mips.filter")` for several textures (Note RB5), whose list counts the ones each filter reaches.
pub const BULK_FILTER_HELP: &str = "How each smaller mipmap is averaged. Box is the default. Kaiser keeps more detail. Each filter shows how many of the selected textures it applies to.";

/// Help of the basic Mipmaps tick row (Note HI9); the Levels row under it reads `field_help("mips.levels")`.
pub const MIPMAPS_HELP: &str = "Mipmaps are the smaller copies the game shows at a distance. Off writes only the full-size level. The Levels row sets the count.";

/// The help a field's row shows on its `?` and its label (Notes HI9, NS11); `None` for a row with no `?`.
pub fn field_help(field: &str) -> Option<&'static str> {
    Some(match field {
        "subtype" => "What this texture is. It sets the defaults for everything below: format, tag, alpha and mipmaps.",
        MSN_SOURCE => "Which program baked this model-space normal map. Tessalith turns it into Skyrim's MSN when it encodes; each entry says the change it makes.",
        "color.content" => "What the colour values in the source file are. sRGB-encoded colour is decoded to linear light before mipmaps are filtered, so they keep their brightness. Linear data is filtered as stored: masks, roughness and other data. This is about the source. DDS tag is about the output.",
        "color.tag" => "The _SRGB flag in the output DDS, which tells the game how to read the stored values. With _SRGB the GPU decodes them to linear when it samples the texture. With UNORM it reads them as they are. This is about the output. Input content is about the source.",
        "alpha.policy" => "What the source's alpha channel means. Each entry in the list says what it does.",
        "alpha.threshold" => "The alpha-test threshold the mesh uses. Mipmaps are built to keep the same coverage at this value.",
        "alpha.compare" => "How the mesh tests alpha against the threshold: greater than, or greater than or equal.",
        "mips.coverage" => "Keeps a cutout from thinning out in smaller mipmaps. Applies to Cutout, Cutout + Blend, and Blend with BC1 1-bit alpha; Auto and On both turn it on there.",
        "mips.levels" => "How many mipmaps to write: the smaller copies the game shows at a distance.",
        "mips.filter" => "How each smaller mipmap is averaged. Box is the default. Kaiser keeps more detail. Hover over a greyed-out filter to see why.",
        "mips.edge" => "What lies past the texture's edge when it is enlarged, and when Tent, Mitchell or Kaiser shrinks it or makes its mipmaps: Wrap for a tiling texture, Clamp for one that doesn't tile.",
        VARIANCE_BAKE => super::labels::variance_bake_help(false),
        BAKE_LIMIT => "How strongly the normal bake can raise roughness in the smaller mipmaps. Lower keeps bumpy areas shinier, higher lets strong bumps get rougher. 0.25 is the default, 1 is no limit.",
        "mips.normal_base" => "Renormalise to unit length is the default. Keep as authored preserves the average authored length in lower mips of XYZ tangent-space base normals and coat normals, up to what XYZ can hold. Advanced Skin detail normals always start from unit length, as do tangent normal outputs in formats that drop Z. On other normal maps Keep preserves the full-size level only. Community Shaders renormalises tangent-space normals before lighting, so their authored length does not affect lighting. See Normal length by output in the wiki for exceptions.",
        "format" => "The block format of the DDS. The DDS tag row below sets its tag.",
        f if f == GREEN_FIELD.0 => "Which way the source's green channel points. Skyrim reads DirectX. A map made for OpenGL looks lit from the wrong side in the game: pick OpenGL and Tessalith flips its green in the DDS. The source file isn't changed.",
        "encoder.effort" => "How long the encoder searches. Slower gives better quality at the same file size.",
        WEIGHTING => "How much the BC7 encoder weighs alpha against colour. Each entry in the list says what it does.",
        BC1_WEIGHTING => "How the BC1 or BC3 encoder weighs the red, green and blue error against each other. Each entry in the list says what it does.",
        CHANNEL_GUARD => GUARD_HELP,
        "alpha.exact_opaque" => GUARD_A_HOVER,
        "encoder.channel_guard.r" | "encoder.channel_guard.g" | "encoder.channel_guard.b" => {
            GUARD_RGB_HOVER
        }
        "encoder.bc45_search_radius" => "How long the encoder searches. On BC4 and BC5, Fast uses radius 4, Default 5. Max starts at radius 10 and tries every endpoint pair near the block's values.",
        "encoder.bc1_search" => "How long the encoder searches. On BC1 it sets the colour search: Fast takes a fraction of the time and is a little less exact; use it for previews.",
        "encoder.rdo" => RDO_HELP,
        BC3_SEARCH => "How long the encoder searches. On BC3 it sets both the BC1 colour search and the BC4 alpha radius. Fast uses both fast searches. Max also tries every alpha endpoint pair near the block's values.",
        "header" => "RGB8 and L16 always use a legacy header. Auto also writes a legacy header for BC1, BC3 and RGBA8 without the _SRGB tag. It writes DX10 for the rest.",
        "resize" => "Halves both sides once, twice or three times, while the longer side stays at or above the size floor.",
        "resize_relative_to" => "What Resize is measured from: this texture's own size, or the size of the set's map in a texture-set slot.",
        "resize_floor" => "The longer side Resize never halves below.",
        "encoder.bc1_alpha" => BC1_ALPHA_HOVER,
        "alpha.keep_hidden_color" => KEEP_HIDDEN_HOVER,
        "alpha.parallax" => PARALLAX_HOVER,
        "alpha.exr_straight" => EXR_STRAIGHT_HOVER,
        // Note NS11: the cube section's rows.
        "cubemap.layout" => "How the source image holds the six faces. Auto picks it from the image's shape. A set of six face files is detected, not chosen.",
        "cubemap.face_size" => "The edge of each face in pixels, a power of two. Auto takes it from the source and the layout.",
        "cubemap.vcross_negz_rotate" => "Tools differ on how a vertical cross stores its bottom face (-Z). Ticked turns it by 180 degrees, unticked leaves it as stored. Other layouts ignore it.",
        "cubemap.yaw" => "Turns the cube about world up, in degrees. Positive is clockwise seen from above, the way Skyrim headings turn. A multiple of 90 moves every texel exactly; any other angle blends neighbouring texels.",
        "cubemap.mirror" => "Swaps world east and west. Every texel moves exactly.",
        "cubemap.exposure" => "Stops of light, in linear light. 1 doubles the light.",
        "cubemap.brightness" => "Added to each channel, on the game curve.",
        "cubemap.contrast" => "Scales each channel around mid-grey by 1 plus this value, on the game curve.",
        "cubemap.midtones" => "A power curve on the game curve. Above 1 brightens the mid-tones, below 1 darkens them, 1 is off.",
        "cubemap.saturation" => "0 is grey, 1 leaves the colour as it is.",
        "cubemap.tint" => "Multiplies each channel by its value over 255, on the game curve. White leaves the colour as it is, but any tint sends the image through the colour grade, which clamps each channel, so HDR highlights are cut.",
        "cubemap.highlight_clamp" => "For HDR sources. Compresses brightness softly so this linear level becomes full white. Lower values are pulled down a little, and the hue is kept.",
        "cubemap.face_rotate" => "Turns each face clockwise, in the order +X, -X, +Y, -Y, +Z, -Z. Applied before the flip. Works on every layout.",
        "cubemap.face_flip" => "H mirrors a face left to right, V flips it top to bottom. Applied after the rotation.",
        "cubemap.style" => "A starting look for the settings you leave unset: face size, format, blur and saturation. None sets nothing.",
        "cubemap.blur" => "Blurs the image across the faces, like a rougher reflection. 0 is sharp, 1 is the most. A style can set it.",
        _ => return None,
    })
}

/// Which way the export reads the green of a type that takes it: the flip it makes, which is OpenGL's.
pub fn green_read(p: &Profile) -> GreenConvention {
    if p.channels.flip_green {
        GreenConvention::Opengl
    } else {
        GreenConvention::Directx
    }
}

/// Why no pick of the green direction changes the output: `channels.flip_green` is set itself, and it wins over the
/// convention a pick writes (CFG-GREEN-CONFLICT), also where the two agree now.
pub const GREEN_FORCED: &str = "set by channels.flip_green";

/// [`GREEN_FIELD`]'s view for a type that takes green, else `None`. The value is what the export does: an unset
/// convention is DirectX (AW1), and a forced flip decides by itself.
pub fn green_view(target: Target, job: &ResolvedJob) -> Option<FieldView> {
    let p = &job.profile;
    engine::policy::takes_green(p.subtype).then(|| {
        let mut v = views_of(&[GREEN_FIELD], target, job).remove(0);
        v.lock = v.lock.or(job.flip_green_forced.then_some(GREEN_FORCED));
        v.value = serde_json::json!(green_read(p));
        v
    })
}

/// [`EXR_STRAIGHT_FIELD`]'s view for an `.exr` input, else `None`.
pub fn exr_straight_view(target: Target, job: &ResolvedJob) -> Option<FieldView> {
    job.input
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exr"))
        .then(|| {
            let mut v = views_of(&[EXR_STRAIGHT_FIELD], target, job).remove(0);
            // A forced straight read leaves only the notice as evidence of a local edit.
            v.edited |= matches!(v.lock, Some(FLOW_ALPHA_LOCK | FIXED_BY_TYPE))
                && job.warnings.iter().any(|w| {
                    w.code == engine::codes::Code::CfgInheritDropped
                        && w.data["field"] == EXR_STRAIGHT_FIELD.0
                        && w.data["from"] == "project_file"
                });
            v
        })
}

/// The mip filter's edge handling view.
pub fn edge_view(target: Target, job: &ResolvedJob) -> FieldView {
    views_of(&[EDGE_FIELD], target, job).remove(0)
}

/// Why `f` cannot be picked for this profile, or None (S-mips-2, via `engine::filter::filter_allowed`).
pub fn filter_option_lock(p: &Profile, f: MipFilter) -> Option<&'static str> {
    let mut q = p.clone();
    q.mips.filter = f;
    engine::filter::filter_allowed(&q).err()
}

/// Kaiser's trade-off on see-through colour, the hover text of its option (Note NQ6).
pub const KAISER_ALPHA_NOTE: &str = "Sharper than Box on see-through colour. On alpha-tested cutouts the gain over Box is small, and Tent shimmers least in motion.";

/// A note for an option [`filter_option_lock`] leaves open; only meaningful for such an option. Two field reads, no clone.
pub fn filter_option_note(p: &Profile, f: MipFilter) -> Option<&'static str> {
    (f == MipFilter::Kaiser && !p.subtype.is_cubemap() && p.alpha_weighted_mips())
        .then_some(KAISER_ALPHA_NOTE)
}

/// Whether the level value means mipmaps are on: anything but `"none"`.
pub fn mips_on(levels: &Value) -> bool {
    levels.as_str() != Some("none")
}

/// Every field the settings panel edits, each once, in display order (F3a: bulk lookups and copy-from-active).
pub fn all_fields() -> Vec<(&'static str, &'static str)> {
    // The Channel guard row is no field: its four fields stand for it.
    let mut v: Vec<_> = FIELDS
        .iter()
        .copied()
        .filter(|(f, _)| *f != CHANNEL_GUARD)
        .collect();
    v.extend([LEVELS_FIELD, FILTER_FIELD, EDGE_FIELD]);
    v.extend(SEARCH_FIELDS);
    v.extend(GUARD_FIELDS);
    v
}

/// One field's view, its lock included; `None` for a field `all_fields` does not list. `BC3_SEARCH` is the BC3
/// Effort row's view, locked "BC3 only" on any other format (Note JI4: a bulk write skips those with that reason).
pub fn field_view(target: Target, job: &ResolvedJob, field: &str) -> Option<FieldView> {
    if field == BC3_SEARCH {
        if job.profile.format == Format::Bc3 {
            return Some(effort_view(target, job));
        }
        return Some(FieldView {
            field: BC3_SEARCH,
            label: "Effort",
            value: Value::Null,
            provenance: "builtin".into(),
            edited: false,
            lock: Some("BC3 only"),
        });
    }
    let entry = all_fields().into_iter().find(|(f, _)| *f == field)?;
    views_of(&[entry], target, job).pop()
}

/// What `field` holds when the serialised profile has no key for it: the defaults the profile does not serialise (F5).
pub(crate) fn unset_default(field: &str) -> Value {
    match field {
        "mips.edge" => Value::from("wrap"),
        "mips.kaiser_width" => Value::from(engine::config::DEFAULT_KAISER_WIDTH),
        "resize" => Value::from("none"),
        "resize_relative_to" => Value::from("self"),
        "resize_floor" => Value::from(DEFAULT_RESIZE_FLOOR),
        "alpha.keep_hidden_color" | "encoder.bc1_alpha" => Value::from(false),
        // Task 6g: the profile serialises a guarded channel only when it is on.
        "encoder.channel_guard.r" | "encoder.channel_guard.g" | "encoder.channel_guard.b" => {
            Value::from(false)
        }
        "encoder.bc1_search" => Value::from("default"),
        "encoder.rdo" => Value::from("off"),
        MSN_SOURCE => Value::from("skyrim"),
        _ => Value::Null,
    }
}

pub(crate) fn views_of(
    fields: &[(&'static str, &'static str)],
    target: Target,
    job: &ResolvedJob,
) -> Vec<FieldView> {
    let profile = serde_json::to_value(&job.profile).unwrap_or_default();
    fields
        .iter()
        .map(|&(field, label)| {
            if is_weighting(field) {
                return weighting_view(target, job, field, label);
            }
            if field == CHANNEL_GUARD {
                return guard_view(target, job, label);
            }
            let value = if field == VARIANCE_BAKE {
                Value::from(job.profile.bakes_variance())
            } else {
                profile
                    .pointer(&format!("/{}", field.replace('.', "/")))
                    .cloned()
                    .unwrap_or_else(|| unset_default(field))
            };
            let mut provenance = job
                .provenance
                .get(field)
                .map(ToString::to_string)
                .unwrap_or_else(|| "builtin".into());
            if field == "format" {
                if let Some(Provenance::AnalysisFact(reason)) = job.provenance.get("format.choice")
                {
                    provenance.push_str(" — ");
                    provenance.push_str(reason);
                }
            }
            // The set's shader decided it: change the shader, not the row.
            let lock = flow_lock(job, field)
                // Note SG: a default BC5 gives way to Keep, so it locks nothing.
                .or_else(|| {
                    field_lock(target, &job.profile, field)
                        .filter(|_| !(field == "mips.normal_base" && default_bc5(job)))
                })
                .or((field == "subtype" && job.pack.is_some()).then_some(PACKED_TYPE))
                .or((provenance == "shader:complex_grass" && field == "subtype")
                    .then_some("set by the set's Complex grass shader"))
                .or((field == "alpha.parallax")
                    .then(|| parallax_lock(job))
                    .flatten());
            FieldView {
                field,
                label,
                value,
                // A Kaiser the range rule replaced with tent (Note LZ2) is still the texture's own when it was set there.
                edited: (provenance == "project_file" && lock != Some(PACKED_LOCK))
                    || (field == FILTER_FIELD.0
                        && job.provenance.get(engine::policy::FILTER_REPLACED)
                            == Some(&Provenance::ProjectFile)),
                provenance,
                lock,
            }
        })
        .collect()
}

/// A weighting row's view (`row` is `WEIGHTING` or `BC1_WEIGHTING`): its value and provenance come from whichever of
/// its two fields decides it, and either one set in the texture's own entry marks it edited (Notes CP, NF4).
fn weighting_view(
    target: Target,
    job: &ResolvedJob,
    row: &'static str,
    label: &'static str,
) -> FieldView {
    let prov = |f: &str| job.provenance.get(f).map(ToString::to_string);
    let e = &job.profile.encoder;
    let weights = if row == BC1_WEIGHTING {
        e.bc1_weights.is_some()
    } else {
        e.bc7_weights.is_some()
    };
    let decided_by = if !e.perceptual && weights {
        row
    } else {
        "encoder.perceptual"
    };
    FieldView {
        field: row,
        label,
        value: weighting_value(row, &job.profile),
        provenance: if row == WEIGHTING
            && !weights
            && !e.perceptual
            && job
                .profile
                .subtype
                .definition()
                .is_some_and(|d| d.weights.is_some())
        {
            format!("{}.toml", job.profile.subtype.id())
        } else {
            prov(decided_by).unwrap_or_else(|| "builtin".into())
        },
        edited: [row, "encoder.perceptual"]
            .iter()
            .any(|f| prov(f).as_deref() == Some("project_file")),
        lock: field_lock(target, &job.profile, row),
    }
}

/// The four ticks of the Channel guard row (R, G, B, A), read from the resolved profile; the one place both the view
/// and the drawn row read them.
pub fn guard_on(p: &Profile) -> [bool; 4] {
    let g = &p.encoder.channel_guard;
    [g.r, g.g, g.b, p.alpha.exact_opaque]
}

/// The Channel guard row's view: its value is the bc7e mask of the ticks (bit 0 R to bit 3 A, no allocation), and its
/// provenance comes from the texture's own entry when any of the four is set there, else from the highest-priority
/// field that is on (A, G, B, R), else from the first the row has one for. One string per call, as `weighting_view`.
fn guard_view(target: Target, job: &ResolvedJob, label: &'static str) -> FieldView {
    let on = guard_on(&job.profile);
    let prov_of = |i: usize| job.provenance.get(GUARD_FIELDS[i].0);
    let own = |i: usize| packed_lock(job, GUARD_FIELDS[i].0).is_none();
    let edited = (0..4).any(|i| own(i) && prov_of(i) == Some(&Provenance::ProjectFile));
    let provenance = if edited {
        "project_file".to_string()
    } else {
        (0..4)
            .rev()
            .find(|&i| on[i])
            .and_then(prov_of)
            .or_else(|| (0..4).find_map(prov_of))
            .map_or_else(|| "builtin".into(), ToString::to_string)
    };
    FieldView {
        field: CHANNEL_GUARD,
        label,
        value: Value::from(
            on.iter()
                .enumerate()
                .fold(0u8, |m, (i, &b)| m | u8::from(b) << i),
        ),
        provenance,
        edited,
        lock: field_lock(target, &job.profile, CHANNEL_GUARD),
    }
}

/// The Filter row's hint when the range rule replaced a Kaiser with the Tent shown (Note LZ2).
pub const FILTER_RANGE_TEXT: &str = "Kaiser was replaced by Tent: the image has a value above 1";

/// Provenance as a reader sees it.
pub fn provenance_text(p: &str) -> String {
    match p {
        "project_file" => "from this texture's settings".into(),
        "user" => "from the command line".into(),
        "builtin" => "Tessalith's default".into(),
        "project_config" => "from sdc.toml".into(),
        "user_config" => "from your config.toml".into(),
        "suggestion" => "suggested".into(),
        "analysis" => "from the image analysis".into(),
        "fallback" => "fallback value (type or box filter)".into(),
        "set" => "decided by the texture set".into(),
        "mesh:alpha" => "from the meshes that use this texture".into(),
        _ => match p.split_once(':') {
            Some(("preset", id)) => format!("from preset {id}"),
            Some(("category", named)) => match named.split_once(':') {
                Some((category, id)) => format!("from preset {id} [categories.{category}]"),
                None => p.to_string(),
            },
            Some(("rule", r)) => format!("from rule {r}"),
            Some(("analysis", fact)) => format!("from the image analysis ({fact})"),
            Some(("suffix", term)) => format!("from the file name ({term})"),
            Some(("recipe", kind)) => format!("from the {kind} recipe"),
            Some((k, v)) => format!("{k}: {v}"),
            None => p.to_string(),
        },
    }
}

/// M6 Track E spec §2 (DECISIONS Note U4): the reason of the High suggestion that decided `job`'s sub-type, shown as
/// "(auto)" with this hover text. `None` when the user, a rule or a shader chose it, or it still asks.
pub fn auto_subtype_reason(job: &ResolvedJob) -> Option<&str> {
    let top = job.suggestions.first()?;
    let asks = matches!(&job.status, JobStatus::Unresolved { needs, .. } if needs.contains(&Need::Subtype));
    (job.provenance.get("subtype") == Some(&Provenance::Suggestion)
        && top.confidence == Confidence::High
        && !asks)
        .then_some(top.reason.as_str())
}

/// A packed channel's provenance (`source:<file>:R`, `default:<v>`, `fill:<code>`) as a reader sees it.
pub fn channel_text(p: &str) -> String {
    match p.split_once(':') {
        Some(("source", s)) => format!("from {s}"),
        Some(("default", v)) => format!("default value {v}"),
        Some(("fill", v)) => format!("fill value {v}"),
        _ => provenance_text(p),
    }
}
