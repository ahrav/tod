use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    tod::footprint::bench(
        env!("CARGO_CRATE_NAME"),
        Path::new(env!("CARGO_TARGET_TMPDIR")),
    )
}
