//! File limits over the base target (Note XE).
use super::*;

/// Keep the base's fallbacks. A supported type with no legal output left has no fallback.
pub fn availability_with(base: Target, st: Subtype, rules: Option<&TargetRules>) -> Availability {
    let available = availability(base, st);
    if let Some(r) = rules {
        if available == Availability::Available
            && !st
                .info()
                .encoding_pairs(base)
                .iter()
                .any(|(f, _)| r.allows(*f))
        {
            return Availability::Unavailable { fallback: None };
        }
    }
    available
}

impl ResolveCtx<'_> {
    /// An automatic format must not displace a usable preset with a forbidden choice.
    pub(super) fn allows_format(&self, format: Format) -> bool {
        self.rules.is_none_or(|r| r.allows(format))
    }

    /// Even a failed recipe or a packing input can be displayed in the plan.
    pub(crate) fn placeholder(&self, st: Subtype) -> Profile {
        let mut p = self.registry.base_profile(self.target, st);
        if let Some(r) = self.rules {
            r.apply_preset(&mut p);
        }
        p
    }
}

// A preset can itself be named "user" or "project". The position of the rule source
// in the chain, recorded at merge time, resolves that ambiguity.
fn by_hand(from: Option<&Provenance>, preset_rule: bool) -> bool {
    use Provenance::*;
    match from {
        Some(UserConfig | ProjectConfig | ProjectFile | User) => true,
        Some(Rule(_)) => !preset_rule,
        _ => false,
    }
}

// Prefer BC7 for HDR below the float level. Only one-channel requests may
// shrink to L8. BC1 has room for RGB but cannot carry a full alpha channel.
fn replacement(rules: &TargetRules, p: &Profile) -> Option<(Format, ColorTag)> {
    use Format::*;
    let legal = p.subtype.info().encoding_pairs(p.target);
    [Bc7, R8, Bc1, Bc3, Rgba8]
        .into_iter()
        .filter(|&f| {
            rules.allows(f)
                && (p.subtype.is_custom() || f != R8 || matches!(p.format, Bc4 | L16))
                && (p.subtype.is_custom()
                    || p.alpha.policy == AlphaPolicy::Remove
                    || matches!(f, Bc7 | Bc3 | Rgba8))
        })
        .find_map(|f| legal.iter().copied().find(|&(fmt, _)| fmt == f))
}

pub(super) fn apply_rules(
    rules: &TargetRules,
    p: &mut Profile,
    prov: &BTreeMap<String, Provenance>,
    preset: PresetFields,
) -> Option<(Format, Format)> {
    let asked = p.format;
    let mut changed = None;
    // A target ceiling can replace a usable default, never repair a bad subtype override.
    if !rules.allows(asked)
        && !by_hand(prov.get("format"), preset.format)
        && (!p.subtype.is_custom()
            || p.subtype
                .info()
                .encoding_pairs(p.target)
                .contains(&(asked, ColorTag::Unorm)))
    {
        if let Some((format, tag)) = replacement(rules, p) {
            p.format = format;
            changed = Some((asked, format));
            if asked.is_hdr() != p.format.is_hdr() && !by_hand(prov.get(TAG_KEY), preset.tag) {
                p.color.tag = tag;
            }
        }
    }
    if rules.legacy_only() {
        if p.header == HeaderForm::Dx10 && !by_hand(prov.get("header"), preset.header) {
            p.header = HeaderForm::Auto;
        }
        if p.header == HeaderForm::Auto
            && resolve_header(p.format, p.srgb_tag(), p.header) != ResolvedHeader::Legacy
            && resolve_header(p.format, p.srgb_tag(), HeaderForm::Legacy) == ResolvedHeader::Legacy
        {
            p.header = HeaderForm::Legacy;
        }
    }
    changed
}

fn has_field(value: &Value, field: &str) -> bool {
    field.split('.').try_fold(value, |v, k| v.get(k)).is_some()
}

/// A preset's settings for a displaced encoder must not add warnings or change the hash.
/// Check each guard separately because the layers merge by channel.
pub(super) fn reset_unused_encoder_fields(
    p: &mut Profile,
    prov: &BTreeMap<String, Provenance>,
    config_encoder_rules: &[&Value],
) {
    use Format::*;
    let inherited = |key: &str| {
        let from = prov.get(key);
        let preset_rule = matches!(from, Some(Provenance::Rule(_)))
            && !config_encoder_rules.iter().any(|v| has_field(v, key));
        !by_hand(from, preset_rule)
    };
    let e = &mut p.encoder;
    let f = p.format;
    if f != Bc7 {
        if e.bc7_weights.is_some() && inherited("encoder.bc7_weights") {
            e.bc7_weights = None;
        }
        if !e.bc7_flat_tolerance.is_default() && inherited("encoder.bc7_flat_tolerance") {
            e.bc7_flat_tolerance = Bc7FlatTolerance::Default;
        }
        let g = &mut e.channel_guard;
        if g.r && inherited("encoder.channel_guard.r") {
            g.r = false;
        }
        if g.g && inherited("encoder.channel_guard.g") {
            g.g = false;
        }
        if g.b && inherited("encoder.channel_guard.b") {
            g.b = false;
        }
    }
    if !matches!(f, Bc1 | Bc3) {
        if e.bc1_weights.is_some() && inherited("encoder.bc1_weights") {
            e.bc1_weights = None;
        }
        if e.bc1_search != Bc1Search::Default && inherited("encoder.bc1_search") {
            e.bc1_search = Bc1Search::Default;
        }
    }
    if f != Bc1 && e.bc1_alpha && inherited("encoder.bc1_alpha") {
        e.bc1_alpha = false;
    }
    if !matches!(f, Bc1 | Bc3 | Bc7) {
        if e.perceptual && inherited("encoder.perceptual") {
            e.perceptual = false;
        }
        if e.rdo != RdoLevel::Off && inherited("encoder.rdo") {
            e.rdo = RdoLevel::Off;
        }
    }
    if !matches!(f, Bc3 | Bc4 | Bc5)
        && e.bc45_search_radius != SearchRadius::Default
        && inherited("encoder.bc45_search_radius")
    {
        e.bc45_search_radius = SearchRadius::Default;
    }
    if !matches!(f, Bc7 | Bc6hUf16) && e.effort != Effort::Default && inherited("encoder.effort") {
        e.effort = Effort::Default;
    }
}

