#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod support;

use std::ffi::OsStr;
use std::fs::{self, File};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Barrier, RwLock};
use std::thread;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::compute::{Compute, Instance, LiveInstance};
use tod_core::ports::sandbox::{Presence, ResourceHandle, Sandbox, Submitted};
use tod_core::records::Timestamp;
use tod_sandbox_unit::UnitDirectory;

use support::{Case, EARLY, UNTIL, V1, job, kind_of, provisioned, task};

const THREADS: usize = 8;
const OTHER_FILE_SYSTEM: &str = "/dev/shm";
const OTHER_VERSION: &str = "the command is not of version 1";

fn live(number: u64, until: Timestamp) -> LiveInstance {
    LiveInstance {
        instance: Instance::new(number),
        until,
    }
}

fn race<T: Send>(call: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let start = Barrier::new(THREADS);
    let all_started = RwLock::new(false);
    thread::scope(|scope| {
        let mut started = all_started.write().expect("no thread holds the flag");
        let threads: Vec<_> = (0..THREADS)
            .map(|place| {
                let (start, all_started, call) = (&start, &all_started, &call);
                scope.spawn(move || {
                    let go = all_started.read().is_ok_and(|started| *started);
                    go.then(|| {
                        start.wait();
                        call(place)
                    })
                })
            })
            .collect();
        *started = true;
        drop(started);
        let answers = threads.into_iter().map(|thread| thread.join());
        answers
            .map(|answer| answer.expect("no call panics"))
            .map(|answer| answer.expect("each thread started"))
            .collect()
    })
}

struct RaisedAtDrop<'a>(&'a AtomicBool);

impl Drop for RaisedAtDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

#[test]
fn a_second_value_and_a_restart_read_every_accepted_id_and_live_instance() {
    let (case, first, instance) = provisioned("values");
    let second = case.open();
    let later = Timestamp::from_millis(u64::MAX);
    assert_eq!(second.provision(task(1), later), Ok(Instance::new(2)));
    assert_eq!(second.provision(task(2), UNTIL), Ok(Instance::new(3)));
    assert_eq!(first.submit(instance, job(1), V1), Ok(Submitted::New));
    let check = |unit: &UnitDirectory| {
        for (on, command) in [(Instance::new(9), &b""[..]), (instance, V1)] {
            let repeat = unit.submit(on, job(1), command);
            assert_eq!(repeat, Ok(Submitted::Duplicate), "{on:?} {command:?}");
        }
        assert_eq!(unit.probe(ResourceHandle::Job(job(1))), Presence::Live);
        let held = [task(1), task(2)].map(|owner| unit.held(owner));
        let both = vec![live(1, UNTIL), live(2, later)];
        assert_eq!(held, [Ok(both), Ok(vec![live(3, UNTIL)])]);
    };
    check(&first);
    check(&second);
    drop((first, second));
    check(&case.open());
    case.finish();
}

#[test]
fn overlapping_calls_over_two_values_accept_one_job_and_issue_distinct_handles() {
    for parent in [env!("CARGO_TARGET_TMPDIR"), OTHER_FILE_SYSTEM] {
        let case = Case::new_in(Path::new(parent), "overlap");
        let values = [case.open(), case.open()];
        let instance = values[0]
            .provision(task(1), UNTIL)
            .expect("provision answers");
        for round in 0..32 {
            let submitted = race(|place| values[place % 2].submit(instance, job(round), V1));
            let count = |answer| submitted.iter().filter(|&given| *given == answer).count();
            assert_eq!(
                [Submitted::New, Submitted::Duplicate].map(|answer| count(Ok(answer))),
                [1, THREADS - 1],
                "{submitted:?}"
            );
            let mut handles: Vec<_> = race(|place| values[place % 2].provision(task(2), UNTIL))
                .into_iter()
                .map(|answer| answer.expect("a lost race takes the next number"))
                .collect();
            handles.sort();
            let held = values[1].held(task(2)).expect("held answers");
            let listed: Vec<_> = held.into_iter().map(|held| held.instance).collect();
            assert_eq!(listed, handles, "held lists each handle once, in order");
            for handle in handles {
                assert_eq!(values[0].release(handle), Ok(()));
            }
        }
        case.finish();
    }
}

