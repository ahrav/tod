use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use tod_core::port_error::PortErrorKind;
use tod_core::ports::compute::{self, Compute, InMemoryCompute, Instance};
use tod_core::ports::intake::Arrival;
use tod_core::ports::sandbox::{
    self, InMemorySandbox, Presence, ResourceHandle, Sandbox, Submitted,
};
use tod_core::records::{CorrelationId, TaskId, Timestamp};

use crate::backend::{AskKind, Backend, Fault, Line};
use crate::{BOUND, WireCompute, WireSandbox, arrival, correlation, handle_of};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    LoseSubmitAnswer,
    DropSubmit,
    DeclineSubmit,
    LoseProvisionAnswer,
    LoseProbeAnswer,
    DeclineProbe,
    DeclineHeld,
    LoseHeldAnswer,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Figures {
    pub issued: u64,
    pub live: usize,
    pub accepted: usize,
    pub held: usize,
}

pub trait Controls: Send + Sync {
    fn set_clock(&self, now: u64);
    fn arm(&self, event: Event) -> bool;
    fn cut(&self, cut: bool);
    fn append(&self, job: CorrelationId, bytes: &[u8]) -> bool;
    fn finish(&self, job: CorrelationId, result: &[u8]) -> Option<Arrival>;
    fn end(&self, instance: Instance);
    fn submitted(&self) -> Vec<(CorrelationId, Instance)>;
    fn figures(&self) -> Figures;
}

pub struct Subject {
    pub compute: Arc<dyn Compute>,
    pub sandbox: Arc<dyn Sandbox>,
    pub controls: Arc<dyn Controls>,
    pub backend: Option<Arc<Backend>>,
    /// `again` builds the subject a restarted host holds: new adapter values over the same backend, or a new
    /// in-memory pair.
    pub again: Arc<dyn Fn() -> Subject + Send + Sync>,
}

pub type Adapters = Arc<dyn Fn(Line, Line) -> (Arc<dyn Compute>, Arc<dyn Sandbox>) + Send + Sync>;

pub type Make<'a> = dyn Fn() -> Subject + Sync + 'a;

struct MemoryControls {
    compute: Arc<InMemoryCompute>,
    sandbox: Arc<InMemorySandbox>,
    severed: AtomicBool,
    probes: AtomicU64,
    seen_live: std::sync::Mutex<Vec<CorrelationId>>,
}

impl MemoryControls {
    fn holds(&self, job: CorrelationId) -> bool {
        let severed = self.severed.load(Ordering::SeqCst);
        if severed {
            self.sandbox.restore();
        }
        let presence = self.sandbox.probe(ResourceHandle::Job(job));
        if severed {
            self.sandbox.sever();
        }
        let live = presence == Presence::Live;
        let mut seen = self
            .seen_live
            .lock()
            .unwrap_or_else(|held| held.into_inner());
        if live && !seen.contains(&job) {
            seen.push(job);
        }
        live
    }
}

impl Controls for MemoryControls {
    fn set_clock(&self, now: u64) {
        self.compute.reap(Timestamp::from_millis(now));
    }

    fn arm(&self, event: Event) -> bool {
        match event {
            Event::LoseSubmitAnswer => self.sandbox.lose_next_submit_response(),
            Event::DropSubmit => self.sandbox.fail_next_submit(PortErrorKind::OutcomeUnknown),
            Event::DeclineSubmit => self.sandbox.fail_next_submit(PortErrorKind::Unavailable),
            Event::LoseProvisionAnswer => self.compute.answer_unknown_once(),
            Event::LoseProbeAnswer
            | Event::DeclineProbe
            | Event::DeclineHeld
            | Event::LoseHeldAnswer => return false,
        }
        true
    }

    fn cut(&self, cut: bool) {
        self.severed.store(cut, Ordering::SeqCst);
        if cut {
            self.sandbox.sever();
        } else {
            self.sandbox.restore();
        }
    }

    fn append(&self, job: CorrelationId, bytes: &[u8]) -> bool {
        let holds = self.holds(job);
        if holds {
            self.sandbox.append(job, bytes);
        }
        holds
    }

    fn finish(&self, job: CorrelationId, result: &[u8]) -> Option<Arrival> {
        self.holds(job).then(|| self.sandbox.finish(job, result))
    }

    fn end(&self, instance: Instance) {
        let _ = self.compute.release(instance);
    }

