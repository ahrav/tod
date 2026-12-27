#[path = "../../tod-kernel/tests/support/seed.rs"]
#[allow(dead_code, reason = "the cases use a part of the mounted seed support")]
mod seed;
#[path = "p7/world.rs"]
mod world;

use tod::triage::route::{Routed, route};
use tod_core::ports::failure_bundles::finding;
use tod_core::records::{DeliveryKey, Serves};

use seed::Stream;

const LETTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
const BUILD: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._-";
const INVARIANT: &[u8] = b"abcdefghijklmnopqrstuvwxyz \"\"\\\\<<";
const OTHER_FEEDS: [&str; 6] = ["issue", "pull", "ticket", "alarm", "review", "oncall"];

struct Delivery {
    key: DeliveryKey,
    body: String,
    /// `Some` for the two deliveries that reach a run.
    serves: Option<Serves>,
}

impl Delivery {
    fn routed(&self, at: &str) -> Routed {
        let routed = route(self.body.as_bytes());
        routed.unwrap_or_else(|| panic!("{at}: no route: {}", self.body))
    }
}

fn text(stream: &mut Stream, letters: &[u8], low: u64, high: u64) -> String {
    let len = stream.between(low, high);
    let drawn = (0..len).map(|_| char::from(letters[stream.index(letters.len())]));
    drawn.collect()
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn draw(stream: &mut Stream) -> Vec<Delivery> {
    let build = text(stream, LETTERS, 1, 1) + &text(stream, BUILD, 0, 31);
    let seed = stream.draw();
    let invariant = text(stream, INVARIANT, 1, 32);
    let artifacts: Vec<_> = (0..stream.between(0, 3))
        .map(|_| quoted(&text(stream, BUILD, 1, 32)))
        .collect();
    let bundle = format!(
        r#"{{"build":{},"seed":{seed},"invariant":{},"artifacts":[{}]}}"#,
        quoted(&build),
        quoted(&invariant),
        artifacts.join(",")
    );
    let found = Serves::Finding(finding(&build, seed, &invariant).unwrap());
    let unrelated = format!(r#"{{"title":{}}}"#, quoted(&text(stream, INVARIANT, 0, 32)));
    let mut rows = vec![
        ("dst", bundle.as_str(), Some(found)),
        ("dst", "null", Some(Serves::Goal)),
        ("dst", &unrelated, None),
        ("issue", &bundle, None),
    ];
    rows.extend(OTHER_FEEDS.map(|feed| (feed, unrelated.as_str(), None)));
    stream.shuffle(&mut rows);
    let base = stream.draw();
    let deliveries = rows
        .into_iter()
        .enumerate()
        .map(|(nth, (feed, body, serves))| {
            let key = format!("{base:x}-{nth}");
            let body = format!(r#"{{"v":1,"feed":"{feed}","id":"{key}","body":{body}}}"#);
            let key = DeliveryKey::new(&key).unwrap();
            Delivery { key, body, serves }
        });
    deliveries.collect()
}

fn sorted<T: Ord>(items: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut items: Vec<T> = items.into_iter().collect();
    items.sort();
    items
}

mod acceptance {
    mod p7 {
        mod route {
            use tod_core::records::{EventStatus, TaskId};

            use crate::seed::{Stream, tod_seed};
            use crate::world::{Home, World};
            use crate::{Delivery, draw, sorted};

            #[test]
            fn only_a_bundle_or_an_empty_delivery_reaches_a_run() {
                let seed = tod_seed();
                let at = format!("TOD_SEED={seed}");
                let case = "only_a_bundle_or_an_empty_delivery_reaches_a_run";
                let mut stream = Stream::new(seed, case);
                let deliveries = draw(&mut stream);
                let (mut world, mut control) =
                    (World::new(stream.draw()), World::new(stream.draw()));
                let stored = |world: &World, home: &Home, delivery: &Delivery| {
                    let event = world.event(home, &delivery.key);
                    event.unwrap_or_else(|| panic!("{at}: no event of {}", delivery.body))
                };

                for delivery in &deliveries {
                    world.push(delivery.routed(&at));
                }
                world.take_in_held();
                world.step_to_idle();
                let mut bound = Vec::new();
                for delivery in &deliveries {
                    let body = &delivery.body;
                    let home = if delivery.serves.is_some() {
                        &world.triage
                    } else {
                        &world.held
                    };
                    let event = stored(&world, home, delivery);
                    assert_eq!(event.compartment, home.compartment, "{at}: {body}");
                    if let Some(serves) = delivery.serves {
                        let task = event
                            .task
                            .unwrap_or_else(|| panic!("{at}: no task of {body}"));
                        bound.push((task, serves));
                    } else {
                        let held = (event.status, event.task);
                        assert_eq!(held, (EventStatus::Pending, None), "{at}: {body}");
                    }
                }
                let bound = sorted(bound);
                let tasks = world.tasks().into_iter().map(|task| (task.id, task.serves));
                assert_eq!(
                    sorted(tasks),
                    bound,
                    "{at}: a task a delivery of the triage source"
                );
                let runs = bound.iter().map(|(task, _)| *task);
                assert_eq!(
                    sorted(world.run_tasks()),
                    sorted(runs),
                    "{at}: a run a task"
                );

                for delivery in &deliveries {
                    control.push_to(&control.triage, delivery.routed(&at).arrival);
                }
                control.step_to_idle();
                let bound: Vec<TaskId> = sorted(deliveries.iter().map(|delivery| {
                    let task = stored(&control, &control.triage, delivery).task;
                    task.unwrap_or_else(|| panic!("{at}: no task of {}", delivery.body))
                }));
                let tasks = control.tasks().into_iter().map(|task| task.id);
                assert_eq!(sorted(tasks), bound, "{at}: a task a delivery");
                assert_eq!(sorted(control.run_tasks()), bound, "{at}: a run a delivery");
            }
        }
    }
}
