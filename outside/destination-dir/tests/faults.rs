use std::fs;
use std::os::unix::fs::PermissionsExt;

use destination_dir::scratch::Scratch;
use destination_dir::{DirDestination, Durability, MARKER, held, write_path};
use tod_core::port_error::PortErrorKind;
use tod_core::ports::destination::Destination;
use tod_core::records::{
    CompartmentId, ContentHash, DestinationId, EffectKind, Operation, OperationId, ScopeId, Serves,
    TaskId, Timestamp,
};

fn record(n: u128, payload: &[u8]) -> Operation {
    let at = Timestamp::from_millis(0);
    let scope = ScopeId::mint(at, 1).expect("a time inside the id range");
    let compartment = CompartmentId::of(scope);
    let task = TaskId::mint(at, n).expect("a time inside the id range");
    let kind = EffectKind::new("comment").expect("a valid label");
    let to = DestinationId::new("tracker").expect("a valid destination");
    let id = OperationId::derive(compartment, task, Serves::Goal, &kind, &to);
    Operation::new(
        id,
        task,
        ContentHash::of(payload),
        to,
        scope,
        compartment,
        at,
    )
}

fn kind<T: std::fmt::Debug>(answer: Result<T, tod_core::port_error::PortError>) -> PortErrorKind {
    answer.expect_err("the call fails").kind()
}

#[test]
fn a_directory_without_the_marker_is_unavailable_from_both_verbs() {
    let scratch = Scratch::new("faults");
    let root = scratch.root();
    let handle = DirDestination::create(&root, Durability::Full).expect("a new directory");
    let held_record = record(2, b"held");
    let receipt = handle
        .deliver(&held_record, b"held")
        .expect("deliver answers");
    let marker = fs::read(root.join(MARKER)).expect("the marker reads");
    fs::remove_file(root.join(MARKER)).expect("the marker leaves");

    let fresh = record(3, b"fresh");
    assert_eq!(kind(handle.lookup(&fresh)), PortErrorKind::Unavailable);
    assert_eq!(
        kind(handle.deliver(&fresh, b"fresh")),
        PortErrorKind::Unavailable
    );
    assert!(
        held(&root, fresh.id)
            .expect("the directory reads")
            .is_empty(),
        "the failed delivery left no write"
    );
    assert!(
        DirDestination::open(&root, Durability::Full).is_err(),
        "an open requires the marker"
    );
    assert_eq!(
        handle.lookup(&held_record),
        Ok(Some(receipt.clone())),
        "a held write is found by its own file"
    );

    fs::write(root.join(MARKER), marker).expect("the marker returns");
    assert_eq!(handle.lookup(&fresh), Ok(None));
    assert_eq!(handle.deliver(&held_record, b"other"), Ok(receipt));
}

#[test]
fn a_write_of_another_form_is_an_unknown_outcome_from_both_verbs() {
    let scratch = Scratch::new("faults");
    let root = scratch.root();
    let handle = DirDestination::create(&root, Durability::None).expect("a new directory");
    let cut = record(2, b"a write that loses its last byte");
    handle
        .deliver(&cut, b"a write that loses its last byte")
        .expect("deliver answers");
    let path = write_path(&root, cut.id);
    let bytes = fs::read(&path).expect("the write reads");
    fs::write(&path, &bytes[..bytes.len() - 1]).expect("the write is cut");
    assert_eq!(kind(handle.lookup(&cut)), PortErrorKind::OutcomeUnknown);
    assert_eq!(
        kind(handle.deliver(&cut, b"again")),
        PortErrorKind::OutcomeUnknown
    );
    assert_eq!(
        fs::read(&path).expect("the write reads"),
        &bytes[..bytes.len() - 1],
        "the cut file stands"
    );

    let foreign = record(3, b"");
    fs::write(write_path(&root, foreign.id), b"another program's file\n").expect("a foreign file");
    assert_eq!(kind(handle.lookup(&foreign)), PortErrorKind::OutcomeUnknown);
    assert_eq!(
        kind(handle.deliver(&foreign, b"")),
        PortErrorKind::OutcomeUnknown
    );
}

#[test]
fn a_directory_that_takes_no_file_is_unavailable_and_holds_no_write() {
    let scratch = Scratch::new("faults");
    let root = scratch.root();
    let handle = DirDestination::create(&root, Durability::Full).expect("a new directory");
    let before = record(2, b"before");
    let receipt = handle.deliver(&before, b"before").expect("deliver answers");
    fs::set_permissions(&root, fs::Permissions::from_mode(0o555))
        .expect("the directory closes to writes");
    let fresh = record(3, b"fresh");
    let refused = handle.deliver(&fresh, b"fresh");
    let found = handle.lookup(&fresh);
    let again = handle.deliver(&before, b"other");
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755))
        .expect("the directory opens to writes");
    assert_eq!(kind(refused), PortErrorKind::Unavailable);
    assert_eq!(found, Ok(None));
    assert_eq!(
        again,
        Ok(receipt),
        "a held write keeps its receipt while the directory takes no file"
    );
    assert!(
        held(&root, fresh.id)
            .expect("the directory reads")
            .is_empty()
    );
    assert!(
        handle.deliver(&fresh, b"fresh").is_ok(),
        "the same delivery lands once the directory takes files"
    );
    assert_eq!(
        held(&root, fresh.id).expect("the directory reads"),
        [b"fresh"]
    );
}
