use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use tod_core::ports::clock::Clock;
use tod_core::ports::entropy::Entropy;
use tod_core::records::TaskId;

use crate::system_millis;

/// `set` sets the clock's source time in milliseconds. `base` must exceed every prior source time.
pub type ClockCase = fn(clock: &dyn Clock, set: &dyn Fn(u64), base: u64);

pub const CLOCK_CASES: [(&str, ClockCase); 3] = [
    ("A step back", holds_over_a_step_back),
    ("B threads", holds_across_threads),
    ("C set time", reads_the_set_time),
];

pub type DrawCase = fn(&dyn Entropy);

pub const DRAW_CASES: [(&str, DrawCase); 3] = [
    ("E 4,096 draws", many_draws_differ),
    ("F threads", draws_from_threads_differ),
    ("G low 80 bits", every_low_bit_moves),
];

pub fn holds_over_a_step_back(clock: &dyn Clock, set: &dyn Fn(u64), base: u64) {
    set(base + 10_000);
    let first = clock.now();
    set(base + 9_999);
    let second = clock.now();
    assert!(
        second >= first,
        "a reading behind a step back of one millisecond does not go back"
    );
    set(base + 30_000);
    let third = clock.now();
    assert!(
        third >= second,
        "a reading behind a step forward does not go back"
    );
    set(base + 1_000);
    let fourth = clock.now();
    assert!(
        fourth >= third,
        "a reading behind a step back of 29 seconds does not go back"
    );
}

pub fn holds_across_threads(clock: &dyn Clock, set: &dyn Fn(u64), base: u64) {
    let on_a_thread = || {
        std::thread::scope(|threads| threads.spawn(|| clock.now()).join())
            .expect("a reading returns")
    };
    set(base + 40_000);
    let first = on_a_thread();
    set(base + 35_000);
    let second = on_a_thread();
    assert!(
        second >= first,
        "a reading on one thread is not below a reading that another thread completed"
    );

    let floor = AtomicU64::new(0);
    let readings = AtomicU64::new(0);
    let stop = AtomicBool::new(false);
    let below = std::thread::scope(|threads| {
        let readers: Vec<_> = (0..3)
            .map(|_| {
                threads.spawn(|| {
                    let mut below = 0_u64;
                    while !stop.load(Ordering::SeqCst) {
                        let completed = floor.load(Ordering::SeqCst);
                        let reading = clock.now().as_millis();
                        below += u64::from(reading < completed);
                        floor.fetch_max(reading, Ordering::SeqCst);
                        readings.fetch_add(1, Ordering::SeqCst);
                    }
                    below
                })
            })
            .collect();
        let mut round = 0;
        while readings.load(Ordering::SeqCst) < 300_000 {
            set(base + 50_000 + round);
            set(base + 45_000);
            round += 1;
        }
        stop.store(true, Ordering::SeqCst);
        readers
            .into_iter()
            .map(|reader| reader.join().expect("a reader returns"))
            .sum::<u64>()
    });
    assert_eq!(
        below, 0,
        "no reading is below a reading that a call completed before it began"
    );
}

pub fn reads_the_set_time(clock: &dyn Clock, set: &dyn Fn(u64), base: u64) {
    set(base + 60_000);
    assert_eq!(
        clock.now().as_millis(),
        base + 60_000,
        "a reading is the source's time in milliseconds"
    );
    set(base + 60_001);
    assert_eq!(
        clock.now().as_millis(),
        base + 60_001,
        "a reading follows the source by one millisecond"
    );
    let far = base + 60_001 + (1 << 32) + 7;
    set(far);
    assert_eq!(
        clock.now().as_millis(),
        far,
        "a reading follows the source past 32 bits of milliseconds"
    );
}

pub fn reads_the_host_time(clock: &dyn Clock) {
    let before = system_millis();
    let reading = clock.now();
    let after = system_millis();
    assert!(
        before <= reading.as_millis() && reading.as_millis() <= after,
        "a host clock's reading stands between the host's time before the call and after it"
    );
    assert!(
        TaskId::mint(reading, 0).is_some(),
        "a host clock's reading mints an id"
    );
}

pub fn many_draws_differ(entropy: &dyn Entropy) {
    let draws: BTreeSet<u128> = (0..4_096).map(|_| entropy.next_u128()).collect();
    assert_eq!(draws.len(), 4_096, "4,096 draws of one sequence differ");
}

pub fn draws_from_threads_differ(entropy: &dyn Entropy) {
    let draws: BTreeSet<u128> = std::thread::scope(|threads| {
        let drawing: Vec<_> = (0..4)
            .map(|_| threads.spawn(|| (0..2_048).map(|_| entropy.next_u128()).collect::<Vec<_>>()))
            .collect();
        drawing
            .into_iter()
            .flat_map(|thread| thread.join().expect("a drawing thread returns"))
            .collect()
    });
    assert_eq!(draws.len(), 8_192, "the draws of four threads differ");
}

pub fn every_low_bit_moves(entropy: &dyn Entropy) {
    let (mut set, mut clear) = (0_u128, 0_u128);
    for _ in 0..4_096 {
        let draw = entropy.next_u128();
        set |= draw;
        clear |= !draw;
    }
    let low = (1_u128 << 80) - 1;
    assert_eq!(
        set & clear & low,
        low,
        "each of the low 80 bits, which an id keeps, is set in one draw and clear in another"
    );
}

pub fn two_unseeded_values_differ(build: &dyn Fn() -> Box<dyn Entropy>) {
    let (first, second) = (build(), build());
    let draws: BTreeSet<u128> = (0..4)
        .flat_map(|_| [first.next_u128(), second.next_u128()])
        .collect();
    assert_eq!(
        draws.len(),
        8,
        "two values of an unseeded adapter give different draws"
    );
}

pub fn over_a_device_of_16_bytes(entropy: &dyn Entropy) {
    let returned: Vec<u128> = (0..3)
        .filter_map(|_| catch_unwind(AssertUnwindSafe(|| entropy.next_u128())).ok())
        .collect();
    let distinct: BTreeSet<u128> = returned.iter().copied().collect();
    assert_eq!(
        distinct.len(),
        returned.len(),
        "the calls that return behind the device's end return different draws"
    );
}
