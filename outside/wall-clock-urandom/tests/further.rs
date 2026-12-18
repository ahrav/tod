use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
use tod_core::records::Timestamp;
use wall_clock_urandom::further;
use wall_clock_urandom::sequence::{Settable, Stream};
use wall_clock_urandom::{DeviceDraws, SeededDraws, WallClock};

#[test]
fn the_wall_clock_passes_the_clock_cases() {
    for (name, case) in further::CLOCK_CASES {
        let time = Settable::default();
        let clock = WallClock::over(time.slow_source());
        case(&clock, &|at| time.set(at), 1_000_000);
        println!("WallClock passes {name}");
    }
    further::reads_the_host_time(&WallClock::system());
}

#[test]
fn the_in_memory_clock_passes_the_clock_cases() {
    for (name, case) in further::CLOCK_CASES {
        let clock = InMemoryClock::new(Timestamp::from_millis(1_000));
        case(
            &clock,
            &|at| clock.set(Timestamp::from_millis(at)),
            1_000_000,
        );
        println!("InMemoryClock passes {name}");
    }
}

#[test]
fn the_device_draws_pass_the_draw_cases() {
    let system = || DeviceDraws::system().expect("the random device opens");
    for (name, case) in further::DRAW_CASES {
        case(&system());
        case(&DeviceDraws::over(Stream::new(7, 5)));
        println!("DeviceDraws passes {name}");
    }
    further::two_unseeded_values_differ(&|| Box::new(system()) as Box<dyn Entropy>);
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let ending = DeviceDraws::over(Stream::new(7, 16).ending_after(16));
    let verdict = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        further::over_a_device_of_16_bytes(&ending);
    }));
    std::panic::set_hook(hook);
    assert!(verdict.is_ok(), "the case over a device that ends returns");
}

#[test]
fn the_seeded_draws_pass_the_draw_cases() {
    for (name, case) in further::DRAW_CASES {
        case(&SeededDraws::new(7));
        println!("SeededDraws passes {name}");
    }
}

#[test]
fn the_in_memory_draws_pass_the_draw_cases() {
    for (name, case) in further::DRAW_CASES {
        case(&InMemoryEntropy::new(7));
        println!("InMemoryEntropy passes {name}");
    }
}

#[test]
fn a_draw_behind_the_device_s_end_panics() {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let ending = DeviceDraws::over(Stream::new(7, 16).ending_after(24));
    let first = ending.next_u128();
    let second = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ending.next_u128()));
    std::panic::set_hook(hook);
    assert_eq!(first, InMemoryEntropy::new(7).next_u128());
    let message = second.expect_err("a draw of 8 bytes panics");
    let text = message.downcast_ref::<String>().expect("a formatted panic");
    assert!(text.starts_with("the random device gave no whole draw"));
}
