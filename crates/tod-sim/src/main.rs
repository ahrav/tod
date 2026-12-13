use std::io::Write as _;
use std::{env, io, process::ExitCode};

use tod_sim::{cases, cli::NESTED_PANIC, report::run_case, seed::parse_seed};

/// Writes `text` and a line end to standard error and drops a failed write, so the exit status stays the
/// outcome's.
fn note(text: &str) {
    let _ = writeln!(io::stderr().lock(), "{text}");
}

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let [Some(flag), Some(seed), Some(select), Some(name), None] =
        std::array::from_fn(|_| args.next())
    else {
        note("usage: tod-sim --seed n --case name");
        return ExitCode::from(2);
    };
    let parsed = seed.to_str().and_then(|s| parse_seed(Some(s)).ok());
    let (Some(seed), Some(name)) = (
        parsed.filter(|_| flag == "--seed" && select == "--case"),
        name.to_str(),
    ) else {
        note("usage: tod-sim --seed n --case name");
        return ExitCode::from(2);
    };
    let mut cases = cases::all();
    if name == NESTED_PANIC.name {
        cases.push(NESTED_PANIC);
    }
    if !cases.iter().any(|case| case.name == name) {
        note(&format!("tod-sim: unknown case {name}"));
        return ExitCode::from(2);
    }
    match run_case(&cases, name, Ok(seed), &mut io::stdout()) {
        Ok(_) => ExitCode::SUCCESS,
        Err(text) => {
            note(text.trim_end());
            ExitCode::FAILURE
        }
    }
}
