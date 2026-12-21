//! `serve` runs `tod::serve::entry` over a root in this process, and `feed` appends arrivals to that root's
//! spool.

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tod::serve::host::{HostFns, XFS};
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::Woke;
use tod::serve::setup::source;
use tod::serve::stop::Stop;
use tod::serve::{Host, READ_DEADLINE, References, Stops, entry};
use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind};
use tod_intake_spool::IntakeSpool;

const LINE: [&str; 10] = [
    "--mode",
    "shadow",
    "--bind",
    "127.0.0.1",
    "--port",
    "0",
    "--destination",
    "private",
    "--region",
    "test-1",
];

fn note(path: &Path, line: &str) {
    let file = fs::OpenOptions::new().create(true).append(true).open(path);
    if let Ok(mut file) = file {
        let _ = writeln!(file, "{line}");
    }
}

/// `serve` returns the status from `tod::serve::entry` as its `ExitCode`. Each step that is not idle adds
/// a line to `NOTES`, each wait of the loop rewrites `NOTES.waits` with the count of waits, a wait stays
/// while the file `NOTES.hold` exists and rewrites `NOTES.held` there, and a wait
/// returns `Woke::Done` once `STOP` exists. A trailing `fixed` argument makes `HostFns` report XFS as
/// the file system and 0o022 as the mask. `SYNCFAULT_ANCHOR` names a file whose path is the reference of
/// the trust anchor, the start's third read.
pub fn serve(args: &[&str]) -> ExitCode {
    let (args, fns) = match args {
        [rest @ .., "fixed"] => (
            rest,
            HostFns {
                file_system: |_| Some(XFS.to_owned()),
                umask: || Some(0o022),
                file_limit: HostFns::system().file_limit,
                sync: fs::File::sync_all,
                pause: |_| {},
                sole: |_| Ok(None),
                advise: |_| Ok(false),
                leased: |_| Ok(false),
            },
        ),
        all => (all, HostFns::system()),
    };
    let [root, key, chain, stop, notes] = args else {
        eprintln!("usage: tod-syncfault serve ROOT KEY_PEM CHAIN_PEM STOP NOTES [fixed]");
        return ExitCode::from(2);
    };
    let named = |path: &str| {
        let path = std::path::absolute(path).expect("a PEM file's path");
        Some(path.to_str().expect("a path in UTF-8").to_owned())
    };
    let references = References {
        key: named(key),
        chain: named(chain),
        anchor: std::env::var("SYNCFAULT_ANCHOR")
            .ok()
            .and_then(|path| named(&path)),
    };
    let program = std::env::var_os("SYNCFAULT_CLIENT").map(PathBuf::from);
    let program = program.unwrap_or_else(|| std::env::current_exe().expect("this program's path"));
    let (stop, notes) = (PathBuf::from(stop), PathBuf::from(notes));
    let waits = Arc::new(AtomicUsize::new(0));
    let (counted, lines) = (Arc::clone(&waits), notes.clone());
    let stops: Stops = Arc::new(move |seen| match seen {
        Stop::Stepped(stepped) if !stepped.idle() => note(&lines, &format!("step\t{stepped:?}")),
        Stop::Stepped(_) => {}
        other => note(&lines, &format!("stop\t{other:?}")),
    });
    let count = notes.with_extension("waits");
    let (hold, held) = (notes.with_extension("hold"), notes.with_extension("held"));
    let world = PathBuf::from(root);
    let wait = Box::new(move |_period: Duration| {
        let seen = counted.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = fs::write(&count, seen.to_string());
        take_feed(&world);
        std::thread::sleep(Duration::from_millis(10));
        while hold.exists() {
            let _ = fs::write(&held, seen.to_string());
            take_feed(&world);
            std::thread::sleep(Duration::from_millis(2));
        }
        if stop.exists() {
            Woke::Done
        } else {
            Woke::Again
        }
    });
    let host = Host {
        store_clock: Arc::new(tod_store_sqlite::system_clock),
        wait,
        wake: Arc::new(|| {}),
        stops,
        fns,
        read_deadline: READ_DEADLINE,
        read_wait: Box::new(tod_reference_reader::Ended::within),
    };
    let words: Vec<OsString> = LINE.iter().map(OsString::from).collect();
    let status = entry(words, &PathBuf::from(root), host, references, &program);
    note(&notes, &format!("end\t{status}"));
    ExitCode::from(status)
}

