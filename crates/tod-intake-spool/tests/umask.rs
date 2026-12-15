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
    let mode = |path: &Path| {
        fs::metadata(path)
            .expect("read a mode")
            .permissions()
            .mode()
            & 0o777
    };
    for mask in [0o000, 0o277] {
        let dir = case.spool(&format!("spool-{mask:03o}"));
        let child = Child::spawn_under_umask(TEST, "create", kill::seed(), &dir, mask);
        assert_eq!(
            child.line("the append's return"),
            format!("written {mask:04o}"),
            "the child runs under its umask"
        );
        assert_eq!(mode(&dir), 0o700, "the spool directory is owner-only");
        for name in ["spool.lock", "spool.db", "spool.db-wal", "spool.db-shm"] {
            assert_eq!(mode(&dir.join(name)), 0o600, "{name} is owner-only");
        }
        let lock = fs::symlink_metadata(dir.join("spool.lock")).expect("read spool.lock");
        assert!(
            lock.is_file() && lock.len() == 0,
            "spool.lock is an empty regular file"
        );
        child.finish("the child's end");
    }
    case.remove();
}
