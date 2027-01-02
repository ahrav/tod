use super::{Check, Concern, Snapshot, Tally};
use crate::records::{DeliveryId, Event, EventStatus, Key, SourceId, WaitState};
use crate::verbs::{HealthState, IntakeHealth};

/// I1.a requires a stored event with the same delivery id for each of a source's first `stored` pushes.
pub fn i1_a(snapshot: &Snapshot) -> Tally {
    let mut check = Check::new("i1_a");
    let events = snapshot.events_by_delivery();
    for log in snapshot.sources().values() {
        for key in log.pushed.iter().take(log.stored) {
            check.premise();
            if !events.contains_key(&(&log.source, key)) {
                let delivery = DeliveryId::new(log.source.clone(), key.clone());
                check.fail("I1.a", Concern::Delivery(delivery));
            }
        }
        if log.stored > log.pushed.len() {
            check.fail("I1.a", Concern::Source(log.source.clone()));
        }
    }
    check.tally
}

pub fn i1_b(snapshot: &Snapshot) -> Tally {
    let mut check = Check::new("i1_b");
    for log in snapshot.sources().values().filter(|log| log.acked > 0) {
        check.premise();
        if log.acked > log.stored {
            check.fail("I1.b", Concern::Source(log.source.clone()));
        }
    }
    check.tally
}

/// I1.c: each delivery id of a stored event counts one premise, and fails where a second stored event carries it.
/// Every event counts, whatever its status, binding and correlation id.
pub fn i1_c(snapshot: &Snapshot) -> Tally {
    let mut check = Check::new("i1_c");
    for ((source, key), one) in snapshot.events_by_delivery() {
        check.premise();
        if one.is_none() {
            let delivery = DeliveryId::new(source.clone(), key.clone());
            check.fail("I1.c", Concern::Delivery(delivery));
        }
    }
    check.tally
}

pub fn i3_a(snapshot: &Snapshot) -> Tally {
    let mut check = Check::new("i3_a");
    for event in snapshot.events() {
        let Some(correlation) = event.correlation_id else {
            continue;
        };
        if event.status == EventStatus::Handled {
            check.premise();
            let settled = snapshot
                .wait(correlation)
                .is_some_and(|wait| wait.state != WaitState::Open);
            if !settled {
                check.fail("I3.a", Concern::Key(Key::Event(event.id)));
            }
        }
    }
    check.tally
}

/// I5.e and I5.f evaluate `answer.state` for `source` at `snapshot.at()`. The cursor's age counts from its
/// `checked_at`, or from its `created_at` where `checked_at` is `None`. At an age up to and including
/// `stale_after_ms`, the required state is `Unreadable` where the cursor holds a `last_failure`, else `Busy`
/// where the source has a `Pending` event, else `Quiet`. At a greater age `Stale` is allowed, and `Unreadable`
/// too where the cursor holds a `last_failure`. A wrong answer is I5.f where the cursor holds a `last_failure`
/// at an age within the bound, else I5.e. A source without a cursor fails I5.e.
pub fn i5_e(snapshot: &Snapshot, source: &SourceId, answer: &IntakeHealth) -> Tally {
    let mut check = Check::new("i5_e");
    check.premise();
    let concern = Concern::Source(source.clone());
    let Some(cursor) = snapshot.cursor(source.clone()) else {
        check.fail("I5.e", concern);
        return check.tally;
    };
    let since = cursor.checked_at.unwrap_or(cursor.created_at);
    let elapsed = snapshot.at().as_millis().saturating_sub(since.as_millis());
    let past = elapsed > cursor.stale_after_ms;
    let failed = cursor.last_failure.is_some();
    let pending = (source, EventStatus::Pending);
    let waiting = |event: &Event| (event.delivery_id.source(), event.status) == pending;
    let (allowed, clause): (&[HealthState], _) = match (past, failed) {
        (true, true) => (&[HealthState::Stale, HealthState::Unreadable], "I5.e"),
        (true, false) => (&[HealthState::Stale], "I5.e"),
        (false, true) => (&[HealthState::Unreadable], "I5.f"),
        (false, false) if snapshot.events().any(waiting) => (&[HealthState::Busy], "I5.e"),
        (false, false) => (&[HealthState::Quiet], "I5.e"),
    };
    if !allowed.contains(&answer.state) {
        check.fail(clause, concern);
    }
    check.tally
}

