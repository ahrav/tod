#![allow(
    dead_code,
    reason = "each test binary takes the part of the fixture it needs"
)]

use std::fs;
use std::io::{ErrorKind, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use tod::serve::{Reads, References};
use tod_reference_reader::Ended;

use super::super::{Case, DEADLINE};
use super::Keys;

/// `O_NONBLOCK` of Linux: an open of a named pipe for writing with this flag returns at once, and where a reader
/// waits in its open, that open returns too.
const NONBLOCK: i32 = 0o4000;

/// With the read end open, an empty Linux pipe can accept `PAGE` bytes before the reader consumes any data.
const PAGE: usize = 4096;

/// `PIN` encodes Linux `O_PATH | O_NOFOLLOW` on aarch64, arm, x86_64, x86, and riscv64.
const PIN: i32 = if cfg!(any(target_arch = "aarch64", target_arch = "arm")) {
    0o10000000 | 0o100000
} else {
    0o10000000 | 0o400000
};

/// `pinned` checks the FIFO type and `(device, inode)` pair `made` on the same descriptor it returns.
fn pinned(pipe: &Path, made: (u64, u64)) -> std::io::Result<fs::File> {
    use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
    let mut open = fs::OpenOptions::new();
    let pin = open.read(true).custom_flags(PIN).open(pipe)?;
    let held = pin.metadata()?;
    if held.file_type().is_fifo() && (held.dev(), held.ino()) == made {
        Ok(pin)
    } else {
        Err(ErrorKind::InvalidInput.into())
    }
}

pub const KEY: &str = "tod-tls-key";
pub const CHAIN: &str = "tod-tls-cert";
pub const ANCHOR: &str = "tod-front-cert";

pub fn references() -> References {
    References {
        key: Some(KEY.to_owned()),
        chain: Some(CHAIN.to_owned()),
        anchor: Some(ANCHOR.to_owned()),
    }
}

pub fn unwired() -> References {
    References {
        anchor: None,
        ..references()
    }
}

pub fn answer(kind: &str, value: &str) -> String {
    let parameter = serde_json::json!({"Name": "case", "Type": kind, "Value": value, "Version": 1});
    serde_json::json!({ "Parameter": parameter }).to_string()
}

pub struct StandIn {
    case: Case,
    program: PathBuf,
    pipes: Vec<(String, (u64, u64))>,
    writers: Vec<std::process::Child>,
    feeders: Vec<std::thread::JoinHandle<()>>,
}

/// `Hold` lets the caller control the write end of a stand-in's pipe and read the PID of the last stand-in
/// started for that reference.
#[derive(Clone)]
pub struct Hold {
    pipe: PathBuf,
    made: (u64, u64),
    pid: PathBuf,
}

impl Hold {
    /// `reached` returns the pipe's write end once a stand-in has opened the pipe to read it. Keeping the
    /// returned file open delays EOF. `reached` panics if the wait for the open result exceeds `DEADLINE`.
    pub fn reached(&self) -> fs::File {
        let (pipe, made) = (self.pipe.clone(), self.made);
        let (sender, opened) = mpsc::channel();
        std::thread::spawn(move || {
            let end = pinned(&pipe, made).and_then(|pin| {
                let name = format!("/proc/self/fd/{}", std::os::fd::AsRawFd::as_raw_fd(&pin));
                fs::OpenOptions::new().write(true).open(name)
            });
            let _ = sender.send(end);
        });
        let end = opened.recv_timeout(DEADLINE);
        let end = end.expect("a stand-in opens the held pipe inside the hang guard");
        end.expect("the pipe's name holds the pipe that the stand-in made")
    }

    pub fn pid(&self) -> u32 {
        let text = fs::read_to_string(&self.pid).expect("the stand-in's process id");
        text.trim().parse().expect("a process id")
    }
}

impl StandIn {
    pub fn new() -> Self {
        let case = Case::new("stand-in");
        let dir = case.root().to_path_buf();
        let text = dir.to_str().expect("a UTF-8 scratch path");
        assert!(
            !text.contains(['"', '$', '`', '\\']),
            "the scratch path quotes plainly: {text}"
        );
        let program = dir.join("client");
        let report = "{ printf '%s\\n' \"$HOME\"; pwd -P; /usr/bin/readlink /proc/$$/fd/0 /proc/$$/fd/2; printf '%s\\n' \"$@\"; }";
        let script = format!(
            "#!/bin/sh\numask 077\nfor name; do :; done\nprintf '%s\\n' \"$name\" >> \"{text}/order\"\nprintf '%s\\n' \"$$\" > \"{text}/pid-$name\"\n{report} > \"{text}/report-$name\"\nexec /bin/cat \"{text}/pipe-$name\"\n"
        );
        fs::write(&program, script).expect("the stand-in program");
        fs::set_permissions(
            &program,
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .expect("the stand-in runs");
        Self {
            case,
            program,
            pipes: Vec::new(),
            writers: Vec::new(),
            feeders: Vec::new(),
        }
    }

    pub fn serving(keys: &Keys) -> Self {
        let mut stand_in = Self::new();
        stand_in.serve(keys);
        stand_in
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    pub fn root(&self) -> &Path {
        self.case.root()
    }

    pub fn writers(&self) -> Vec<u32> {
        self.writers.iter().map(std::process::Child::id).collect()
    }

    /// `report` reads the last start of the stand-in for `reference`: its home, its working directory, the targets
    /// of its standard input and standard error, and its arguments, one a line.
    pub fn report(&self, reference: &str) -> Vec<String> {
        let report = fs::read_to_string(self.root().join(format!("report-{reference}")));
        let report = report.expect("the stand-in's report");
        report.lines().map(str::to_owned).collect()
    }

    /// `order` returns the references the stand-in was started for, in the order of its starts.
    pub fn order(&self) -> Vec<String> {
        match fs::read_to_string(self.root().join("order")) {
            Ok(order) => order.lines().map(str::to_owned).collect(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => panic!("the stand-in's order: {error}"),
        }
    }

    pub fn pipe(&self, reference: &str) -> PathBuf {
        self.root().join(format!("pipe-{reference}"))
    }

    pub fn serve(&mut self, keys: &Keys) {
        self.answer(KEY, &answer("SecureString", &keys.key_pem));
        self.answer(CHAIN, &answer("String", &keys.chain_pem));
        self.answer(ANCHOR, &answer("String", &keys.front_pem));
    }

    fn made(&mut self, reference: &str) -> (u64, u64) {
        if let Some((_, made)) = self.pipes.iter().find(|(held, _)| held == reference) {
            return *made;
        }
        assert!(
            !reference.contains('/'),
            "{reference} names one entry of the stand-in's directory"
        );
        let pipe = self.pipe(reference);
        let made = Command::new("mkfifo")
            .args(["-m", "600"])
            .arg(&pipe)
            .status();
        assert!(made.expect("mkfifo runs").success(), "a named pipe");
        let held = fs::symlink_metadata(&pipe).expect("the pipe reads");
        let made = (held.dev(), held.ino());
        self.pipes.push((reference.to_owned(), made));
        made
    }

    pub fn hold(&mut self, reference: &str) -> Hold {
        Hold {
            made: self.made(reference),
            pipe: self.pipe(reference),
            pid: self.root().join(format!("pid-{reference}")),
        }
    }

    /// The writer child waits for a reader to open the FIFO for `reference` before writing `text`.
    pub fn answer(&mut self, reference: &str, text: &str) {
        let written = self.write(reference, text);
        written.expect("the pipe's name holds the pipe that the stand-in made");
    }

    pub fn write(&mut self, reference: &str, text: &str) -> std::io::Result<()> {
        let made = self.made(reference);
        let pin = pinned(&self.pipe(reference), made)?;
        let mut writer = Command::new("/bin/sh")
            .args(["-c", "exec /bin/cat > /proc/self/fd/1"])
            .stdin(Stdio::piped())
            .stdout(pin)
            .stderr(Stdio::null())
            .spawn()?;
        let mut input = writer.stdin.take().expect("the writer's input");
        let text = text.as_bytes().to_vec();
        self.writers.push(writer);
        if text.len() <= PAGE {
            input
                .write_all(&text)
                .expect("the answer reaches the writer");
            return Ok(());
        }
        self.feeders.push(std::thread::spawn(move || {
            let _ = input.write_all(&text);
        }));
        Ok(())
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        for mut writer in self.writers.drain(..) {
            let _ = writer.kill();
            let _ = writer.wait();
        }
        for feeder in self.feeders.drain(..) {
            let _ = feeder.join();
        }
        for (reference, made) in &self.pipes {
            if let Ok(pin) = pinned(&self.pipe(reference), *made) {
                let name = format!("/proc/self/fd/{}", std::os::fd::AsRawFd::as_raw_fd(&pin));
                let mut release = fs::OpenOptions::new();
                std::os::unix::fs::OpenOptionsExt::custom_flags(release.write(true), NONBLOCK);
                drop(release.open(name));
            }
        }
        let root = self.case.root();
        let held = fs::symlink_metadata(root);
        let made = |held: fs::Metadata| held.is_dir() && (held.dev(), held.ino()) == self.case.made;
        if !held.is_ok_and(made) {
            assert!(
                std::thread::panicking(),
                "{} is another directory than the one the stand-in made",
                root.display()
            );
            return;
        }
        let order = fs::read_to_string(root.join("order")).unwrap_or_default();
        let started = order.lines().filter(|reference| !reference.contains('/'));
        let marks = started
            .flat_map(|reference| [format!("report-{reference}"), format!("pid-{reference}")]);
        let pipes = self.pipes.iter();
        let pipes = pipes.map(|(reference, _)| format!("pipe-{reference}"));
        let own = ["client".to_owned(), "order".to_owned()].into_iter();
        for name in own.chain(marks).chain(pipes) {
            let _ = fs::remove_file(root.join(name));
        }
        let removed = fs::remove_dir(root);
        assert!(
            removed.is_ok() || std::thread::panicking(),
            "the stand-in's directory holds its own entries alone: {removed:?}"
        );
    }
}

pub fn reads(stand_in: &StandIn) -> Reads {
    Reads {
        references: references(),
        client: stand_in.program().to_path_buf(),
        deadline: tod::serve::READ_DEADLINE,
        wait: guarded_read(),
    }
}

/// `guarded_read` waits for a read's end up to `DEADLINE`, the cases' hang guard, whatever deadline it is given.
pub fn guarded_read() -> tod_reference_reader::Wait {
    Box::new(|ended: &Ended, _| read_within(ended, DEADLINE))
}

pub fn read_within(ended: &Ended, guard: Duration) -> bool {
    assert!(
        ended.within(guard),
        "the reference read exceeded the hang guard"
    );
    true
}
