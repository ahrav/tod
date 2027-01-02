use std::ffi::OsString;
use std::fs::{File, Metadata};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use tod::carry;
use tod::cli::{self, Command, Line, USAGE};
use tod::drill::{self, Recovery};
use tod::forward::{self, Client};
use tod::link;
use tod::load;
use tod::operator::{self, Exit};
use tod::peer::{self, Ended, LinkProcess};
use tod::serve::health::{self, Refusal};
use tod::serve::host::HostFns;
use tod::serve::layout::{self, Layout};
use tod::serve::setup::{Handles, Opened};
use tod::serve::{account::Account, across, replace, spend, status, wire};
use tod::stores::{self, Lock, Stores, Unlocked};
use tod_core::ports::clock::Clock;
use tod_core::ports::record_store::RecordKind;
use tod_host_os::OsClock;
use tod_store_sqlite::{TreeFault, Trees, Value};

fn parent() -> PathBuf {
    load::parent(std::env::var_os("TMPDIR"))
}

#[cfg(feature = "test-no-unit")]
fn in_test() -> bool {
    std::env::var_os("TOD_SESSION_TEST_NO_UNIT").is_some_and(|value| value == "1")
}

#[cfg(not(feature = "test-no-unit"))]
const fn in_test() -> bool {
    false
}

fn hosted(
    words: Vec<OsString>,
    unit: Option<cli::UnitSettings>,
    inputs: Option<cli::Inputs>,
    err: &mut dyn Write,
) -> Exit {
    let image = drill::kill::image();
    let ended = peer::host::run(LinkProcess { image, words }, unit, inputs, in_test());
    if let Some(line) = ended.line() {
        let _ = err.write_all(format!("{line}\n").as_bytes());
    }
    match ended {
        Ended::Stepped => Exit::Ran,
        Ended::NoStep
        | Ended::NoResult(..)
        | Ended::OutsideTest
        | Ended::UnitInTest
        | Ended::NoRunner => Exit::Failed,
    }
}