#[cfg(test)]
mod tests {
    use super::super::snapshot::fixture::{
        Fixture, STALE_AFTER_MS, assert_only, assert_violation, at, correlation, delivery,
        event_id, functions, source, task_id,
    };
    use super::super::{Violation, check_state};
    use super::{Concern, IntakeHealth, Tally, i1_a, i1_b, i1_c, i3_a, i5_e};
    use crate::records::{EventStatus, Key, Position, WaitState};
    use crate::verbs::HealthState;

    const NOW: u64 = 1_000;
    const BOUND: u64 = NOW + STALE_AFTER_MS;

    fn history() -> Fixture {
        let mut fixture = Fixture::new(NOW);
        fixture.push("alpha", &["a1", "a2", "a3"], 2, 2);
        fixture.event(1, ("alpha", "a1"), EventStatus::Handled, Some(1), Some(1));
        fixture.event(2, ("alpha", "a2"), EventStatus::Handled, None, None);
        fixture.wait(1, 1, 5_000, WaitState::Completed);
        fixture.push("gamma", &["g1"], 1, 1);
        fixture.event(3, ("gamma", "g1"), EventStatus::Pending, None, None);
        fixture.cursor("alpha", 900, Some(NOW), None);
        fixture.cursor("beta", 900, Some(NOW), Some(NOW + 50));
        fixture.cursor("gamma", 900, Some(NOW), None);
        fixture.cursor("delta", NOW, None, Some(NOW + 50));
        fixture.cursor("epsilon", NOW, None, None);
        fixture.cursor("zeta", 900, Some(NOW), Some(NOW - 50));
        fixture.event(4, ("beta", "b1"), EventStatus::Pending, Some(2), Some(2));
        fixture.wait(2, 2, 5_000, WaitState::Open);
        fixture.push("beta", &["b1"], 0, 0);
        fixture
    }

    fn probe(fixture: &Fixture, name: &str, millis: u64, state: HealthState) -> Tally {
        let snapshot = fixture.snapshot().stamped(at(millis));
        i5_e(
            &snapshot,
            &source(name),
            &IntakeHealth::new(state, Position::START, 0),
        )
    }

    const PASSING_PROBES: [(&str, u64, HealthState); 10] = [
        ("alpha", BOUND, HealthState::Quiet),
        ("alpha", BOUND + 1, HealthState::Stale),
        ("beta", BOUND, HealthState::Unreadable),
        ("beta", BOUND + 1, HealthState::Stale),
        ("gamma", BOUND, HealthState::Busy),
        ("delta", BOUND, HealthState::Unreadable),
        ("epsilon", BOUND, HealthState::Quiet),
        ("epsilon", BOUND + 1, HealthState::Stale),
        ("zeta", BOUND, HealthState::Unreadable),
        ("zeta", BOUND + 1, HealthState::Stale),
    ];

    #[test]
    fn the_state_history_passes_every_check() {
        let snapshot = history().snapshot();
        for (source, log) in snapshot.sources() {
            let cursor = snapshot
                .cursor(source.clone())
                .expect("the registered source");
            assert_eq!(usize::try_from(cursor.position.get()), Ok(log.stored));
        }
        let tally = check_state(&snapshot);
        assert!(tally.is_clean(), "{tally:?}");
        assert_eq!(
            tally.premise_count("i1_a"),
            3,
            "a1, a2 and g1; a3 lies past the position"
        );
        assert_eq!(
            tally.premise_count("i1_b"),
            2,
            "alpha and gamma, acknowledged as stored; beta stands at the start"
        );
        assert_eq!(
            tally.premise_count("i3_a"),
            1,
            "a1 alone; a2 carries no correlation and b1 is Pending"
        );
        assert_eq!(tally.premise_count("i1_c"), 4, "a1, a2, b1 and g1");
        for (name, millis, state) in PASSING_PROBES {
            let tally = probe(&history(), name, millis, state);
            assert!(tally.is_clean(), "{name} at {millis}: {tally:?}");
            assert_eq!(tally.premise_count("i5_e"), 1);
        }
    }

