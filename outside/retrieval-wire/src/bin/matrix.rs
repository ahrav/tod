use retrieval_wire::cases::{Case, controls, plain, run};
use retrieval_wire::flaw::{FLAWS, Flaw};

fn red(cases: &[&Case], flaw: Flaw) -> Vec<&'static str> {
    let fails = |case: &&&Case| run(case, flaw).is_err();
    cases.iter().filter(fails).map(|case| case.name).collect()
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
        let list = |red: &Vec<&str>| match red.is_empty() {
            true => "-".to_owned(),
            false => red.join(","),
        };
        println!(
            "flaw\t{flaw:?}\tnamed {named}\talone {}\town {}\tcontrol {}\t{breaks}",
            list(&reds[0]),
            list(&reds[1]),
            list(&reds[2])
        );
    }
    println!(
        "passed\tof {}\talone {}\town {}\tcontrol {}",
        FLAWS.len(),
        passed[0],
        passed[1],
        passed[2]
    );
}
