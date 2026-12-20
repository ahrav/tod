use crate::cases::{ALL, ANA, NOTES, config, need};
use crate::consumer::Store;
use crate::handed::{Asker, Handed, judge_parts};
use crate::host::{ClockKind, DrawKind, under};
use crate::plays::Plays;
use crate::scenes::{Player, world};
use crate::sides::Sides;
use crate::wire::{OWN, Request, RequestId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inside {
    pub handed: Handed,
    pub twice: usize,
    pub rejected: usize,
}

pub fn inside<C: Plays>(ports: (ClockKind, DrawKind), sides: Sides, player: Player) -> Inside {
    played::<C>(ports, sides, player, false, false)
}

pub fn cancelled<C: Plays>(ports: (ClockKind, DrawKind), sides: Sides, player: Player) -> Inside {
    played::<C>(ports, sides, player, true, false)
}

pub fn per_call<C: Plays>(
    ports: (ClockKind, DrawKind),
    sides: Sides,
    player: Player,
    cancels: bool,
) -> Inside {
    played::<C>(ports, sides, player, cancels, true)
}

fn played<C: Plays>(
    ports: (ClockKind, DrawKind),
    sides: Sides,
    player: Player,
    cancels: bool,
    binds_between: bool,
) -> Inside {
    under(ports.0, ports.1, || {
        let mut world = world(sides, |_| {});
        let mut config = config(&[]);
        let own = |(slot, doc): (
            &(crate::wire::Source, crate::wire::Key),
            &crate::provider::Doc,
        )| { (slot.0 == OWN).then(|| (slot.1, doc.text.clone())) };
        config.own_store = world.provider.docs.iter().filter_map(own).collect();
        let mut consumer = C::start(config.clone(), player, Store::default());
        consumer.bind(&mut world, ANA, &ALL, Some("s1"));
        if cancels {
            world.cancel_at = Some(world.now);
        } else {
            world.provider.controls.delay = 6;
        }
        consumer.find(&mut world, "orion", &ALL, 9, 5);
        world.provider.controls.delay = 0;
        if binds_between {
            consumer.bind(&mut world, ANA, &ALL, Some("s1"));
        }
        world.provider.controls.delay = if cancels { 0 } else { 3 };
        let asker = Asker {
            principal: ANA,
            config: &config,
        };
        let need = need("holiday", &[NOTES], 1);
        let from = consumer.record().len();
        let verdict = consumer.gather(&mut world, &need);
        let (record, kept) = (consumer.record(), consumer.kept_keys());
        let provider = &world.provider;
        let handed = judge_parts(&asker, provider, record, kept, &need, &verdict, from, &[]);
        let id = |request: &Request| match request {
            Request::Find(find) => Some(find.id),
            Request::Read(read) => Some(read.id),
            Request::Bind(_) => None,
        };
        let mut ids: Vec<RequestId> = world.provider.log.iter().filter_map(id).collect();
        let sent = ids.len();
        ids.sort_unstable();
        ids.dedup();
        let rejected =
            |entry: &&crate::consumer::Entry| matches!(entry, crate::consumer::Entry::Rejected(_));
        Inside {
            handed,
            twice: sent - ids.len(),
            rejected: consumer.record().iter().filter(rejected).count(),
        }
    })
}
