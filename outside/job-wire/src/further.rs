use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::compute::{Instance, LiveInstance};
use tod_core::ports::sandbox::{Presence, ResourceHandle, Submitted};
use tod_core::records::{CorrelationId, Timestamp};

use crate::rig::{Event, Subject, owner};

/// `Uses` identifies which controls a case requires beyond `Compute` and `Sandbox`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Uses {
    Traits,
    End,
    Reach,
    Clock,
    Output,
    Fault,
}

pub type Case = fn(&Subject) -> bool;

pub const CASES: [(&str, Uses, Case); 11] = [
    ("resources are live with no job", Uses::Traits, resources),
    ("held lists each owner's instances", Uses::Traits, listing),
    ("a repeat is judged first", Uses::End, repeats),
    ("a refusal leaves the id free", Uses::End, refusals),
    ("reach is judged first", Uses::Reach, reach),
    ("the clock ends an instance", Uses::Clock, clock),
    ("a log reads the stored bytes", Uses::Output, output),
    (
        "a failed submit says what it knows",
        Uses::Fault,
        lost_submit,
    ),
    (
        "a lost provision is found through held",
        Uses::Fault,
        lost_provision,
    ),
    ("a probe with no answer is unknown", Uses::Fault, lost_probe),
    ("a failed held read is an error", Uses::Fault, failed_held),
];

const V1: &[u8] = b"\x01run";
const NEVER: u64 = u64::MAX;

fn kind<T>(answer: Result<T, PortError>) -> Result<T, PortErrorKind> {
    answer.map_err(|error| error.kind())
}

fn job(draw: u128) -> CorrelationId {
    CorrelationId::mint(Timestamp::from_millis(9), draw).expect("a time inside the id range")
}

fn provision(subject: &Subject, draw: u128, until: u64) -> Instance {
    let until = Timestamp::from_millis(until);
    let provision = subject.compute.provision(owner(draw), until);
    provision.expect("provision answers")
}

fn live(instance: Instance, until: u64) -> LiveInstance {
    LiveInstance {
        instance,
        until: Timestamp::from_millis(until),
    }
}

fn submit(
    subject: &Subject,
    on: Instance,
    id: u128,
    command: &[u8],
) -> Result<Submitted, PortErrorKind> {
    kind(subject.sandbox.submit(on, job(id), command))
}

fn probe_job(subject: &Subject, id: u128) -> Presence {
    subject.sandbox.probe(ResourceHandle::Job(job(id)))
}

fn rooms(subject: &Subject, instance: Instance) -> [Presence; 2] {
    let handles = [
        ResourceHandle::Workspace(instance),
        ResourceHandle::Cache(instance),
    ];
    handles.map(|handle| subject.sandbox.probe(handle))
}

fn resources(subject: &Subject) -> bool {
    let never = Instance::new(NEVER);
    assert_eq!(rooms(subject, never), [Presence::Gone; 2], "never issued");
    let instance = provision(subject, 1, 60_000);
    let rule = "the workspace and the cache of a live instance with no job are live";
    assert_eq!(rooms(subject, instance), [Presence::Live; 2], "{rule}");
    let refused = Err(PortErrorKind::Refused);
    assert_eq!(
        submit(subject, never, 1, V1),
        refused,
        "a never-issued instance"
    );
    assert_eq!(
        probe_job(subject, 1),
        Presence::Gone,
        "a refused submit accepts no job"
    );
    true
}

fn listing(subject: &Subject) -> bool {
    let first = provision(subject, 1, 90_250);
    let second = provision(subject, 1, 40_500);
    let other = provision(subject, 2, 50_125);
    let mut own = vec![live(first, 90_250), live(second, 40_500)];
    own.sort_by_key(|held| held.instance);
    let rule = "held lists each instance of the owner with its own limit, in handle order";
    assert_eq!(subject.compute.held(owner(1)), Ok(own), "{rule}");
    assert_eq!(
        subject.compute.held(owner(2)),
        Ok(vec![live(other, 50_125)]),
        "{rule}"
    );
    assert_eq!(subject.compute.held(owner(3)), Ok(vec![]), "{rule}");
    true
}

