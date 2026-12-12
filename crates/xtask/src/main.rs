//! Tod's script crate. `cargo xtask formal` runs the formal lanes of `lanes::LANES`.

mod formal;
mod kani;
mod lanes;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Option<Vec<String>> = std::env::args_os()
        .skip(1)
        .map(|a| a.into_string().ok())
        .collect();
    ExitCode::from(formal::main(args.as_deref()))
}