#[test]
fn an_id_accepted_ahead_of_its_instance_s_end_answers_duplicate_to_an_overlapping_submit() {
    let (case, unit, _) = provisioned("order");
    let instances = case.root().join("instances");
    for number in 1_000..3_000 {
        fs::create_dir(instances.join(number.to_string())).expect("lengthen the listing");
    }
    for (number, id) in (3_000..3_004_u64).zip((1..).map(job)) {
        let instance = unit.provision(task(1), UNTIL).expect("provision answers");
        assert_eq!(instance, Instance::new(number));
        let staged_and_ended = AtomicBool::new(false);
        let answers = race(|place| {
            if place == 0 {
                let _raised = RaisedAtDrop(&staged_and_ended);
                let staged = case.root().join("scratch/staged");
                fs::create_dir(&staged).expect("stage a job");
                fs::write(staged.join("job"), number.to_be_bytes()).expect("write the job");
                let accepted = case.root().join("jobs").join(id.to_string());
                fs::rename(staged, accepted).expect("accept the id");
                let ended = instances.join(number.to_string()).join("ended");
                fs::write(ended, b"").expect("end the instance");
            }
            loop {
                let over = staged_and_ended.load(Ordering::Acquire);
                match unit.submit(instance, id, b"") {
                    Err(error) if error.detail() == OTHER_VERSION && !over => {}
                    answer => return answer,
                }
            }
        });
        for answer in answers {
            assert_eq!(answer, Ok(Submitted::Duplicate));
        }
    }
    case.finish();
}

#[test]
fn a_rename_over_a_standing_name_is_a_lost_race_on_either_file_system() {
    for parent in [env!("CARGO_TARGET_TMPDIR"), OTHER_FILE_SYSTEM] {
        let case = Case::new_in(Path::new(parent), "lost");
        let unit = case.open();
        let last = case.root().join("instances").join(u64::MAX.to_string());
        fs::create_dir(&last).expect("make the last number");
        fs::write(last.join("record"), b"stands").expect("write its record");
        let provisioned = kind_of(unit.provision(task(1), UNTIL));
        assert_eq!(provisioned, Err(PortErrorKind::Refused), "{parent}");
        let stands = fs::read(last.join("record")).expect("read its record");
        assert_eq!(stands, b"stands");
        assert_eq!(case.left_in_scratch(), 0, "a loser removes its name");
        case.finish();
    }
}

#[test]
fn overlapping_submits_of_one_id_record_the_command_of_the_one_that_reads_new() {
    let (case, first, instance) = provisioned("winner");
    let values = [first, case.open()];
    let commands: Vec<_> = (0..THREADS)
        .map(|place| [1, u8::try_from(place).expect("a count below 256")])
        .collect();
    for round in 0..32 {
        let submitted =
            race(|place| values[place % 2].submit(instance, job(round), &commands[place]));
        let new = |place: &usize| submitted[*place] == Ok(Submitted::New);
        let winners: Vec<_> = (0..THREADS).filter(new).collect();
        assert_eq!(winners.len(), 1, "{submitted:?}");
        let recorded = fs::read(case.job_file(job(round), "job")).expect("read the job");
        let accepted = [&1_u64.to_be_bytes()[..], &commands[winners[0]]].concat();
        assert_eq!(recorded, accepted, "round {round}: {submitted:?}");
    }
    case.finish();
}