fn repeats(subject: &Subject) -> bool {
    let (first, second) = (provision(subject, 1, 60_000), provision(subject, 1, 60_000));
    let (new, repeat) = (Ok(Submitted::New), Ok(Submitted::Duplicate));
    assert_eq!(
        submit(subject, first, 1, V1),
        new,
        "a version 1 command is accepted"
    );
    for command in [&b""[..], &[0], &[2, 1]] {
        let rule = "a repeat answers Duplicate before its command is judged";
        assert_eq!(submit(subject, first, 1, command), repeat, "{rule}");
    }
    let rule = "the key is the correlation id alone, across instances";
    assert_eq!(submit(subject, second, 1, V1), repeat, "{rule}");
    assert_eq!(
        submit(subject, Instance::new(NEVER), 1, V1),
        repeat,
        "{rule}"
    );
    subject.controls.end(first);
    assert_eq!(
        probe_job(subject, 1),
        Presence::Gone,
        "the job of an ended instance"
    );
    let rule = "a repeat answers Duplicate after the job's instance ended, on any instance";
    assert_eq!(submit(subject, second, 1, V1), repeat, "{rule}");
    assert_eq!(submit(subject, first, 1, b""), repeat, "{rule}");
    assert_eq!(
        probe_job(subject, 1),
        Presence::Gone,
        "a repeat moves no job"
    );
    true
}

fn refusals(subject: &Subject) -> bool {
    let (lost, kept) = (provision(subject, 1, 60_000), provision(subject, 1, 60_000));
    subject.controls.end(lost);
    let rule = "an ended instance leaves held";
    assert_eq!(
        subject.compute.held(owner(1)),
        Ok(vec![live(kept, 60_000)]),
        "{rule}"
    );
    let refused = Err(PortErrorKind::Refused);
    let calls = [
        (kept, &b""[..]),
        (kept, &[2, 1][..]),
        (Instance::new(NEVER), V1),
        (Instance::new(0), V1),
        (lost, V1),
    ];
    for (on, command) in calls {
        let rule = "an empty command, another version, a never-issued and an ended instance";
        assert_eq!(submit(subject, on, 2, command), refused, "{rule}");
        assert_eq!(
            probe_job(subject, 2),
            Presence::Gone,
            "a refused submit accepts no job"
        );
    }
    let rule = "a refused submit takes no id";
    assert_eq!(submit(subject, kept, 2, V1), Ok(Submitted::New), "{rule}");
    assert_eq!(probe_job(subject, 2), Presence::Live, "{rule}");
    true
}

fn reach(subject: &Subject) -> bool {
    let (lost, kept) = (provision(subject, 1, 60_000), provision(subject, 1, 60_000));
    assert_eq!(submit(subject, kept, 3, V1), Ok(Submitted::New), "accepted");
    subject.controls.end(lost);
    subject.controls.cut(true);
    let unavailable = Err(PortErrorKind::Unavailable);
    for (on, id, command) in [(lost, 4, V1), (kept, 4, &b""[..]), (kept, 3, V1)] {
        let rule = "a submit out of reach is unavailable before it is refused or a duplicate";
        assert_eq!(submit(subject, on, id, command), unavailable, "{rule}");
    }
    for (id, from) in [(3, 99), (4, 0)] {
        let read = kind(subject.sandbox.log(job(id), from, 1)).err();
        let rule = "a log read out of reach is unavailable first";
        assert_eq!(read, Some(PortErrorKind::Unavailable), "{rule}");
    }
    subject.controls.cut(false);
    assert_eq!(
        probe_job(subject, 4),
        Presence::Gone,
        "nothing was accepted"
    );
    true
}