fn place(
    ctx: &ResolveCtx,
    st: Subtype,
    from: Option<&Provenance>,
    field: &str,
    preset_rule: bool,
) -> String {
    use Provenance::*;
    match from {
        Some(User) => "--set".into(),
        Some(ProjectFile) => "sdc.toml [files]".into(),
        Some(UserConfig | ProjectConfig) => {
            let (name, config) = if from == Some(&UserConfig) {
                ("user config", ctx.user_config)
            } else {
                ("sdc.toml", ctx.project_config)
            };
            if config
                .and_then(|c| c.subtypes.get(&st.text_key()))
                .is_some_and(|v| has_field(v, field))
            {
                format!("{name} [subtypes.{}]", st.id())
            } else {
                format!("{name} [defaults]")
            }
        }
        Some(Rule(src)) => {
            let (name, index) = src.rsplit_once('#').unwrap_or((src, "0"));
            let number = index.parse::<usize>().unwrap_or_default() + 1;
            if preset_rule {
                return format!("preset {name} rule {number}");
            }
            let name = match name {
                "user" => "user config",
                "project" => "sdc.toml",
                other => other,
            };
            format!("{name} rule {number}")
        }
        Some(Preset(id) | PresetCategory(_, id)) => format!("preset {id}"),
        Some(AnalysisFact(_)) => "the automatic choice for this image".into(),
        _ => "the default settings".into(),
    }
}

pub(super) fn judge(
    rules: &TargetRules,
    ctx: &ResolveCtx,
    p: &Profile,
    prov: &BTreeMap<String, Provenance>,
    preset: PresetFields,
    warnings: &mut Vec<Warning>,
) {
    let bad_format = !rules.allows(p.format);
    let bad_header = rules.legacy_only()
        && (p.header == HeaderForm::Dx10
            || resolve_header(p.format, p.srgb_tag(), p.header) != ResolvedHeader::Legacy);
    if !bad_format && !bad_header {
        return;
    }
    let allowed = rules.formats_for(p.subtype);
    let mut reject = |field, preset_rule, reason: String| {
        let source = place(ctx, p.subtype, prov.get(field), field, preset_rule);
        warnings.push(Warning::new(
            Code::FmtTargetForbids,
            format!(
                "{source} sets {reason}. {} accepts these formats for {}: {allowed}.",
                rules.name,
                p.subtype.id()
            ),
        ));
    };
    if bad_format {
        reject(
            "format",
            preset.format,
            format!("format = {}. Choose another format", p.format.id()),
        );
    }
    if bad_header && p.header == HeaderForm::Dx10 {
        reject(
            "header",
            preset.header,
            "header = dx10. Change it to auto".into(),
        );
    } else if bad_header && !bad_format {
        reject(
            TAG_KEY,
            preset.tag,
            "a colour tag that needs DX10. Choose unorm for a legacy header".into(),
        );
    }
}

impl TargetRules {
    /// A preset alone has no settings supplied by hand.
    pub fn apply_preset(&self, p: &mut Profile) {
        let prov = BTreeMap::new();
        let replacement = apply_rules(self, p, &prov, PresetFields::default());
        resolve_bc3_storage(p);
        if replacement.is_some() {
            reset_unused_encoder_fields(p, &prov, &[]);
        }
    }

    pub fn check_preset(
        &self,
        id: &str,
        chain: &[&crate::presets::PresetFile],
    ) -> Result<(), String> {
        if chain
            .iter()
            .rev()
            .find_map(|p| p.target)
            .is_some_and(|t| t != self.base)
        {
            let base = crate::target_file::TargetId::from(self.base);
            return Err(format!(
                "Preset {id} does not match {}. Choose a preset for {}.",
                self.name,
                base.as_str()
            ));
        }
        Ok(())
    }

    /// Format names for an error on an available type.
    pub fn formats_for(&self, st: Subtype) -> String {
        let pairs = st.info().encoding_pairs(self.base);
        Format::ALL
            .into_iter()
            .filter(|f| self.allows(*f) && pairs.iter().any(|(fmt, _)| fmt == f))
            .map(|f| f.id())
            .collect::<Vec<_>>()
            .join(", ")
    }
}
