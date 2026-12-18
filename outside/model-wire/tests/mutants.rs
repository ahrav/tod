use std::panic::{AssertUnwindSafe, catch_unwind};

use model_wire::broken::{FLAWS, Sentence};
use model_wire::rig;

const RUNS: usize = 3;

#[test]
fn the_suites_over_each_variant() {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let mut rows = Vec::new();
    for (flaw, sentence) in FLAWS {
        let mut reds = 0;
        let mut first = String::new();
        for _ in 0..RUNS {
            let run = catch_unwind(AssertUnwindSafe(|| rig::suites(&|| rig::broken(flaw))));
            if let Err(payload) = run {
                reds += 1;
                let text = payload.downcast_ref::<String>().cloned();
                let text = text.or_else(|| payload.downcast_ref::<&str>().map(ToString::to_string));
                if first.is_empty() {
                    first = text.unwrap_or_default().chars().take(110).collect();
                }
            }
        }
        rows.push((flaw, sentence, reds, first));
    }
    std::panic::set_hook(hook);
    let mut stated = (0, 0);
    let mut sides = (0, 0);
    for (flaw, sentence, reds, first) in &rows {
        let verdict = match *reds {
            0 => "pass",
            RUNS => "red",
            _ => "red in some runs",
        };
        println!("{sentence:?}\t{flaw:?}\t{verdict}\t{reds}/{RUNS}\t{first}");
        let count = if *sentence == Sentence::Guess {
            &mut sides
        } else {
            &mut stated
        };
        count.0 += 1;
        count.1 += usize::from(*reds == 0);
    }
    println!(
        "stated: {} variants, the suites pass {}",
        stated.0, stated.1
    );
    println!(
        "sides of a guess: {} variants, the suites pass {}",
        sides.0, sides.1
    );
}
