use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use tod::serve::Stops;
use tod::serve::host::{HostFns, XFS};
use tod::serve::layout::Layout;
use tod::serve::setup::set_up;
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::records::Timestamp;
use tod_store_sqlite::HostClock;

const AT: u64 = 1_700_000_000_000;

pub fn run(args: &[&str]) -> ExitCode {
    let [root] = args else {
        eprintln!("usage: tod-syncfault setup ROOT");
        return ExitCode::from(2);
    };
    let layout = match Layout::new(&PathBuf::from(root)) {
        Ok(layout) => layout,
        Err(error) => {
            println!("SETUP\tERR\tlayout\t{error}");
            return ExitCode::FAILURE;
        }
    };
    let store_clock: HostClock = Arc::new(tod_store_sqlite::system_clock);
    let clock = InMemoryClock::new(Timestamp::from_millis(AT));
    let entropy = InMemoryEntropy::new(u64::from(std::process::id()));
    let stops: Stops = Arc::new(|_| {});
    let publish = BTreeSet::new();
    let fns = HostFns {
        file_system: |_| Some(XFS.to_owned()),
        umask: || Some(0o022),
        file_limit: HostFns::system().file_limit,
        sync: std::fs::File::sync_all,
        pause: |_| {},
        sole: |_| Ok(None),
        advise: |_| Ok(false),
        leased: |_| Ok(false),
    };
    match set_up(
        &layout,
        &store_clock,
        &publish,
        (&clock, &entropy),
        &stops,
        fns,
    ) {
        Ok(opened) => {
            drop(opened);
            println!("SETUP\tOK");
            ExitCode::SUCCESS
        }
        Err(reason) => {
            println!("SETUP\tERR\t{}", reason.word());
            ExitCode::FAILURE
        }
    }
}
