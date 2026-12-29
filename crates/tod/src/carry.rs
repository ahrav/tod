use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, Permissions, TryLockError};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use tod_core::records::ContentHash;
use tod_listener_https::Action;
use tod_reference_reader::{Ended, Fault, Reader};

use crate::forward::{self, Client, Front};
use crate::load;
use crate::operator::Exit;
use crate::serve::endpoints::object;
use crate::serve::setup::SINK_FLAGS;

const REFUSED_LINE: &[u8] = b"aws: [ERROR]: An error occurred (400) when calling the Intake operation (reached max retries: 0):\n";

const UNNAMED: &str = "no front is named";
const UNLISTED: &str = "the directory did not read";
const UNRECORDED: &str = "the record did not read";
const ANOTHER: &str = "the record is another front's";
const LOCKED: &str = "another pass holds the record";
const REFUSAL: &str = "the front or the service answered with a refusal or an error";
const UNREAD: &str = "no answer was read";
const UNSENT: &str = "the client sent nothing";
const UNWRITTEN: &str = "the record did not take a line";

const ERROR: &[u8] = b"aws: [ERROR]: ";
const SUFFIX: &str = ".json";
const FORM: &str = "tod-carry 1 ";

pub fn carry(
    directory: &Path,
    values: [Option<OsString>; 2],
    client: Client,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Exit {
    let passed = pass(directory, values, client).and_then(|(line, left)| {
        let written = writeln!(out, "{line}").and_then(|()| out.flush());
        written.map_err(|_| "standard output failed")?;
        left.map_or(Ok(()), Err)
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
    values: [Option<OsString>; 2],
    client: Client,
) -> Result<Passed, &'static str> {
    let front = forward::front(values).ok_or(UNNAMED)?;
    let directory = directory.canonicalize().map_err(|_| UNLISTED)?;
    let files = listed(&directory).map_err(|_| UNLISTED)?;
    let mut record = Record::open(&directory, &front)?;
    let post = poster(client, front);
    let (mut retired, mut posted, mut accepted, mut refused) = (0, 0, 0, 0);
    let (mut left, mut ended) = (None, false);
    for file in &files {
        let path = file.to_str().filter(|path| plain(path));
        let event = path.and_then(|path| Some((path, Event::read(&directory.join(path)).ok()?)));
        let Some((path, event)) = event else {
            left = if ended { left } else { Some(UNSENT) };
            continue;
        };
        if record.retires(path, &event) {
            retired += 1;
            continue;
        }
        if ended {
            continue;
        }
        let end = match event.above {
            true => End::Retires("over"),
            false => post(&event.bytes),
        };
        posted += usize::from(!event.above && !matches!(end, End::Ends(UNSENT)));
        match end {
            End::Retires(outcome) => match record.append(outcome, &event.token, path) {
                Ok(()) if outcome == "202" => accepted += 1,
                Ok(()) => refused += 1,
                Err(_) => (left, ended) = (Some(UNWRITTEN), true),
            },
            End::Leaves => left = Some(REFUSAL),
            End::Ends(text) => (left, ended) = (Some(text), true),
        }
    }
    let files = files.len();
    let kept = files - retired - accepted - refused;
    let line = format!(
        "carry files={files} retired={retired} posted={posted} accepted={accepted} refused={refused} left={kept}"
    );
    Ok((line, left))
}

fn listed(directory: &Path) -> io::Result<Vec<OsString>> {
    let (mut files, mut open) = (Vec::new(), vec![PathBuf::new()]);
    while let Some(below) = open.pop() {
        for entry in fs::read_dir(directory.join(&below))? {
            let entry = entry?;
            let (kind, name) = (entry.file_type()?, entry.file_name());
            let path = below.join(&name);
            if kind.is_dir() {
                open.push(path);
            } else if kind.is_file() && name.as_bytes().ends_with(SUFFIX.as_bytes()) {
                files.push(path.into_os_string());
            }
        }
    }
    files.sort_unstable_by(|one, other| one.as_bytes().cmp(other.as_bytes()));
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
    ruling: HashMap<String, String>,
}

impl Record {
    fn open(directory: &Path, front: &Front) -> Result<Self, &'static str> {
        let mut path = directory.as_os_str().to_owned();
        path.push(".carried");
        let mut options = OpenOptions::new();
        options.read(true).append(true).create(true).mode(0o600);
        let mut file = opened(&mut options, Path::new(&path)).map_err(|_| UNRECORDED)?;
        file.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => LOCKED,
            TryLockError::Error(_) => UNRECORDED,
        })?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(|_| UNRECORDED)?;
        let whole = bytes.iter().rposition(|byte| *byte == b'\n');
        let whole = whole.map_or(0, |at| at + 1);
        let text = str::from_utf8(&bytes[..whole]).map_err(|_| UNRECORDED)?;
        let mut lines = text.split_terminator('\n');
        let first = lines.next();
        if let Some(line) = first
            && named(line).ok_or(UNRECORDED)? != *front
        {
            return Err(ANOTHER);
        }
        let ruling = lines.map(ruled).collect::<Option<_>>().ok_or(UNRECORDED)?;
        file.set_len(whole as u64).map_err(|_| UNRECORDED)?;
        let mut record = Self { file, ruling };
        if first.is_none() {
            let made = record.make(directory, front);
            made.map_err(|_| UNRECORDED)?;
        }
        Ok(record)
    }

    fn make(&mut self, directory: &Path, front: &Front) -> io::Result<()> {
        self.file.set_permissions(Permissions::from_mode(0o600))?;
        self.write(&format!("{FORM}{} {}\n", front.address, front.region))?;
        File::open(directory.join(".."))?.sync_all()
    }

    fn retires(&self, path: &str, event: &Event) -> bool {
        let ruling = self.ruling.get(path).and_then(|line| line.split_once(' '));
        ruling.is_some_and(|(outcome, token)| match outcome {
            "over" => event.above,
            _ => token == event.token,
        })
    }

    fn append(&mut self, outcome: &str, token: &str, path: &str) -> io::Result<()> {
        self.write(&format!("{outcome} {token} {path}\n"))
    }

    fn write(&mut self, line: &str) -> io::Result<()> {
        self.file.write_all(line.as_bytes())?;
        self.file.sync_all()
    }
}