#[test]
fn a_released_number_is_issued_to_no_later_instance() {
    let (case, unit, first) = provisioned("released");
    assert_eq!(first, Instance::new(1));
    assert_eq!(unit.release(first), Ok(()));
    assert_eq!(unit.provision(task(1), UNTIL), Ok(Instance::new(2)));
    assert_eq!(unit.release(Instance::new(2)), Ok(()));
    let restarted = case.open();
    assert_eq!(restarted.provision(task(1), UNTIL), Ok(Instance::new(3)));
    for ended_or_never_issued in [first, Instance::new(9)] {
        assert_eq!(restarted.release(ended_or_never_issued), Ok(()));
    }
    assert_eq!(restarted.held(task(1)), Ok(vec![live(3, UNTIL)]));
    case.finish();
}

#[test]
fn a_record_that_does_not_read_fails_held_and_the_pass() {
    let (case, unit, _) = provisioned("record");
    assert_eq!(unit.provision(task(2), UNTIL), Ok(Instance::new(2)));
    let fails = |rule: &str| {
        let answers = [
            kind_of(unit.held(task(1))).map(drop),
            kind_of(unit.sweep(UNTIL)).map(drop),
        ];
        assert_eq!(answers, [Err(PortErrorKind::Unavailable); 2], "{rule}");
    };
    let instances = case.root().join("instances");
    let record = instances.join("2/record");
    let whole = fs::read_to_string(&record).expect("read the record");
    assert_eq!(whole, format!("{} 60000\n", task(2)));
    for torn in [
        String::new(),
        whole.trim_end().to_owned(),
        whole.replace("60000", "+60000"),
        whole.to_uppercase(),
    ] {
        fs::write(&record, &torn).expect("write the record");
        fails(&torn);
    }
    fs::remove_file(&record).expect("remove the record");
    fails("no record");
    fs::write(&record, whole).expect("write the record");

    let second = instances.join("2");
    case.reach_of(&second, false);
    File::create(&second).expect("put a file in the place of the instance");
    fails("an instance that is no directory");
    let workspace = ResourceHandle::Workspace(Instance::new(2));
    assert_eq!(unit.probe(workspace), Presence::Unknown);
    fs::remove_file(&second).expect("remove the file");
    case.reach_of(&second, true);
    for name in [&b"02"[..], b"x", b"\xff"].map(OsStr::from_bytes) {
        let stray = instances.join(name);
        fs::create_dir(&stray).expect("make a stray name");
        fails("a stray name");
        let error = unit.held(task(1)).expect_err("a stray name fails held");
        for named in ["instances", &format!("{name:?}")] {
            assert!(error.detail().contains(named), "{error:?} names {named}");
        }
        fs::remove_dir(stray).expect("remove the stray name");
    }

    fs::write(&record, b"").expect("empty the record");
    fails("an empty record ahead of its repair");
    let error = unit.held(task(1)).expect_err("an empty record fails held");
    assert!(error.detail().contains("instance 2"), "{error:?}");
    fs::write(second.join("ended"), b"").expect("end the instance by hand");
    let held = [task(1), task(2)].map(|owner| unit.held(owner));
    assert_eq!(held, [Ok(vec![live(1, UNTIL)]), Ok(vec![])]);
    assert_eq!(unit.sweep(EARLY), Ok(vec![]));
    assert_eq!(unit.probe(workspace), Presence::Gone);
    case.finish();
}

#[test]
fn a_record_with_bytes_behind_its_line_end_fails_held_and_the_pass() {
    let (case, unit, _) = provisioned("behind");
    assert_eq!(unit.provision(task(2), UNTIL), Ok(Instance::new(2)));
    let record = case.root().join("instances/2/record");
    let whole = fs::read_to_string(&record).expect("read the record");
    for behind in ["x", "\n", " ", whole.as_str()] {
        fs::write(&record, format!("{whole}{behind}")).expect("write the record");
        let answers = [
            kind_of(unit.held(task(1))).map(drop),
            kind_of(unit.sweep(UNTIL)).map(drop),
        ];
        assert_eq!(answers, [Err(PortErrorKind::Unavailable); 2], "{behind:?}");
    }
    fs::write(&record, &whole).expect("write the record");
    assert_eq!(unit.held(task(2)), Ok(vec![live(2, UNTIL)]));
    case.finish();
}

