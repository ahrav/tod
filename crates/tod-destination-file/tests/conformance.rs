//! The port suites over two handles of one file, the bytes of one line, and the file across `open`.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tod_core::records::OperationId;

static COUNT: AtomicU64 = AtomicU64::new(0);

/// A new directory under the target's temporary directory, made by a call that fails where the name exists,
/// with one empty file in it. `finish` removes the file and the directory by name; a failed case leaves both.
struct Scratch {
    dir: PathBuf,
    file: PathBuf,
}

impl Scratch {
    fn new(case: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("a time after the epoch")
            .as_nanos();
        let (pid, count) = (std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        let name = format!("tod-destination-file-{case}-{pid}-{count}-{nanos}");
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        fs::create_dir(&dir)
            .unwrap_or_else(|error| panic!("make the new directory {dir:?}: {error}"));
        let file = dir.join("destination.jsonl");
        File::create_new(&file)
            .unwrap_or_else(|error| panic!("make the new file {file:?}: {error}"));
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

/// Each line of the file, parsed with `serde_json` and checked against the line's form: the line the test
/// builds from the parsed fields in their order equals the line's bytes, and the payload's hash and the line's
/// ordinal hold.
fn lines(path: &Path) -> Vec<Line> {
    let text = fs::read_to_string(path).expect("read the destination file");
    assert!(
        text.is_empty() || text.ends_with('\n'),
        "the file ends with a line end"
    );
    let parsed = text.split_terminator('\n').enumerate().map(|(n, line)| {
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
            r#"{{"key":"{key}","destination":"{destination}","payload":"{payload}","payload_hash":"{payload_hash}","receipt":"{receipt}"}}"#
        );
        assert_eq!(line, built, "the five fields, each once, in their order");
        assert_eq!(unhex(&key).len(), 32, "the key is 64 hex digits");
        let payload = unhex(&payload);
        let want = tod_core::records::ContentHash::of(&payload);
        assert_eq!(unhex(&payload_hash), want.as_bytes(), "the payload hash names the payload");
        assert_eq!(receipt, format!("line-{}", n + 1), "the line's ordinal");
        Line {
            key,
            destination: unhex(&destination),
            payload,
        }
    });
    let lines: Vec<Line> = parsed.collect();
    let mut keys: Vec<&String> = lines.iter().map(|line| &line.key).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), lines.len(), "no key stands twice");
    lines
}

/// The payloads the file holds under `id`.
fn held(path: &Path, id: OperationId) -> Vec<Vec<u8>> {
    let key = hex(id.as_bytes());
    let lines = lines(path).into_iter().filter(|line| line.key == key);
    lines.map(|line| line.payload).collect()
}

mod conformance {
    mod destination {
        use std::fs::{self, OpenOptions};
        use std::io::Write;
        use std::sync::{Arc, mpsc};
        use std::time::Duration;

        use tod_core::port_error::{PortError, PortErrorKind};
        use tod_core::ports::destination::{Destination, conformance, conformance_shared};
        use tod_core::records::{
            CompartmentId, ContentHash, DestinationId, EffectKind, Operation, OperationId,
            OperationState, Receipt, ScopeId, Serves, TaskId, Timestamp,
        };
        use tod_destination_file::FileDestination;

        use crate::{Scratch, held, lines};

        const PAYLOADS: [&[u8]; 2] = [b"the first wording", b"another wording"];

        fn file() -> DestinationId {
            DestinationId::new("file").expect("a valid destination")
        }

