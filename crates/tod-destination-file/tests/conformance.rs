//! The port suites over two handles of one file, the bytes of one line, and the file across `open`.

use std::fs::{self, File};
use std::path::{Path, PathBuf};

mod common;

use tod_core::records::{
    CompartmentId, ContentHash, DestinationId, EffectKind, Operation, OperationId, OperationState,
    ScopeId, Serves, TaskId, Timestamp,
};

const PAYLOADS: [&[u8]; 2] = [b"the first wording", b"another wording"];

fn file() -> DestinationId {
    DestinationId::new("file").expect("a valid destination")
}

/// One operation of a fixed scope and task, under the effect kind `kind`, carrying `payload`'s hash.
fn operation(kind: &str, payload: &[u8]) -> Operation {
    let at = Timestamp::from_millis(0);
    let mint = "time 0 lies inside the id range";
    let scope = ScopeId::mint(at, 1).expect(mint);
    let compartment = CompartmentId::of(scope);
    let task = TaskId::mint(at, 2).expect(mint);
    let kind = EffectKind::new(kind).expect("a valid label");
    let id = OperationId::derive(compartment, task, Serves::Goal, &kind, &file());
    let hash = ContentHash::of(payload);
    let mut operation = Operation::new(id, task, hash, file(), scope, compartment, at);
    operation.state = OperationState::Dispatched;
    operation
}

struct Scratch {
    dir: PathBuf,
    file: PathBuf,
}

impl Scratch {
    fn new(case: &str) -> Self {
        let dir = common::scratch_dir(Path::new(env!("CARGO_TARGET_TMPDIR")), case);
        let file = dir.join("destination.jsonl");
        File::create_new(&file)
            .unwrap_or_else(|error| panic!("make the new file {file:?}: {error}"));
        eprintln!("the case {case} uses the file {file:?}");
        Self { dir, file }
    }

    fn finish(self) {
        fs::remove_file(&self.file).expect("remove the case's file");
        fs::remove_dir(&self.dir).expect("remove the case's directory");
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    assert!(
        text.len().is_multiple_of(2),
        "an even count of hex digits: {text}"
    );
    let digits = text.as_bytes().chunks(2).map(|pair| {
        let pair = std::str::from_utf8(pair).expect("ASCII hex");
        assert!(
            pair.bytes()
                .all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f')),
            "lowercase hex: {text}"
        );
        u8::from_str_radix(pair, 16).expect("two hex digits")
    });
    digits.collect()
}

/// One line of the file, its hex decoded.
struct Line {
    key: String,
    destination: Vec<u8>,
    payload: Vec<u8>,
}

/// Line `n` of the file, counted from 0, parsed with `serde_json` and checked against the line's form: the line
/// the test builds from the parsed fields in their order equals the line's bytes, and the payload's hash and the
/// line's ordinal hold.
fn parse_line(n: usize, line: &str) -> Line {
    assert!(
        line.is_ascii() && !line.contains(' '),
        "ASCII with no space: {line}"
    );
    let value: serde_json::Value = serde_json::from_str(line).expect("a JSON line");
    let object = value.as_object().expect("a JSON object");
    let field = |name: &str| {
        object
            .get(name)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_else(|| panic!("{name} is text: {line}"))
            .to_owned()
    };
    let [key, destination, payload, payload_hash, receipt] =
        ["key", "destination", "payload", "payload_hash", "receipt"].map(field);
    let built = format!(
        concat!(
            r#"{{"key":"{}","destination":"{}","payload":"{}","#,
            r#""payload_hash":"{}","receipt":"{}"}}"#,
        ),
        key, destination, payload, payload_hash, receipt,
    );
    assert_eq!(line, built, "the five fields, each once, in their order");
    assert_eq!(unhex(&key).len(), 32, "the key is 64 hex digits");
    let payload = unhex(&payload);
    let want = tod_core::records::ContentHash::of(&payload);
    let hash = unhex(&payload_hash);
    assert_eq!(hash, want.as_bytes(), "the payload hash names the payload");
    assert_eq!(receipt, format!("line-{}", n + 1), "the line's ordinal");
    Line {
        key,
        destination: unhex(&destination),
        payload,
    }
}

/// Each line of the file, checked by `parse_line`, in a file that ends with a line end and holds no key twice.
fn lines(path: &Path) -> Vec<Line> {
    let text = fs::read_to_string(path).expect("read the destination file");
    assert!(
        text.is_empty() || text.ends_with('\n'),
        "the file ends with a line end"
    );
    let lines: Vec<Line> = text
        .split_terminator('\n')
        .enumerate()
        .map(|(n, line)| parse_line(n, line))
        .collect();
    let mut keys: Vec<&String> = lines.iter().map(|line| &line.key).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), lines.len(), "no key stands twice");
    lines
}

/// The payloads the file holds under `id`, each line of which names the destination text `file`.
fn held(path: &Path, id: OperationId) -> Vec<Vec<u8>> {
    let key = hex(id.as_bytes());
    let lines = lines(path).into_iter().filter(|line| line.key == key);
    let payload = |line: Line| {
        assert_eq!(line.destination, b"file", "the suites' destination text");
        line.payload
    };
    lines.map(payload).collect()
}

mod conformance {
    mod destination {
        use std::fs::{self, OpenOptions};
        use std::io::Write;
        use std::sync::{Arc, mpsc};
        use std::time::Duration;

        use tod_core::port_error::{PortError, PortErrorKind};
        use tod_core::ports::destination::{Destination, conformance, conformance_shared};
        use tod_core::records::{ContentHash, Operation, OperationId, Receipt};
        use tod_destination_file::{FileDestination, OpenError};

        use crate::{PAYLOADS, Scratch, file, held, lines, operation};

        fn open(scratch: &Scratch) -> FileDestination {
            FileDestination::open(&scratch.file).expect("open the destination file")
        }

