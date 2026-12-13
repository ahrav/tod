use std::{env, io, process::ExitCode};

use tod_sim::{cases, cli::NESTED_PANIC, report::run_case, seed::parse_seed};

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let [Some(flag), Some(seed), Some(select), Some(name), None] =
        std::array::from_fn(|_| args.next())
    else {
        eprintln!("usage: tod-sim --seed n --case name");
        return ExitCode::from(2);
    };
    let parsed = seed.to_str().and_then(|s| parse_seed(Some(s)).ok());
    let (Some(seed), Some(name)) = (
        parsed.filter(|_| flag == "--seed" && select == "--case"),
        name.to_str(),
    ) else {
        eprintln!("usage: tod-sim --seed n --case name");
        return ExitCode::from(2);
    };
    let mut cases = cases::all();
    cases.extend(tod_sim::replay_cases::CASES);
    if name == NESTED_PANIC.name {
        cases.push(NESTED_PANIC);
    }
    if !cases.iter().any(|case| case.name == name) {
        eprintln!("tod-sim: unknown case {name}");
        return ExitCode::from(2);
    }
    match run_case(&cases, name, Ok(seed), &mut io::stdout()) {
        Ok(_) => ExitCode::SUCCESS,
        Err(text) => {
            eprintln!("{}", text.trim_end());
            ExitCode::FAILURE
        }
    }
}
