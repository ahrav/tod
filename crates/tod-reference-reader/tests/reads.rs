//! `Reader` tests use `/bin/sh` stand-ins that read answers from per-reference named pipes.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::json;
use tod_reference_reader::{
    ARGUMENTS, BOUND, ENVIRONMENT, Ended, Fault, Kind, Reader, SEALED, Wait, Zeroizing,
};

const REGION: &str = "eu-north-1";

const GUARD: Duration = Duration::from_secs(60);

const WORDS: [(Fault, &str); 7] = [
    (Fault::Reference, "reference"),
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
}

impl Scratch {
    fn new(name: &str) -> Self {
        let root =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("reads-{name}-{}", process::id()));
        let _ = fs::remove_dir_all(&root);
        for tail in ["pipes", "home"] {
            fs::create_dir_all(root.join(tail)).expect("the scratch directory");
        }
        let text = root.to_str().expect("a UTF-8 scratch path");
        assert!(
            text.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"/._-".contains(&byte)),
            "a scratch path that a script holds inside double quotes as it stands"
        );
        Self { root }
    }

    fn path(&self, tail: &str) -> PathBuf {
        self.root.join(tail)
    }

    fn home(&self) -> PathBuf {
        self.path("home")
    }

    /// `Scratch::new` restricts path characters so `body` can embed `{root}` inside shell double quotes.
    fn client(&self, name: &str, body: &str) -> PathBuf {
        let root = self.root.to_str().expect("a UTF-8 scratch path");
        let path = self.path(name);
        let script = format!("#!/bin/sh\n{}", body.replace("{root}", root));
        fs::write(&path, script).expect("the stand-in");
        fs::set_permissions(&path, Permissions::from_mode(0o700)).expect("the stand-in's mode");
        path
    }

    /// The stand-in reads the answer for `reference` from this pipe.
    fn pipe(&self, reference: &str) -> PathBuf {
        let path = self.path("pipes").join(reference.trim_start_matches('/'));
        fs::create_dir_all(path.parent().expect("the pipe's directory"))
            .expect("the pipe's directory");
        fifo(&path);
        path
    }

    fn pid(&self) -> u32 {
        let text = fs::read_to_string(self.path("pid")).expect("the stand-in's process id");
        text.trim().parse().expect("a process id")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if !thread::panicking() {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

fn fifo(path: &Path) {
    let made = Command::new("mkfifo")
        .arg("-m")
        .arg("600")
        .arg(path)
        .status()
        .expect("mkfifo starts");
    assert!(made.success(), "mkfifo makes {}", path.display());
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

fn answer(pipe: &Path, bytes: Vec<u8>) -> JoinHandle<io::Result<()>> {
    let pipe = pipe.to_path_buf();
    thread::spawn(move || {
        OpenOptions::new()
            .write(true)
            .open(&pipe)?
            .write_all(&bytes)
    })
}

fn written(writer: JoinHandle<io::Result<()>>) {
    writer
        .join()
        .expect("the writer")
        .expect("the answer written");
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
        let (body, hex) = (base64(&self.raw), hex(&self.raw));
        let mut needles = vec![self.pem.clone().into_bytes(), body.clone().into_bytes()];
        needles.extend(body.as_bytes().chunks(64).map(<[u8]>::to_vec));
        needles.push(hex.to_ascii_uppercase().into_bytes());
        needles.push(hex.into_bytes());
        needles
    }
}

/// `holding` skips named pipes under `root` to avoid waiting for a writer.
fn holding(root: &Path, needles: &[Vec<u8>]) -> Vec<PathBuf> {
    let (mut found, mut open) = (Vec::new(), vec![root.to_path_buf()]);
    while let Some(directory) = open.pop() {
        for entry in fs::read_dir(&directory).expect("a directory") {
            let path = entry.expect("an entry").path();
            let kind = fs::symlink_metadata(&path)
                .expect("an entry's kind")
                .file_type();
            if kind.is_dir() {
                open.push(path);
            } else if kind.is_file() && holds(&fs::read(&path).expect("a file"), needles) {
                found.push(path);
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

#[test]
fn a_sealed_answer_reads_as_the_key_and_a_plain_answer_as_its_value() {
    let scratch = Scratch::new("good");
    let client = scratch.client("client", PRINT);
    let reader = guarded(&client, &scratch.home());
    let key = Key::new();

    let writer = answer(&scratch.pipe("tls-key"), parameter(SEALED, &key.pem));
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
}

#[test]
fn the_value_is_held_by_a_type_that_zeroes_it_on_drop() {
    let scratch = Scratch::new("zeroed");
    let client = scratch.client("client", PRINT);
    let key = Key::new();
    let writer = answer(&scratch.pipe("tls-key"), parameter(SEALED, &key.pem));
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
    let writer = answer(&scratch.pipe("tls-key"), parameter(SEALED, &key.pem));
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
    let _ = writer.join().expect("the writer");
    assert!(gone(scratch.pid()), "the reader reaped the stand-in");

    let writer = answer(&pipe, token.repeat(64 * BOUND / token.len()).into_bytes());
    quiet(
        fault(reader.read("tls-key", Kind::Plain), Fault::Long),
        &token,
    );
    let _ = writer.join().expect("the writer");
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
    let sealed = parameter(SEALED, &key.pem);
    let json = |value: serde_json::Value| serde_json::to_vec(&value).expect("an output");
    let outputs = [
        key.pem.clone().into_bytes(),
        Vec::new(),
        b"[]".to_vec(),
        json(json!({"Type": SEALED, "Value": key.pem})),
        json(json!({"Parameter": {"Type": SEALED}})),
        json(json!({"Parameter": {"Value": key.pem}})),
        json(json!({"Parameter": {"Type": SEALED, "Value": 7}})),
        json(json!({"Parameter": {"Type": null, "Value": key.pem}})),
        json(json!({"Parameter": [SEALED, key.pem]})),
        json(json!([{"Type": SEALED, "Value": key.pem}])),
        json(json!([[SEALED, key.pem]])),
        [sealed.as_slice(), b"x"].concat(),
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
}

struct Judged {
    line: String,
    ran: bool,
    deadline: Duration,
}

#[test]
fn a_passed_deadline_gives_late_and_the_reader_kills_the_child() {
    let scratch = Scratch::new("late");
    fifo(&scratch.path("pid"));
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
fn a_child_that_closes_its_output_and_runs_on_gives_late_and_is_killed() {
    let scratch = Scratch::new("closed");
    fifo(&scratch.path("hold"));
    let body = "for name; do :; done\n/bin/cat \"{root}/pipes/$name\"\nexec >&-\nexec /bin/cat \"{root}/hold\" > /dev/null\n";
    let client = scratch.client("client", &[PID, body].concat());
    let pipe = scratch.pipe("tls-key");
    let writer = answer(&pipe, parameter(SEALED, "value"));
    let wait: Wait = Box::new(Ended::within);
    let deadline = Duration::from_millis(50);
    let reader = Reader::new(
        client.clone(),
        REGION.to_owned(),
        scratch.home(),
        deadline,
        wait,
    );
    fault(reader.read("tls-key", Kind::Sealed), Fault::Late);
    written(writer);
    assert!(
        gone(scratch.pid()),
        "the reader killed and reaped the stand-in"
    );

    let writer = answer(&pipe, parameter(SEALED, "value"));
    let release = answer(&scratch.path("hold"), Vec::new());
    let value = guarded(&client, &scratch.home()).read("tls-key", Kind::Sealed);
    written(writer);
    written(release);
    assert_eq!(
        value
            .expect("the control: a child that ends after its output reads")
            .as_str(),
        "value"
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
    assert_eq!(words.len(), WORDS.len(), "seven words, one for each fault");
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
    for (reference, value) in [("a_b.c/d-e", "nested"), ("/tod/tls-key", "rooted")] {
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
    let writer = answer(&scratch.pipe("tod/tls-key"), parameter(SEALED, "value"));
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
    let scratch = Scratch::new("environment");
    let report = "/bin/cat /proc/$$/environ > \"{root}/environ\"\npwd -P > \"{root}/directory\"\n/usr/bin/readlink /proc/$$/fd/0 /proc/$$/fd/2 > \"{root}/descriptors\"\n";
    let client = scratch.client("client", &[report, PRINT].concat());
    let home = scratch.home();
    let writer = answer(&scratch.pipe("tls-key"), parameter(SEALED, "value"));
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
    let writer = answer(&scratch.pipe("tls-key"), parameter(SEALED, &key.pem));
    let value = guarded(&client, &home)
        .read("tls-key", Kind::Sealed)
        .expect("the sealed value");
    written(writer);
    assert!(value.as_str() == key.pem, "the value equals the key's text");

    let needles = key.needles();
    assert_eq!(holding(&scratch.root, &needles), Vec::<PathBuf>::new());
    assert_eq!(holding(&home, &needles), Vec::<PathBuf>::new());
    let control = home.join("control");
    for needle in &needles {
        fs::write(&control, needle).expect("the control's file");
        let found = holding(&scratch.root, std::slice::from_ref(needle));
        fs::remove_file(&control).expect("the control's file removed");
        assert_eq!(
            found,
            std::slice::from_ref(&control),
            "the control: the search finds the key's spelling"
        );
    }
}