        #[test]
        fn suites_over_two_handles_on_a_fresh_file_and_after_a_reopen() {
            let scratch = Scratch::new("suites");
            let observe = |id: OperationId| held(&scratch.file, id);
            let read = || fs::read(&scratch.file).expect("read the destination file");
            let mut first_round = Vec::new();
            for (round, run) in [(1, 1), (2, 3)] {
                let (one, two) = (open(&scratch), open(&scratch));
                if round == 1 {
                    assert!(
                        lines(&scratch.file).is_empty(),
                        "the suites start on an empty file"
                    );
                } else {
                    let bytes = read();
                    assert!(
                        bytes == first_round,
                        "the reopened handles start on the first round's {} bytes, and the file holds {}",
                        first_round.len(),
                        bytes.len()
                    );
                }
                conformance(&one, &file(), PAYLOADS, &observe, run);
                conformance_shared(&one, &two, &file(), PAYLOADS, &observe, run + 1);
                if round == 1 {
                    first_round = read();
                    assert!(
                        first_round.ends_with(b"\n"),
                        "the first round leaves complete lines"
                    );
                }
            }
            let bytes = read();
            assert!(
                bytes.len() > first_round.len() && bytes.starts_with(&first_round),
                "the second round's lines follow the first round's {} bytes, and the file holds {}",
                first_round.len(),
                bytes.len()
            );
            let held = lines(&scratch.file);
            assert!(!held.is_empty(), "the suites leave their lines");
            scratch.finish();
        }

        #[test]
        fn one_line_holds_these_bytes() {
            let scratch = Scratch::new("bytes");
            let destination = open(&scratch);
            let operation = operation("pinned", b"pin");
            let receipt = destination
                .deliver(&operation, b"pin")
                .expect("deliver answers");
            assert_eq!(receipt, Receipt::new("line-1").expect("a receipt"));
            let pinned = concat!(
                r#"{"key":"fa009dcd9dd3ecd273286bf25424713e67f532c5d6b0c7c1c459eccd4f3f29f6","#,
                r#""destination":"66696c65","payload":"70696e","#,
                r#""payload_hash":"6cc8677933df2f583de49ba1c77d836754fe84fe0d16d5d283fdd6bb89ae7d20","#,
                r#""receipt":"line-1"}"#,
                "\n",
            );
            assert_eq!(
                fs::read_to_string(&scratch.file).expect("read the file"),
                pinned
            );
            let [line] = &lines(&scratch.file)[..] else {
                panic!("one line");
            };
            assert_eq!(
                line.key,
                crate::hex(operation.id.as_bytes()),
                "the key is the operation id"
            );
            assert_eq!(line.destination, b"file", "the destination's text");
            assert_eq!(line.payload, b"pin", "the payload");
            scratch.finish();
        }

        #[test]
        fn open_fails_on_an_absent_path() {
            let scratch = Scratch::new("absent");
            let absent = scratch.dir.join("absent.jsonl");
            let error =
                FileDestination::open(&absent).expect_err("an absent path opens no destination");
            assert!(error.to_string().contains("could not be opened"), "{error}");
            let cause = std::error::Error::source(&error)
                .and_then(|cause| cause.downcast_ref::<std::io::Error>());
            assert!(
                matches!(&error, OpenError::Io(cause) if cause.kind() == std::io::ErrorKind::NotFound),
                "the cause is the absent path: {error:?}"
            );
            assert!(cause.is_some(), "source gives the cause");
            assert!(fs::symlink_metadata(&absent).is_err(), "open makes no file");
            scratch.finish();
        }

        #[test]
        fn lines_stand_across_open_and_a_held_key_appends_nothing() {
            let scratch = Scratch::new("reopen");
            let first = operation("first", PAYLOADS[0]);
            let second = operation("second", PAYLOADS[1]);
            let receipts = {
                let destination = open(&scratch);
                assert_eq!(
                    destination.lookup(&first),
                    Ok(None),
                    "an unsent key is absent"
                );
                let one = destination
                    .deliver(&first, PAYLOADS[0])
                    .expect("deliver answers");
                let two = destination
                    .deliver(&second, PAYLOADS[1])
                    .expect("deliver answers");
                [one, two]
            };
            let bytes = fs::read(&scratch.file).expect("read the file");
            let reopened = open(&scratch);
            assert_eq!(
                fs::read(&scratch.file).expect("read the file"),
                bytes,
                "open keeps the file's bytes"
            );
            for (operation, receipt) in [&first, &second].into_iter().zip(&receipts) {
                assert_eq!(
                    reopened.lookup(operation),
                    Ok(Some(receipt.clone())),
                    "a reopened handle finds the line"
                );
            }
            let mut reworded = first.clone();
            reworded.payload_hash = ContentHash::of(PAYLOADS[1]);
            let again = reopened.deliver(&reworded, PAYLOADS[1]);
            assert_eq!(
                again,
                Ok(receipts[0].clone()),
                "a held key returns the first line's receipt"
            );
            assert_eq!(
                fs::read(&scratch.file).expect("read the file"),
                bytes,
                "a held key appends nothing"
            );
            assert_eq!(
                held(&scratch.file, first.id),
                [PAYLOADS[0]],
                "the first line stands"
            );
            scratch.finish();
        }

        /// Runs `call` on a thread of its own and returns the channel its answer arrives on.
        fn on_thread<T: Send + 'static>(
            call: impl FnOnce() -> T + Send + 'static,
        ) -> mpsc::Receiver<T> {
            let (answer, answered) = mpsc::channel();
            std::thread::spawn(move || answer.send(call()));
            answered
        }

        /// The verb a thread of the lock case calls.
        #[derive(Clone, Copy)]
        enum Call {
            Deliver,
            Lookup,
        }

