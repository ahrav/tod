use retrieval_wire::host::{ClockKind, DrawKind};
use retrieval_wire::ported::{BY_ID_ALONE, FORMS, PORTED, PORTED_LOCAL, UNNAMED, cell, seeded};
use retrieval_wire::scenes::Player;
use retrieval_wire::sides::Sides;
use wall_clock_urandom::broken::{ClockFault, DrawFault};

type Ports = (ClockKind, DrawKind);

const SOUND: Ports = (ClockKind::Host, DrawKind::Shared);
const SOUND_OUTSIDE: Ports = (ClockKind::Wall, DrawKind::Device);
const HOST_OS: Ports = (ClockKind::Os, DrawKind::Os);
const SYSTEM: Ports = (ClockKind::System, DrawKind::System);
const CLOCK_ALONE: Ports = (ClockKind::Broken(ClockFault::SinceStart), DrawKind::Device);
const SOURCE_ALONE: Ports = (
    ClockKind::Wall,
    DrawKind::Broken(DrawFault::SameSeedEveryValue),
);
const BOTH: Ports = (
    ClockKind::Broken(ClockFault::SinceStart),
    DrawKind::Broken(DrawFault::SameSeedEveryValue),
);
const OWN_ANEW: Ports = (ClockKind::Unmoved, DrawKind::SameSeed);

fn row(ports: Ports, sides: Sides, player: Player) -> Vec<(bool, usize)> {
    let of = |at| {
        let cell = cell(ports.0, ports.1, sides, player, at);
        (cell.green(), cell.twice)
    };
    FORMS.map(of).to_vec()
}

const GREEN: [(bool, usize); 3] = [(true, 0), (true, 0), (true, 0)];

#[test]
fn sound_ports_and_each_made_port_alone_repeat_no_id_and_leave_both_consumers_green() {
    for ports in [SOUND, SOUND_OUTSIDE, HOST_OS, CLOCK_ALONE, SOURCE_ALONE] {
        for player in [PORTED, BY_ID_ALONE] {
            assert_eq!(row(ports, Sides::FIRST, player), GREEN, "{ports:?}");
        }
    }
}

#[test]
fn the_host_s_clock_and_random_device_repeat_no_id_and_serve_the_five_records() {
    for player in [PORTED, BY_ID_ALONE] {
        for at in FORMS {
            let cell = cell(SYSTEM.0, SYSTEM.1, Sides::FIRST, player, at);
            assert_eq!((cell.items, cell.twice), (5, 0), "{at:?}");
        }
    }
}

#[test]
fn the_two_made_ports_together_are_red_for_pairing_by_the_id_alone_and_green_for_the_ruled_one() {
    for ports in [BOTH, OWN_ANEW] {
        let ruled = row(ports, Sides::FIRST, PORTED);
        assert_eq!(ruled, [(true, 6), (true, 1), (true, 0)], "{ports:?}");
        let alone = row(ports, Sides::FIRST, BY_ID_ALONE);
        assert_eq!(alone, [(true, 6), (false, 1), (true, 0)], "{ports:?}");
        let taken = cell(ports.0, ports.1, Sides::FIRST, BY_ID_ALONE, FORMS[1]);
        assert_eq!(taken.learned, "that the answers differ");
        assert_eq!(taken.items, 0);
    }
}

#[test]
fn a_provider_that_repeats_binding_ids_as_well_is_past_what_the_ruled_consumer_can_tell() {
    let by_names = Sides::only(10);
    assert_eq!(row(SOUND, by_names, PORTED), GREEN);
    assert_eq!(
        row(BOTH, by_names, PORTED),
        [(true, 6), (false, 1), (true, 0)]
    );
}

#[test]
fn a_clock_that_reads_microseconds_mints_no_id_and_the_step_is_handed_nothing() {
    let micros = ClockKind::Broken(ClockFault::Micros);
    for at in FORMS {
        let cell = cell(micros, DrawKind::Device, Sides::FIRST, PORTED, at);
        assert_eq!((cell.learned.as_str(), cell.items), ("nothing", 0));
    }
}

#[test]
fn replies_that_name_no_binding_serve_the_ruled_consumer_nothing() {
    let silent = Sides {
        unnamed_replies: true,
        ..Sides::FIRST
    };
    for at in FORMS {
        let cell = cell(SOUND.0, SOUND.1, silent, PORTED, at);
        assert_eq!((cell.learned.as_str(), cell.items), ("nothing", 0));
    }
    assert_eq!(row(SOUND, silent, UNNAMED), GREEN);
    let taken = row(BOTH, silent, UNNAMED);
    assert_eq!(taken, [(true, 6), (false, 1), (true, 0)]);
}

#[test]
fn seeded_steps_of_the_ruled_consumer_equal_the_second_world_under_the_ports_of_the_restart_case() {
    for ports in [SOUND, CLOCK_ALONE, SOURCE_ALONE, BOTH, OWN_ANEW] {
        for third in [false, true] {
            for player in [PORTED, PORTED_LOCAL] {
                let counts = seeded(ports, Sides::FIRST, player, third, 1, 300);
                assert_eq!(counts.steps, 1_800);
                assert_eq!(counts.unserved, 0);
                assert_eq!(counts.handed_wrongly(), 0, "{ports:?} {third}");
                assert_eq!(counts.differ, 0, "{ports:?} {third}");
            }
            let alone = seeded(ports, Sides::FIRST, BY_ID_ALONE, third, 1, 300);
            let both = ports == BOTH || ports == OWN_ANEW;
            assert_eq!(alone.differ > 0, both, "{ports:?} {third}");
        }
    }
}

#[test]
fn of_210_pairs_of_ports_nine_are_red_and_only_for_pairing_by_the_id_alone() {
    let sound_clocks = [
        ClockKind::Host,
        ClockKind::Os,
        ClockKind::Wall,
        ClockKind::Unmoved,
    ];
    let wrong_clocks = ClockFault::ALL.map(ClockKind::Broken);
    let sound_sources = [
        DrawKind::Shared,
        DrawKind::Os,
        DrawKind::Device,
        DrawKind::SameSeed,
    ];
    let by_run = |fault: &DrawFault| *fault != DrawFault::SeedIsTheStartSecond;
    let wrong_sources = DrawFault::ALL
        .into_iter()
        .filter(by_run)
        .map(DrawKind::Broken);
    let sources: Vec<DrawKind> = sound_sources.into_iter().chain(wrong_sources).collect();
    let micros = ClockKind::Broken(ClockFault::Micros);
    let (mut pairs, mut red, mut unserved) = (0, Vec::new(), 0);
    for clock in sound_clocks.into_iter().chain(wrong_clocks) {
        for source in &sources {
            pairs += 1;
            for player in [PORTED, BY_ID_ALONE] {
                for at in FORMS {
                    let cell = cell(clock, *source, Sides::FIRST, player, at);
                    match (cell.green(), clock == micros) {
                        (true, _) => {}
                        (false, true) => unserved += usize::from(cell.learned == "nothing"),
                        (false, false) => red.push((player.name, at)),
                    }
                }
            }
        }
    }
    assert_eq!((pairs, unserved, red.len()), (210, 90, 9));
    assert!(red.iter().all(|cell| *cell == (BY_ID_ALONE.name, FORMS[1])));
}
