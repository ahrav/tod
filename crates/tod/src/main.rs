use std::io::{self, Write};
use std::process::ExitCode;
use std::sync::Arc;

use tod::cli::{self, USAGE};
use tod::operator::{self, Exit};
use tod::stores;
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::destination::InMemoryDestination;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::InMemoryIntake;
use tod_core::ports::wiring::Ports;
use tod_core::records::Timestamp;

fn main() -> ExitCode {
    let (mut out, mut err) = (io::stdout().lock(), io::stderr().lock());
    let exit = match cli::parse(std::env::args_os().skip(1)) {
        Err(_) => {
            let _ = writeln!(err, "{USAGE}");
            Exit::Usage
        }
        Ok(command) => match stores::open(command.root()) {
            Err(_) => {
                let _ = writeln!(err, "tod {}: the stores did not open", command.word());
                Exit::Failed
            }
            Ok(stores) => {
                // The four commands read the store's clock and no worker clock, draw no entropy, read no
                // source and send nothing; `no_command_calls_an_unused_port` counts zero calls on each of
                // these four ports for the four commands. A command that mints ids from the worker's clock or
                // entropy, or claims a lease, needs host ports in their place first.
                let ports = Ports {
                    record_store: Arc::new(stores.records),
                    blob_store: Arc::new(stores.blobs),
                    clock: Arc::new(InMemoryClock::new(Timestamp::from_millis(0))),
                    entropy: Arc::new(InMemoryEntropy::new(0)),
                    intake: Arc::new(InMemoryIntake::new()),
                    destination: Arc::new(InMemoryDestination::new()),
                };
                operator::run(&command, &ports, &mut out, &mut err)
            }
        },
    };
    ExitCode::from(exit as u8)
}
