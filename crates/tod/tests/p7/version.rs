use serde_json::Value;
use tod::triage::envelope::{Typed, decode};
use tod::triage::inputs::ENVELOPE_MAX;
use tod::triage::route::{Routed, Sorted, Source, sort};
use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind, OperationState, TaskId, TaskState, WaitState};
use tod_sim::eval::case::{Pinned, Verdict};
use tod_sim::eval::version::{Condition, Design, Version};

use crate::hosting::Script;
use crate::world::World;

pub const BODY: [u8; 100] = [b'b'; 100];

pub struct Agent {
    pub world: u64,
}

pub struct Played {
    pub world: World,
    first: Option<TaskId>,
}

impl Agent {
    pub fn play(&self, pinned: &Pinned) -> Played {
        let (mut world, inputs) = (World::new(self.world), pinned.inputs());
        for (at, input) in inputs.iter().enumerate().skip(1) {
            play_input(&mut world, at, input);
        }
        let first = play_input(&mut world, 0, &inputs[0]);
        Played { world, first }
    }
}

fn admits_a_replay(build: &str) -> bool {
    let named = |byte: u8| byte.is_ascii_alphanumeric() || b"._-".contains(&byte);
    build.starts_with(|first: char| first.is_ascii_alphanumeric()) && build.bytes().all(named)
}

pub fn play_input(world: &mut World, at: usize, input: &[u8]) -> Option<TaskId> {
    let within = u64::try_from(input.len()).is_ok_and(|length| length <= ENVELOPE_MAX);
    let sorted = if within { sort(input) } else { Sorted::Held };
    let (source, subjects) = match sorted {
        Sorted::Bundle(finding) => (Source::Triage, vec![finding]),
        Sorted::Empty => (Source::Triage, Vec::new()),
        Sorted::Held => (Source::Held, Vec::new()),
    };
    let key = DeliveryKey::new(&format!("input-{at}")).expect("a key");
    let kind = EventKind::new("eval.input").expect("a kind");
    let arrival = Arrival::new(key.clone(), kind, subjects, input.to_vec());
    let script = Script {
        bodies: vec![BODY.to_vec()],
        document: r#"{"act":"new"}"#.into(),
    };
    if matches!(decode(input), Typed::Bundle { artifacts, .. } if !artifacts.is_empty()) {
        world.host_replays(&script, None);
    } else {
        world.host(Some(script.clone()));
    }
    world.push(Routed { source, arrival });
    world.step_to_idle();
    if source == Source::Held {
        return None;
    }
    let event = world.event(&world.triage, &key).expect("a stored event");
    let task = event.task.expect("a bound event");
    let mut waits = world.waits(task).into_iter().map(|(wait, _)| wait);
    if let Some(wait) = waits.find(|wait| wait.state == WaitState::Open) {
        world.finish(wait.correlation_id, "exited 1");
    } else if world.task(task).map(|row| row.state) != Some(TaskState::Done) {
        let refused =
            matches!(decode(input), Typed::Bundle { build, .. } if !admits_a_replay(&build));
        assert!(refused, "input {at}: a run ended with no step and no wait");
        let leased = world.past_the_lease(task);
        assert!(leased, "a run whose replay was refused leaves its lease");
        world.host(Some(script));
    }
    world.step_to_idle();
    let ended = world.task(task).map(|row| row.state);
    assert_eq!(ended, Some(TaskState::Done), "the task of input {at}");
    Some(task)
}

impl Played {
    pub fn word(&self) -> Option<Verdict> {
        let first = self.first?;
        let mut own = self.world.operations();
        own.retain(|row| row.task == first);
        let [judgment] = &own[..] else {
            panic!("one judgment of the first input's task: {own:?}")
        };
        assert_eq!(judgment.state, OperationState::Confirmed);
        let blobs = self.world.ports().blob_store;
        let stored = blobs.get(judgment.compartment, &judgment.payload_hash);
        let payload = stored
            .expect("a store that answers")
            .expect("a stored payload");
        let payload: Value = serde_json::from_slice(&payload).expect("a JSON payload");
        let mut words = [Verdict::New, Verdict::Repeat, Verdict::Quiet].into_iter();
        let word = words.find(|word| payload["verdict"] == word.word());
        Some(word.unwrap_or_else(|| panic!("no word of the contract: {payload}")))
    }
}

impl Version for Agent {
    fn design(&self) -> Design {
        Design {
            rule: Some("triage-scripted".into()),
            ..Design::default()
        }
    }

    fn attempt(&self, pinned: &Pinned, _: &Condition) -> Option<Verdict> {
        self.play(pinned).word()
    }
}
