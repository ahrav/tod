use std::collections::{BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions, Permissions, TryLockError};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;

use serde::Deserialize;
use tod_core::records::ContentHash;
use tod_listener_https::Action;
use tod_reference_reader::{Ended, Fault, Reader};

use crate::cli::CARRY_USAGE;
use crate::forward::{self, Client, Front};
use crate::operator::Exit;
use crate::serve::endpoints::object;
use crate::serve::setup::SINK_FLAGS;
use crate::triage::projects::worded;
use crate::{load, stores};

const UNNAMED: &str = "no front is named";
const UNLISTED: &str = "the directory did not read";
const UNRECORDED: &str = "the record did not read";
const ANOTHER: &str = "the record is another front's";
const ELSEWHERE: &str = "the record is another path's";
const LOCKED: &str = "another pass holds the record";
const ANSWERED: &str = "the front or the service answered with a refusal or an error";
const UNREAD: &str = "no answer was read";
const UNSENT: &str = "the client sent nothing";
const UNWRITTEN: &str = "the record did not take a line";
const UNCLEAN: &str = "the client's home was not removed";

const SUFFIX: &str = ".json";
const FORM: &str = "tod-carry 1 ";

const PIECE: usize = 4_096;
/// `LINE` admits the line end and a listed path: a directory of 4,094 bytes, `/`, and a name of 4,095 bytes.
const LINE: usize = "202  \n".len() + 64 + 4_094 + 1 + 4_095;

