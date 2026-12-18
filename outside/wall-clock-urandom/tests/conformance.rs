use tod_core::ports::clock::{Clock, conformance as clock_suite};
use tod_core::ports::entropy::{Entropy, conformance as entropy_suite};
use tod_core::records::TaskId;
use wall_clock_urandom::sequence::{Stream, zigzag};
use wall_clock_urandom::{DeviceDraws, SeededDraws, WallClock};

#[test]
fn the_clock_over_the_host_time() {
    let clock = WallClock::system();
    clock_suite(&clock);
    clock_suite(&clock);
    clock_suite(&WallClock::system());
}

#[test]
fn the_clock_over_a_source_that_steps_back() {
    let clock = WallClock::over(zigzag());
    clock_suite(&clock);
    clock_suite(&clock);
}

#[test]
fn the_clock_from_four_threads() {
    let clock = WallClock::system();
    std::thread::scope(|threads| {
        for _ in 0..4 {
            threads.spawn(|| clock_suite(&clock));
        }
    });
}

#[test]
fn the_draws_of_the_random_device() {
    let draws = DeviceDraws::system().expect("the random device opens");
    entropy_suite(&draws, None);
    entropy_suite(&draws, None);
    entropy_suite(
        &DeviceDraws::system().expect("the random device opens"),
        None,
    );
}

#[test]
fn the_draws_of_a_device_that_reads_short() {
    for most in [1, 5, 16, 100] {
        let draws = DeviceDraws::over(Stream::new(7, most));
        entropy_suite(&draws, None);
        entropy_suite(&draws, None);
    }
}

#[test]
fn the_draws_of_the_random_device_from_four_threads() {
    let draws = DeviceDraws::system().expect("the random device opens");
    std::thread::scope(|threads| {
        for _ in 0..4 {
            threads.spawn(|| entropy_suite(&draws, None));
        }
    });
}

#[test]
fn the_draws_of_a_seed() {
    for seed in [0, 1, 63, u64::MAX] {
        let (draws, again) = (SeededDraws::new(seed), SeededDraws::new(seed));
        entropy_suite(&draws, Some(&again));
        entropy_suite(&draws, Some(&again));
        entropy_suite(&SeededDraws::new(seed), None);
    }
    let zero = SeededDraws::new(0);
    assert_eq!(
        [zero.next_u128(), zero.next_u128()],
        [
            0xe220_a839_7b1d_cdaf_6e78_9e6a_a1b9_65f4,
            0x06c4_5d18_8009_454f_f88b_b8a8_724c_81ec,
        ],
        "seed 0 gives the outputs that the core's case pins for its in-memory adapter"
    );
}

#[test]
fn a_reading_of_the_host_time_is_inside_the_id_range() {
    let reading = WallClock::system().now().as_millis();
    assert!(reading > 1_600_000_000_000 && reading < 1 << 48);
}

#[test]
fn the_clock_at_the_ends_of_the_id_range() {
    let start = WallClock::over(|| 0);
    clock_suite(&start);
    assert_eq!(start.now().as_millis(), 0);
    let late = WallClock::over(|| 1 << 48);
    clock_suite(&late);
    assert_eq!(late.now().as_millis(), 1 << 48);
    assert!(
        TaskId::mint(late.now(), 0).is_none(),
        "a reading of 2^48 milliseconds mints no id"
    );
}
