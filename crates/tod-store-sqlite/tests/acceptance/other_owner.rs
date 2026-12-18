use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rusqlite::Connection;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_store_sqlite::{ErrorClass, FILE_NAME, OpenError, SqliteStore};

use crate::harness::{self, fixed, owner_file};

const TEST: &str =
    "acceptance::p1::open_admits_a_standing_file_by_its_owner::refuses_another_owner";
const CHILD: &str = "TOD_OTHER_OWNER_CHILD";
const PARENT: &str = "TOD_OTHER_OWNER_PARENT";
const LAUNCHER: &str = "TOD_OTHER_OWNER_LAUNCHER";
const LONG: &str = "TOD_OTHER_OWNER_LONG";
const NAMESPACE: [&str; 3] = ["--user", "--map-root-user", "--mount"];
const OTHER: &str = "/etc/passwd";
const LONG_OTHER: &str = "/proc/kcore";
const PAST_THE_BOUND: u64 = 32 + 268_402_655 * 536;
const STORES: [&str; 5] = ["main", "adopted", "log", "long", "sound"];

type Listing = Vec<(OsString, u64, u32, u64, Option<Vec<u8>>)>;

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
        (name, found.ino(), found.mode(), found.nlink(), bytes)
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

fn binds(source: &str, target: &Path) -> bool {
    Command::new("unshare")
        .args(NAMESPACE)
        .args(["mount", "--bind", source])
        .arg(target)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn host_runs_the_arm(case: &Path, target: &Path) -> bool {
    let probe = binds(OTHER, target);
    let other = fs::symlink_metadata(OTHER).ok();
    let own = fs::symlink_metadata(case).ok();
    let another = other
        .zip(own)
        .is_some_and(|(other, own)| foreign(&other, own.uid()));
    probe && another && mount_namespace().is_some()
}

fn host_gives_a_long_log(case: &Path, target: &Path) -> bool {
    let other = fs::symlink_metadata(LONG_OTHER).ok();
    let own = fs::symlink_metadata(case).ok();
    let long = other
        .zip(own)
        .is_some_and(|(other, own)| long_foreign(&other, own.uid()));
    long && binds(LONG_OTHER, target)
}

fn foreign(found: &fs::Metadata, own: u32) -> bool {
    found.is_file()
        && found.nlink() == 1
        && found.uid() != own
        && found.permissions().mode() & 0o077 != 0
}

fn long_foreign(found: &fs::Metadata, own: u32) -> bool {
    found.is_file() && found.nlink() == 1 && found.uid() != own && found.len() >= PAST_THE_BOUND
}

/// The initial user namespace uses the identity UID map `0 0 4294967295`.
fn mapped() -> bool {
    let map = fs::read_to_string("/proc/self/uid_map").unwrap_or_default();
    let fields: Vec<&str> = map.split_whitespace().collect();
    !fields.is_empty() && fields != ["0", "0", "4294967295"]
}

fn handed(named: &std::ffi::OsStr) -> PathBuf {
    let root = fs::canonicalize(env!("CARGO_TARGET_TMPDIR")).expect("resolve the scratch root");
    let resolved = fs::canonicalize(named).ok();
    let beneath = resolved.filter(|case| *case != root && case.starts_with(&root));
    let (own, parent) = (mount_namespace(), std::env::var_os(PARENT));
    let launcher = std::env::var(LAUNCHER).ok();
    let launched = launcher == Some(std::os::unix::process::parent_id().to_string());
    match beneath {
        Some(case)
            if own.is_some() && parent.is_some() && own != parent && mapped() && launched =>
        {
            case
        }
        _ => panic!(
            "refused handoff: the case directory {named:?} beneath {root:?}, in the mount namespace \
             {own:?} beside the parent's {parent:?}, launched by {launcher:?}"
        ),
    }
}

fn bind(source: &str, target: &Path) {
    let bound = Command::new("mount")
        .arg("--bind")
        .arg(source)
        .arg(target)
        .status()
        .expect("run mount");
    assert!(bound.success(), "bind {source} over {}", target.display());
}

fn child(case: &Path) {
    let [main, adopted, log, long, sound] = STORES.map(|name| case.join(name));
    let caller = Connection::open(adopted.join(FILE_NAME)).expect("open the caller's connection");
    let targets = [
        main.join(FILE_NAME),
        adopted.join(FILE_NAME),
        log.join(format!("{FILE_NAME}-wal")),
    ];
    let own = fs::symlink_metadata(case)
        .expect("read the case directory")
        .uid();
    for target in &targets {
        bind(OTHER, target);
        let found = fs::symlink_metadata(target).expect("read the bound file");
        assert!(
            foreign(&found, own),
            "{}: a regular file of one name and another owner, with a group or other bit",
            target.display()
        );
    }
    let mounted = || [&main, &adopted, &log].map(|dir| listing(dir));
    let bound = mounted();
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
    assert!(
        mounted() == bound,
        "each refused store as found inside the namespace"
    );
    if std::env::var_os(LONG).is_some() {
        let target = long.join(format!("{FILE_NAME}-wal"));
        bind(LONG_OTHER, &target);
        let found = || {
            let found = fs::symlink_metadata(&target).expect("read the bound log");
            assert!(
                long_foreign(&found, own),
                "{}: a regular file of one name and another owner, past the frame bound",
                target.display()
            );
            (found.ino(), found.mode(), found.nlink(), found.len())
        };
        let bound = found();
        assert_eq!(
            SqliteStore::open(&long, fixed(1)).map(drop),
            Err(refused()),
            "the owner answers ahead of the length of another owner's log past the frame bound"
        );
        assert!(
            found() == bound,
            "the log past the frame bound as found inside the namespace"
        );
    }
    let store =
        SqliteStore::open(&sound, fixed(1)).expect("a sound store opens inside the namespace");
    check_record(&store);
}

fn check_record(store: &SqliteStore) {
    let expected = Record::Event(crate::level_1::decoded().event);
    assert_eq!(
        store
            .get(&expected.key())
            .expect("read the record")
            .as_ref()
            .map(|row| row.record()),
        Some(&expected)
    );
}

pub fn case() {
    let seed = harness::seed();
    if let Some(named) = std::env::var_os(CHILD) {
        child(&handed(&named));
        return;
    }
    let mut case = harness::case_dir("other-owner", seed);
    fs::set_permissions(case.path(), fs::Permissions::from_mode(0o700)).expect("set 0700");
    let stores = STORES.map(|name| {
        let dir = case.store(name);
        let store = SqliteStore::create(&dir, fixed(1)).expect("create a store");
        let record = Record::Event(crate::level_1::decoded().event);
        store
            .commit(Transaction::new().put(record, Expect::Absent))
            .expect("commit the record");
        dir
    });
    let [main, adopted, log, long, sound] = &stores;
    for dir in [log, long] {
        owner_file(&dir.join(format!("{FILE_NAME}-wal")), &[]);
    }
    let listings = || stores.each_ref().map(|dir| listing(dir));
    let before = listings();
    let binary = std::env::current_exe().expect("the test binary's path");
    let launch = |mut command: Command,
                  named: &Path,
                  parent: Option<OsString>,
                  launcher: u32,
                  past: bool| {
        command
            .args([TEST, "--exact", "--nocapture", "--test-threads=1"])
            .env(CHILD, named)
            .env(LAUNCHER, launcher.to_string())
            .env_remove(PARENT)
            .env_remove(LONG)
            .stdin(Stdio::null());
        if let Some(parent) = parent {
            command.env(PARENT, parent);
        }
        if past {
            command.env(LONG, LONG_OTHER);
        }
        command.output().expect("run the child")
    };
    let refused_handoff = |run: std::process::Output, row: &dyn std::fmt::Debug| {
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(
            !run.status.success() && stderr.contains("refused handoff"),
            "{row:?}: {stderr}"
        );
    };
    let mut handoffs = vec![
        (case.path(), mount_namespace()),
        (Path::new(env!("CARGO_TARGET_TMPDIR")), None),
    ];
    if mapped() {
        crate::engine_mutex::waived_arm!(
            "other-owner",
            "refuses_another_owner: the handoff outside a mapped user namespace that names another \
             mount namespace: this process runs in a mapped user namespace"
        );
    } else {
        handoffs.push((case.path(), Some("mnt:[0]".into())));
    }
    for (named, parent) in handoffs {
        refused_handoff(
            launch(
                Command::new(&binary),
                named,
                parent,
                std::process::id(),
                false,
            ),
            &named,
        );
    }
    assert!(
        listings() == before,
        "every store as found behind the refused handoffs"
    );
    if host_runs_the_arm(case.path(), &sound.join(FILE_NAME)) {
        let unshared = || {
            let mut command = Command::new("unshare");
            command.args(NAMESPACE).arg(&binary);
            command
        };
        for launcher in [0, std::process::id() + 1] {
            refused_handoff(
                launch(unshared(), case.path(), mount_namespace(), launcher, false),
                &format_args!("launched by {launcher}"),
            );
        }
        assert!(
            listings() == before,
            "every store as found behind the handoffs of another launcher"
        );
        let past = host_gives_a_long_log(case.path(), &sound.join(FILE_NAME));
        if !past {
            crate::engine_mutex::waived_arm!(
                "other-owner",
                "refuses_another_owner: a log of another owner past the frame bound: the host \
                 gives no file of another owner past the frame bound to bind"
            );
        }
        let run = launch(
            unshared(),
            case.path(),
            mount_namespace(),
            std::process::id(),
            past,
        );
        let out = String::from_utf8_lossy(&run.stdout);
        assert!(
            run.status.success() && out.contains("test result: ok. 1 passed"),
            "the case in the namespace: {out}\n{}",
            String::from_utf8_lossy(&run.stderr)
        );
        let after = listings();
        assert!(
            after[..4] == before[..4],
            "each refused store as found around the child"
        );
    } else {
        crate::engine_mutex::waived_arm!(
            "other-owner",
            "refuses_another_owner: a file of another owner at a store's names: the host gives no user \
             namespace with a mount or no file of another owner to bind"
        );
    }
    for dir in [main, log, long, sound] {
        check_record(&SqliteStore::open(dir, fixed(1)).expect("the store opens in the parent"));
    }
    let caller = Connection::open(adopted.join(FILE_NAME)).expect("open the caller's connection");
    let store =
        SqliteStore::from_connection(caller, fixed(1)).expect("the store adopts in the parent");
    check_record(&store);
    drop(store);
    case.remove();
}
