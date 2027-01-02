#[path = "support/kill.rs"]
mod kill;
#[path = "support/scratch.rs"]
mod scratch;

use std::path::Path;

use tod_core::ports::intake::{Arrival, Intake};
use tod_core::records::{DeliveryKey, EventKind, Position, SourceId, Timestamp};
use tod_intake_spool::{FILE_NAME, IntakeSpool};

use kill::Child;
use scratch::Scratch;

const TEST: &str = "a_relative_path_names_the_spool_under_the_working_directory";
/// A one-name relative path that the engine would read as a URI if the crate handed it on as given.
const NAME: &str = "file:spool";

fn arrival() -> Arrival {
    Arrival::new(
        DeliveryKey::new("relative").expect("a key"),
        EventKind::new("failure-bundle").expect("a kind"),
        Vec::new(),
        b"bytes".to_vec(),
    )
}

/// The child makes the case's directory its working directory, creates the spool by the relative path
/// `file:spool`, appends, reopens by the same path and reads. The parent then finds the spool under the case's
/// directory by that name and reads the delivery by the absolute path.
#[test]
fn a_relative_path_names_the_spool_under_the_working_directory() {
    let source = SourceId::new("producer").expect("a source");
    let now = Timestamp::from_millis(1_790_000_000_000);
    let first = Position::new((1_790_000_000_000 << 20) + 1).expect("a position");
    if kill::role().is_some() {
        std::env::set_current_dir(kill::dir()).expect("enter the case's directory");
        let dir = Path::new(NAME);
        let created = IntakeSpool::create(dir, now).expect("create by the relative path");
        assert_eq!(created.append(&source, &arrival()), Ok(first), "append");
        drop(created);
        let opened = IntakeSpool::open(dir).expect("open by the relative path");
        let batch = opened.read(&source, Position::START, 2).expect("read");
        assert_eq!(
            (batch.arrivals(), batch.position()),
            ([arrival()].as_slice(), first),
            "the reopened spool reads the delivery"
        );
        drop(opened);
        kill::report("read");
        kill::block();
    }
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "relative");
    let dir = case.spool(NAME);
    let child = Child::spawn(TEST, "relative", kill::seed(), case.path());
    assert_eq!(
        child.line("the child's read"),
        "read",
        "the child created, appended, reopened and read"
    );
    child.finish("the child's end");
    assert!(
        dir.join(FILE_NAME).is_file(),
        "the spool's file stands under the working directory by the relative name"
    );
    let spool = IntakeSpool::open(&dir).expect("open by the absolute path");
    let batch = spool.read(&source, Position::START, 2).expect("read");
    assert_eq!(
        (batch.arrivals(), batch.position()),
        ([arrival()].as_slice(), first),
        "the same spool reads by its absolute path"
    );
    drop(spool);
    case.remove();
}
