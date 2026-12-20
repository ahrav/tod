//! `hands` creates two kernels backed by the store that `set` uses for the gate.

use std::sync::Arc;

use tod_core::ports::record_store::RecordStore;
use tod_core::records::TaskId;
use tod_core::verbs::Lease;
use tod_kernel::Kernel;

use crate::cases::{ALL, ANA, BEN};
use crate::each::Each;
use crate::gate::shelf::{Store, StoreClock};
use crate::gate::{Change, Gate};
use crate::host::Ports;
use crate::seeded::apart::world_of;
use crate::sides::Sides;
use crate::step::Need;
use crate::wire::{Key, OWN};
use crate::world::World;

/// `Lay::ruled` enables two additional lease checks: before Bind and before returning the result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lay {
    pub kept: usize,
    pub home: bool,
    pub down: bool,
    pub ruled: bool,
    pub fresh: bool,
    pub pause_micros: u64,
}

pub struct Set {
    pub world: World,
    pub gate: Gate,
    pub consumer: Each,
    pub need: Need,
}

fn key(number: usize) -> Key {
    Key(Box::leak(format!("c{number:02}").into_boxed_str()))
}

pub fn set(lay: Lay, on: &Store, ports: &Ports) -> Set {
    let (mut world, config) = world_of(Sides::FIRST, None, false);
    let gate = Gate::over_kernel_on(&config, &ALL, &[ANA, BEN], on).stamped();
    let mut base = gate.held().clone();
    if lay.kept == 1 {
        base.claims.remove(&Key("o2"));
    }
    for number in 0..lay.kept.saturating_sub(2) {
        base.apply(Change::Add(key(number), ANA));
    }
    let own: Vec<Key> = base.claims.keys().copied().collect();
    for key in own.into_iter().filter(|key| lay.home && *key != Key("o3")) {
        base.homes.insert(key, ANA);
    }
    (base.fresh_at_fence, base.pause_micros) = (lay.fresh, lay.pause_micros);
    gate.restore(&base);
    if lay.down {
        world.provider.controls.down.insert(OWN);
    }
    let consumer = Each::with_ids_on_bind(config, ports.clone())
        .by_the_records(gate.clone())
        .checking_the_lease();
    let consumer = match lay.ruled {
        true => consumer
            .checking_the_lease_ahead_of_the_bind()
            .checking_the_lease_last(),
        false => consumer,
    };
    let need = Need {
        query: "orion",
        sources: ALL.to_vec(),
        needed: Vec::new(),
        limit: 9,
        wait: 5,
        tries: 1,
    };
    Set {
        world,
        gate,
        consumer,
        need,
    }
}

pub struct Hands {
    pub holder: Kernel,
    pub peer: Kernel,
    pub lease: Lease,
    pub task: TaskId,
    pub clock: StoreClock,
    pub store: Arc<dyn RecordStore>,
}

pub fn hands(gate: &Gate) -> Hands {
    let backed = gate.backed().expect("a gate over the kernel");
    let world = backed.world();
    let lease = world.leases[ANA].clone();
    Hands {
        holder: Kernel::new(world.shelf.ports(), world.kernel_worker()),
        peer: Kernel::new(world.shelf.ports(), world.peer_worker()),
        task: lease.task,
        lease,
        clock: world.shelf.clock(),
        store: world.shelf.open(),
    }
}
