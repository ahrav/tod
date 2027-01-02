use std::ffi::OsString;
use std::path::Path;

pub const CLIENT: &str = "/usr/bin/systemd-run";
pub const MEMORY_MAX: u64 = 4 << 30;
pub const TASKS_MAX: u32 = 256;
pub const PLACE_MAX: u64 = 1 << 30;

/// The paths of the host's system that each unit shows. The manager passes over an absent path that stands behind `-`.
const SYSTEM: [&str; 6] = [
    "/usr",
    "/bin",
    "/sbin",
    "-/lib",
    "-/lib64",
    "-/etc/ld.so.cache",
];
/// `PrivateDevices=yes` binds the host's own `/dev/pts` and `/dev/hugepages` below the unit's `/dev`.
const COVERED: [&str; 7] = [
    "/run",
    "/tmp",
    "/var/tmp",
    "/dev/shm",
    "/dev/mqueue",
    "/dev/pts",
    "/dev/hugepages",
];
const HOMES: [&str; 3] = ["/home", "/root", "/run/user"];
/// A unit binds a shown path below this directory of its cover over the cover.
const BUILDS: &str = "builds";

/// One transient service of the calling user's service manager.
#[derive(Debug)]
pub struct Unit<'a> {
    pub name: &'a str,
    pub run_max_ms: u64,
    pub root: &'a Path,
    pub cover: &'a Path,
    pub session: &'a Path,
    pub image: &'a Path,
    pub seen: &'a [&'a Path],
    pub place: &'a Path,
    pub wrap: &'a [OsString],
    pub command: &'a [OsString],
}

impl Unit<'_> {
    /// `words` compares `root`, `cover`, `session`, `image`, `seen` and `place` by text alone. The caller supplies
    /// host-resolved paths and a `root` that holds the directory `sys`. `words` returns `None` if `wrap` or `command` is
    /// empty or a `plain` check fails.
    #[must_use]
    pub fn words(&self) -> Option<Vec<OsString>> {
        let name = self.name;
        // `env -i` reads a leading `NAME=VALUE` as a pair.
        let first = plain(Path::new(self.wrap.first()?))?;
        plain(Path::new(self.command.first()?))?;
        let (root, cover) = (plain(self.root)?, plain(self.cover)?);
        let (place, session) = (plain(self.place)?, plain(self.session)?);
        let image = plain(self.image)?;
        let seen: Option<Vec<&str>> = self.seen.iter().copied().map(plain).collect();
        let seen = seen?;
        let fixed = || COVERED.into_iter().chain(HOMES).chain(["/sys"]);
        let outside = |path: &str| path == cover || !within(path, cover);
        if [root, place, session].into_iter().any(outside) {
            return None;
        }
        let builds = format!("{cover}/{BUILDS}/");
        let masks = || COVERED.into_iter().chain([cover]);
        let crossed = |path: &&str| masks().any(|at| within(path, at) || within(at, path));
        if seen
            .iter()
            .any(|path| !path.starts_with(&builds) && crossed(path))
        {
            return None;
        }
        let system = SYSTEM.map(|path| path.trim_start_matches('-'));
        let held = |at: &&str| *at != first && within(first, at);
        let shown = system.iter().chain(&seen).any(held);
        if masks().any(|at| within(first, at)) || !shown {
            return None;
        }
        let binds = [&[session, image], &seen[..]].concat();
        let mounts = [&binds[..], &[cover, place]].concat();
        let twice = binds.contains(&cover) || binds.contains(&place);
        if twice || fixed().any(|at| mounts.contains(&at)) {
            return None;
        }
        let mut words = vec![
            "--user".into(),
            "--quiet".into(),
            format!("--unit={name}").into(),
            format!("--description={name}").into(),
            "--wait".into(),
            "--pipe".into(),
            "--collect".into(),
        ];
        let mut property = |text: &str| words.extend(["--property".into(), text.into()]);
        property("NoNewPrivileges=yes");
        property("ProtectControlGroups=yes");
        property("ReadOnlyPaths=+/sys/fs/cgroup");
        property("PrivateUsers=yes");
        property("PrivateNetwork=yes");
        property("PrivateIPC=yes");
        property("KeyringMode=private");
        property("SystemCallFilter=~@keyring");
        property("SystemCallErrorNumber=ENOSYS");
        property("PrivateDevices=yes");
        property("ProtectSystem=strict");
        property("ProtectHome=tmpfs");
        property(&format!("RootDirectory={root}"));
        property("MountAPIVFS=yes");
        property(&format!("TemporaryFileSystem={cover}:ro"));
        for path in SYSTEM.into_iter().chain(binds) {
            property(&format!("BindReadOnlyPaths={path}"));
        }
        // A manager of release 252 drops `TemporaryFileSystem=/sys` beside `MountAPIVFS=yes` and keeps the host's `/sys`. It
        // takes a bind there in the place of its own mount.
        property(&format!("BindReadOnlyPaths={root}/sys:/sys"));
        property("BindReadOnlyPaths=/sys/fs/cgroup");
        for path in COVERED {
            property(&format!("TemporaryFileSystem={path}:ro"));
        }
        property(&format!("TemporaryFileSystem={place}:size={PLACE_MAX}"));
        property(&format!("WorkingDirectory={place}"));
        property(&format!("RuntimeMaxSec={}ms", self.run_max_ms));
        property("KillSignal=SIGKILL");
        property(&format!("MemoryMax={MEMORY_MAX}"));
        // Swap would hold a further part of the command's memory beside `MemoryMax`.
        property("MemorySwapMax=0");
        // Behind a kill at `MemoryMax` the manager then stops no other process, so a command that lives on can say how its
        // program ended.
        property("OOMPolicy=continue");
        property(&format!("TasksMax={TASKS_MAX}"));
        property("LimitCORE=0");
        words.push("--".into());
        // The second `env -i` drops each variable that the wrapper sets.
        let env = ["/usr/bin/env", "-i"].map(OsString::from);
        for word in [&env, self.wrap, &env, self.command].concat() {
            // The manager expands `$NAME` in a command's words and reads `$$` as one `$`.
            words.push(word.to_str()?.replace('$', "$$").into());
        }
        Some(words)
    }
}

fn within(path: &str, at: &str) -> bool {
    Path::new(path).starts_with(at)
}

/// The manager splits a property's value at white space and `:`, reads quotes and backslashes in it and expands `%`.
fn plain(path: &Path) -> Option<&str> {
    let text = path.to_str()?;
    let mut parts = text.strip_prefix('/')?.split('/');
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || b"/._-+@".contains(&byte);
    let normal = parts.all(|part| !matches!(part, "" | "." | ".."));
    (normal && text.bytes().all(allowed)).then_some(text)
}
