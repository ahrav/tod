use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tod_core::ports::clock::Clock;

use super::Wired;
use crate::world::World;

static NEXT: AtomicU64 = AtomicU64::new(0);

pub struct Served {
    child: Child,
    path: PathBuf,
    pub tick: u64,
}

impl Served {
    pub fn spawn(program: &Path, tick: u64) -> io::Result<Self> {
        let number = NEXT.fetch_add(1, Ordering::SeqCst);
        let name = format!("retrieval-wire-{}-{number}.sock", std::process::id());
        let path = std::env::temp_dir().join(name);
        let mut command = Command::new(program);
        command.arg(&path).arg(tick.to_string());
        let mut child = command.stdout(Stdio::piped()).spawn()?;
        let mut line = String::new();
        if let Some(out) = child.stdout.take() {
            BufReader::new(out).read_line(&mut line)?;
        }
        if line.trim() != "ready" {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other("the provider's process did not start"));
        }
        Ok(Served { child, path, tick })
    }

    pub fn link(&self, clock: Arc<dyn Clock>, mirror: World) -> io::Result<Wired> {
        Wired::connect(&self.path, self.tick, clock, mirror)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn has_ended(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)))
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.path);
    }
}
