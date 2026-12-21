//! Timed cases for the record store's statements. The burst case runs only when `STATEMENT_COST_DIR` names
//! its parent directory, and the put case only when `PUT_COST_DIR` names its parent directory.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::config::DbConfig;
use rusqlite::trace::{TraceEvent, TraceEventCodes};
use rusqlite::{Connection, OpenFlags, StatementStatus};
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::compute::InMemoryCompute;
use tod_core::ports::destination::InMemoryDestination;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::Arrival;
use tod_core::ports::model_access::InMemoryModelAccess;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::ports::sandbox::InMemorySandbox;
use tod_core::ports::wiring::Ports;
use tod_core::records::{CompartmentId, ScopeId, SourceCursor, SourceId, Timestamp};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::{SqliteStore, system_clock};

#[derive(Default, Clone, Copy)]
struct Tally {
    runs: u64,
    time: Duration,
    /// The greatest `StatementStatus::Run` count reported by a finished statement with this text.
    reused: i32,
    /// The greatest `StatementStatus::RePrepare` count reported by a finished statement with this text.
    recompiled: i32,
    /// The greatest `StatementStatus::MemUsed` figure reported by a finished statement with this text.
    bytes: i32,
}

type Seen = Arc<Mutex<BTreeMap<String, Tally>>>;

fn micros(time: Duration) -> f64 {
    time.as_secs_f64() * 1e6
}

fn mean_median_least(times: &mut [Duration]) -> (f64, f64, f64) {
    times.sort();
    let total: Duration = times.iter().sum();
    let mean = micros(total) / times.len() as f64;
    (mean, micros(times[times.len() / 2]), micros(times[0]))
}

fn word(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_owned())
}

/// `seen` groups completed statements from the returned connection by SQL text.
fn traced(file: &Path, seen: &Seen) -> Connection {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_PRIVATE_CACHE
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let mut connection = Connection::open_with_flags(file, flags).expect("open the store's file");
    let seen = Arc::clone(seen);
    let tally = move |event: TraceEvent<'_>| {
        if let TraceEvent::Profile(statement, time) = event {
            let mut seen = seen.lock().expect("the tally");
            let entry = seen.entry(statement.sql().into_owned()).or_default();
            entry.runs += 1;
            entry.time += time;
            entry.reused = entry.reused.max(statement.get_status(StatementStatus::Run));
            let recompiled = statement.get_status(StatementStatus::RePrepare);
            entry.recompiled = entry.recompiled.max(recompiled);
            entry.bytes = entry
                .bytes
                .max(statement.get_status(StatementStatus::MemUsed));
        }
    };
    connection
        .trace_v2(TraceEventCodes::SQLITE_TRACE_PROFILE, Some(tally))
        .expect("install the trace");
    connection
}

/// After one warm-up, each timed round includes both preparation and statement drop.
fn compile_micros(connection: &Connection, sql: &str, rounds: u32) -> f64 {
    drop(connection.prepare(sql).expect("compile the statement"));
    let begun = Instant::now();
    for _ in 0..rounds {
        drop(std::hint::black_box(
            connection.prepare(sql).expect("compile the statement"),
        ));
    }
    micros(begun.elapsed()) / f64::from(rounds)
}

/// `plan` joins the `EXPLAIN QUERY PLAN` detail rows for a fresh compile of `sql` with every parameter unbound.
fn plan(connection: &Connection, sql: &str) -> String {
    let Ok(mut statement) = connection.prepare(&format!("EXPLAIN QUERY PLAN {sql}")) else {
        return "-".to_owned();
    };
    let mut rows = statement.raw_query();
    let mut details = Vec::new();
    while let Ok(Some(row)) = rows.next() {
        details.push(row.get::<_, String>(3).unwrap_or_default());
    }
    details.join(" | ")
}

