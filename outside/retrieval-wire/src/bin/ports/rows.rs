use super::*;
use retrieval_wire::cases::NOTES;

pub fn unnamed() {
    println!(
        "unnamed\tprovider\tports\tconsumer\tat the restart\tthe second principal learns\titems\tids twice\tgreen"
    );
    let silent = Sides {
        unnamed_replies: true,
        ..Sides::FIRST
    };
    let providers = [
        ("names the binding", Sides::FIRST),
        ("names no binding", silent),
    ];
    for (provider, sides) in providers {
        for (name, ports) in [("sound", SOUND), ("both made ports", BOTH)] {
            for player in [PORTED, UNNAMED, BY_ID_ALONE] {
                for at in FORMS {
                    let cell = cell(ports.0, ports.1, sides, player, at);
                    println!(
                        "unnamed\t{provider}\t{name}\t{}\t{}\t{}\t{}\t{}\t{}",
                        player.name,
                        at.name(),
                        cell.learned,
                        cell.items,
                        cell.twice,
                        cell.green(),
                    );
                }
            }
        }
    }
    let by_names = Sides::only(10);
    for (name, ports) in [("sound", SOUND), ("both made ports", BOTH)] {
        for player in [PORTED, BY_ID_ALONE] {
            for at in FORMS {
                let cell = cell(ports.0, ports.1, by_names, player, at);
                println!(
                    "unnamed\tbinding ids by workspace and session\t{name}\t{}\t{}\t{}\t{}\t{}\t{}",
                    player.name,
                    at.name(),
                    cell.learned,
                    cell.items,
                    cell.twice,
                    cell.green(),
                );
            }
        }
    }
}

pub fn ends() {
    println!(
        "end\tscene\tneeded\tthe consumer's clock\tconsumer\tverdict\titems\twanted\tBinds\tFinds\tReads\tlacks with the cause ended\tholds a binding after\tkeys kept after\thanded wrongly"
    );
    let off = Laid::default();
    let scenes = [
        ("one end ahead of the step", Laid { ends: true, ..off }),
        (
            "a second end ahead of the Find that runs again",
            Laid {
                ends: true,
                ends_next: 1,
                ..off
            },
        ),
        (
            "a second end between the Find that runs again and its Reads",
            Laid {
                end_after_finds: 2,
                ..off
            },
        ),
        (
            "an end, and the Bind that follows is refused",
            Laid {
                ends: true,
                refuses: true,
                ..off
            },
        ),
        (
            "a term of 10 ticks, the step 20 ticks after the Bind",
            Laid {
                term: Some(10),
                idle: 20,
                ..off
            },
        ),
        (
            "a term of 10 ticks, the step at once",
            Laid {
                term: Some(10),
                ..off
            },
        ),
        (
            "a term of 8 ticks, the step at once",
            Laid {
                term: Some(8),
                ..off
            },
        ),
        (
            "a term of 7 ticks, the step at once",
            Laid {
                term: Some(7),
                ..off
            },
        ),
        (
            "a term of 4 ticks, the step at once",
            Laid {
                term: Some(4),
                ..off
            },
        ),
        (
            "a term of 1,000 ticks, the step 20 ticks after the Bind",
            Laid {
                term: Some(1_000),
                idle: 20,
                ..off
            },
        ),
    ];
    let clocks = [
        ("the host's", ClockKind::Host),
        ("50 ticks behind", ClockKind::Skewed(-50)),
        ("50 ticks ahead", ClockKind::Skewed(50)),
    ];
    for (scene, laid) in scenes {
        for needed in [&[][..], &[NOTES][..]] {
            for (clock_name, clock) in clocks {
                if laid.term.is_none() && clock != ClockKind::Host {
                    continue;
                }
                for player in [PORTED, BET_18, HEEDS, AHEAD] {
                    let end = ending(clock, player, laid, needed);
                    let needs = if needed.is_empty() {
                        "nothing"
                    } else {
                        "the notes"
                    };
                    println!(
                        "end\t{scene}\t{needs}\t{clock_name}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                        player.name,
                        end.verdict,
                        end.items,
                        end.wanted,
                        end.binds,
                        end.finds,
                        end.reads,
                        end.ended,
                        end.bound,
                        end.kept,
                        end.wrong,
                    );
                }
            }
        }
    }
}

pub fn resumed() {
    println!(
        "resumed\tthe binding's term\tconsumer\tat the restart\tthe second principal learns\titems"
    );
    for term in [None, Some(4), Some(100)] {
        let sides = Sides {
            term,
            ..Sides::FIRST
        };
        for player in [RESUMES, PORTED] {
            for at in FORMS {
                let cell = cell(SOUND.0, SOUND.1, sides, player, at);
                let term = term.map_or("none stated".to_owned(), |term| format!("{term} ticks"));
                println!(
                    "resumed\t{term}\t{}\t{}\t{}\t{}",
                    player.name,
                    at.name(),
                    cell.learned,
                    cell.items
                );
            }
        }
    }
}
