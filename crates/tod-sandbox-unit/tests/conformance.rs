#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod support;

mod conformance {
    mod compute {
        use tod_core::ports::compute::conformance;

        use crate::support::{Case, UNTIL, task};

        #[test]
        fn unit_directory() {
            let case = Case::new("compute");
            conformance(&case.open(), [1, 2].map(task), UNTIL);
            conformance(&case.open(), [3, 4].map(task), UNTIL);
            case.finish();
        }
    }

    mod sandbox {
        use tod_core::port_error::PortErrorKind;
        use tod_core::ports::compute::{Compute, Instance};
        use tod_core::ports::sandbox::{
            JobLog, Presence, Recovery, ResourceHandle, ResourceKind, Sandbox, Submitted,
            conformance, conformance_recovery,
        };
        use tod_core::records::CorrelationId;

        use crate::support::{Case, UNTIL, job, kind_of, task};

        const COMMANDS: [&[u8]; 2] = [b"\x01first\0\xff request", b"\x01second request"];
        const V1: &[u8] = b"\x01build 7";

        #[test]
        fn unit_directory() {
            let case = Case::new("sandbox");
            let unit = case.open();
            let provision = || unit.provision(task(1), UNTIL).expect("provision answers");
            let release = |ended| assert_eq!(unit.release(ended), Ok(()), "release answers");
            let probe = |handle| unit.probe(handle);
            let resources = |of| [ResourceHandle::Workspace(of), ResourceHandle::Cache(of)];

            let instance = provision();
            assert_eq!(
                resources(instance).map(probe),
                [Presence::Live; 2],
                "a workspace and a cache of a live instance are live with no job"
            );

            conformance(&unit, instance, COMMANDS, 1);
            conformance(&unit, instance, COMMANDS, 2);
            conformance(&case.open(), instance, COMMANDS, 3);
            conformance_recovery(&unit, provision(), &release, &|to| case.reach(to), 4);
            assert_eq!(unit.recovery(ResourceKind::Workspace), Recovery::Rebuild);
            assert_eq!(unit.recovery(ResourceKind::Cache), Recovery::Recompute);

            let new = Ok(Submitted::New);
            let duplicate = Ok(Submitted::Duplicate);
            let refused = Err(PortErrorKind::Refused);
            let unavailable = Err(PortErrorKind::Unavailable);
            let submit = |on, id, command: &[u8]| kind_of(unit.submit(on, id, command));

            let [other, ending] = [provision(), provision()];
            let [logged, stranded] = [job(1), job(2)];
            assert_eq!(submit(instance, logged, V1), new);
            assert_eq!(submit(ending, stranded, V1), new);
            for on in [instance, other] {
                for command in [&b""[..], &[0], &[2], V1] {
                    assert_eq!(
                        submit(on, logged, command),
                        duplicate,
                        "an accepted id answers ahead of the instance and of {command:?}"
                    );
                }
            }
            release(other);
            release(ending);
            for (on, id) in [
                (other, logged),
                (ending, stranded),
                (instance, stranded),
                (Instance::new(u64::MAX), logged),
            ] {
                assert_eq!(
                    submit(on, id, b""),
                    duplicate,
                    "an accepted id answers after either instance ended"
                );
            }
            assert_eq!(
                [logged, stranded].map(|id| probe(ResourceHandle::Job(id))),
                [Presence::Live, Presence::Gone],
                "a repeat leaves each job on its own instance"
            );

            for (draw, on, command) in [
                (10, ending, V1),
                (11, Instance::new(u64::MAX), V1),
                (12, Instance::new(0), V1),
                (13, instance, &[2, 1]),
                (14, instance, b""),
            ] {
                let id = job(draw);
                assert_eq!(submit(on, id, command), refused, "{on:?} {command:?}");
                assert_eq!(probe(ResourceHandle::Job(id)), Presence::Gone);
                assert_eq!(
                    submit(instance, id, V1),
                    new,
                    "a refusal leaves the id free: {on:?} {command:?}"
                );
            }

            let fresh = job(20);
            case.reach(false);
            for (id, from) in [(stranded, 0), (fresh, 0), (logged, 99)] {
                assert_eq!(
                    kind_of(unit.log(id, from, 1)),
                    Err(PortErrorKind::Unavailable),
                    "reach is judged ahead of the job and of the offset"
                );
            }
            for (on, id, command) in [
                (ending, fresh, V1),
                (instance, fresh, b""),
                (instance, logged, V1),
            ] {
                assert_eq!(
                    submit(on, id, command),
                    unavailable,
                    "reach is judged ahead of the id, the instance and the command"
                );
            }
            case.reach(true);
            assert_eq!(probe(ResourceHandle::Job(fresh)), Presence::Gone);

            let read = |from, max| kind_of(unit.log(logged, from, max));
            let bytes = |bytes: &[u8], next| {
                Ok(JobLog {
                    bytes: bytes.to_vec(),
                    next,
                })
            };
            let past = Err(PortErrorKind::Refused);
            assert_eq!(read(0, 16), bytes(b"", 0), "an absent log file is empty");
            assert_eq!(read(1, 0), past, "an empty log ends at offset 0");
            case.append_log(logged, b"ab");
            assert_eq!(read(0, 1), bytes(b"a", 1), "at most max bytes");
            case.append_log(logged, b"cd\xff\0e");
            for (from, max, expected) in [
                (0, 16, &b"abcd\xff\0e"[..]),
                (1, 2, b"bc"),
                (3, 3, b"d\xff\0"),
                (1, usize::MAX, b"bcd\xff\0e"),
                (2, 0, b""),
                (7, 0, b""),
                (7, 16, b""),
            ] {
                let next = from + u64::try_from(expected.len()).expect("a short log");
                assert_eq!(read(from, max), bytes(expected, next), "{from} {max}");
            }
            for (from, max) in [(8, 1), (8, 0), (1 << 32, 1), (u64::MAX, usize::MAX)] {
                assert_eq!(read(from, max), past, "past the end: {from} {max}");
            }
            let never: CorrelationId = job(21);
            assert_eq!(kind_of(unit.log(never, 0, 0)), past, "no accepted submit");
            case.finish();
        }
    }
}
