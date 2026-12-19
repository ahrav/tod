//! Tod's script crate. `cargo xtask formal` runs the formal lanes of `lanes::LANES`.
#![forbid(unsafe_code)]

mod control;
mod digests;
mod formal;
mod host;
mod kani;
mod lanes;
mod model;
mod scaled;
mod sensitivity;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let status = match args.split_first() {
        Some((word, rest)) if word == "sensitivity" => sensitivity::main(rest),
        Some((word, rest)) if word == "control" => control::main(rest),
        Some((word, rest)) if word == "scaled" => scaled::main(rest),
        _ => formal::main(&args),
    };
    ExitCode::from(status)
}