    #[test]
    fn i5_e_reads_the_answers_state_and_the_sources_own_records_alone() {
        let mut bare = history();
        bare.records
            .retain(|key, _| matches!(key, Key::Event(_) | Key::SourceCursor(_)));
        for (name, millis, state) in PASSING_PROBES {
            let answer = IntakeHealth {
                checked_at: Some(at(1)),
                pending: 7,
                oldest_pending_at: Some(at(1)),
                ..IntakeHealth::new(state, Position::START, 0)
            };
            let snapshot = bare.snapshot().stamped(at(millis));
            let tally = i5_e(&snapshot, &source(name), &answer);
            assert!(tally.is_clean(), "{name} at {millis}: {tally:?}");
        }
    }

    #[test]
    fn i1_a_and_i1_b_hold_over_every_position_and_every_set_of_events() {
        let all = ["k1", "k2", "k3"];
        for (keys, mask, stored, acked) in [&all[..0], &all[..1], &all[..]]
            .into_iter()
            .flat_map(|keys| (0..8_usize).map(move |mask| (keys, mask)))
            .flat_map(|(keys, mask)| (0..=4_usize).map(move |stored| (keys, mask, stored)))
            .flat_map(|(keys, mask, stored)| {
                (0..=4_usize).map(move |acked| (keys, mask, stored, acked))
            })
        {
            let pushes = keys.len();
            let case =
                format!("{pushes} pushes, events {mask:03b}, stored {stored}, acked {acked}");
            let mut fixture = Fixture::new(NOW);
            fixture.push("alpha", keys, stored, acked);
            for (bit, (event, key)) in (1..).zip(all).enumerate() {
                let (status, task) = [
                    (EventStatus::Pending, None),
                    (EventStatus::Handled, Some(1)),
                ][bit % 2];
                if mask >> bit & 1 == 1 {
                    fixture.event(event, ("alpha", key), status, task, None);
                }
            }
            let covered = stored.min(keys.len());
            let missing = (0..covered).filter(|bit| mask >> bit & 1 == 0).count();
            let found = i1_a(&fixture.snapshot());
            assert_eq!(
                found.violations.len(),
                missing + usize::from(stored > keys.len()),
                "{case}"
            );
            assert_eq!(found.premises["i1_a"], covered as u64, "{case}");
            let found = i1_b(&fixture.snapshot());
            assert_eq!(
                found.violations.len(),
                usize::from(acked > stored),
                "{case}"
            );
            assert_eq!(found.premises["i1_b"], u64::from(acked > 0), "{case}");
        }
    }

    #[test]
    fn i3_a_holds_over_every_event_and_wait() {
        let waits = [
            None,
            Some(WaitState::Open),
            Some(WaitState::Completed),
            Some(WaitState::TimedOut),
            Some(WaitState::Cancelled),
        ];
        for (wait, now, second) in waits
            .into_iter()
            .flat_map(|wait| [(wait, NOW), (wait, 9_000)])
            .flat_map(|(wait, now)| [(wait, now, false), (wait, now, true)])
        {
            for status in [EventStatus::Pending, EventStatus::Handled] {
                for (correlated, bound) in [None, Some(1)].into_iter().flat_map(|correlated| {
                    [None, Some(1), Some(2)].map(|bound| (correlated, bound))
                }) {
                    let case = format!("{wait:?} at {now}, {status:?}, {correlated:?}, {bound:?}");
                    let mut fixture = Fixture::new(now);
                    fixture.event(1, ("replies", "c1"), status, bound, correlated);
                    if second {
                        fixture.event(2, ("replies", "c2"), EventStatus::Pending, None, Some(1));
                    }
                    if let Some(state) = wait {
                        fixture.wait(1, 1, 5_000, state);
                    }
                    let judged = status == EventStatus::Handled && correlated.is_some();
                    let unsettled = matches!(wait, None | Some(WaitState::Open));
                    let found = i3_a(&fixture.snapshot());
                    assert_eq!(found.premises["i3_a"], u64::from(judged), "{case}");
                    assert_eq!(
                        found.violations.len(),
                        usize::from(judged && unsettled),
                        "{case}"
                    );
                }
            }
        }
    }

