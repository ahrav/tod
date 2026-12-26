use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command};

use tod_core::records::TaskId;
use tod_sandbox_unit::unit;

use super::{Hosting, LinkProcess, piped};
use crate::cli;
use crate::link::names;
use crate::serve::run::LIMITS;

pub const LINK_PORT: u16 = 8470;

/// `SessionUnit` hosts `tod link` in a unit of its own.
#[derive(Debug)]
pub struct SessionUnit {
    pub client: PathBuf,
    pub user: fn() -> io::Result<u32>,
    pub image: PathBuf,
    pub words: Vec<OsString>,
    pub settings: cli::UnitSettings,
}

impl SessionUnit {
    #[must_use]
    pub fn new(image: PathBuf, words: Vec<OsString>, settings: cli::UnitSettings) -> Self {
        Self {
            client: unit::CLIENT.into(),
            user: || fs::metadata("/proc/self").map(|found| found.uid()),
            image,
            words,
            settings,
        }
    }

    fn client_words(&self) -> io::Result<Vec<OsString>> {
        let [session, place, rest @ ..] = &self.words[..] else {
            return Err(ErrorKind::InvalidInput.into());
        };
        let image = self.image.canonicalize()?;
        let (session, place) = (Path::new(session), Path::new(place));
        let (cover, hide) = (&self.settings.cover, &self.settings.hide);
        let covered = session.starts_with(cover) && place.starts_with(cover);
        let show = &self.settings.show;
        let opened = |path: &PathBuf| path.starts_with(cover) || path.starts_with(hide);
        if !covered || show.iter().any(opened) {
            return Err(ErrorKind::InvalidInput.into());
        }
        let task = session.file_name().and_then(OsStr::to_str);
        let task = task.and_then(|name| name.parse::<TaskId>().ok());
        let task = task.ok_or(ErrorKind::InvalidInput)?;
        let port = LINK_PORT.to_string();
        let mut command: Vec<OsString> = vec![(&image).into(), "link".into()];
        command.extend([session.into(), place.into(), "--port".into(), port.into()]);
        command.extend_from_slice(rest);
        let mut seen = vec![session, &image];
        seen.extend(show.iter().map(PathBuf::as_path));
        let unit = unit::Unit {
            name: &format!("tod-session-{task}"),
            run_max_ms: LIMITS.deadline_ms,
            hidden: hide,
            cover,
            seen: &seen,
            place,
            wrap: &self.settings.wrap,
            command: &command,
        };
        unit.words().ok_or_else(|| ErrorKind::InvalidInput.into())
    }
}

impl Hosting for SessionUnit {
    type Input = ChildStdin;
    type Output = ChildStdout;
    type Child = Child;

    fn own_names(&self) -> Option<io::Result<Vec<u8>>> {
        Some(names::own())
    }

    fn start(self) -> io::Result<(ChildStdin, ChildStdout, Child)> {
        let words = self.client_words()?;
        let runtime = format!("/run/user/{}", (self.user)()?);
        let mut client = Command::new(self.client);
        client.args(words).env_clear();
        piped(client.env("XDG_RUNTIME_DIR", runtime))
    }

    fn end(client: Child) -> io::Result<()> {
        LinkProcess::end(client)
    }
}
