use std::ffi::OsString;
use std::path::Path;

pub const CLIENT: &str = "/usr/bin/systemd-run";
pub const MEMORY_MAX: u64 = 4 << 30;
pub const TASKS_MAX: u32 = 256;
pub const PLACE_MAX: u64 = 1 << 30;

const COVERED: [&str; 5] = ["/run", "/tmp", "/var/tmp", "/dev/shm", "/dev/mqueue"];
const HOMES: [&str; 3] = ["/home", "/root", "/run/user"];

/// One transient service of the calling user's service manager.
#[derive(Debug)]
pub struct Unit<'a> {
    pub name: &'a str,
    pub run_max_ms: u64,
    pub hidden: &'a Path,
    pub cover: &'a Path,
    pub session: &'a Path,
    pub image: &'a Path,
    pub seen: &'a [&'a Path],
    pub place: &'a Path,
    pub wrap: &'a [OsString],
    pub command: &'a [OsString],
}

impl Unit<'_> {
    /// `words` compares `hidden`, `cover`, `session`, `image`, `seen` and `place` by text alone. The caller supplies
    /// host-resolved paths. `words` returns `None` if `wrap` or `command` is empty or a `plain` check fails.
    #[must_use]
    pub fn words(&self) -> Option<Vec<OsString>> {
        let name = self.name;
        // `env -i` reads a leading `NAME=VALUE` as a pair.
        let first = plain(Path::new(self.wrap.first()?))?;
        plain(Path::new(self.command.first()?))?;
        let (hidden, cover) = (plain(self.hidden)?, plain(self.cover)?);
        let (place, session) = (plain(self.place)?, plain(self.session)?);
        let image = plain(self.image)?;
        let seen: Option<Vec<&str>> = self.seen.iter().copied().map(plain).collect();
        let seen = seen?;
        let fixed = || COVERED.into_iter().chain(HOMES);
        if within(cover, hidden) || fixed().chain([cover]).any(|at| within(hidden, at)) {
            return None;
        }
        let outside = |path: &str| path == cover || !within(path, cover);
        if outside(place) || outside(session) {
            return None;
        }
        let masks = || COVERED.into_iter().chain([cover, hidden]);
        let crossed = |path: &&str| masks().any(|at| within(path, at) || within(at, path));
        if within(image, hidden) || seen.iter().any(crossed) {
            return None;
        }
        let shown = seen.iter().any(|path| within(first, path));
        let at_home = HOMES.iter().any(|at| within(first, at));
        if masks().any(|at| within(first, at)) || (at_home && !shown) {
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
        property("ReadOnlyPaths=/sys/fs/cgroup");
        property("PrivateUsers=yes");
        property("PrivateNetwork=yes");
        property("PrivateIPC=yes");
        property("KeyringMode=private");
        property("ProtectSystem=strict");
        property("ProtectHome=tmpfs");
        property(&format!("InaccessiblePaths={hidden}"));
        property(&format!("TemporaryFileSystem={cover}:ro"));
        for path in binds {
            property(&format!("BindReadOnlyPaths={path}"));
        }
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
