#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod support;

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::sync::Barrier;
use std::thread;

use tod_core::port_error::PortErrorKind;
use tod_core::ports::compute::{Compute, Instance, LiveInstance};
use tod_core::ports::sandbox::{Presence, ResourceHandle, Sandbox, Submitted};
use tod_core::records::Timestamp;

use support::{Case, UNTIL, job, kind_of, task};

const V1: &[u8] = b"\x01build 7";
const THREADS: usize = 8;

fn live(number: u64, until: Timestamp) -> LiveInstance {
    LiveInstance {
        instance: Instance::new(number),
        until,
    }
}

#[test]
fn a_second_value_and_a_restart_read_every_accepted_id_and_live_instance() {
    let case = Case::new("values");
    let [first, second] = [case.open(), case.open()];
    let later = Timestamp::from_millis(u64::MAX);
    let instance = first.provision(task(1), UNTIL).expect("provision answers");
    assert_eq!(second.provision(task(1), later), Ok(Instance::new(2)));
    assert_eq!(second.provision(task(2), UNTIL), Ok(Instance::new(3)));
    assert_eq!(first.submit(instance, job(1), V1), Ok(Submitted::New));
    assert_eq!(
        second.submit(instance, job(1), V1),
        Ok(Submitted::Duplicate)
    );
    let held = Ok(vec![live(1, UNTIL), live(2, later)]);
    assert_eq!(
        [first.held(task(1)), second.held(task(1))],
        [held.clone(), held.clone()]
    );
    drop((first, second));

    let restarted = case.open();
    assert_eq!(
        restarted.submit(instance, job(1), V1),
        Ok(Submitted::Duplicate)
    );
    assert_eq!(restarted.held(task(1)), held);
    assert_eq!(restarted.held(task(2)), Ok(vec![live(3, UNTIL)]));
    case.finish();
}

#[test]
fn overlapping_calls_over_two_values_accept_one_job_and_issue_distinct_handles() {
    let case = Case::new("overlap");
    let values = [case.open(), case.open()];
    let instance = values[0]
        .provision(task(1), UNTIL)
        .expect("provision answers");
    for round in 0..32 {
        let start = Barrier::new(THREADS);
        let answers: Vec<_> = thread::scope(|scope| {
            let threads: Vec<_> = (0..THREADS)
                .map(|place| {
                    let (value, start) = (&values[place % 2], &start);
                    scope.spawn(move || {
                        start.wait();
                        let submitted = value.submit(instance, job(round), V1);
                        start.wait();
                        (submitted, value.provision(task(2), UNTIL))
                    })
                })
                .collect();
            let join = |thread: thread::ScopedJoinHandle<'_, _>| thread.join().expect("no panic");
            threads.into_iter().map(join).collect()
        });
        let (submitted, provisioned): (Vec<_>, Vec<_>) = answers.into_iter().unzip();
        let count = |answer| {
            submitted
                .iter()
                .filter(|&given| *given == Ok(answer))
                .count()
        };
        assert_eq!(
            [count(Submitted::New), count(Submitted::Duplicate)],
            [1, THREADS - 1],
            "{submitted:?}"
        );
        let handles: BTreeSet<_> = provisioned
            .into_iter()
            .map(|answer| answer.expect("a lost race takes the next number"))
            .collect();
        assert_eq!(handles.len(), THREADS, "{handles:?}");
        for handle in handles {
            assert_eq!(values[0].release(handle), Ok(()));
        }
    }
    case.finish();
}

#[test]
fn a_released_number_is_issued_to_no_later_instance() {
    let case = Case::new("released");
    let unit = case.open();
    let provision = || unit.provision(task(1), UNTIL);
    assert_eq!(provision(), Ok(Instance::new(1)));
    assert_eq!(unit.release(Instance::new(1)), Ok(()));
    assert_eq!(provision(), Ok(Instance::new(2)));
    assert_eq!(unit.release(Instance::new(2)), Ok(()));
    let restarted = case.open();
    assert_eq!(restarted.provision(task(1), UNTIL), Ok(Instance::new(3)));
    assert_eq!(restarted.release(Instance::new(1)), Ok(()));
    assert_eq!(restarted.held(task(1)), Ok(vec![live(3, UNTIL)]));
    case.finish();
}

