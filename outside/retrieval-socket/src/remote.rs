use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use retrieval_port::frames::{In, Out};
use retrieval_port::provider::{DOWN, Id, LAG, PART};
use tod_core::ports::retrieval::{Fault, Revision, Staging};

use crate::control::{
    ARM, CLEAR, DELETE, EARLIER, FAULT, HIDE, LOG, QUIT, RECORD, RESET, RESTART, SKEW, TAKE, TERM,
    UP,
};
use crate::link::write_frame;
use crate::served::read_frame;

pub struct Hand(Mutex<UnixStream>);

pub struct Remote {
    pub dir: PathBuf,
    program: PathBuf,
    child: Child,
    hand: Hand,
}

impl std::ops::Deref for Remote {
    type Target = Hand;

    fn deref(&self) -> &Hand {
        &self.hand
    }
}

pub(crate) fn started(program: &Path, dir: &Path, control: &str) -> (Child, UnixStream) {
    let child = Command::new(program).arg(dir).stdout(Stdio::null()).spawn();
    let mut child = child.expect("the program starts");
    let began = Instant::now();
    while began.elapsed() < Duration::from_secs(10) {
        if let Ok(control) = UnixStream::connect(dir.join(control)) {
            return (child, control);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let _ = child.kill();
    let _ = child.wait();
    panic!("the program listens inside ten seconds");
}

impl Remote {
    pub fn start(program: &Path, dir: &Path) -> Self {
        let (child, control) = started(program, dir, "control.sock");
        Self {
            dir: dir.to_owned(),
            program: program.to_owned(),
            child,
            hand: Hand(Mutex::new(control)),
        }
    }

    pub fn data(&self) -> PathBuf {
        self.dir.join("data.sock")
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn again(&mut self) {
        let _ = self.child.wait();
        let (child, control) = started(&self.program, &self.dir, "control.sock");
        (self.child, self.hand) = (child, Hand(Mutex::new(control)));
    }
}

impl Hand {
    pub fn open(dir: &Path) -> Self {
        let control = UnixStream::connect(dir.join("control.sock"));
        Self(Mutex::new(control.expect("the provider's control socket")))
    }

    fn ask(&self, out: Out) -> Option<Vec<u8>> {
        let mut control = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        write_frame(&mut *control, &out.0).ok()?;
        let reply = read_frame(&mut *control)?;
        (reply.first() == Some(&0)).then(|| reply[1..].to_vec())
    }

    pub fn arm(&self, kind: u8, on: u8, value: u64) {
        let armed = self.ask(Out::tag(ARM).byte(kind).byte(on).long(value));
        armed.expect("the provider takes a fault");
    }

    pub fn set(&self, tag: u8, value: u64) {
        assert!(
            matches!(tag, TERM | SKEW | RESET | UP),
            "a control of one value"
        );
        let out = match tag {
            UP => Out::tag(tag).byte(value as u8),
            _ => Out::tag(tag).long(value),
        };
        self.ask(out).expect("the provider takes a control");
    }

    pub fn earlier(&self) {
        let taken = self.ask(Out::tag(EARLIER));
        taken.expect("the provider takes a control");
    }

    pub fn log(&self) -> Vec<(u8, Id)> {
        let body = self.ask(Out::tag(LOG)).unwrap_or_default();
        let mut body = In(&body);
        let count = body.word().unwrap_or(0);
        let logged = (0..count).map_while(|_| Some((body.byte()?, body.id()?)));
        logged.collect()
    }

    pub fn lay(&self, staging: &Staging) -> Option<Revision> {
        let out = match staging {
            Staging::Record(entry) => {
                let out = Out::tag(RECORD)
                    .id(entry.workspace.scope().to_bytes())
                    .text(entry.source.as_str())
                    .text(entry.key.as_str())
                    .bytes(entry.content.as_bytes())
                    .word(entry.readers.len() as u32);
                let readers = entry.readers.iter();
                let out = readers.fold(out, |out, reader| out.id(reader.scope().to_bytes()));
                let made = self.ask(out.text(entry.provenance.as_str()))?;
                return Revision::new(&In(&made).text()?).ok();
            }
            Staging::Delete(workspace, source, key) => Out::tag(DELETE)
                .id(workspace.scope().to_bytes())
                .text(source.as_str())
                .text(key.as_str()),
            Staging::Hide(identity, source, key) => Out::tag(HIDE)
                .id(identity.workspace().scope().to_bytes())
                .id(identity.principal().scope().to_bytes())
                .text(source.as_str())
                .text(key.as_str()),
            Staging::TakeSource(identity, source) => Out::tag(TAKE)
                .id(identity.workspace().scope().to_bytes())
                .id(identity.principal().scope().to_bytes())
                .text(source.as_str()),
            Staging::Available(up) => Out::tag(UP).byte(u8::from(*up)),
            Staging::Restart => Out::tag(RESTART),
            Staging::Fault(workspace, source, fault) => {
                let fault = match fault {
                    Fault::Down => DOWN,
                    Fault::Part => PART,
                    Fault::Lag => LAG,
                };
                let out = Out::tag(FAULT).id(workspace.scope().to_bytes());
                out.text(source.as_str()).byte(fault)
            }
            Staging::HoldReply => return None,
            Staging::ClearFaults => Out::tag(CLEAR),
        };
        self.ask(out).expect("the provider takes a stage word");
        None
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        let _ = self.hand.ask(Out::tag(QUIT));
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
