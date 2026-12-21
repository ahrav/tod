use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

pub const PAGE: usize = 4096;

pub type Id = [u8; 16];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    Start { owner: Id, until: u64 },
    List { owner: Option<Id> },
    Stop { handle: u64 },
    Run { handle: u64, id: Id, body: Vec<u8> },
    Has { id: Id },
    Output { id: Id, from: u64, max: u32 },
    Job { id: Id },
    Instance { handle: u64 },
    Clock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AskKind {
    Start,
    List,
    Stop,
    Run,
    Has,
    Output,
    Job,
    Instance,
    Clock,
}

impl Ask {
    #[must_use]
    pub const fn kind(&self) -> AskKind {
        match self {
            Self::Start { .. } => AskKind::Start,
            Self::List { .. } => AskKind::List,
            Self::Stop { .. } => AskKind::Stop,
            Self::Run { .. } => AskKind::Run,
            Self::Has { .. } => AskKind::Has,
            Self::Output { .. } => AskKind::Output,
            Self::Job { .. } => AskKind::Job,
            Self::Instance { .. } => AskKind::Instance,
            Self::Clock => AskKind::Clock,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Started(u64),
    Full,
    Listed(Vec<(u64, u64)>),
    Stopped,
    Accepted,
    Known,
    NoInstance,
    Has(bool),
    Bytes(Vec<u8>),
    NoJob,
    PastEnd,
    Up,
    Down,
    Never,
    Clock(u64),
    Declined,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    Decline,
    DropRequest,
    DropReply,
    Late(u64),
    Garble,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lost {
    Unreached,
    NoAnswer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstanceRow {
    pub handle: u64,
    pub owner: Id,
    pub until: u64,
    pub live: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobRow {
    pub id: Id,
    pub handle: u64,
    pub held: bool,
    pub finished: bool,
    pub output: usize,
}
struct Instance {
    owner: Id,
    until: u64,
    live: bool,
}

struct Job {
    handle: u64,
    output: Vec<u8>,
    finished: bool,
}

#[derive(Default)]
struct State {
    clock: u64,
    last: u64,
    instances: BTreeMap<u64, Instance>,
    jobs: BTreeMap<Id, Job>,
    order: Vec<Id>,
    armed: Vec<(AskKind, Fault)>,
    results: Vec<(Id, Vec<u8>)>,
    asked: Vec<AskKind>,
}

impl State {
    fn sweep(&mut self) {
        let clock = self.clock;
        for instance in self.instances.values_mut() {
            instance.live &= instance.until > clock;
        }
    }

    fn up(&self, handle: u64) -> bool {
        self.instances.get(&handle).is_some_and(|held| held.live)
    }

    fn held(&self, id: &Id) -> Option<&Job> {
        self.jobs.get(id).filter(|job| self.up(job.handle))
    }

    fn answer(&mut self, ask: Ask) -> Reply {
        self.sweep();
        match ask {
            Ask::Start { owner, until } => {
                let Some(handle) = self.last.checked_add(1) else {
                    return Reply::Full;
                };
                self.last = handle;
                let live = until > self.clock;
                let started = Instance { owner, until, live };
                self.instances.insert(handle, started);
                Reply::Started(handle)
            }
            Ask::List { owner } => {
                let rows = self.instances.iter().rev();
                let of = |held: &&Instance| owner.is_none_or(|owner| held.owner == owner);
                let live = rows.filter(|(_, held)| held.live && of(held));
                Reply::Listed(live.map(|(&handle, held)| (handle, held.until)).collect())
            }
            Ask::Stop { handle } => {
                if let Some(held) = self.instances.get_mut(&handle) {
                    held.live = false;
                }
                Reply::Stopped
            }
            Ask::Run { handle, id, body } => {
                if self.jobs.contains_key(&id) {
                    return Reply::Known;
                }
                if !self.up(handle) {
                    return Reply::NoInstance;
                }
                let _unread_by_the_made_backend = body;
                let job = Job {
                    handle,
                    output: Vec::new(),
                    finished: false,
                };
                self.jobs.insert(id, job);
                self.order.push(id);
                Reply::Accepted
            }
            Ask::Has { id } => Reply::Has(self.jobs.contains_key(&id)),
            Ask::Output { id, from, max } => {
                let Some(job) = self.held(&id) else {
                    return Reply::NoJob;
                };
                let end = job.output.len();
                let Some(start) = usize::try_from(from).ok().filter(|&start| start <= end) else {
                    return Reply::PastEnd;
                };
                let count = (max as usize).min(PAGE).min(end - start);
                Reply::Bytes(job.output[start..start + count].to_vec())
            }
            Ask::Job { id } => match self.jobs.get(&id) {
                None => Reply::Never,
                Some(job) if self.up(job.handle) => Reply::Up,
                Some(_) => Reply::Down,
            },
            Ask::Instance { handle } => match self.instances.get(&handle) {
                None => Reply::Never,
                Some(held) if held.live => Reply::Up,
                Some(_) => Reply::Down,
            },
            Ask::Clock => Reply::Clock(self.clock),
        }
    }
}
type Act = Box<dyn FnOnce(&mut State) + Send>;

enum Message {
    Ask(Ask, Sender<Reply>),
    Control(Act),
}

fn serve(receive: &Receiver<Message>) {
    let mut state = State::default();
    for message in receive {
        let (ask, reply) = match message {
            Message::Control(act) => {
                act(&mut state);
                continue;
            }
            Message::Ask(ask, reply) => (ask, reply),
        };
        let kind = ask.kind();
        state.asked.push(kind);
        let place = state.armed.iter().position(|(armed, _)| *armed == kind);
        let fault = place.map(|place| state.armed.remove(place).1);
        let answer = match fault {
            Some(Fault::Decline) => Some(Reply::Declined),
            Some(Fault::DropRequest) => None,
            Some(Fault::DropReply) => {
                let _lost = state.answer(ask);
                None
            }
            Some(Fault::Late(millis)) => {
                let answer = state.answer(ask);
                std::thread::sleep(Duration::from_millis(millis));
                Some(answer)
            }
            Some(Fault::Garble) => {
                let _replaced = state.answer(ask);
                Some(Reply::Clock(u64::MAX))
            }
            None => Some(state.answer(ask)),
        };
        if let Some(answer) = answer {
            let _ = reply.send(answer);
        }
    }
}

/// Clones of a `Line` share the same cut setting.
#[derive(Clone)]
pub struct Line {
    send: Sender<Message>,
    cut: Arc<AtomicBool>,
}

impl Line {
    /// Requests of this `Line` and of its clones reach `carry` one at a time on one thread. A request that
    /// `carry` answers with `None` returns `Lost::NoAnswer`.
    pub fn through(mut carry: impl FnMut(Ask) -> Option<Reply> + Send + 'static) -> Self {
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            for message in receive {
                if let Message::Ask(ask, reply) = message
                    && let Some(answer) = carry(ask)
                {
                    let _ = reply.send(answer);
                }
            }
        });
        Self {
            send,
            cut: Arc::default(),
        }
    }

    pub fn cut(&self, cut: bool) {
        self.cut.store(cut, Ordering::SeqCst);
    }

    /// `ask` returns `Lost::Unreached` if the line is cut or the send fails. After a successful send, `ask`
    /// returns `Lost::NoAnswer` if the reply channel disconnects or the wait times out after `bound`.
    pub fn ask(&self, ask: Ask, bound: Duration) -> Result<Reply, Lost> {
        if self.cut.load(Ordering::SeqCst) {
            return Err(Lost::Unreached);
        }
        let (send, receive) = mpsc::channel();
        if self.send.send(Message::Ask(ask, send)).is_err() {
            return Err(Lost::Unreached);
        }
        receive.recv_timeout(bound).map_err(|lost| match lost {
            RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected => Lost::NoAnswer,
        })
    }
}
/// The backend thread processes controls and requests serially.
pub struct Backend {
    send: Mutex<Sender<Message>>,
}

impl Backend {
    #[must_use]
    pub fn start() -> Self {
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || serve(&receive));
        let send = Mutex::new(send);
        Self { send }
    }

    fn sender(&self) -> Sender<Message> {
        let send = self.send.lock().unwrap_or_else(PoisonError::into_inner);
        send.clone()
    }

    #[must_use]
    pub fn line(&self) -> Line {
        Line {
            send: self.sender(),
            cut: Arc::default(),
        }
    }

    fn with<T: Send + 'static>(&self, act: impl FnOnce(&mut State) -> T + Send + 'static) -> T {
        let (send, receive) = mpsc::channel();
        let act: Act = Box::new(move |state| {
            state.sweep();
            let _ = send.send(act(state));
        });
        let sent = self.sender().send(Message::Control(act));
        sent.expect("the backend's thread runs");
        receive.recv().expect("the backend answers a control")
    }

    pub fn set_clock(&self, now: u64) {
        self.with(move |state| state.clock = now);
    }

    pub fn arm(&self, kind: AskKind, fault: Fault) {
        self.with(move |state| state.armed.push((kind, fault)));
    }

    pub fn disarm(&self) {
        self.with(|state| state.armed.clear());
    }

    pub fn stop(&self, handle: u64) {
        self.with(move |state| {
            if let Some(held) = state.instances.get_mut(&handle) {
                held.live = false;
            }
        });
    }

    pub fn append(&self, id: Id, bytes: &[u8]) -> bool {
        let bytes = bytes.to_vec();
        self.with(move |state| {
            let up = state.held(&id).is_some();
            if let Some(job) = state.jobs.get_mut(&id).filter(|_| up) {
                job.output.extend_from_slice(&bytes);
            }
            up
        })
    }

    pub fn finish(&self, id: Id, result: &[u8]) -> bool {
        let result = result.to_vec();
        self.with(move |state| {
            let up = state.held(&id).is_some();
            let Some(job) = state.jobs.get_mut(&id).filter(|job| up && !job.finished) else {
                return false;
            };
            job.finished = true;
            state.results.push((id, result));
            true
        })
    }

    #[must_use]
    pub fn results(&self) -> Vec<(Id, Vec<u8>)> {
        self.with(|state| std::mem::take(&mut state.results))
    }

    #[must_use]
    pub fn clock(&self) -> u64 {
        self.with(|state| state.clock)
    }

    #[must_use]
    pub fn instances(&self) -> Vec<InstanceRow> {
        self.with(|state| {
            let rows = state.instances.iter().map(|(&handle, held)| InstanceRow {
                handle,
                owner: held.owner,
                until: held.until,
                live: held.live,
            });
            rows.collect()
        })
    }

    #[must_use]
    pub fn jobs(&self) -> Vec<JobRow> {
        self.with(|state| {
            let rows = state.order.iter().map(|id| {
                let job = &state.jobs[id];
                JobRow {
                    id: *id,
                    handle: job.handle,
                    held: state.up(job.handle),
                    finished: job.finished,
                    output: job.output.len(),
                }
            });
            rows.collect()
        })
    }

    #[must_use]
    pub fn asked(&self) -> Vec<AskKind> {
        self.with(|state| state.asked.clone())
    }
}