#[test]
fn a_directory_or_a_record_that_does_not_read_fails_held() {
    let case = Case::new("unreadable");
    let unit = case.open();
    for number in [1, 2] {
        let provisioned = unit.provision(task(number.into()), UNTIL);
        assert_eq!(provisioned, Ok(Instance::new(number)));
    }
    let unavailable = Err(PortErrorKind::Unavailable);
    case.reach(false);
    assert_eq!(kind_of(unit.held(task(1))), unavailable);
    assert_eq!(
        kind_of(unit.release(Instance::new(1))),
        Err(PortErrorKind::Unavailable)
    );
    case.reach(true);

    let record = case.instance_file(2, "record");
    let whole = fs::read_to_string(&record).expect("read the record");
    assert_eq!(whole, format!("{} 60000\n", task(2)));
    for torn in [
        String::new(),
        whole.trim_end().to_owned(),
        whole.replace("60000", "+60000"),
        whole.replace(' ', ""),
        whole.to_uppercase().replace("60000", "6000O"),
    ] {
        fs::write(&record, &torn).expect("write the record");
        assert_eq!(kind_of(unit.held(task(1))), unavailable, "{torn:?}");
    }
    fs::write(&record, whole).expect("write the record");
    assert_eq!(unit.held(task(1)), Ok(vec![live(1, UNTIL)]));
    for name in ["02", "x"] {
        let stray = case.root().join("instances").join(name);
        fs::create_dir(&stray).expect("make a stray name");
        assert_eq!(kind_of(unit.held(task(1))), unavailable, "{name}");
        fs::remove_dir(stray).expect("remove the stray name");
    }
    case.finish();
}

#[test]
fn a_failed_put_answers_unavailable_and_leaves_the_name_free() {
    let case = Case::new("failed-put");
    let unit = case.open();
    let instance = unit.provision(task(1), UNTIL).expect("provision answers");
    let scratch = case.root().join("scratch");
    let other_file_system = Path::new("/dev/shm").join(format!("tod-unit-{}", std::process::id()));
    fs::create_dir(&other_file_system).expect("make a directory on another file system");
    let blocked = |draw| {
        let unavailable = Err(PortErrorKind::Unavailable);
        assert_eq!(kind_of(unit.submit(instance, job(draw), V1)), unavailable);
        assert_eq!(unit.probe(ResourceHandle::Job(job(draw))), Presence::Gone);
        let provisioned = kind_of(unit.provision(task(1), UNTIL));
        assert_eq!(provisioned, Err(PortErrorKind::Unavailable));
        assert_eq!(unit.held(task(1)), Ok(vec![live(1, UNTIL)]));
    };

    fs::remove_dir(&scratch).expect("scratch is empty behind a call");
    fs::write(&scratch, b"").expect("put a file in the place of scratch");
    blocked(1);
    fs::remove_file(&scratch).expect("remove the file");
    symlink(&other_file_system, &scratch).expect("link scratch to another file system");
    blocked(2);
    fs::remove_file(&scratch).expect("remove the link");
    fs::remove_dir(&other_file_system).expect("a failed put removes what it made");

    let fresh = case.open();
    for draw in [1, 2] {
        assert_eq!(fresh.submit(instance, job(draw), V1), Ok(Submitted::New));
    }
    assert_eq!(fresh.provision(task(1), UNTIL), Ok(Instance::new(2)));
    case.finish();
}

#[test]
fn a_name_left_in_scratch_is_no_instance_and_no_job() {
    let case = Case::new("leftover");
    case.open();
    for count in 0..THREADS {
        let left = case
            .root()
            .join("scratch")
            .join(format!("{}-{count}", std::process::id()));
        fs::create_dir(&left).expect("leave a name of this process id");
        fs::write(left.join("record"), format!("{} 60000\n", task(1))).expect("leave a record");
        fs::write(left.join("job"), [0; 8]).expect("leave a job");
    }
    let unit = case.open();
    assert_eq!(unit.held(task(1)), Ok(vec![]));
    assert_eq!(unit.probe(ResourceHandle::Job(job(1))), Presence::Gone);
    assert_eq!(unit.sweep(UNTIL), Ok(vec![]));
    let instance = unit.provision(task(1), UNTIL).expect("provision answers");
    assert_eq!(instance, Instance::new(1));
    assert_eq!(unit.submit(instance, job(1), V1), Ok(Submitted::New));
    case.finish();
}
