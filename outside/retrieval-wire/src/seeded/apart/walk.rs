use std::collections::BTreeSet;

use super::super::pair::CAL;
use super::super::{Rng, lay};
use super::{STEPS, Stage, WAIT, under_earlier};
use crate::cases::{ALL, ANA, BEN};
use crate::consumer::{Config, Entry};
use crate::each::Each;
use crate::handed::{Asker, Tag, judge_parts};
use crate::host::Ports;
use crate::step::{Need, Verdict};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Out {
    pub who: &'static str,
    pub verdict: Verdict,
    pub record: Vec<Entry>,
    pub tags: BTreeSet<Tag>,
    pub under_earlier: bool,
    pub fired: [u64; 7],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Form {
    #[default]
    TwoReads,
    OneRead,
    Companion,
    CompanionKeeps,
}

impl Form {
    pub const ALL: [Form; 4] = [
        Form::TwoReads,
        Form::OneRead,
        Form::Companion,
        Form::CompanionKeeps,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Form::TwoReads => "by rule, Reads two at a time",
            Form::OneRead => "by rule, one Read at a time",
            Form::Companion => "by the companion",
            Form::CompanionKeeps => {
                "by the companion, earlier items kept behind a denied Read and a cancel"
            }
        }
    }

    fn of(self, each: Each) -> Each {
        match self {
            Form::TwoReads => each,
            Form::OneRead => each.one_read_at_a_time(),
            Form::Companion => each.by_the_companion(),
            Form::CompanionKeeps => each.by_the_companion().keeping_at_denied().keeping_at_off(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Played {
    pub seed: u64,
    pub sequence: u64,
    pub third: bool,
    pub ids_on_bind: bool,
    pub form: Form,
}

fn step_seed(played: &Played, step: u64) -> u64 {
    let sequence = played
        .seed
        .wrapping_mul(1_000_003)
        .wrapping_add(played.sequence);
    sequence.wrapping_mul(64).wrapping_add(step + 1)
}

/// `walk` plays one sequence of `STEPS` steps; `at_step` runs after each judged step and before its controls are cleared.
pub fn walk<S: Stage>(
    stage: &mut S,
    config: &Config,
    ports: &Ports,
    played: &Played,
    mut at_step: impl FnMut(&mut S, u64),
) -> Vec<Out> {
    let mut rng = Rng::new(
        played
            .seed
            .wrapping_mul(1_000_003)
            .wrapping_add(played.sequence),
    );
    let principals: &[&'static str] = match played.third {
        true => &[ANA, BEN, CAL],
        false => &[ANA, BEN],
    };
    let mut config = config.clone();
    config.bind_wait = stage.ticks(WAIT);
    let start = |config: &Config| {
        played.form.of(match played.ids_on_bind {
            true => Each::with_ids_on_bind(config.clone(), ports.clone()),
            false => Each::new(config.clone(), ports.clone()),
        })
    };
    let mut consumer = start(&config);
    let mut outs = Vec::new();
    for step in 0..STEPS {
        let (who, acts) = (rng.pick(principals), rng.pick(principals));
        let flight = rng.below(6);
        if rng.one_in(3) {
            consumer = start(&config);
        }
        let brief = Need {
            query: "orion",
            sources: ALL.to_vec(),
            needed: Vec::new(),
            limit: 9,
            wait: stage.ticks(WAIT),
            tries: 1,
        };
        if flight == 1 {
            stage.delays(&[WAIT + 1]);
            consumer.step(stage, acts, &ALL, Some("s1"), &brief);
        }
        if flight == 2 {
            stage.delays(&[0, WAIT + 1]);
            consumer.step(stage, acts, &ALL, Some("s1"), &brief);
        }
        if flight == 3 {
            stage.delays(&[0, 3]);
            stage.cancel_in(2);
            consumer.step(stage, acts, &ALL, Some("s1"), &brief);
        }
        stage.clear();
        let mut need = lay::need(&mut rng);
        need.wait = stage.ticks(need.wait);
        stage.lay(step_seed(played, step));
        let from = consumer.record.len();
        let before = consumer.by.fired;
        let (sent, made) = (stage.provider().log.len(), stage.provider().bindings());
        let verdict = consumer.step(stage, who, &ALL, Some("s1"), &need);
        let fired = std::array::from_fn(|at| consumer.by.fired[at] - before[at]);
        let asker = Asker {
            principal: who,
            config: &config,
        };
        let (provider, record) = (stage.provider(), &consumer.record);
        let handed = judge_parts(
            &asker,
            provider,
            record,
            Vec::new(),
            &need,
            &verdict,
            from,
            &[],
        );
        let under_earlier = under_earlier(provider, sent, made);
        at_step(stage, step);
        stage.clear();
        let passed = |entry: &&Entry| !matches!(entry, Entry::Ignored(_));
        outs.push(Out {
            who,
            verdict,
            record: record[from..].iter().filter(passed).copied().collect(),
            tags: handed.tags,
            under_earlier,
            fired,
        });
    }
    outs
}
