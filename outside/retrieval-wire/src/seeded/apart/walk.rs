use std::collections::BTreeSet;

use super::super::pair::CAL;
use super::super::{Rng, lay};
use super::extra::{Extra, lay_gate, lay_lease, weigh};
use super::{STEPS, Stage, WAIT, under_earlier};
use crate::cases::{ALL, ANA, BEN};
use crate::consumer::{Config, Entry};
use crate::each::Each;
use crate::gate::Gate;
use crate::handed::{Asker, Tag, judge_parts};
use crate::host::Ports;
use crate::step::{Need, Verdict};
use tod_kernel::KernelError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Out {
    pub who: &'static str,
    pub verdict: Verdict,
    pub record: Vec<Entry>,
    pub tags: BTreeSet<Tag>,
    pub under_earlier: bool,
    pub fired: [u64; 7],
    pub extra: Extra,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Form {
    #[default]
    TwoReads,
    OneRead,
    Companion,
    CompanionKeeps,
    Records,
    RecordsSkipReread,
    RecordsKeepAtMoved,
    RecordsFillToLimit,
    RecordsReadWhenLate,
    RecordsKeepAtOff,
    RecordsNoLastCheck,
    RecordsOverKernel,
    RecordsOverKernelSkipReread,
    RecordsOverKernelLeased,
    RecordsOverKernelUnleased,
    RecordsOverKernelLeasedLast,
}

impl Form {
    pub const ALL: [Form; 16] = [
        Form::TwoReads,
        Form::OneRead,
        Form::Companion,
        Form::CompanionKeeps,
        Form::Records,
        Form::RecordsSkipReread,
        Form::RecordsKeepAtMoved,
        Form::RecordsFillToLimit,
        Form::RecordsReadWhenLate,
        Form::RecordsKeepAtOff,
        Form::RecordsNoLastCheck,
        Form::RecordsOverKernel,
        Form::RecordsOverKernelSkipReread,
        Form::RecordsOverKernelLeased,
        Form::RecordsOverKernelUnleased,
        Form::RecordsOverKernelLeasedLast,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Form::TwoReads => "by rule, Reads two at a time",
            Form::OneRead => "by rule, one Read at a time",
            Form::Companion => "by the companion",
            Form::CompanionKeeps => {
                "by the companion, earlier items kept behind a denied Read and a cancel"
            }
            Form::Records => "by the records, over a gate, one deadline, the switch at each return",
            Form::RecordsSkipReread => "by the records, with the reread skipped",
            Form::RecordsKeepAtMoved => "by the records, items kept behind a failed check",
            Form::RecordsFillToLimit => "by the records, the fallback fills the limit's rest",
            Form::RecordsReadWhenLate => "by the records, Reads sent behind a late reply",
            Form::RecordsKeepAtOff => "by the records, memories kept behind the switch",
            Form::RecordsNoLastCheck => "by the records, with no check ahead of the result",
            Form::RecordsOverKernel => "by the records, over the gate of the kernel",
            Form::RecordsOverKernelSkipReread => {
                "by the records, over the gate of the kernel, with the reread skipped"
            }
            Form::RecordsOverKernelLeased => {
                "by the records, over the gate of the kernel, the lease judged at each return, with laid renewals and losses"
            }
            Form::RecordsOverKernelUnleased => {
                "by the records, over the gate of the kernel, no lease check, with laid renewals and losses"
            }
            Form::RecordsOverKernelLeasedLast => {
                "by the records, over the gate of the kernel, the lease judged at each return and ahead of the result, with laid renewals and losses"
            }
        }
    }

    pub fn over_kernel(self) -> bool {
        matches!(
            self,
            Form::RecordsOverKernel
                | Form::RecordsOverKernelSkipReread
                | Form::RecordsOverKernelLeased
                | Form::RecordsOverKernelUnleased
                | Form::RecordsOverKernelLeasedLast
        )
    }

    pub fn lays_lease(self) -> bool {
        matches!(
            self,
            Form::RecordsOverKernelLeased
                | Form::RecordsOverKernelUnleased
                | Form::RecordsOverKernelLeasedLast
        )
    }

    pub fn records(self) -> bool {
        !matches!(
            self,
            Form::TwoReads | Form::OneRead | Form::Companion | Form::CompanionKeeps
        )
    }

    pub fn gate(self, config: &Config, principals: &[&'static str]) -> Gate {
        match self {
            _ if self.over_kernel() => Gate::over_kernel(config, &ALL, principals),
            _ => Gate::of(config, &ALL),
        }
    }

    pub fn of(self, each: Each, gate: &Gate) -> Each {
        let records = |each: Each| each.by_the_records(gate.clone());
        match self {
            Form::TwoReads => each,
            Form::OneRead => each.one_read_at_a_time(),
            Form::Companion => each.by_the_companion(),
            Form::CompanionKeeps => each.by_the_companion().keeping_at_denied().keeping_at_off(),
            Form::Records => records(each),
            Form::RecordsSkipReread => records(each).skipping_the_reread(),
            Form::RecordsKeepAtMoved => records(each).keeping_at_moved(),
            Form::RecordsFillToLimit => records(each).filling_to_the_limit(),
            Form::RecordsReadWhenLate => records(each).reading_when_late(),
            Form::RecordsKeepAtOff => records(each).keeping_memories_at_off(),
            Form::RecordsNoLastCheck => records(each).with_no_last_check(),
            Form::RecordsOverKernel => records(each),
            Form::RecordsOverKernelSkipReread => records(each).skipping_the_reread(),
            Form::RecordsOverKernelLeased => records(each).checking_the_lease(),
            Form::RecordsOverKernelUnleased => records(each),
            Form::RecordsOverKernelLeasedLast => {
                records(each).checking_the_lease().checking_the_lease_last()
            }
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
    let gate = played.form.gate(&config, principals);
    let base = gate.held().clone();
    let records = played.form.records();
    let slack = stage.ticks(3) / 4;
    let start = |config: &Config| {
        let each = match played.ids_on_bind {
            true => Each::with_ids_on_bind(config.clone(), ports.clone()),
            false => Each::new(config.clone(), ports.clone()),
        };
        let mut each = played.form.of(each, &gate);
        each.by.records.slack = slack;
        each
    };
    let mut consumer = start(&config);
    let mut outs = Vec::new();
    for step in 0..STEPS {
        let (who, acts) = (rng.pick(principals), rng.pick(principals));
        let flight = rng.below(6);
        if rng.one_in(3) {
            consumer = start(&config);
        }
        gate.restore(&base);
        let brief = Need {
            query: "orion",
            sources: ALL.to_vec(),
            needed: Vec::new(),
            limit: 9,
            wait: match records {
                true => stage.ticks(1),
                false => stage.ticks(WAIT),
            },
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
        if records {
            gate.restore(&base);
            let other = principals.iter().find(|one| **one != who);
            lay_gate(&gate, step_seed(played, step), who, other.unwrap_or(&who));
            if played.form.lays_lease() {
                lay_lease(&gate, step_seed(played, step));
            }
            stage.lay_more(step_seed(played, step));
        }
        let from = consumer.record.len();
        let before = consumer.by.fired;
        let met = consumer.by.records.met;
        let (sent, made) = (stage.provider().log.len(), stage.provider().bindings());
        let cost = gate.cost();
        let verdict = consumer.step(stage, who, &ALL, Some("s1"), &need);
        let spent = gate.cost().since(&cost);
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
        let weighed = (&consumer.by.records, met);
        let mut extra = weigh(
            records.then_some(&gate),
            &asker,
            provider,
            &need,
            &verdict,
            weighed,
        );
        extra.spent = spent;
        extra.failed = u64::from(consumer.by.records.error.is_some());
        let ended = matches!(
            consumer.by.records.error,
            Some(KernelError::LeaseLost | KernelError::TaskCancelled)
        );
        extra.answered = u64::from(ended);
        extra.requests = (provider.log.len() - sent) as u64;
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
            extra,
        });
    }
    outs
}
