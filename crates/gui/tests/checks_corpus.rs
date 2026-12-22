//! v2 artist checks, Task 2 Step 6: how often each check fires on the owner's 10k test set (thresholds are tuned
//! against warning spam). Owner data: `#[ignore]`, gated on `SDC_TEXTURES_10K`. Run with
//! `cargo test -p sdc-gui --release --test it checks_corpus:: -- --ignored --nocapture`.
use engine::api::*;
use engine::config::{NormalFamily, Subtype, Target};
use engine::events::*;
use engine::session::AnalysisCache;
use sdc_gui::model::checks::{texture_checks, HeightNeutral};
use sdc_gui::settings::ChecksSettings;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

/// The value at each of the quantiles in `qs` (nearest rank); empty for an empty list.
fn quantiles(mut v: Vec<f64>, qs: &[f64]) -> Vec<(f64, f64)> {
    v.retain(|x| x.is_finite());
    v.sort_by(f64::total_cmp);
    if v.is_empty() {
        return vec![];
    }
    qs.iter()
        .map(|&q| (q, v[((v.len() - 1) as f64 * q).round() as usize]))
        .collect()
}

#[test]
#[ignore = "owner data: set SDC_TEXTURES_10K"]
fn checks_counts_on_textures_10k() {
    let Some(root) = std::env::var_os("SDC_TEXTURES_10K").map(PathBuf::from) else {
        eprintln!("SDC_TEXTURES_10K unset: skipped");
        return;
    };
    assert!(root.is_dir(), "{} is not a folder", root.display());
    let mut c = AnalysisCache::default();
    c.checks = true;
    let out = std::env::temp_dir().join("sdc-checks-corpus-out");
    let plan = Engine::new()
        .unwrap()
        .plan_cached(
            BatchRequest {
                recursive: true,
                ..BatchRequest::new(vec![root], out, Target::Cs)
            },
            &Reporter::new(Arc::new(NullSink), "corpus"),
            &CancelToken::default(),
            &c,
        )
        .unwrap();
    let on = ChecksSettings::default();
    let mut codes: BTreeMap<String, usize> = BTreeMap::new();
    let mut subtypes: BTreeMap<String, usize> = BTreeMap::new();
    // Per-threshold distributions over the sub-type each rule reads.
    let mut dist: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    let (mut normals, mut vanilla_n) = (0usize, 0usize);
    let (mut curl_ratio, mut steep) = (vec![], vec![]);
    for job in &plan.jobs {
        // As `items.rs` reads it: a normal with a packed flow is checked by its own file's analysis (Note PP), and its
        // sub-type keeps it out of the normal statistics below.
        let packed = job.fill.as_ref().is_some_and(|f| f.two_channel());
        let a = if packed {
            job.source.and_then(|s| c.analysis_of(&job.input, s))
        } else {
            c.analysis(job)
        };
        let Some(a) = a else { continue };
        let Some(s) = &a.checks else { continue };
        let st = job.profile.subtype;
        // The green check's population (Note PQ5): no dual-vector normal.
        if matches!(
            st.normal_family(),
            Some(NormalFamily::Tangent(_) | NormalFamily::ModelSpace)
        ) {
            normals += 1;
            if let Some(k) = s.curl.filter(|k| k.as_stored > 0.0) {
                curl_ratio.push(k.flipped / k.as_stored);
            }
        }
        vanilla_n += usize::from(st == Subtype::Normal);
        if let Some(x) = s.steep {
            steep.push(x);
        }
        *subtypes.entry(format!("{st:?}")).or_default() += 1;
        let sh = |n: u64| n as f64 / s.texels.max(1) as f64;
        let mut add = |k: &'static str, v: f64| dist.entry(k).or_default().push(v);
        if st == Subtype::Height {
            add("height steep share", s.steep.unwrap_or(0.0));
            add(
                "height range used (codes)",
                f64::from(a.channels[0].max - a.channels[0].min) * 255.0,
            );
            add(
                "height clip share (0 or 255)",
                sh(s.bands[0].eq0 + s.bands[0].eq255),
            );
            add("height mean", a.channels[0].mean);
        }
        for w in texture_checks(job, &a, HeightNeutral::Half, &on) {
            // The kind of finding (parallax), so each threshold has its own count.
            let kind = if w.code == engine::codes::Code::ChkParallax {
                ["only", "clipped", "4/255", "white", "steps"]
                    .into_iter()
                    .find(|k| w.message.contains(k))
                    .unwrap_or("other")
            } else {
                ""
            };
            *codes
                .entry(format!("{} {kind} ({st:?})", w.code.as_str()))
                .or_default() += 1;
        }
    }
    println!(
        "jobs {}, skipped {}, failed {}, normals {normals}, vanilla _n {vanilla_n}",
        plan.jobs.len(),
        plan.skipped.len(),
        plan.failed.len()
    );
    if let Some(s) = plan.skipped.first() {
        println!("first skip: {} ({})", s.path.display(), s.reason);
    }
    for (k, n) in &codes {
        println!("{k}: {n}");
    }
    println!("types: {subtypes:?}");
    let qs = [0.01, 0.05, 0.25, 0.5, 0.75, 0.9, 0.95, 0.99];
    for (k, v) in dist {
        let n = v.len();
        let q: Vec<String> = quantiles(v, &qs)
            .iter()
            .map(|(q, x)| format!("p{:.0} {x:.4}", q * 100.0))
            .collect();
        println!("{k} (n {n}): {}", q.join(", "));
    }
    let qs = [0.01, 0.05, 0.25, 0.5, 0.75, 0.95, 0.99];
    println!("curl flipped/as_stored: {:?}", quantiles(curl_ratio, &qs));
    println!("steep share: {:?}", quantiles(steep, &qs));
}
