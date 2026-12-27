#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod support;

use std::env::{current_dir, set_current_dir};

use support::{Case, UNTIL, task};
use tod_core::ports::compute::Compute;
use tod_sandbox_unit::UnitDirectory;

#[test]
fn a_relative_root_keeps_its_backend_when_the_working_directory_changes() {
    let original = current_dir().unwrap();
    let first = Case::new("first");
    let second = Case::new("second");
    let other = second.open();
    let owner = task(1);
    let other_handle = other.provision(owner, UNTIL).unwrap();
    set_current_dir(first.root().parent().unwrap()).unwrap();
    let unit = UnitDirectory::open("root").unwrap();
    let handle = unit.provision(owner, UNTIL).unwrap();
    assert_eq!(handle, other_handle);
    set_current_dir(second.root().parent().unwrap()).unwrap();
    unit.release(handle).unwrap();
    set_current_dir(original).unwrap();
    assert!(first.open().held(owner).unwrap().is_empty());
    assert_eq!(other.held(owner).unwrap().len(), 1);
    first.finish();
    second.finish();
}