    fn submitted(&self) -> Vec<(CorrelationId, Instance)> {
        let calls = self.sandbox.submitted();
        let mut jobs: Vec<(CorrelationId, Instance)> = Vec::new();
        for call in &calls {
            if !jobs.iter().any(|(job, _)| *job == call.correlation) {
                let new = |other: &&tod_core::ports::sandbox::Submission| {
                    other.correlation == call.correlation && other.answer == Ok(Submitted::New)
                };
                let first = calls.iter().find(new).unwrap_or(call);
                jobs.push((call.correlation, first.instance));
            }
        }
        jobs
    }

    fn figures(&self) -> Figures {
        let owner = TaskId::mint(Timestamp::from_millis(0), 0).expect("time 0 is in range");
        let far = Timestamp::from_millis(u64::MAX);
        let mark = self
            .compute
            .provision(owner, far)
            .expect("a handle is free");
        let _ = self.compute.release(mark);
        let before = self.probes.fetch_add(1, Ordering::SeqCst);
        let calls = self.sandbox.submitted();
        let taken = |answer: &Result<Submitted, PortErrorKind>| answer.is_ok();
        let answered = calls.iter().filter(|call| taken(&call.answer));
        let mut accepted: Vec<CorrelationId> = answered.map(|call| call.correlation).collect();
        for call in &calls {
            let _ = self.holds(call.correlation);
        }
        let seen = self
            .seen_live
            .lock()
            .unwrap_or_else(|held| held.into_inner());
        accepted.extend(seen.iter().copied());
        drop(seen);
        accepted.sort();
        accepted.dedup();
        let held = accepted.iter().filter(|job| self.holds(**job));
        Figures {
            issued: handle_of(mark) - 1 - before,
            live: self.compute.live().len(),
            accepted: accepted.len(),
            held: held.count(),
        }
    }
}

struct WireControls {
    backend: Arc<Backend>,
    sandbox_line: Line,
}

impl Controls for WireControls {
    fn set_clock(&self, now: u64) {
        self.backend.set_clock(now);
    }

    fn arm(&self, event: Event) -> bool {
        let (kind, fault) = match event {
            Event::LoseSubmitAnswer => (AskKind::Run, Fault::DropReply),
            Event::DropSubmit => (AskKind::Run, Fault::DropRequest),
            Event::DeclineSubmit => (AskKind::Run, Fault::Decline),
            Event::LoseProvisionAnswer => (AskKind::Start, Fault::DropReply),
            Event::LoseProbeAnswer => (AskKind::Job, Fault::DropReply),
            Event::DeclineProbe => (AskKind::Job, Fault::Decline),
            Event::DeclineHeld => (AskKind::List, Fault::Decline),
            Event::LoseHeldAnswer => (AskKind::List, Fault::DropReply),
        };
        self.backend.arm(kind, fault);
        true
    }

    fn cut(&self, cut: bool) {
        self.sandbox_line.cut(cut);
    }

    fn append(&self, job: CorrelationId, bytes: &[u8]) -> bool {
        self.backend.append(job.to_bytes(), bytes)
    }

    fn finish(&self, job: CorrelationId, result: &[u8]) -> Option<Arrival> {
        let id = job.to_bytes();
        let queued = self.backend.finish(id, result);
        let _published_here = self.backend.results();
        queued.then(|| arrival(id, result))
    }

    fn end(&self, instance: Instance) {
        self.backend.stop(handle_of(instance));
    }

    fn submitted(&self) -> Vec<(CorrelationId, Instance)> {
        let jobs = self.backend.jobs().into_iter();
        jobs.map(|job| (correlation(job.id), Instance::new(job.handle)))
            .collect()
    }

    fn figures(&self) -> Figures {
        let instances = self.backend.instances();
        let jobs = self.backend.jobs();
        Figures {
            issued: instances.len() as u64,
            live: instances.iter().filter(|row| row.live).count(),
            accepted: jobs.len(),
            held: jobs.iter().filter(|job| job.held).count(),
        }
    }
}