    #[test]
    fn i5_e_holds_over_every_cursor_event_time_and_answer() {
        use HealthState::{Busy, Quiet, Stale, Unreadable};
        let since = 2_000;
        let cursors = [(None, since), (Some(since), 1_000)];
        let failures = [None, Some(since - 10), Some(since + 10)];
        let events = [
            None,
            Some(("alpha", None)),
            Some(("alpha", Some(1))),
            Some(("beta", None)),
        ];
        let ages = [0, STALE_AFTER_MS, STALE_AFTER_MS + 1, 50 * STALE_AFTER_MS];
        for ((checked, created), failed) in cursors
            .into_iter()
            .flat_map(|cursor| failures.map(|failed| (cursor, failed)))
        {
            for (event, age) in events
                .into_iter()
                .flat_map(|event| ages.map(|age| (event, age)))
            {
                let mut fixture = Fixture::new(since + age);
                fixture.cursor("alpha", created, checked, failed);
                fixture.cursor("beta", created, checked, None);
                if let Some((from, bound)) = event {
                    fixture.event(1, (from, "k1"), EventStatus::Pending, bound, None);
                }
                fixture.event(2, ("alpha", "k2"), EventStatus::Handled, Some(1), None);
                let (past, own) = (age > STALE_AFTER_MS, matches!(event, Some(("alpha", _))));
                let allowed: &[HealthState] = match (past, failed.is_some(), own) {
                    (true, true, _) => &[Stale, Unreadable],
                    (true, false, _) => &[Stale],
                    (false, true, _) => &[Unreadable],
                    (false, false, true) => &[Busy],
                    (false, false, false) => &[Quiet],
                };
                let clause = if !past && failed.is_some() {
                    "I5.f"
                } else {
                    "I5.e"
                };
                for state in [Quiet, Busy, Stale, Unreadable] {
                    let case = format!("{checked:?} {failed:?} {event:?} age {age} {state:?}");
                    let found = probe(&fixture, "alpha", since + age, state);
                    let clauses: Vec<_> =
                        found.violations.iter().map(|found| found.clause).collect();
                    let expected = if allowed.contains(&state) {
                        vec![]
                    } else {
                        vec![clause]
                    };
                    assert_eq!(clauses, expected, "{case}");
                }
            }
        }
    }

    #[test]
    fn the_state_functions_read_no_record_outside_their_clause() {
        let full = history().snapshot();
        let mut bare = history();
        bare.records.retain(|key, _| matches!(key, Key::Event(_)));
        for event in 1..=4 {
            bare.edit_event(event, |event| {
                (event.status, event.task) = (EventStatus::Pending, None);
                event.correlation_id = None;
            });
        }
        assert_eq!(i1_a(&bare.snapshot()), i1_a(&full));
        assert_eq!(i1_b(&bare.snapshot()), i1_b(&full));
        assert_eq!(i1_c(&bare.snapshot()), i1_c(&full));
        bare.push("gamma", &["g1"], 1, 2);
        assert_only(&i1_b(&bare.snapshot()), "I1.b");
        bare.remove(&Key::Event(event_id(1)));
        assert_only(&i1_a(&bare.snapshot()), "I1.a");
        let mut bare = history();
        bare.records
            .retain(|key, _| matches!(key, Key::Event(_) | Key::Wait(_)));
        bare.edit_event(1, |event| event.task = Some(task_id(9)));
        assert_eq!(i3_a(&bare.snapshot()), i3_a(&full));
        bare.edit_wait(1, |wait| wait.state = WaitState::Open);
        assert_only(&i3_a(&bare.snapshot()), "I3.a");
    }

    #[test]
    fn an_event_removed_below_the_stored_position_fails_i1_a() {
        let mut fixture = history();
        fixture.remove(&Key::Event(event_id(1)));
        let missing = Concern::Delivery(delivery("alpha", "a1"));
        assert_violation(&i1_a(&fixture.snapshot()), "i1_a", "I1.a", &missing);
        assert_only(&check_state(&fixture.snapshot()), "I1.a");
    }

    #[test]
    fn an_acknowledgement_past_the_stored_length_fails_i1_b() {
        let mut fixture = history();
        fixture.push("alpha", &["a1", "a2", "a3"], 2, 3);
        let alpha = Concern::Source(source("alpha"));
        assert_violation(&i1_b(&fixture.snapshot()), "i1_b", "I1.b", &alpha);
        assert_only(&check_state(&fixture.snapshot()), "I1.b");
    }

