//! `Reader` tests use `/bin/sh` stand-ins that read answers from per-reference named pipes.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{self, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::json;
use tod_reference_reader::{
    ARGUMENTS, BOUND, ENVIRONMENT, Ended, Fault, Kind, OVERRIDES, Reader, SEALED, Wait, Zeroizing,
};
use tod_reference_reader::{INTAKE_ARGUMENTS, INTAKE_MODEL};
use tod_reference_reader::{MODEL, MODEL_PATH, OPERATOR_ARGUMENTS, OPERATOR_BOUND, Operated};

const REGION: &str = "eu-north-1";

const GUARD: Duration = Duration::from_secs(60);

/// Setting `PIPED` limits the environment case to one re-execution with piped stdin.
const PIPED: &str = "TOD_READS_PIPED_INPUT";

const SECURE: &str = "SecureString";

const WORDS: [(Fault, &str); 8] = [
    (Fault::Reference, "reference"),
    (Fault::Home, "home"),
    (Fault::Start, "start"),
    (Fault::Late, "late"),
    (Fault::Status, "status"),
    (Fault::Long, "long"),
    (Fault::Answer, "answer"),
    (Fault::Clear, "clear"),
];

const PID: &str = "echo $$ > \"{root}/pid\"\n";

const MARK: &str = ": > \"{root}/marker\"\n";

/// The stand-in uses its last argument as the reference and writes the contents of that reference's pipe to
/// standard output.
const PRINT: &str = "for name; do :; done\nexec /bin/cat \"{root}/pipes/$name\"\n";

struct Scratch {
    root: PathBuf,
    made: (u64, u64),
    /// `owned` includes literal paths that `client` registers from the script body.
    owned: Mutex<Vec<PathBuf>>,
}

struct Pipe {
    path: PathBuf,
    made: (u64, u64),
}

fn identity(path: &Path) -> io::Result<(u64, u64)> {
    let held = fs::symlink_metadata(path)?;
    Ok((held.dev(), held.ino()))
}

impl Scratch {
    fn new(name: &str) -> Self {
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let count = MADE.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("a time after the epoch")
            .as_nanos();
        let unique = format!("reads-{name}-{}-{count}-{nanos}", process::id());
        Self::made(Path::new(env!("CARGO_TARGET_TMPDIR")).join(unique))
    }

    /// `Scratch::made` panics if `root` already exists.
    fn made(root: PathBuf) -> Self {
        let mut builder = DirBuilder::new();
        builder.mode(0o700);
        builder.create(&root).expect("a new scratch directory");
        let made = identity(&root).expect("the scratch directory reads");
        let scratch = Self {
            root,
            made,
            owned: Mutex::default(),
        };
        for tail in ["pipes", "home"] {
            scratch.dir(tail);
        }
        let text = scratch.root.to_str().expect("a UTF-8 scratch path");
        assert!(
            text.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"/._-".contains(&byte)),
            "a scratch path that a script holds inside double quotes as it stands"
        );
        scratch
    }

    fn path(&self, tail: &str) -> PathBuf {
        self.root.join(tail)
    }

    fn home(&self) -> PathBuf {
        self.path("home")
    }

    fn own(&self, tail: &str) -> PathBuf {
        let path = self.path(tail);
        self.owned.lock().expect("the record").push(path.clone());
        path
    }

    fn dir(&self, tail: &str) -> PathBuf {
        let path = self.own(tail);
        let mut builder = DirBuilder::new();
        builder.mode(0o700);
        builder.create(&path).expect("a directory of the scratch");
        path
    }

    /// `Scratch::new` restricts path characters so `body` can embed `{root}` inside shell double quotes.
    fn client(&self, name: &str, body: &str) -> PathBuf {
        let root = self.root.to_str().expect("a UTF-8 scratch path");
        let named = body.split("\"{root}/").skip(1);
        for (tail, _) in named.filter_map(|rest| rest.split_once('"')) {
            if !tail.contains('$') {
                self.own(tail);
            }
        }
        let path = self.own(name);
        let script = format!("#!/bin/sh\n{}", body.replace("{root}", root));
        fs::write(&path, script).expect("the stand-in");
        fs::set_permissions(&path, Permissions::from_mode(0o700)).expect("the stand-in's mode");
        path
    }

    fn fifo(&self, tail: &str) -> Pipe {
        let path = self.own(tail);
        let made = Command::new("mkfifo")
            .arg("-m")
            .arg("600")
            .arg(&path)
            .status()
            .expect("mkfifo starts");
        assert!(made.success(), "mkfifo makes {}", path.display());
        let made = identity(&path).expect("the pipe reads");
        Pipe { path, made }
    }

    /// The stand-in reads the answer for `reference` from this pipe.
    fn pipe(&self, reference: &str) -> Pipe {
        let tail = Path::new("pipes").join(reference.trim_start_matches('/'));
        let mut dir = PathBuf::new();
        for part in tail.parent().expect("the pipe's directory").iter() {
            dir.push(part);
            let below = dir.to_str().expect("a UTF-8 reference");
            if !self.path(below).is_dir() {
                self.dir(below);
            }
        }
        self.fifo(tail.to_str().expect("a UTF-8 reference"))
    }

    fn pid(&self) -> u32 {
        let text = fs::read_to_string(self.path("pid")).expect("the stand-in's process id");
        text.trim().parse().expect("a process id")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if thread::panicking() {
            return;
        }
        let held = fs::symlink_metadata(&self.root).expect("the scratch directory reads");
        assert!(
            held.is_dir() && (held.dev(), held.ino()) == self.made,
            "{} is another directory than the one the fixture made",
            self.root.display()
        );
        let mut owned = std::mem::take(&mut *self.owned.lock().expect("the record"));
        owned.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
        for path in owned {
            let _ = match fs::symlink_metadata(&path) {
                Ok(held) if held.is_dir() => fs::remove_dir(&path),
                Ok(_) => fs::remove_file(&path),
                Err(_) => Ok(()),
            };
        }
        fs::remove_dir(&self.root)
            .expect("the scratch directory holds the fixture's entries alone");
    }
}

fn guarded(client: &Path, home: &Path) -> Reader {
    let wait: Wait = Box::new(Ended::within);
    Reader::new(
        client.to_path_buf(),
        REGION.to_owned(),
        home.to_path_buf(),
        GUARD,
        wait,
    )
}

/// `Writer` lets the caller drive the reader while the worker blocks on FIFO I/O.
struct Writer {
    thread: JoinHandle<()>,
    result: Receiver<io::Result<()>>,
}

impl Writer {
    fn ended(self) -> io::Result<()> {
        let result = self.result.recv_timeout(GUARD);
        let result = result.expect("the writer sends its result inside the guard");
        self.thread.join().expect("the writer");
        result
    }
}