#[test]
fn a_name_under_jobs_that_is_no_id_fails_each_call_that_reads_the_jobs() {
    let (case, unit, instance) = provisioned("stray");
    assert_eq!(unit.submit(instance, job(1), V1), Ok(Submitted::New));
    let upper = job(2).to_string().to_uppercase();
    assert_ne!(upper, job(2).to_string(), "the id holds a letter");
    for name in [upper.as_str(), &upper[1..], "x"] {
        let stray = case.root().join("jobs").join(name);
        fs::create_dir(&stray).expect("make a stray name");
        fs::write(stray.join("job"), 1_u64.to_be_bytes()).expect("write a job");
        let answers = [
            kind_of(unit.submit(instance, job(2), V1)).map(drop),
            kind_of(unit.submit(instance, job(1), V1)).map(drop),
            kind_of(unit.log(job(1), 0, 1)).map(drop),
            kind_of(unit.sent(job(1))),
            kind_of(unit.sweep(EARLY)).map(drop),
        ];
        assert_eq!(answers, [Err(PortErrorKind::Unavailable); 5], "{name}");
        let probed = unit.probe(ResourceHandle::Job(job(1)));
        assert_eq!(probed, Presence::Unknown, "{name}");
        fs::remove_dir_all(stray).expect("remove the stray name");
    }
    let free = unit.submit(instance, job(2), V1);
    assert_eq!(free, Ok(Submitted::New), "the id stayed free");
    case.finish();
}

#[test]
fn each_call_is_unavailable_where_a_directory_it_reads_is_out_of_reach() {
    let (case, unit, instance) = provisioned("reach");
    assert_eq!(unit.submit(instance, job(1), V1), Ok(Submitted::New));
    for part in ["instances", "jobs"] {
        let part = case.root().join(part);
        case.reach_of(&part, false);
        let answers = [
            kind_of(unit.submit(instance, job(2), V1)).map(drop),
            kind_of(unit.submit(instance, job(1), V1)).map(drop),
            kind_of(unit.log(job(1), 0, 1)).map(drop),
            kind_of(unit.sweep(EARLY)).map(drop),
        ];
        assert_eq!(answers, [Err(PortErrorKind::Unavailable); 4], "{part:?}");
        assert_eq!(unit.probe(ResourceHandle::Job(job(1))), Presence::Unknown);
        case.reach_of(&part, true);
    }
    let recorded = case.job_file(job(1), "job");
    case.reach_of(&recorded, false);
    assert_eq!(unit.probe(ResourceHandle::Job(job(1))), Presence::Unknown);
    case.reach_of(&recorded, true);
    let log = case.job_file(job(1), "log");
    fs::create_dir(&log).expect("put a directory in the place of the log");
    let answers = [
        kind_of(unit.log(job(1), 0, 1)).map(drop),
        kind_of(unit.sweep(EARLY)).map(drop),
        kind_of(unit.sent(job(1))),
    ];
    assert_eq!(answers, [Err(PortErrorKind::Unavailable); 3], "{log:?}");
    fs::remove_dir(log).expect("remove the directory");
    case.reach(false);
    for answer in [
        kind_of(unit.held(task(1))).map(drop),
        kind_of(unit.release(instance)),
        kind_of(unit.sent(job(1))),
        kind_of(UnitDirectory::open(case.root())).map(drop),
    ] {
        assert_eq!(answer, Err(PortErrorKind::Unavailable));
    }
    case.reach(true);
    assert_eq!(unit.held(task(1)), Ok(vec![live(1, UNTIL)]));
    case.finish();
}