    #[test]
    fn an_acknowledgement_behind_the_stored_position_passes_i1_b() {
        let mut fixture = history();
        fixture.push("alpha", &["a1", "a2", "a3"], 2, 1);
        let tally = check_state(&fixture.snapshot());
        assert!(tally.is_clean(), "{tally:?}");
        assert_eq!(tally.premise_count("i1_b"), 2);
        fixture.push("alpha", &["a1", "a2", "a3"], 2, 0);
        let tally = check_state(&fixture.snapshot());
        assert!(tally.is_clean(), "{tally:?}");
        assert_eq!(
            tally.premise_count("i1_b"),
            1,
            "gamma alone is acknowledged"
        );
    }

    #[test]
    fn a_stored_position_past_the_last_push_fails_i1_a() {
        let mut fixture = history();
        fixture.push("gamma", &["g1"], 2, 2);
        let gamma = Concern::Source(source("gamma"));
        assert_violation(&i1_a(&fixture.snapshot()), "i1_a", "I1.a", &gamma);
        assert_only(&check_state(&fixture.snapshot()), "I1.a");
    }

    #[test]
    fn an_acknowledgement_past_the_stored_position_beyond_the_last_push_fails_i1_b() {
        let mut fixture = history();
        fixture.push("gamma", &["g1"], 1, 2);
        assert_only(&i1_b(&fixture.snapshot()), "I1.b");
        assert_only(&check_state(&fixture.snapshot()), "I1.b");
    }

    #[test]
    fn check_state_reports_in_the_order_of_its_functions() {
        let mut fixture = history();
        fixture.edit_wait(1, |wait| wait.state = WaitState::Open);
        fixture.remove(&Key::Event(event_id(2)));
        fixture.push("gamma", &["g1"], 1, 2);
        fixture.event(5, ("gamma", "g1"), EventStatus::Pending, None, None);
        let tally = check_state(&fixture.snapshot());
        let order = ["i1_a", "i1_b", "i1_c", "i3_a"];
        assert_eq!(functions(&tally), order, "{tally:?}");
    }

    #[test]
    fn i1_c_reports_a_second_event_of_one_delivery_whatever_it_carries() {
        let a1 = || Violation::new("i1_c", "I1.c", Concern::Delivery(delivery("alpha", "a1")));
        let statuses = [EventStatus::Pending, EventStatus::Handled];
        for (id, status, task, correlated) in [0, 9]
            .into_iter()
            .flat_map(|id| statuses.map(|status| (id, status)))
            .flat_map(|(id, status)| [None, Some(1), Some(2)].map(|task| (id, status, task)))
            .flat_map(|(id, status, task)| {
                [None, Some(1)].map(|correlated| (id, status, task, correlated))
            })
        {
            let case = format!("event {id}, {status:?}, task {task:?}, correlation {correlated:?}");
            let mut fixture = history();
            fixture.event(id, ("alpha", "a1"), status, task, correlated);
            let tally = i1_c(&fixture.snapshot());
            assert_eq!(tally.violations, [a1()], "{case}");
            assert_eq!(tally.premise_count("i1_c"), 4, "{case}");
            assert!(i1_a(&fixture.snapshot()).is_clean(), "{case}");
            fixture.event(id + 10, ("alpha", "a1"), status, task, correlated);
            let tally = i1_c(&fixture.snapshot());
            assert_eq!(tally.violations, [a1()], "{case}, a third");
            assert_eq!(tally.premise_count("i1_c"), 4, "{case}, a third");
        }
        let mut fixture = history();
        fixture.event(5, ("alpha", "a1"), EventStatus::Pending, None, None);
        fixture.event(6, ("gamma", "g1"), EventStatus::Pending, None, None);
        let g1 = Violation::new("i1_c", "I1.c", Concern::Delivery(delivery("gamma", "g1")));
        assert_eq!(
            i1_c(&fixture.snapshot()).violations,
            [a1(), g1],
            "two deliveries"
        );
        let mut fixture = history();
        fixture.event(5, ("alpha", "a1"), EventStatus::Pending, None, None);
        fixture.event(6, ("alpha", "a2"), EventStatus::Pending, None, None);
        let a2 = Violation::new("i1_c", "I1.c", Concern::Delivery(delivery("alpha", "a2")));
        let snapshot = fixture.snapshot();
        assert_eq!(snapshot.events().count(), 6, "two more events");
        let tally = i1_c(&snapshot);
        assert_eq!(tally.violations, [a1(), a2], "two deliveries of one source");
        assert_eq!(
            tally.premise_count("i1_c"),
            4,
            "a1, a2, b1 and g1, each once over six events"
        );
        let mut fixture = history();
        fixture.event(5, ("beta", "a1"), EventStatus::Pending, None, None);
        let tally = i1_c(&fixture.snapshot());
        assert!(tally.is_clean(), "{tally:?}");
        assert_eq!(
            tally.premise_count("i1_c"),
            5,
            "a1 of beta is a delivery of its own"
        );
    }

