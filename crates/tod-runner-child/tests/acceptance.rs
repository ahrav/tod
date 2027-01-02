//! Each acceptance case runs real child processes and reads `TOD_SEED` to draw its workload; the peer draws its
//! own bytes from the same seed.

#[path = "support/peer.rs"]
mod peer;

mod acceptance {
    mod p5 {
        use std::collections::BTreeSet;
        use std::ffi::OsString;
        use std::fs::File;
        use std::io::{PipeReader, PipeWriter, Read, pipe};
        use std::os::fd::AsRawFd;
        use std::os::unix::ffi::OsStringExt;
        use std::process::{Command, Stdio};
        use std::thread;

        use tod_core::port_error::PortErrorKind;
        use tod_core::ports::runner::{RunEnd, RunPoll, Submitted};
        use tod_core::ports::secrets::{InMemorySecrets, Secret};
        use tod_core::records::{ContentHash, CorrelationId, ScopeId, Timestamp};
        use tod_core::run::{MAX_FRAME_BODY_LEN, RunReply, RunRequest};
        use tod_runner_child::wire;

        use crate::peer::{self, Draws, GRACE, Host, PACE, Part, Peer, Report, run_id};

        const PREFIX: &str = "acceptance::p5::";
        const CANARY_ENV: &str = "TOD_RUNNER_CHILD_CANARY";
        const FIXED_WORD: &str = "fixed";
        const GATE: &str = "TOD_RUNNER_CHILD_GATE";

        fn case(name: &str) -> String {
            format!("{PREFIX}{name}")
        }

        fn drawn_request(draws: &mut Draws) -> RunRequest {
            let len = draws.within(0, 64);
            RunRequest::ModelCall(draws.bytes(len))
        }

        fn roles(role: &str, seed: u64) -> Part {
            let draws = Draws::new(seed);
            let own = |play: fn(&mut Peer, &mut Draws)| {
                Part::Peer(Box::new(move |peer: &mut Peer| {
                    play(peer, &mut draws.clone())
                }))
            };
            match role {
                "header-over" => own(|peer, _| header_then_hold(peer, wire::REQUEST, over())),
                "header-kind-0" => own(|peer, draws| header_then_hold(peer, 0, legal(draws))),
                "header-kind-2" => own(|peer, draws| {
                    header_then_hold(peer, wire::REPLY, legal(draws));
                }),
                "cut-header" => own(|peer, draws| {
                    let frame = request_frame(draws);
                    let cut = draws.within(1, wire::HEADER_LEN - 1);
                    peer.report();
                    peer.write_raw(&frame[..cut]);
                }),
                "cut-body" => own(|peer, draws| {
                    let frame = request_frame(draws);
                    let cut = draws.within(wire::HEADER_LEN, frame.len() - 1);
                    peer.report();
                    peer.write_raw(&frame[..cut]);
                }),
                "undecodable" => own(|peer, draws| {
                    let len = draws.within(1, 64);
                    let mut body = draws.bytes(len);
                    body[0] = u8::try_from(draws.within(64, 127)).expect("a byte");
                    peer.report();
                    peer.write_raw(&header(wire::REQUEST, len));
                    peer.write_raw(&body);
                    peer.drain();
                }),
                "trailing" => own(|peer, draws| {
                    let mut frame = request_frame(draws);
                    let body = frame.len() - wire::HEADER_LEN + 1;
                    frame.splice(..wire::HEADER_LEN, header(wire::REQUEST, body));
                    frame.push(draws.bytes(1)[0]);
                    peer.report();
                    peer.write_raw(&frame);
                    peer.drain();
                }),
                "allowlist" => own(|peer, _| {
                    peer.report();
                    peer.checked();
                    peer.drain();
                }),
                "linger" => own(|peer, _| {
                    peer.report();
                    peer.checked();
                    peer.drain();
                    peer.stall();
                }),
                "flood" => own(|peer, draws| {
                    let gate = std::env::var_os(GATE).expect("the launch names the gate");
                    let mut gate = File::open(gate).expect("the peer opens the gate");
                    let mut frames = Vec::new();
                    for request in [
                        peer.report_request(),
                        drawn_request(draws),
                        drawn_request(draws),
                    ] {
                        frames.extend(
                            wire::request_frame(&request).expect("a request fits one frame"),
                        );
                    }
                    peer.write_raw(&frames);
                    let _ = gate.read(&mut [0]);
                    let replies: Vec<u8> =
                        (0..3).filter_map(|_| peer.read_raw()).flatten().collect();
                    let digest = ContentHash::of(&replies);
                    peer.send(&RunRequest::ModelCall(digest.as_bytes().to_vec()));
                    peer.drain();
                }),
                "host" => Part::Host(Box::new(move || allowlist_host(seed))),
                other => panic!("no role is named {other}"),
            }
        }

