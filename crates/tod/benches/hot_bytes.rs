fn main() -> std::process::ExitCode {
    tod::footprint::bench(env!("CARGO_CRATE_NAME"), env!("CARGO_TARGET_TMPDIR"))
}
