#[path = "support/kill.rs"]
mod kill;
#[path = "support/scratch.rs"]
mod scratch;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind, SourceId, Timestamp};
use tod_intake_spool::IntakeSpool;

use kill::Child;
use scratch::Scratch;

const TEST: &str = "a_loose_umask_leaves_owner_only_modes";

/// The process's umask, from the kernel's status file.
fn umask() -> String {
    let status = fs::read_to_string("/proc/self/status").expect("read the process status");
    let line = status
        .lines()
        .find(|line| line.starts_with("Umask:"))
        .expect("a umask line");
    line.trim_start_matches("Umask:").trim().to_owned()
}

/// The child creates a spool under umask 000, appends one delivery, reports and blocks with the handle open;
/// the parent reads the modes while the child holds the handle.
#[test]
fn a_loose_umask_leaves_owner_only_modes() {
    if kill::role().is_some() {
        let spool = IntakeSpool::create(&kill::dir(), Timestamp::from_millis(1_790_000_000_000))
            .expect("create under the loose umask");
        let arrival = Arrival::new(
            DeliveryKey::new("umask").expect("a key"),
            EventKind::new("failure-bundle").expect("a kind"),
            Vec::new(),
            b"bytes".to_vec(),
        );
        spool
            .append(&SourceId::new("producer").expect("a source"), &arrival)
            .expect("append");
        kill::report(&format!("written {}", umask()));
        kill::block();
    }
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "umask");
    let dir = case.spool("spool");
    let child = Child::spawn_under_umask(TEST, "create", kill::seed(), &dir, 0o000);
    assert_eq!(
        child.line("the append's return"),
        "written 0000",
        "the child runs under umask 000"
    );
    let mode = |path: &Path| {
        fs::metadata(path)
            .expect("read a mode")
            .permissions()
            .mode()
            & 0o777
    };
    assert_eq!(mode(&dir), 0o700, "the spool directory is owner-only");
    assert_eq!(
        mode(&dir.join("spool.db")),
        0o600,
        "the spool file is owner-only"
    );
    child.finish("the child's end");
    case.remove();
}