        fn header(kind: u8, len: usize) -> Vec<u8> {
            let len = u32::try_from(len).expect("a frame length fits 32 bits");
            let mut header = vec![kind];
            header.extend_from_slice(&len.to_le_bytes());
            header
        }

        fn over() -> usize {
            MAX_FRAME_BODY_LEN + 1
        }

        fn legal(draws: &mut Draws) -> usize {
            draws.within(1, MAX_FRAME_BODY_LEN)
        }

        fn request_frame(draws: &mut Draws) -> Vec<u8> {
            wire::request_frame(&drawn_request(draws)).expect("a drawn request fits one frame")
        }

        /// Writes exactly the five header bytes behind the answered report and holds the output open.
        fn header_then_hold(peer: &mut Peer, kind: u8, len: usize) {
            peer.report();
            peer.write_raw(&header(kind, len));
            peer.drain();
        }

        /// Starts `role`, answers its report and requires the faulty frame behind it to end the run as `Broken`.
        fn ends_broken(name: &str, role: &str, seed: u64, draw: u128) {
            let host = Host::new(peer::launch(&case(name), role, seed, GRACE));
            let run = run_id(draw);
            let report = host.started(run);
            let broken = RunPoll::Ended(RunEnd::Broken);
            assert_eq!(
                host.awaited(run),
                broken,
                "{role}: the faulty frame ends the run as Broken and hands over no request behind request 1"
            );
            assert!(
                peer::gone(report.pid),
                "{role}: the poll that observes the end leaves no process under the peer's id"
            );
            assert_eq!(host.poll(run), Ok(broken.clone()), "{role}: the end stays");
            assert!(
                matches!(host.answer(run, 1, RunReply::Stepped), Err(error) if error.kind() == PortErrorKind::Refused),
                "{role}: an answer after the end is Refused, even under an answered number"
            );
            assert!(
                matches!(host.answer(run, 2, RunReply::Stepped), Err(error) if error.kind() == PortErrorKind::Refused),
                "{role}: an answer after the end is Refused"
            );
            assert_eq!(host.stop(run), Ok(()), "{role}: stop on an ended run is Ok");
            assert_eq!(
                host.poll(run),
                Ok(broken),
                "{role}: the stop keeps the first cause"
            );
        }

        #[test]
        fn frame_header_is_judged_before_the_body() {
            peer::play(roles);
            let seed = peer::seed();
            for (draw, role) in (1..).zip(["header-over", "header-kind-0", "header-kind-2"]) {
                ends_broken("frame_header_is_judged_before_the_body", role, seed, draw);
            }
        }

        #[test]
        fn truncated_frame_ends_the_run() {
            peer::play(roles);
            let seed = peer::seed();
            for (draw, role) in (1..).zip(["cut-header", "cut-body", "undecodable", "trailing"]) {
                ends_broken("truncated_frame_ends_the_run", role, seed, draw);
            }
        }

        /// The host role's exit status once its last assertion passed, which a run of no case cannot give.
        const HOST_DONE: i32 = 7;
        const ALLOWLIST: &str = "child_gets_the_allowlist_alone";
        const ALPHABET: &[u8; 36] = b"abcdefghijklmnopqrstuvwxyz0123456789";

        fn holds(haystack: &[u8], needle: &[u8]) -> bool {
            haystack
                .windows(needle.len())
                .any(|window| window == needle)
        }

