use tod_core::ports::model_access::{InMemoryModelAccess, ModelAccess, ProviderRequest};
use tod_core::records::{CorrelationId, Timestamp};
use tod_core::verbs::ProviderPolicy;
use tod_kernel::{EndCause, PassKind};
use tod_runner_child::Launch;

use crate::agent::Act;
use crate::peer_loop::{QUIET, Sessions, VARIABLE};
use crate::world::{Wired, World};

const SEED: u64 = 0;
const MOST: u32 = 64;
const LIMIT: &str = "=output-limit=64";
const POSTED: [&str; 3] = [
    r#"{"model":"other","max_tokens":9000,"stream":true,"messages":["one"]}"#,
    r#"{"model":"other","max_tokens":9000,"stream":true,"messages":["one","and two"]}"#,
    r#"{"model":"other","max_tokens":9000,"stream":true,"messages":["one","and two","three"]}"#,
];
const HANDED: [&str; 3] = [
    r#"{"max_tokens":64,"messages":["one"],"anthropic_version":"bedrock-2023-05-31"}"#,
    r#"{"max_tokens":64,"messages":["one","and two"],"anthropic_version":"bedrock-2023-05-31"}"#,
    r#"{"max_tokens":64,"messages":["one","and two","three"],"anthropic_version":"bedrock-2023-05-31"}"#,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pair {
    first: usize,
    second: usize,
    shared: usize,
}

fn consecutive(bodies: &[Vec<u8>]) -> Vec<Pair> {
    let pair = |pair: &[Vec<u8>]| {
        let same = pair[0].iter().zip(&pair[1]).take_while(|(a, b)| a == b);
        Pair {
            first: pair[0].len(),
            second: pair[1].len(),
            shared: same.count(),
        }
    };
    bodies.windows(2).map(pair).collect()
}

#[test]
fn the_port_is_handed_the_shaped_bodies_and_the_figure_of_each_consecutive_pair_is_read_there() {
    let mut world = World::new(SEED, &["session".to_owned()]);
    let (model, rules) = (&world.policy.model, &world.policy.instructions);
    world.provider = Some(ProviderPolicy::new(model.clone(), rules.clone(), MOST));
    let stand_in = InMemoryModelAccess::new(SEED);
    let mut acts = Vec::new();
    for (draw, (posted, handed)) in (0..).zip(POSTED.into_iter().zip(HANDED)) {
        let id = CorrelationId::mint(Timestamp::from_millis(1), draw).expect("an id");
        let request = ProviderRequest {
            body: handed.as_bytes(),
            model: &world.policy.model,
            max_output: MOST,
        };
        acts.push(Act::PostBytes {
            body: posted.to_owned(),
            answer: stand_in.forward(id, &request).expect("an answer").output,
        });
    }
    acts.push(Act::Result(QUIET.to_owned()));
    acts.push(Act::End("end_turn".to_owned()));
    let sessions = Sessions::new("bodies", &acts);
    let mut words = sessions.words(world.tasks[0].1);
    words.insert(3, LIMIT.into());
    let launch = Launch::new(env!("CARGO_BIN_EXE_tod")).env(VARIABLE, "1");
    let mut wired = Wired::new(world, words.into_iter().fold(launch, Launch::arg));
    let did = wired.drive(|_, did| matches!(did, PassKind::Ended(_)));
    assert_eq!(did, PassKind::Ended(EndCause::Finished));

    let forwards = wired.world.ports.model_access().forwards();
    let bodies: Vec<Vec<u8>> = forwards.into_iter().map(|sent| sent.body).collect();
    assert_eq!(bodies, HANDED.map(|body| body.as_bytes().to_vec()));
    let pairs = consecutive(&bodies);
    for (at, pair) in pairs.iter().enumerate() {
        for (name, value) in [
            ("first", pair.first),
            ("second", pair.second),
            ("shared", pair.shared),
        ] {
            let name = format!("consecutive_bodies_{at}_{name}");
            println!(r#"tod-measure {{"measure": "{name}", "value": {value}}}"#);
        }
    }
    let pair = |first, second, shared| Pair {
        first,
        second,
        shared,
    };
    assert_eq!(pairs, [pair(77, 87, 34), pair(87, 95, 44)]);
    drop(wired);
    sessions.finish();
}
