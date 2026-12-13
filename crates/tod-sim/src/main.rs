//! The `tod-sim` binary: it runs the rig's cases at the seeds its arguments name and exits with the status of
//! `tod_sim::cli::run`, its report lines on standard output.

use std::io::Write as _;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out = std::io::stdout().lock();
    let status = tod_sim::cli::run(&tod_sim::cases::all(), &args, &mut out);
    let _ = out.flush();
    drop(out);
    std::process::exit(i32::from(status));
}
