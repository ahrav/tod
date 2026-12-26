#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod support;

use std::fs;

use tod_core::ports::compute::{Compute, Instance};
use tod_core::ports::sandbox::{Presence, ResourceHandle, Sandbox, Submitted};

use support::{Case, UNTIL, V1, job, task};

#[test]
fn a_name_left_in_scratch_is_no_instance_and_no_job() {
    let case = Case::new("leftover");
    case.open();
    let taken_again = (0..4).map(|count| format!("{}-{count}", std::process::id()));
    for name in taken_again.chain(["1".to_owned(), job(1).to_string()]) {
        let left = case.root().join("scratch").join(name);
        fs::create_dir(&left).expect("leave a name");
        fs::write(left.join("record"), format!("{} 60000\n", task(1))).expect("leave a record");
        fs::write(left.join("job"), 1_u64.to_be_bytes()).expect("leave a job");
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
