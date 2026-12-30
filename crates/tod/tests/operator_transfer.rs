//! The shell script selects one role per invocation through `TOD_TRANSFER_ROLE`.
#![cfg(all(
    target_os = "linux",
    feature = "agent",
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file",
    feature = "listener-https"
))]

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, exit};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use tod::link::stream::events;
use tod::serve::Host;
use tod::serve::agent::Names;
use tod::serve::host::HostFns;
use tod::serve::run::{Wait, Wake, Woke};
use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{Record, RecordKind};

use agent::Act;

#[path = "link/agent.rs"]
#[allow(dead_code, reason = "the made agent takes a part of the fixture")]
mod agent;
#[path = "service/support.rs"]
mod support;

const ROLE: &str = "TOD_TRANSFER_ROLE";
const SIDE: &str = "TOD_TRANSFER_SIDE";
const PORT: &str = "TOD_TRANSFER_PORT";
const MODE: &str = "TOD_TRANSFER_MODE";
const BODIES: &str = "TOD_TRANSFER_BODIES";
const ACKS: &str = "TOD_TRANSFER_ACKS";
const LOSE: &str = "TOD_TRANSFER_LOSE";
const DATA: &str = "TOD_TRANSFER_DATA";
const VARIABLE: &str = "TOD_SESSION_TEST_NO_UNIT";
const PART: &str = "part";
const TOD: &str = env!("CARGO_BIN_EXE_tod");
const MODEL: &str = "case.model-1";
const CAP: u64 = 9_000_000_000;
const PRICE_IN: u64 = 3;
const PRICE_OUT: u64 = 7;
const UNITS: u64 = 100_000_000;
const REGION_UNITS: &str = "TOD_TRANSFER_UNITS";
const SPEND_CAP: &str = "TOD_TRANSFER_CAP";
const WORD: &str = "TOD_TRANSFER_WORD";
const TASK: &str = "TOD_TRANSFER_TASK";
const PACE: &str = "TOD_TRANSFER_PACE_MS";
const PROJECTS: &str = "TOD_TRANSFER_PROJECTS";
const INTAKE_PATH: &str = "TOD_TRANSFER_PATH";
const UNIT: &str = "TOD_TRANSFER_UNIT";
const WRAP: &str = "TOD_TRANSFER_WRAP";
const QUERY: &str = "TOD_TRANSFER_QUERY";
const CALLS: usize = 2;
const ANSWER: &str = r#"{"content":[{"type":"text","text":"ok"}],"stop_reason":"end_turn","usage":{"input_tokens":2,"output_tokens":5}}"#;
const ASKED: &str = r#"{"model":"other","max_tokens":9000,"stream":true,"messages":[{"role":"user","content":"one"}]}"#;

/// `become_tod` strips the unit options because the peer returns `Ended::UnitInTest` when a test supplies a unit.
extern "C" fn become_tod() {
    let mut words: Vec<OsString> = std::env::args_os().skip(1).collect();
    let arm = [words.first(), words.get(3)];
    if arm == [Some(&"peer".into()), Some(&"--inputs".into())] {
        if std::env::var_os(VARIABLE).is_some_and(|value| value == "1") {
            strip_unit(&mut words);
            let _ = Command::new(TOD).args(words).exec();
        } else if std::env::var_os(UNIT).is_some() {
            let _ = Command::new(TOD).args(words).env_remove(UNIT).exec();
        }
        exit(1);
    }
}

fn strip_unit(words: &mut Vec<OsString>) {
    let unit = ["--wrap", "--hide", "--cover", "--show"].map(OsString::from);
    while words.len() > 6 && unit.contains(&words[5]) {
        words.drain(5..7);
    }
}

#[used]
// SAFETY: the loader calls `become_tod` once before `main` through `.init_array`; it uses the C ABI and ignores the
// loader's arguments.
#[unsafe(link_section = ".init_array")]
static BECOME_TOD: extern "C" fn() = become_tod;

#[test]
fn part() {
    agent::play();
}

#[test]
fn role() {
    let Ok(role) = std::env::var(ROLE) else {
        return;
    };
    let side = PathBuf::from(std::env::var_os(SIDE).unwrap_or_default());
    let code = match role.as_str() {
        "make" => make(&side),
        "serve" => serve(&side),
        "send" => send(&side),
        "health" => shown(&side, "/v1/health"),
        "reports" => shown(&side, &reports_path()),
        "word" => word(&side),
        "rows" => rows(),
        _ => 2,
    };
    let _ = std::io::stdout().flush();
    exit(code);
}

fn put(side: &Path, name: &str, text: &str) {
    let new = side.join(format!("{name}.new"));
    fs::write(&new, text).expect("a file of the side");
    fs::rename(new, side.join(name)).expect("a file of the side takes its name");
}

