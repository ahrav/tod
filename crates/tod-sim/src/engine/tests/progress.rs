use super::*;
use crate::engine::STORE_START;
use tod_core::ports::record_store::{Expect, Transaction};
use tod_core::records::Key;

fn wait_at(deadline: u64) -> Scenario {
    scenario(
        vec![vec![pump(), keeper(deadline - STORE_START.as_millis())]],
        one_arrival(),
    )
}

#[test]
fn aligned_liveness_clock_reaches_the_last_mintable_millisecond() {
    let deadline = (1 << 48) - 2;
    let report = run(wait_at(deadline), CASE, 0, Oracle::Off);
    passed(&report);
    assert_eq!(clock_moves(&report).last(), Some(&(deadline + 1)));
}

#[test]
fn unreachable_open_wait_fails_with_its_deadline() {
    for oracle in [Oracle::On, Oracle::Off] {
        let report = run(wait_at(u64::MAX), CASE, 0, oracle);
        let failure = report
            .failure
            .expect("an unreachable open wait held work back");
        assert_eq!(failure.id, FailureId::NotLive);
        assert!(failure.detail.contains(&format!("{} ms", u64::MAX)));
        assert_eq!(failure.detail.contains("end_waits"), oracle == Oracle::On);
    }
}

fn guard_only_rounds(did: Did) -> Report {
    let (hooks, cell) = run_handle();
    let role = script(move |ctx| {
        if ctx.phase() == Phase::Fault {
            return Ok(Did::Idle);
        }
        let key = Key::SourceCursor(source(0));
        let row = ctx
            .world()
            .host()
            .record_store()
            .get(&key)
            .unwrap()
            .unwrap();
        let txn = Transaction::new().check(key, Expect::Version(row.version()));
        let ports = wrappers(&cell, ctx, SlotId(0));
        ports.record_store.commit(txn).unwrap();
        Ok(did)
    });
    execute(
        scenario(vec![vec![role]], vec![]),
        CASE,
        0,
        Oracle::Off,
        hooks,
    )
    .0
}

#[test]
fn successful_guard_only_commit_does_not_start_another_round() {
    let report = guard_only_rounds(Did::Idle);
    passed(&report);
    assert_eq!(report.liveness_calls, 1);
}

#[test]
fn successful_guard_only_commits_do_not_report_version_progress_at_bound() {
    let report = guard_only_rounds(Did::Acted);
    let failure = report.failure.expect("the role never idles");
    assert_eq!(failure.id, FailureId::LivenessBound);
    assert!(
        failure
            .detail
            .contains("round in progress changed a record version: no"),
        "{}",
        failure.detail
    );
}