    #[test]
    fn a_second_event_of_one_delivery_fails_i1_c_alone() {
        for (id, task) in [0, 9]
            .into_iter()
            .flat_map(|id| [None, Some(1)].map(|task| (id, task)))
        {
            let case = format!("event {id}, task {task:?}");
            let mut fixture = history();
            fixture.event(id, ("gamma", "g1"), EventStatus::Pending, task, None);
            let g1 = Concern::Delivery(delivery("gamma", "g1"));
            let g1 = Violation::new("i1_c", "I1.c", g1);
            assert_eq!(
                i1_c(&fixture.snapshot()).violations,
                std::slice::from_ref(&g1),
                "{case}"
            );
            assert_eq!(check_state(&fixture.snapshot()).violations, [g1], "{case}");
        }
    }

    #[test]
    fn i1_c_reads_the_stored_events_alone_whatever_their_payload_and_place() {
        for ((from, key), id) in [("alpha", "a1"), ("beta", "b1")]
            .into_iter()
            .flat_map(|delivered| [0, 9].map(|id| (delivered, id)))
        {
            let case = format!("{from}/{key}, event {id}");
            let mut fixture = history();
            fixture.event(id, (from, key), EventStatus::Pending, None, None);
            fixture.redeliver(id);
            let snapshot = fixture.snapshot();
            let carried = snapshot
                .events()
                .filter(|event| event.delivery_id == delivery(from, key));
            let carried: Vec<_> = carried.collect();
            let [one, other] = carried[..] else {
                panic!("{case}: two events of the delivery")
            };
            assert!(one.payload_hash != other.payload_hash, "{case}");
            assert!(
                one.kind != other.kind && one.subjects != other.subjects,
                "{case}"
            );
            assert!(
                one.scope != other.scope && one.compartment != other.compartment,
                "{case}"
            );
            assert!(one.created_at != other.created_at, "{case}");
            assert!(one.delivered_by != other.delivered_by, "{case}");
            let twice = Concern::Delivery(delivery(from, key));
            let twice = Violation::new("i1_c", "I1.c", twice);
            assert_eq!(
                check_state(&snapshot).violations,
                std::slice::from_ref(&twice),
                "{case}"
            );
            fixture.pushed.remove(&source(from));
            let tally = i1_c(&fixture.snapshot());
            assert_eq!(
                tally.violations,
                std::slice::from_ref(&twice),
                "{case}, no log of {from}"
            );
            fixture.pushed.clear();
            fixture
                .records
                .retain(|key, _| matches!(key, Key::Event(_)));
            let tally = i1_c(&fixture.snapshot());
            assert_eq!(tally.violations, [twice], "{case}, the events alone");
            assert_eq!(tally.premise_count("i1_c"), 4, "{case}, the events alone");
        }
    }

    #[test]
    fn a_handled_completion_beside_a_timed_out_or_cancelled_wait_passes_i3_a() {
        for state in [WaitState::TimedOut, WaitState::Cancelled] {
            let mut fixture = history();
            fixture.at = 5_000;
            fixture.edit_wait(1, |wait| wait.state = state);
            let tally = i3_a(&fixture.snapshot());
            assert!(tally.is_clean(), "{state:?}: {tally:?}");
            assert_eq!(tally.premise_count("i3_a"), 1);
        }
    }

    #[test]
    fn a_handled_completion_beside_an_open_wait_or_no_wait_fails_i3_a() {
        for now in [NOW, 6_000] {
            let mut open = history();
            open.at = now;
            open.edit_wait(1, |wait| wait.state = WaitState::Open);
            assert_only(&i3_a(&open.snapshot()), "I3.a");
            assert_only(&check_state(&open.snapshot()), "I3.a");
        }
        let mut absent = history();
        absent.remove(&Key::Wait(correlation(1)));
        let event = Concern::Key(Key::Event(event_id(1)));
        assert_violation(&i3_a(&absent.snapshot()), "i3_a", "I3.a", &event);
        assert_only(&check_state(&absent.snapshot()), "I3.a");
    }

