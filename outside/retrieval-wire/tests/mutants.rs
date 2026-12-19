use retrieval_wire::cases::{Case, controls, plain, run};
use retrieval_wire::flaw::{FLAWS, Flaw, ROWS_ALONE};

fn red(cases: &[Case], flaw: Flaw) -> Vec<&'static str> {
    let fails = |case: &&Case| run(case, flaw).is_err();
    cases.iter().filter(fails).map(|case| case.name).collect()
}

fn shown_by(cases: &[Case]) -> Vec<Flaw> {
    let shown = |(flaw, _, _): &&(Flaw, &str, bool)| !red(cases, *flaw).is_empty();
    FLAWS.iter().filter(shown).map(|entry| entry.0).collect()
}

fn split() -> (Vec<Case>, Vec<Case>) {
    plain().into_iter().partition(|case| case.lays.is_empty())
}

#[test]
fn the_cases_with_no_control_show_one_flaw() {
    let (alone, _) = split();
    assert_eq!(alone.len(), 9);
    assert_eq!(shown_by(&alone), [Flaw::KeyAlone]);
}

#[test]
fn the_cases_on_the_consumers_own_inputs_show_three_flaws() {
    let (_, own) = split();
    assert_eq!(own.len(), 3);
    let shown = [
        Flaw::OffersEveryOwnRecord,
        Flaw::KeepsAcrossBind,
        Flaw::KeyAlone,
    ];
    assert_eq!(shown_by(&own), shown);
}

#[test]
fn the_control_cases_show_every_flaw_but_the_offer_of_every_own_record() {
    let controls = controls();
    assert_eq!(controls.len(), 33);
    let passed = |(flaw, _, _): &&(Flaw, &str, bool)| red(&controls, *flaw).is_empty();
    let passed: Vec<Flaw> = FLAWS.iter().filter(passed).map(|entry| entry.0).collect();
    assert_eq!(passed, [Flaw::OffersEveryOwnRecord]);
}

#[test]
fn each_named_flaw_turns_red_under_these_controls() {
    let controls = controls();
    let other_id = [
        "a_reply_under_another_id_is_passed_over",
        "a_late_reply_is_passed_over",
        "a_reply_behind_a_cancel_is_passed_over",
        "a_read_reply_under_another_id_is_passed_over",
        "a_late_read_reply_is_passed_over",
        "a_second_copy_of_a_reply_is_passed_over",
        "a_late_reply_to_a_consumer_before_is_passed_over",
    ];
    let late = [
        "a_silent_outage_ends_at_the_deadline",
        "a_late_reply_is_passed_over",
        "an_unavailable_read_is_told",
        "a_late_read_reply_is_passed_over",
        "a_late_reply_to_a_consumer_before_is_passed_over",
    ];
    let count = [
        "a_missing_key_is_told",
        "a_key_hidden_since_the_find_leaves_no_trace",
    ];
    let named: [(Flaw, &[&str]); 7] = [
        (Flaw::PartAsWhole, &["a_part_is_told_from_the_whole"]),
        (Flaw::AnyRequestId, &other_id),
        (Flaw::WaitsPastDeadline, &late),
        (
            Flaw::DeafToCancel,
            &["a_reply_behind_a_cancel_is_passed_over"],
        ),
        (
            Flaw::AnyRevision,
            &["content_under_another_revision_is_rejected"],
        ),
        (Flaw::CountsHits, &count),
        (Flaw::OffersEveryOwnRecord, &[]),
    ];
    for (flaw, cases) in named {
        assert_eq!(red(&controls, flaw), cases, "{flaw:?}");
    }
    let marked = |(_, _, named): &&(Flaw, &str, bool)| *named;
    assert_eq!(FLAWS.iter().filter(marked).count(), 7);
}

#[test]
fn every_flaw_fails_a_case() {
    let (plain, controls) = (plain(), controls());
    for (flaw, _, _) in FLAWS {
        let reds = red(&plain, flaw).len() + red(&controls, flaw).len();
        assert!(reds > 0, "{flaw:?}");
    }
}

#[test]
fn a_consumer_that_sees_the_rows_alone_fails_these_cases() {
    let mut cases = plain();
    cases.extend(controls());
    let both = [
        "find_keeps_the_limit",
        "a_refusal_states_its_cause",
        "an_unsupported_version_is_refused",
        "a_reply_to_an_earlier_bind_is_passed_over",
    ];
    let again = [
        "a_source_outside_the_grant_answers_as_denied",
        "a_denial_is_told_and_asked_once",
        "a_gap_of_an_unneeded_source_is_recorded",
    ];
    let once = [
        "a_part_is_told_from_the_whole",
        "an_outage_of_a_source_is_told_and_asked_again",
        "a_stated_outage_is_told",
    ];
    assert_eq!(ROWS_ALONE, [Flaw::RowsAsksAgain, Flaw::RowsAsksOnce]);
    assert_eq!(
        red(&cases, Flaw::RowsAsksAgain),
        [both.as_slice(), &again].concat()
    );
    assert_eq!(
        red(&cases, Flaw::RowsAsksOnce),
        [both.as_slice(), &once].concat()
    );
}
