#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod support;

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use tod_core::port_error::PortErrorKind;
use tod_core::ports::compute::{Compute, InMemoryCompute, LiveInstance};
use tod_core::ports::intake::Arrival;
use tod_core::ports::sandbox::{
    InMemorySandbox, Presence, ResourceHandle, Sandbox, Submitted, conformance_recovery,
};
use tod_core::records::{CorrelationId, Timestamp};

use support::{Case, UNTIL, job, kind_of, task};

const V1: &[u8] = b"\x01build 7";
const CLOSED: &[u8] = b"not started: no command";
const EARLY: Timestamp = Timestamp::from_millis(0);

fn in_memory_arrival(id: CorrelationId, line: &[u8]) -> Arrival {
    let compute = Arc::new(InMemoryCompute::default());
    let instance = compute
        .provision(task(1), UNTIL)
        .expect("provision answers");
    let sandbox = InMemorySandbox::new(compute);
    assert_eq!(sandbox.submit(instance, id, V1), Ok(Submitted::New));
    sandbox.finish(id, line)
}

#[test]
fn a_pass_closes_each_job_with_one_result_and_hands_it_over_until_sent() {
    let case = Case::new("life");
    let unit = case.open();
    let instance = unit.provision(task(1), UNTIL).expect("provision answers");
    let marker = case.root().join("started");
    let program = case.root().join("program");
    fs::write(&program, format!("#!/bin/sh\n: > '{}'\n", marker.display()))
        .expect("write a program");
    fs::set_permissions(&program, Permissions::from_mode(0o755)).expect("make it executable");
    let path = program.to_str().expect("a path in UTF-8");
    let bodies = ["build 7", "", "abc  7", "\0\n", path];
    let jobs: Vec<_> = (1..).map(job).zip(bodies).collect();
    for &(id, body) in &jobs {
        let command = [b"\x01", body.as_bytes()].concat();
        assert_eq!(unit.submit(instance, id, &command), Ok(Submitted::New));
        assert!(
            !case.job_file(id, "result").exists(),
            "submit writes no result"
        );
        assert_eq!(kind_of(unit.sent(id)), Err(PortErrorKind::Refused));
        assert!(
            !case.job_file(id, "sent").exists(),
            "a refused sent writes no mark"
        );
    }
    assert_eq!(kind_of(unit.sent(job(99))), Err(PortErrorKind::Refused));

    let expected: Vec<_> = jobs
        .iter()
        .map(|&(id, _)| in_memory_arrival(id, CLOSED))
        .collect();
    assert_eq!(unit.sweep(EARLY).as_ref(), Ok(&expected));
    for &(id, body) in &jobs {
        let line = fs::read(case.job_file(id, "result")).expect("read the result");
        assert_eq!(line, CLOSED, "{body:?}");
        assert_eq!(unit.sent(id), Ok(()));
    }
    assert!(!marker.exists(), "a pass starts no program");
    assert_eq!(case.left_in_scratch(), 0, "a winner removes what it made");
    assert_eq!(unit.sweep(EARLY), Ok(vec![]));
    case.finish();
}

#[test]
fn a_standing_result_keeps_its_line_through_a_later_pass() {
    let case = Case::new("standing");
    let unit = case.open();
    let instance = unit.provision(task(1), UNTIL).expect("provision answers");
    assert_eq!(unit.submit(instance, job(1), V1), Ok(Submitted::New));
    fs::write(case.job_file(job(1), "result"), b"another line").expect("write a result");
    let arrivals = Ok(vec![in_memory_arrival(job(1), b"another line")]);
    assert_eq!(
        [unit.sweep(EARLY), case.open().sweep(EARLY)],
        [arrivals.clone(), arrivals]
    );
    assert_eq!(
        fs::read(case.job_file(job(1), "result")).expect("read the result"),
        b"another line"
    );
    assert_eq!(case.left_in_scratch(), 0, "a loser removes what it made");
    case.finish();
}

#[test]
fn a_stop_ahead_of_sent_repeats_the_arrival_and_one_behind_it_repeats_none() {
    let case = Case::new("stops");
    let unit = case.open();
    let instance = unit.provision(task(1), UNTIL).expect("provision answers");
    for draw in [1, 2] {
        assert_eq!(unit.submit(instance, job(draw), V1), Ok(Submitted::New));
    }
    let [first, second] = [1, 2].map(|draw| in_memory_arrival(job(draw), CLOSED));
    assert_eq!(unit.sweep(EARLY), Ok(vec![first.clone(), second.clone()]));
    drop(unit);

    let unit = case.open();
    assert_eq!(unit.sweep(EARLY), Ok(vec![first, second.clone()]));
    assert_eq!(unit.sent(job(1)), Ok(()));
    drop(unit);

    let unit = case.open();
    assert_eq!(unit.sweep(EARLY), Ok(vec![second]));
    assert_eq!(unit.sent(job(2)), Ok(()));
    drop(unit);
    assert_eq!(case.open().sweep(EARLY), Ok(vec![]));
    case.finish();
}

#[test]
fn a_pass_ends_an_instance_when_the_handed_time_reaches_its_limit() {
    let case = Case::new("limit");
    let unit = case.open();
    let last = Timestamp::from_millis(u64::MAX);
    let [past, far] = [UNTIL, last].map(|until| {
        let instance = unit.provision(task(1), until).expect("provision answers");
        LiveInstance { instance, until }
    });
    assert_eq!(unit.submit(past.instance, job(1), V1), Ok(Submitted::New));
    unit.sweep(Timestamp::from_millis(59_999)).expect("a pass");
    assert_eq!(
        unit.held(task(1)),
        Ok(vec![past, far]),
        "1 ms ahead of the limit"
    );
    assert_eq!(unit.submit(past.instance, job(2), V1), Ok(Submitted::New));
    for id in [1, 2] {
        assert_eq!(unit.probe(ResourceHandle::Job(job(id))), Presence::Live);
    }

    let closed = [1, 2].map(|draw| in_memory_arrival(job(draw), CLOSED));
    assert_eq!(unit.sweep(UNTIL), Ok(closed.to_vec()), "at the limit");
    assert_eq!(unit.held(task(1)), Ok(vec![far]));
    assert_eq!(unit.probe(ResourceHandle::Job(job(1))), Presence::Gone);
    unit.sweep(last).expect("a pass");
    assert_eq!(
        unit.held(task(1)),
        Ok(vec![]),
        "a handed time ahead of the host's clock"
    );
    case.finish();
}

#[test]
fn the_recovery_suite_passes_with_a_pass_at_the_limit_as_its_end() {
    let case = Case::new("recovery");
    let unit = case.open();
    let instance = unit.provision(task(1), UNTIL).expect("provision answers");
    let end = |_| drop(unit.sweep(UNTIL).expect("a pass"));
    conformance_recovery(&unit, instance, &end, &|reached| case.reach(reached), 1);
    case.finish();
}

#[test]
fn a_pass_over_a_directory_out_of_reach_is_unavailable() {
    let case = Case::new("reach");
    let unit = case.open();
    let instance = unit.provision(task(1), UNTIL).expect("provision answers");
    assert_eq!(unit.submit(instance, job(1), V1), Ok(Submitted::New));
    case.reach(false);
    assert_eq!(kind_of(unit.sweep(UNTIL)), Err(PortErrorKind::Unavailable));
    assert_eq!(kind_of(unit.sent(job(1))), Err(PortErrorKind::Unavailable));
    case.reach(true);
    assert_eq!(
        unit.sweep(EARLY),
        Ok(vec![in_memory_arrival(job(1), CLOSED)])
    );
    case.finish();
}
