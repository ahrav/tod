use retrieval_wire::cases::{Case, controls, plain, run};
use retrieval_wire::flaw::{FLAWS, Flaw, ROWS_ALONE};

fn red<'a>(cases: &[&'a Case], flaw: Flaw) -> Vec<&'a Case> {
    let fails = |case: &&&Case| run(case, flaw).is_err();
    cases.iter().filter(fails).copied().collect()
}

fn list(items: Vec<&str>) -> String {
    match items.is_empty() {
        true => "-".to_owned(),
        false => items.join(","),
    }
}

fn names(cases: &[&Case]) -> String {
    list(cases.iter().map(|case| case.name).collect())
}

fn lays(cases: &[&Case]) -> String {
    let mut lays: Vec<&str> = cases.iter().map(|case| case.lays).collect();
    lays.sort_unstable();
    lays.dedup();
    match lays.is_empty() {
        true => "-".to_owned(),
        false => lays.join("; "),
    }
}

fn main() {
    let (plain, controls) = (plain(), controls());
    let alone: Vec<&Case> = plain.iter().filter(|case| case.lays.is_empty()).collect();
    let own: Vec<&Case> = plain.iter().filter(|case| !case.lays.is_empty()).collect();
    let controls: Vec<&Case> = controls.iter().collect();
    for (group, cases) in [("alone", &alone), ("own", &own), ("control", &controls)] {
        for case in cases {
            let outcome = match run(case, Flaw::None) {
                Ok(()) => "passes".to_owned(),
                Err(why) => format!("fails: {why}"),
            };
            println!("case\t{group}\t{}\t{}\t{outcome}", case.name, case.lays);
        }
    }
    let mut passed = [0, 0, 0];
    for (flaw, breaks, named) in FLAWS {
        let reds = [red(&alone, flaw), red(&own, flaw), red(&controls, flaw)];
        for (count, red) in passed.iter_mut().zip(&reds) {
            *count += usize::from(red.is_empty());
        }
        println!(
            "flaw\t{flaw:?}\tnamed {named}\talone {}\town {}\tcontrol {}\t{breaks}",
            names(&reds[0]),
            names(&reds[1]),
            names(&reds[2])
        );
        println!("lays\t{flaw:?}\t{}", lays(&reds[2]));
    }
    for flaw in ROWS_ALONE {
        let all: Vec<&Case> = alone.iter().chain(&own).chain(&controls).copied().collect();
        let fails = red(&all, flaw);
        let (count, of) = (fails.len(), all.len());
        println!("rows\t{flaw:?}\tfails {count} of {of}\t{}", names(&fails));
    }
    println!(
        "passed\tof {}\talone {}\town {}\tcontrol {}",
        FLAWS.len(),
        passed[0],
        passed[1],
        passed[2]
    );
}