fn main() -> ExitCode {
    let (mut out, mut err) = (io::stdout().lock(), io::stderr().lock());
    let exit = match cli::line(std::env::args_os().skip(1)) {
        Err(usage) => {
            let _ = writeln!(err, "{usage}");
            Exit::Usage
        }
        Ok(Line::Load(name)) => {
            let line = load::run(name, &parent());
            match writeln!(out, "{line}").and_then(|()| out.flush()) {
                Ok(()) => Exit::Ran,
                Err(_) => {
                    let _ = writeln!(err, "tod load: standard output failed");
                    Exit::Failed
                }
            }
        }
        Ok(Line::Drill(name)) => {
            match drill::world::run(
                name,
                drill::seed(),
                &parent(),
                Recovery::Played,
                &drill::kill::image(),
                &mut out,
                &mut err,
            ) {
                Ok(()) => Exit::Ran,
                Err(_) => {
                    let _ = writeln!(err, "tod drill: standard output failed");
                    Exit::Failed
                }
            }
        }
        Ok(Line::Hold(hold)) => {
            drop(out);
            match drill::kill::hold(&hold.dir, hold.at, hold.seed) {
                Ok(()) => Exit::Ran,
                Err(drill::kill::Held::Usage) => {
                    let _ = writeln!(err, "{USAGE}");
                    Exit::Usage
                }
                Err(drill::kill::Held::Failed) => Exit::Failed,
            }
        }
        Ok(Line::Link(words)) => {
            drop(out);
            let Err(unstarted) = link::run::run(words, in_test());
            let _ = writeln!(err, "{}", unstarted.line());
            Exit::Failed
        }
        Ok(Line::Peer(words)) => {
            drop(out);
            hosted(words, None, None, &mut err)
        }
        Ok(Line::PeerWithUnit(words, unit)) => {
            drop(out);
            hosted(words, Some(unit), None, &mut err)
        }
        Ok(Line::PeerForTriage(words, unit, inputs)) => {
            drop(out);
            hosted(words, unit, Some(inputs), &mut err)
        }
        Ok(Line::Serve(words)) => {
            drop((out, err));
            let root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            let values = [
                std::env::var_os("TOD_TLS_KEY"),
                std::env::var_os("TOD_TLS_CERT"),
                std::env::var_os("TOD_FRONT_CERT"),
            ];
            let agent = [
                std::env::var_os("TOD_AGENT"),
                std::env::var_os("TOD_AGENT_ENV"),
                std::env::var_os("TOD_UNIT_WRAP"),
                std::env::var_os("TOD_MODEL"),
                std::env::var_os("TOD_SPEND_CAP"),
                std::env::var_os("TOD_MODEL_REGIONS"),
                std::env::var_os("TOD_REGION_UNITS"),
                std::env::var_os("TOD_PRICE_IN"),
                std::env::var_os("TOD_PRICE_OUT"),
                std::env::var_os("TOD_PROJECTS"),
            ];
            return ExitCode::from(tod::serve::start(words, &root, values, agent));
        }
        Ok(Line::Version) => {
            let line = format!(
                "version build={} form_level={} records_layout={} spool_layout={}",
                env!("CARGO_PKG_VERSION"),
                tod_core::records::FORM_LEVEL.get(),
                tod_store_sqlite::LAYOUT,
                tod_intake_spool::LAYOUT,
            );
            match writeln!(out, "{line}").and_then(|()| out.flush()) {
                Ok(()) => Exit::Ran,
                Err(_) => {
                    let _ = writeln!(err, "tod version: standard output failed");
                    Exit::Failed
                }
            }
        }
        Ok(ref line @ (Line::ReplaceSpool(ref root) | Line::Spend(ref root, _))) => {
            let (word, act) = match line {
                Line::Spend(_, act) => ("spend", Some(act)),
                Line::ReplaceSpool(_) => ("replace-spool", None),
                _ => unreachable!("the arm takes these two words"),
            };
            let command = Command::Status { root: root.clone() };
            let failed = |text: String| (Exit::Failed, text);
            let now = tod_store_sqlite::system_clock();
            let judge = |handles: Handles<'_>| {
                act.is_some() || replace::replaceable(command.root(), handles, now)
            };
            let answer = match leased(&command, &judge) {
                Ok(Leased::Served(opened)) => {
                    let done = match act {
                        Some(act) => spend::write(opened, act),
                        None => {
                            let exchange = tod_host_os::exchange::names;
                            replace::replace(command.root(), opened, now, exchange)
                        }
                    };
                    done.map_err(failed)
                }
                Ok(Leased::Stores(..)) => {
                    let text = "the root is no data directory of a service";
                    Err(failed(text.to_owned()))
                }
                Err(Unopened::Held) => {
                    let text = "the root is not stopped: another process holds its lease";
                    Err((Exit::Held, text.to_owned()))
                }
                Err(Unopened::Refused(refusal)) => {
                    Err(failed(format!("the stores did not open: {refusal}")))
                }
                Err(Unopened::Failed(error)) => {
                    let clause = error.map(|error| format!(": {}", cause(&error)));
                    let clause = clause.unwrap_or_default();
                    Err(failed(format!("the stores did not open{clause}")))
                }
            };
            let written = answer.and_then(|line| {
                let put = writeln!(out, "{line}").and_then(|()| out.flush());
                put.map_err(|_| failed("standard output failed".to_owned()))
            });
            match written {
                Ok(()) => Exit::Ran,
                Err((exit, text)) => {
                    let text = text.replace('\r', "\\r").replace('\n', "\\n");
                    let _ = err.write_all(format!("tod {word}: {text}\n").as_bytes());
                    exit
                }
            }
        }
        Ok(Line::Check(root, record)) => {
            let written = check(&root, record.as_deref()).and_then(|checked| {
                let (text, failure) = match checked {
                    Checked::Whole(line) => (format!("{line}\n"), None),
                    Checked::Unfinished { rows, counts } => (rows, Some(counts)),
                };
                let put = out.write_all(text.as_bytes()).and_then(|()| out.flush());
                put.map_err(|_| (Exit::Failed, "standard output failed".to_owned()))?;
                failure.map_or(Ok(()), |line| Err((Exit::Failed, line)))
            });
            match written {
                Ok(()) => Exit::Ran,
                Err((exit, text)) => {
                    let _ = err.write_all(format!("tod check: {text}\n").as_bytes());
                    exit
                }
            }
        }
        Ok(Line::Carry(directory, word)) => {
            let (path, client) = (word.as_deref(), Client::system());
            carry::carry(&directory, path, front(), client, &mut out, &mut err)
        }
        Ok(Line::Operator(command)) => match leased(&command, &|_| true) {
            Err(Unopened::Held) => held(&command, &mut out, &mut err),
            Err(Unopened::Refused(refusal)) => {
                let word = command.word();
                let _ = writeln!(err, "tod {word}: the stores did not open: {refusal}");
                Exit::Failed
            }
            Err(Unopened::Failed(error)) => {
                let beside = if let cli::Command::Status { root } = &command {
                    Layout::beside(root)
                } else {
                    None
                };
                let clause = beside.map(|text| format!(": {text}"));
                let newer = error.as_ref().filter(|error| error.is_newer());
                let clause = newer.map(|newer| format!(": {newer}")).or(clause);
                let clause =
                    clause.or_else(|| error.as_ref().map(|error| format!(": {}", cause(error))));
                let clause = clause
                    .unwrap_or_default()
                    .replace('\r', "\\r")
                    .replace('\n', "\\n");
                let word = command.word();
                let line = format!("tod {word}: the stores did not open{clause}\n");
                let _ = err.write_all(line.as_bytes());
                Exit::Failed
            }
            Ok(Leased::Stores(stores, _lease)) => {
                // The four commands read the store's clock and no worker clock, draw no entropy, read no
                // source and send nothing; `no_command_calls_an_unused_port` counts zero calls on each of
                // these four ports for the four commands. A command that mints ids from the worker's clock or
                // entropy needs host ports in their place first, and one that claims a lease needs a worker id
                // that tells claimants apart, which the fixed id of `operator::run` does not. No command calls
                // the model stand-in.
                let level = stores.records.form_level();
                let ports = operator::ports(Arc::new(stores.records), Arc::new(stores.blobs));
                // `status` reads host time through `Beside::host`, which calls `OsClock::system().now()`.
                let beside = operator::Beside {
                    host: Some(Box::new(|| OsClock::system().now())),
                    service: match command {
                        Command::Status { .. } => health::beside(command.root()),
                        _ => None,
                    },
                    spooled: None,
                };
                let exit = operator::run_with(&command, &ports, &beside, &mut out, &mut err);
                // A store below the level of a trace entry takes none, so the cancel stands without its entry.
                let untraced = level < RecordKind::TraceEntry.level().get();
                let named = untraced && exit == Exit::Ran;
                if !named || !matches!(command, Command::Cancel { .. }) {
                    return ExitCode::from(exit as u8);
                }
                let printed = writeln!(out, "trace entry=none form_level={level}");
                let printed = printed.and_then(|()| out.flush());
                printed.map_or(Exit::Failed, |()| exit)
            }
            Ok(Leased::Served(opened)) => {
                let ports = operator::ports(opened.records.clone(), opened.blobs.clone());
                let mut spooled = status::read(&opened.spool, None, None);
                spooled.form_level = opened.records.form_level();
                let unfailed = |_: &_| (None, None);
                let projects = status::projects(&*opened.records, &opened.spool, unfailed);
                let beside = operator::Beside {
                    host: Some(Box::new(|| OsClock::system().now())),
                    service: health::beside(command.root()),
                    spooled: Some(spooled),
                };
                operator::run_over(&command, &ports, &beside, &projects, &mut out, &mut err)
            }
        },
    };
    ExitCode::from(exit as u8)
}