        #[test]
        fn child_gets_the_allowlist_alone() {
            peer::play(roles);
            let seed = peer::seed();
            let mut draws = Draws::new(seed);
            let canary: String = (0..24)
                .map(|_| char::from(ALPHABET[draws.within(0, ALPHABET.len() - 1)]))
                .collect();
            let exe = std::env::current_exe().expect("the test binary's path");
            let host = Command::new(exe)
                .arg(case(ALLOWLIST))
                .args(peer::FLAGS)
                .arg(&canary)
                .env(peer::ROLE, "host")
                .env(peer::SEED, seed.to_string())
                .env(CANARY_ENV, &canary)
                .env(format!("TOD_RUNNER_CHILD_NAME_{canary}"), FIXED_WORD)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .output()
                .expect("the host role starts");
            assert_eq!(
                host.status.code(),
                Some(HOST_DONE),
                "the host role runs its judgement to the end: {}\n{}",
                host.status,
                String::from_utf8_lossy(&host.stderr)
            );
        }

        /// The host role: it holds the canary in its arguments, its environment and its secrets port, starts one
        /// run and judges the peer's report.
        fn allowlist_host(seed: u64) {
            let canary = std::env::var(CANARY_ENV).expect("the host role holds the canary");
            let scope =
                ScopeId::mint(Timestamp::from_millis(1), 1).expect("a time inside the id range");
            InMemorySecrets::default().set(
                scope,
                "canary",
                Secret::new(canary.clone().into_bytes()),
            );
            let raw = canary.as_bytes();
            assert!(
                std::env::vars_os()
                    .any(|(key, value)| holds(key.as_encoded_bytes(), raw) && value == FIXED_WORD)
                    && std::env::var_os(CANARY_ENV)
                        .is_some_and(|value| value.as_encoded_bytes() == raw),
                "the host role's environment holds the canary as a value and inside a name"
            );
            assert!(
                std::env::args_os().any(|arg| arg.as_encoded_bytes() == raw),
                "the host role's arguments hold the canary"
            );
            let own_listing = format!("/proc/{}/fd", std::process::id()).into_bytes();
            let own = peer::descriptors();
            assert!(
                own.iter()
                    .any(|(fd, target)| *fd == 2 && target.starts_with(b"pipe:")),
                "the host role's standard error is a pipe, so a peer that inherits it reports no null device"
            );
            let held: BTreeSet<u32> = own
                .into_iter()
                .filter(|(_, target)| *target != own_listing)
                .map(|(fd, _)| fd)
                .collect();
            let host = Host::new(peer::launch(&case(ALLOWLIST), "allowlist", seed, GRACE));
            let run = run_id(1);
            let report = host.started(run);
            host.checked(run, 2);
            judge(&report, seed, raw, &held);
            assert_eq!(
                String::from_utf8_lossy(&report.cwd),
                String::from_utf8_lossy(&peer::working_directory()),
                "the peer keeps the host role's working directory"
            );
            assert_eq!(
                report.group,
                peer::group(),
                "the peer keeps the host role's process group"
            );
            assert_eq!(host.stop(run), Ok(()), "stop on a live run is Ok");
            assert!(peer::gone(report.pid), "the peer's id is gone from /proc");
            assert_eq!(
                host.poll(run),
                Ok(RunPoll::Ended(RunEnd::Stopped)),
                "the run ends as Stopped"
            );
            std::process::exit(HOST_DONE);
        }

