use retrieval_wire::scenes::{Player, WIDE_OTHER, players, scenes};
use retrieval_wire::sides::Sides;

fn wrong(player: Option<Player>) -> Vec<String> {
    let mut rows = Vec::new();
    for scene in scenes() {
        let sides = Sides::only(scene.choice);
        let list = match player {
            Some(player) => vec![player],
            None => players(scene.choice),
        };
        for player in list {
            let handed = (scene.play)(sides, player);
            if !(scene.right)(sides, &handed) {
                let tags: Vec<String> = handed.tags.iter().map(|tag| format!("{tag:?}")).collect();
                let (choice, name, verdict) = (scene.choice, player.name, handed.verdict);
                let tags = tags.join("+");
                rows.push(format!("{choice}|{name}|{verdict}|{tags}|{}", handed.finds));
            }
        }
    }
    rows
}

#[test]
fn the_other_side_of_each_choice_shows_these_wrong_rows() {
    let rows = [
        "1|first|unbound|Nothing|0",
        "1|other|go|OthersRecord+OthersKey|1",
        "1|both|go|OthersRecord+OthersKey|1",
        "1|wide|go|OthersRecord+OthersKey|2",
        "10|first|go|OthersKey+WrongRecord|2",
        "10|other|go|OthersKey+WrongRecord|2",
        "10|first|go|OthersRecord+OthersKey|1",
        "10|other|go|OthersRecord+OthersKey|1",
        "10|both|go|OthersRecord+OthersKey|1",
        "10|wide|go|OthersRecord+OthersKey|2",
        "14|first|stop|Nothing|2",
        "14|wide|stop|Nothing|2",
        "14|other|stop|Nothing|1",
        "15|first|stop|Nothing|1",
        "15|wide|stop|Nothing|1",
        "15|other|go|PartAsWhole|1",
        "24|other|go|WrongRecord|1",
        "27|first|stop|OthersKey+Nothing|1",
        "27|other|go|PartAsWhole|1",
        "30|first|go|StaleContent|1",
        "35|other|go|PartAsWhole|1",
        "35|first|go|PartAsWhole|1",
        "35|other|go|PartAsWhole|1",
    ];
    assert_eq!(wrong(None), rows);
}

#[test]
fn a_consumer_that_takes_a_left_out_source_as_whole_adds_one_wrong_row() {
    let rows = [
        "1|wide, a source left out is whole|go|OthersRecord+OthersKey|2",
        "10|wide, a source left out is whole|go|OthersRecord+OthersKey|2",
        "14|wide, a source left out is whole|stop|Nothing|2",
        "15|wide, a source left out is whole|go|PartAsWhole|2",
    ];
    assert_eq!(wrong(Some(WIDE_OTHER)), rows);
}