        /// A third open of the file takes its lock as another process would. Under a shared lock a `lookup` answers
        /// and a `deliver` is still waiting after the wait window; under an exclusive one a `deliver` and a `lookup`
        /// on another handle are still waiting, and once the lock is released the `deliver` finds the line appended
        /// under that lock and appends none of its own. Once every call has answered, the file's lock is free. The
        /// case observes waits on another holder's lock and a lock kept past an answer; whether a `deliver` keeps its
        /// own lock from its key check through its append is left to the racing rounds of `conformance_shared`, which
        /// see a gap by chance. A wait window shows a waiting call only where the call reached the file lock inside
        /// it, so a slow host can let a lock-free adapter pass; a correct adapter passes whenever each expected reply
        /// arrives within the 30 s answer bound.
        #[test]
        fn a_call_waits_for_a_conflicting_file_lock() {
            let scratch = Scratch::new("lock");
            let (one, two) = (Arc::new(open(&scratch)), Arc::new(open(&scratch)));
            let other = OpenOptions::new()
                .read(true)
                .append(true)
                .open(&scratch.file)
                .expect("a third open of the file");
            let (first, second) = (
                operation("shared", PAYLOADS[0]),
                operation("exclusive", PAYLOADS[0]),
            );
            let call = |destination: &Arc<FileDestination>, record: &Operation, verb: Call| {
                let (destination, record) = (destination.clone(), record.clone());
                on_thread(move || match verb {
                    Call::Deliver => destination.deliver(&record, PAYLOADS[0]).map(Some),
                    Call::Lookup => destination.lookup(&record),
                })
            };
            let (wait, answer) = (Duration::from_millis(300), Duration::from_secs(30));
            let waiting = Err(mpsc::RecvTimeoutError::Timeout);
            // The controller's own locks come at points where no call holds one, so a lock that a call kept
            // fails here rather than hanging the case.
            let free = "no call holds the file's lock";

            other.try_lock_shared().expect(free);
            let looked = call(&one, &first, Call::Lookup).recv_timeout(answer);
            assert_eq!(looked, Ok(Ok(None)), "a lookup shares the lock");
            let delivered = call(&one, &first, Call::Deliver);
            assert_eq!(
                delivered.recv_timeout(wait),
                waiting,
                "a deliver waits for a shared holder"
            );
            other.unlock().expect("the release");
            let line_1 = Receipt::new("line-1").expect("a receipt");
            assert_eq!(delivered.recv_timeout(answer), Ok(Ok(Some(line_1))));

            other.try_lock().expect(free);
            let delivered = call(&one, &second, Call::Deliver);
            assert_eq!(
                delivered.recv_timeout(wait),
                waiting,
                "a deliver waits for an exclusive holder"
            );
            // The lookup runs on the second handle, whose mutex no waiting deliver holds, so only the file
            // lock holds it back.
            let looked = call(&two, &second, Call::Lookup);
            assert_eq!(
                looked.recv_timeout(wait),
                waiting,
                "a lookup waits for an exclusive holder"
            );
            let line = line_by_hand(&crate::hex(second.id.as_bytes()), &second, 2) + "\n";
            (&other)
                .write_all(line.as_bytes())
                .expect("the line by hand");
            other.unlock().expect("the release");
            let line_2 = Receipt::new("line-2").expect("a receipt");
            assert_eq!(
                delivered.recv_timeout(answer),
                Ok(Ok(Some(line_2.clone()))),
                "the line appended under the lock"
            );
            assert_eq!(looked.recv_timeout(answer), Ok(Ok(Some(line_2))));
            assert_eq!(
                held(&scratch.file, second.id),
                [PAYLOADS[0]],
                "one line under the key"
            );
            assert_eq!(lines(&scratch.file).len(), 2, "two lines in all");
            other
                .try_lock()
                .expect("no call keeps the file's lock past its answer");
            other.unlock().expect("the release");
            scratch.finish();
        }

        /// Appends `bytes` to the file by hand, as an append that stopped part way would leave them.
        fn append_by_hand(scratch: &Scratch, bytes: &[u8]) {
            let mut file = OpenOptions::new()
                .append(true)
                .open(&scratch.file)
                .expect("an open for appending");
            file.write_all(bytes).expect("the bytes by hand");
        }

        /// The line of `operation` under the key digits `key` with the ordinal `n`, without its line end, as
        /// another writer of the file would write it.
        fn line_by_hand(key: &str, operation: &Operation, n: usize) -> String {
            format!(
                concat!(
                    r#"{{"key":"{}","destination":"{}","payload":"{}","#,
                    r#""payload_hash":"{}","receipt":"line-{}"}}"#,
                ),
                key,
                crate::hex(b"file"),
                crate::hex(PAYLOADS[0]),
                crate::hex(operation.payload_hash.as_bytes()),
                n,
            )
        }

        /// The answer with an error reduced to its kind.
        fn kind<T>(answer: Result<T, PortError>) -> Result<T, PortErrorKind> {
            answer.map_err(|error| error.kind())
        }