        fn judge(report: &Report, seed: u64, canary: &[u8], held: &BTreeSet<u32>) {
            let target = |fd: u32| {
                report
                    .fds
                    .iter()
                    .find(|(number, _)| *number == fd)
                    .map(|(_, target)| target.as_slice())
            };
            for fd in [0, 3] {
                assert!(
                    target(fd).is_some_and(|target| target.starts_with(b"pipe:")),
                    "descriptor {fd} is a pipe: {:?}",
                    target(fd).map(String::from_utf8_lossy)
                );
            }
            for fd in [1, 2] {
                assert_eq!(
                    target(fd),
                    Some(&b"/dev/null"[..]),
                    "descriptor {fd} is the null device"
                );
            }
            let listing = format!("/proc/{}/fd", report.pid).into_bytes();
            for (fd, target) in &report.fds {
                assert!(
                    *fd <= 3 || *target == listing || held.contains(fd),
                    "descriptor {fd} is one the host role held before it built the adapter"
                );
            }
            let names: BTreeSet<&[u8]> = report.env.iter().map(|(key, _)| key.as_slice()).collect();
            let pairs = [&b"TOD_SEED"[..], peer::ROLE.as_bytes()];
            let shell = [&b"PWD"[..], b"OLDPWD", b"SHLVL", b"_"];
            assert!(
                pairs.iter().all(|pair| names.contains(pair))
                    && names
                        .iter()
                        .all(|name| pairs.contains(name) || shell.contains(name)),
                "the names are the two pairs and a subset of the shell's four: {:?}",
                names
                    .iter()
                    .map(|name| String::from_utf8_lossy(name))
                    .collect::<Vec<_>>()
            );
            let value = |name: &[u8]| {
                report
                    .env
                    .iter()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value.clone())
            };
            assert_eq!(
                value(b"TOD_SEED"),
                Some(seed.to_string().into_bytes()),
                "the seed pair"
            );
            assert_eq!(
                value(peer::ROLE.as_bytes()),
                Some(b"allowlist".to_vec()),
                "the role pair"
            );
            let exe = std::env::current_exe().expect("the test binary's path");
            let mut args = vec![OsString::from(exe).into_vec(), case(ALLOWLIST).into_bytes()];
            args.extend(peer::FLAGS.map(|flag| flag.as_bytes().to_vec()));
            assert_eq!(
                report.args, args,
                "the arguments are the test binary, the case and the three flags"
            );
            let texts = report
                .env
                .iter()
                .flat_map(|(key, value)| [key, value])
                .chain(&report.args);
            for text in texts {
                assert!(
                    !holds(text, canary),
                    "no name, value or argument holds the canary"
                );
            }
        }

        /// A `Model` reply whose body is `body` bytes long.
        fn model_reply(body: usize) -> RunReply {
            for prefix in 1..=5 {
                let reply = RunReply::Model(vec![0; body - 1 - prefix]);
                if wire::reply_frame(&reply)
                    .is_ok_and(|frame| frame.len() == wire::HEADER_LEN + body)
                {
                    return reply;
                }
            }
            panic!("no Model reply has a body of {body} bytes");
        }

        #[test]
        fn peer_ignoring_stop_is_killed_and_reaped() {
            peer::play(roles);
            let seed = peer::seed();
            let name = case("peer_ignoring_stop_is_killed_and_reaped");
            let stopped = RunPoll::Ended(RunEnd::Stopped);

            let host = Host::new(peer::launch(&name, "linger", seed, GRACE));
            let run = run_id(1);
            let report = host.started(run);
            host.checked(run, 2);
            let other = host.clone();
            let pid = report.pid;
            let racing = thread::spawn(move || (other.stop(run), peer::gone(pid)));
            let stopped_here = (host.stop(run), peer::gone(pid));
            assert_eq!(
                stopped_here,
                (Ok(()), true),
                "stop on a peer that ignores its input's end is Ok and returns with the peer's id gone"
            );
            assert_eq!(
                racing.join().expect("the racing stop returns"),
                (Ok(()), true),
                "a stop beside another stop of the same run is Ok and returns with the peer's id gone"
            );
            assert_eq!(
                host.poll(run),
                Ok(stopped.clone()),
                "the run ends as Stopped"
            );
            assert_eq!(host.stop(run), Ok(()), "a second stop is Ok");

            let run = run_id(2);
            let flood = flood_until_blocked(&host, &name, seed, run);
            assert_eq!(
                host.stop(run),
                Ok(()),
                "stop on a writer blocked in its write is Ok"
            );
            assert!(
                peer::gone(flood.report.pid),
                "the stopped peer's id is gone from /proc"
            );
            assert_eq!(
                host.poll(run),
                Ok(stopped),
                "no request of the stopped run is handed over"
            );
            drop(flood.gate);

            let run = run_id(3);
            let flood = flood_until_blocked(&host, &name, seed, run);
            drop(flood.gate);
            let mut draws = Draws::new(seed);
            let _ = drawn_request(&mut draws);
            assert_eq!(
                host.awaited(run),
                RunPoll::Asked {
                    seq: 3,
                    request: drawn_request(&mut draws),
                },
                "request 3 follows once the peer reads the blocked reply 2"
            );
            assert_eq!(
                host.answer(run, 3, RunReply::Stepped),
                Ok(()),
                "answer 3 is accepted"
            );
            let mut replies = flood.replies;
            replies.extend(wire::reply_frame(&RunReply::Stepped).expect("a reply fits one frame"));
            let digest = ContentHash::of(&replies);
            assert_eq!(
                host.awaited(run),
                RunPoll::Asked {
                    seq: 4,
                    request: RunRequest::ModelCall(digest.as_bytes().to_vec()),
                },
                "the peer reads reply 1, the blocked reply 2 and reply 3 whole and in order"
            );
            assert_eq!(host.stop(run), Ok(()), "stop on the run is Ok");
            assert!(
                peer::gone(flood.report.pid),
                "the stopped peer's id is gone from /proc"
            );
        }

