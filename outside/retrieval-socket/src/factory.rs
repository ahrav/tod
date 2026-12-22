use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use retrieval_port::adapter::Wired;
use retrieval_port::flaw::Flaw;
use tod_core::ports::retrieval::{Declined, Factory, Retrieval, Revision, Staging};
use tod_core::records::Timestamp;

use crate::desk::wall;
use crate::link::{Mend, Reading, Socket, Wait, Waiting};
use crate::remote::Remote;
use crate::routed::Routed;
use crate::served::SILENT;
use crate::watched::Watched;

pub struct Socketed {
    pub remote: Remote,
    pub port: Box<dyn Retrieval>,
}

impl Socketed {
    pub fn new(program: &Path, dir: &Path) -> Self {
        Self::with_clock(program, dir, Arc::new(wall))
    }

    pub fn with_clock(program: &Path, dir: &Path, clock: Reading) -> Self {
        let remote = Remote::start(program, dir);
        let socket = Socket::new(remote.data(), clock, Wait::Clock, Mend::Fresh);
        Self {
            port: Box::new(Wired::new(socket, Flaw::None)),
            remote,
        }
    }

    pub fn routed(program: &Path, dir: &Path) -> Self {
        Self::routed_by(program, dir, Waiting::BySocket)
    }

    pub fn routed_by(program: &Path, dir: &Path, waiting: Waiting) -> Self {
        let remote = Remote::start(program, dir);
        let mut routed = Routed::new(remote.data(), Arc::new(wall));
        routed.waiting = waiting;
        Self {
            port: Box::new(Wired::new(routed, Flaw::None)),
            remote,
        }
    }

    /// The socket adapter reads `clock`; the wrapper around it reads `wall`.
    pub fn watched(program: &Path, dir: &Path, clock: Reading, margin: Duration) -> Self {
        let remote = Remote::start(program, dir);
        let socket = Socket::new(remote.data(), clock, Wait::Clock, Mend::Fresh);
        let inner: Arc<dyn Retrieval> = Arc::new(Wired::new(socket, Flaw::None));
        Self {
            port: Box::new(Watched::new(inner, Arc::new(wall), margin)),
            remote,
        }
    }
}

impl Factory for Socketed {
    fn port(&self) -> &dyn Retrieval {
        self.port.as_ref()
    }

    fn now(&self) -> Timestamp {
        wall()
    }

    /// `HoldReply` lets the provider serve the next request, then suppresses the reply.
    fn stage(&self, staging: &Staging) -> Result<Option<Revision>, Declined> {
        if matches!(staging, Staging::HoldReply) {
            self.remote.arm(SILENT, 0, 0);
            return Ok(None);
        }
        Ok(self.remote.lay(staging))
    }

    fn reset_after_decline(&self) {
        self.remote.lay(&Staging::ClearFaults);
        self.remote.lay(&Staging::Available(true));
    }
}