        fn open(scratch: &Scratch) -> FileDestination {
            FileDestination::open(&scratch.file).expect("open the destination file")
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

        #[test]
        fn suites_over_two_handles_on_a_fresh_file_and_after_a_reopen() {
            let scratch = Scratch::new("suites");
            let observe = |id: OperationId| held(&scratch.file, id);
            for (round, run) in [(1, 1), (2, 3)] {
                let (one, two) = (open(&scratch), open(&scratch));
                if round == 1 {
                    assert!(
                        lines(&scratch.file).is_empty(),
                        "the suites start on an empty file"
                    );
                }
                conformance(&one, &file(), PAYLOADS, &observe, run);
                conformance_shared(&one, &two, &file(), PAYLOADS, &observe, run + 1);
            }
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
            let kind = cause.map(std::io::Error::kind);
            assert_eq!(
                kind,
                Some(std::io::ErrorKind::NotFound),
                "the cause is the absent path"
            );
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

        /// A third open of the file takes its lock as another process would. Under a shared lock a `lookup`
        /// answers and a `deliver` is still waiting after the wait window; under an exclusive one a `deliver` and
        /// a `lookup` on another handle are still waiting, and once the lock is released the `deliver` finds the
        /// line appended under that lock and appends none of its own. A wait window that passes shows a waiting
        /// call only where the call reached the file lock inside it, so a slow host can let a lock-free adapter
        /// pass; a correct adapter passes on every schedule.
        #[test]
        fn the_file_lock_orders_the_check_and_the_append() {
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

            other.lock_shared().expect("a shared lock");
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

            other.lock().expect("an exclusive lock");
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
            let line = format!(
                r#"{{"key":"{}","destination":"{}","payload":"{}","payload_hash":"{}","receipt":"line-2"}}"#,
                crate::hex(second.id.as_bytes()),
                crate::hex(b"file"),
                crate::hex(PAYLOADS[0]),
                crate::hex(second.payload_hash.as_bytes()),
            );
            (&other)
                .write_all(format!("{line}\n").as_bytes())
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

        /// A partial last line holds no write. A key on a complete line keeps its receipt; a `deliver` of any
        /// other key answers `Unavailable` and leaves the file's bytes; a `lookup` answers `Unavailable` where
        /// the partial line opens with its own key and `None` where it opens with another's.
        #[test]
        fn a_partial_last_line_holds_no_write_and_takes_no_line() {
            let unavailable =
                |answer: Result<Option<Receipt>, PortError>| answer.map_err(|error| error.kind());
            let scratch = Scratch::new("partial");
            let destination = open(&scratch);
            let first = operation("complete", PAYLOADS[0]);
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
                    handle.deliver(&first, PAYLOADS[1]),
                    Ok(line_1.clone()),
                    "a complete line keeps its receipt"
                );
                assert_eq!(
                    handle.lookup(&first),
                    Ok(Some(line_1.clone())),
                    "a complete line is found"
                );
                let answer = handle.deliver(&fresh, PAYLOADS[0]).map(Some);
                assert_eq!(
                    unavailable(answer),
                    Err(PortErrorKind::Unavailable),
                    "a fresh key takes no line after a partial one"
                );
                assert_eq!(
                    handle.lookup(&fresh),
                    Ok(None),
                    "another key's partial line"
                );
                let answer = handle.deliver(&torn, PAYLOADS[0]).map(Some);
                assert_eq!(
                    unavailable(answer),
                    Err(PortErrorKind::Unavailable),
                    "a partial line under the key holds no write"
                );
                assert_eq!(
                    unavailable(handle.lookup(&torn)),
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

            // A partial line cut inside the key's field can be any key's, so a lookup leaves it unknown.
            let scratch = Scratch::new("cut-key");
            let destination = open(&scratch);
            let cut = format!(r#"{{"key":"{}"#, &crate::hex(torn.id.as_bytes())[..6]);
            append_by_hand(&scratch, cut.as_bytes());
            let bytes = fs::read(&scratch.file).expect("read the file");
            assert_eq!(
                unavailable(destination.lookup(&torn)),
                Err(PortErrorKind::Unavailable),
                "a partial line cut inside the key's field"
            );
            assert_eq!(destination.lookup(&fresh), Ok(None), "another key's digits");
            let answer = destination.deliver(&torn, PAYLOADS[0]).map(Some);
            assert_eq!(unavailable(answer), Err(PortErrorKind::Unavailable));
            assert_eq!(
                fs::read(&scratch.file).expect("read the file"),
                bytes,
                "the file keeps its bytes"
            );
            scratch.finish();
        }

        /// `open` takes a regular file, also through a link, and refuses a directory and a device.
        #[test]
        fn open_takes_a_regular_file_alone() {
            let scratch = Scratch::new("regular");
            let refused = |path: &std::path::Path| {
                let error = FileDestination::open(path).expect_err("no destination over this path");
                let cause = std::error::Error::source(&error)
                    .and_then(|cause| cause.downcast_ref::<std::io::Error>())
                    .map(std::io::Error::kind);
                assert!(cause.is_some(), "{error} carries its cause");
                cause
            };
            refused(&scratch.dir);
            #[cfg(unix)]
            {
                let device = std::path::Path::new("/dev/null");
                assert_eq!(
                    refused(device),
                    Some(std::io::ErrorKind::InvalidInput),
                    "a device is no regular file"
                );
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
