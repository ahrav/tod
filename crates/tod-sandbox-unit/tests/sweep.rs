#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod support;

use std::fs;
use std::sync::Arc;

use tod_core::port_error::PortErrorKind;
use tod_core::ports::compute::{Compute, InMemoryCompute, Instance, LiveInstance};
use tod_core::ports::intake::Arrival;
use tod_core::ports::sandbox::{
    InMemorySandbox, JobLog, Presence, ResourceHandle, Sandbox, Submitted, conformance_recovery,
};
use tod_core::records::{CorrelationId, Timestamp};

use support::{EARLY, UNTIL, V1, job, kind_of, provisioned, task};

const CLOSED: &[u8] = b"not started: no command";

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
    let (case, unit, instance) = provisioned("life");
    let bodies = [&b"build 7"[..], b"", b"abc  7", b"\0\xff\n"];
    let jobs: Vec<_> = (1..).map(job).zip(bodies).collect();
    for &(id, body) in &jobs {
        let command = [b"\x01", body].concat();
        assert_eq!(unit.submit(instance, id, &command), Ok(Submitted::New));
        assert_eq!(unit.submit(instance, id, V1), Ok(Submitted::Duplicate));
        let recorded = fs::read(case.job_file(id, "job")).expect("read the job");
        assert_eq!(recorded, [&1_u64.to_be_bytes()[..], &command].concat());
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

    let expected = jobs.iter().map(|&(id, _)| in_memory_arrival(id, CLOSED));
    assert_eq!(unit.sweep(EARLY), Ok(expected.collect()));
    assert_eq!(case.left_in_scratch(), 0, "a winner removes its name");
    let restarted = case.open();
    let empty = JobLog {
        bytes: Vec::new(),
        next: 0,
    };
    for &(id, _) in &jobs {
        assert_eq!(unit.probe(ResourceHandle::Job(id)), Presence::Live);
        assert_eq!(unit.log(id, 0, 1), Ok(empty.clone()), "a closed job reads");
        assert_eq!(unit.sent(id), Ok(()));
        assert!(case.job_file(id, "sent").is_file(), "sent leaves its mark");
    }
    assert_eq!(restarted.sweep(EARLY), Ok(vec![]));
    for &(id, _) in &jobs {
        let repeat = restarted.submit(instance, id, V1);
        assert_eq!(repeat, Ok(Submitted::Duplicate), "a sent job stands");
        assert_eq!(unit.probe(ResourceHandle::Job(id)), Presence::Live);
        assert_eq!(unit.log(id, 0, 1), Ok(empty.clone()), "a sent job reads");
    }
    case.finish();
}

#[test]
fn the_source_names_no_type_that_starts_a_program() {
    let sources = fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).expect("list src");
    for source in sources {
        let path = source.expect("read an entry").path();
        let text = fs::read_to_string(&path).expect("read a source file");
        assert!(!text.contains("Command"), "{path:?} names a program's type");
    }
}

#[cfg(target_os = "linux")]
fn children_of_this_process() -> (Vec<String>, Vec<String>) {
    const PARENT: usize = 1;
    const CMINFLT_AND_CMAJFLT: [usize; 2] = [8, 10];
    let fields_behind_the_name = |process: &str| {
        let stat = fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
        let (_, behind) = stat.rsplit_once(')')?;
        let fields = behind.split_whitespace().map(str::to_owned);
        Some(fields.collect::<Vec<_>>())
    };
    let own = fields_behind_the_name("self").expect("read this process's line");
    let waited_for = CMINFLT_AND_CMAJFLT.map(|place| own[place].clone());
    let this = std::process::id().to_string();
    let listed = fs::read_dir("/proc").expect("list the processes");
    let standing = listed
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.bytes().all(|byte| byte.is_ascii_digit()))
        .filter(|process| {
            fields_behind_the_name(process).is_some_and(|fields| fields[PARENT] == this)
        });
    (standing.collect(), waited_for.to_vec())
}