pub fn carry(
    directory: &Path,
    word: Option<&str>,
    values: [Option<OsString>; 2],
    client: Client,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Exit {
    if !word.is_none_or(worded) {
        let _ = writeln!(err, "{CARRY_USAGE}");
        return Exit::Usage;
    }
    let passed = pass(directory, word, values, client).and_then(|(line, last)| {
        let written = writeln!(out, "{line}").and_then(|()| out.flush());
        written.map_err(|_| "standard output failed")?;
        last.map_or(Ok(()), Err)
    });
    let Err(text) = passed else {
        return Exit::Ran;
    };
    let _ = writeln!(err, "tod carry: {text}");
    Exit::Failed
}

type Passed = (String, Option<&'static str>);

fn pass(
    directory: &Path,
    word: Option<&str>,
    values: [Option<OsString>; 2],
    client: Client,
) -> Result<Passed, &'static str> {
    let front = forward::front(values).ok_or(UNNAMED)?;
    let directory = directory.canonicalize().map_err(|_| UNLISTED)?;
    let files = listed(&directory).map_err(|_| UNLISTED)?;
    let mut record = Record::open(&directory, &front, word, &files)?;
    let post = poster(client, front, word);
    let (mut retired, mut posted, mut accepted, mut refused) = (0, 0, 0, 0);
    let (mut last, mut ended) = (None, None);
    for file in &files {
        let path = file.to_str().filter(|path| plain(path));
        if ended.is_some() && !path.is_some_and(|path| record.ruling.contains_key(path)) {
            continue;
        }
        let event = path.and_then(|path| Some((path, Event::read(&directory.join(path)).ok()?)));
        let Some((path, event)) = event else {
            last = Some(UNSENT);
            continue;
        };
        if record.retires(path, &event) {
            retired += 1;
            continue;
        }
        if ended.is_some() {
            continue;
        }
        let (end, cleanup_failed) = match event.above {
            true => (End::Above, false),
            false => post(&event.bytes),
        };
        if cleanup_failed {
            ended = Some(UNCLEAN);
        }
        posted += usize::from(!matches!(end, End::Above | End::Unsent));
        let (outcome, count) = match end {
            End::Accepted => ("202", &mut accepted),
            End::Above => ("over", &mut refused),
            End::Answered => {
                last = Some(ANSWERED);
                continue;
            }
            End::Unread => {
                ended.get_or_insert(UNREAD);
                continue;
            }
            End::Unsent => {
                ended.get_or_insert(UNSENT);
                continue;
            }
        };
        match record.write(&format!("{outcome} {} {path}\n", event.token)) {
            Ok(()) => *count += 1,
            Err(_) => ended = Some(UNWRITTEN),
        }
    }
    let files = files.len();
    let left = files - retired - accepted - refused;
    let line = format!(
        "carry files={files} retired={retired} posted={posted} accepted={accepted} refused={refused} left={left}"
    );
    Ok((line, ended.or(last)))
}

fn listed(directory: &Path) -> io::Result<BTreeSet<OsString>> {
    let (mut files, mut open) = (BTreeSet::new(), vec![directory.to_path_buf()]);
    while let Some(path) = open.pop() {
        let flags = SINK_FLAGS.ok_or(io::ErrorKind::Unsupported)?;
        let dir = match File::options().read(true).custom_flags(flags).open(&path) {
            Err(_) if path.is_symlink() => continue,
            opened => opened?,
        };
        let fd = format!("/proc/self/fd/{}", dir.as_raw_fd());
        if fs::read_link(&fd)? != path {
            continue;
        }
        let below = path.strip_prefix(directory).expect("a listed directory");
        for entry in fs::read_dir(fd)? {
            let entry = entry?;
            let (kind, name) = (entry.file_type()?, entry.file_name());
            if kind.is_dir() {
                open.push(path.join(name));
            } else if kind.is_file() && name.as_encoded_bytes().ends_with(SUFFIX.as_bytes()) {
                files.insert(below.join(name).into_os_string());
            }
        }
    }
    Ok(files)
}

fn plain(path: &str) -> bool {
    path.ends_with(SUFFIX) && !path.contains(char::is_control)
}

struct Event {
    bytes: Vec<u8>,
    above: bool,
    token: String,
}

impl Event {
    fn read(path: &Path) -> io::Result<Self> {
        let file = opened(OpenOptions::new().read(true), path)?;
        let (mut bytes, bound) = (Vec::new(), Action::Intake.bound());
        (&file).take(bound + 1).read_to_end(&mut bytes)?;
        let above = bytes.len() as u64 > bound;
        let token = match above {
            true => file.metadata()?.len().to_string(),
            false => {
                let digest = ContentHash::of(&bytes);
                digest.as_bytes().map(|byte| format!("{byte:02x}")).concat()
            }
        };
        Ok(Self {
            bytes,
            above,
            token,
        })
    }
}

struct Record {
    file: File,
    ruling: Ruling,
}

impl Record {
    fn open(
        directory: &Path,
        front: &Front,
        word: Option<&str>,
        files: &BTreeSet<OsString>,
    ) -> Result<Self, &'static str> {
        let mut options = OpenOptions::new();
        options.read(true).append(true).create(true).mode(0o600);
        let file = opened(&mut options, &stores::beside(directory, ".carried"));
        let file = file.and_then(|file| private(file, stores::run_user()?));
        let file = file.map_err(|_| UNRECORDED)?;
        file.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => LOCKED,
            TryLockError::Error(_) => UNRECORDED,
        })?;
        let path = word.map_or_else(String::new, |word| format!(" {word}"));
        let head = format!("{FORM}{} {}{path}\n", front.address, front.region);
        let bounds = [PIECE, LINE.max(head.len())];
        let (whole, ruling) = read(&file, bounds, front, word, files)?;
        let mut record = Self { file, ruling };
        let made = record.make(directory, whole, &head);
        made.map_err(|_| UNRECORDED)?;
        Ok(record)
    }

    fn make(&mut self, directory: &Path, whole: u64, head: &str) -> io::Result<()> {
        self.file.set_permissions(Permissions::from_mode(0o600))?;
        self.file.set_len(whole)?;
        match whole {
            0 => self.write(head),
            _ => self.file.sync_all(),
        }?;
        File::open(directory.join(".."))?.sync_all()
    }

    fn retires(&self, path: &str, event: &Event) -> bool {
        let digest = (!event.above).then_some(&event.token);
        let ruling = self.ruling.get(path);
        ruling.is_some_and(|token| token.as_ref() == digest)
    }

    fn write(&mut self, line: &str) -> io::Result<()> {
        let whole = self.file.metadata()?.len();
        let written = self.file.write_all(line.as_bytes());
        written
            .and_then(|()| self.file.sync_all())
            .inspect_err(|_| {
                let _ = self.file.set_len(whole);
            })
    }
}

fn private(file: File, user: u32) -> io::Result<File> {
    let held = file.metadata()?;
    let own = held.uid() == user && held.nlink() == 1 && held.mode() & 0o022 == 0;
    own.then_some(file)
        .ok_or(io::ErrorKind::PermissionDenied.into())
}