    #[test]
    fn an_unbound_or_foreign_handled_completion_beside_an_open_wait_fails_i3_a() {
        for bound in [None, Some(task_id(2))] {
            let mut fixture = history();
            fixture.edit_wait(1, |wait| wait.state = WaitState::Open);
            fixture.edit_event(1, |event| event.task = bound);
            let event = Concern::Key(Key::Event(event_id(1)));
            assert_violation(&i3_a(&fixture.snapshot()), "i3_a", "I3.a", &event);
        }
    }

    #[test]
    fn an_answer_the_snapshot_forbids_fails_i5_e_or_i5_f() {
        for (name, millis, state, clause) in [
            ("alpha", BOUND + 1, HealthState::Quiet, "I5.e"),
            ("alpha", BOUND + 1, HealthState::Busy, "I5.e"),
            ("alpha", BOUND + 1, HealthState::Unreadable, "I5.e"),
            ("alpha", BOUND, HealthState::Stale, "I5.e"),
            ("alpha", BOUND, HealthState::Busy, "I5.e"),
            ("alpha", BOUND, HealthState::Unreadable, "I5.e"),
            ("beta", BOUND, HealthState::Quiet, "I5.f"),
            ("beta", BOUND, HealthState::Busy, "I5.f"),
            ("beta", BOUND, HealthState::Stale, "I5.f"),
            ("beta", BOUND + 1, HealthState::Quiet, "I5.e"),
            ("beta", BOUND + 1, HealthState::Busy, "I5.e"),
            ("gamma", BOUND, HealthState::Quiet, "I5.e"),
            ("gamma", BOUND, HealthState::Unreadable, "I5.e"),
            ("gamma", BOUND, HealthState::Stale, "I5.e"),
            ("gamma", BOUND + 1, HealthState::Busy, "I5.e"),
            ("gamma", BOUND + 1, HealthState::Unreadable, "I5.e"),
            ("delta", NOW + 50, HealthState::Stale, "I5.f"),
            ("epsilon", BOUND, HealthState::Stale, "I5.e"),
            ("epsilon", BOUND + 1, HealthState::Quiet, "I5.e"),
            ("zeta", BOUND, HealthState::Quiet, "I5.f"),
        ] {
            let tally = probe(&history(), name, millis, state);
            let concern = Concern::Source(source(name));
            assert_violation(&tally, "i5_e", clause, &concern);
            assert_eq!(tally.premise_count("i5_e"), 1);
        }
    }

    #[test]
    fn a_pending_event_bound_to_a_task_makes_its_source_busy() {
        let mut fixture = history();
        fixture.edit_event(3, |event| event.task = Some(task_id(1)));
        let tally = probe(&fixture, "gamma", BOUND, HealthState::Busy);
        assert!(tally.is_clean(), "{tally:?}");
        let tally = probe(&fixture, "gamma", BOUND, HealthState::Quiet);
        let gamma = Concern::Source(source("gamma"));
        assert_violation(&tally, "i5_e", "I5.e", &gamma);
    }

    #[test]
    fn a_probe_of_a_source_without_a_cursor_fails_i5_e() {
        let omega = Concern::Source(source("omega"));
        for state in [
            HealthState::Quiet,
            HealthState::Busy,
            HealthState::Stale,
            HealthState::Unreadable,
        ] {
            let tally = probe(&history(), "omega", NOW, state);
            assert_violation(&tally, "i5_e", "I5.e", &omega);
        }
    }

    #[test]
    fn unreadable_past_the_bound_with_a_failure_stored_is_accepted() {
        let tally = probe(&history(), "beta", BOUND + 1, HealthState::Unreadable);
        assert!(tally.is_clean(), "{tally:?}");
    }

    #[test]
    fn stale_with_a_failure_and_no_good_check_is_accepted() {
        let tally = probe(&history(), "delta", BOUND + 1, HealthState::Stale);
        assert!(tally.is_clean(), "{tally:?}");
    }
}