enum Leased {
    Stores(Box<Stores>, Lock),
    Served(Opened),
}

enum Unopened {
    Held,
    Failed(Option<stores::Error>),
    Refused(Refusal),
}

fn leased(command: &Command, writes: &dyn Fn(Handles<'_>) -> bool) -> Result<Leased, Unopened> {
    let root = command.root();
    if tod::serve::setup::restoring(root).is_some() {
        return Err(Unopened::Failed(None));
    }
    if root
        .canonicalize()
        .is_ok_and(|target| tod::serve::setup::restoring(&target).is_some())
    {
        return Err(Unopened::Failed(None));
    }
    let lease = stores::lock(root).map_err(|unlocked| match unlocked {
        Unlocked::Held => Unopened::Held,
        Unlocked::Failed(kind) => Unopened::Failed(Some(stores::Error::Root(kind))),
    })?;
    if tod::serve::setup::restoring(root).is_some() {
        return Err(Unopened::Failed(None));
    }
    if !lease.stands(root) {
        return Err(Unopened::Failed(None));
    }
    if matches!(command, Command::Status { .. }) && layout::serves(root) {
        return wire::judged_where(root, lease, writes)
            .map(Leased::Served)
            .map_err(Unopened::Refused);
    }
    let fns = HostFns::system();
    let mains = tod::serve::setup::every_main_file(root)
        .map_err(|error| Unopened::Failed(Some(stores::Error::Root(error.kind()))))?;
    fns.drop_logs(&mains).map_err(|error| match &error {
        stores::Error::Told(main, _) => {
            let reason = tod::serve::setup::reason(main);
            Unopened::Refused(Refusal::new(reason, main.display(), &error))
        }
        _ => Unopened::Failed(Some(error)),
    })?;
    if let Some((main, found)) = fns.read_pairs(&mains) {
        let refusal = Refusal::new(tod::serve::setup::reason(main), main.display(), found);
        return Err(Unopened::Refused(refusal));
    }
    let stores = stores::open_as_found(root).map_err(|error| Unopened::Failed(Some(error)))?;
    Ok(Leased::Stores(Box::new(stores), lease))
}

const CLASSES: [TreeFault; 6] = [
    TreeFault::Bounds,
    TreeFault::Order,
    TreeFault::Rowless,
    TreeFault::Unreached,
    TreeFault::Twice,
    TreeFault::Unread,
];

const fn class_name(class: TreeFault) -> &'static str {
    match class {
        TreeFault::Bounds => "bounds",
        TreeFault::Order => "order",
        TreeFault::Rowless => "rowless",
        TreeFault::Unreached => "unreached",
        TreeFault::Twice => "twice",
        TreeFault::Unread => "unread",
    }
}

