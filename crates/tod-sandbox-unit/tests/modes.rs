#![cfg(target_os = "linux")]

#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use support::{Case, EARLY, UNTIL, V1, job, task};
use tod_core::ports::compute::Compute;
use tod_core::ports::sandbox::{Sandbox, Submitted};

#[test]
fn the_directory_and_its_records_are_private_under_an_open_mask() {
    unsafe extern "C" {
        safe fn umask(mask: u32) -> u32;
    }
    umask(0o022);
    let case = Case::new("modes");
    let mode = |path| fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777;
    let plain = case.root().join("plain");
    fs::create_dir(&plain).unwrap();
    fs::write(plain.join("file"), b"").unwrap();
    assert_ne!(mode(plain.join("file")) & 0o077, 0);
    assert_ne!(mode(plain) & 0o077, 0);

    let unit = case.open();
    let instance = unit.provision(task(1), UNTIL).unwrap();
    assert_eq!(unit.submit(instance, job(1), V1), Ok(Submitted::New));
    assert_eq!(unit.sweep(EARLY).unwrap().len(), 1);
    assert_eq!(unit.sent(job(1)), Ok(()));
    assert_eq!(unit.release(instance), Ok(()));
    for name in ["instances", "jobs", "scratch", "instances/1"] {
        assert_eq!(mode(case.root().join(name)), 0o700, "{name}");
    }
    assert_eq!(mode(case.job_file(job(1), "")), 0o700);
    for path in ["record", "ended"]
        .map(|name| case.root().join("instances/1").join(name))
        .into_iter()
        .chain(["job", "result", "sent"].map(|name| case.job_file(job(1), name)))
    {
        assert_eq!(mode(path.clone()), 0o600, "{path:?}");
    }
    case.finish();
}
