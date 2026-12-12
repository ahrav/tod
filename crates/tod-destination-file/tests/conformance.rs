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

/// The five field names of a line, in the order a line holds them.
const FIELDS: [&str; 5] = ["key", "destination", "payload", "payload_hash", "receipt"];

/// Each line of the file, parsed with `serde_json` and checked against the line's form: its five fields as
/// text in their order, the payload's hash and the line's ordinal. The tuple holds the key, the decoded
/// destination and the decoded payload.
fn lines(path: &Path) -> Vec<(String, Vec<u8>, Vec<u8>)> {
    let text = fs::read_to_string(path).expect("read the destination file");
    assert!(
        text.is_empty() || text.ends_with('\n'),
        "the file ends with a line end"
    );
    let parsed = text.lines().enumerate().map(|(n, line)| {
        assert!(
            line.is_ascii() && !line.contains(' '),
            "ASCII with no space: {line}"
        );
        let value: serde_json::Value = serde_json::from_str(line).expect("a JSON line");
        let object = value.as_object().expect("a JSON object");
        let field = |name: &str| {
            object[name]
                .as_str()
                .unwrap_or_else(|| panic!("{name} is text"))
                .to_owned()
        };
        let mut names: Vec<&str> = object.keys().map(String::as_str).collect();
        let mut want = FIELDS;
        names.sort_unstable();
        want.sort_unstable();
        assert_eq!(names, want, "the five fields");
        let at = FIELDS.map(|name| line.find(&format!(r#""{name}":"#)));
        assert!(
            at.is_sorted() && at[0] == Some(1),
            "the fields in their order: {line}"
        );
        let key = field("key");
        assert_eq!(unhex(&key).len(), 32, "the key is 64 hex digits");
        let payload = unhex(&field("payload"));
        let hash = unhex(&field("payload_hash"));
        let want = tod_core::records::ContentHash::of(&payload);
        assert_eq!(hash, want.as_bytes(), "the payload hash names the payload");
        let receipt = field("receipt");
        assert_eq!(receipt, format!("line-{}", n + 1), "the line's ordinal");
        (key, unhex(&field("destination")), payload)
    });
    let lines: Vec<_> = parsed.collect();
    let mut keys: Vec<&String> = lines.iter().map(|line| &line.0).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), lines.len(), "no key stands twice");
    lines
}

/// The payloads the file holds under `id`.
fn held(path: &Path, id: OperationId) -> Vec<Vec<u8>> {
    let key = hex(id.as_bytes());
    let lines = lines(path).into_iter().filter(|line| line.0 == key);
    lines.map(|line| line.2).collect()
}

mod conformance {
    mod destination {
        use std::fs::{self, OpenOptions};
        use std::io::Write;
        use std::sync::{Arc, mpsc};
        use std::time::Duration;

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
            let [(key, destination, payload)] = &lines(&scratch.file)[..] else {
                panic!("one line");
            };
            assert_eq!(
                *key,
                crate::hex(operation.id.as_bytes()),
                "the key is the operation id"
            );
            assert_eq!(
                (&destination[..], &payload[..]),
                (&b"file"[..], &b"pin"[..])
            );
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

        /// A third open of the file takes its lock as another process would: under a shared lock a `lookup`
        /// answers and a `deliver` waits, and under an exclusive one a `deliver` waits and then reads the line
        /// appended under that lock, so it keeps that line and appends none of its own.
        #[test]
        fn the_file_lock_orders_the_check_and_the_append() {
            let scratch = Scratch::new("lock");
            let destination = Arc::new(open(&scratch));
            let other = OpenOptions::new()
                .append(true)
                .open(&scratch.file)
                .expect("a third open of the file");
            let (first, second) = (
                operation("shared", PAYLOADS[0]),
                operation("exclusive", PAYLOADS[0]),
            );
            let call = |record: &Operation, deliver: bool| {
                let (destination, record) = (destination.clone(), record.clone());
                on_thread(move || {
                    if deliver {
                        destination.deliver(&record, PAYLOADS[0]).map(Some)
                    } else {
                        destination.lookup(&record)
                    }
                })
            };
            let (wait, answer) = (Duration::from_millis(300), Duration::from_secs(30));
            let waiting = Err(mpsc::RecvTimeoutError::Timeout);

            other.lock_shared().expect("a shared lock");
            let looked = call(&first, false).recv_timeout(answer);
            assert_eq!(looked, Ok(Ok(None)), "a lookup shares the lock");
            let delivered = call(&first, true);
            assert_eq!(
                delivered.recv_timeout(wait),
                waiting,
                "a deliver waits for a shared holder"
            );
            other.unlock().expect("the release");
            let line_1 = Receipt::new("line-1").expect("a receipt");
            assert_eq!(delivered.recv_timeout(answer), Ok(Ok(Some(line_1))));

            other.lock().expect("an exclusive lock");
            let delivered = call(&second, true);
            assert_eq!(
                delivered.recv_timeout(wait),
                waiting,
                "a deliver waits for an exclusive holder"
            );
            let looked = call(&second, false);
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
    }
}
