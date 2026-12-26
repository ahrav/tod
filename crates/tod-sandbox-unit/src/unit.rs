use std::ffi::OsString;
use std::path::Path;

pub const CLIENT: &str = "/usr/bin/systemd-run";
pub const MEMORY_MAX: u64 = 4 << 30;
pub const TASKS_MAX: u32 = 256;
pub const PLACE_MAX: u64 = 1 << 30;

/// One transient service of the calling user's service manager.
#[derive(Debug)]
pub struct Unit<'a> {
    pub name: &'a str,
    pub run_max_ms: u64,
    pub hidden: &'a Path,
    pub cover: &'a Path,
    pub seen: &'a [&'a Path],
    pub place: &'a Path,
    pub wrap: &'a [OsString],
    pub command: &'a [OsString],
}

impl Unit<'_> {
    #[must_use]
    pub fn words(&self) -> Option<Vec<OsString>> {
        let first = self.wrap.first()?.to_str()?;
        if !first.starts_with('/') || first.contains('=') {
            return None;
        }
        let (hidden, cover) = (plain(self.hidden)?, plain(self.cover)?);
        let place = plain(self.place)?;
        let mut words = vec![
            "--user".into(),
            "--quiet".into(),
            format!("--unit={}", self.name).into(),
            "--wait".into(),
            "--pipe".into(),
            "--collect".into(),
        ];
        let mut property = |text: &str| words.extend(["--property".into(), text.into()]);
        property("NoNewPrivileges=yes");
        property("ProtectControlGroups=yes");
        property("PrivateUsers=yes");
        property("PrivateNetwork=yes");
        property("ProtectSystem=strict");
        property("ProtectHome=tmpfs");
        property(&format!("InaccessiblePaths={hidden}"));
        property(&format!("TemporaryFileSystem={cover}:ro"));
        for path in self.seen {
            property(&format!("BindReadOnlyPaths={}", plain(path)?));
        }
        for path in ["/run", "/tmp", "/var/tmp", "/dev/shm", "/dev/mqueue"] {
            property(&format!("TemporaryFileSystem={path}:ro"));
        }
        property(&format!("TemporaryFileSystem={place}:size={PLACE_MAX}"));
        property(&format!("WorkingDirectory={place}"));
        property(&format!("RuntimeMaxSec={}ms", self.run_max_ms));
        property(&format!("MemoryMax={MEMORY_MAX}"));
        property(&format!("TasksMax={TASKS_MAX}"));
        words.extend(["--", "/usr/bin/env", "-i"].map(OsString::from));
        for word in self.wrap.iter().chain(self.command) {
            // The manager expands `$NAME` in a command's words and reads `$$` as one `$`.
            words.push(word.to_str()?.replace('$', "$$").into());
        }
        Some(words)
    }
}

/// The manager splits a property's value at white space and `:`, and expands `%` in it.
fn plain(path: &Path) -> Option<&str> {
    let text = path.to_str()?;
    let own = |byte: u8| byte.is_ascii_alphanumeric() || b"/._-+@".contains(&byte);
    (path.is_absolute() && text.bytes().all(own)).then_some(text)
}