fn opened(options: &mut OpenOptions, path: &Path) -> io::Result<File> {
    let flags = SINK_FLAGS.ok_or(io::ErrorKind::Unsupported)?;
    let file = options.custom_flags(flags).open(path)?;
    let held = fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
    match held == path && file.metadata()?.is_file() {
        true => Ok(file),
        false => Err(io::ErrorKind::InvalidInput.into()),
    }
}

type Ruling = HashMap<String, Option<String>>;

fn read(
    record: impl Read,
    [piece, first]: [usize; 2],
    front: &Front,
    word: Option<&str>,
    files: &BTreeSet<OsString>,
) -> Result<(u64, Ruling), &'static str> {
    let mut record = BufReader::with_capacity(piece, record);
    let (mut whole, mut ruling, mut line) = (0, Ruling::new(), Vec::new());
    loop {
        line.clear();
        let bound = if whole == 0 { first } else { LINE };
        let mut bounded = record.by_ref().take(bound as u64 + 1);
        let read = bounded.read_until(b'\n', &mut line);
        let read = read.ok().filter(|read| *read <= bound).ok_or(UNRECORDED)?;
        let Some(text) = line.strip_suffix(b"\n") else {
            return Ok((whole, ruling));
        };
        let text = str::from_utf8(text).map_err(|_| UNRECORDED)?;
        if whole > 0 {
            let (path, digest) = ruled(text).ok_or(UNRECORDED)?;
            if files.contains(OsStr::new(path)) {
                ruling.insert(path.to_owned(), digest.map(str::to_owned));
            }
        } else {
            match named(text).ok_or(UNRECORDED)? {
                (held, _) if held != *front => return Err(ANOTHER),
                (_, path) if path != word => return Err(ELSEWHERE),
                _ => {}
            }
        }
        whole += read as u64;
    }
}

fn named(line: &str) -> Option<(Front, Option<&str>)> {
    let mut parts = line.strip_prefix(FORM)?.splitn(3, ' ');
    let (address, region, word) = (parts.next()?, parts.next()?, parts.next());
    let front = forward::front([Some(address.into()), Some(region.into())])?;
    word.is_none_or(worded).then_some((front, word))
}

fn ruled(line: &str) -> Option<(&str, Option<&str>)> {
    let (outcome, rest) = line.split_once(' ')?;
    let (token, path) = rest.split_once(' ')?;
    let digit = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    let digest = match outcome {
        "202" if token.len() == 64 && token.bytes().all(digit) => Some(token),
        "over" if token.parse::<u64>().ok()?.to_string() == token => None,
        _ => return None,
    };
    (plain(path) && path.split('/').all(|part| !matches!(part, "" | "." | "..")))
        .then_some((path, digest))
}

enum End {
    Accepted,
    Above,
    Answered,
    Unread,
    Unsent,
}

fn poster(client: Client, front: Front, word: Option<&str>) -> impl Fn(&[u8]) -> (End, bool) {
    let wait = Arc::new(client.wait);
    move |event| {
        let mut posted = None;
        let home = load::within(&client.scratch, |home| {
            let (program, region) = (client.program.clone(), front.region.clone());
            let wait = Arc::clone(&wait);
            let wait = Box::new(move |ended: &Ended, deadline| wait(ended, deadline));
            let reader = Reader::new(program, region, home.into(), client.deadline, wait);
            posted = Some(reader.post(&front.address, word, event));
            Ok::<(), io::Error>(())
        });
        let cleanup_failed = posted.is_some() && home.is_err();
        let end = match posted {
            None | Some(Err(Fault::Start | Fault::Home)) => End::Unsent,
            Some(Ok((Some(0), output))) if accepted(&output) => End::Accepted,
            Some(Ok((Some(0 | forward::REFUSED), _))) => End::Answered,
            Some(_) => End::Unread,
        };
        (end, cleanup_failed)
    }
}

#[derive(Deserialize)]
struct Answer {
    status: u64,
    #[serde(deserialize_with = "version")]
    answer: u64,
}

fn version<'de, D: serde::Deserializer<'de>>(body: D) -> Result<u64, D::Error> {
    struct Object;
    impl<'de> serde::de::Visitor<'de> for Object {
        type Value = u64;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("an object with a version")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<u64, A::Error> {
            #[derive(Deserialize)]
            struct Body {
                v: u64,
            }
            Body::deserialize(serde::de::value::MapAccessDeserializer::new(map)).map(|body| body.v)
        }
    }
    body.deserialize_map(Object)
}

