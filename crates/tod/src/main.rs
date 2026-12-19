use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use tod::cli::{self, Command, Line, USAGE};
use tod::drill::{self, Recovery};
use tod::load;
use tod::operator::{self, Exit};
use tod::serve::health::{self, Refusal};
use tod::serve::layout::{self, Layout};
use tod::serve::setup::Opened;
use tod::serve::{status, wire};
use tod::stores::{self, Lock, Stores, Unlocked};
use tod_core::ports::clock::Clock;
use tod_host_os::OsClock;

fn parent() -> PathBuf {
    load::parent(std::env::var_os("TMPDIR"))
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
        Ok(Line::Operator(command)) => match leased(&command) {
            Err(Unopened::Held) => {
                let _ = writeln!(err, "tod {}: the service holds the root", command.word());
                Exit::Held
            }
            Err(Unopened::Refused(refusal)) => {
                let word = command.word();
                let _ = writeln!(err, "tod {word}: the stores did not open: {refusal}");
                Exit::Failed
            }
            Err(Unopened::Failed(error)) => {
                let data = command.root();
                let beside = || {
                    let layout = Layout::new(data.ancestors().nth(3)?).ok()?;
                    let absolute = std::path::absolute(data).ok()?;
                    let same = absolute.components().eq(layout.data().components());
                    let gone = |error: io::Error| error.kind() == io::ErrorKind::NotFound;
                    (same && std::fs::symlink_metadata(data).is_err_and(gone)).then_some(())?;
                    let text = layout.crowded().ok()??;
                    Some(format!(": {}: {text}", layout.tod().display()))
                };
                let clause = (command.word() == "status").then(beside).flatten();
                let newer = error.as_ref().and_then(stores::Error::newer);
                let clause = newer.map(|newer| format!(": {newer}")).or(clause);
                let clause = clause.unwrap_or_default();
                let _ = writeln!(
                    err,
                    "tod {}: the stores did not open{clause}",
                    command.word()
                );
                Exit::Failed
            }
            Ok(Leased::Stores(stores, _lease)) => {
                // The four commands read the store's clock and no worker clock, draw no entropy, read no
                // source and send nothing; `no_command_calls_an_unused_port` counts zero calls on each of
                // these four ports for the four commands. A command that mints ids from the worker's clock or
                // entropy needs host ports in their place first, and one that claims a lease needs a worker id
                // that tells claimants apart, which the fixed id of `operator::run` does not. No command calls
                // the model stand-in.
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
                operator::run_with(&command, &ports, &beside, &mut out, &mut err)
            }
            Ok(Leased::Served(opened)) => {
                let ports = operator::ports(opened.records.clone(), opened.blobs.clone());
                let beside = operator::Beside {
                    host: Some(Box::new(|| OsClock::system().now())),
                    service: health::beside(command.root()),
                    spooled: Some(status::read(&opened.spool, None, None)),
                };
                let exit = operator::run_with(&command, &ports, &beside, &mut out, &mut err);
                drop(ports);
                exit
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

fn leased(command: &Command) -> Result<Leased, Unopened> {
    let root = command.root();
    let lease = stores::lock(root).map_err(|unlocked| match unlocked {
        Unlocked::Held => Unopened::Held,
        Unlocked::Failed(_) => Unopened::Failed(None),
    })?;
    if matches!(command, Command::Status { .. }) && layout::serves(root) {
        return wire::judged(root, lease)
            .map(Leased::Served)
            .map_err(Unopened::Refused);
    }
    let stores = stores::open(root).map_err(|error| Unopened::Failed(Some(error)))?;
    Ok(Leased::Stores(Box::new(stores), lease))
}
