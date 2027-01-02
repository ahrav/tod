//! Tod's script crate. `cargo xtask formal` runs the formal lanes of `lanes::LANES`.
#![forbid(unsafe_code)]

mod digests;
mod formal;
mod kani;
mod lanes;
mod model;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    ExitCode::from(formal::main(&args))
}
