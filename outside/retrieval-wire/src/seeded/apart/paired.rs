use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use super::super::pair::CAL;
use super::super::{Rng, lay};
use super::{Played, STEPS, WAIT};
use crate::apart::fanned::{Branch, Trunk};
use crate::apart::loose::Loose;
use crate::cases::{ALL, ANA, BEN};
use crate::consumer::{Config, Entry};
use crate::each::Each;
use crate::handed::{Asker, Tag, judge_parts};
use crate::host::Ports;
use crate::step::{Need, Verdict};
use crate::wire::Request;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Twin {
    pub who: &'static str,
    pub verdict: Verdict,
    pub record: Vec<Entry>,
    pub passed_over: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Round {
    pub steps: [Twin; 2],
    pub tags: BTreeSet<Tag>,
    pub one_binding: bool,
}

fn twin(who: &'static str, verdict: Verdict, record: &[Entry]) -> Twin {
    let ignored = |entry: &&Entry| matches!(entry, Entry::Ignored(_));
    Twin {
        who,
        verdict,
        passed_over: record.iter().filter(ignored).count(),
        record: record
            .iter()
            .filter(|entry| !ignored(entry))
            .copied()
            .collect(),
    }
}

fn need(rng: &mut Rng, tick: u64) -> Need {
    let mut need = lay::need(rng);
    need.wait *= tick;
    need.tries = 1;
    need
}

/// `walk_two` plays `STEPS` rounds; in each round the second step starts half a tick behind the first on the same trunk.
pub fn walk_two(
    trunk: &Arc<Trunk>,
    links: (&mut Loose<Branch>, &mut Loose<Branch>),
    config: &Config,
    ports: &Ports,
    played: &Played,
) -> Vec<Round> {
    let seed = played
        .seed
        .wrapping_mul(1_000_003)
        .wrapping_add(played.sequence);
    let mut rng = Rng::new(seed ^ 0x7770);
    let principals: &[&'static str] = match played.third {
        true => &[ANA, BEN, CAL],
        false => &[ANA, BEN],
    };
    let mut config = config.clone();
    config.bind_wait = WAIT * trunk.tick;
    let start = || match played.ids_on_bind {
        true => Each::with_ids_on_bind(config.clone(), ports.clone()),
        false => Each::new(config.clone(), ports.clone()),
    };
    let (mut ahead, mut behind) = (start(), start());
    let (first, second) = links;
    let mut rounds = Vec::new();
    for round in 0..STEPS {
        let (p, q) = (rng.pick(principals), rng.pick(principals));
        let (need_p, need_q) = (need(&mut rng, trunk.tick), need(&mut rng, trunk.tick));
        trunk.clear();
        first.inner.disarm();
        second.inner.disarm();
        let laid = trunk.lay(seed.wrapping_mul(64).wrapping_add(round + 33));
        if let Some(after) = laid.cancel {
            second.inner.cancel_in(after);
        }
        let (sent, made) = trunk.read(|provider| (provider.log.len(), provider.bindings()));
        let (from_p, from_q) = (ahead.record.len(), behind.record.len());
        let half = Duration::from_millis(trunk.tick / 2);
        let (verdict_p, verdict_q) = std::thread::scope(|scope| {
            let stepped = scope.spawn(|| ahead.step(first, p, &ALL, Some("s1"), &need_p));
            std::thread::sleep(half);
            let verdict_q = behind.step(second, q, &ALL, Some("s1"), &need_q);
            (stepped.join().unwrap_or(Verdict::Cancelled), verdict_q)
        });
        let asker = Asker {
            principal: q,
            config: &config,
        };
        let (tags, one_binding) = trunk.read(|provider| {
            let record = &behind.record;
            let handed = judge_parts(
                &asker,
                provider,
                record,
                Vec::new(),
                &need_q,
                &verdict_q,
                from_q,
                &[],
            );
            let under = |request: &Request| match request {
                Request::Find(find) => Some(find.binding),
                _ => None,
            };
            let under: Vec<_> = provider.log[sent..].iter().filter_map(under).collect();
            let one = under.len() > 1 && under.iter().all(|binding| *binding == under[0]);
            (handed.tags, one && provider.bindings() == made + 2)
        });
        rounds.push(Round {
            steps: [
                twin(p, verdict_p, &ahead.record[from_p..]),
                twin(q, verdict_q, &behind.record[from_q..]),
            ],
            tags,
            one_binding,
        });
    }
    trunk.clear();
    rounds
}
