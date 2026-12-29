use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, Permissions, TryLockError};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use tod_core::records::ContentHash;
use tod_listener_https::Action;
use tod_reference_reader::{Ended, Fault, Reader};

use crate::forward::{self, Client, Front};
use crate::operator::Exit;
use crate::serve::endpoints::object;
use crate::serve::setup::SINK_FLAGS;
use crate::{load, stores};

const REFUSED_LINE: &[u8] = b"aws: [ERROR]: An error occurred (400) when calling the Intake operation (reached max retries: 0):\n";

const UNNAMED: &str = "no front is named";
const UNLISTED: &str = "the directory did not read";
const UNRECORDED: &str = "the record did not read";
const ANOTHER: &str = "the record is another front's";
const LOCKED: &str = "another pass holds the record";
const ANSWERED: &str = "the front or the service answered with a refusal or an error";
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
    let passed = pass(directory, values, client).and_then(|(line, last)| {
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
    values: [Option<OsString>; 2],
    client: Client,
) -> Result<Passed, &'static str> {
    let front = forward::front(values).ok_or(UNNAMED)?;
    let directory = directory.canonicalize().map_err(|_| UNLISTED)?;
    let files = listed(&directory).map_err(|_| UNLISTED)?;
    let mut record = Record::open(&directory, &front)?;
    let post = poster(client, front);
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
        let end = match event.above {
            true => End::Above,
            false => post(&event.bytes),
        };
        posted += usize::from(!matches!(end, End::Above | End::Unsent));
        let (outcome, count) = match end {
            End::Accepted => ("202", &mut accepted),
            End::Refused => ("400", &mut refused),
            End::Above => ("over", &mut refused),
            End::Answered => {
                last = Some(ANSWERED);
                continue;
            }
            End::Unread => {
                ended = Some(UNREAD);
                continue;
            }
            End::Unsent => {
                ended = Some(UNSENT);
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

fn listed(directory: &Path) -> io::Result<Vec<OsString>> {
    let (mut files, mut open) = (Vec::new(), vec![PathBuf::new()]);
    while let Some(below) = open.pop() {
        for entry in fs::read_dir(directory.join(&below))? {
            let entry = entry?;
            let (kind, name) = (entry.file_type()?, entry.file_name());
            let path = below.join(&name);
            if kind.is_dir() {
                open.push(path);
            } else if kind.is_file() && name.as_encoded_bytes().ends_with(SUFFIX.as_bytes()) {
                files.push(path.into_os_string());
            }
        }
    }
    files.sort_unstable();
    files.dedup();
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
    ruling: HashMap<String, Option<String>>,
}

impl Record {
    fn open(directory: &Path, front: &Front) -> Result<Self, &'static str> {
        let mut options = OpenOptions::new();
        options.read(true).append(true).create(true).mode(0o600);
        let file = opened(&mut options, &stores::beside(directory, ".carried"));
        let mut file = file.and_then(private).map_err(|_| UNRECORDED)?;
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
        let mut record = Self { file, ruling };
        let line = first.is_none().then_some(front);
        let made = record.make(directory, whole as u64, line);
        made.map_err(|_| UNRECORDED)?;
        Ok(record)
    }

    fn make(&mut self, directory: &Path, whole: u64, first: Option<&Front>) -> io::Result<()> {
        self.file.set_permissions(Permissions::from_mode(0o600))?;
        self.file.set_len(whole)?;
        match first {
            Some(Front { address, region }) => self.write(&format!("{FORM}{address} {region}\n")),
            None => self.file.sync_all(),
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

fn private(file: File) -> io::Result<File> {
    let held = file.metadata()?;
    let own = held.uid() == stores::run_user()? && held.nlink() == 1 && held.mode() & 0o022 == 0;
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

fn named(line: &str) -> Option<Front> {
    let (address, region) = line.strip_prefix(FORM)?.split_once(' ')?;
    forward::front([Some(address.into()), Some(region.into())])
}

fn ruled(line: &str) -> Option<(String, Option<String>)> {
    let (outcome, rest) = line.split_once(' ')?;
    let (token, path) = rest.split_once(' ')?;
    let digit = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    let digest = match outcome {
        "202" | "400" if token.len() == 64 && token.bytes().all(digit) => Some(token.to_owned()),
        "over" if token.parse::<u64>().ok()?.to_string() == token => None,
        _ => return None,
    };
    plain(path).then(|| (path.to_owned(), digest))
}

enum End {
    Accepted,
    Refused,
    Above,
    Answered,
    Unread,
    Unsent,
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
            None | Some(Err(Fault::Start | Fault::Home)) => return End::Unsent,
            Some(Err(_)) => return End::Unread,
            Some(Ok(posted)) => posted,
        };
        match posted.status {
            Some(0) if accepted(&posted.output) => End::Accepted,
            Some(forward::REFUSED) if refused(&posted.error) => End::Refused,
            Some(0 | forward::REFUSED) => End::Answered,
            _ => End::Unread,
        }
    }
}

#[derive(Deserialize)]
struct Answer {
    status: u64,
    answer: Body,
}

#[derive(Deserialize)]
struct Body {
    v: u64,
}

fn accepted(output: &[u8]) -> bool {
    object(output).is_some_and(|told: Answer| (told.status, told.answer.v) == (202, 1))
}

fn refused(error: &[u8]) -> bool {
    let lines = error.split_inclusive(|byte| *byte == b'\n');
    let mut told = lines.filter(|line| line.starts_with(ERROR));
    told.next() == Some(REFUSED_LINE) && told.next().is_none()
}