#[test]
fn the_bursts_statements_counted_under_the_directory_named_by_the_environment() {
    let Ok(dir) = std::env::var("STATEMENT_COST_DIR") else {
        return;
    };
    let tag = word("STATEMENT_COST_TAG", "-");
    let at = PathBuf::from(&dir).join(format!("burst-{}", std::process::id()));
    let _ = fs::remove_dir_all(&at);
    fs::create_dir_all(&at).expect("make the directory");
    let now = system_clock();
    let spool = IntakeSpool::create(&at.join("spool"), now).expect("create the spool");
    let spool = Arc::new(spool);
    let made = tod::stores::create(&at.join("stores")).expect("create the stores");
    drop(made.records);
    let file = at
        .join("stores")
        .join(tod::stores::RECORDS)
        .join(tod_store_sqlite::FILE_NAME);
    let seen = Seen::default();
    let records = SqliteStore::from_connection(traced(&file, &seen), Arc::new(system_clock))
        .expect("adopt the traced connection");
    seen.lock().expect("the tally").clear();
    let compute = Arc::new(InMemoryCompute::default());
    let ports = Ports {
        record_store: Arc::new(records),
        blob_store: Arc::new(made.blobs),
        clock: Arc::new(InMemoryClock::ticking(now)),
        entropy: Arc::new(InMemoryEntropy::new(tod::burst::SEED)),
        intake: Arc::clone(&spool) as _,
        destination: Arc::new(InMemoryDestination::new()),
        sandbox: Arc::new(InMemorySandbox::new(compute.clone())),
        compute,
        model_access: Arc::new(InMemoryModelAccess::default()),
    };
    let workload = tod::burst::Workload::new(tod::burst::SEED).expect("the burst's workload");
    let origin = Instant::now();
    let push = |source: &SourceId, arrival: &Arrival| spool.append(source, arrival);
    let reading = tod::burst::drive(&ports, &workload, &push, &|| origin.elapsed())
        .expect("the burst runs to its end");
    drop(ports);
    let tally = seen.lock().expect("the tally").clone();
    let plain = Connection::open(&file).expect("open the store's file again");
    let stable = Connection::open(&file).expect("open the store's file a third time");
    stable
        .set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_QPSG, true)
        .expect("turn the planner's stability guarantee on");
    let stored = reading.stored as f64;
    let (mut runs, mut compiled, mut ran) = (0, 0.0, Duration::ZERO);
    for (sql, seen) in &tally {
        let compile = compile_micros(&plain, sql, 2_000);
        let (found, fixed) = (plan(&plain, sql), plan(&stable, sql));
        runs += seen.runs;
        compiled += compile * seen.runs as f64;
        ran += seen.time;
        println!(
            "STATEMENT\t{tag}\truns={}\truns_a_stored_event={:.3}\trun_us={:.2}\tcompile_us={compile:.2}\t\
             most_runs_of_one_compile={}\tmost_recompiles_of_one_statement={}\tstatement_bytes={}\t\
             plan_same_under_qpsg={}\tplan={found}\t{sql}",
            seen.runs,
            seen.runs as f64 / stored,
            micros(seen.time) / seen.runs as f64,
            seen.reused,
            seen.recompiled,
            seen.bytes,
            found == fixed,
        );
    }
    println!(
        "BURST\t{tag}\tstored={}\tduplicates={}\tburst_intake={:.1}\tstatements={runs}\t\
         statements_a_stored_event={:.2}\tcompile_us_a_stored_event_if_each_run_compiles={:.2}\t\
         run_us_a_stored_event={:.2}",
        reading.stored,
        reading.duplicates,
        reading.burst_intake,
        runs as f64 / stored,
        compiled / stored,
        micros(ran) / stored,
    );
    fs::remove_dir_all(&at).expect("remove the directory");
}

fn cursor(nth: usize, scope: ScopeId, created: Timestamp) -> Record {
    let source = SourceId::new(&format!("source-{nth}")).expect("a source's name");
    let compartment = CompartmentId::of(scope);
    Record::SourceCursor(SourceCursor::new(
        source,
        3_600_000,
        scope,
        compartment,
        created,
    ))
}

fn timed(times: &mut Vec<Duration>, act: impl FnOnce()) {
    let begun = Instant::now();
    act();
    times.push(begun.elapsed());
}

