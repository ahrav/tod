use std::ffi::OsString;
use std::{env, io, process::ExitCode};

use tod_sim::{cases, cli};

fn main() -> ExitCode {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    let status = cli::run(&cases::all(), &args, &mut io::stdout(), &mut io::stderr());
    ExitCode::from(status)
}
