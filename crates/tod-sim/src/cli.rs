//! `tod-sim --seed <n> --case <name>` selects one case by name and runs it at seed `<n>`.

use std::ffi::OsString;
use std::io::Write;

use crate::report::{Case, run_case};
use crate::seed::parse_seed;

const USAGE: &str = "usage: tod-sim --seed n --case name";

/// `run` expects `args` in the form `--seed <n> --case <name>`. It returns 2 for invalid arguments or an unknown
/// case name, 0 when `run_case` succeeds and 1 when it returns an error. `run` sends diagnostics to `err` and
/// ignores diagnostic write errors.
pub fn run(cases: &[Case], args: &[OsString], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let mut note = |text: &str| {
        let _ = writeln!(err, "{text}");
    };
    let [flag, seed, select, name] = args else {
        note(USAGE);
        return 2;
    };
    let parsed = seed.to_str().and_then(|s| parse_seed(Some(s)).ok());
    let (Some(seed), Some(name)) = (
        parsed.filter(|_| flag == "--seed" && select == "--case"),
        name.to_str(),
    ) else {
        note(USAGE);
        return 2;
    };
    if !cases.iter().any(|case| case.name == name) {
        note(&format!("tod-sim: unknown case {name}"));
        return 2;
    }
    match run_case(cases, name, Ok(seed), out) {
        Ok(_) => 0,
        Err(text) => {
            note(text.trim_end());
            1
        }
    }
}
