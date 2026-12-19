use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use host_wire::play::{Parts, TEXT};
use host_wire::site::{Grant, SEED, Site};
use host_wire::{Drive, Made, Rows, arrival, own_loop, rows, service_loop, wire};
use model_wire::rig as models;
use tod_core::verbs::ModelPolicy;

static MADE: AtomicU64 = AtomicU64::new(0);

const OPEN: Grant = Grant {
    publish: true,
    cap: 1 << 50,
};
const NO_CAP: Grant = Grant {
    publish: true,
    cap: 0,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Loop {
    Service,
    Own { policy: bool },
}

fn root() -> PathBuf {
    let serial = MADE.fetch_add(1, Ordering::SeqCst);
    let name = format!("host-wire-{}-{serial}", std::process::id());
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let mut builder = DirBuilder::new();
    builder.mode(0o700).create(&root).expect("a new root");
    root
}

fn policy() -> ModelPolicy {
    ModelPolicy::new(models::model("large"), models::rules(), TEXT.to_vec(), 8)
}

fn played(disk: bool, grant: Grant, parts: Parts, adapters: bool, drive: Loop) -> (Rows, Drive) {
    let root = disk.then(root);
    let mut site = match &root {
        Some(root) => Site::disk(root, grant),
        None => Site::memory(grant),
    };
    let made: Made = wire(&mut site, parts, adapters);
    let site = Arc::new(site);
    site.push(arrival(0));
    let drive = match drive {
        Loop::Service => service_loop(&site, &made),
        Loop::Own { policy: with } => own_loop(&site, &made, with.then(policy)),
    };
    let rows = rows(&site, &made);
    drop(made);
    drop(site);
    if let Some(root) = root {
        fs::remove_dir_all(root).expect("the case removes its root");
    }
    (rows, drive)
}

fn show(label: &str, rows: &Rows, drive: &Drive) {
    println!(
        "{label}\ttasks {:?} | waits {:?} | events {:?} | operations {:?} | trace {:?} | notes {} | {} | \
         billed {} for {} requests | backend {:?} | runner {:?} | writes {:?} | faults {} | status {:?} | \
         idle passes {} | {} ms",
        rows.tasks,
        rows.waits,
        rows.events,
        rows.operations,
        rows.trace,
        rows.notes,
        rows.spend,
        rows.billed,
        rows.requests,
        rows.backend,
        rows.runner,
        rows.writes,
        drive.faults,
        drive.status,
        drive.idle,
        drive.wall_ms
    );
    println!("{label}\tpasses [{}]", drive.passes.join(", "));
    println!("{label}\tthe task heard [{}]", rows.heard.join(", "));
}

fn runs() -> usize {
    let set = std::env::var("HOST_RUNS")
        .ok()
        .and_then(|text| text.parse().ok());
    set.unwrap_or(3)
}

fn done(rows: &Rows) -> bool {
    rows.tasks.get("Done") == Some(&1) && rows.tasks.len() == 1
}

fn confirmed(rows: &Rows) -> bool {
    rows.operations.get("Confirmed with a receipt") == Some(&1) && rows.writes.len() == 1
}

fn left_intended(rows: &Rows) -> bool {
    rows.tasks.get("Running") == Some(&1)
        && rows.operations.get("Intended with no receipt") == Some(&1)
}

fn many(disk: bool, tasks: usize) -> (Rows, Drive) {
    several(disk, tasks, false)
}

fn several(disk: bool, tasks: usize, producer: bool) -> (Rows, Drive) {
    let root = disk.then(root);
    let mut site = match &root {
        Some(root) if producer => Site::disk(root, OPEN).with_producer(),
        Some(root) => Site::disk(root, OPEN),
        None => Site::memory(OPEN),
    };
    let made = wire(&mut site, Parts::ALL, true);
    let site = Arc::new(site);
    for place in 0..tasks {
        site.push(arrival(place));
    }
    let drive = own_loop(&site, &made, Some(policy()));
    let rows = rows(&site, &made);
    drop(made);
    drop(site);
    if let Some(root) = root {
        fs::remove_dir_all(root).expect("the case removes its root");
    }
    (rows, drive)
}

#[test]
fn eight_tasks_leave_the_rows_of_the_in_memory_wiring() {
    let (base, drive) = many(false, 8);
    show("in memory, eight tasks", &base, &drive);
    assert_eq!(base.tasks.get("Done"), Some(&8), "tasks that end done");
    assert_eq!(base.writes.len(), 8, "writes at the destination");
    let mut differing = 0;
    for run in 0..runs() {
        let (rows, drive) = many(true, 8);
        if rows != base {
            show(&format!("on disk, eight tasks, run {run}"), &rows, &drive);
        }
        println!("on disk, eight tasks, run {run}\t{} ms", drive.wall_ms);
        assert!(!drive.faults, "no store names a fault");
        differing += usize::from(rows != base);
    }
    println!(
        "eight tasks: {differing} of {} runs on disk leave other rows",
        runs()
    );
    assert_eq!(differing, 0, "runs on disk that leave other rows");
}

#[test]
fn a_producer_handle_of_its_own_leaves_the_rows_of_the_readers_handle() {
    let (base, _) = many(false, 1);
    let mut differing = 0;
    for run in 0..runs() {
        let (rows, drive) = several(true, 1, true);
        println!(
            "a producer's own handle, run {run}\t{} ms\tpasses [{}]",
            drive.wall_ms,
            drive.passes.join(", ")
        );
        assert!(done(&rows) && confirmed(&rows), "arrival to receipt");
        assert!(!drive.faults, "no store names a fault");
        differing += usize::from(rows != base);
    }
    println!(
        "a producer's own handle: {differing} of {} runs on disk leave other rows",
        runs()
    );
    assert_eq!(differing, 0, "runs on disk that leave other rows");
}

#[test]
fn a_new_process_over_the_root_takes_up_a_parked_task() {
    let own = Loop::Own { policy: true };
    let (base, _) = played(false, OPEN, Parts::ALL, true, own);
    let mut differing = 0;
    for run in 0..runs() {
        let root = root();
        let mut site = Site::disk(&root, OPEN);
        let mut made = wire(&mut site, Parts::ALL, true);
        made.stop_behind = Some("Ended(Parked)");
        let first = Arc::new(site);
        first.push(arrival(0));
        let before = own_loop(&first, &made, Some(policy()));
        drop(first);
        let mut site = Site::disk_seeded(&root, OPEN, SEED + 1);
        made.again(&mut site);
        made.rest = 90;
        let second = Arc::new(site);
        let after = own_loop(&second, &made, Some(policy()));
        let waited = after.idle.saturating_sub(made.rest);
        let rows = rows(&second, &made);
        drop(made);
        drop(second);
        fs::remove_dir_all(root).expect("the case removes its root");
        let label = format!("a new process over the root, run {run}");
        println!(
            "{label}\tthe first process passes [{}]",
            before.passes.join(", ")
        );
        println!("{label}\tidle passes of 1,000 ms ahead of the new process's claim: {waited}");
        show(&label, &rows, &after);
        assert!(done(&rows) && confirmed(&rows), "arrival to receipt");
        assert!(!before.faults && !after.faults, "no store names a fault");
        let stored = Rows {
            runner: base.runner.clone(),
            ..rows
        };
        differing += usize::from(stored != base);
    }
    println!(
        "a new process: {differing} of {} runs leave other rows, the runner's log apart",
        runs()
    );
    assert_eq!(differing, 0, "runs that leave other rows");
}

#[test]
fn the_values_of_the_entry_give_a_run_no_model_call_and_no_send() {
    let (rows, drive) = played(true, Grant::SERVICE, Parts::NO_TOOL, false, Loop::Service);
    show("the entry's values", &rows, &drive);
    assert_eq!(drive.status, Some(0));
    assert_eq!(rows.requests, 0, "requests at the made provider");
    assert!(rows.writes.is_empty(), "writes at the sink");
    assert!(
        left_intended(&rows),
        "the denied send leaves the task running"
    );
    let heard = rows.heard.join(", ");
    assert!(heard.contains("Plan is refused as Invalid"), "{heard}");
    assert!(heard.contains("Effect is refused as Denied"), "{heard}");
}

#[test]
fn the_service_loop_serves_an_arrival_to_its_receipt_where_the_run_calls_no_model() {
    let (base, drive) = played(
        false,
        NO_CAP,
        Parts::NO_MODEL,
        true,
        Loop::Own { policy: false },
    );
    show("in memory, a loop of my own, no model", &base, &drive);
    assert!(done(&base) && confirmed(&base));
    let mut differing = 0;
    for run in 0..runs() {
        let (rows, drive) = played(true, NO_CAP, Parts::NO_MODEL, true, Loop::Service);
        show(
            &format!("on disk, the service's loop, run {run}"),
            &rows,
            &drive,
        );
        assert!(done(&rows) && confirmed(&rows), "arrival to receipt");
        assert_eq!((drive.status, drive.faults), (Some(0), false));
        differing += usize::from(rows != base);
    }
    println!(
        "no model: {differing} of {} runs on disk leave other rows",
        runs()
    );
}

#[test]
fn a_loop_of_the_hosts_own_serves_an_arrival_to_its_receipt_over_every_adapter() {
    let own = Loop::Own { policy: true };
    let (base, drive) = played(false, OPEN, Parts::ALL, true, own);
    show("in memory, every part", &base, &drive);
    assert!(done(&base) && confirmed(&base));
    assert_eq!(base.requests, 2, "requests at the made provider");
    let mut differing = 0;
    for run in 0..runs() {
        let (again, _) = played(false, OPEN, Parts::ALL, true, own);
        assert_eq!(again, base, "the in-memory wiring repeats its rows");
        let (rows, drive) = played(true, OPEN, Parts::ALL, true, own);
        show(&format!("on disk, every part, run {run}"), &rows, &drive);
        assert!(done(&rows) && confirmed(&rows), "arrival to receipt");
        assert!(!drive.faults, "no store names a fault");
        differing += usize::from(rows != base);
    }
    println!(
        "every part: {differing} of {} runs on disk leave other rows",
        runs()
    );
    assert_eq!(differing, 0, "runs on disk that leave other rows");
}

#[test]
fn the_service_loop_refuses_each_model_call_of_a_run() {
    let (rows, drive) = played(true, OPEN, Parts::ALL, true, Loop::Service);
    show("on disk, the service's loop, every part", &rows, &drive);
    assert!(done(&rows) && confirmed(&rows));
    assert_eq!(rows.requests, 0, "requests at the made provider");
    let heard = rows.heard.join(", ");
    assert!(heard.contains("Plan is refused as Invalid"), "{heard}");
    assert!(heard.contains("Summary is refused as Invalid"), "{heard}");
}

#[test]
fn the_cap_of_the_set_up_refuses_each_model_call() {
    let own = Loop::Own { policy: true };
    for disk in [false, true] {
        let (rows, drive) = played(disk, NO_CAP, Parts::ALL, true, own);
        show(&format!("a cap of 0, on disk {disk}"), &rows, &drive);
        assert!(done(&rows) && confirmed(&rows));
        assert_eq!(rows.requests, 0, "requests at the made provider");
        let heard = rows.heard.join(", ");
        assert!(heard.contains("Plan is refused as Denied"), "{heard}");
    }
}

#[test]
fn the_publish_set_of_the_entry_refuses_the_send() {
    let own = Loop::Own { policy: true };
    let closed = Grant {
        publish: false,
        cap: 1 << 50,
    };
    for disk in [false, true] {
        let (rows, drive) = played(disk, closed, Parts::ALL, true, own);
        show(&format!("no publish grant, on disk {disk}"), &rows, &drive);
        assert!(
            left_intended(&rows),
            "the denied send leaves the task running"
        );
        assert!(rows.writes.is_empty(), "writes at the sink");
    }
}