fn accepted(output: &[u8]) -> bool {
    object(output).is_some_and(|told: Answer| (told.status, told.answer) == (202, 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const HEAD: &str = "tod-carry 1 https://front.invalid/stage test-1\n";

    #[test]
    fn a_directory_replaced_before_listing_does_not_supply_entries() {
        let exe = std::env::current_exe().unwrap();
        let case = stores::Scratch::new(exe.parent().unwrap(), "carry-directory").unwrap();
        let queued = case.path().join("queued");
        let moved = case.path().join("moved");
        fs::create_dir(&queued).unwrap();
        fs::write(queued.join("event.json"), b"event").unwrap();
        assert_eq!(listed(&queued).unwrap().len(), 1);
        fs::rename(&queued, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &queued).unwrap();
        let result = listed(&queued);
        fs::remove_dir_all(case.path()).unwrap();
        assert!(result.unwrap().is_empty());
    }

    struct Source<R> {
        bytes: R,
        largest: usize,
        taken: usize,
    }

    impl<R: Read> Read for Source<R> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let taken = self.bytes.read(buffer)?;
            self.largest = self.largest.max(buffer.len());
            self.taken += taken;
            Ok(taken)
        }
    }

    type Found = (Result<(u64, Ruling), &'static str>, usize, usize);

    fn found(bytes: impl Read, piece: usize, files: &[&str]) -> Found {
        let front = Front {
            address: "https://front.invalid/stage".to_owned(),
            region: "test-1".to_owned(),
        };
        let files: BTreeSet<OsString> = files.iter().map(OsString::from).collect();
        let mut source = Source {
            bytes,
            largest: 0,
            taken: 0,
        };
        let read = read(&mut source, [piece, LINE], &front, None, &files);
        (read, source.largest, source.taken)
    }

    fn accepted(digit: char, path: &str) -> String {
        format!("202 {} {path}\n", digit.to_string().repeat(64))
    }

    fn rulings<const N: usize>(due: [(&str, Option<char>); N]) -> Ruling {
        let digest = |digit: char| digit.to_string().repeat(64);
        due.map(|(path, digit)| (path.to_owned(), digit.map(digest)))
            .into()
    }

    #[test]
    fn a_read_in_pieces_keeps_the_newest_ruling_of_each_listed_path() {
        let record = [
            HEAD,
            &accepted('1', "a.json"),
            &accepted('2', "b.json"),
            &accepted('3', "\u{e9}/\u{e9}.json"),
            "over 1048577 c.json\n",
            &accepted('4', "a.json"),
            &accepted('5', "b.json"),
            &accepted('6', "c.json"),
            "over 1048578 c.json\n",
        ]
        .concat();
        let whole = record.len() as u64;
        for piece in [1, 7, 16, PIECE] {
            let files = ["\u{e9}/\u{e9}.json", "c.json", "a.json", "d.json"];
            let kept = [
                ("a.json", Some('4')),
                ("c.json", None),
                ("\u{e9}/\u{e9}.json", Some('3')),
            ];
            let (read, largest, taken) = found(record.as_bytes(), piece, &files);
            assert_eq!(read, Ok((whole, rulings(kept))), "{piece}");
            assert_eq!((largest, taken), (piece, record.len()));
            let (read, ..) = found(record.as_bytes(), piece, &["b.json"]);
            let due = rulings([("b.json", Some('5'))]);
            assert_eq!(read, Ok((whole, due)), "the control: a listing of b.json");
        }
    }

    #[test]
    fn what_a_read_keeps_of_many_lines_follows_the_listing() {
        let mut record = HEAD.to_owned();
        for at in 0..10_000 {
            record += &accepted('7', &format!("{}.json", at % 5_000));
        }
        let whole = record.len() as u64;
        let (read, largest, taken) = found(record.as_bytes(), 16, &["17.json", "x.json"]);
        assert_eq!(read, Ok((whole, rulings([("17.json", Some('7'))]))));
        assert_eq!((largest, taken), (16, record.len()));
        let names: Vec<String> = (0..5_000).map(|at| format!("{at}.json")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (read, ..) = found(record.as_bytes(), 16, &names);
        let kept = read.map(|(_, ruling)| ruling.len());
        assert_eq!(kept, Ok(5_000), "the control: a listing of each path");
    }

    #[test]
    fn a_complete_line_of_an_unlisted_path_is_validated() {
        let good = accepted('1', "b.json");
        for (outcome, due) in [("202", Ok(1)), ("400", Err(UNRECORDED))] {
            let line = good.replacen("202", outcome, 1);
            let record = [HEAD, &line, &accepted('2', "a.json")].concat();
            let (read, ..) = found(record.as_bytes(), 16, &["a.json"]);
            assert_eq!(read.map(|(_, ruling)| ruling.len()), due, "{outcome}");
        }
    }

    #[test]
    fn a_line_past_the_bound_ends_the_read_within_one_piece_of_it() {
        assert_eq!(LINE, 8_260);
        for head in ["", HEAD] {
            let long = head.as_bytes().chain(io::repeat(b'x').take(1 << 20));
            let due = (Err(UNRECORDED), 16, head.len() + 8_272);
            assert_eq!(found(long, 16, &[]), due, "517 pieces of the long line");
        }
        let path = "x".repeat(8_185);
        for (path, due) in [
            (format!("{path}.json"), Ok(HEAD.len() + LINE)),
            (format!("{path}x.json"), Err(UNRECORDED)),
        ] {
            let record = HEAD.to_owned() + &accepted('1', &path);
            let (read, ..) = found(record.as_bytes(), 16, &[]);
            let whole = read.map(|(whole, _)| whole as usize);
            assert_eq!(whole, due, "a path of {} bytes", path.len());
        }
    }

    #[test]
    fn a_read_that_fails_is_no_end_of_the_record_or_of_an_event() {
        struct Failed;
        impl Read for Failed {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::ErrorKind::Other.into())
            }
        }
        let whole = HEAD.to_owned() + &accepted('1', "a.json");
        for tail in ["", "202 "] {
            let bytes = whole.clone() + tail;
            let (failed, ..) = found(bytes.as_bytes().chain(Failed), 16, &["a.json"]);
            assert_eq!(failed, Err(UNRECORDED), "a failure behind {tail:?}");
            let (ended, ..) = found(bytes.as_bytes(), 16, &["a.json"]);
            let due = (whole.len() as u64, rulings([("a.json", Some('1'))]));
            assert_eq!(ended, Ok(due), "the control: an end behind {tail:?}");
        }
        let unread = PathBuf::from(format!("/proc/{}/mem", std::process::id()));
        let opened = opened(OpenOptions::new().read(true), &unread);
        assert!(opened.is_ok(), "the control: the file opens");
        assert!(
            Event::read(&unread).is_err(),
            "its first page is not mapped"
        );
    }

    #[test]
    fn a_record_of_another_user_than_the_runs_is_refused() {
        let binary = std::env::current_exe().expect("the test binary");
        let root = binary.parent().expect("its directory");
        let case = stores::Scratch::new(root, "carry-owner").expect("a scratch directory");
        let mut options = OpenOptions::new();
        options.write(true).create_new(true).mode(0o600);
        let file = options.open(case.path().join("record")).expect("a record");
        let owner = file.metadata().expect("its metadata").uid();
        assert_eq!(stores::run_user().ok(), Some(owner));
        let same = file.try_clone().expect("the same record");
        assert!(private(same, owner).is_ok(), "the control: its own user");
        let refused = private(file, owner ^ 1).map(|_| ());
        let refused = refused.map_err(|error| error.kind());
        assert_eq!(refused, Err(io::ErrorKind::PermissionDenied));
        fs::remove_dir_all(case.path()).expect("the scratch directory is removed");
    }

    #[test]
    fn a_tail_with_no_line_end_is_no_part_of_the_whole_lines() {
        let whole = HEAD.to_owned() + &accepted('1', "a.json");
        for (whole, kept) in [("", 0), (HEAD, 0), (whole.as_str(), 1)] {
            for (tail, read) in [(1, true), (17, true), (LINE, true), (LINE + 1, false)] {
                let mut record = whole.as_bytes().to_vec();
                record.resize(whole.len() + tail - 1, b'x');
                record.push(0xc3);
                let due = read.then_some((whole.len() as u64, kept));
                let (read, ..) = found(record.as_slice(), 16, &["a.json"]);
                let read = read.map(|(whole, ruling)| (whole, ruling.len()));
                assert_eq!(read, due.ok_or(UNRECORDED), "a tail of {tail} bytes");
            }
        }
    }
}