        /// `first`'s line is complete, and then a partial last line under `torn`'s full key prefix. A key on a
        /// complete line keeps its receipt from both verbs, also with other bytes; a `deliver` of any other key
        /// answers `Unavailable` and leaves the file's bytes; a `lookup` answers `Unavailable` for `torn`, whose
        /// write the partial line can be, and `None` for a key whose prefix the partial line already leaves.
        #[test]
        fn a_partial_last_line_holds_no_write_and_takes_no_line() {
            let scratch = Scratch::new("partial");
            let destination = open(&scratch);
            let first = operation("complete", PAYLOADS[0]);
            let mut reworded = first.clone();
            reworded.payload_hash = ContentHash::of(PAYLOADS[1]);
            let fresh = operation("fresh", PAYLOADS[0]);
            let line_1 = destination
                .deliver(&first, PAYLOADS[0])
                .expect("deliver answers");
            let torn = operation("torn", PAYLOADS[0]);
            let fragment = format!(r#"{{"key":"{}","destin"#, crate::hex(torn.id.as_bytes()));
            append_by_hand(&scratch, fragment.as_bytes());
            let bytes = fs::read(&scratch.file).expect("read the file");
            let reopened = open(&scratch);
            for handle in [&destination, &reopened] {
                assert_eq!(
                    handle.deliver(&reworded, PAYLOADS[1]),
                    Ok(line_1.clone()),
                    "a complete line keeps its receipt"
                );
                let held = Ok(Some(line_1.clone()));
                assert_eq!(handle.lookup(&first), held, "a complete line is found");
                assert_eq!(
                    kind(handle.deliver(&fresh, PAYLOADS[0])),
                    Err(PortErrorKind::Unavailable),
                    "a fresh key takes no line after a partial one"
                );
                assert_eq!(
                    handle.lookup(&fresh),
                    Ok(None),
                    "another key's partial line"
                );
                assert_eq!(
                    kind(handle.deliver(&torn, PAYLOADS[0])),
                    Err(PortErrorKind::Unavailable),
                    "a partial line under the key holds no write"
                );
                assert_eq!(
                    kind(handle.lookup(&torn)),
                    Err(PortErrorKind::Unavailable),
                    "a partial line under the key has an unknown outcome"
                );
                assert_eq!(
                    fs::read(&scratch.file).expect("read the file"),
                    bytes,
                    "the file keeps its bytes"
                );
            }
            scratch.finish();
        }

        /// A partial last line that stops inside the key's field: a key whose prefix the partial line can still
        /// become answers `Unavailable` from `lookup`, a key whose digits it already leaves answers `None`, and a
        /// key on an earlier complete line keeps its receipt. A partial line cut before any key digit can be any
        /// absent key's.
        #[test]
        fn a_partial_line_cut_inside_the_key_field_leaves_that_key_unknown() {
            let first = operation("complete", PAYLOADS[0]);
            let (torn, fresh) = (
                operation("torn", PAYLOADS[0]),
                operation("fresh", PAYLOADS[0]),
            );
            let torn_digits = crate::hex(torn.id.as_bytes());
            assert_ne!(
                torn_digits[..6],
                crate::hex(fresh.id.as_bytes())[..6],
                "the two keys part within six digits"
            );
            let cuts = [
                (format!(r#"{{"key":"{}"#, &torn_digits[..6]), Ok(None)),
                (r#"{"key":""#.to_owned(), Err(PortErrorKind::Unavailable)),
            ];
            for (cut, fresh_answer) in cuts {
                let scratch = Scratch::new("cut-key");
                let destination = open(&scratch);
                let line_1 = destination
                    .deliver(&first, PAYLOADS[0])
                    .expect("deliver answers");
                append_by_hand(&scratch, cut.as_bytes());
                let bytes = fs::read(&scratch.file).expect("read the file");
                assert_eq!(
                    destination.lookup(&first),
                    Ok(Some(line_1.clone())),
                    "{cut}: a complete line wins over the partial one"
                );
                assert_eq!(
                    destination.deliver(&first, PAYLOADS[0]),
                    Ok(line_1),
                    "{cut}: a complete line keeps its receipt"
                );
                assert_eq!(
                    kind(destination.lookup(&torn)),
                    Err(PortErrorKind::Unavailable),
                    "{cut}: a partial line cut inside the key's field"
                );
                assert_eq!(
                    kind(destination.lookup(&fresh)),
                    fresh_answer,
                    "{cut}: another key"
                );
                assert_eq!(
                    kind(destination.deliver(&torn, PAYLOADS[0])),
                    Err(PortErrorKind::Unavailable),
                    "{cut}: no line after a partial one"
                );
                assert_eq!(
                    fs::read(&scratch.file).expect("read the file"),
                    bytes,
                    "{cut}: the file keeps its bytes"
                );
                scratch.finish();
            }
        }

        /// A last line that is a whole line of the form above save its line end holds no write: its key takes no
        /// receipt, and a `lookup` of a key whose prefix it leaves answers `None`.
        #[test]
        fn a_last_line_with_no_line_end_holds_no_write() {
            let scratch = Scratch::new("no-line-end");
            let (whole, fresh) = (
                operation("whole", PAYLOADS[0]),
                operation("fresh", PAYLOADS[0]),
            );
            let line = line_by_hand(&crate::hex(whole.id.as_bytes()), &whole, 1);
            append_by_hand(&scratch, line.as_bytes());
            let bytes = fs::read(&scratch.file).expect("read the file");
            let destination = open(&scratch);
            assert_eq!(
                kind(destination.lookup(&whole)),
                Err(PortErrorKind::Unavailable),
                "a line with no line end has an unknown outcome"
            );
            assert_eq!(
                kind(destination.deliver(&whole, PAYLOADS[0])),
                Err(PortErrorKind::Unavailable),
                "its key takes no receipt"
            );
            assert_eq!(destination.lookup(&fresh), Ok(None), "another key");
            assert_eq!(
                fs::read(&scratch.file).expect("read the file"),
                bytes,
                "the file keeps its bytes"
            );
            scratch.finish();
        }

        /// A line whose key differs from an operation's id in its last hex digit alone is another key's: the
        /// operation's `lookup` answers `None`, and its `deliver` appends a line of its own, which both verbs
        /// then find.
        #[test]
        fn a_key_that_differs_in_its_last_digit_is_another_key() {
            let scratch = Scratch::new("near-key");
            let operation = operation("near", PAYLOADS[0]);
            let key = crate::hex(operation.id.as_bytes());
            let last = if key.ends_with('0') { '1' } else { '0' };
            let near = format!("{}{last}", &key[..63]);
            let line = line_by_hand(&near, &operation, 1) + "\n";
            append_by_hand(&scratch, line.as_bytes());
            let destination = open(&scratch);
            assert_eq!(
                destination.lookup(&operation),
                Ok(None),
                "a key that differs in its last digit holds no write of this one"
            );
            let line_2 = Receipt::new("line-2").expect("a receipt");
            assert_eq!(
                destination.deliver(&operation, PAYLOADS[0]),
                Ok(line_2.clone()),
                "the key takes a line of its own"
            );
            assert_eq!(destination.lookup(&operation), Ok(Some(line_2.clone())));
            assert_eq!(
                destination.deliver(&operation, PAYLOADS[0]),
                Ok(line_2),
                "the key's own line is found"
            );
            let keys: Vec<String> = lines(&scratch.file)
                .into_iter()
                .map(|line| line.key)
                .collect();
            assert_eq!(keys, [near, key], "one line for each of the two keys");
            scratch.finish();
        }

        /// On Linux `/proc/self/mem` is a regular file that opens for reading and appending and takes the file
        /// lock, but reading at offset 0 fails because address 0 is unmapped.
        #[cfg(target_os = "linux")]
        #[test]
        fn a_failed_read_is_unavailable_from_both_verbs() {
            let unreadable = std::path::Path::new("/proc/self/mem");
            let destination = FileDestination::open(unreadable).expect(
                "the case needs this host to open /proc/self/mem for reading and appending",
            );
            let operation = operation("unread", PAYLOADS[0]);
            let lookup = destination.lookup(&operation).expect_err("lookup fails");
            let deliver = destination
                .deliver(&operation, PAYLOADS[0])
                .expect_err("deliver fails");
            for (verb, error) in [("lookup", lookup), ("deliver", deliver)] {
                assert_eq!(error.kind(), PortErrorKind::Unavailable, "{verb}: {error}");
                assert!(
                    error
                        .detail()
                        .starts_with("the destination file's read failed:"),
                    "{verb}: {error}"
                );
            }
        }

        /// `/proc/thread-self/comm` supports locking, exposes the thread name as one line, and reports a successful
        /// write before `sync_data` fails.
        #[cfg(target_os = "linux")]
        #[test]
        fn a_failed_sync_of_an_appended_line_is_an_unknown_outcome() {
            let unsynced = std::path::Path::new("/proc/thread-self/comm");
            let destination = FileDestination::open(unsynced).expect(
                "the case needs this host to open /proc/thread-self/comm for reading and appending",
            );
            let name = fs::read(unsynced).expect("read the thread's name");
            let operation = operation("unsynced", PAYLOADS[0]);
            assert_eq!(
                destination.lookup(&operation),
                Ok(None),
                "the file holds no line of the key"
            );
            assert_eq!(
                kind(destination.deliver(&operation, PAYLOADS[0])),
                Err(PortErrorKind::OutcomeUnknown),
                "a deliver whose line was accepted and whose sync failed"
            );
            assert_ne!(
                fs::read(unsynced).expect("read the thread's name"),
                name,
                "the file accepted the line's bytes"
            );
            let mut comm = OpenOptions::new()
                .write(true)
                .open(unsynced)
                .expect("the case needs this host to open /proc/thread-self/comm for writing");
            comm.write_all(&name).expect("put the thread's name back");
        }

        /// `open` checks the target's file type before opening it and rejects directories.
        #[test]
        fn open_takes_a_regular_file_alone() {
            let scratch = Scratch::new("regular");
            let refused = |path: &std::path::Path| {
                let error = FileDestination::open(path).expect_err("no destination over this path");
                assert!(
                    matches!(error, OpenError::NotRegularFile),
                    "{path:?}: {error:?}"
                );
            };
            // Opened for appending, a directory fails the open itself; its refusal by type shows that the type
            // is read before the open.
            refused(&scratch.dir);
            #[cfg(unix)]
            {
                refused(std::path::Path::new("/dev/null"));
                let link = scratch.dir.join("link.jsonl");
                std::os::unix::fs::symlink(&scratch.file, &link).expect("a link to the file");
                assert!(
                    FileDestination::open(&link).is_ok(),
                    "a link to a regular file opens"
                );
                fs::remove_file(&link).expect("remove the case's link");
            }
            scratch.finish();
        }
    }
}

/// DR-9: the hooked form under the port's two suites, its closure's count, its record's order, the lock it
/// leaves free for its closure, and an armed write.
mod hooked {
    use std::fs::{self, File, OpenOptions};
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::{Arc, Mutex, PoisonError};

    use tod_core::port_error::PortErrorKind;
    use tod_core::ports::destination::{Destination, conformance, conformance_shared};
    use tod_core::records::{ContentHash, Operation, OperationId, Receipt};
    use tod_destination_file::{Accepted, Call, FileDestination, HookedDestination};

    use crate::{PAYLOADS, Scratch, file, held, lines};

    fn operation(kind: &str) -> Operation {
        crate::operation(kind, PAYLOADS[0])
    }

    fn counted(path: &Path) -> (HookedDestination, Receiver<OperationId>) {
        let (counter, runs) = mpsc::channel();
        let accepted: Accepted = Box::new(move |op, _, _| {
            counter.send(op.id).expect("the case collects the keys");
        });
        let hooked = HookedDestination::open(path, accepted).expect("open the hooked form");
        (hooked, runs)
    }

    fn synced(calls: &[Call]) -> usize {
        let synced = calls.iter().filter(|call| matches!(call, Call::Synced(_)));
        synced.count()
    }

    #[test]
    fn the_hooked_form_passes_both_suites_and_runs_its_closure_once_for_each_new_key() {
        let scratch = Scratch::new("hooked-suites");
        let observe = |id: OperationId| held(&scratch.file, id);
        let ((one, ones), (two, twos)) = (counted(&scratch.file), counted(&scratch.file));
        conformance(&one, &file(), PAYLOADS, &observe, 11);
        conformance_shared(&one, &two, &file(), PAYLOADS, &observe, 12);
        let mut keys = Vec::new();
        for (hooked, runs) in [(&one, ones), (&two, twos)] {
            let calls = hooked.calls();
            let ids: Vec<_> = runs
                .try_iter()
                .map(|id| crate::hex(id.as_bytes()))
                .collect();
            assert_eq!(synced(&calls), ids.len());
            keys.extend(ids);
            let delivers = calls.iter().filter(|call| matches!(call, Call::Deliver(_)));
            assert!(delivers.count() > synced(&calls), "the suites repeat keys");
        }
        let mut expected: Vec<_> = lines(&scratch.file)
            .into_iter()
            .map(|line| line.key)
            .collect();
        keys.sort_unstable();
        expected.sort_unstable();
        assert_eq!(keys, expected, "one closure run for each key on disk");
        scratch.finish();
    }

    #[test]
    fn the_closure_runs_once_for_a_new_key_and_never_for_a_repeat() {
        let scratch = Scratch::new("hooked-count");
        let ((one, ones), (two, twos)) = (counted(&scratch.file), counted(&scratch.file));
        let (first, second) = (operation("first"), operation("second"));
        assert_eq!(one.lookup(&first), Ok(None));
        let line_1 = one.deliver(&first, PAYLOADS[0]).expect("deliver answers");
        assert_eq!(ones.try_recv(), Ok(first.id));
        let mut reworded = first.clone();
        reworded.payload_hash = ContentHash::of(PAYLOADS[1]);
        assert_eq!(one.deliver(&reworded, PAYLOADS[1]), Ok(line_1.clone()));
        let held_line = line_1.clone();
        assert_eq!(two.deliver(&first, PAYLOADS[0]), Ok(line_1));
        assert_eq!(ones.try_iter().chain(twos.try_iter()).count(), 0);
        let line_2 = two.deliver(&second, PAYLOADS[0]).expect("deliver answers");
        assert_eq!(twos.try_recv(), Ok(second.id));
        assert_eq!(twos.try_iter().count(), 0, "one run for the new key");
        let (id, other) = (first.id, second.id);
        assert_eq!(
            one.calls(),
            [
                Call::Lookup(id),
                Call::Deliver(id),
                Call::Synced(id),
                Call::Deliver(id)
            ],
        );
        let two_calls = [Call::Deliver(id), Call::Deliver(other), Call::Synced(other)];
        assert_eq!(two.calls(), two_calls);
        assert_eq!(one.lookup(&second), Ok(Some(line_2)));
        assert_eq!(lines(&scratch.file).len(), 2);
        assert_eq!(one.deliver(&first, PAYLOADS[1]), Ok(held_line));
        assert_eq!(ones.try_iter().chain(twos.try_iter()).count(), 0);
        assert_eq!(lines(&scratch.file).len(), 2);
        scratch.finish();
    }

    /// What the closure saw: the record up to its run, a try of the shared lock on an open of its own, and a
    /// lookup through a second handle.
    #[derive(Debug, PartialEq, Eq)]
    struct Seen {
        calls: Vec<Call>,
        shared: bool,
        looked: Option<Receipt>,
        receipt: Receipt,
    }

    /// The try does not block, so a closure that ran under the exclusive lock fails it where a plain lookup
    /// would wait on the lock.
    fn observer(path: PathBuf, seen: Arc<Mutex<Vec<Seen>>>) -> Accepted {
        let second = FileDestination::open(&path).expect("a second handle");
        Box::new(move |operation, receipt, calls| {
            let probe = File::open(&path).expect("an open of the closure's own");
            let shared = probe.try_lock_shared().is_ok() && probe.unlock().is_ok();
            let looked = match shared {
                true => second.lookup(operation).expect("the lookup answers"),
                false => None,
            };
            let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
            seen.push(Seen {
                calls: calls.to_vec(),
                shared,
                looked,
                receipt: receipt.clone(),
            });
        })
    }

    #[test]
    fn the_closure_runs_after_the_sync_with_the_file_lock_free_and_the_line_found() {
        let scratch = Scratch::new("hooked-order");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let accepted = observer(scratch.file.clone(), seen.clone());
        let hooked = HookedDestination::open(&scratch.file, accepted).expect("the hooked form");
        let (first, second) = (operation("first"), operation("second"));
        let line_1 = hooked
            .deliver(&first, PAYLOADS[0])
            .expect("deliver answers");
        let line_2 = hooked
            .deliver(&second, PAYLOADS[0])
            .expect("deliver answers");
        assert_eq!(hooked.deliver(&first, PAYLOADS[0]), Ok(line_1.clone()));
        let (one, two) = (first.id, second.id);
        let seen = std::mem::take(&mut *seen.lock().unwrap_or_else(PoisonError::into_inner));
        let expected = [
            Seen {
                calls: vec![Call::Deliver(one), Call::Synced(one)],
                shared: true,
                looked: Some(line_1.clone()),
                receipt: line_1,
            },
            Seen {
                calls: vec![
                    Call::Deliver(one),
                    Call::Synced(one),
                    Call::Deliver(two),
                    Call::Synced(two),
                ],
                shared: true,
                looked: Some(line_2.clone()),
                receipt: line_2,
            },
        ];
        assert_eq!(seen, expected);
        scratch.finish();
    }

    #[test]
    fn an_armed_write_answers_outcome_unknown_and_its_line_stands() {
        let scratch = Scratch::new("hooked-armed");
        let (hooked, runs) = counted(&scratch.file);
        let (first, second, third) = (operation("first"), operation("second"), operation("third"));
        let line_1 = hooked
            .deliver(&first, PAYLOADS[0])
            .expect("deliver answers");
        hooked.arm();
        assert_eq!(hooked.deliver(&first, PAYLOADS[0]), Ok(line_1), "a repeat");
        let lost = hooked
            .deliver(&second, PAYLOADS[0])
            .map_err(|error| error.kind());
        assert_eq!(lost, Err(PortErrorKind::OutcomeUnknown), "the armed write");
        assert_eq!(
            runs.try_iter().count(),
            2,
            "the armed write ran the closure"
        );
        let line_2 = Receipt::new("line-2").expect("a receipt");
        assert_eq!(hooked.lookup(&second), Ok(Some(line_2.clone())));
        assert_eq!(hooked.deliver(&second, PAYLOADS[0]), Ok(line_2));
        let line_3 = Receipt::new("line-3").expect("a receipt");
        assert_eq!(hooked.deliver(&third, PAYLOADS[0]), Ok(line_3), "one write");
        assert_eq!(held(&scratch.file, second.id), [PAYLOADS[0]]);
        scratch.finish();
    }

    #[test]
    fn an_arm_stands_across_lookups_and_a_fresh_deliver_that_fails_until_the_next_append() {
        use PortErrorKind::{OutcomeUnknown, Unavailable};
        let scratch = Scratch::new("hooked-armed-kept");
        let (hooked, runs) = counted(&scratch.file);
        let (first, second, third) = (operation("first"), operation("second"), operation("third"));
        let line_1 = hooked
            .deliver(&first, PAYLOADS[0])
            .expect("deliver answers");
        hooked.arm();
        assert_eq!(hooked.lookup(&first), Ok(Some(line_1)), "a held key");
        assert_eq!(hooked.lookup(&second), Ok(None), "a fresh key");
        let half = usize::try_from(HookedDestination::BOUND / 2).expect("a count");
        let long = vec![b'x'; half + 1];
        let refused = crate::operation("long", &long);
        let answer = kind(hooked.deliver(&refused, &long));
        assert_eq!(answer, Err(Unavailable), "a fresh key past the bound");
        assert_eq!(
            lines(&scratch.file).len(),
            1,
            "the failed deliver appends no line"
        );
        let lost = kind(hooked.deliver(&second, PAYLOADS[0]));
        assert_eq!(lost, Err(OutcomeUnknown), "the next append takes the arm");
        let line_2 = Receipt::new("line-2").expect("a receipt");
        assert_eq!(hooked.lookup(&second), Ok(Some(line_2)));
        let line_3 = Receipt::new("line-3").expect("a receipt");
        assert_eq!(hooked.deliver(&third, PAYLOADS[0]), Ok(line_3), "one write");
        let ran: Vec<_> = runs.try_iter().collect();
        assert_eq!(ran, [first.id, second.id, third.id]);
        let (one, two) = (first.id, second.id);
        let calls = [
            Call::Deliver(one),
            Call::Synced(one),
            Call::Lookup(one),
            Call::Lookup(two),
            Call::Deliver(refused.id),
            Call::Deliver(two),
            Call::Synced(two),
            Call::Lookup(two),
            Call::Deliver(third.id),
            Call::Synced(third.id),
        ];
        assert_eq!(hooked.calls(), calls);
        scratch.finish();
    }

    /// `Step::Inside` signals that the gated operation has entered the closure. `Step::Answered` carries the
    /// answer from `deliver` for that operation.
    #[derive(Debug, PartialEq, Eq)]
    enum Step {
        Inside,
        Panicked,
        Answered(Result<Receipt, PortErrorKind>),
    }

    /// For the operation `gated`, the closure of `hooked` sends `Step::Inside` on `tells` and then waits for
    /// `release`.
    struct Gated {
        hooked: Arc<HookedDestination>,
        tells: Sender<Step>,
        told: Receiver<Step>,
        release: Sender<()>,
    }

    fn gated(path: &Path, gated: OperationId) -> Gated {
        let (tells, told) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let released = Mutex::new(released);
        let entered = tells.clone();
        let accepted: Accepted = Box::new(move |operation, _, _| {
            if operation.id == gated {
                entered.send(Step::Inside).expect("the case waits");
                let released = released.lock().unwrap_or_else(PoisonError::into_inner);
                released.recv().expect("the case releases the closure");
            }
        });
        let hooked = HookedDestination::open(path, accepted).expect("the hooked form");
        Gated {
            hooked: Arc::new(hooked),
            tells,
            told,
            release,
        }
    }

    impl Gated {
        /// `write` delivers `operation` on a thread that sends the answer as `Step::Answered`.
        fn write(&self, operation: Operation) -> std::thread::JoinHandle<()> {
            let (writer, tells) = (self.hooked.clone(), self.tells.clone());
            std::thread::spawn(move || {
                let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    kind(writer.deliver(&operation, PAYLOADS[0]))
                }))
                .unwrap_or_else(|panic| {
                    let _ = tells.send(Step::Panicked);
                    std::panic::resume_unwind(panic)
                });
                tells.send(Step::Answered(answer)).expect("the case waits");
            })
        }

        /// `lock_is_free` tries the exclusive lock on a separately opened file handle and releases the lock on
        /// success.
        fn lock_is_free(path: &Path) -> bool {
            let probe = File::open(path).expect("an open of the case's own");
            probe.try_lock().is_ok() && probe.unlock().is_ok()
        }
    }

