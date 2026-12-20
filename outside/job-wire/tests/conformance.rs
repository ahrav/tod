use std::sync::Arc;
use std::time::Duration;

use job_wire::backend::{AskKind, Backend, Fault};
use job_wire::rig::{self, owner};
use job_wire::{WireCompute, WireSandbox, handle_of};
use tod_core::port_error::PortErrorKind;
use tod_core::ports::compute::{Compute, Instance};
use tod_core::ports::sandbox::{Presence, ResourceHandle, Sandbox, Submitted};
use tod_core::records::{CorrelationId, Timestamp};

#[test]
fn the_sound_pair_passes_the_three_suites() {
    rig::compute_suite(&rig::sound);
    rig::submit_suite(&rig::sound);
    rig::recovery_suite(&rig::sound);
}

#[test]
fn the_in_memory_pair_passes_the_three_suites() {
    rig::compute_suite(&rig::memory);
    rig::submit_suite(&rig::memory);
    rig::recovery_suite(&rig::memory);
}

#[test]
fn a_handle_is_read_back_from_an_instance() {
    for handle in [0, 1, 2, 77, 1 << 32, u64::MAX - 1, u64::MAX] {
        assert_eq!(
            handle_of(Instance::new(handle)),
            handle,
            "the handle of an instance"
        );
    }
}

fn job(draw: u128) -> CorrelationId {
    CorrelationId::mint(Timestamp::from_millis(3), draw).expect("a time inside the id range")
}

#[test]
fn two_adapter_values_over_one_backend_share_instances_and_accepted_ids() {
    let backend = Arc::new(Backend::start());
    let (first, second) = (rig::sound_over(backend.clone()), rig::sound_over(backend));
    let until = Timestamp::from_millis(60_000);
    let one = first
        .compute
        .provision(owner(1), until)
        .expect("provision answers");
    let two = second
        .compute
        .provision(owner(1), until)
        .expect("provision answers");
    assert_ne!(
        one, two,
        "a handle names no other instance across adapter values"
    );
    let held = second.compute.held(owner(1)).expect("held answers");
    let listed: Vec<Instance> = held.iter().map(|live| live.instance).collect();
    assert_eq!(
        listed,
        [one, two],
        "each value lists every live instance of the owner"
    );
    let submit = |through: &rig::Subject, on| {
        let answer = through.sandbox.submit(on, job(1), b"\x01run");
        answer.map_err(|error| error.kind())
    };
    assert_eq!(submit(&first, one), Ok(Submitted::New), "the first submit");
    let rule = "a submit under an accepted id answers Duplicate through any adapter value";
    assert_eq!(submit(&second, two), Ok(Submitted::Duplicate), "{rule}");
    let probe = second.sandbox.probe(ResourceHandle::Job(job(1)));
    assert_eq!(
        probe,
        Presence::Live,
        "a second value probes the first value's job"
    );
    assert_eq!(
        second.compute.release(one),
        Ok(()),
        "a second value releases the instance"
    );
    assert_eq!(
        first.compute.held(owner(1)).map(|held| held.len()),
        Ok(1),
        "it left held"
    );
}

#[test]
fn a_late_or_malformed_answer_is_an_unknown_outcome() {
    let backend = Arc::new(Backend::start());
    let bound = Duration::from_millis(250);
    let compute = WireCompute::new(backend.line(), bound);
    let sandbox = WireSandbox::new(backend.line(), bound);
    let until = Timestamp::from_millis(60_000);
    let unknown = Some(PortErrorKind::OutcomeUnknown);
    backend.arm(AskKind::Start, Fault::Late(750));
    let late = compute
        .provision(owner(1), until)
        .map_err(|error| error.kind());
    assert_eq!(late.err(), unknown, "a provision answered after the bound");
    let _served = backend.clock();
    let held = compute.held(owner(1)).expect("held answers");
    assert_eq!(
        held.len(),
        1,
        "the late provision's instance stands in held"
    );
    let instance = held[0].instance;
    let submit = |draw| {
        let answer = sandbox.submit(instance, job(draw), b"\x01run");
        answer.map_err(|error| error.kind())
    };
    backend.arm(AskKind::Run, Fault::Garble);
    assert_eq!(
        submit(1).err(),
        unknown,
        "a submit whose answer fails validation"
    );
    assert_eq!(
        submit(1),
        Ok(Submitted::Duplicate),
        "the job stands accepted"
    );
    backend.arm(AskKind::Run, Fault::Late(750));
    assert_eq!(
        submit(2).err(),
        unknown,
        "a submit answered after the bound"
    );
    let _served = backend.clock();
    assert_eq!(
        submit(2),
        Ok(Submitted::Duplicate),
        "the job stands accepted"
    );
    backend.arm(AskKind::Job, Fault::Late(750));
    let probe = |draw| sandbox.probe(ResourceHandle::Job(job(draw)));
    assert_eq!(
        probe(2),
        Presence::Unknown,
        "a probe answered after the bound"
    );
    let _served = backend.clock();
    backend.arm(AskKind::Job, Fault::Garble);
    assert_eq!(
        probe(2),
        Presence::Unknown,
        "a probe whose answer fails validation"
    );
    assert_eq!(
        probe(2),
        Presence::Live,
        "the next probe reaches the authority"
    );
    backend.arm(AskKind::Output, Fault::Garble);
    let read = sandbox.log(job(2), 0, 4).map_err(|error| error.kind());
    assert_eq!(
        read.err(),
        unknown,
        "a log read whose answer fails validation"
    );
}

#[test]
#[should_panic(expected = "first submission 1 of 4")]
fn the_submit_suite_on_a_second_value_over_one_backend_meets_the_accepted_ids() {
    let backend = Arc::new(Backend::start());
    let (first, second) = (rig::sound_over(backend.clone()), rig::sound_over(backend));
    let until = Timestamp::from_millis(60_000);
    let instance = first
        .compute
        .provision(owner(1), until)
        .expect("provision answers");
    tod_core::ports::sandbox::conformance(&*first.sandbox, instance, rig::COMMANDS, 1);
    tod_core::ports::sandbox::conformance(&*second.sandbox, instance, rig::COMMANDS, 1);
}

#[test]
fn the_sound_pair_passes_two_suites_from_four_threads_over_one_backend() {
    let subject = rig::sound();
    let until = Timestamp::from_millis(60_000);
    std::thread::scope(|scope| {
        for thread in 0..4_u64 {
            let subject = &subject;
            scope.spawn(move || {
                let draw = u128::from(thread);
                let owners = [owner(10 + 2 * draw), owner(11 + 2 * draw)];
                tod_core::ports::compute::conformance(&*subject.compute, owners, until);
                let instance = subject
                    .compute
                    .provision(owners[0], until)
                    .expect("provision answers");
                let sandbox = &*subject.sandbox;
                tod_core::ports::sandbox::conformance(
                    sandbox,
                    instance,
                    rig::COMMANDS,
                    10 + thread,
                );
            });
        }
    });
}
