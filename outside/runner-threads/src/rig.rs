use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tod_core::ports::runner::{PeerMove, Runner, ScriptedPeer};
use tod_core::records::{TaskId, Timestamp};
use tod_core::run::RunReply;

use crate::further::{self, Case, Harness, Script};
use crate::{MakePeer, peers};

pub type MakeScripted = dyn Fn(TaskId) -> Box<dyn ScriptedPeer> + Send + Sync;

#[derive(Default)]
pub struct Rig {
    script: Arc<Mutex<Option<Script>>>,
    made: Arc<AtomicU32>,
    ended: Arc<AtomicU32>,
}

struct Counted {
    inner: Option<Box<dyn ScriptedPeer>>,
    ended: Arc<AtomicU32>,
}

impl ScriptedPeer for Counted {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let inner = self.inner.as_mut();
        inner.map_or(PeerMove::Hang, |inner| inner.next(reply))
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.ended.fetch_add(1, Ordering::SeqCst);
    }
}

#[must_use]
pub fn tasks() -> [TaskId; 2] {
    [1, 2].map(|draw| {
        TaskId::mint(Timestamp::from_millis(5), draw).expect("a time inside the id range")
    })
}

impl Rig {
    pub fn arm(&self, script: Script) {
        self.set(Some(script));
    }

    pub fn set(&self, script: Option<Script>) {
        *self.script.lock().unwrap_or_else(PoisonError::into_inner) = script;
    }

    #[must_use]
    pub fn made(&self) -> u32 {
        self.made.load(Ordering::SeqCst)
    }

    #[must_use]
    pub fn ended(&self) -> u32 {
        self.ended.load(Ordering::SeqCst)
    }

    fn take(script: &Mutex<Option<Script>>) -> Option<Script> {
        script.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    pub fn thread_factory(&self) -> Box<MakePeer> {
        let script = Arc::clone(&self.script);
        let (made, ended) = (Arc::clone(&self.made), Arc::clone(&self.ended));
        Box::new(move |task| {
            made.fetch_add(1, Ordering::SeqCst);
            let armed = Self::take(&script);
            let peer = armed.map_or_else(peers::hang, |script| further::plays(script, task));
            let ended = Arc::clone(&ended);
            Box::new(move |requests, replies| {
                peer(requests, replies);
                ended.fetch_add(1, Ordering::SeqCst);
            })
        })
    }

    pub fn scripted_factory(&self) -> Box<MakeScripted> {
        let script = Arc::clone(&self.script);
        let (made, ended) = (Arc::clone(&self.made), Arc::clone(&self.ended));
        Box::new(move |task| {
            made.fetch_add(1, Ordering::SeqCst);
            let armed = Self::take(&script);
            let inner = armed.and_then(|script| further::scripted(script, task));
            let ended = Arc::clone(&ended);
            Box::new(Counted { inner, ended })
        })
    }

    pub fn run(&self, case: Case, port: &dyn Runner, pace: &dyn Fn(), idle_bound: u32, run: u64) {
        let harness = Harness {
            port,
            arm: &|script| self.arm(script),
            pace,
            idle_bound,
            tasks: tasks(),
            run,
            peers_made: &|| self.made(),
            peers_ended: &|| self.ended(),
        };
        case(&harness);
    }
}
