use std::error::Error;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::stores;

pub const HEALTH: &str = "health.json";
pub const TOD: &str = "var/tod";
pub const HEALTH_NEW: &str = "health.json.new";
pub const HEALTH_NEXT: &str = "health.json.next";
pub const DATA: &str = "data";
pub const CLIENT: &str = "client";
pub const AGENT: &str = "agent";
pub const SESSIONS: &str = "sessions";
pub const WORK: &str = "work";
pub const INPUTS: &str = "inputs";
pub const ERRORS: &str = "errors";
pub const ROOT: &str = "root";
/// `tod_sandbox_unit::unit::Unit::words` binds this directory of the sessions' root at the unit's `/sys`.
pub const SYS: &str = "root/sys";
pub const SPOOL: &str = "spool";
pub const SINK: &str = "sink.jsonl";
pub const SANDBOX: &str = "sandbox";
pub const LEFTOVERS: usize = 8;
pub(crate) const RESTORING: &str = "restoring";
pub(crate) const STAGING: &str = "setup-";
const KEPT: [&str; 5] = [DATA, HEALTH, HEALTH_NEW, HEALTH_NEXT, CLIENT];

/// `serves` strips trailing separators and interior `.` components from `dir`, then answers whether the result
/// is a directory that holds an entry `SPOOL` or `SINK`, by `fs::symlink_metadata` alone.
#[must_use]
pub fn serves(dir: &Path) -> bool {
    let dir: PathBuf = dir.components().collect();
    let entry = |name| fs::symlink_metadata(dir.join(name)).is_ok();
    fs::symlink_metadata(&dir).is_ok_and(|found| found.is_dir()) && (entry(SPOOL) || entry(SINK))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    tod: PathBuf,
    health: PathBuf,
    health_new: PathBuf,
    health_next: PathBuf,
    data: PathBuf,
    client: PathBuf,
    user: u32,
    pub(super) triage_cap: Option<tod_core::records::Cost>,
}

impl Layout {
    /// `make` and `make_client` use the UID that `new` obtains from `stores::run_user`.
    pub fn new(root: &Path) -> io::Result<Self> {
        let tod = stores::resolve(&root.join(TOD))?;
        Ok(Self {
            health: tod.join(HEALTH),
            health_new: tod.join(HEALTH_NEW),
            health_next: tod.join(HEALTH_NEXT),
            data: tod.join(DATA),
            client: tod.join(CLIENT),
            tod,
            user: stores::run_user()
                .map_err(|error| io::Error::new(error.kind(), Unread(error)))?,
            triage_cap: None,
        })
    }

    #[must_use]
    pub fn tod(&self) -> &Path {
        &self.tod
    }

    #[must_use]
    pub fn health(&self) -> &Path {
        &self.health
    }

    #[must_use]
    pub fn health_new(&self) -> &Path {
        &self.health_new
    }

    #[must_use]
    pub fn health_next(&self) -> &Path {
        &self.health_next
    }

    #[must_use]
    pub fn data(&self) -> &Path {
        &self.data
    }

    /// The home of the platform's client.
    #[must_use]
    pub fn client(&self) -> &Path {
        &self.client
    }

    #[must_use]
    pub const fn user(&self) -> u32 {
        self.user
    }

    pub fn make(&self) -> io::Result<()> {
        self.made().map_err(|(_, error)| error)
    }

    /// `made` pairs a missing-parent error with `self.tod()` and a `make_owned_dir` error with its target
    /// path.
    pub fn made(&self) -> Result<(), (&Path, io::Error)> {
        let var = self
            .tod
            .parent()
            .ok_or((self.tod(), io::ErrorKind::InvalidInput.into()))?;
        stores::make_owned_dir(var, self.user).map_err(|error| (var, error))?;
        stores::make_owned_dir(&self.tod, self.user).map_err(|error| (self.tod(), error))
    }

    pub fn make_client(&self) -> io::Result<()> {
        self.make()?;
        stores::make_owned_dir(&self.client, self.user)
    }

    pub fn make_agent(&self) -> Result<(), (PathBuf, io::Error)> {
        let agent = self.tod.join(AGENT);
        let root = agent.join(ROOT);
        let parts = [SESSIONS, WORK, INPUTS, ERRORS, ROOT, SYS].map(|part| agent.join(part));
        for dir in [agent].into_iter().chain(parts) {
            stores::make_owned_dir(&dir, self.user).map_err(|error| (dir, error))?;
        }
        bare(root, self.user)
    }

