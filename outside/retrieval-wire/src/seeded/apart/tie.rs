use std::collections::BTreeMap;
use std::time::Duration;

use super::super::Rng;
use super::{Form, world_of};
use crate::apart::control::Control;
use crate::apart::served::Served;
use crate::cases::{ALL, ANA, MAIL};
use crate::consumer::{Entry, Lacking};
use crate::each::Each;
use crate::gate::Gate;
use crate::host::Ports;
use crate::provider::Edit;
use crate::sides::Sides;
use crate::step::{Need, Verdict};
use crate::wire::{Key, Source};

pub const DENIED_AT: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Order {
    OffAhead,
    OffFirst,
    DenialFirst,
    OffBehind,
}

impl Order {
    pub fn name(self) -> &'static str {
        match self {
            Order::OffAhead => "the switch went off ahead of the denied Read's departure",
            Order::OffFirst => "the denied Read left and the consumer read the switch alone",
            Order::DenialFirst => "the consumer read the denial and then the switch",
            Order::OffBehind => "the switch went off behind the call's last return",
        }
    }
}

pub type Handed = Vec<(Source, Key)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Round {
    pub order: Order,
    pub handed: Handed,
    pub gaps: Vec<(Source, Lacking)>,
}

pub fn round(
    served: &Served,
    ports: &Ports,
    form: Form,
    after: Duration,
) -> std::io::Result<Round> {
    let (world, config) = world_of(Sides::FIRST, None, false);
    let mut link = served.link(ports.clock.clone(), world)?;
    let make = Control::Make {
        other_ids: false,
        lacks_for: None,
        third: false,
    };
    link.control(&make);
    link.control(&Control::DenyAt(DENIED_AT, MAIL.0));
    let deny = (DENIED_AT, Edit::Deny(MAIL));
    link.mirror.provider.controls.at_read.push(deny);
    let gate = Gate::of(&config, &ALL);
    let mut consumer = form.of(Each::with_ids_on_bind(config, ports.clone()), &gate);
    consumer.by.records.slack = 3 * served.tick / 4;
    let need = Need {
        query: "orion",
        sources: ALL.to_vec(),
        needed: Vec::new(),
        limit: 9,
        wait: 5 * served.tick,
        tries: 1,
    };
    let switch = gate.clone();
    let off = std::thread::spawn(move || {
        std::thread::sleep(after);
        switch.held().disabled = true;
    });
    let verdict = consumer.step(&mut link, ANA, &ALL, Some("s1"), &need);
    let _ = off.join();
    let gap = |entry: &Entry| match entry {
        Entry::Gap(lack) => Some((lack.source, lack.why)),
        _ => None,
    };
    let gaps: Vec<(Source, Lacking)> = consumer.record.iter().filter_map(gap).collect();
    let off = gaps.iter().any(|gap| gap.1 == Lacking::SwitchedOff);
    let denial = gaps.contains(&(MAIL, Lacking::Denied));
    let left = link.mirror.provider.reads() >= DENIED_AT as usize;
    let order = match (off, denial, left) {
        (false, _, _) => Order::OffBehind,
        (true, true, _) => Order::DenialFirst,
        (true, false, true) => Order::OffFirst,
        (true, false, false) => Order::OffAhead,
    };
    let items = match &verdict {
        Verdict::Go(evidence) => evidence.items.as_slice(),
        _ => &[],
    };
    Ok(Round {
        order,
        handed: items.iter().map(|item| (item.source, item.key)).collect(),
        gaps,
    })
}

pub type Tally = BTreeMap<Order, BTreeMap<Handed, u64>>;

pub fn rounds(
    served: &Served,
    ports: &Ports,
    form: Form,
    (count, seed): (u64, u64),
) -> std::io::Result<Tally> {
    let mut rng = Rng::new(seed ^ 0x71e5);
    let mut tally = Tally::new();
    for _ in 0..count {
        let micros = 4_000 * served.tick + rng.below(2_000 * served.tick);
        let round = round(served, ports, form, Duration::from_micros(micros))?;
        let handed = tally.entry(round.order).or_default();
        *handed.entry(round.handed).or_default() += 1;
    }
    Ok(tally)
}