    fn kind(
        answer: Result<Receipt, tod_core::port_error::PortError>,
    ) -> Result<Receipt, PortErrorKind> {
        answer.map_err(|error| error.kind())
    }

    #[test]
    fn the_armed_answer_goes_to_the_append_made_while_armed_whichever_closure_ends_first() {
        let scratch = Scratch::new("hooked-armed-order");
        let (first, second) = (operation("first"), operation("second"));
        let gate = gated(&scratch.file, first.id);
        let hooked = gate.hooked.clone();
        hooked.arm();
        let held_open = gate.write(first.clone());
        assert_eq!(gate.told.recv(), Ok(Step::Inside), "the first closure runs");
        assert!(Gated::lock_is_free(&scratch.file), "the lock is released");
        let line_2 = Receipt::new("line-2").expect("a receipt");
        let answered = kind(hooked.deliver(&second, PAYLOADS[0]));
        assert_eq!(
            answered,
            Ok(line_2.clone()),
            "the write after the armed one"
        );
        gate.release.send(()).expect("the first closure waits");
        drop(gate.release);
        let lost = Step::Answered(Err(PortErrorKind::OutcomeUnknown));
        assert_eq!(gate.told.recv(), Ok(lost), "the armed write");
        held_open.join().expect("the first write's thread ends");
        let line_1 = Receipt::new("line-1").expect("a receipt");
        assert_eq!(hooked.lookup(&first), Ok(Some(line_1)));
        assert_eq!(hooked.lookup(&second), Ok(Some(line_2)));
        scratch.finish();
    }