#[cfg(target_os = "linux")]
#[test]
fn each_call_of_a_job_s_life_leaves_this_process_with_no_child() {
    let before = children_of_this_process();
    let (case, unit, instance) = provisioned("child");
    assert_eq!(unit.submit(instance, job(1), V1), Ok(Submitted::New));
    assert_eq!(unit.submit(instance, job(1), V1), Ok(Submitted::Duplicate));
    let other_version = kind_of(unit.submit(instance, job(2), b""));
    assert_eq!(other_version, Err(PortErrorKind::Refused));
    assert_eq!(unit.log(job(1), 0, 1).map(|log| log.next), Ok(0));
    for handle in [
        ResourceHandle::Job(job(1)),
        ResourceHandle::Workspace(instance),
    ] {
        assert_eq!(unit.probe(handle), Presence::Live);
    }
    assert_eq!(unit.provision(task(2), UNTIL), Ok(Instance::new(2)));
    assert_eq!(unit.held(task(1)).map(|held| held.len()), Ok(1));
    assert_eq!(unit.sweep(EARLY).map(|arrivals| arrivals.len()), Ok(1));
    assert_eq!(unit.sent(job(1)), Ok(()));
    assert_eq!(unit.release(instance), Ok(()));
    assert_eq!(case.open().sweep(UNTIL), Ok(vec![]));
    assert_eq!(unit.held(task(2)), Ok(vec![]));
    let after = children_of_this_process();
    assert_eq!(
        after, before,
        "a call started a process: the children that stand, then the faults of those waited for"
    );
    case.finish();
}

#[test]
fn the_crate_s_root_forbids_unsafe_code_so_that_no_raw_call_builds() {
    let root = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/lib.rs"));
    let root = root.expect("read the crate's root");
    let forbids = root.lines().any(|line| line == "#![forbid(unsafe_code)]");
    assert!(forbids, "the crate's root forbids no unsafe code");
}

#[test]
fn a_standing_result_keeps_its_line_through_a_later_pass() {
    let (case, unit, instance) = provisioned("standing");
    assert_eq!(unit.submit(instance, job(1), V1), Ok(Submitted::New));
    fs::write(case.job_file(job(1), "result"), b"another line").expect("write a result");
    let arrivals = Ok(vec![in_memory_arrival(job(1), b"another line")]);
    assert_eq!(
        [unit.sweep(EARLY), case.open().sweep(EARLY)],
        [arrivals.clone(), arrivals]
    );
    assert_eq!(case.left_in_scratch(), 0, "a loser removes its name");
    case.finish();
}

#[test]
fn a_standing_result_past_its_bound_fails_the_pass_and_names_its_job() {
    let (case, unit, instance) = provisioned("bound");
    assert_eq!(unit.submit(instance, job(1), V1), Ok(Submitted::New));
    let result = case.job_file(job(1), "result");
    for standing in [&b""[..], b"exited 3\n", b"\xff"] {
        fs::write(&result, standing).expect("write a result");
        let whole = in_memory_arrival(job(1), standing);
        assert_eq!(unit.sweep(EARLY), Ok(vec![whole]), "{standing:?}");
    }
    fs::write(&result, [b'a'; 64]).expect("write a result");
    let whole = in_memory_arrival(job(1), &[b'a'; 64]);
    assert_eq!(unit.sweep(EARLY), Ok(vec![whole]));
    fs::write(&result, [b'a'; 65]).expect("write a longer result");
    let error = unit.sweep(EARLY).expect_err("a longer result fails");
    assert_eq!(error.kind(), PortErrorKind::Unavailable);
    assert!(error.detail().contains(&job(1).to_string()), "{error:?}");
    case.finish();
}