fn clock(subject: &Subject) -> bool {
    let short = provision(subject, 1, 30_000);
    let long = provision(subject, 1, 60_000);
    assert_eq!(
        submit(subject, short, 5, V1),
        Ok(Submitted::New),
        "accepted"
    );
    subject.controls.set_clock(29_999);
    let both = vec![live(short, 30_000), live(long, 60_000)];
    let rule = "an instance stands in held one millisecond before its limit";
    assert_eq!(subject.compute.held(owner(1)), Ok(both), "{rule}");
    assert_eq!(probe_job(subject, 5), Presence::Live, "{rule}");
    subject.controls.set_clock(30_000);
    let rule = "the backend ends an instance once its clock reaches the limit";
    assert_eq!(
        subject.compute.held(owner(1)),
        Ok(vec![live(long, 60_000)]),
        "{rule}"
    );
    assert_eq!(probe_job(subject, 5), Presence::Gone, "{rule}");
    assert_eq!(rooms(subject, short), [Presence::Gone; 2], "{rule}");
    let refused = Err(PortErrorKind::Refused);
    assert_eq!(submit(subject, short, 6, V1), refused, "{rule}");
    let read = kind(subject.sandbox.log(job(5), 0, 1)).err();
    let rule = "the log of a job of an ended instance is refused";
    assert_eq!(read, Some(PortErrorKind::Refused), "{rule}");
    assert_eq!(
        subject.compute.release(short),
        Ok(()),
        "a late release answers Ok"
    );
    assert_eq!(
        rooms(subject, long),
        [Presence::Live; 2],
        "a late release ends no other"
    );
    let next = provision(subject, 1, 60_000);
    assert!(
        next != short && next != long,
        "an ended handle is never issued again"
    );
    true
}

fn collect(subject: &Subject, id: u128, from: u64, max: usize) -> Vec<u8> {
    let (mut bytes, mut at) = (Vec::new(), from);
    loop {
        let log = subject
            .sandbox
            .log(job(id), at, max)
            .expect("the log reads");
        assert!(log.bytes.len() <= max, "a read returns at most max bytes");
        let rule = "next is from plus the count of the bytes returned";
        assert_eq!(log.next, at + log.bytes.len() as u64, "{rule}");
        if log.bytes.is_empty() {
            return bytes;
        }
        at = log.next;
        bytes.extend(log.bytes);
    }
}

fn output(subject: &Subject) -> bool {
    let instance = provision(subject, 1, 60_000);
    assert_eq!(
        submit(subject, instance, 7, V1),
        Ok(Submitted::New),
        "accepted"
    );
    let read = |from, max| {
        let log = kind(subject.sandbox.log(job(7), from, max));
        log.map(|log| (log.bytes, log.next))
    };
    let refused = Err(PortErrorKind::Refused);
    assert_eq!(read(0, 16), Ok((vec![], 0)), "a job with no output");
    assert!(subject.controls.append(job(7), b"ab"), "the job is held");
    assert_eq!(read(0, 1), Ok((b"a".to_vec(), 1)), "one byte of two");
    assert!(
        subject.controls.append(job(7), b"c\xff\0"),
        "the job is held"
    );
    let rule = "a log keeps its bytes as they are, in order";
    assert_eq!(collect(subject, 7, 0, usize::MAX), b"abc\xff\0", "{rule}");
    assert_eq!(
        read(2, 1),
        Ok((b"c".to_vec(), 3)),
        "max counts bytes from the offset"
    );
    assert_eq!(read(5, 16), Ok((vec![], 5)), "at the end");
    assert_eq!(read(2, 0), Ok((vec![], 2)), "a max of 0");
    for from in [6, 1 << 32, u64::MAX] {
        for max in [1, 0] {
            assert_eq!(read(from, max), refused, "a read past the end is refused");
        }
    }
    let long: Vec<u8> = (0..10_000_u32).map(|n| (n % 251) as u8).collect();
    assert!(subject.controls.append(job(7), &long), "the job is held");
    let stored = [&b"abc\xff\0"[..], &long].concat();
    let rule = "reads from an offset to the end return every stored byte";
    assert_eq!(collect(subject, 7, 0, usize::MAX), stored, "{rule}");
    assert_eq!(collect(subject, 7, 3, 4_500), stored[3..], "{rule}");
    true
}