fn runs(path: &Path) {
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).expect("the script runs");
}

fn unhex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.bytes().collect();
    let byte = |pair: &[u8]| {
        let pair = std::str::from_utf8(pair).expect("two hexadecimal digits");
        u8::from_str_radix(pair, 16).expect("a byte")
    };
    digits.chunks(2).map(byte).collect()
}

fn stored_keys(side: &Path) -> support::Keys {
    let text = fs::read_to_string(side.join("keys.json")).expect("the side's keys");
    let read: serde_json::Value = serde_json::from_str(&text).expect("the keys' document");
    let member = |name: &str| read[name].as_str().expect("a text member").to_owned();
    support::Keys {
        key_pem: member("key_pem"),
        chain_pem: member("chain_pem"),
        authority: unhex(&member("authority")).into(),
        front_key_pem: member("front_key_pem"),
        front_pem: member("front_pem"),
    }
}

fn make(side: &Path) -> i32 {
    let text = side.to_str().expect("a UTF-8 side path");
    let plain = !text.contains(['\'', '"', '$', '`', '\\', ' ', '%']);
    assert!(plain, "the side's path quotes plainly: {text}");
    let keys = support::keys();
    let stored = serde_json::json!({
        "key_pem": keys.key_pem,
        "chain_pem": keys.chain_pem,
        "authority": support::hex(keys.authority.as_ref()),
        "front_key_pem": keys.front_key_pem,
        "front_pem": keys.front_pem,
    });
    put(side, "keys.json", &stored.to_string());
    let names = support::references();
    let answers = [
        (names.key, "SecureString", &keys.key_pem),
        (names.chain, "String", &keys.chain_pem),
        (names.anchor, "String", &keys.front_pem),
    ];
    for (name, kind, pem) in answers {
        let name = name.expect("a reference's name");
        put(side, &format!("answer-{name}"), &support::answer(kind, pem));
    }
    let client = format!(
        "#!/bin/sh\ndir='{text}'\n\
         if [ \"$1\" = bedrock-runtime ]; then\n\
         printf '%s\\n' \"$*\" >> \"$dir/model-calls\"\n\
         /bin/cat >> \"$dir/model-bodies\"\n\
         printf '%s' '{ANSWER}'\n\
         exit 0\nfi\n\
         for name; do :; done\n\
         printf '%s %s\\n' \"$$\" \"$name\" >> \"$dir/calls\"\n\
         exec /bin/cat \"$dir/answer-$name\"\n"
    );
    put(side, "client", &client);
    runs(&side.join("client"));
    let post = Act::Post {
        body: ASKED.to_owned(),
        answer: events(ANSWER.as_bytes()).expect("the answer's stream"),
    };
    let report = r#"{"act":"new","cause":"a guess"}"#.to_owned();
    let mut acts = vec![post; CALLS];
    acts.extend([Act::Result(report), Act::End("end_turn".to_owned())]);
    let mut words = agent::words(PART, Path::new("/dev/null"), &acts);
    let port = words.pop().expect("the port's word");
    let quoted = words.iter().map(|word| {
        let word = word.to_str().expect("a UTF-8 word");
        format!("'{}' ", word.replace('\'', r"'\''"))
    });
    let script = format!("exec {}\"$1\"\n", quoted.collect::<String>());
    put(side, "program", &script);
    let port = port.to_str().expect("a UTF-8 word");
    put(
        side,
        "agent-words",
        &format!("/bin/sh {text}/program {port}"),
    );
    println!("made {text}");
    0
}

fn configured(side: &Path) -> Names {
    let text = |text: String| Some(OsString::from(text));
    let words = fs::read_to_string(side.join("agent-words")).expect("the agent's words");
    [
        text(words),
        text(agent::pairs().join(" ")),
        text(std::env::var(WRAP).unwrap_or_else(|_| "/usr/bin/wrap --user".to_owned())),
        text(MODEL.to_owned()),
        text(std::env::var(SPEND_CAP).unwrap_or_else(|_| CAP.to_string())),
        text("region-b region-a".to_owned()),
        text(std::env::var(REGION_UNITS).unwrap_or_else(|_| UNITS.to_string())),
        text(PRICE_IN.to_string()),
        text(PRICE_OUT.to_string()),
        std::env::var_os(PROJECTS),
    ]
}

fn address() -> SocketAddr {
    let port = std::env::var(PORT).expect("the script names the port");
    SocketAddr::from(([127, 0, 0, 1], port.parse::<u16>().expect("a port")))
}

