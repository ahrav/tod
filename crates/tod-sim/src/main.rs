//! The `tod-sim` binary: it runs the rig's cases at the seeds its arguments name and exits with the status of
//! `tod_sim::cli::run`, its report lines on standard output. An argument that is not Unicode is refused with
//! the command line's status for an argument that does not parse. Where `--case` names an acceptance case of
//! `tod_sim::replay_cases`, the binary adds that case to its list for the one replay; a run with no `--case`
//! runs `cases::all()` alone.

use std::io::Write as _;

use tod_sim::cli::{REFUSED, USAGE};

fn main() {
    let mut out = std::io::stdout();
    let args: Result<Vec<String>, _> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.into_string())
        .collect();
    let status = match args {
        Ok(args) => {
            let mut cases = tod_sim::cases::all();
            let named = |name: &str| {
                let mut pairs = args.windows(2);
                pairs.any(|pair| pair[0] == "--case" && pair[1] == name)
            };
            let replayed = tod_sim::replay_cases::CASES;
            cases.extend(replayed.into_iter().filter(|case| named(case.name)));
            tod_sim::cli::run(&cases, &args, &mut out)
        }
        Err(arg) => {
            let _ = writeln!(out, "tod-sim: an argument is not Unicode: {arg:?}\n{USAGE}");
            REFUSED
        }
    };
    let _ = out.flush();
    #[cfg(feature = "twin")]
    let status = tod_sim::twin::closing(status, tod_sim::cli::FAILED);
    std::process::exit(i32::from(status));
}