/// `client` emulates the platform client: it prints the file that `--name` names as the `Value` of a
/// `SecureString` parameter. `SYNCFAULT_CLIENT_HOLD` is a count of bytes of anonymous memory that `client`
/// allocates before replying. `client` writes one byte at each 4096-byte interval, starting at offset 0.
pub fn client(args: &[&str]) -> ExitCode {
    let named = args.iter().position(|word| *word == "--name");
    let Some(path) = named.and_then(|at| args.get(at + 1)) else {
        return ExitCode::from(2);
    };
    let held = std::env::var("SYNCFAULT_CLIENT_HOLD").ok();
    let mut held = vec![0_u8; held.and_then(|text| text.parse().ok()).unwrap_or(0)];
    held.iter_mut().step_by(4096).for_each(|byte| *byte = 1);
    let Ok(text) = fs::read_to_string(path) else {
        return ExitCode::FAILURE;
    };
    let mut value = String::new();
    for letter in text.chars() {
        match letter {
            '"' => value.push_str("\\\""),
            '\\' => value.push_str("\\\\"),
            '\n' => value.push_str("\\n"),
            other if other.is_control() => value.push_str(&format!("\\u{:04x}", u32::from(other))),
            other => value.push(other),
        }
    }
    println!(r#"{{"Parameter":{{"Type":"SecureString","Value":"{value}"}}}}"#);
    ExitCode::from(u8::from(held.iter().step_by(4096).any(|byte| *byte != 1)))
}

/// `feed` uses each input ID as the delivery key for one arrival.
pub fn feed(args: &[&str]) -> ExitCode {
    let [root, ids @ ..] = args else {
        eprintln!("usage: [SYNCFAULT_FEED_BODY=BYTES] tod-syncfault feed ROOT ID ...");
        return ExitCode::from(2);
    };
    let layout = Layout::new(&PathBuf::from(root)).expect("the root's layout");
    let length = std::env::var("SYNCFAULT_FEED_BODY").ok();
    let body = "b".repeat(length.and_then(|text| text.parse().ok()).unwrap_or(1));
    let dir = layout.data().join(SPOOL);
    let held = fs::File::open(&dir)
        .is_ok_and(|dir| matches!(dir.try_lock_shared(), Err(fs::TryLockError::WouldBlock)));
    let (lines, failed) = if held {
        through_the_owner(Path::new(root), ids, &body)
    } else {
        match IntakeSpool::open(&dir) {
            Ok(spool) => appended(&spool, ids, &body),
            Err(error) => (format!("FEED\topen\tERR\t{error}\n"), true),
        }
    };
    print!("{lines}");
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn appended(spool: &IntakeSpool, ids: &[&str], body: &str) -> (String, bool) {
    let mut lines = String::new();
    let mut failed = false;
    for id in ids {
        let envelope = format!(
            r#"{{"v":1,"feed":"mail","port":"p","source":"s","id":"{id}","at":1,"body":"{body}"}}"#
        );
        let key = DeliveryKey::new(id).expect("a delivery key");
        let kind = EventKind::new("feed.mail").expect("an event kind");
        let arrival = Arrival::new(key, kind, Vec::new(), envelope.into_bytes());
        match spool.append(&source(), &arrival) {
            Ok(position) => lines.push_str(&format!("FEED\t{id}\tOK\t{position:?}\n")),
            Err(error) => {
                failed = true;
                lines.push_str(&format!("FEED\t{id}\tERR\t{error:?}\n"));
            }
        }
    }
    (lines, failed)
}

fn request(root: &Path) -> PathBuf {
    root.with_extension("feed")
}

fn answer(root: &Path) -> PathBuf {
    root.with_extension("fed")
}

/// `through_the_owner` writes the body and the ids to `ROOT.feed` and waits up to 60 seconds for the lines
/// that the process running `serve` over `root` writes to `ROOT.fed`.
fn through_the_owner(root: &Path, ids: &[&str], body: &str) -> (String, bool) {
    let (request, answer) = (request(root), answer(root));
    let _ = fs::remove_file(&answer);
    let staged = request.with_extension("feed-staged");
    let text = format!("{body}\n{}\n", ids.join("\n"));
    let asked = fs::write(&staged, text).and_then(|()| fs::rename(&staged, &request));
    if let Err(error) = asked {
        return (format!("FEED\task\tERR\t{error}\n"), true);
    }
    let began = std::time::Instant::now();
    while began.elapsed() < Duration::from_secs(60) {
        if let Ok(lines) = fs::read_to_string(&answer) {
            let failed = lines.contains("\tERR\t");
            return (lines, failed);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    (
        "FEED\tanswer\tERR\tno answer inside 60 seconds\n".to_owned(),
        true,
    )
}

/// `take_feed` appends the arrivals that `ROOT.feed` names through a handle of this process and writes one
/// line for each to `ROOT.fed`.
fn take_feed(root: &Path) {
    let request = request(root);
    let Ok(text) = fs::read_to_string(&request) else {
        return;
    };
    let mut asked = text.lines();
    let body = asked.next().unwrap_or("b");
    let ids: Vec<&str> = asked.collect();
    let spool = Layout::new(root)
        .map_err(|error| format!("{error:?}"))
        .and_then(|layout| {
            IntakeSpool::open(&layout.data().join(SPOOL)).map_err(|error| error.to_string())
        });
    let (lines, _) = match spool {
        Ok(spool) => appended(&spool, &ids, body),
        Err(error) => (format!("FEED\topen\tERR\t{error}\n"), true),
    };
    let staged = answer(root).with_extension("fed-staged");
    let _ = fs::remove_file(&request);
    let _ = fs::write(&staged, lines).and_then(|()| fs::rename(&staged, answer(root)));
}