#[test]
fn puts_timed_under_the_directory_named_by_the_environment() {
    let Ok(dir) = std::env::var("PUT_COST_DIR") else {
        return;
    };
    let tag = word("PUT_COST_TAG", "-");
    let count: usize = word("PUT_COST_COUNT", "2000").parse().expect("a count");
    let at = PathBuf::from(&dir).join(format!("puts-{}", std::process::id()));
    let _ = fs::remove_dir_all(&at);
    let store = SqliteStore::create(&at, Arc::new(system_clock)).expect("create the record store");
    let created = store.now().expect("the store's time");
    let scope = ScopeId::mint(Timestamp::from_millis(1_800_000_000_000), 7).expect("a scope id");
    let (mut inserts, mut updates, mut gets, mut batches) = (vec![], vec![], vec![], vec![]);
    for nth in 0..count {
        let put = Transaction::new().put(cursor(nth, scope, created), Expect::Absent);
        timed(&mut inserts, || {
            store.commit(put).expect("the insert commits");
        });
    }
    for nth in 0..count {
        let put = Transaction::new().put(cursor(nth, scope, created), Expect::Version(1));
        timed(&mut updates, || {
            store.commit(put).expect("the update commits");
        });
    }
    for nth in 0..count {
        let key = cursor(nth, scope, created).key();
        timed(&mut gets, || {
            let held = store.get(&key).expect("the read answers");
            assert_eq!(held.map(|held| held.version()), Some(2));
        });
    }
    for batch in 0..count / 30 {
        let mut puts = Transaction::new();
        for nth in 0..30 {
            let record = cursor(count + batch * 30 + nth, scope, created);
            puts = puts.put(record, Expect::Absent);
        }
        timed(&mut batches, || {
            store.commit(puts).expect("the batch commits");
        });
    }
    let line = |name: &str, times: &mut [Duration]| {
        let (mean, median, least) = mean_median_least(times);
        format!("{name}_us mean={mean:.1} median={median:.1} min={least:.1}")
    };
    println!(
        "PUT\t{tag}\tcount={count}\t{}\t{}\t{}\t{}",
        line("insert", &mut inserts),
        line("update", &mut updates),
        line("get", &mut gets),
        line("batch30", &mut batches),
    );
    drop(store);
    fs::remove_dir_all(&at).expect("remove the directory");
}

/// SQLite's profile event carries a statement's time in whole milliseconds.
#[test]
fn a_commits_statements_timed_under_the_directory_named_by_the_environment() {
    let Ok(dir) = std::env::var("COMMIT_COST_DIR") else {
        return;
    };
    let tag = word("COMMIT_COST_TAG", "-");
    let count: usize = word("COMMIT_COST_COUNT", "100000")
        .parse()
        .expect("a count");
    let at = PathBuf::from(&dir).join(format!("commits-{}", std::process::id()));
    let _ = fs::remove_dir_all(&at);
    drop(SqliteStore::create(&at, Arc::new(system_clock)).expect("create the record store"));
    let seen = Seen::default();
    let file = at.join(tod_store_sqlite::FILE_NAME);
    let store = SqliteStore::from_connection(traced(&file, &seen), Arc::new(system_clock))
        .expect("adopt the traced connection");
    let created = store.now().expect("the store's time");
    let scope = ScopeId::mint(Timestamp::from_millis(1_800_000_000_000), 7).expect("a scope id");
    for (name, expect) in [("insert", Expect::Absent), ("update", Expect::Version(1))] {
        seen.lock().expect("the tally").clear();
        let begun = Instant::now();
        for nth in 0..count {
            let put = Transaction::new().put(cursor(nth, scope, created), expect);
            store.commit(put).expect("the commit lands");
        }
        let wall = micros(begun.elapsed()) / count as f64;
        let tally = seen.lock().expect("the tally").clone();
        let mut ran = Duration::ZERO;
        for (sql, seen) in &tally {
            ran += seen.time;
            println!(
                "PART\t{tag}\t{name}\truns_a_commit={:.3}\trun_us={:.3}\tus_a_commit={:.3}\t\
                 most_recompiles_of_one_statement={}\t{sql}",
                seen.runs as f64 / count as f64,
                micros(seen.time) / seen.runs as f64,
                micros(seen.time) / count as f64,
                seen.recompiled,
            );
        }
        println!(
            "COMMIT\t{tag}\t{name}\tcount={count}\twall_us_a_commit_under_the_trace={wall:.2}\t\
             statements_us_a_commit={:.2}",
            micros(ran) / count as f64,
        );
    }
    drop(store);
    fs::remove_dir_all(&at).expect("remove the directory");
}
