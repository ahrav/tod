use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::Arc;

use tod_core::ports::clock::Clock;

use super::Stops;
use super::args::Region;
use super::layout::Layout;
use super::stop::Stop;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Stores,
    Spool,
    Sink,
    Connections,
    Listener,
    Gate,
}

impl Reason {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Stores => "stores",
            Self::Spool => "spool",
            Self::Sink => "sink",
            Self::Connections => "connections",
            Self::Listener => "listener",
            Self::Gate => "gate",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Starting,
    Healthy,
    Unhealthy(Reason),
}

impl Status {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Healthy => "healthy",
            Self::Unhealthy(_) => "unhealthy",
        }
    }
}

pub struct HealthFile {
    path: PathBuf,
    new: PathBuf,
    clock: Arc<dyn Clock>,
    started_at_ms: u64,
    region: Region,
    stops: Stops,
    last: Option<Status>,
}

impl HealthFile {
    pub fn new(layout: &Layout, region: Region, clock: Arc<dyn Clock>, stops: Stops) -> Self {
        let started_at_ms = clock.now().as_millis();
        Self {
            path: layout.health().to_path_buf(),
            new: layout.health_new().to_path_buf(),
            clock,
            started_at_ms,
            region,
            stops,
            last: None,
        }
    }

    pub fn write(&mut self, status: Status) -> io::Result<()> {
        if self.last == Some(status) {
            return Ok(());
        }
        if !follows(self.last, status) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let line = self.line(status, self.clock.now().as_millis());
        match fs::remove_file(&self.new) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        (self.stops)(Stop::Cleared);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&self.new)?;
        file.set_permissions(Permissions::from_mode(0o600))?;
        file.write_all(line.as_bytes())?;
        drop(file);
        (self.stops)(Stop::Written(status));
        fs::rename(&self.new, &self.path)?;
        self.last = Some(status);
        if status == Status::Starting {
            (self.stops)(Stop::Starting);
        }
        Ok(())
    }

    fn line(&self, status: Status, at_ms: u64) -> String {
        let reason = match status {
            Status::Unhealthy(reason) => format!("\"{}\"", reason.word()),
            Status::Starting | Status::Healthy => "null".to_owned(),
        };
        format!(
            "{{\"v\":1,\"status\":\"{}\",\"reason\":{reason},\"at_ms\":{at_ms},\"started_at_ms\":{},\"pid\":{},\"mode\":\"shadow\",\"region\":\"{}\"}}\n",
            status.word(),
            self.started_at_ms,
            std::process::id(),
            self.region.as_str(),
        )
    }
}

const fn follows(last: Option<Status>, next: Status) -> bool {
    match (last, next) {
        (None, Status::Starting)
        | (Some(Status::Starting | Status::Healthy), Status::Healthy | Status::Unhealthy(_))
        | (Some(Status::Unhealthy(_)), Status::Unhealthy(_)) => true,
        (None, Status::Healthy | Status::Unhealthy(_))
        | (Some(_), Status::Starting)
        | (Some(Status::Unhealthy(_)), Status::Healthy) => false,
    }
}