#[test]
fn a_result_or_a_job_that_does_not_read_fails_the_pass() {
    let (case, unit, instance) = provisioned("unread");
    for draw in [1, 2] {
        assert_eq!(unit.submit(instance, job(draw), V1), Ok(Submitted::New));
    }
    let fails = |rule: &str| {
        let swept = kind_of(unit.sweep(EARLY)).map(drop);
        assert_eq!(swept, Err(PortErrorKind::Unavailable), "{rule}");
    };
    let result = case.job_file(job(1), "result");
    fs::create_dir(&result).expect("put a directory in the place of a result");
    fails("a result that is a directory");
    fs::remove_dir(&result).expect("remove the directory");
    let named = case.root().join("jobs").join(job(3).to_string());
    fs::write(&named, b"").expect("put a file in the place of a job");
    fails("a job that is a file");
    fs::remove_file(&named).expect("remove the file");
    let closed = [1, 2].map(|draw| in_memory_arrival(job(draw), CLOSED));
    assert_eq!(unit.sweep(EARLY), Ok(closed.to_vec()));
    case.finish();
}

#[test]
fn a_stop_ahead_of_sent_repeats_the_arrival_and_one_behind_it_repeats_none() {
    let (case, unit, instance) = provisioned("stops");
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
fn a_pass_closes_a_job_whose_instance_was_released_ahead_of_it() {
    let (case, unit, instance) = provisioned("ended");
    assert_eq!(unit.submit(instance, job(1), V1), Ok(Submitted::New));
    assert_eq!(unit.release(instance), Ok(()));
    assert!(!case.job_file(job(1), "result").exists());
    let closed = Ok(vec![in_memory_arrival(job(1), CLOSED)]);
    assert_eq!(
        [unit.sweep(EARLY), case.open().sweep(EARLY)],
        [closed.clone(), closed]
    );
    assert_eq!(unit.sent(job(1)), Ok(()));
    assert_eq!(case.open().sweep(EARLY), Ok(vec![]));
    case.finish();
}

#[test]
fn a_pass_ends_an_instance_when_the_handed_time_reaches_its_limit() {
    let (case, unit, first) = provisioned("limit");
    let last = Timestamp::from_millis(u64::MAX);
    let mut held = vec![LiveInstance {
        instance: first,
        until: UNTIL,
    }];
    for until in [Timestamp::from_millis(u64::MAX - 1), UNTIL] {
        let instance = unit.provision(task(1), until).expect("provision answers");
        held.push(LiveInstance { instance, until });
    }
    assert_eq!(unit.submit(first, job(1), V1), Ok(Submitted::New));
    unit.sweep(Timestamp::from_millis(59_999)).expect("a pass");
    assert_eq!(unit.held(task(1)), Ok(held.clone()), "1 ms ahead");

    assert_eq!(unit.submit(first, job(2), V1), Ok(Submitted::New));
    let closed = [1, 2].map(|draw| in_memory_arrival(job(draw), CLOSED));
    assert_eq!(unit.sweep(UNTIL), Ok(closed.to_vec()), "at the limit");
    assert_eq!(unit.held(task(1)), Ok(vec![held[1]]));
    assert_eq!(unit.sent(job(1)), Ok(()), "a job of an ended instance");
    let second = Ok(vec![closed[1].clone()]);
    assert_eq!(unit.sweep(last), second, "1 ms behind the limit");
    assert_eq!(unit.held(task(1)), Ok(vec![]), "ahead of the host's clock");
    let next = unit.provision(task(1), UNTIL);
    assert_eq!(next, Ok(Instance::new(4)), "an ended number stands");
    case.finish();
}

#[test]
fn the_recovery_suite_passes_with_a_pass_at_the_limit_as_its_end() {
    let (case, unit, instance) = provisioned("recovery");
    let end = |_| drop(unit.sweep(UNTIL).expect("a pass"));
    conformance_recovery(&unit, instance, &end, &|reached| case.reach(reached), 1);
    case.finish();
}