#[must_use]
pub fn memory() -> Subject {
    let compute = Arc::new(InMemoryCompute::default());
    let sandbox = Arc::new(InMemorySandbox::new(Arc::clone(&compute)));
    let controls = MemoryControls {
        compute: Arc::clone(&compute),
        sandbox: Arc::clone(&sandbox),
        severed: AtomicBool::new(false),
        probes: AtomicU64::new(0),
        seen_live: std::sync::Mutex::default(),
    };
    Subject {
        compute,
        sandbox,
        controls: Arc::new(controls),
        backend: None,
        again: Arc::new(memory),
    }
}

/// `adapters` receives the compute line first and the sandbox line second. `WireControls` retains the sandbox
/// line.
#[must_use]
pub fn wired(backend: Arc<Backend>, adapters: Adapters) -> Subject {
    let sandbox_line = backend.line();
    let (compute, sandbox) = adapters(backend.line(), sandbox_line.clone());
    let controls = WireControls {
        backend: Arc::clone(&backend),
        sandbox_line,
    };
    let kept = Arc::clone(&backend);
    Subject {
        compute,
        sandbox,
        controls: Arc::new(controls),
        backend: Some(backend),
        again: Arc::new(move || wired(Arc::clone(&kept), Arc::clone(&adapters))),
    }
}

#[must_use]
pub fn sound_over(backend: Arc<Backend>) -> Subject {
    let adapters: Adapters = Arc::new(|compute, sandbox| {
        (
            Arc::new(WireCompute::new(compute, BOUND)),
            Arc::new(WireSandbox::new(sandbox, BOUND)),
        )
    });
    wired(backend, adapters)
}

#[must_use]
pub fn sound() -> Subject {
    sound_over(Arc::new(Backend::start()))
}

pub const COMMANDS: [&[u8]; 2] = [b"\x01first\0\xff request", b"\x01second request"];
pub const UNTIL: u64 = 60_000;

#[must_use]
pub fn owner(draw: u128) -> TaskId {
    TaskId::mint(Timestamp::from_millis(5), draw).expect("a time inside the id range")
}

pub fn compute_suite(make: &Make<'_>) {
    let subject = make();
    let until = Timestamp::from_millis(UNTIL);
    compute::conformance(&*subject.compute, [owner(1), owner(2)], until);
    compute::conformance(&*subject.compute, [owner(3), owner(4)], until);
}

fn provisioned(subject: &Subject, until: u64) -> Instance {
    let until = Timestamp::from_millis(until);
    let provision = subject.compute.provision(owner(1), until);
    provision.expect("provision answers")
}

pub fn submit_suite(make: &Make<'_>) {
    let subject = make();
    let instance = provisioned(&subject, UNTIL);
    sandbox::conformance(&*subject.sandbox, instance, COMMANDS, 1);
    sandbox::conformance(&*subject.sandbox, instance, COMMANDS, 2);
    let other = make();
    let instance = provisioned(&other, UNTIL);
    sandbox::conformance(&*other.sandbox, instance, COMMANDS, 1);
}

pub fn recovery_suite(make: &Make<'_>) {
    let subject = make();
    let reach = |reached: bool| subject.controls.cut(!reached);
    let release = |ended: Instance| {
        assert_eq!(subject.compute.release(ended), Ok(()), "release answers");
    };
    let instance = provisioned(&subject, UNTIL);
    sandbox::conformance_recovery(&*subject.sandbox, instance, &release, &reach, 3);
    let short = UNTIL / 2;
    let reap = |_: Instance| subject.controls.set_clock(short);
    let reaped = provisioned(&subject, short);
    sandbox::conformance_recovery(&*subject.sandbox, reaped, &reap, &reach, 4);
}

#[cfg(feature = "mutants")]
#[must_use]
pub fn broken(flaw: crate::broken::Flaw) -> Subject {
    use crate::broken::{BrokenCompute, BrokenSandbox, COMPUTE_FLAWS, FLAWS};
    let place = FLAWS.iter().position(|(listed, _)| *listed == flaw);
    let of_compute = place.expect("FLAWS lists every flaw") < COMPUTE_FLAWS;
    let adapters: Adapters = Arc::new(move |compute, sandbox| {
        if of_compute {
            (
                Arc::new(BrokenCompute::new(flaw, compute, BOUND)),
                Arc::new(WireSandbox::new(sandbox, BOUND)),
            )
        } else {
            (
                Arc::new(WireCompute::new(compute, BOUND)),
                Arc::new(BrokenSandbox::new(flaw, sandbox, BOUND)),
            )
        }
    });
    wired(Arc::new(Backend::start()), adapters)
}
