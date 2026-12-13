//! The `tod-sim` binary: it runs the rig's cases at the seeds its arguments name and exits with the status of
//! `tod_sim::cli::run`, its report lines on standard output. An argument that is not Unicode is refused with
//! the command line's status for an argument that does not parse.

use std::io::Write as _;

use tod_sim::cli::{REFUSED, USAGE};

fn main() {
    let mut out = std::io::stdout().lock();
    let args: Result<Vec<String>, _> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.into_string())
        .collect();
    let status = match args {
        Ok(args) => tod_sim::cli::run(&tod_sim::cases::all(), &args, &mut out),
        Err(arg) => {
            let _ = writeln!(out, "tod-sim: an argument is not Unicode: {arg:?}\n{USAGE}");
            REFUSED
        }
    };
    let _ = out.flush();
    std::process::exit(i32::from(status));
}
