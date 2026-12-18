use std::process::ExitCode;

use tod_core::ports::clock::Clock;
use tod_core::ports::entropy::Entropy;
use wall_clock_urandom::broken::{BrokenClock, BrokenDraws, ClockFault, DrawFault};
use wall_clock_urandom::compare::{Tally, clocks, device_draws, seeded_draws};
use wall_clock_urandom::{DeviceDraws, SeededDraws, WallClock};

fn argument(name: &str) -> Option<u64> {
    let mut arguments = std::env::args().skip_while(|argument| argument != name);
    arguments.nth(1).and_then(|value| value.parse().ok())
}

fn line(label: &str, tally: &Tally) {
    println!(
        "{label}: {} sequences, {} settings, {} calls compared, {} differing{}",
        tally.sequences,
        tally.settings,
        tally.calls,
        tally.differing,
        tally
            .first
            .as_ref()
            .map_or_else(String::new, |first| format!("; first: {first}")),
    );
}

fn main() -> ExitCode {
    let seed = argument("--seed").unwrap_or(1);
    let sequences = argument("--sequences").unwrap_or(10_000);
    let each = std::env::args().any(|argument| argument == "--each-mutant");
    println!("seed {seed}");

    let clock = clocks(seed, sequences, &|time| {
        Box::new(WallClock::over(time.source())) as Box<dyn Clock>
    });
    line("clock", &clock);
    let device = device_draws(seed, sequences, &|stream| {
        Box::new(DeviceDraws::over(stream)) as Box<dyn Entropy>
    });
    line("device draws", &device);
    let seeded = seeded_draws(seed, sequences, &|seed| {
        Box::new(SeededDraws::new(seed)) as Box<dyn Entropy>
    });
    line("seeded draws", &seeded);

    if each {
        for fault in ClockFault::ALL {
            let tally = clocks(seed, sequences, &|time| {
                Box::new(BrokenClock::over(fault, time.source())) as Box<dyn Clock>
            });
            line(&format!("  clock variant {fault:?}"), &tally);
        }
        for fault in DrawFault::ALL {
            let by_seed = matches!(
                fault,
                DrawFault::RacyState | DrawFault::CopyPerThread | DrawFault::EachBuildDiffers
            );
            let tally = if by_seed {
                seeded_draws(seed, sequences, &|seed| {
                    Box::new(BrokenDraws::seeded(fault, seed)) as Box<dyn Entropy>
                })
            } else {
                device_draws(seed, sequences, &|stream| {
                    Box::new(BrokenDraws::over(fault, stream)) as Box<dyn Entropy>
                })
            };
            let kind = if by_seed { "seeded" } else { "device" };
            line(&format!("  {kind} draws variant {fault:?}"), &tally);
        }
    }

    if clock.differing + device.differing + seeded.differing == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