fn lost_submit(subject: &Subject) -> bool {
    let instance = provision(subject, 1, 60_000);
    let (new, unknown) = (Ok(Submitted::New), Err(PortErrorKind::OutcomeUnknown));
    if !subject.controls.arm(Event::LoseSubmitAnswer) {
        return false;
    }
    assert_eq!(submit(subject, instance, 8, V1), unknown, "a lost answer");
    assert_eq!(
        probe_job(subject, 8),
        Presence::Live,
        "the job was accepted"
    );
    let rule = "a retry under the id starts no second job";
    assert_eq!(
        submit(subject, instance, 8, V1),
        Ok(Submitted::Duplicate),
        "{rule}"
    );
    subject.controls.arm(Event::DropSubmit);
    assert_eq!(submit(subject, instance, 9, V1), unknown, "a lost request");
    assert_eq!(
        probe_job(subject, 9),
        Presence::Gone,
        "nothing was accepted"
    );
    assert_eq!(
        submit(subject, instance, 9, V1),
        new,
        "a retry under the id"
    );
    subject.controls.arm(Event::DeclineSubmit);
    let declined = Err(PortErrorKind::Unavailable);
    assert_eq!(
        submit(subject, instance, 10, V1),
        declined,
        "a declined submit"
    );
    assert_eq!(
        probe_job(subject, 10),
        Presence::Gone,
        "an unavailable submit accepts nothing"
    );
    assert_eq!(submit(subject, instance, 10, V1), new, "the id stays free");
    true
}

fn lost_provision(subject: &Subject) -> bool {
    if !subject.controls.arm(Event::LoseProvisionAnswer) {
        return false;
    }
    let until = Timestamp::from_millis(60_000);
    let lost = kind(subject.compute.provision(owner(1), until)).map(|_| ());
    assert_eq!(
        lost,
        Err(PortErrorKind::OutcomeUnknown),
        "a provision whose answer was lost"
    );
    let held = subject.compute.held(owner(1)).expect("held answers");
    assert_eq!(
        held.len(),
        1,
        "held lists the instance of the unknown provision"
    );
    assert_eq!(held[0].until, until, "it carries the requested limit");
    let next = provision(subject, 1, 60_000);
    assert_ne!(
        next, held[0].instance,
        "the next provision takes another handle"
    );
    true
}

fn lost_probe(subject: &Subject) -> bool {
    let instance = provision(subject, 1, 60_000);
    assert_eq!(
        submit(subject, instance, 11, V1),
        Ok(Submitted::New),
        "accepted"
    );
    if !subject.controls.arm(Event::LoseProbeAnswer) {
        return false;
    }
    assert_eq!(
        probe_job(subject, 11),
        Presence::Unknown,
        "a probe whose answer was lost"
    );
    subject.controls.arm(Event::DeclineProbe);
    assert_eq!(
        probe_job(subject, 11),
        Presence::Unknown,
        "a probe the authority declined"
    );
    assert_eq!(
        probe_job(subject, 11),
        Presence::Live,
        "each probe is a fresh check"
    );
    true
}

fn failed_held(subject: &Subject) -> bool {
    let _held = provision(subject, 1, 60_000);
    if !subject.controls.arm(Event::DeclineHeld) {
        return false;
    }
    let count = || kind(subject.compute.held(owner(1))).map(|held| held.len());
    assert_eq!(
        count(),
        Err(PortErrorKind::Unavailable),
        "a declined read of the instances"
    );
    subject.controls.arm(Event::LoseHeldAnswer);
    assert!(
        count().is_err(),
        "a read of the instances with no answer is a failed read"
    );
    assert_eq!(count(), Ok(1), "the next read lists the instance");
    true
}