    fn keeps(&self, name: &OsStr) -> bool {
        let configured = self.triage_cap.is_some() && name == AGENT;
        configured || KEPT.iter().any(|kept| name == *kept)
    }

    pub fn leftovers(&self) -> io::Result<usize> {
        let mut count = 0;
        for entry in fs::read_dir(&self.tod)? {
            let name = entry?.file_name();
            count += usize::from(!self.keeps(&name));
        }
        Ok(count)
    }

    /// `foreign` lists `self.tod` and returns the first name in byte order outside `DATA`, `HEALTH`, `HEALTH_NEW`,
    /// `HEALTH_NEXT`, `CLIENT` and the staging names. The listing's descriptor closes before `foreign` returns.
    pub(crate) fn foreign(&self) -> io::Result<Option<OsString>> {
        let mut first: Option<OsString> = None;
        for entry in fs::read_dir(&self.tod)? {
            let name = entry?.file_name();
            let own = self.keeps(&name) || staging(&name);
            if !own && first.as_ref().is_none_or(|first| name < *first) {
                first = Some(name);
            }
        }
        Ok(first)
    }

    /// `crowded` counts entries in `self.tod` whose names fall outside `KEPT` (`DATA`, `HEALTH`, `HEALTH_NEW`,
    /// `HEALTH_NEXT`, `CLIENT`) toward `LEFTOVERS`. It returns `Some("<count> entries beside data, at the bound of
    /// <LEFTOVERS>")` for a count at or above `LEFTOVERS` and `None` below `LEFTOVERS`. `crowded` propagates errors
    /// from `self.leftovers()`.
    pub fn crowded(&self) -> io::Result<Option<String>> {
        let count = self.leftovers()?;
        let text = || format!("{count} entries beside data, at the bound of {LEFTOVERS}");
        Ok((count >= LEFTOVERS).then(text))
    }

    #[must_use]
    pub fn beside(data: &Path) -> Option<String> {
        let data = stores::resolved(data).ok()?;
        let layout = Self::new(data.ancestors().nth(3)?).ok()?;
        let same = data.components().eq(layout.data().components());
        let gone = |error: io::Error| error.kind() == io::ErrorKind::NotFound;
        (same && fs::symlink_metadata(layout.data()).is_err_and(gone)).then_some(())?;
        let text = layout.crowded().ok()??;
        Some(format!("{}: {text}", layout.tod().display()))
    }
}

/// `bare` takes a tree of directories and files of 0 bytes, each of `user`: the mount points that a manager leaves. It
/// returns the path of the first other entry with the refusal.
fn bare(root: PathBuf, user: u32) -> Result<(), (PathBuf, io::Error)> {
    let mut left = vec![root];
    while let Some(dir) = left.pop() {
        for entry in fs::read_dir(&dir).map_err(|error| (dir.clone(), error))? {
            let path = entry.map_err(|error| (dir.clone(), error))?.path();
            let found = fs::symlink_metadata(&path).map_err(|error| (path.clone(), error))?;
            let below = found.is_dir();
            let empty = below || (found.is_file() && found.len() == 0);
            if found.uid() != user || !empty {
                let refused = "no empty mount point of the service's user";
                return Err((path, io::Error::new(io::ErrorKind::InvalidData, refused)));
            }
            if below {
                left.push(path);
            }
        }
    }
    Ok(())
}

#[derive(Debug)]
struct Unread(io::Error);

impl fmt::Display for Unread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl Error for Unread {}

/// `unread` returns true when `Layout::new` propagates a `stores::run_user` error.
pub(super) fn unread(error: &io::Error) -> bool {
    error.get_ref().is_some_and(|inner| inner.is::<Unread>())
}

/// `staging` holds for `setup-` followed by 32 lowercase hexadecimal digits, the name that a first start gives its
/// staging directory.
fn staging(name: &OsStr) -> bool {
    let hex = name.as_encoded_bytes().strip_prefix(STAGING.as_bytes());
    let digit = |byte: &u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    hex.is_some_and(|hex| hex.len() == 32 && hex.iter().all(digit))
}

#[cfg(test)]
mod tests {
    use super::{AGENT, ERRORS, INPUTS, Layout, ROOT, SESSIONS, SYS, WORK, bare, staging};
    use crate::stores::Scratch;
    use std::ffi::OsStr;
    use std::fs;
    use std::io::ErrorKind;
    use std::os::unix::fs::{MetadataExt, symlink};

