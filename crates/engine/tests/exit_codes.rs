//! Spec §8 exit codes: 3 fatal > 2 usage/config > 1 partial > 4 validation failed > 0 success, and DECISIONS
//! Note I (intentional skips do not make a batch partial).
use engine::api::*;

#[test]
fn only_deliberate_plan_skips_have_a_non_duplicate_kind() {
    use engine::{
        codes::Code,
        config::Target,
        events::{NullSink, Reporter, SkipKind},
    };
    let d = tempfile::tempdir().unwrap();
    let engine = Engine::new().unwrap();
    let rep = Reporter::new(std::sync::Arc::new(NullSink), "skips");
    let cancel = CancelToken::default();
    for deliberate in [true, false] {
        let mut req = BatchRequest::new(vec![d.path().into()], d.path().join("out"), Target::Cs);
        req.dry_run = true;
        let mut plan = engine.plan(req, &rep, &cancel).unwrap();
        for (i, code) in Code::ALL
            .iter()
            .copied()
            .map(Some)
            .chain([None])
            .enumerate()
        {
            let skipped = SkippedFile {
                path: d.path().join(format!("{i}.png")),
                output: plan.request.output_root.join(format!("{i}.dds")),
                set: None,
                code,
                reason: String::new(),
            };
            if (skipped.kind() != SkipKind::Duplicate) == deliberate {
                plan.skipped.push(skipped);
            }
        }
        let n = plan.skipped.len() as u32;
        assert_eq!(
            n,
            if deliberate {
                6
            } else {
                Code::ALL.len() as u32 + 1 - 6
            }
        );
        let summary = engine.run(plan, &rep, &cancel).unwrap();
        assert_eq!(summary.skipped, n);
        assert_eq!(summary.skipped_intentional, if deliberate { n } else { 0 });
        assert_eq!(summary.exit_code(), if deliberate { 0 } else { 1 });
    }
}

#[test]
fn an_also_check_failure_alone_exits_4() {
    use engine::also::{AlsoSummary, Phase};
    let mut s = AlsoSummary {
        phases: vec![(
            Phase::Pbr,
            BatchSummary {
                checked_failed: 1,
                ..Default::default()
            },
        )],
        copied: 0,
        sets: vec![],
        folders: Default::default(),
        notes: vec![],
        helper_lines: vec![],
        cancelled_after: None,
        error: None,
        unmade: vec![],
        not_run: vec![],
    };
    assert_eq!(s.exit_code(), 4);
    s.cancelled_after = Some(Phase::Vanilla);
    assert_eq!(s.exit_code(), 1);
}

#[test]
fn precedence_partial_over_validation_over_success() {
    let mut s = BatchSummary::default();
    assert_eq!(s.exit_code(), 0);
    s.converted = 5;
    s.up_to_date = 3;
    assert_eq!(s.exit_code(), 0);
    s.validation_failed = 1;
    assert_eq!(s.exit_code(), 4);
    // Intentional skips (Note I) leave 4 alone; an unintended skip makes the batch partial.
    (s.skipped, s.skipped_intentional) = (2, 2);
    assert_eq!(s.exit_code(), 4);
    s.skipped = 3;
    assert_eq!(s.exit_code(), 1);
    // Each partial cause outranks 4 by itself.
    for mutate in [
        (|s: &mut BatchSummary| s.failed = 1) as fn(&mut BatchSummary),
        |s| s.cancelled.push("a.png".into()),
    ] {
        let mut s = BatchSummary {
            validation_failed: 1,
            ..Default::default()
        };
        assert_eq!(s.exit_code(), 4);
        mutate(&mut s);
        assert_eq!(s.exit_code(), 1);
    }
    assert_eq!(EngineError::Usage("x".into()).exit_code(), 2);
    assert_eq!(EngineError::Config("x".into()).exit_code(), 2);
    assert_eq!(EngineError::Fatal("x".into()).exit_code(), 3);
}

#[test]
fn cancelled_alone_is_partial_and_intentional_skips_alone_are_success() {
    let s = BatchSummary {
        cancelled: vec!["a.png".into()],
        ..Default::default()
    };
    assert_eq!(s.exit_code(), 1);
    let s = BatchSummary {
        skipped: 4,
        skipped_intentional: 4,
        ..Default::default()
    };
    assert_eq!(s.exit_code(), 0);
}
