use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    tod::recovery::bench(Path::new(env!("CARGO_TARGET_TMPDIR")))
}