    #[test]
    fn a_directory_of_the_agent_of_another_owner_than_the_layout_s_user_is_refused() {
        let binary = std::env::current_exe().expect("the test binary");
        let place = binary.parent().expect("the test binary's directory");
        let case = Scratch::new(place, "layout-agent").expect("a new scratch directory");
        let mut layout = Layout::new(case.path()).expect("the run's user");
        layout.make().expect("the service's directories");
        layout.make_agent().expect("the agent's directories");
        let agent = layout.tod().join(AGENT);
        layout.user += 1;
        let refused = layout
            .make_agent()
            .map_err(|(dir, error)| (dir, error.kind()));
        assert_eq!(refused, Err((agent.clone(), ErrorKind::PermissionDenied)));
        layout.user -= 1;
        layout.make_agent().expect("the directories of its user");
        let parts = [SESSIONS, WORK, INPUTS, ERRORS, SYS, ROOT].map(|part| agent.join(part));
        let above = [&agent, layout.tod(), &case.path().join("var"), case.path()];
        let dirs = parts.into_iter().chain(above.map(Into::into));
        case.remove(&[], &dirs.collect::<Vec<_>>())
            .expect("the case's names are removed");
    }

    #[test]
    fn the_sessions_root_holds_the_mount_points_of_its_user_alone_and_a_start_clears_nothing() {
        let binary = std::env::current_exe().expect("the test binary");
        let place = binary.parent().expect("the test binary's directory");
        let case = Scratch::new(place, "layout-root").expect("a new scratch directory");
        let layout = Layout::new(case.path()).expect("the run's user");
        layout.make().expect("the service's directories");
        layout.make_agent().expect("an empty root");
        let root = layout.tod().join(AGENT).join(ROOT);
        fs::create_dir_all(root.join("home/svc/tod")).expect("a mount point");
        let (file, apart) = (root.join("home/held"), root.join("home/svc/tod"));
        fs::write(&file, "").expect("a mount point of a file");
        let stood = |path| fs::symlink_metadata(path).expect("it stands").ino();
        let before = [&file, &apart].map(stood);
        layout.make_agent().expect("a manager's mount points");
        assert_eq!([&file, &apart].map(stood), before, "a start leaves them");
        let refused = |user| bare(root.clone(), user).map_err(|(path, error)| (path, error.kind()));
        let named = |name: &str| Err((root.join(name), ErrorKind::InvalidData));
        fs::remove_dir(root.join("sys")).expect("an empty directory");
        assert_eq!(refused(layout.user + 1), named("home"), "another user");
        fs::write(apart.join("file"), "").expect("a file with no directory beside it");
        let alone = bare(apart.clone(), layout.user + 1).map_err(|(path, _)| path);
        assert_eq!(alone, Err(apart.join("file")), "a file of another user");
        let (byte, link) = (root.join("home/svc/tod/byte"), root.join("home/svc/link"));
        fs::write(&byte, "1").expect("a file of one byte");
        assert_eq!(refused(layout.user), named("home/svc/tod/byte"));
        assert_eq!(fs::read(&byte).expect("the file stands"), b"1");
        fs::remove_file(&byte).expect("the file is removed");
        symlink("/", &link).expect("a link");
        assert_eq!(refused(layout.user), named("home/svc/link"));
        fs::remove_file(&link).expect("the link is removed");
        assert_eq!(refused(layout.user), Ok(()));
        fs::remove_dir_all(case.path()).expect("the case's names are removed");
    }

    #[test]
    fn a_staging_name_is_the_prefix_and_32_lowercase_hexadecimal_digits() {
        let digits = "0123456789abcdef".repeat(2);
        let rows = [
            (format!("setup-{digits}"), true),
            (format!("setup-{}", "f".repeat(32)), true),
            (format!("setup-{}", &digits[..31]), false),
            (format!("setup-{digits}0"), false),
            (format!("setup-{}A", &digits[..31]), false),
            (format!("setup-{}g", &digits[..31]), false),
            (format!("setup{digits}"), false),
            (format!("Setup-{digits}"), false),
        ];
        for (name, held) in rows {
            assert_eq!(staging(OsStr::new(&name)), held, "{name}");
        }
    }
}