    #[test]
    fn an_arm_made_while_a_closure_runs_goes_to_the_next_append() {
        let scratch = Scratch::new("hooked-armed-inside");
        let (first, second) = (operation("first"), operation("second"));
        let gate = gated(&scratch.file, first.id);
        let hooked = gate.hooked.clone();
        let held_open = gate.write(first);
        assert_eq!(gate.told.recv(), Ok(Step::Inside), "the first closure runs");
        hooked.arm();
        gate.release.send(()).expect("the first closure waits");
        drop(gate.release);
        let line_1 = Receipt::new("line-1").expect("a receipt");
        assert_eq!(gate.told.recv(), Ok(Step::Answered(Ok(line_1))));
        held_open.join().expect("the first write's thread ends");
        let lost = kind(hooked.deliver(&second, PAYLOADS[0]));
        assert_eq!(lost, Err(PortErrorKind::OutcomeUnknown), "the next append");
        let line_2 = Receipt::new("line-2").expect("a receipt");
        assert_eq!(hooked.lookup(&second), Ok(Some(line_2)));
        scratch.finish();
    }

    #[test]
    fn a_fresh_key_over_a_partial_last_line_records_no_sync_and_runs_no_closure() {
        let scratch = Scratch::new("hooked-torn");
        let mut file = OpenOptions::new()
            .append(true)
            .open(&scratch.file)
            .expect("open the case's file");
        file.write_all(br#"{"key":"ab"#).expect("a partial line");
        let before = fs::read(&scratch.file).expect("read the case's file");
        let (hooked, runs) = counted(&scratch.file);
        let fresh = operation("fresh");
        let answer = kind(hooked.deliver(&fresh, PAYLOADS[0]));
        assert_eq!(answer, Err(PortErrorKind::Unavailable));
        assert_eq!(
            fs::read(&scratch.file).expect("read the case's file"),
            before
        );
        assert_eq!(hooked.calls(), [Call::Deliver(fresh.id)]);
        assert_eq!(runs.try_iter().count(), 0);
        scratch.finish();
    }

    #[test]
    fn a_panicking_writer_signals_the_controller() {
        let scratch = Scratch::new("writer-panic");
        let first = operation("first");
        let gate = gated(&scratch.file, first.id);
        let writer = gate.write(first);
        assert_eq!(gate.told.recv(), Ok(Step::Inside));
        drop(gate.release);
        assert!(writer.join().is_err());
        assert_eq!(gate.told.try_recv(), Ok(Step::Panicked));
        scratch.finish();
    }

    #[test]
    fn scratch_skips_a_name_left_by_another_run() {
        let scratch = Scratch::new("collision");
        let pid = std::process::id();
        let occupied = scratch
            .dir
            .join(format!("tod-destination-file-stale-{pid}-0"));
        let marker = File::create_new(&occupied).expect("reserve the first name");
        let dir = crate::common::scratch_dir(&scratch.dir, "stale");
        assert_ne!(dir, occupied);
        fs::remove_dir(dir).expect("remove the fresh directory");
        drop(marker);
        fs::remove_file(occupied).expect("the occupied name is preserved");
        scratch.finish();
    }

    #[test]
    fn the_hook_accepts_an_encoded_line_that_fits_exactly() {
        let scratch = Scratch::new("exact-bound");
        let plain = FileDestination::open(&scratch.file).unwrap();
        let first = operation("first");
        plain.deliver(&first, PAYLOADS[0]).unwrap();
        let len = fs::metadata(&scratch.file).unwrap().len();
        let fresh = operation("fresh");
        let (hooked, runs) = counted(&scratch.file);
        let mut padding = OpenOptions::new().append(true).open(&scratch.file).unwrap();
        padding.set_len(HookedDestination::BOUND - len - 1).unwrap();
        padding.write_all(b"\n").unwrap();
        let longer = [b'x'; 64];
        let error = hooked
            .deliver(&crate::operation("fresh", &longer), &longer)
            .unwrap_err();
        assert_eq!(error.kind(), PortErrorKind::Unavailable);
        assert!(error.to_string().contains("requested length"), "{error}");
        let receipt = hooked.deliver(&fresh, PAYLOADS[0]).unwrap();
        assert_eq!(padding.metadata().unwrap().len(), HookedDestination::BOUND);
        assert_eq!(
            padding.metadata().unwrap().len(),
            1_048_576,
            "the stated size"
        );
        assert_eq!(hooked.lookup(&fresh), Ok(Some(receipt)));
        assert_eq!(runs.try_iter().collect::<Vec<_>>(), [fresh.id]);
        let next = operation("next");
        let receipt = plain.deliver(&next, PAYLOADS[0]).unwrap();
        assert_eq!(plain.lookup(&next), Ok(Some(receipt)));
        scratch.finish();
    }

    #[test]
    fn a_file_past_the_bound_answers_unavailable_to_both_calls_and_gains_no_byte() {
        use PortErrorKind::Unavailable;
        let scratch = Scratch::new("hooked-long");
        assert_eq!(HookedDestination::BOUND, 1_048_576, "the stated size");
        let (hooked, runs) = counted(&scratch.file);
        let (held, fresh) = (operation("held"), operation("fresh"));
        let line_1 = hooked.deliver(&held, PAYLOADS[0]).expect("deliver answers");
        let line = fs::metadata(&scratch.file)
            .expect("the file's length")
            .len();
        let mut file = OpenOptions::new()
            .append(true)
            .open(&scratch.file)
            .expect("open the case's file");
        let empty_lines = usize::try_from(HookedDestination::BOUND - line).expect("a count");
        file.write_all(&vec![b'\n'; empty_lines])
            .expect("complete lines up to the bound");
        assert_eq!(
            hooked.lookup(&held),
            Ok(Some(line_1.clone())),
            "at the bound"
        );
        assert_eq!(hooked.deliver(&held, PAYLOADS[0]), Ok(line_1.clone()));
        assert_eq!(
            kind(hooked.deliver(&fresh, PAYLOADS[0])),
            Err(Unavailable),
            "the encoded append exceeds the bound"
        );
        assert_eq!(file.metadata().unwrap().len(), HookedDestination::BOUND);
        assert_eq!(file.metadata().unwrap().len(), 1_048_576, "at the bound");
        assert_eq!(synced(&hooked.calls()), 1);
        file.write_all(b"\n").expect("one byte past the bound");
        let before = fs::read(&scratch.file).expect("read the case's file");
        assert_eq!(before.len() as u64, HookedDestination::BOUND + 1);
        for operation in [&held, &fresh] {
            let sent = kind(hooked.deliver(operation, PAYLOADS[0]));
            assert_eq!(sent, Err(Unavailable), "a deliver past the bound");
            let looked = hooked.lookup(operation).map_err(|error| error.kind());
            assert_eq!(looked, Err(Unavailable), "a lookup past the bound");
            let read = hooked.read().map_err(|error| error.kind());
            assert_eq!(read.err(), Some(Unavailable), "a read past the bound");
        }
        let after = fs::read(&scratch.file).expect("read the case's file");
        assert!(after == before, "the file keeps its bytes");
        assert_eq!(runs.try_iter().count(), 1, "the held key's closure alone");
        file.set_len(line).expect("cut the file to its one line");
        assert_eq!(hooked.lookup(&held), Ok(Some(line_1)));
        let (_, bytes) = hooked.read().expect("a read within the bound");
        assert_eq!(bytes, &before[..bytes.len()]);
        assert_eq!(bytes.len() as u64, line);
        let line_2 = Receipt::new("line-2").expect("a receipt");
        assert_eq!(hooked.deliver(&fresh, PAYLOADS[0]), Ok(line_2));
        scratch.finish();
    }

    /// `/proc/thread-self/comm` supports locking, exposes the thread name as one line, and reports a successful
    /// write before `sync_data` fails.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_failed_sync_through_the_hooked_form_records_no_sync_and_runs_no_closure() {
        let unsynced = Path::new("/proc/thread-self/comm");
        let name = fs::read(unsynced).expect("read the thread's name");
        let (hooked, runs) = counted(unsynced);
        let unsynced_write = crate::operation("unsynced", PAYLOADS[0]);
        let answer = kind(hooked.deliver(&unsynced_write, PAYLOADS[0]));
        let changed = fs::read(unsynced).expect("read the thread's name") != name;
        let mut comm = OpenOptions::new()
            .write(true)
            .open(unsynced)
            .expect("the case needs this host to open /proc/thread-self/comm for writing");
        comm.write_all(&name).expect("put the thread's name back");
        assert!(changed, "the file accepted the line's bytes");
        assert_eq!(answer, Err(PortErrorKind::OutcomeUnknown));
        assert_eq!(hooked.calls(), [Call::Deliver(unsynced_write.id)]);
        assert_eq!(runs.try_iter().count(), 0);
    }
}
