use std::path::Path;
use std::process::ExitCode;

use tod::recovery;

fn main() -> ExitCode {
    match recovery::on_disk(Path::new(env!("CARGO_TARGET_TMPDIR"))) {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("the bench failed: {error}");
            ExitCode::FAILURE
        }
    }
}
