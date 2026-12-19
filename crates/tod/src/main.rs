use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use tod::cli::{self, Line, USAGE};
use tod::drill::{self, Recovery};
use tod::load;
use tod::operator::{self, Exit};
use tod::stores::{self, Lock, Stores, Unlocked};
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::compute::InMemoryCompute;
use tod_core::ports::destination::InMemoryDestination;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::InMemoryIntake;
use tod_core::ports::model_access::InMemoryModelAccess;
use tod_core::ports::sandbox::InMemorySandbox;
use tod_core::ports::wiring::Ports;
use tod_core::records::Timestamp;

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
        Ok(Line::Operator(command)) => match leased(command.root()) {
            Err(Exit::Held) => {
                let _ = writeln!(err, "tod {}: the service holds the root", command.word());
                Exit::Held
            }
            Err(_) => {
                let _ = writeln!(err, "tod {}: the stores did not open", command.word());
                Exit::Failed
            }
            Ok((stores, _lease)) => {
                // The four commands read the store's clock and no worker clock, draw no entropy, read no
                // source and send nothing; `no_command_calls_an_unused_port` counts zero calls on each of
                // these four ports for the four commands. A command that mints ids from the worker's clock or
                // entropy needs host ports in their place first, and one that claims a lease needs a worker id
                // that tells claimants apart, which the fixed id of `operator::run` does not. No command calls
                // the model stand-in.
                let compute = Arc::new(InMemoryCompute::default());
                let ports = Ports {
                    record_store: Arc::new(stores.records),
                    blob_store: Arc::new(stores.blobs),
                    clock: Arc::new(InMemoryClock::new(Timestamp::from_millis(0))),
                    entropy: Arc::new(InMemoryEntropy::new(0)),
                    intake: Arc::new(InMemoryIntake::new()),
                    destination: Arc::new(InMemoryDestination::new()),
                    sandbox: Arc::new(InMemorySandbox::new(compute.clone())),
                    compute,
                    model_access: Arc::new(InMemoryModelAccess::default()),
                };
                operator::run(&command, &ports, &mut out, &mut err)
            }
        },
    };
    ExitCode::from(exit as u8)
}

fn leased(root: &Path) -> Result<(Stores, Lock), Exit> {
    let lease = stores::lock(root).map_err(|unlocked| match unlocked {
        Unlocked::Held => Exit::Held,
        Unlocked::Failed(_) => Exit::Failed,
    })?;
    let stores = stores::open(root).map_err(|_| Exit::Failed)?;
    Ok((stores, lease))
}
