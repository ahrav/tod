//! The `tod-sim` binary: it runs the rig's cases at the seeds its arguments name and exits with the status of
//! `tod_sim::cli::run`, its report lines on standard output. An argument that is not Unicode is refused with
//! the command line's status for an argument that does not parse. Where `--case` names an acceptance case of
//! `tod_sim::replay_cases`, the binary adds that case to its list for the one replay; a run with no `--case`
//! runs `cases::all()` alone. Where the first argument is `vary`, a refused argument and a panic print nothing.

use std::io::Write as _;

use tod_sim::cli::{REFUSED, USAGE};

fn main() {
    let silent = std::env::args_os()
        .nth(1)
        .is_some_and(|word| word == "vary");
    if silent {
        std::panic::set_hook(Box::new(|_| {}));
    }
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
        Err(_) if silent => REFUSED,
        Err(arg) => {
            let _ = writeln!(out, "tod-sim: an argument is not Unicode: {arg:?}\n{USAGE}");
            REFUSED
        }
    };
    let _ = out.flush();
    std::process::exit(i32::from(status));
}
