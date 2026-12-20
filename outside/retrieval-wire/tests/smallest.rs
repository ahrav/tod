use retrieval_wire::cases::{Case, controls, run};
use retrieval_wire::flaw::{FLAWS, Flaw};

const SMALLEST: [&str; 17] = [
    "a_binding_under_another_version_is_rejected",
    "a_reply_to_an_earlier_bind_is_passed_over",
    "a_part_is_told_from_the_whole",
    "stale_is_told_from_current",
    "a_denial_is_told_and_asked_once",
    "a_silent_outage_ends_at_the_deadline",
    "a_reply_behind_a_cancel_is_passed_over",
    "more_hits_than_the_limit_are_rejected",
    "hits_of_an_unasked_source_are_rejected",
    "a_source_with_no_report_is_a_gap",
    "a_changed_revision_is_told",
    "content_under_another_revision_is_rejected",
    "a_key_hidden_since_the_find_leaves_no_trace",
    "a_denied_read_is_told_and_asked_once",
    "an_unavailable_read_is_told",
    "a_second_read_asks_the_provider",
    "a_late_reply_to_a_consumer_before_is_passed_over",
];

fn red(cases: &[Case], flaw: Flaw) -> Vec<&'static str> {
    let fails = |case: &&Case| run(case, flaw).is_err();
    cases.iter().filter(fails).map(|case| case.name).collect()
}

fn shown() -> Vec<(Flaw, Vec<&'static str>)> {
    let controls = controls();
    let reds = FLAWS.iter().map(|entry| (entry.0, red(&controls, entry.0)));
    reds.filter(|(_, red)| !red.is_empty()).collect()
}

#[test]
fn seventeen_control_cases_turn_red_every_flaw_that_a_control_shows() {
    let shown = shown();
    assert_eq!(shown.len(), 26);
    for (flaw, red) in &shown {
        assert!(red.iter().any(|case| SMALLEST.contains(case)), "{flaw:?}");
    }
}

#[test]
fn no_set_of_fewer_control_cases_does() {
    let shown = shown();
    let forced: Vec<&str> = shown
        .iter()
        .filter(|(_, red)| red.len() == 1)
        .map(|(_, red)| red[0])
        .collect();
    assert_eq!(forced.len(), 13);
    assert!(forced.iter().all(|case| SMALLEST.contains(case)));
    let apart = [
        Flaw::AnyBinding,
        Flaw::CountsHits,
        Flaw::GapAsWhole,
        Flaw::CachesReads,
    ];
    let of = |flaw: Flaw| &shown.iter().find(|entry| entry.0 == flaw).unwrap().1;
    let mut seen = forced.clone();
    for flaw in apart {
        let red = of(flaw);
        assert!(red.iter().all(|case| !seen.contains(case)), "{flaw:?}");
        seen.extend(red.iter().copied());
    }
}