        struct Flood {
            report: Report,
            replies: Vec<u8>,
            gate: (PipeReader, PipeWriter),
        }

        fn flood_until_blocked(host: &Host, name: &str, seed: u64, run: CorrelationId) -> Flood {
            let mut draws = Draws::new(seed);
            let first_frame = draws.within(1024, 4096);
            let second_body = draws.within(MAX_FRAME_BODY_LEN - 1023, MAX_FRAME_BODY_LEN);
            let gate = pipe().expect("a gate pipe");
            let path = format!("/proc/{}/fd/{}", std::process::id(), gate.0.as_raw_fd());
            host.0
                .set_launch(peer::launch(name, "flood", seed, GRACE).env(GATE, path));
            assert_eq!(host.submit(run), Ok(Submitted::New), "a fresh id is new");
            let first = host.awaited(run);
            let report = Report::of(&first);
            assert!(
                peer::live_children().contains(&report.pid),
                "the reported id is a live child of the host"
            );
            for _ in 0..20 {
                thread::sleep(PACE);
                assert_eq!(
                    host.poll(run),
                    Ok(first.clone()),
                    "request 1 waits for its answer alone"
                );
            }
            let first_reply = model_reply(first_frame - wire::HEADER_LEN);
            assert_eq!(
                host.answer(run, 1, first_reply.clone()),
                Ok(()),
                "answer 1 is accepted"
            );
            let unasked = |seq: u64| {
                matches!(
                    host.answer(run, seq, RunReply::Stepped),
                    Err(error) if error.kind() == PortErrorKind::Refused
                )
            };
            for _ in 0..20 {
                thread::sleep(PACE);
                assert!(
                    unasked(2),
                    "an answer under the number of a request written ahead is Refused until a poll hands it over"
                );
            }
            let second = host.awaited(run);
            assert_eq!(
                second,
                RunPoll::Asked {
                    seq: 2,
                    request: drawn_request(&mut Draws::new(seed)),
                },
                "request 2 is the peer's second frame, whole"
            );
            let second_reply = model_reply(second_body);
            assert_eq!(
                host.answer(run, 2, second_reply.clone()),
                Ok(()),
                "answer 2 returns while the peer reads nothing"
            );
            assert!(
                first_frame + wire::HEADER_LEN + second_body > peer::pipe_max_size(),
                "the two reply frames sum above the largest pipe"
            );
            for _ in 0..200 {
                thread::sleep(PACE);
                assert_eq!(
                    host.poll(run),
                    Ok(RunPoll::Idle),
                    "request 3 waits while reply 2 is unwritten"
                );
            }
            assert!(
                unasked(3),
                "an answer under the number of a request that waits behind an unwritten reply is Refused"
            );
            let replies = [first_reply, second_reply]
                .iter()
                .flat_map(|reply| wire::reply_frame(reply).expect("a reply fits one frame"))
                .collect();
            Flood {
                report,
                replies,
                gate,
            }
        }
    }
}

#[test]
fn the_cases_write_nothing_on_standard_output() {
    peer::silent("the_cases_write_nothing_on_standard_output");
}