fn close_inherited() {
    for fd in tod::descriptors::inherited().expect("the descriptor table reads") {
        let fd = i32::try_from(fd).expect("a descriptor");
        // SAFETY: `F_SETFD` takes one integer and touches no memory of this process.
        let set = unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
        assert_eq!(set, 0, "the flags of descriptor {fd} are set");
    }
}

fn serve(side: &Path) -> i32 {
    let root = std::env::current_dir().expect("the working directory");
    let (waker, woken) = mpsc::channel::<()>();
    let wake: Wake = Arc::new(move || {
        let _ = waker.send(());
    });
    let wait: Wait = Box::new(move |period| {
        let _ = woken.recv_timeout(period);
        while woken.try_recv().is_ok() {}
        Woke::Again
    });
    let wake_at_stop = wake.clone();
    let caught = tod_host_os::signals::on_stop(move || wake_at_stop());
    let in_unit = std::env::var_os(UNIT).is_some();
    let host = Host {
        store_clock: tod::load::host_clock(),
        wait,
        wake,
        stop_asked: Arc::new(caught.expect("the stop signals are caught")),
        stops: support::no_stops(),
        on_launch: Arc::new(move |launch| {
            if in_unit {
                launch.env(UNIT, "1")
            } else {
                launch.env(VARIABLE, "1")
            }
        }),
        fns: HostFns::system(),
        read_deadline: tod::serve::READ_DEADLINE,
        read_wait: Box::new(tod_reference_reader::Ended::within),
    };
    let port = std::env::var(PORT).expect("the script names the port");
    let line = support::LINE.map(|word| if word == "0" { port.as_str() } else { word });
    let names = if std::env::var(MODE).is_ok_and(|mode| mode == "configured") {
        configured(side)
    } else {
        Names::default()
    };
    close_inherited();
    let (words, references) = (support::words(&line), support::references());
    let status = tod::serve::entry(words, &root, host, references, &side.join("client"), names);
    i32::from(status)
}

fn send(side: &Path) -> i32 {
    let (config, at) = (support::client(&stored_keys(side), true), address());
    let bodies = std::env::var_os(BODIES).expect("the script names the bodies' file");
    let bodies = fs::read_to_string(bodies).expect("the bodies' file");
    let lose = std::env::var(LOSE).unwrap_or_default();
    let lose: Vec<&str> = lose.split(',').filter(|id| !id.is_empty()).collect();
    let pace = std::env::var(PACE).ok().and_then(|pace| pace.parse().ok());
    let pace = Duration::from_millis(pace.unwrap_or(0));
    let mut acks = std::env::var_os(ACKS).map(|path| {
        let file = fs::File::options().create(true).append(true).open(path);
        file.expect("the file of acknowledged ids")
    });
    let path = std::env::var(INTAKE_PATH).unwrap_or_else(|_| "/v1/intake".to_owned());
    let (mut taken, mut unread, mut other) = (0, 0, 0);
    for body in bodies.lines().filter(|line| !line.is_empty()) {
        let read: serde_json::Value = serde_json::from_str(body).expect("one JSON document");
        let id = read["id"].as_str().expect("a body's id");
        let request = support::post(&path, body.as_bytes());
        let hash = tod_core::records::ContentHash::of(body.as_bytes());
        let hash = support::hex(hash.as_bytes());
        if lose.contains(&id) {
            let mut stream = support::shaken(at, &config);
            let written = stream.write_all(&request).and_then(|()| stream.flush());
            written.expect("the request is written");
            std::thread::sleep(Duration::from_millis(300));
            drop(stream);
            unread += 1;
            println!("sent {id} answer=unread");
            continue;
        }
        let from = std::time::Instant::now();
        let clock = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let at_ms = clock.map_or(0, |since| since.as_millis());
        println!("sending {id} at_ms={at_ms}");
        let answer = support::exchange(at, &config, &request);
        let took = from.elapsed().as_millis();
        let whole = answer.windows(4).any(|window| window == b"\r\n\r\n");
        let status = if whole {
            support::parts(&answer).0
        } else {
            "none".to_owned()
        };
        println!("sent {id} answer={status} ms={took}");
        if status == "HTTP/1.1 202 Accepted" {
            taken += 1;
            if let Some(acks) = acks.as_mut() {
                writeln!(acks, "{id} {hash}").expect("an acknowledged id is recorded");
            }
        } else {
            other += 1;
        }
        std::thread::sleep(pace);
    }
    println!("sender: acknowledged={taken} unread={unread} other={other}");
    0
}

fn reports_path() -> String {
    match std::env::var(QUERY) {
        Ok(query) if !query.is_empty() => format!("/v1/reports?{query}"),
        _ => "/v1/reports".to_owned(),
    }
}

