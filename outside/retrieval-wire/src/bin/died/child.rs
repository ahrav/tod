//! The caller hands its result to `died` through standard output.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use retrieval_wire::cases::{ALL, ANA};
use retrieval_wire::gate::shelf::Store;
use retrieval_wire::host::{BASE, Ports};
use retrieval_wire::live::{Hands, Lay, Set, hands, set};
use retrieval_wire::step::Verdict;
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::records::{Task, Timestamp, WorkerId};
use tod_core::verbs::Lease;
use tod_kernel::{Kernel, KernelError};

pub fn ports() -> Ports {
    Ports {
        clock: Arc::new(InMemoryClock::ticking(Timestamp::from_millis(BASE))),
        entropy: Arc::new(InMemoryEntropy::new(7)),
    }
}

pub fn lay(kept: usize, home: bool, pause_micros: u64) -> Lay {
    Lay {
        kept,
        home,
        down: false,
        ruled: true,
        fresh: true,
        pause_micros,
    }
}

fn played(made: &mut Set) -> String {
    let verdict = made
        .consumer
        .step(&mut made.world, ANA, &ALL, Some("s1"), &made.need);
    let error = made.consumer.by.records.error.clone();
    let error = error.map_or("none".to_owned(), |error| format!("{error:?}"));
    let (kind, items) = match verdict {
        Verdict::Go(evidence) => ("go", evidence.items),
        Verdict::Stop(_) => ("stop", Vec::new()),
        Verdict::Cancelled => ("cancelled", Vec::new()),
    };
    let mut text = format!("result\t{kind}\t{}\t{error}\n", items.len());
    for item in &items {
        let (source, key, revision) = (item.source.0, item.key.0, item.revision.0);
        text.push_str(&format!(
            "item\t{source}\t{key}\t{revision}\t{}\n",
            item.content
        ));
    }
    text.push_str("end\n");
    text
}

/// `result` marks call completion; `handed` marks a successful flush of the full result to standard output.
pub fn caller(dir: PathBuf, lay: Lay, halt: Option<String>) {
    let mut made = set(lay, &Store::Kept(dir), &ports());
    let late = std::env::var_os("DIED_LATE").is_some();
    made.gate.trail_in_order(halt, late);
    made.gate.mark("start");
    let text = played(&mut made);
    made.gate.mark("result");
    let mut out = std::io::stdout().lock();
    let wrote = out.write_all(text.as_bytes()).and_then(|()| out.flush());
    wrote.expect("the pipe takes the result");
    made.gate.mark("handed");
    made.gate.pay();
}

fn facts(row: &Task, caller: WorkerId, second: WorkerId) -> String {
    let holder = match row.lease_holder {
        Some(holder) if holder == caller => "the caller",
        Some(holder) if holder == second => "the second worker",
        Some(_) => "another worker",
        None => "no worker",
    };
    format!(
        "{}\t{}\t{:?}\t{holder}\t{}\t{}\t{}",
        row.exposed,
        row.read_private,
        row.state,
        row.fencing_token.get(),
        row.lease_expires_at.map_or(0, |at| at.as_millis()),
        row.grants_since_step
    )
}

fn answer(made: &Result<Lease, KernelError>) -> String {
    match made {
        Ok(lease) => format!("granted token {}", lease.token.get()),
        Err(error) => format!("{error:?}"),
    }
}

fn row_of(made: &Set) -> Task {
    let backed = made.gate.backed().expect("a gate over the kernel");
    backed.world().task_row(ANA).0
}

