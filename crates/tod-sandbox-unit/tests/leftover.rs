#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod support;

use std::fs;

use tod_core::ports::compute::{Compute, Instance};
use tod_core::ports::sandbox::{Presence, ResourceHandle, Sandbox, Submitted};

use support::{Case, EARLY, UNTIL, V1, job, task};

#[test]
fn a_name_left_in_scratch_is_no_instance_and_no_job() {
    let case = Case::new("leftover");
    case.open();
    let record = format!("{} 60000\n", task(1));
    let files = [
        ("record", record.as_bytes()),
        ("job", &1_u64.to_be_bytes()),
        ("result", b"left behind"),
    ];
    let taken_again = [0, 2, 4].map(|count| format!("{}-{count}", std::process::id()));
    let names = taken_again
        .into_iter()
        .chain(["1".to_owned(), job(1).to_string()]);
    let left: Vec<_> = names
        .map(|name| case.root().join("scratch").join(name))
        .collect();
    for dir in &left {
        fs::create_dir(dir).expect("leave a name");
        for (name, bytes) in files {
            fs::write(dir.join(name), bytes).expect("leave a file");
        }
    }

    let unit = case.open();
    assert_eq!(unit.held(task(1)), Ok(vec![]));
    assert_eq!(unit.probe(ResourceHandle::Job(job(1))), Presence::Gone);
    assert_eq!(unit.sweep(UNTIL), Ok(vec![]));
    let instance = unit.provision(task(1), UNTIL).expect("provision answers");
    assert_eq!(instance, Instance::new(1));
    assert_eq!(unit.submit(instance, job(1), V1), Ok(Submitted::New));
    assert!(!case.job_file(job(1), "result").exists());
    let arrivals = unit.sweep(EARLY).expect("a pass");
    assert_eq!(arrivals.len(), 1);
    let result = fs::read(case.job_file(job(1), "result")).expect("read the result");
    assert_eq!(result, b"not started: no command");

    for dir in &left {
        for (name, bytes) in files {
            let stands = fs::read(dir.join(name)).expect("read a file left behind");
            assert_eq!(stands, bytes, "{dir:?} {name}");
        }
    }
    assert_eq!(case.left_in_scratch(), left.len());
    case.finish();
}

#[test]
fn a_put_takes_no_file_from_a_name_left_in_scratch() {
    let case = Case::new("left-files");
    let unit = case.open();
    for count in 0..64 {
        let name = format!("{}-{count}", std::process::id());
        let left = case.root().join("scratch").join(name);
        fs::create_dir(&left).expect("leave a name");
        for file in ["ended", "log", "result", "sent"] {
            fs::write(left.join(file), b"left").expect("leave a file");
        }
    }
    let names = |dir: std::path::PathBuf| {
        let entries = fs::read_dir(dir).expect("list a name put in place");
        let mut names: Vec<_> = entries
            .map(|entry| entry.expect("read an entry").file_name())
            .collect();
        names.sort();
        names
    };
    let instance = unit.provision(task(1), UNTIL).expect("provision answers");
    assert_eq!(instance, Instance::new(1));
    assert_eq!(names(case.root().join("instances/1")), ["record"]);
    assert_eq!(unit.submit(instance, job(1), V1), Ok(Submitted::New));
    let recorded = case.root().join("jobs").join(job(1).to_string());
    assert_eq!(names(recorded), ["job"]);
    assert_eq!(unit.probe(ResourceHandle::Job(job(1))), Presence::Live);
    case.finish();
}