fn opened(options: &mut OpenOptions, path: &Path) -> io::Result<File> {
    let flags = SINK_FLAGS.ok_or(io::ErrorKind::Unsupported)?;
    let file = options.custom_flags(flags).open(path)?;
    match file.metadata()?.is_file() {
        true => Ok(file),
        false => Err(io::ErrorKind::InvalidInput.into()),
    }
}

fn named(line: &str) -> Option<Front> {
    let (address, region) = line.strip_prefix(FORM)?.split_once(' ')?;
    forward::front([Some(address.into()), Some(region.into())])
}

fn ruled(line: &str) -> Option<(String, String)> {
    let (outcome, rest) = line.split_once(' ')?;
    let (token, path) = rest.split_once(' ')?;
    let digit = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    let sound = match outcome {
        "202" | "400" => token.len() == 64 && token.bytes().all(digit),
        "over" => token
            .parse()
            .is_ok_and(|read: u64| read.to_string() == token),
        _ => false,
    };
    (sound && plain(path)).then(|| (path.to_owned(), format!("{outcome} {token}")))
}

enum End {
    Retires(&'static str),
    Leaves,
    Ends(&'static str),
}

fn poster(client: Client, front: Front) -> impl Fn(&[u8]) -> End {
    let wait = Arc::new(client.wait);
    move |event| {
        let mut posted = None;
        let _ = load::within(&client.scratch, |home| {
            let (program, region) = (client.program.clone(), front.region.clone());
            let wait = Arc::clone(&wait);
            let wait = Box::new(move |ended: &Ended, deadline| wait(ended, deadline));
            let reader = Reader::new(program, region, home.into(), client.deadline, wait);
            posted = Some(reader.post(&front.address, event));
            Ok::<(), io::Error>(())
        });
        let posted = match posted {
            None | Some(Err(Fault::Start | Fault::Home)) => return End::Ends(UNSENT),
            Some(Err(_)) => return End::Ends(UNREAD),
            Some(Ok(posted)) => posted,
        };
        match posted.status {
            Some(0) if accepted(&posted.output) => End::Retires("202"),
            Some(forward::REFUSED) if refused(&posted.error) => End::Retires("400"),
            Some(0 | forward::REFUSED) => End::Leaves,
            _ => End::Ends(UNREAD),
        }
    }
}

#[derive(Deserialize)]
struct Answer {
    status: u64,
    v: u64,
}

fn accepted(output: &[u8]) -> bool {
    object(output).is_some_and(|answer: Answer| (answer.status, answer.v) == (202, 1))
}

fn refused(error: &[u8]) -> bool {
    let lines = error.split_inclusive(|byte| *byte == b'\n');
    let mut told = lines.filter(|line| line.starts_with(ERROR));
    told.next() == Some(REFUSED_LINE) && told.next().is_none()
}