fn shown(side: &Path, path: &str) -> i32 {
    let config = support::client(&stored_keys(side), true);
    let asked = String::from_utf8(support::admitted()).expect("a request");
    let asked = asked.replace("/v1/health", path);
    let answer = support::exchange(address(), &config, asked.as_bytes());
    let (status, _, body) = support::parts(&answer);
    println!("{status}");
    println!("{}", String::from_utf8_lossy(&body));
    i32::from(status != "HTTP/1.1 200 OK")
}

fn word(side: &Path) -> i32 {
    let config = support::client(&stored_keys(side), true);
    let command = std::env::var(WORD).expect("the script names the word");
    let mut asked = serde_json::json!({"v": 1, "command": command});
    if let Ok(task) = std::env::var(TASK) {
        asked["task"] = task.into();
    }
    let request = support::post("/v1/operator", asked.to_string().as_bytes());
    let answer = support::exchange(address(), &config, &request);
    let (status, _, body) = support::parts(&answer);
    if status != "HTTP/1.1 200 OK" {
        println!("{status}");
        println!("{}", String::from_utf8_lossy(&body));
        return 3;
    }
    let ran: serde_json::Value = serde_json::from_slice(&body).expect("one JSON document");
    println!("exit={}", ran["exit"]);
    for stream in ["out", "err"] {
        for line in ran[stream].as_array().into_iter().flatten() {
            println!("{stream}: {}", line.as_str().unwrap_or_default());
        }
    }
    i32::from(ran["exit"] != 0)
}

fn rows() -> i32 {
    let data = PathBuf::from(std::env::var_os(DATA).expect("the script names the data directory"));
    let opened = stores::open_on(&data, tod::load::host_clock()).expect("the stores open");
    let tasks = support::tasks(&opened.records);
    let dash = || "-".to_owned();
    for event in support::events(&opened.records) {
        let task = tasks.iter().find(|task| Some(task.id) == event.task);
        println!(
            "event source={} key={} status={:?} task={} state={} scope={} hash={}",
            event.delivery_id.source().as_str(),
            event.delivery_id.key().as_str(),
            event.status,
            task.map_or_else(dash, |task| task.id.to_string()),
            task.map_or_else(dash, |task| format!("{:?}", task.state)),
            event.scope,
            support::hex(event.payload_hash.as_bytes()),
        );
    }
    for task in &tasks {
        println!(
            "task id={} state={:?} scope={} grants={} count={} expires_ms={}",
            task.id,
            task.state,
            task.scope,
            task.fencing_token.get(),
            task.grants_since_step,
            task.lease_expires_at
                .map_or_else(dash, |at| at.as_millis().to_string())
        );
    }
    for record in support::rows(&opened.records, RecordKind::Spend) {
        if let Record::Spend(spend) = record {
            println!(
                "spend scope={} settled={} holds={}",
                spend.scope,
                spend.settled.billionths(),
                spend.holds.len()
            );
            for hold in &spend.holds {
                println!(
                    "hold scope={} amount={} reserved_at_ms={} call={:?}",
                    spend.scope,
                    hold.amount.billionths(),
                    hold.reserved_at.as_millis(),
                    hold.call,
                );
            }
        }
    }
    for record in support::rows(&opened.records, RecordKind::Operation) {
        if let Record::Operation(operation) = record {
            let receipt = operation.receipt.as_ref();
            println!(
                "operation task={} state={:?} receipt={}",
                operation.task,
                operation.state,
                receipt.map_or_else(dash, |receipt| receipt.as_str().to_owned()),
            );
        }
    }
    for record in support::rows(&opened.records, RecordKind::TraceEntry) {
        if let Record::TraceEntry(entry) = record {
            println!(
                "trace task={} run={:?} kind={:?} cost={} outcome={:?} component={:?} created_at_ms={}",
                entry.task,
                entry.run,
                entry.kind,
                entry.cost.billionths(),
                entry.outcome,
                entry.component,
                entry.created_at.as_millis(),
            );
        }
    }
    for record in support::rows(&opened.records, RecordKind::Scope) {
        if let Record::Scope(scope) = record {
            println!(
                "scope id={} parent={} cap={}",
                scope.id,
                scope.parent.map_or_else(dash, |parent| parent.to_string()),
                scope.budget.cap().billionths()
            );
        }
    }
    for record in support::rows(&opened.records, RecordKind::Note) {
        if let Record::Note(note) = record {
            let body = opened.blobs.get(note.compartment, &note.body);
            let text = body
                .ok()
                .flatten()
                .map_or_else(dash, |bytes| String::from_utf8_lossy(&bytes).into_owned());
            println!(
                "note id={:?} scope={} created_at_ms={} text={text}",
                note.id,
                note.scope,
                note.created_at.as_millis()
            );
        }
    }
    0
}
