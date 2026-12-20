use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use host_wire::play::{Parts, TEXT};
use host_wire::site::{Grant, Site};
use host_wire::{Drive, Made, Rows, arrival, own_loop, rows, service_loop, wire};
use job_wire::backend::{AskKind, Fault};
use model_wire::rig as models;
use model_wire::wire::Outcome;
use tod_core::verbs::ModelPolicy;

static MADE: AtomicU64 = AtomicU64::new(0);

const OPEN: Grant = Grant {
    publish: true,
    cap: 1 << 50,
};

fn root() -> PathBuf {
    let serial = MADE.fetch_add(1, Ordering::SeqCst);
    let name = format!("host-wire-heard-{}-{serial}", std::process::id());
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let mut builder = DirBuilder::new();
    builder.mode(0o700).create(&root).expect("a new root");
    root
}

fn played(parts: Parts, arm: impl FnOnce(&mut Made)) -> (Rows, Drive) {
    driven(parts, false, arm)
}

fn driven(parts: Parts, service: bool, arm: impl FnOnce(&mut Made)) -> (Rows, Drive) {
    let root = root();
    let mut site = Site::disk(&root, OPEN);
    let mut made = wire(&mut site, parts, true);
    arm(&mut made);
    let site = Arc::new(site);
    site.push(arrival(0));
    let policy = ModelPolicy::new(models::model("large"), models::rules(), TEXT.to_vec(), 8);
    let drive = if service {
        service_loop(&site, &made)
    } else {
        own_loop(&site, &made, Some(policy))
    };
    let rows = rows(&site, &made);
    drop(made);
    drop(site);
    fs::remove_dir_all(root).expect("the case removes its root");
    (rows, drive)
}

fn show(label: &str, rows: &Rows, drive: &Drive) {
    println!(
        "{label}\ttasks {:?} | operations {:?} | trace {:?} | notes {} | {} | billed {} for {} requests | \
         writes {}",
        rows.tasks,
        rows.operations,
        rows.trace,
        rows.notes,
        rows.spend,
        rows.billed,
        rows.requests,
        rows.writes.len()
    );
    println!("{label}\tpasses [{}]", drive.passes.join(", "));
    println!("{label}\tthe task heard [{}]", rows.heard.join(", "));
}

#[test]
fn what_a_run_hears_for_each_outcome_of_a_model_call() {
    let outcomes = [
        ("an answer of 16 bytes", Outcome::Fixed(16)),
        ("an answer of no bytes", Outcome::Fixed(0)),
        ("an answer that fills the output limit", Outcome::Fill),
        ("an answer that refuses", Outcome::Refuse),
        ("a status of 429", Outcome::Status(429)),
        ("a status of 529", Outcome::Status(529)),
        ("a status of 413", Outcome::Status(413)),
        ("a status of 500", Outcome::Status(500)),
        ("a status of 400", Outcome::Status(400)),
        ("a status of 401", Outcome::Status(401)),
        ("a status of 403", Outcome::Status(403)),
        ("a reply that ends with no answer", Outcome::HangUp),
    ];
    for (label, outcome) in outcomes {
        let (rows, drive) = played(Parts::NO_TOOL, |made| {
            let asked = AtomicUsize::new(0);
            made.provider.rule(Arc::new(move |_| {
                let first = asked.fetch_add(1, Ordering::SeqCst) == 0;
                Some(if first {
                    outcome.clone()
                } else {
                    Outcome::Fixed(16)
                })
            }));
        });
        show(&format!("model call, {label}"), &rows, &drive);
        assert!(!drive.faults, "no store names a fault");
    }
}

#[test]
fn what_a_run_hears_for_each_outcome_of_a_job_read() {
    let faults = [
        ("no output yet", None),
        ("the backend declines the read", Some(Fault::Decline)),
        ("the reply is no valid answer", Some(Fault::Garble)),
        ("the request gets no reply", Some(Fault::DropRequest)),
    ];
    for (label, fault) in faults {
        let (rows, drive) = played(Parts::NO_MODEL, |made| {
            if let (Some(fault), Some(backend)) = (fault, &made.backend) {
                backend.arm(AskKind::Output, fault);
            }
        });
        show(&format!("job read, {label}"), &rows, &drive);
        assert!(!drive.faults, "no store names a fault");
    }
    let past = Parts {
        from: 10_000,
        ..Parts::NO_MODEL
    };
    let (rows, drive) = played(past, |_| {});
    show("job read, an offset past the log's end", &rows, &drive);
    let (rows, drive) = played(Parts::NO_MODEL, |made| made.end_instances = true);
    show("job read, the job's instance has ended", &rows, &drive);
}

#[test]
fn where_a_result_with_no_correlation_id_goes() {
    let (rows, drive) = played(Parts::NO_MODEL, |made| made.bare_result = true);
    show("a result with no correlation id", &rows, &drive);
    println!(
        "a result with no correlation id\twaits {:?} | events {:?} | backend {:?}",
        rows.waits, rows.events, rows.backend
    );
    assert_eq!(rows.waits.get("Completed"), None, "no wait completes");
    assert_eq!(
        rows.tasks.values().sum::<usize>(),
        2,
        "the result binds a task"
    );
}

#[test]
fn what_a_run_gets_once_the_store_is_paused() {
    for nth in [1, 2] {
        let (rows, drive) = played(Parts::ALL, |made| {
            made.pause_behind = Some(("WakeContext", nth));
        });
        show(&format!("a pause behind wake {nth}"), &rows, &drive);
        println!(
            "a pause behind wake {nth}\twaits {:?} | events {:?} | backend {:?}",
            rows.waits, rows.events, rows.backend
        );
        assert!(!drive.faults, "no store names a fault");
    }
    let (rows, drive) = driven(Parts::NO_MODEL, true, |made| {
        made.pause_behind = Some(("WakeContext", 1));
    });
    show("the service's loop, a pause behind wake 1", &rows, &drive);
    println!(
        "the service's loop, a pause behind wake 1\twaits {:?} | events {:?} | backend {:?}",
        rows.waits, rows.events, rows.backend
    );
    assert_eq!(rows.backend.accepted, 1, "jobs the backend accepted");
}
