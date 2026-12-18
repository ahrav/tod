use tod_core::ports::clock::Clock;
use tod_core::ports::entropy::Entropy;
use tod_core::records::Timestamp;
use tod_host_os::{OsClock, OsEntropy};
use wall_clock_urandom::compare::{clocks, device_draws};
use wall_clock_urandom::further;
use wall_clock_urandom::sequence::{Settable, Stream};

fn over(time: &Settable, slow: bool) -> OsClock {
    if slow {
        let source = time.slow_source();
        OsClock::new(move || Timestamp::from_millis(source()))
    } else {
        let source = time.source();
        OsClock::new(move || Timestamp::from_millis(source()))
    }
}

#[test]
fn the_shipped_clock_passes_the_clock_cases() {
    for (name, case) in further::CLOCK_CASES {
        let time = Settable::default();
        let clock = over(&time, true);
        case(&clock, &|at| time.set(at), 1_000_000);
        println!("OsClock passes {name}");
    }
    further::reads_the_host_time(&OsClock::system());
    println!("OsClock passes D host time");
}

#[test]
fn the_shipped_entropy_passes_the_draw_cases() {
    let system = || OsEntropy::system().expect("the random device opens");
    for (name, case) in further::DRAW_CASES {
        case(&system());
        case(&OsEntropy::new(Stream::new(7, 5)));
        println!("OsEntropy passes {name}");
    }
    further::two_unseeded_values_differ(&|| Box::new(system()) as Box<dyn Entropy>);
    println!("OsEntropy passes H two values");
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let ending = OsEntropy::new(Stream::new(7, 16).ending_after(16));
    let verdict = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        further::over_a_device_of_16_bytes(&ending);
    }));
    std::panic::set_hook(hook);
    assert!(verdict.is_ok(), "the case over a device that ends returns");
    println!("OsEntropy passes I device ends");
}

struct Reversed(OsEntropy);

impl Entropy for Reversed {
    fn next_u128(&self) -> u128 {
        self.0.next_u128().swap_bytes()
    }
}

#[test]
fn the_shipped_adapters_answer_as_the_in_memory_ones() {
    let sequences = 10_000;
    let clock = clocks(1, sequences, &|time| {
        Box::new(over(&time, false)) as Box<dyn Clock>
    });
    println!(
        "OsClock, seed 1: {} sequences, {} settings, {} readings compared, {} differing",
        clock.sequences, clock.settings, clock.calls, clock.differing
    );
    assert_eq!(clock.first, None);
    let draws = device_draws(1, sequences, &|stream| {
        Box::new(OsEntropy::new(stream)) as Box<dyn Entropy>
    });
    println!(
        "OsEntropy, seed 1: {} sequences, {} draws compared, {} differing; first: {}",
        draws.sequences,
        draws.calls,
        draws.differing,
        draws.first.as_deref().unwrap_or("none")
    );
    assert_eq!(
        draws.differing, draws.calls,
        "each draw of the shipped adapter holds the device's 16 bytes least significant first"
    );
    let reversed = device_draws(1, sequences, &|stream| {
        Box::new(Reversed(OsEntropy::new(stream))) as Box<dyn Entropy>
    });
    println!(
        "OsEntropy with each draw's bytes reversed, seed 1: {} draws compared, {} differing",
        reversed.calls, reversed.differing
    );
    assert_eq!(reversed.first, None);
}
