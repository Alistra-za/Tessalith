//! File limits over the base target (Note XE).
use super::*;
use crate::target_file::Swap;

/// Keep the base's fallbacks. A supported type with no legal output left has no fallback.
pub fn availability_with(base: Target, st: Subtype, rules: Option<&TargetRules>) -> Availability {
    let available = availability(base, st);
    if let Some(r) = rules {
        if available == Availability::Available
            && !encoding_pairs(st, base)
                .iter()
                .any(|(f, _)| r.allow.contains(f))
        {
            return Availability::Unavailable { fallback: None };
        }
    }
    available
}

impl ResolveCtx<'_> {
    /// Even a failed recipe or a packing input can be displayed in the plan.
    pub(crate) fn placeholder(&self, st: Subtype) -> Profile {
        let mut p = self.registry.base_profile(self.target, st);
        if let Some(r) = self.rules {
            apply_rules(r, &mut p, &BTreeMap::new(), &FormatSources::default());
            resolve_bc3_storage(&mut p);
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

pub(super) fn apply_rules(
    rules: &TargetRules,
    p: &mut Profile,
    prov: &BTreeMap<String, Provenance>,
    sources: &FormatSources,
) -> Option<(Format, Format)> {
    let asked = p.format;
    let mut replacement = None;
    if !rules.allow.contains(&asked) && !by_hand(prov.get("format"), sources.format_from_preset) {
        if let Some(swap) = rules.replace.get(&asked) {
            p.format = match *swap {
                Swap::One(f) => f,
                Swap::ByAlpha { opaque, alpha } => {
                    if p.alpha.policy == AlphaPolicy::Remove {
                        opaque
                    } else {
                        alpha
                    }
                }
            };
            replacement = Some((asked, p.format));
            if asked.is_hdr() != p.format.is_hdr()
                && !by_hand(prov.get(TAG_KEY), sources.tag_rule_from_preset)
            {
                if let Some((_, tag)) = encoding_pairs(p.subtype, p.target)
                    .iter()
                    .find(|(f, _)| *f == p.format)
                {
                    p.color.tag = *tag;
                }
            }
        }
    }
    if rules.legacy_only {
        if p.header == HeaderForm::Dx10
            && !by_hand(prov.get("header"), sources.header_rule_from_preset)
        {
            p.header = HeaderForm::Auto;
        }
        if p.header == HeaderForm::Auto
            && resolve_header(p.format, p.srgb_tag(), p.header) != ResolvedHeader::Legacy
            && resolve_header(p.format, p.srgb_tag(), HeaderForm::Legacy) == ResolvedHeader::Legacy
        {
            p.header = HeaderForm::Legacy;
        }
    }
    replacement
}

fn place(ctx: &ResolveCtx, st: Subtype, from: Option<&Provenance>, field: &str) -> String {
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
                .and_then(|c| c.subtypes.get(&st))
                .and_then(|v| v.get(field))
                .is_some()
            {
                format!("{name} [subtypes.{}]", st.id())
            } else {
                format!("{name} [defaults]")
            }
        }
        Some(Rule(src)) => {
            let (name, index) = src.rsplit_once('#').unwrap_or((src, "0"));
            let number = index.parse::<usize>().unwrap_or_default() + 1;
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
    warnings: &mut Vec<Warning>,
) {
    // A forbidden BC3 request cannot be hidden by BC1 storage. Conversely an
    // allowed BC3 request must not write BC1 if the target excludes it.
    let asked = p.format_requested.unwrap_or(p.format);
    let bad_format = !rules.allow.contains(&asked) || !rules.allow.contains(&p.format);
    let bad_header = rules.legacy_only
        && (p.header == HeaderForm::Dx10
            || resolve_header(p.format, p.srgb_tag(), p.header) != ResolvedHeader::Legacy);
    if !bad_format && !bad_header {
        return;
    }
    let allowed = rules.formats_for(p.subtype);
    let mut reject = |field, reason: String| {
        let source = place(ctx, p.subtype, prov.get(field), field);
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
        let storage = if asked != p.format {
            " (stored as bc1 with alpha removed)"
        } else {
            ""
        };
        reject(
            "format",
            format!("format = {}{storage}. Choose another format", asked.id()),
        );
    }
    if bad_header && p.header == HeaderForm::Dx10 {
        reject("header", "header = dx10. Change it to auto".into());
    } else if bad_header && !bad_format {
        reject(
            "color.tag",
            "a colour tag that needs DX10. Choose unorm for a legacy header".into(),
        );
    }
}

impl TargetRules {
    /// Format names for an error on an available type.
    pub fn formats_for(&self, st: Subtype) -> String {
        let pairs = encoding_pairs(st, self.base);
        self.allow
            .iter()
            .filter(|f| pairs.iter().any(|(fmt, _)| fmt == *f))
            .map(|f| f.id())
            .collect::<Vec<_>>()
            .join(", ")
    }
}
