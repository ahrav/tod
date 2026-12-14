use std::sync::Arc;

use crate::support::{NoScan, Rig};
use tod_core::ports::wiring::Ports;
use tod_core::records::WorkerId;
use tod_kernel::Kernel;

impl Rig {
    pub fn logged_ports(&self) -> (Ports, Arc<NoScan>) {
        let (mut ports, store) = self.worker_ports();
        ports.destination = self.destination.sharing("worker", vec![]);
        (ports, store)
    }

    pub fn logged_worker(&self) -> Kernel {
        let (ports, _) = self.logged_ports();
        Kernel::new(ports, WorkerId::mint(self.at(), self.draw()).unwrap())
    }
}