#[test]
fn a_failed_put_answers_unavailable_and_leaves_the_name_free() {
    let (case, unit, instance) = provisioned("put");
    let elsewhere = Case::new_in(Path::new(OTHER_FILE_SYSTEM), "put");
    let scratch = case.root().join("scratch");
    assert_eq!(unit.submit(instance, job(9), V1), Ok(Submitted::New));
    let blocked = |draw, step: &str| {
        let unavailable = Err(PortErrorKind::Unavailable);
        assert_eq!(kind_of(unit.submit(instance, job(draw), V1)), unavailable);
        assert_eq!(unit.probe(ResourceHandle::Job(job(draw))), Presence::Gone);
        let provisioned = kind_of(unit.provision(task(1), UNTIL));
        assert_eq!(provisioned, Err(PortErrorKind::Unavailable));
        assert_eq!(unit.held(task(1)), Ok(vec![live(1, UNTIL)]));
        let swept = kind_of(unit.sweep(EARLY));
        assert_eq!(swept, Err(PortErrorKind::Unavailable));
        assert!(!case.job_file(job(9), "result").exists());
        let named = |answer: Result<(), PortError>, what: String| {
            let error = answer.expect_err("a blocked put fails");
            for part in [step, &what] {
                assert!(error.detail().contains(part), "{error:?} names {part}");
            }
        };
        let submitted = unit.submit(instance, job(draw), V1);
        named(submitted.map(drop), format!("job {}", job(draw)));
        let provisioned = unit.provision(task(1), UNTIL);
        named(provisioned.map(drop), "instance 2".to_owned());
        named(unit.sweep(EARLY).map(drop), format!("job {}", job(9)));
    };

    fs::remove_dir(&scratch).expect("scratch is empty behind a call");
    File::create(&scratch).expect("put a file in the place of scratch");
    blocked(1, "under scratch");
    fs::remove_file(&scratch).expect("remove the file");
    symlink(elsewhere.root(), &scratch).expect("link scratch to another file system");
    blocked(2, "in place");
    assert_eq!(case.left_in_scratch(), 0, "a failed put removes its name");
    fs::remove_file(&scratch).expect("remove the link");
    elsewhere.finish();

    let fresh = case.open();
    for draw in [1, 2] {
        assert_eq!(fresh.submit(instance, job(draw), V1), Ok(Submitted::New));
    }
    assert_eq!(fresh.provision(task(1), UNTIL), Ok(Instance::new(2)));
    case.finish();
}

#[test]
fn each_call_makes_names_that_their_owner_alone_reaches() {
    let (case, unit, instance) = provisioned("bits");
    let bits = |path: PathBuf| {
        let made = fs::symlink_metadata(&path).expect("read the mode");
        made.permissions().mode() & 0o077
    };
    let plain = case.root().join("plain");
    fs::write(&plain, b"").expect("make a file at the mask's mode");
    assert_ne!(bits(plain), 0, "the mask hides what a create asks");
    assert_eq!(unit.submit(instance, job(1), V1), Ok(Submitted::New));
    assert_eq!(unit.sweep(EARLY).expect("a pass").len(), 1);
    assert_eq!(unit.sent(job(1)), Ok(()));
    assert_eq!(unit.release(instance), Ok(()));
    let numbered = case.root().join("instances/1");
    let mut made = vec![numbered.join("record"), numbered.join("ended"), numbered];
    made.extend(["", "job", "result", "sent"].map(|name| case.job_file(job(1), name)));
    for path in made {
        assert_eq!(bits(path.clone()), 0, "{path:?}");
    }
    case.finish();
}

#[test]
fn open_makes_directories_that_their_owner_alone_reaches() {
    let case = Case::new("modes");
    let mode = |name: &str| {
        let made = fs::metadata(case.root().join(name)).expect("read the mode");
        made.permissions().mode() & 0o777
    };
    fs::create_dir(case.root().join("plain")).expect("make a directory at the mask's mode");
    assert_ne!(mode("plain") & 0o077, 0, "the mask hides what open sets");
    case.open();
    for name in ["instances", "jobs", "scratch"] {
        assert_eq!(mode(name), 0o700, "{name}");
    }
    case.finish();
}