fn answer(pipe: &Pipe, bytes: Vec<u8>) -> Writer {
    let (path, made) = (pipe.path.clone(), pipe.made);
    let (sender, result) = mpsc::channel();
    let thread = thread::spawn(move || {
        let write = || -> io::Result<()> {
            let mut opened = OpenOptions::new().write(true).open(&path)?;
            let held = opened.metadata()?;
            if !held.file_type().is_fifo() || (held.dev(), held.ino()) != made {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            opened.write_all(&bytes)
        };
        let _ = sender.send(write());
    });
    Writer { thread, result }
}

fn written(writer: Writer) {
    writer.ended().expect("the answer written");
}

fn checkpoint(pipe: PathBuf) -> Receiver<io::Result<Vec<u8>>> {
    let (sender, read) = mpsc::channel();
    thread::spawn(move || sender.send(fs::read(pipe)));
    read
}

fn parameter(kind: &str, value: &str) -> Vec<u8> {
    let answer = json!({"Parameter": {"Name": "x", "Type": kind, "Value": value, "Version": 1}});
    serde_json::to_vec(&answer).expect("an answer")
}

fn sized(len: usize, token: &str) -> (Vec<u8>, String) {
    let frame = parameter("String", "").len();
    let value: String = token.chars().cycle().take(len - frame).collect();
    let bytes = parameter("String", &value);
    assert_eq!(bytes.len(), len, "an answer of {len} bytes");
    (bytes, value)
}

fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let (groups, rest) = bytes.as_chunks::<3>();
    assert!(rest.is_empty(), "whole groups of three bytes");
    let digit = |word: u32, at: u32| char::from(DIGITS[((word >> (18 - 6 * at)) & 63) as usize]);
    groups
        .iter()
        .map(|[a, b, c]| u32::from_be_bytes([0, *a, *b, *c]))
        .flat_map(|word| (0..4).map(move |at| digit(word, at)))
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

struct Key {
    raw: Vec<u8>,
    pem: String,
}

impl Key {
    fn new() -> Self {
        let mut raw = vec![0; 96];
        File::open("/dev/urandom")
            .and_then(|mut random| random.read_exact(&mut raw))
            .expect("random bytes");
        let (dashes, label) = ("-".repeat(5), ["PRIV", "ATE"].concat());
        let mut pem = format!("{dashes}BEGIN {label} KEY{dashes}\n");
        for line in base64(&raw).as_bytes().chunks(64) {
            pem.push_str(std::str::from_utf8(line).expect("base64 text"));
            pem.push('\n');
        }
        pem += &format!("{dashes}END {label} KEY{dashes}\n");
        Self { raw, pem }
    }

    fn needles(&self) -> Vec<Vec<u8>> {
        let body = base64(&self.raw);
        let lines: Vec<&[u8]> = body.as_bytes().chunks(64).collect();
        let mut needles = vec![self.pem.clone().into_bytes(), body.clone().into_bytes()];
        needles.extend(lines.iter().map(|line| line.to_vec()));
        let digits = lines.iter().map(|line| hex(line));
        for digits in digits.chain([hex(&self.raw)]) {
            needles.push(digits.to_ascii_uppercase().into_bytes());
            needles.push(digits.into_bytes());
        }
        needles.push(self.raw.clone());
        needles
    }
}

/// `holding` skips named pipes under `root` to avoid waiting for a writer. It panics on symlinks, sockets, and
/// devices.
fn holding(root: &Path, pipes: &[PathBuf], needles: &[Vec<u8>]) -> Vec<PathBuf> {
    let (mut found, mut open) = (Vec::new(), vec![root.to_path_buf()]);
    while let Some(directory) = open.pop() {
        for entry in fs::read_dir(&directory).expect("a directory") {
            let path = entry.expect("an entry").path();
            let kind = fs::symlink_metadata(&path)
                .expect("an entry's kind")
                .file_type();
            if kind.is_dir() {
                open.push(path);
            } else if kind.is_file() {
                if holds(&fs::read(&path).expect("a file"), needles) {
                    found.push(path);
                }
            } else {
                assert!(
                    kind.is_fifo() && pipes.contains(&path),
                    "{} is a directory, a file or a pipe of the case",
                    path.display()
                );
            }
        }
    }
    found.sort();
    found
}

fn holds(bytes: &[u8], needles: &[Vec<u8>]) -> bool {
    needles.iter().any(|needle| {
        bytes
            .windows(needle.len())
            .any(|window| window == needle.as_slice())
    })
}

/// Reaping an exited process removes its `/proc/<pid>` entry.
fn gone(pid: u32) -> bool {
    !Path::new("/proc").join(pid.to_string()).exists()
}

fn fault(read: Result<Zeroizing<String>, Fault>, due: Fault) -> Fault {
    let Err(fault) = read else {
        panic!("a value where the fault {due:?} is due");
    };
    assert_eq!(fault, due);
    let word = fault.word();
    assert!(
        WORDS
            .iter()
            .any(|&(of, known)| of == fault && known == word),
        "{fault:?} has its word, {word}"
    );
    fault
}

fn quiet(fault: Fault, answer: &str) {
    assert!(!answer.is_empty(), "an answer to look for");
    for shown in [fault.word().to_owned(), format!("{fault:?}")] {
        assert!(
            !shown.contains(answer),
            "the text of {fault:?} holds none of the answer"
        );
    }
}

fn zeroed<T: zeroize::ZeroizeOnDrop>(_: &T) {}

/// The default capacity of a Linux pipe, in pages.
const PIPE_PAGES: usize = 16;

fn page_size() -> usize {
    const AT_PAGESZ: usize = 6;
    let vector = fs::read("/proc/self/auxv").expect("the auxiliary vector");
    let (entries, _) = vector.as_chunks::<{ 2 * size_of::<usize>() }>();
    let word = |bytes: &[u8]| usize::from_ne_bytes(bytes.try_into().expect("a word"));
    let mut entries = entries
        .iter()
        .map(|entry| entry.split_at(size_of::<usize>()));
    let size = entries.find(|(kind, _)| word(kind) == AT_PAGESZ);
    word(size.expect("the page size's entry").1)
}

#[test]
fn a_sealed_answer_reads_as_the_key_and_a_plain_answer_as_its_value() {
    let scratch = Scratch::new("good");
    let client = scratch.client("client", PRINT);
    let reader = guarded(&client, &scratch.home());
    let key = Key::new();

    let writer = answer(&scratch.pipe("tls-key"), parameter(SECURE, &key.pem));
    let value = reader
        .read("tls-key", Kind::Sealed)
        .expect("the sealed value");
    written(writer);
    assert!(value.as_str() == key.pem, "the value equals the key's text");
    assert_eq!(
        value.matches('\n').count(),
        4,
        "the key's four lines and their breaks"
    );

    let writer = answer(&scratch.pipe("anchor"), parameter("String", "plain-value"));
    let value = reader.read("anchor", Kind::Plain).expect("the plain value");
    written(writer);
    assert_eq!(value.as_str(), "plain-value");

    let writer = answer(
        &scratch.pipe("sealed-anchor"),
        parameter(SECURE, "sealed-value"),
    );
    let value = reader
        .read("sealed-anchor", Kind::Plain)
        .expect("a sealed value read as plain");
    written(writer);
    assert_eq!(value.as_str(), "sealed-value");
    assert_eq!(SEALED, SECURE, "the constant names the sealed type");
}

#[test]
fn the_value_is_held_by_a_type_that_zeroes_it_on_drop() {
    let scratch = Scratch::new("zeroed");
    let client = scratch.client("client", PRINT);
    let key = Key::new();
    let writer = answer(&scratch.pipe("tls-key"), parameter(SECURE, &key.pem));
    let value: Zeroizing<String> = guarded(&client, &scratch.home())
        .read("tls-key", Kind::Sealed)
        .expect("the sealed value");
    written(writer);
    zeroed(&value);
    let value: zeroize::Zeroizing<String> = value;
    assert!(value.as_str() == key.pem, "the value equals the key's text");
}

#[test]
fn a_status_above_zero_gives_status_with_the_child_gone() {
    let scratch = Scratch::new("status");
    let body = [
        PID,
        "for name; do :; done\n/bin/cat \"{root}/pipes/$name\"\nexit 3\n",
    ]
    .concat();
    let client = scratch.client("client", &body);
    let key = Key::new();
    let writer = answer(&scratch.pipe("tls-key"), parameter(SECURE, &key.pem));
    let read = guarded(&client, &scratch.home()).read("tls-key", Kind::Sealed);
    written(writer);
    quiet(fault(read, Fault::Status), &key.pem);
    assert!(gone(scratch.pid()), "the reader reaped the stand-in");
}

#[test]
fn output_past_the_bound_gives_long_with_the_child_gone_and_output_of_the_bound_reads() {
    let scratch = Scratch::new("long");
    let client = scratch.client("client", &[PID, PRINT].concat());
    let reader = guarded(&client, &scratch.home());
    let (pipe, token) = (scratch.pipe("tls-key"), base64(&Key::new().raw));

    let (bytes, value) = sized(BOUND + 1, &token);
    let writer = answer(&pipe, bytes);
    quiet(
        fault(reader.read("tls-key", Kind::Plain), Fault::Long),
        &value,
    );
    let _ = writer.ended();
    assert!(gone(scratch.pid()), "the reader reaped the stand-in");

    let past_the_pipes = 16 * PIPE_PAGES * page_size();
    let writer = answer(
        &pipe,
        token.repeat(past_the_pipes / token.len()).into_bytes(),
    );
    quiet(
        fault(reader.read("tls-key", Kind::Plain), Fault::Long),
        &token,
    );
    assert!(
        writer.ended().is_err(),
        "the reader stopped reading before the writer's end"
    );
    assert!(
        gone(scratch.pid()),
        "the reader killed and reaped the stand-in"
    );

    let (bytes, value) = sized(BOUND, &token);
    let writer = answer(&pipe, bytes);
    let read = reader
        .read("tls-key", Kind::Plain)
        .expect("an answer of the bound's length");
    written(writer);
    assert!(
        read.as_str() == value,
        "the value of an answer of the bound's length"
    );
}

#[test]
fn a_plain_type_asked_as_sealed_gives_clear_with_the_child_gone() {
    let scratch = Scratch::new("clear");
    let client = scratch.client("client", &[PID, PRINT].concat());
    let reader = guarded(&client, &scratch.home());
    let (pipe, key) = (scratch.pipe("tls-key"), Key::new());
    for kind in ["String", "StringList", "securestring", ""] {
        let writer = answer(&pipe, parameter(kind, &key.pem));
        quiet(
            fault(reader.read("tls-key", Kind::Sealed), Fault::Clear),
            &key.pem,
        );
        written(writer);
        assert!(
            gone(scratch.pid()),
            "the reader reaped the stand-in of {kind:?}"
        );
    }
}

#[test]
fn output_that_is_no_answer_gives_answer_with_the_child_gone() {
    let scratch = Scratch::new("answer");
    let client = scratch.client("client", &[PID, PRINT].concat());
    let reader = guarded(&client, &scratch.home());
    let (pipe, key) = (scratch.pipe("tls-key"), Key::new());
    let sealed = parameter(SECURE, &key.pem);
    let json = |value: serde_json::Value| serde_json::to_vec(&value).expect("an output");
    let text = serde_json::to_string(&key.pem).expect("the key as a JSON string");
    let repeated = |members: &str| members.replace("{key}", &text).into_bytes();
    let outputs = [
        repeated(
            r#"{"Parameter":{"Type":"SecureString","Value":"x"},"Parameter":{"Type":"SecureString","Value":{key}}}"#,
        ),
        repeated(r#"{"Parameter":{"Type":"SecureString","Value":{key},"Value":"x"}}"#),
        repeated(r#"{"Parameter":{"Type":"String","Type":"SecureString","Value":{key}}}"#),
        repeated(r#"{"Parameter":{"Type":"SecureString","Type":"String","Value":{key}}}"#),
        [
            &br#"{"Note":""#[..],
            &[0xff],
            br#"","Parameter":{"Type":"SecureString","Value":"x"}}"#,
        ]
        .concat(),
        [
            &br#"{"Parameter":{"Note":""#[..],
            &[0xff],
            br#"","Type":"SecureString","Value":"x"}}"#,
        ]
        .concat(),
        repeated(r#"{"Parameter":{key}}"#),
        text.clone().into_bytes(),
        key.pem.clone().into_bytes(),
        Vec::new(),
        b"[]".to_vec(),
        json(json!({"Type": SECURE, "Value": key.pem})),
        json(json!({"Parameter": {"Type": SECURE}})),
        json(json!({"Parameter": {"Value": key.pem}})),
        json(json!({"Parameter": {"Type": SECURE, "Value": 7}})),
        json(json!({"Parameter": {"Type": null, "Value": key.pem}})),
        json(json!({"Parameter": [SECURE, key.pem]})),
        json(json!([{"Type": SECURE, "Value": key.pem}])),
        json(json!([[SECURE, key.pem]])),
        [sealed.as_slice(), b"x"].concat(),
        [sealed.as_slice(), sealed.as_slice()].concat(),
        [sealed.as_slice(), b"\n", sealed.as_slice(), b"\n"].concat(),
        sealed[..sealed.len() / 2].to_vec(),
    ];
    for (at, output) in outputs.into_iter().enumerate() {
        let writer = answer(&pipe, output);
        quiet(
            fault(reader.read("tls-key", Kind::Sealed), Fault::Answer),
            &key.pem,
        );
        written(writer);
        assert!(
            gone(scratch.pid()),
            "the reader reaped the stand-in of output {at}"
        );
    }
    let noted = r#"{"Note":"ä ö","Parameter":{"Note":"ü","Type":"SecureString","Value":"x"}}"#;
    let writer = answer(&pipe, noted.into());
    let read = reader.read("tls-key", Kind::Sealed);
    written(writer);
    assert_eq!(
        read.expect("the control: other members of any text read")
            .as_str(),
        "x"
    );
}

struct Judged {
    line: String,
    ran: bool,
    deadline: Duration,
}

#[test]
fn a_passed_deadline_gives_late_and_the_reader_kills_the_child() {
    let scratch = Scratch::new("late");
    scratch.fifo("pid");
    let client = scratch.client("client", &[PID, PRINT].concat());
    scratch.pipe("tls-key");
    let seen = Arc::new(Mutex::new(None));
    let wait: Wait = {
        let (pid, seen) = (scratch.path("pid"), Arc::clone(&seen));
        Box::new(move |_: &Ended, deadline: Duration| {
            let mut line = String::new();
            let _ = File::open(&pid).and_then(|file| BufReader::new(file).read_line(&mut line));
            let ran = line.trim().parse().is_ok_and(|pid| !gone(pid));
            *seen.lock().expect("the record") = Some(Judged {
                line,
                ran,
                deadline,
            });
            false
        })
    };
    let deadline = Duration::from_millis(1);
    let reader = Reader::new(client, REGION.to_owned(), scratch.home(), deadline, wait);
    fault(reader.read("tls-key", Kind::Sealed), Fault::Late);

    let judged = seen
        .lock()
        .expect("the record")
        .take()
        .expect("the wait ran");
    assert_eq!(judged.deadline, deadline);
    assert!(judged.ran, "the stand-in ran while the wait judged it");
    let pid = judged
        .line
        .trim()
        .parse()
        .expect("the stand-in's process id");
    assert!(gone(pid), "the reader killed and reaped the stand-in");
}

#[test]
fn a_wait_that_reports_the_deadline_as_passed_over_an_output_it_holds_gives_late() {
    let scratch = Scratch::new("held");
    let client = scratch.client("client", PRINT);
    let writer = answer(&scratch.pipe("tls-key"), parameter(SECURE, "value"));
    let held = Arc::new(Mutex::new(None));
    let wait: Wait = {
        let held = Arc::clone(&held);
        Box::new(move |ended: &Ended, _: Duration| {
            *held.lock().expect("the record") = Some(ended.within(GUARD));
            false
        })
    };
    let deadline = Duration::from_millis(1);
    let reader = Reader::new(client, REGION.to_owned(), scratch.home(), deadline, wait);
    fault(reader.read("tls-key", Kind::Sealed), Fault::Late);
    written(writer);
    assert_eq!(
        *held.lock().expect("the record"),
        Some(true),
        "the wait held the child's whole output"
    );
}

#[test]
fn a_child_that_closes_its_output_and_runs_on_gives_late_and_is_killed() {
    let scratch = Scratch::new("closed");
    let hold = scratch.fifo("hold");
    scratch.fifo("closed");
    let body = "for name; do :; done\n/bin/cat \"{root}/pipes/$name\" || exit 1\nexec >&-\necho closed > \"{root}/closed\"\nread -r release < \"{root}/hold\" && test \"$release\" = release\n";
    let client = scratch.client("client", &[PID, body].concat());
    let pipe = scratch.pipe("tls-key");
    for release in [None, Some(hold)] {
        let expired = release.is_none();
        let writer = answer(&pipe, parameter(SECURE, "value"));
        let (closed, pid) = (scratch.path("closed"), scratch.path("pid"));
        let ahead = std::time::Instant::now();
        let wait: Wait = Box::new(move |ended, _| {
            let line = checkpoint(closed.clone()).recv_timeout(GUARD);
            assert_eq!(
                line.ok().and_then(Result::ok).as_deref(),
                Some(&b"closed\n"[..])
            );
            let pid = fs::read_to_string(&pid).expect("the stand-in's pid");
            let pid = pid.trim().parse().expect("a process id");
            assert!(!gone(pid), "the stand-in is alive after closing stdout");
            assert!(
                release.is_some() || !ended.within(ahead.elapsed()),
                "a child that runs on behind the end of its output has not ended"
            );
            let Some(hold) = &release else { return false };
            let release = answer(hold, b"release\n".to_vec());
            assert!(ended.within(GUARD), "the released child finishes");
            assert!(gone(pid), "the wait observes completion only after reaping");
            written(release);
            true
        });
        let reader = Reader::new(
            client.clone(),
            REGION.to_owned(),
            scratch.home(),
            GUARD,
            wait,
        );
        let (done, result) = mpsc::channel();
        thread::spawn(move || done.send(reader.read("tls-key", Kind::Sealed)));
        let value = result.recv_timeout(GUARD).expect("the read finishes");
        if expired {
            fault(value, Fault::Late);
        } else {
            assert_eq!(
                value.expect("the released child's answer").as_str(),
                "value"
            );
        }
        assert!(gone(scratch.pid()), "the reader reaped the stand-in");
        written(writer);
    }
}

#[test]
fn a_checkpoint_that_no_stand_in_writes_ends_at_its_callers_guard() {
    let scratch = Scratch::new("early");
    let closed = scratch.fifo("closed");
    let client = scratch.client("client", "exit 0\necho closed > \"{root}/closed\"\n");
    let ended = Command::new(&client).status().expect("the stand-in starts");
    assert!(
        ended.success(),
        "the stand-in exits ahead of its checkpoint"
    );
    let line = checkpoint(closed.path.clone());
    assert_eq!(
        line.recv_timeout(Duration::ZERO).map(drop),
        Err(RecvTimeoutError::Timeout),
        "the caller's guard ends the wait for a line that no stand-in writes"
    );
    let release = answer(&closed, Vec::new());
    assert_eq!(
        line.recv_timeout(GUARD).ok().and_then(Result::ok),
        Some(Vec::new()),
        "the helper ends where a writer opens and closes the pipe"
    );
    written(release);

    let held = scratch.fifo("held");
    let line = checkpoint(held.path.clone());
    let writer = File::options().write(true).open(&held.path);
    let writer = writer.expect("the helper's open of the pipe meets the writer's");
    assert_eq!(
        line.recv_timeout(Duration::ZERO).map(drop),
        Err(RecvTimeoutError::Timeout),
        "the helper holds no line while a writer holds the pipe open"
    );
    drop(writer);
    assert_eq!(
        line.recv_timeout(GUARD).ok().and_then(Result::ok),
        Some(Vec::new()),
        "the helper ends where the writer closes the pipe"
    );
}

#[test]
fn a_wait_that_panics_leaves_the_child_killed_and_reaped() {
    let scratch = Scratch::new("panics");
    scratch.fifo("pid");
    let client = scratch.client("client", &[PID, PRINT].concat());
    scratch.pipe("tls-key");
    let seen = Arc::new(Mutex::new(String::new()));
    let wait: Wait = {
        let (pid, seen) = (scratch.path("pid"), Arc::clone(&seen));
        Box::new(move |_: &Ended, _: Duration| {
            let mut line = String::new();
            let _ = File::open(&pid).and_then(|file| BufReader::new(file).read_line(&mut line));
            *seen.lock().expect("the record") = line;
            panic!("the wait panics");
        })
    };
    let reader = Reader::new(client, REGION.to_owned(), scratch.home(), GUARD, wait);
    let read = panic::catch_unwind(AssertUnwindSafe(|| reader.read("tls-key", Kind::Sealed)));
    assert!(read.is_err(), "the wait's panic reaches the caller");
    let line = seen.lock().expect("the record").clone();
    let pid = line.trim().parse().expect("the stand-in's process id");
    assert!(gone(pid), "the reader killed and reaped the stand-in");
}

#[test]
fn a_home_that_holds_an_alias_a_model_or_a_link_starts_no_child() {
    let scratch = Scratch::new("steered");
    let client = scratch.client("client", &[MARK, PRINT].concat());
    let (home, marker) = (scratch.home(), scratch.path("marker"));
    let reader = guarded(&client, &home);
    assert_eq!(OVERRIDES, [".aws/cli/alias", ".aws/models"]);
    for tail in [
        "home/.aws",
        "home/.aws/cli",
        "home/.aws/cli/cache",
        "elsewhere",
        "elsewhere/cli",
    ] {
        scratch.own(tail);
    }

    fs::create_dir_all(home.join(".aws/cli")).expect("the client's directory");
    fs::write(home.join(".aws/cli/alias"), "[toplevel]\n").expect("an alias file");
    fault(reader.read("tls-key", Kind::Sealed), Fault::Home);
    assert!(!marker.exists(), "no child started beside an alias file");
    fs::remove_file(home.join(".aws/cli/alias")).expect("the alias file removed");

    fs::create_dir(home.join(".aws/models")).expect("a models directory");
    fault(reader.read("tls-key", Kind::Sealed), Fault::Home);
    assert!(
        !marker.exists(),
        "no child started beside a models directory"
    );
    fs::remove_dir(home.join(".aws/models")).expect("the models directory removed");

    fs::rename(home.join(".aws"), scratch.path("elsewhere")).expect("the directory moved");
    std::os::unix::fs::symlink(scratch.path("elsewhere"), home.join(".aws")).expect("a link");
    fault(reader.read("tls-key", Kind::Sealed), Fault::Home);
    assert!(!marker.exists(), "no child started behind a link");
    fs::remove_file(home.join(".aws")).expect("the link removed");

    let mode = |dir: &Path, mode: u32| {
        fs::set_permissions(dir, Permissions::from_mode(mode)).expect("a mode");
    };
    fs::create_dir_all(home.join(".aws/cli/cache")).expect("a cache directory");
    for (dir, open) in [(".aws", 0o777), (".aws/cli", 0o775)] {
        mode(&home.join(dir), open);
        fault(reader.read("tls-key", Kind::Sealed), Fault::Home);
        assert!(!marker.exists(), "no child started below {dir} at {open:o}");
        mode(&home.join(dir), 0o700);
    }
    mode(&home.join(".aws"), 0o000);
    let process = if fs::symlink_metadata(home.join(".aws/cli")).is_ok() {
        "this process looks names up past the mode bits, and the case needs a process that the mode bits bind"
    } else {
        "the mode bits bind this process"
    };
    let refused = reader.read("tls-key", Kind::Sealed).err();
    assert_eq!(
        refused,
        Some(Fault::Home),
        "a lookup that fails below mode 000: {process}"
    );
    assert!(
        !marker.exists(),
        "no child started where a lookup fails: {process}"
    );
    match fs::symlink_metadata(home.join(".aws/cli")) {
        Err(denied) => {
            assert_eq!(
                denied.kind(),
                io::ErrorKind::PermissionDenied,
                "the case's own lookup below a directory at mode 000"
            );
            fault(reader.read("tls-key", Kind::Sealed), Fault::Home);
            assert!(!marker.exists(), "no child started where a lookup fails");
        }
        Ok(_) => eprintln!(
            "passed over: a lookup that fails below mode 000, since this process looks up names past the mode bits"
        ),
    }
    mode(&home.join(".aws"), 0o700);
    fs::write(home.join(".aws/cli/stray"), "a file").expect("a file");
    fs::rename(home.join(".aws/cli"), scratch.path("cli")).expect("the directory moved");
    fs::rename(scratch.path("cli/stray"), home.join(".aws/cli")).expect("a file at the name");
    fault(reader.read("tls-key", Kind::Sealed), Fault::Home);
    assert!(
        !marker.exists(),
        "no child started beside a file at a directory's name"
    );
    fs::remove_file(home.join(".aws/cli")).expect("the file removed");
    fs::rename(scratch.path("cli"), home.join(".aws/cli")).expect("the directory moved back");

    let linked = scratch.own("linked");
    std::os::unix::fs::symlink(&home, &linked).expect("a link to the home");
    let through = guarded(&client, &linked);
    fault(through.read("tls-key", Kind::Sealed), Fault::Home);
    assert!(
        !marker.exists(),
        "no child started in a home that is a link"
    );
    let spellings = [
        ("a trailing separator", linked.join(""), "/linked/"),
        ("a trailing `.` component", linked.join("."), "/linked/."),
    ];
    for (row, spelled, tail) in &spellings {
        assert!(
            spelled.to_str().is_some_and(|text| text.ends_with(tail)) && !spelled.is_symlink(),
            "the control: under {row} the system follows the link"
        );
        let through = guarded(&client, spelled);
        fault(through.read("tls-key", Kind::Sealed), Fault::Home);
        assert!(
            !marker.exists(),
            "no child started in a home that is a link, spelled with {row}"
        );
    }

    for dir in [".aws", ".aws/cli", ".aws/cli/cache"] {
        mode(&home.join(dir), 0o700);
    }
    let writer = answer(&scratch.pipe("tls-key"), parameter(SECURE, "value"));
    let value = reader.read("tls-key", Kind::Sealed);
    written(writer);
    assert_eq!(
        value
            .expect("the control: a home with neither reads")
            .as_str(),
        "value"
    );
    assert!(marker.exists(), "the control's child started");
    for (tail, reference) in [("", "spelled-separator"), (".", "spelled-dot")] {
        let spelled = guarded(&client, &home.join(tail));
        let writer = answer(&scratch.pipe(reference), parameter(SECURE, "value"));
        let value = spelled.read(reference, Kind::Sealed);
        written(writer);
        assert_eq!(
            value.as_ref().map(|value| value.as_str()),
            Ok("value"),
            "the control: the home's directory under the same spelling reads ({reference})"
        );
    }
}

#[test]
fn a_client_and_a_home_named_through_a_link_reach_the_child_resolved() {
    let scratch = Scratch::new("linked");
    let report = "printf '%s\\n' \"$0\" \"$HOME\" > \"{root}/named\"\npwd -P >> \"{root}/named\"\n";
    scratch.client("client", &[report, PRINT].concat());
    let held = File::open(&scratch.root).expect("the scratch directory");
    let through = PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd()));
    assert!(
        through.is_symlink() && !through.join("home").is_symlink(),
        "the control: both paths pass a link, and the home's own name is a directory"
    );
    let reader = guarded(&through.join("client"), &through.join("home"));
    let writer = answer(&scratch.pipe("tls-key"), parameter(SECURE, "value"));
    let value = reader.read("tls-key", Kind::Sealed);
    assert_eq!(
        value.as_ref().map(|value| value.as_str()),
        Ok("value"),
        "the child runs the client that the link named in the reader's process"
    );
    written(writer);
    let root = fs::canonicalize(&scratch.root).expect("the scratch directory");
    let (client, home) = (root.join("client"), root.join("home"));
    let named = fs::read_to_string(scratch.path("named")).expect("the stand-in's names");
    let named: Vec<&Path> = named.lines().map(Path::new).collect();
    assert_eq!(
        named,
        [client.as_path(), home.as_path(), home.as_path()],
        "the child's program, its HOME and its directory are the resolved paths"
    );
}

#[test]
fn a_relative_client_or_home_starts_no_child() {
    let scratch = Scratch::new("relative");
    let client = scratch.client("client", &[MARK, PRINT].concat());
    scratch.client("home/client", &[MARK, PRINT].concat());
    let marker = scratch.path("marker");
    let relative = guarded(Path::new("./client"), &scratch.home());
    fault(relative.read("tls-key", Kind::Sealed), Fault::Start);
    let cwd = std::env::current_dir().expect("the case's directory");
    let up = "../".repeat(cwd.components().count() - 1);
    let home = scratch.home();
    let relative = PathBuf::from(up).join(home.strip_prefix("/").expect("an absolute home"));
    assert!(
        relative.is_relative() && relative.is_dir(),
        "the control: {relative:?}"
    );
    let homeless = guarded(&client, &relative);
    fault(homeless.read("tls-key", Kind::Sealed), Fault::Start);
    assert!(!marker.exists(), "no child started for a relative path");
}

#[test]
fn the_scratch_directory_refuses_a_name_that_stands() {
    let scratch = Scratch::new("standing");
    let sentinel = scratch.own("sentinel");
    fs::write(&sentinel, "kept").expect("the sentinel");
    let made = panic::catch_unwind(|| Scratch::made(scratch.root.clone()));
    assert!(made.is_err(), "a name that stands is refused");
    assert_eq!(fs::read_to_string(&sentinel).expect("the sentinel"), "kept");
}

#[test]
fn the_scratch_directory_leaves_a_root_replaced_under_its_name_and_an_entry_it_did_not_make() {
    let scratch = Scratch::new("replaced");
    scratch.client("client", PRINT);
    let (root, aside) = (scratch.root.clone(), scratch.root.with_extension("aside"));
    fs::rename(&root, &aside).expect("the root moved aside");
    fs::create_dir(&root).expect("another directory at the root's name");
    fs::write(root.join("client"), "kept").expect("a file at a name the fixture owns");
    let dropped = panic::catch_unwind(AssertUnwindSafe(|| drop(scratch)));
    assert!(dropped.is_err(), "the drop refuses another directory");
    assert_eq!(
        fs::read_to_string(root.join("client")).expect("the file"),
        "kept",
        "a root replaced under its name keeps its entry"
    );
    assert!(
        aside.join("client").is_file() && aside.join("home").is_dir(),
        "the directory moved aside stands as it was"
    );
    fs::remove_file(root.join("client")).expect("the file removed");
    fs::remove_file(aside.join("client")).expect("the stand-in removed");
    for dir in [root.clone(), aside.join("pipes"), aside.join("home"), aside] {
        fs::remove_dir(dir).expect("an empty directory removed");
    }

    let scratch = Scratch::new("foreign");
    let (root, foreign) = (scratch.root.clone(), scratch.path("home/foreign"));
    fs::create_dir(&foreign).expect("a directory that the fixture did not make");
    fs::write(foreign.join("kept"), "kept").expect("a file in it");
    let dropped = panic::catch_unwind(AssertUnwindSafe(|| drop(scratch)));
    assert!(
        dropped.is_err(),
        "the drop names the entry that keeps the root"
    );
    assert_eq!(
        fs::read_to_string(foreign.join("kept")).expect("the file"),
        "kept",
        "a directory that the fixture did not make is not entered"
    );
    assert!(
        !root.join("pipes").exists(),
        "the fixture's own empty directory is removed"
    );
    fs::remove_file(foreign.join("kept")).expect("the file removed");
    for dir in [foreign, root.join("home"), root] {
        fs::remove_dir(dir).expect("an empty directory removed");
    }
}

#[test]
fn an_answer_goes_to_the_pipe_that_the_fixture_made_and_to_no_other_file_at_its_name() {
    let scratch = Scratch::new("renamed");
    let pipe = scratch.pipe("tls-key");
    let refused = |pipe: &Pipe| {
        let written = answer(pipe, b"an answer".to_vec()).ended();
        written.map_err(|error| error.kind())
    };
    fs::rename(&pipe.path, scratch.own("pipes/aside")).expect("the pipe moved aside");
    fs::write(&pipe.path, "kept").expect("a file at the pipe's name");
    assert_eq!(refused(&pipe), Err(io::ErrorKind::InvalidInput));
    assert_eq!(
        fs::read_to_string(&pipe.path).expect("the file"),
        "kept",
        "a file at the pipe's name takes no byte"
    );
    fs::remove_file(&pipe.path).expect("the file removed");

    let other = scratch.fifo("pipes/other");
    fs::rename(&other.path, &pipe.path).expect("another pipe at the pipe's name");
    let reader = {
        let path = pipe.path.clone();
        thread::spawn(move || fs::read(path))
    };
    assert_eq!(refused(&pipe), Err(io::ErrorKind::InvalidInput));
    assert_eq!(
        reader.join().expect("the reader").expect("the read"),
        b"",
        "another pipe at the pipe's name takes no byte"
    );
}

#[test]
fn a_client_that_cannot_start_gives_start() {
    let scratch = Scratch::new("start");
    let home = scratch.home();
    fault(
        guarded(&scratch.path("absent"), &home).read("tls-key", Kind::Sealed),
        Fault::Start,
    );
    let client = scratch.client("client", PRINT);
    let homeless = guarded(&client, &scratch.path("absent"));
    fault(homeless.read("tls-key", Kind::Sealed), Fault::Start);
    fs::set_permissions(&client, Permissions::from_mode(0o600)).expect("the stand-in's mode");
    fault(
        guarded(&client, &home).read("tls-key", Kind::Sealed),
        Fault::Start,
    );
}

#[test]
fn the_bound_is_16_kib() {
    assert_eq!(BOUND, 16_384);
}

#[test]
fn each_fault_has_its_own_bare_word() {
    let words: BTreeSet<&str> = WORDS.iter().map(|&(fault, _)| fault.word()).collect();
    assert_eq!(words.len(), WORDS.len(), "eight words, one for each fault");
    for (fault, word) in WORDS {
        assert_eq!(fault.word(), word);
        assert!(
            word.bytes().all(|byte| byte.is_ascii_lowercase()),
            "{word} is a bare word"
        );
    }
}

#[test]
fn a_reference_outside_the_grammar_starts_no_child_and_one_inside_it_reaches_the_client() {
    let scratch = Scratch::new("grammar");
    let client = scratch.client("client", &[MARK, PRINT].concat());
    let reader = guarded(&client, &scratch.home());
    let marker = scratch.path("marker");
    let outside = [
        "-x", "--name", "", "a b", "a;b", "a$b", "\u{e4}", "a\nb", "a\0b", "a'b", "a*b",
    ];
    for reference in outside {
        fault(reader.read(reference, Kind::Plain), Fault::Reference);
        assert!(!marker.exists(), "no child started for {reference:?}");
    }
    let inside = |byte: &u8| byte.is_ascii_alphanumeric() || b"_./-".contains(byte);
    for other in (0..=0x7F_u8).filter(|byte| !inside(byte)).map(char::from) {
        for reference in [
            format!("{other}ab"),
            format!("a{other}b"),
            format!("ab{other}"),
        ] {
            fault(reader.read(&reference, Kind::Plain), Fault::Reference);
            assert!(!marker.exists(), "no child started for {reference:?}");
        }
    }
    let every: String = (0..=0x7F_u8).filter(inside).map(char::from).collect();
    let every = format!("a{every}");
    assert_eq!(every.len(), 67, "each byte of the grammar behind a letter");
    for (reference, value) in [
        ("a_b.c/d-e", "nested"),
        ("/tod/tls-key", "rooted"),
        ("Tod/TLS-Key_2.pem", "mixed"),
        (every.as_str(), "every"),
    ] {
        let writer = answer(&scratch.pipe(reference), parameter("String", value));
        let read = reader
            .read(reference, Kind::Plain)
            .expect("a reference inside the grammar");
        written(writer);
        assert_eq!(
            read.as_str(),
            value,
            "the stand-in printed the pipe of {reference}"
        );
    }
    assert!(
        marker.exists(),
        "the stand-in started for a reference inside the grammar"
    );
}

#[test]
fn the_child_gets_the_fixed_arguments_the_region_and_the_reference_in_order() {
    let scratch = Scratch::new("arguments");
    let report = "for argument; do printf '%s\\n' \"$argument\"; done > \"{root}/arguments\"\n";
    let client = scratch.client("client", &[report, PRINT].concat());
    let writer = answer(&scratch.pipe("tod/tls-key"), parameter(SECURE, "value"));
    let value = guarded(&client, &scratch.home()).read("tod/tls-key", Kind::Sealed);
    written(writer);
    assert_eq!(value.expect("the value").as_str(), "value");

    let due = [
        "ssm",
        "get-parameter",
        "--with-decryption",
        "--output",
        "json",
        "--no-cli-pager",
        "--cli-connect-timeout",
        "2",
        "--cli-read-timeout",
        "5",
        "--region",
        REGION,
        "--name",
        "tod/tls-key",
    ];
    assert_eq!(
        ARGUMENTS[..],
        due[..11],
        "the constant names the client's arguments"
    );
    let report = fs::read_to_string(scratch.path("arguments")).expect("the stand-in's arguments");
    assert_eq!(report.lines().collect::<Vec<_>>(), due);
    assert_eq!(report.lines().count(), ARGUMENTS.len() + 3);
}

#[test]
fn the_child_gets_the_fixed_environment_and_runs_in_home() {
    const CASE: &str = "the_child_gets_the_fixed_environment_and_runs_in_home";
    if std::env::var_os(PIPED).is_none() {
        let ran = Command::new(std::env::current_exe().expect("the test binary"))
            .args(["--exact", CASE, "--nocapture"])
            .env(PIPED, "1")
            .stdin(Stdio::piped())
            .output()
            .expect("the case's child starts");
        let out = String::from_utf8_lossy(&ran.stdout);
        assert!(
            ran.status.success() && out.contains("test result: ok. 1 passed"),
            "the case passes in a process whose standard input is a pipe: {out}"
        );
        return;
    }
    let input = fs::read_link("/proc/self/fd/0").expect("the case's standard input");
    assert!(
        input.to_string_lossy().starts_with("pipe:"),
        "the control: the caller's standard input is a pipe"
    );
    let scratch = Scratch::new("environment");
    let report = "/bin/cat /proc/$$/environ > \"{root}/environ\"\npwd -P > \"{root}/directory\"\n/usr/bin/readlink /proc/$$/fd/0 /proc/$$/fd/2 > \"{root}/descriptors\"\n";
    let client = scratch.client("client", &[report, PRINT].concat());
    let home = scratch.home();
    let writer = answer(&scratch.pipe("tls-key"), parameter(SECURE, "value"));
    let value = guarded(&client, &home).read("tls-key", Kind::Sealed);
    written(writer);
    assert_eq!(value.expect("the value").as_str(), "value");

    let fixed = [
        ("AWS_CONFIG_FILE", "/dev/null"),
        ("AWS_SHARED_CREDENTIALS_FILE", "/dev/null"),
        ("AWS_METADATA_SERVICE_NUM_ATTEMPTS", "1"),
        ("AWS_METADATA_SERVICE_TIMEOUT", "1"),
        ("AWS_MAX_ATTEMPTS", "1"),
        ("AWS_CLI_SESSION_ID_DISABLED", "true"),
        ("BOTO_CONFIG", "/dev/null"),
    ];
    assert_eq!(
        ENVIRONMENT, fixed,
        "the constant names the fixed environment"
    );
    let mut due: BTreeMap<OsString, OsString> = fixed
        .iter()
        .map(|&(name, value)| (name.into(), value.into()))
        .collect();
    due.insert("HOME".into(), home.clone().into_os_string());
    let environ = fs::read(scratch.path("environ")).expect("the stand-in's environment");
    let entries: Vec<&[u8]> = environ
        .split(|&byte| byte == 0)
        .filter(|entry| !entry.is_empty())
        .collect();
    let held: BTreeMap<OsString, OsString> = entries
        .iter()
        .map(|entry| {
            let at = entry
                .iter()
                .position(|&byte| byte == b'=')
                .expect("NAME=value");
            let (name, value) = (&entry[..at], &entry[at + 1..]);
            (
                OsStr::from_bytes(name).to_owned(),
                OsStr::from_bytes(value).to_owned(),
            )
        })
        .collect();
    assert_eq!(entries.len(), held.len(), "each name once");
    assert_eq!(held, due);

    let own: Vec<OsString> = std::env::vars_os()
        .map(|(name, _)| name)
        .filter(|name| !due.contains_key(name))
        .collect();
    assert!(
        !own.is_empty(),
        "the control: the case's environment holds names beyond the fixed ones"
    );
    assert!(own.iter().all(|name| !held.contains_key(name)));

    let descriptors =
        fs::read_to_string(scratch.path("descriptors")).expect("the stand-in's descriptors");
    assert_eq!(
        descriptors, "/dev/null\n/dev/null\n",
        "standard input and standard error are the null device"
    );
    let directory =
        fs::read_to_string(scratch.path("directory")).expect("the stand-in's directory");
    let directory = directory.strip_suffix('\n').expect("one line");
    assert_eq!(
        Path::new(directory),
        fs::canonicalize(&home).expect("the home directory")
    );
}

#[test]
fn after_a_read_no_file_holds_the_key() {
    let scratch = Scratch::new("files");
    let client = scratch.client("client", PRINT);
    let (home, key) = (scratch.home(), Key::new());
    let writer = answer(&scratch.pipe("tls-key"), parameter(SECURE, &key.pem));
    let value = guarded(&client, &home)
        .read("tls-key", Kind::Sealed)
        .expect("the sealed value");
    written(writer);
    assert!(value.as_str() == key.pem, "the value equals the key's text");

    let needles = key.needles();
    let pipes = [scratch.path("pipes/tls-key")];
    assert_eq!(
        holding(&scratch.root, &pipes, &needles),
        Vec::<PathBuf>::new()
    );
    assert_eq!(holding(&home, &[], &needles), Vec::<PathBuf>::new());
    let control = home.join("control");
    for needle in &needles {
        fs::write(&control, needle).expect("the control's file");
        let found = holding(&scratch.root, &pipes, std::slice::from_ref(needle));
        fs::remove_file(&control).expect("the control's file removed");
        assert_eq!(
            found,
            std::slice::from_ref(&control),
            "the control: the search finds the key's spelling"
        );
    }
    let outside = scratch.own("outside");
    fs::write(&outside, &needles[0]).expect("a file outside the home");
    std::os::unix::fs::symlink(&outside, home.join("link")).expect("a link in the home");
    let scanned = panic::catch_unwind(|| holding(&home, &[], &needles));
    assert!(scanned.is_err(), "the control: the search refuses a link");
    fs::remove_file(home.join("link")).expect("the link removed");
    scratch.fifo("home/stray");
    let scanned = panic::catch_unwind(|| holding(&home, &[], &needles));
    assert!(
        scanned.is_err(),
        "the control: the search refuses a pipe of no case"
    );
}

const FRONT: &str = "https://front.invalid/stage";

const REQUEST: &str = r#"{"v":1,"command":"status"}"#;

/// The stand-in copies `pipes/operator` to stdout as the operator response.
const CALL: &str = "/bin/cat \"{root}/pipes/operator\"\n";

fn operated(read: Result<Operated, Fault>) -> Operated {
    read.expect("the operator child's end")
}

#[test]
fn operate_hands_the_child_its_fixed_words_and_the_fixed_environment() {
    const CASE: &str = "operate_hands_the_child_its_fixed_words_and_the_fixed_environment";
    if std::env::var_os(PIPED).is_none() {
        let ran = Command::new(std::env::current_exe().expect("the test binary"))
            .args(["--exact", CASE, "--nocapture"])
            .env(PIPED, "1")
            .stdin(Stdio::piped())
            .output()
            .expect("the case's child starts");
        let out = String::from_utf8_lossy(&ran.stdout);
        assert!(
            ran.status.success() && out.contains("test result: ok. 1 passed"),
            "the case passes in a process whose standard input is a pipe: {out}"
        );
        return;
    }
    let scratch = Scratch::new("operator-words");
    let report = "for argument; do printf '%s\\n' \"$argument\"; done > \"{root}/arguments\"\n/bin/cat /proc/$$/environ > \"{root}/environ\"\n/usr/bin/readlink /proc/$$/fd/0 /proc/$$/fd/2 > \"{root}/descriptors\"\n";
    let client = scratch.client("client", &[report, CALL].concat());
    let home = scratch.home();
    let writer = answer(&scratch.pipe("operator"), b"the answer".to_vec());
    let ended = operated(guarded(&client, &home).operate(FRONT, REQUEST));
    written(writer);
    assert_eq!(ended.0, Some(0));
    assert_eq!(&**ended.1, b"the answer");

    let fixed = "tod-front operator --output json --no-cli-pager --cli-connect-timeout 2 --cli-read-timeout 30 --region";
    assert_eq!(
        OPERATOR_ARGUMENTS.join(" "),
        fixed,
        "the constant names the words"
    );
    let mut due: Vec<&str> = fixed.split(' ').collect();
    due.extend([REGION, "--endpoint-url", FRONT, "--cli-input-json", REQUEST]);
    let report = fs::read_to_string(scratch.path("arguments")).expect("the stand-in's arguments");
    assert_eq!(report.lines().collect::<Vec<_>>(), due);

    let mut fixed: Vec<String> = ENVIRONMENT
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    fixed.push(format!("HOME={}", home.display()));
    let environ = fs::read_to_string(scratch.path("environ")).expect("the stand-in's environment");
    let mut held: Vec<&str> = environ
        .split('\0')
        .filter(|entry| !entry.is_empty())
        .collect();
    held.sort_unstable();
    fixed.sort_unstable();
    assert_eq!(
        held, fixed,
        "the fixed environment with HOME, each name once"
    );
    let descriptors =
        fs::read_to_string(scratch.path("descriptors")).expect("the stand-in's descriptors");
    assert_eq!(
        descriptors, "/dev/null\n/dev/null\n",
        "standard input and standard error are the null device"
    );
}

#[test]
fn operate_writes_the_model_where_the_client_looks_and_removes_it() {
    let scratch = Scratch::new("operator-model");
    let report = "/bin/cat \"$HOME/.aws/models/tod-front/2026-12-19/service-2.json\" > \"{root}/model\"\n/bin/ls -A \"$HOME/.aws/models\" > \"{root}/models\"\n";
    let client = scratch.client("client", &[report, CALL].concat());
    let home = scratch.home();
    let writer = answer(&scratch.pipe("operator"), Vec::new());
    let ended = operated(guarded(&client, &home).operate(FRONT, REQUEST));
    written(writer);
    assert_eq!(ended.0, Some(0));
    assert_eq!(
        MODEL_PATH,
        ".aws/models/tod-front/2026-12-19/service-2.json"
    );
    let model = fs::read(scratch.path("model")).expect("the model the child read");
    assert_eq!(
        model,
        MODEL.as_bytes(),
        "the child reads the constant's bytes"
    );
    let models = fs::read_to_string(scratch.path("models")).expect("the listing");
    assert_eq!(models, "tod-front\n", "one model under .aws/models");
    let entries = fs::read_dir(&home).expect("the home").count();
    assert_eq!(entries, 0, "behind the call the home holds no entry");

    let model: serde_json::Value = serde_json::from_str(MODEL).expect("the model is JSON");
    let rows = [
        ("/metadata/protocol", "rest-json"),
        ("/metadata/signatureVersion", "v4"),
        ("/metadata/signingName", "execute-api"),
        ("/metadata/endpointPrefix", "execute-api"),
        ("/metadata/apiVersion", "2026-12-19"),
        ("/operations/Operator/http/method", "POST"),
        ("/operations/Operator/http/requestUri", "/v1/operator"),
        ("/operations/Operator/input/shape", "OperatorRequest"),
        ("/operations/Operator/output/shape", "OperatorAnswer"),
        ("/shapes/OperatorRequest/members/v/shape", "Integer"),
        ("/shapes/OperatorRequest/members/command/shape", "String"),
        ("/shapes/OperatorRequest/members/task/shape", "String"),
        ("/shapes/OperatorRequest/members/kind/shape", "String"),
        ("/shapes/OperatorRequest/members/id/shape", "String"),
        ("/shapes/OperatorRequest/members/source/shape", "String"),
        ("/shapes/OperatorAnswer/members/v/shape", "Integer"),
        ("/shapes/OperatorAnswer/members/exit/shape", "Integer"),
        ("/shapes/OperatorAnswer/members/out/shape", "Lines"),
        ("/shapes/OperatorAnswer/members/err/shape", "Lines"),
        ("/shapes/Lines/type", "list"),
        ("/shapes/Lines/member/shape", "String"),
        ("/shapes/Integer/type", "integer"),
        ("/shapes/String/type", "string"),
    ];
    for (pointer, value) in rows {
        assert_eq!(model.pointer(pointer), Some(&json!(value)), "{pointer}");
    }
    let names = |pointer: &str| -> Vec<String> {
        let members = model
            .pointer(pointer)
            .and_then(serde_json::Value::as_object);
        members.expect("members").keys().cloned().collect()
    };
    assert_eq!(names("/operations"), ["Operator"]);
    assert_eq!(
        names("/shapes/OperatorRequest/members"),
        ["command", "id", "kind", "source", "task", "v"]
    );
    assert_eq!(
        names("/shapes/OperatorAnswer/members"),
        ["err", "exit", "out", "v"]
    );
    assert!(!MODEL.contains("://"), "the model names no address");
}

#[test]
fn operate_refuses_a_home_that_holds_an_alias_a_model_or_a_link() {
    let scratch = Scratch::new("operator-steered");
    let client = scratch.client("client", &[MARK, CALL].concat());
    let (home, marker) = (scratch.home(), scratch.path("marker"));
    let reader = guarded(&client, &home);
    for tail in [
        "home/.aws",
        "home/.aws/cli",
        "home/.aws/models",
        "elsewhere",
    ] {
        scratch.own(tail);
    }
    let listing = |dir: &Path| -> BTreeSet<PathBuf> {
        let mut found = BTreeSet::new();
        let mut open = vec![dir.to_path_buf()];
        while let Some(dir) = open.pop() {
            for entry in fs::read_dir(&dir).expect("a directory") {
                let path = entry.expect("an entry").path();
                if fs::symlink_metadata(&path).expect("a kind").is_dir() {
                    open.push(path.clone());
                }
                found.insert(path);
            }
        }
        found
    };
    fs::create_dir_all(home.join(".aws/cli")).expect("the client's directory");
    fs::write(home.join(".aws/cli/alias"), "[toplevel]\n").expect("an alias file");
    let before = listing(&home);
    fault_of(reader.operate(FRONT, REQUEST), Fault::Home);
    assert!(!marker.exists(), "no child started beside an alias file");
    assert_eq!(
        listing(&home),
        before,
        "nothing written beside an alias file"
    );
    fs::remove_file(home.join(".aws/cli/alias")).expect("the alias file removed");

    fs::create_dir(home.join(".aws/models")).expect("a models directory");
    let before = listing(&home);
    fault_of(reader.operate(FRONT, REQUEST), Fault::Home);
    assert!(
        !marker.exists(),
        "no child started beside a models directory"
    );
    assert_eq!(
        listing(&home),
        before,
        "nothing written beside a models directory"
    );
    fs::remove_dir(home.join(".aws/models")).expect("the models directory removed");
    fs::remove_dir(home.join(".aws/cli")).expect("the client's directory removed");
    let before = listing(&home);
    fault_of(reader.operate(FRONT, REQUEST), Fault::Home);
    assert!(!marker.exists(), "no child started beside an empty .aws");
    assert_eq!(listing(&home), before, "an empty .aws stays as it stood");
    fs::remove_dir(home.join(".aws")).expect("the directory removed");

    let elsewhere = scratch.path("elsewhere");
    fs::create_dir(&elsewhere).expect("a directory");
    let linked = scratch.own("linked");
    std::os::unix::fs::symlink(&elsewhere, &linked).expect("a link to a directory");
    fault_of(
        guarded(&client, &linked).operate(FRONT, REQUEST),
        Fault::Home,
    );
    assert!(
        !marker.exists(),
        "no child started in a home that is a link"
    );
    assert_eq!(
        listing(&elsewhere),
        BTreeSet::new(),
        "nothing written behind a link"
    );

    let writer = answer(&scratch.pipe("operator"), Vec::new());
    let control = reader.operate(FRONT, REQUEST);
    written(writer);
    assert_eq!(operated(control).0, Some(0), "the control: an empty home");
    assert!(marker.exists(), "the control's child started");
}

fn fault_of(read: Result<Operated, Fault>, due: Fault) {
    assert_eq!(read.err(), Some(due));
}

#[test]
fn each_end_of_an_operator_child_reads_as_its_status_or_its_fault() {
    let scratch = Scratch::new("operator-ends");
    let home = scratch.home();
    let fresh = || {
        let _ = fs::remove_file(scratch.path("pipes/operator"));
        scratch.pipe("operator")
    };
    let exits = |status: u8| {
        let body = format!("{PID}{CALL}exit {status}\n");
        scratch.client(&format!("client-{status}"), &body)
    };
    let past = vec![b'x'; OPERATOR_BOUND + 1];
    let whole = vec![b'y'; OPERATOR_BOUND];
    let rows: [(u8, Vec<u8>, Result<Operated, Fault>); 6] = [
        (0, b"zero".to_vec(), Ok(ended(Some(0), b"zero"))),
        (254, Vec::new(), Ok(ended(Some(254), b""))),
        (7, b"seven".to_vec(), Ok(ended(Some(7), b"seven"))),
        (0, whole.clone(), Ok(ended(Some(0), &whole))),
        (0, past.clone(), Err(Fault::Long)),
        (254, past, Err(Fault::Long)),
    ];
    assert_eq!(OPERATOR_BOUND, 1_048_576);
    for (status, output, due) in rows {
        let client = exits(status);
        let length = output.len();
        let writer = answer(&fresh(), output);
        let read = guarded(&client, &home).operate(FRONT, REQUEST);
        let _ = writer.ended();
        assert!(read == due, "status {status} behind {length} bytes");
        assert!(gone(scratch.pid()), "the reader reaped the stand-in");
        assert_eq!(fs::read_dir(&home).expect("the home").count(), 0);
    }

    let killed = scratch.client("client-killed", &[PID, "kill -9 $$\n"].concat());
    let read = guarded(&killed, &home).operate(FRONT, REQUEST);
    assert!(read == Ok(ended(None, b"")), "a signal reads no status");
    assert!(gone(scratch.pid()), "the reader reaped the stand-in");

    let killed = scratch.client(
        "client-killed",
        &[PID, "printf signalled\nkill -9 $$\n"].concat(),
    );
    let read = guarded(&killed, &home).operate(FRONT, REQUEST);
    assert!(
        read == Ok(ended(None, b"signalled")),
        "a signal reads no status"
    );
    assert!(gone(scratch.pid()), "the reader reaped the stand-in");

    let absent = scratch.path("absent");
    fault_of(
        guarded(&absent, &home).operate(FRONT, REQUEST),
        Fault::Start,
    );
    assert_eq!(fs::read_dir(&home).expect("the home").count(), 0);
    let unrunnable = scratch.client("client-unrunnable", CALL);
    fs::set_permissions(&unrunnable, fs::Permissions::from_mode(0o600)).expect("the mode");
    let read = guarded(&unrunnable, &home).operate(FRONT, REQUEST);
    fault_of(read, Fault::Start);
    assert_eq!(
        fs::read_dir(&home).expect("the home").count(),
        0,
        "the model removed"
    );

    let kept = "/bin/mkdir -p \"$HOME/.aws/cli/cache\" \"$HOME/own\"\n";
    let keeps = scratch.client("client-keeps", &[kept, CALL].concat());
    let writer = answer(&fresh(), b"kept".to_vec());
    let read = guarded(&keeps, &home).operate(FRONT, REQUEST);
    written(writer);
    assert!(
        read == Ok(ended(Some(0), b"kept")),
        "a client's own entries leave the end"
    );
    assert!(home.join("own").is_dir() && home.join(".aws/cli/cache").is_dir());
    assert!(
        !home.join(".aws/models").exists(),
        "the model's directories removed"
    );
    fault_of(guarded(&keeps, &home).operate(FRONT, REQUEST), Fault::Home);
    assert!(
        home.join(".aws/cli/cache").is_dir(),
        "a held .aws stays as it stood"
    );
    fs::remove_dir_all(home.join(".aws")).expect("the client's entries removed");
    fs::remove_dir(home.join("own")).expect("the client's entry removed");

    let started = scratch.fifo("late-pid");
    let body = ["echo $$ > \"{root}/late-pid\"\nexec ", CALL].concat();
    let late = scratch.client("client-late", &body);
    let seen = Arc::new(Mutex::new(String::new()));
    let wait: Wait = {
        let (path, seen) = (started.path.clone(), Arc::clone(&seen));
        Box::new(move |_: &Ended, _: Duration| {
            let mut line = String::new();
            let _ = File::open(&path).and_then(|file| BufReader::new(file).read_line(&mut line));
            *seen.lock().expect("the record") = line;
            false
        })
    };
    let reader = Reader::new(late, REGION.to_owned(), home.clone(), GUARD, wait);
    fault_of(reader.operate(FRONT, REQUEST), Fault::Late);
    let pid = seen.lock().expect("the record").trim().parse::<u32>();
    assert!(
        gone(pid.expect("the stand-in ran while the wait judged it")),
        "the reader killed and reaped the stand-in"
    );
    assert_eq!(fs::read_dir(&home).expect("the home").count(), 0);
}

fn ended(status: Option<i32>, output: &[u8]) -> Operated {
    (status, Zeroizing::new(output.to_vec()))
}

const EVENT_BYTES: &[u8] = b"{\"v\":1,\r\n\"id\":\"\xff\"}\r\n";

const EVENT_CALL: &str = "/bin/cat \"$HOME/event\" > \"{root}/event\"\n/bin/cat \"$HOME/.aws/models/tod-front/2026-12-19/service-2.json\" > \"{root}/model\"\n/bin/ls -A \"$HOME\" > \"{root}/entries\"\n";

#[test]
fn post_hands_the_child_the_event_as_a_file_and_the_null_device_for_its_error_text() {
    const CASE: &str =
        "post_hands_the_child_the_event_as_a_file_and_the_null_device_for_its_error_text";
    const MASKED: &str = "TOD_READS_MASKED";
    if std::env::var_os(MASKED).is_none() {
        let ran = Command::new("/bin/sh")
            .args(["-c", "umask 022 && exec \"$0\" \"$@\""])
            .arg(std::env::current_exe().expect("the test binary"))
            .args(["--exact", CASE, "--nocapture"])
            .env(MASKED, "1")
            .output()
            .expect("the case's child starts");
        let out = String::from_utf8_lossy(&ran.stdout);
        assert!(
            ran.status.success() && out.contains("test result: ok. 1 passed"),
            "the case passes under the mask 022: {out}"
        );
        return;
    }
    let scratch = Scratch::new("intake-words");
    let report = "for argument; do printf '%s\\n' \"$argument\"; done > \"{root}/arguments\"\n/bin/cat /proc/$$/environ > \"{root}/environ\"\n/usr/bin/readlink /proc/$$/cwd /proc/$$/fd/0 /proc/$$/fd/2 > \"{root}/descriptors\"\n/usr/bin/stat -L -c %a \"$HOME/event\" > \"{root}/modes\"\necho told >&2\n";
    let client = scratch.client("client", &[report, EVENT_CALL, CALL, "exit 254\n"].concat());
    let home = scratch.home();
    let writer = answer(&scratch.pipe("operator"), b"the answer".to_vec());
    let posted = guarded(&client, &home).post(FRONT, None, EVENT_BYTES);
    written(writer);
    assert_eq!(posted, Ok(ended(Some(254), b"the answer")));
    let read = |name: &str| fs::read_to_string(scratch.path(name)).expect("a report");

    let fixed = "tod-front intake --output json --no-cli-pager --cli-connect-timeout 2 --cli-read-timeout 30 --event fileb://event --region";
    assert_eq!(INTAKE_ARGUMENTS.join(" "), fixed);
    let mut words: Vec<&str> = fixed.split(' ').collect();
    words.extend([REGION, "--endpoint-url", FRONT]);
    assert_eq!(read("arguments").lines().collect::<Vec<_>>(), words);
    assert_eq!(read("modes"), "600\n", "the copy");
    let environ = read("environ");
    let mut held: Vec<&str> = environ.split_terminator('\0').collect();
    held.sort_unstable();
    let fixed = ENVIRONMENT
        .iter()
        .map(|(name, value)| format!("{name}={value}"));
    let mut fixed: Vec<String> = fixed.chain([format!("HOME={}", home.display())]).collect();
    fixed.sort_unstable();
    assert_eq!(held, fixed);

    assert_eq!(
        fs::read(scratch.path("event")).expect("the copy"),
        EVENT_BYTES
    );
    assert_eq!(read("model"), INTAKE_MODEL, "the model of the intake");
    assert_eq!(read("entries"), ".aws\nevent\n", "no file of another name");
    let home = home.display();
    let descriptors = format!("{home}\n/dev/null\n/dev/null\n");
    assert_eq!(read("descriptors"), descriptors);
    let entries = fs::read_dir(scratch.home()).expect("the home").count();
    assert_eq!(entries, 0, "behind the call the home holds no entry");
}

#[test]
fn post_with_a_path_word_changes_the_models_request_path_alone() {
    let scratch = Scratch::new("intake-path");
    let report = "printf '%s\\0' \"$@\" > \"{root}/arguments\"\n/usr/bin/sort -z /proc/$$/environ > \"{root}/environ\"\n";
    let client = scratch.client("client", &[report, EVENT_CALL].concat());
    let home = scratch.home();
    let handed = |word: Option<&str>| {
        let posted = guarded(&client, &home).post(FRONT, word, EVENT_BYTES);
        assert_eq!(posted, Ok(ended(Some(0), b"")), "{word:?}");
        ["arguments", "environ", "entries", "event"]
            .map(|name| fs::read(scratch.path(name)).expect("a report"))
    };
    let bare = handed(None);
    let longest = "b".repeat(64);
    for word in ["beta", "b-2", "--help", &longest] {
        assert_eq!(handed(Some(word)), bare, "{word}");
        let model = fs::read_to_string(scratch.path("model")).expect("the call's model");
        let model: serde_json::Value = serde_json::from_str(&model).expect("the model is JSON");
        let mut due: serde_json::Value = serde_json::from_str(INTAKE_MODEL).expect("JSON");
        due["operations"]["Intake"]["http"]["requestUri"] = format!("/v1/intake/{word}").into();
        assert_eq!(model, due, "{word}");
    }
}

#[test]
fn the_intake_model_holds_one_operation_with_the_event_as_its_payload() {
    let model: serde_json::Value = serde_json::from_str(INTAKE_MODEL).expect("the model is JSON");
    let operator: serde_json::Value = serde_json::from_str(MODEL).expect("the model is JSON");
    assert_eq!(model["metadata"], operator["metadata"]);
    let integer = json!({"shape": "Integer"});
    let status = json!({"shape": "Integer", "location": "statusCode"});
    let operations = json!({"Intake": {
        "name": "Intake",
        "http": {"method": "POST", "requestUri": "/v1/intake"},
        "input": {"shape": "IntakeRequest"},
        "output": {"shape": "IntakeAnswer"},
    }});
    let answer = json!({
        "type": "structure",
        "members": {"status": status, "answer": {"shape": "Body"}},
        "payload": "answer",
    });
    let shapes = json!({
        "IntakeRequest": {
            "type": "structure",
            "required": ["event"],
            "members": {"event": {"shape": "Bytes"}},
            "payload": "event",
        },
        "IntakeAnswer": answer,
        "Body": {"type": "structure", "members": {"v": integer}},
        "Bytes": {"type": "blob"},
        "Integer": {"type": "integer"},
    });
    assert_eq!(model["operations"], operations);
    assert_eq!(model["shapes"], shapes);
}

#[test]
fn each_end_of_an_intake_child_leaves_no_entry_in_the_home() {
    let scratch = Scratch::new("intake-ends");
    let home = scratch.home();
    let entries = || fs::read_dir(&home).expect("the home").count();
    let post = |client: &Path| guarded(client, &home).post(FRONT, None, EVENT_BYTES);
    let told = scratch.client("client-told", &[PID, "echo told >&2\nexit 7\n"].concat());
    assert_eq!(post(&told), Ok(ended(Some(7), b"")));
    assert_eq!(entries(), 0);
    let killed = scratch.client(
        "client-killed",
        &[PID, "echo told >&2\nkill -9 $$\n"].concat(),
    );
    assert_eq!(post(&killed), Ok(ended(None, b"")));
    assert_eq!(entries(), 0);
    let past = format!("/usr/bin/head -c {} /dev/zero\n", OPERATOR_BOUND + 1);
    let past = scratch.client("client-past", &past);
    assert_eq!(post(&past).err(), Some(Fault::Long));
    assert_eq!(entries(), 0);
    let absent = scratch.path("absent");
    assert_eq!(post(&absent).err(), Some(Fault::Start));
    let unrunnable = scratch.client("client-unrunnable", CALL);
    fs::set_permissions(&unrunnable, fs::Permissions::from_mode(0o600)).expect("the mode");
    assert_eq!(post(&unrunnable).err(), Some(Fault::Start));
    assert_eq!(entries(), 0, "the model and the copy removed");
    let marked = scratch.client("client-marked", MARK);
    let wait: Wait = Box::new(|_: &Ended, _: Duration| false);
    let late = Reader::new(marked.clone(), REGION.to_owned(), home.clone(), GUARD, wait);
    assert_eq!(late.post(FRONT, None, EVENT_BYTES).err(), Some(Fault::Late));
    assert_eq!(entries(), 0);
    let _ = fs::remove_file(scratch.path("marker"));
    for name in [".aws", "event"] {
        let held = scratch.own(&format!("home/{name}"));
        fs::create_dir(&held).expect("an entry of the home");
        assert_eq!(post(&marked).err(), Some(Fault::Home), "{name}");
        assert_eq!(entries(), 1, "{name}: the entry stays and stands alone");
        fs::remove_dir(&held).expect("the entry removed");
    }
    let (held, target) = (scratch.own("home/event"), scratch.own("target"));
    fs::write(&target, b"kept").expect("a file outside the home");
    for linked in [false, true] {
        match linked {
            true => std::os::unix::fs::symlink(&target, &held).expect("a link"),
            false => fs::write(&held, b"kept").expect("a file"),
        }
        assert_eq!(post(&marked).err(), Some(Fault::Home), "a link: {linked}");
        assert_eq!(entries(), 1, "the entry stays and stands alone");
        let aim = fs::read_link(&held).ok();
        assert_eq!(aim, linked.then(|| target.clone()));
        assert_eq!(fs::read(&held).expect("its bytes"), b"kept");
        fs::remove_file(&held).expect("the entry removed");
    }
    assert!(
        !scratch.path("marker").exists(),
        "no child in a home that holds an entry"
    );
}
