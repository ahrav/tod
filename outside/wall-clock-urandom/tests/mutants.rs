use std::panic::{AssertUnwindSafe, catch_unwind};

use tod_core::ports::clock::conformance as clock_suite;
use tod_core::ports::entropy::{Entropy, conformance as entropy_suite};
use wall_clock_urandom::broken::{BrokenClock, BrokenDraws, ClockFault, DrawFault};
use wall_clock_urandom::further;
use wall_clock_urandom::sequence::{Settable, Stream, zigzag};

type Verdicts = Vec<(&'static str, Result<(), String>)>;

fn caught(run: impl FnOnce()) -> Result<(), String> {
    catch_unwind(AssertUnwindSafe(run)).map_err(|panic| {
        let text = panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
            .unwrap_or_else(|| "a panic of another type".to_owned());
        let line = text.lines().next().unwrap_or_default();
        let line = line.rsplit("failed: ").next().unwrap_or(line);
        line.chars().take(110).collect()
    })
}

fn device(fault: DrawFault) -> BrokenDraws {
    BrokenDraws::system(fault).expect("the random device opens")
}

fn clock_suites(fault: ClockFault) -> Verdicts {
    vec![
        (
            "steady",
            caught(|| clock_suite(&BrokenClock::system(fault))),
        ),
        (
            "stepping",
            caught(|| clock_suite(&BrokenClock::over(fault, zigzag()))),
        ),
        (
            "twice",
            caught(|| {
                let clock = BrokenClock::system(fault);
                clock_suite(&clock);
                clock_suite(&clock);
            }),
        ),
    ]
}

fn clock_further(fault: ClockFault) -> Verdicts {
    let mut verdicts: Verdicts = further::CLOCK_CASES
        .iter()
        .map(|(name, case)| {
            let time = Settable::default();
            let clock = BrokenClock::over(fault, time.slow_source());
            let verdict = caught(|| case(&clock, &|at| time.set(at), 1_000_000));
            (*name, verdict)
        })
        .collect();
    let host = caught(|| further::reads_the_host_time(&BrokenClock::system(fault)));
    verdicts.push(("D host time", host));
    verdicts
}

fn draw_suites(fault: DrawFault) -> Verdicts {
    let mut verdicts = vec![
        ("device", caught(|| entropy_suite(&device(fault), None))),
        (
            "twice",
            caught(|| {
                let draws = device(fault);
                entropy_suite(&draws, None);
                entropy_suite(&draws, None);
            }),
        ),
        (
            "short",
            caught(|| entropy_suite(&BrokenDraws::over(fault, Stream::new(7, 5)), None)),
        ),
    ];
    let by_seed = [
        DrawFault::RacyState,
        DrawFault::CopyPerThread,
        DrawFault::EachBuildDiffers,
    ];
    if by_seed.contains(&fault) {
        let pair = || {
            let (draws, again) = (BrokenDraws::seeded(fault, 9), BrokenDraws::seeded(fault, 9));
            entropy_suite(&draws, Some(&again));
        };
        verdicts.push(("seeded", caught(pair)));
    }
    verdicts
}

fn draw_further(fault: DrawFault) -> Verdicts {
    let mut verdicts: Verdicts = further::DRAW_CASES
        .iter()
        .map(|(name, case)| (*name, caught(|| case(&device(fault)))))
        .collect();
    let short = BrokenDraws::over(fault, Stream::new(7, 5));
    verdicts.push((
        "G low 80 bits, short reads",
        caught(|| further::every_low_bit_moves(&short)),
    ));
    let build = || Box::new(device(fault)) as Box<dyn Entropy>;
    verdicts.push((
        "H two values",
        caught(|| further::two_unseeded_values_differ(&build)),
    ));
    let ending = BrokenDraws::over(fault, Stream::new(7, 16).ending_after(16));
    verdicts.push((
        "I device ends",
        caught(|| further::over_a_device_of_16_bytes(&ending)),
    ));
    verdicts
}

fn green(verdicts: &Verdicts) -> bool {
    verdicts.iter().all(|(_, verdict)| verdict.is_ok())
}

fn report(name: &str, what: &str, suites: &Verdicts, cases: &Verdicts) {
    println!("  {name}: {what}");
    for (arrangement, verdict) in suites {
        match verdict {
            Ok(()) => println!("    {arrangement:<9} GREEN"),
            Err(message) => println!("    {arrangement:<9} red ({message})"),
        }
    }
    let failed: Vec<String> = cases
        .iter()
        .filter_map(|(case, verdict)| {
            let message = verdict.as_ref().err()?;
            Some(format!("{case}: {message}"))
        })
        .collect();
    if failed.is_empty() {
        println!("    further   every case passes");
    } else {
        println!("    further   {}", failed.join(" | "));
    }
}

const GREEN_CLOCKS: &[ClockFault] = &[
    ClockFault::FoldPerThread,
    ClockFault::RacyFold,
    ClockFault::FollowsALargeStepBack,
    ClockFault::Seconds,
    ClockFault::Micros,
    ClockFault::SinceStart,
    ClockFault::WrapsAt32Bits,
    ClockFault::Frozen,
];

const GREEN_DRAWS: &[DrawFault] = &[
    DrawFault::CyclesAPoolOf64,
    DrawFault::RacyState,
    DrawFault::CopyPerThread,
    DrawFault::HighHalfOnly,
    DrawFault::Low80Zero,
    DrawFault::SmallDraw,
    DrawFault::OneReadCall,
    DrawFault::ZeroAfterAFailedRead,
    DrawFault::SameSeedEveryValue,
    DrawFault::SeedIsTheStartSecond,
];

#[test]
fn each_variant_under_the_suites_and_the_further_cases() {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));

    println!("clock variants");
    let (mut green_clocks, mut behind_clocks) = (Vec::new(), Vec::new());
    for fault in ClockFault::ALL {
        let (suites, cases) = (clock_suites(fault), clock_further(fault));
        report(&format!("{fault:?}"), fault.what(), &suites, &cases);
        if green(&suites) {
            green_clocks.push(fault);
            if green(&cases) {
                behind_clocks.push(fault);
            }
        }
    }
    println!("draw variants");
    let (mut green_draws, mut behind_draws) = (Vec::new(), Vec::new());
    for fault in DrawFault::ALL {
        let (suites, cases) = (draw_suites(fault), draw_further(fault));
        report(&format!("{fault:?}"), fault.what(), &suites, &cases);
        if green(&suites) {
            green_draws.push(fault);
            if green(&cases) {
                behind_draws.push(fault);
            }
        }
    }
    std::panic::set_hook(hook);

    println!(
        "{} clock variants; the suite passes {}: {green_clocks:?}",
        ClockFault::ALL.len(),
        green_clocks.len()
    );
    println!("clock variants green behind the further cases: {behind_clocks:?}");
    println!(
        "{} draw variants; the suite passes {}: {green_draws:?}",
        DrawFault::ALL.len(),
        green_draws.len()
    );
    println!("draw variants green behind the further cases: {behind_draws:?}");
    assert_eq!(green_clocks, GREEN_CLOCKS);
    assert_eq!(green_draws, GREEN_DRAWS);
    assert_eq!(behind_clocks, []);
    assert_eq!(behind_draws, []);
}

#[test]
fn the_rate_of_the_two_cases_that_rest_on_overlapping_calls() {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let runs = 20;
    let racy_fold = (0..runs)
        .filter(|_| {
            let time = Settable::default();
            let clock = BrokenClock::over(ClockFault::RacyFold, time.slow_source());
            caught(|| further::holds_across_threads(&clock, &|at| time.set(at), 1_000_000)).is_err()
        })
        .count();
    let racy_state = (0..runs)
        .filter(|_| {
            let draws = device(DrawFault::RacyState);
            caught(|| further::draws_from_threads_differ(&draws)).is_err()
        })
        .count();
    std::panic::set_hook(hook);
    println!("case B is red over RacyFold in {racy_fold} of {runs} runs");
    println!("case F is red over RacyState in {racy_state} of {runs} runs");
    assert!(racy_fold > 0 && racy_state > 0);
}