enum Checked {
    Whole(String),
    /// At least one line of the sender's record is outside `done`.
    Unfinished {
        rows: String,
        counts: String,
    },
}

// `misplaced` in `crates/tod/tests/serve.rs` reads this function's source text: each string of `STEPS` has to stand once,
// in `STEPS` order.
fn check(root: &Path, record: Option<&Path>) -> Result<Checked, (Exit, String)> {
    let account = record.map(Account::of).transpose();
    let mut account = account.map_err(|why| (Exit::Usage, format!("the record: {why}")))?;
    let failed = |text: String| (Exit::Failed, text);
    let unopened = |kind: Option<ErrorKind>| {
        let clause = kind.map(|kind| format!(": {}", stores::Error::Root(kind)));
        let clause = clause.unwrap_or_default();
        failed(format!("the stores did not open{clause}"))
    };
    let unjudged = |reason: &str| failed(format!("not judged: {reason}"));
    let read_failed = |kind: ErrorKind| unjudged(&format!("a read failed: {kind}"));
    let unread = |error: io::Error| read_failed(error.kind());
    let marked = |root: &Path| tod::serve::setup::restoring(root).is_some();

    if tod_store_sqlite::READ_FLAGS == 0 {
        return Err(unopened(Some(ErrorKind::Unsupported)));
    }
    if marked(root) || root.canonicalize().is_ok_and(|target| marked(&target)) {
        return Err(unopened(None));
    }
    let lock = stores::lock(root).map_err(|unlocked| match unlocked {
        Unlocked::Held => {
            let text = "the root is not stopped: another process holds its lease";
            (Exit::Held, text.to_owned())
        }
        Unlocked::Failed(kind) => unopened(Some(kind)),
    })?;
    if marked(root) || !lock.stands(root) {
        return Err(unopened(None));
    }

    let data = lock.path();
    let unlisted = |error: io::Error| unopened(Some(error.kind()));
    let named = std::fs::read_link(&data).map_err(unlisted)?;
    if marked(&named) {
        return Err(unopened(None));
    }
    let listed = tod::serve::setup::every_main_file(&named).map_err(unlisted)?;
    let beneath = |main: &PathBuf| Some(data.join(main.strip_prefix(&named).ok()?));
    let mains: Option<Vec<_>> = listed.iter().map(beneath).collect();
    let Some(mains) = mains.filter(|_| lock.stands(&named)) else {
        return Err(unopened(None));
    };
    let try_open = |path: &Path, kind: fn(&Metadata) -> bool| {
        let mut options = File::options();
        let options = options
            .read(true)
            .custom_flags(tod_store_sqlite::READ_FLAGS);
        let opened = options.open(path).and_then(|file| {
            let of_kind = kind(&file.metadata()?);
            of_kind
                .then_some(file)
                .ok_or(ErrorKind::InvalidInput.into())
        });
        match opened {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            file => file.map(Some),
        }
    };
    let open_as = |path: &Path, kind| try_open(path, kind).map_err(unread);
    let open_file = |path: &Path| try_open(path, Metadata::is_file);
    let open = |path: &Path| open_as(path, Metadata::is_file);
    let records = data.join(stores::RECORDS);
    let pinned = open_as(&records, Metadata::is_dir)?;
    let store = pinned.as_ref().map_or(records.clone(), stores::path_of);
    let pin = |main: PathBuf| {
        let file = main.strip_prefix(&records).map(|file| store.join(file));
        file.unwrap_or(main)
    };
    let mains: Vec<_> = mains.into_iter().map(pin).collect();
    let main = store.join(tod_store_sqlite::FILE_NAME);
    let others = |own| across::stamps(own, &data, &mains);
    let stamps = || stores::stamps(&main).and_then(others).map_err(unread);
    let ahead = stamps()?;
    let mut journal = ahead[3].is_some();
    let mut opened = Ok(());
    for pair in &mains {
        for suffix in ["", "-wal", "-shm"] {
            opened = opened.and(open(&stores::beside(pair, suffix)).map(|_| ()));
        }
        if *pair != main {
            let stands = stores::stands(&stores::beside(pair, "-journal")).map_err(unread);
            journal |= matches!(stands, Ok(true));
            opened = opened.and(stands.map(|_| ()));
        }
    }
    if let Some((told_main, told)) = HostFns::system().read_pairs(&mains) {
        let own = told_main.starts_with(&store);
        let label = told_main.iter().nth_back(1).filter(|_| !own);
        let label = label.unwrap_or(stores::RECORDS.as_ref()).display();
        return Err(failed(format!("{label}: {told}")));
    }
    let file = open(&main)?.ok_or_else(|| unjudged("no record store"))?;
    opened?;
    if journal {
        return Err(unjudged("a rollback journal"));
    }
    let log = open(&stores::beside(&main, "-wal"))?;
    let mut stored = across::Stored::default();
    let mut each_row = |row: &[Value<'_>]| {
        stored.row(row);
        if let Some(account) = &mut account {
            account.row(row);
        }
    };
    let walked = tod_store_sqlite::read_trees(&file, log.as_ref(), &mut each_row);
    let across = match &walked {
        Ok(Trees { first: None, .. }) => Some(across::read(&data, &mains, stored, &open_file)),
        _ => None,
    };
    let found = across.as_ref().and_then(|read| read.as_ref().ok());
    let refusal = found.and_then(across::Found::refusal);
    let accounted = account.zip(found).filter(|_| refusal.is_none());
    let accounted = accounted.map(|(account, across)| account.read(&data, across, &open_file));
    let handle = |file: &File| file.metadata().map(|at| stores::stamp(&at)).map_err(unread);
    let handles = [Some(handle(&file)?), log.as_ref().map(handle).transpose()?];
    let stands = |dir: &File| stores::stands_at(dir, &records);
    if stamps()? != ahead || handles != ahead[..2] || !pinned.as_ref().is_some_and(stands) {
        return Err(unjudged("a file changed under the walk"));
    }

    let trees = walked.map_err(|found| unjudged(&across::reason(found)))?;
    let Some(first) = trees.first else {
        let (pages, frames, rows) = (trees.pages, trees.frames, trees.rows);
        let across = across.expect("the reads ran behind a whole walk");
        let across = across.map_err(|reason| unjudged(&reason))?;
        if let Some(refusal) = refusal {
            return Err(failed(refusal));
        }
        let whole = format!(
            "check records=whole pages={pages} frames={frames} rows={rows} indexes=14 {across}"
        );
        let Some(accounted) = accounted else {
            return Ok(Checked::Whole(whole));
        };
        let accounted = accounted.map_err(|reason| unjudged(&reason))?;
        let (rows, counts) = (accounted.rows, accounted.counts);
        return Ok(match accounted.all_done {
            true => Checked::Whole(format!("{whole} {counts}")),
            false => Checked::Unfinished { rows, counts },
        });
    };
    let tree = match first.tree() {
        "record" => "table",
        index => index,
    };
    let (page, class) = (first.page, class_name(first.class));
    let count = |class| format!(" {}={}", class_name(class), trees.count(class));
    let counts = CLASSES.map(count).concat();
    Err(failed(format!(
        "records=torn tree={tree} page={page} class={class}{counts}"
    )))
}

fn front() -> [Option<OsString>; 2] {
    [
        std::env::var_os("TOD_FRONT"),
        std::env::var_os("TOD_FRONT_REGION"),
    ]
}

fn held(command: &Command, out: &mut dyn Write, err: &mut dyn Write) -> Exit {
    let [front, region] = front();
    let values = [std::env::var_os("TOD_FRONT_FOR"), front, region];
    forward::held(command, values, Client::system(), out, err)
}

fn cause(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(next) = source {
        text = format!("{text}: {next}");
        source = next.source();
    }
    text
}