/// In the `found` record, `-` marks an expiry probe skipped because the initial `claim` succeeded. The further-grant count caps at 20; a 21st success puts `granted 20 times` in the refusal field.
pub fn next(dir: PathBuf, lay: Lay, same: bool) {
    let mut made = set(lay, &Store::Kept(dir), &ports());
    let Hands {
        holder,
        peer,
        task,
        clock,
        store,
        ..
    } = hands(&made.gate);
    let (caller, second) = {
        let backed = made.gate.backed().expect("a gate over the kernel");
        let world = backed.world();
        (world.kernel_worker(), world.peer_worker())
    };
    let now = || store.now().map_or(0, |now| now.as_millis());
    let kernel = if same { holder } else { peer };
    let found = row_of(&made);
    let mut cells = vec!["found".to_owned(), facts(&found, caller, second)];
    let inside = kernel.claim(task);
    cells.push(answer(&inside));
    let expiry = found.lease_expires_at.map_or(0, |at| at.as_millis());
    let granted = match inside {
        Ok(lease) => {
            cells.extend(["-".to_owned(), "-".to_owned()]);
            Some(lease)
        }
        Err(_) => {
            clock.advance(expiry.saturating_sub(now()));
            cells.push(answer(&kernel.claim(task)));
            clock.advance(1);
            let behind = kernel.claim(task);
            cells.push(answer(&behind));
            behind.ok()
        }
    };
    cells.push(facts(&row_of(&made), caller, second));
    if let Some(lease) = granted {
        let backed = made.gate.backed().expect("a gate over the kernel");
        let mut world = backed.world();
        world.leases.insert(ANA, lease);
        if !same {
            let ports = world.shelf.ports_over(world.store.clone());
            world.kernel = Kernel::new(ports, second);
        }
    }
    let text = played(&mut made);
    let first = text.lines().next().unwrap_or_default();
    cells.push(first.strip_prefix("result\t").unwrap_or(first).to_owned());
    cells.push(facts(&row_of(&made), caller, second));
    let mut grants = 0;
    let refusal = loop {
        let expiry = row_of(&made)
            .lease_expires_at
            .map_or(0, |at| at.as_millis());
        clock.advance((expiry + 1).saturating_sub(now()));
        match kernel.claim(task) {
            Ok(_) if grants < 20 => grants += 1,
            Ok(_) => break "granted 20 times".to_owned(),
            Err(error) => break format!("{error:?}"),
        }
    };
    cells.extend([grants.to_string(), refusal]);
    cells.push(row_of(&made).grants_since_step.to_string());
    println!("{}", cells.join("\t"));
}

fn wall_millis() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| {
        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
    })
}

/// `next_by_the_wall` moves the store's clock with the system's clock from the time in the directory's epoch file, calls `claim` every 5 ms and prints one line `found`: the row, the count of `LeaseHeld` answers, the lease's expiry, the store's time at the grant, the real milliseconds since the epoch file and the row behind the grant.
pub fn next_by_the_wall(dir: PathBuf, lay: Lay) {
    let epoch = std::fs::read_to_string(dir.join(crate::play::EPOCH)).unwrap_or_default();
    let epoch: u64 = epoch.trim().parse().unwrap_or_else(|_| wall_millis());
    let made = set(lay, &Store::Kept(dir), &ports());
    let Hands {
        peer,
        task,
        clock,
        store,
        ..
    } = hands(&made.gate);
    let (caller, second) = {
        let backed = made.gate.backed().expect("a gate over the kernel");
        let world = backed.world();
        (world.kernel_worker(), world.peer_worker())
    };
    let mut moved = 0;
    let mut follow = || {
        let since = wall_millis().saturating_sub(epoch);
        clock.advance(since.saturating_sub(moved));
        moved = moved.max(since);
        since
    };
    let found = row_of(&made);
    let expiry = found.lease_expires_at.map_or(0, |at| at.as_millis());
    let mut held = 0_u64;
    let (answer, since) = loop {
        let since = follow();
        match peer.claim(task) {
            Err(KernelError::LeaseHeld) => held += 1,
            other => break (answer(&other), since),
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let now = store.now().map_or(0, |now| now.as_millis());
    println!(
        "found\t{}\t{held}\t{expiry}\t{answer}\t{now}\t{since}\t{}",
        facts(&found, caller, second),
        facts(&row_of(&made), caller, second)
    );
}
