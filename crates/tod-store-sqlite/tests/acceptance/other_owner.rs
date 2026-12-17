use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rusqlite::Connection;
use tod_store_sqlite::{ErrorClass, FILE_NAME, OpenError, SqliteStore};

use crate::harness::{fixed, owner_file};
use crate::scratch::Scratch;

const TEST: &str =
    "acceptance::p1::open_admits_a_standing_file_by_its_owner::refuses_another_owner";
const CHILD: &str = "TOD_OTHER_OWNER_CHILD";
const PARENT: &str = "TOD_OTHER_OWNER_PARENT";
const NAMESPACE: [&str; 3] = ["--user", "--map-root-user", "--mount"];
const OTHER: &str = "/etc/passwd";
const STORES: [&str; 4] = ["main", "adopted", "log", "sound"];

type Listing = Vec<(OsString, u32, u64, Option<Vec<u8>>)>;

fn refused() -> OpenError {
    OpenError::Failed {
        step: "check a store file's owner",
        class: ErrorClass::Other,
        code: 0,
    }
}

fn listing(dir: &Path) -> Listing {
    let listed = |name: OsString, path: &Path| {
        let found = fs::symlink_metadata(path).expect("read an entry's metadata");
        let bytes = found
            .is_file()
            .then(|| fs::read(path).expect("read a file"));
        (name, found.mode(), found.nlink(), bytes)
    };
    let mut all: Listing = fs::read_dir(dir)
        .expect("read a store directory")
        .map(|found| {
            let found = found.expect("read an entry");
            listed(found.file_name(), &found.path())
        })
        .collect();
    all.push(listed(".".into(), dir));
    all.sort();
    all
}

fn mount_namespace() -> Option<OsString> {
    fs::read_link("/proc/self/ns/mnt")
        .ok()
        .map(PathBuf::into_os_string)
}

fn host_runs_the_arm(case: &Path) -> bool {
    let probe = Command::new("unshare")
        .args(NAMESPACE)
        .arg("true")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    let other = fs::symlink_metadata(OTHER).ok();
    let own = fs::symlink_metadata(case).ok();
    let another = other
        .zip(own)
        .is_some_and(|(other, own)| other.is_file() && other.uid() != own.uid());
    probe && another
}

fn handed(named: &std::ffi::OsStr) -> PathBuf {
    let root = fs::canonicalize(env!("CARGO_TARGET_TMPDIR")).expect("resolve the scratch root");
    let resolved = fs::canonicalize(named).ok();
    let beneath = resolved.filter(|case| *case != root && case.starts_with(&root));
    let (own, parent) = (mount_namespace(), std::env::var_os(PARENT));
    match beneath {
        Some(case) if own.is_some() && parent.is_some() && own != parent => case,
        _ => panic!(
            "refused handoff: the case directory {named:?} beneath {root:?}, in the mount namespace \
             {own:?} beside the parent's {parent:?}"
        ),
    }
}

fn bind(target: &Path) {
    let bound = Command::new("mount")
        .arg("--bind")
        .arg(OTHER)
        .arg(target)
        .status()
        .expect("run mount");
    assert!(bound.success(), "bind {OTHER} over {}", target.display());
}

fn child(case: &Path) {
    let [main, adopted, log, sound] = STORES.map(|name| case.join(name));
    let caller = Connection::open(adopted.join(FILE_NAME)).expect("open the caller's connection");
    let targets = [
        main.join(FILE_NAME),
        adopted.join(FILE_NAME),
        log.join(format!("{FILE_NAME}-wal")),
    ];
    for target in &targets {
        bind(target);
    }
    let own = fs::symlink_metadata(case)
        .expect("read the case directory")
        .uid();
    for target in &targets {
        let found = fs::symlink_metadata(target).expect("read the bound file");
        assert!(
            found.is_file()
                && found.nlink() == 1
                && found.uid() != own
                && found.permissions().mode() & 0o077 != 0,
            "{}: a regular file of one name and another owner, with a group or other bit",
            target.display()
        );
    }
    let answers = [
        SqliteStore::open(&main, fixed(1)).map(drop),
        SqliteStore::from_connection(caller, fixed(1)).map(drop),
        SqliteStore::open(&log, fixed(1)).map(drop),
    ];
    assert_eq!(
        answers,
        [(); 3].map(|()| Err(refused())),
        "another owner's file at the name of store.db through open and from_connection, and at the \
         log's name through open"
    );
    drop(SqliteStore::open(&sound, fixed(1)).expect("a sound store opens inside the namespace"));
}

pub fn case() {
    if let Some(named) = std::env::var_os(CHILD) {
        child(&handed(&named));
        return;
    }
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "other-owner");
    fs::set_permissions(case.path(), fs::Permissions::from_mode(0o700)).expect("set 0700");
    let stores = STORES.map(|name| {
        let dir = case.store(name);
        drop(SqliteStore::create(&dir, fixed(1)).expect("create a store"));
        dir
    });
    owner_file(&stores[2].join(format!("{FILE_NAME}-wal")), &[]);
    let refused_stores = &stores[..3];
    let before: Vec<_> = refused_stores.iter().map(|dir| listing(dir)).collect();
    if host_runs_the_arm(case.path()) {
        let binary = std::env::current_exe().expect("the test binary's path");
        let mut command = Command::new("unshare");
        command
            .args(NAMESPACE)
            .arg(binary)
            .args([TEST, "--exact", "--nocapture", "--test-threads=1"])
            .env(CHILD, case.path())
            .env_remove(PARENT)
            .stdin(Stdio::null());
        if let Some(parent) = mount_namespace() {
            command.env(PARENT, parent);
        }
        let run = command.output().expect("run the child in a namespace");
        let out = String::from_utf8_lossy(&run.stdout);
        assert!(
            run.status.success() && out.contains("test result: ok. 1 passed"),
            "the case in the namespace: {out}\n{}",
            String::from_utf8_lossy(&run.stderr)
        );
        let after: Vec<_> = refused_stores.iter().map(|dir| listing(dir)).collect();
        assert!(
            after == before,
            "each refused store as found around the child"
        );
    } else {
        crate::engine_mutex::waived_arm!(
            "other-owner",
            "refuses_another_owner: a file of another owner at a store's names: the host gives no user \
             namespace with a mount or no file of another owner to bind"
        );
    }
    let [main, adopted, log, sound] = &stores;
    for dir in [main, log, sound] {
        drop(SqliteStore::open(dir, fixed(1)).expect("the store opens in the parent"));
    }
    let caller = Connection::open(adopted.join(FILE_NAME)).expect("open the caller's connection");
    let store =
        SqliteStore::from_connection(caller, fixed(1)).expect("the store adopts in the parent");
    drop(store);
    case.remove();
}
