use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io::{self, ErrorKind};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use tod_core::records::TaskId;

pub const PROMPT_MAX: usize = 65_536;

#[derive(Debug, Clone)]
pub struct Settings {
    pub sessions: PathBuf,
    pub working: PathBuf,
    pub pairs: Vec<(String, String)>,
    pub program: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unlaunched {
    Prompt,
    WorkingRoot,
    Directory(ErrorKind),
}

/// Before removing or creating either task directory, `launch` returns `Unlaunched::Prompt` if `prompt` exceeds
/// `PROMPT_MAX` bytes or contains invalid UTF-8. It returns `Unlaunched::WorkingRoot` if `settings.working` contains
/// invalid UTF-8 or is a relative path.
pub fn launch(
    settings: &Settings,
    task: TaskId,
    prompt: &[u8],
) -> Result<Vec<OsString>, Unlaunched> {
    if prompt.len() > PROMPT_MAX || std::str::from_utf8(prompt).is_err() {
        return Err(Unlaunched::Prompt);
    }
    if settings.working.to_str().is_none() || !settings.working.is_absolute() {
        return Err(Unlaunched::WorkingRoot);
    }
    let name = task.to_string();
    let (session, place) = (settings.sessions.join(&name), settings.working.join(&name));
    remade(&session, &place, prompt).map_err(|error| Unlaunched::Directory(error.kind()))?;
    let mut words: Vec<OsString> = vec!["peer".into(), session.into(), place.into()];
    let pairs = settings.pairs.iter();
    words.extend(pairs.map(|(name, value)| format!("{name}={value}").into()));
    words.push("--".into());
    words.extend(settings.program.iter().map(OsString::from));
    Ok(words)
}

fn remade(session: &Path, place: &Path, prompt: &[u8]) -> io::Result<()> {
    for dir in [session, place] {
        match fs::remove_dir_all(dir) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    for dir in [session, place] {
        DirBuilder::new().mode(0o700).create(dir)?;
    }
    fs::write(session.join("prompt.md"), prompt)
}
