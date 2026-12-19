use std::io::{self, BufRead, BufReader, Read};

use tod_listener_https::{
    Action, Cause, Connection, Framing, HEAD_BYTES, HEADERS, Head, HeadError, framing, read_head,
    refusal,
};

const REFUSAL: &[u8] = b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

/// The exhaustive match makes each new `Cause` or `Framing` variant a compile error until `listed` handles it.
fn causes() -> Vec<Cause> {
    let all = [
        Cause::Unwired,
        Cause::Direct,
        Cause::Framing(Framing::Target),
        Cause::Framing(Framing::TransferEncoding),
        Cause::Framing(Framing::RepeatedLength),
        Cause::Framing(Framing::Length),
        Cause::Pair,
        Cause::Principal,
        Cause::Bound,
    ];
    let listed = |cause: Cause| match cause {
        Cause::Unwired => 0,
        Cause::Direct => 1,
        Cause::Framing(Framing::Target) => 2,
        Cause::Framing(Framing::TransferEncoding) => 3,
        Cause::Framing(Framing::RepeatedLength) => 4,
        Cause::Framing(Framing::Length) => 5,
        Cause::Pair => 6,
        Cause::Principal => 7,
        Cause::Bound => 8,
    };
    for (at, cause) in all.iter().enumerate() {
        assert_eq!(listed(*cause), at, "{cause:?} stands once, in its place");
    }
    all.to_vec()
}

fn head(bytes: &[u8]) -> Head {
    read_head(&mut &bytes[..])
        .unwrap_or_else(|error| panic!("{:?} parses: {error:?}", String::from_utf8_lossy(bytes)))
}

/// `fill_buf` fetches at most `chunk` bytes of `bytes` once every fetched byte is consumed. `fetched` counts the
/// bytes fetched, `given` the bytes consumed and `reads` the calls of `fill_buf`.
struct Chunked<'a> {
    bytes: &'a [u8],
    chunk: usize,
    given: usize,
    fetched: usize,
    reads: usize,
}

impl<'a> Chunked<'a> {
    fn new(bytes: &'a [u8], chunk: usize) -> Self {
        Self {
            bytes,
            chunk,
            given: 0,
            fetched: 0,
            reads: 0,
        }
    }
}

impl Read for Chunked<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let taken = self.fill_buf()?.read(buf)?;
        self.consume(taken);
        Ok(taken)
    }
}

impl BufRead for Chunked<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.reads += 1;
        if self.fetched == self.given {
            self.fetched += self.chunk.min(self.bytes.len() - self.fetched);
        }
        Ok(&self.bytes[self.given..self.fetched])
    }

    fn consume(&mut self, amount: usize) {
        self.given += amount;
    }
}

mod gt_2_one_refusal {
    use super::*;

    #[test]
    fn the_gate_source_returns_on_direct_before_looking_up_the_principal() {
        let source = include_str!("../src/gate.rs");
        let guards = "if !self.wired() { return Err(Cause::Unwired); } if connection == Connection::Direct { return Err(Cause::Direct); }";
        let lookup = "let principal = principal(head).ok_or(Cause::Principal)?;";
        let check = |source: &str| {
            let code = source
                .lines()
                .map(str::trim)
                .filter(|line| !line.starts_with("//"))
                .collect::<Vec<_>>()
                .join(" ");
            let Some((_, body)) = code.split_once("fn judge(&self, connection: Connection, head: &Head) -> Result<Admission, Cause> { ") else { return false; };
            body.starts_with(guards)
                && body.split_once("Ok(Admission {").is_some_and(|(decision, _)| decision.contains(lookup))
                && code.matches("principal(").count() == 3 // The accessor, the lookup function and its call.
                && code.matches("PRINCIPAL_HEADER").count() == 2
                && code.to_ascii_lowercase().matches("x-tod-principal").count() == 1
                && code.contains("fn principal(head: &Head) -> Option<String> { let mut values = head.values(PRINCIPAL_HEADER);")
        };
        assert!(check(source));
        let early = source.replace(lookup, "").replace(
            "if connection == Connection::Direct",
            &format!("{lookup} if connection == Connection::Direct"),
        );
        assert!(
            !check(&early),
            "moving the lookup before the return must fail"
        );
        let extra = source.replace(
            lookup,
            &format!("let _ = head.values(PRINCIPAL_HEADER); {lookup}"),
        );
        assert!(!check(&extra), "a second principal header access must fail");
    }

    #[test]
    fn every_cause_on_either_connection_gives_the_one_refusal() {
        for cause in causes() {
            for connection in [Connection::Direct, Connection::Verified] {
                assert_eq!(
                    refusal(cause, connection),
                    REFUSAL,
                    "{cause:?} {connection:?}"
                );
            }
        }
        let text = String::from_utf8(REFUSAL.to_vec()).expect("ASCII");
        let (head, body) = text.split_once("\r\n\r\n").expect("a head");
        assert_eq!(body, "", "no body");
        assert_eq!(head.lines().count(), 3, "{head}");
        for name in ["date", "www-authenticate", "content-type"] {
            assert!(
                !head.to_ascii_lowercase().contains(name),
                "{name} in {head}"
            );
        }
    }
}

mod gt_3_action_by_exact_pair {
    use super::*;

    #[test]
    fn the_four_pairs_select_four_actions() {
        let pairs = [
            ("POST", "/v1/intake", Action::Intake),
            ("GET", "/v1/health", Action::Health),
            ("GET", "/v1/reports", Action::Reports),
            ("POST", "/v1/operator", Action::Operator),
        ];
        for (method, target, action) in pairs {
            assert_eq!(
                Action::select(method, target),
                Some(action),
                "{method} {target}"
            );
        }
    }

    const MISSES: [(&str, &str); 43] = [
        ("GET", "/v1/health/"),
        ("GET", "/v1/health?x=1"),
        ("GET", "//v1/health"),
        ("GET", "/v1//health"),
        ("GET", "/v1/h%65alth"),
        ("GET", "/V1/HEALTH"),
        ("GET", "/v1/Health"),
        ("get", "/v1/health"),
        ("post", "/v1/intake"),
        ("HEAD", "/v1/health"),
        ("OPTIONS", "/v1/health"),
        ("OPTIONS", "*"),
        ("POST", "/v1/health"),
        ("POST", "/v1/reports"),
        ("GET", "/v1/intake"),
        ("GET", "/v1/operator"),
        ("PUT", "/v1/intake"),
        ("GET", "http://localhost/v1/health"),
        ("GET", "https://localhost/v1/health"),
        ("GET", "/v1/health#x"),
        ("GET", "/v1/health "),
        ("GET", ""),
        ("", "/v1/health"),
        ("GET", "/v1/%68ealth"),
        ("GET", "/v1/healt%68"),
        ("GET", "/%76%31/health"),
        ("GET", "/v1%2Fhealth"),
        ("GET", "/v1%2fhealth"),
        ("GET", "/v1/health%00"),
        ("GET", "/v1/health%20"),
        ("GET", "/v1/./health"),
        ("GET", "/./v1/health"),
        ("GET", "/v1/health/."),
        ("GET", "/v1/../v1/health"),
        ("GET", "/v1/health;x=1"),
        ("GET", "/v1;x/health"),
        ("GET", "/v1/health&x=1"),
        ("GET", " /v1/health"),
        ("GET ", "/v1/health"),
        (" GET", "/v1/health"),
        ("GET", "v1/health"),
        ("GET", "/v1/health\t"),
        ("GET", "/v1\\health"),
    ];

    #[test]
    fn each_near_miss_selects_no_action() {
        for (method, target) in MISSES {
            assert_eq!(
                Action::select(method, target),
                None,
                "{method:?} {target:?}"
            );
        }
    }

    #[test]
    fn a_parsed_near_miss_reaches_the_pair_step_unchanged() {
        let lines = [
            ("GET", "/v1/h%65alth?x=1"),
            ("get", "/v1/health"),
            ("Get", "/v1/health"),
            ("post", "/v1/intake"),
            ("HEAD", "/v1/health"),
            ("GET", "/V1/Health"),
            ("GET", "/v1/health/"),
            ("GET", "//v1/health"),
            ("GET", "/v1/./health"),
            ("GET", "/v1/../v1/health"),
            ("GET", "/v1/health;x=1"),
            ("GET", "/v1%2Fhealth"),
            ("GET", "/v1/health?"),
        ];
        for (method, target) in lines {
            let parsed = head(format!("{method} {target} HTTP/1.1\r\nHost: h\r\n\r\n").as_bytes());
            assert_eq!((parsed.method(), parsed.target()), (method, target));
            assert_eq!(framing(&parsed), Ok(0), "{method} {target}");
            assert_eq!(
                Action::select(parsed.method(), parsed.target()),
                None,
                "{method} {target}"
            );
        }
    }

    #[test]
    fn each_near_miss_reads_the_refusal_through_a_wired_listener_on_a_verified_connection() {
        use tod_listener_https::{Closed, Code, Outcome};
        let served = super::wired::served();
        let line = |method: &str, target: &str| {
            let lines =
                "Host: localhost\r\nx-tod-principal: arn:case:role/front\r\nContent-Length: 0";
            format!("{method} {target} HTTP/1.1\r\n{lines}\r\n\r\n").into_bytes()
        };
        let admitted = tod_listener_https::Answer {
            code: tod_listener_https::Code::Ok,
            body: b"{}".to_vec(),
        };
        let pairs = [
            ("POST", "/v1/intake"),
            ("GET", "/v1/health"),
            ("GET", "/v1/reports"),
            ("POST", "/v1/operator"),
        ];
        for (method, target) in pairs {
            let (outcome, answer) = super::wired::exchange(&served, &line(method, target));
            assert_eq!(outcome, Outcome::Answered(Code::Ok), "{method} {target}");
            assert_eq!(answer, admitted.bytes(), "the control: {method} {target}");
        }
        let mut unparsed = Vec::new();
        for (method, target) in MISSES {
            let request = line(method, target);
            let (outcome, answer) = super::wired::exchange(&served, &request);
            match outcome {
                Outcome::Refused => assert_eq!(answer, REFUSAL, "{method:?} {target:?}"),
                Outcome::Closed(Closed::Head(HeadError::Malformed)) => {
                    assert!(answer.is_empty(), "{method:?} {target:?}: no HTTP byte");
                    unparsed.push((method, target));
                }
                other => panic!("{method:?} {target:?}: unexpected listener outcome {other:?}"),
            }
        }
        let spaced = [
            ("GET", "/v1/health "),
            ("GET", ""),
            ("", "/v1/health"),
            ("GET", " /v1/health"),
            ("GET ", "/v1/health"),
            (" GET", "/v1/health"),
            ("GET", "/v1/health\t"),
        ];
        assert_eq!(
            unparsed, spaced,
            "the near misses whose request line no head holds"
        );
        let refused = u64::try_from(MISSES.len() - unparsed.len()).expect("a count");
        let read = served.refusals.read();
        assert_eq!((read.direct, read.verified), (0, refused));
        let calls = served.calls.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(calls, 4, "the handler ran for the four pairs alone");
    }

    #[test]
    fn each_near_miss_reads_the_refusal_from_the_bound_workers_of_a_wired_listener() {
        let served = super::wired::workers();
        let line = |method: &str, target: &str| {
            let lines =
                "Host: localhost\r\nx-tod-principal: arn:case:role/front\r\nContent-Length: 0";
            format!("{method} {target} HTTP/1.1\r\n{lines}\r\n\r\n").into_bytes()
        };
        let admitted = tod_listener_https::Answer {
            code: tod_listener_https::Code::Ok,
            body: b"{}".to_vec(),
        };
        let pairs = [
            ("POST", "/v1/intake"),
            ("GET", "/v1/health"),
            ("GET", "/v1/reports"),
            ("POST", "/v1/operator"),
        ];
        for (method, target) in pairs {
            let answer = super::wired::answer(&served, &line(method, target));
            assert_eq!(answer, admitted.bytes(), "the control: {method} {target}");
        }
        let mut unparsed = Vec::new();
        for (method, target) in MISSES {
            let request = line(method, target);
            let answer = super::wired::answer(&served, &request);
            match read_head(&mut &request[..]) {
                Ok(_) => assert_eq!(answer, REFUSAL, "{method:?} {target:?}"),
                Err(error) => {
                    let closed = (error, answer.as_slice());
                    let shown = format!("{method:?} {target:?}");
                    assert_eq!(
                        closed,
                        (HeadError::Malformed, &b""[..]),
                        "{shown}: no HTTP byte"
                    );
                    unparsed.push((method, target));
                }
            }
        }
        let spaced = [
            ("GET", "/v1/health "),
            ("GET", ""),
            ("", "/v1/health"),
            ("GET", " /v1/health"),
            ("GET ", "/v1/health"),
            (" GET", "/v1/health"),
            ("GET", "/v1/health\t"),
        ];
        assert_eq!(
            unparsed, spaced,
            "the near misses whose request line no head holds"
        );
        let refused = u64::try_from(MISSES.len() - unparsed.len()).expect("a count");
        let read = served.refusals.read();
        assert_eq!((read.direct, read.verified), (0, refused));
        let calls = served.calls.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(calls, 4, "the handler ran for the four pairs alone");
    }
}

mod ls_3_head_bounds_and_framing {
    use super::*;

    fn sized(total: usize) -> Vec<u8> {
        let (start, end) = (&b"GET /v1/health HTTP/1.1\r\nX-Pad: "[..], &b"\r\n\r\n"[..]);
        let pad = vec![b'a'; total - start.len() - end.len()];
        [start, &pad, end].concat()
    }

    fn with_headers(count: usize) -> Vec<u8> {
        let lines: String = (0..count).map(|at| format!("X-{at}: v\r\n")).collect();
        format!("GET /v1/health HTTP/1.1\r\n{lines}\r\n").into_bytes()
    }

    /// The fetched count includes any bytes the final fetch reads past the consumed prefix.
    fn chunked(bytes: &[u8], chunk: usize) -> (Result<(), HeadError>, usize, usize) {
        let mut reader = Chunked::new(bytes, chunk);
        let read = read_head(&mut reader).map(|_| ());
        (read, reader.given, reader.fetched)
    }

    fn fetched_for(len: usize, chunk: usize, consumed: usize) -> usize {
        let chunk = chunk.min(len);
        (consumed.div_ceil(chunk) * chunk).min(len)
    }

    #[test]
    fn the_bounds_stand_at_16_kib_and_64_headers() {
        assert_eq!((HEAD_BYTES, HEADERS), (16_384, 64));
    }

    #[test]
    fn a_head_of_16_kib_parses_and_one_byte_more_is_long() {
        for chunk in [1, 7, 4_096, usize::MAX] {
            let at = sized(HEAD_BYTES);
            assert_eq!(at.len(), HEAD_BYTES);
            let read = chunked(&at, chunk);
            assert_eq!(read, (Ok(()), HEAD_BYTES, HEAD_BYTES), "chunk {chunk}");
            let past = sized(HEAD_BYTES + 1);
            let read = chunked(&past, chunk);
            let fetched = fetched_for(past.len(), chunk, HEAD_BYTES);
            let long = (Err(HeadError::Long), HEAD_BYTES, fetched);
            assert_eq!(read, long, "chunk {chunk}");
        }
    }

    #[test]
    fn sixty_four_headers_parse_and_sixty_five_are_many() {
        let at = with_headers(HEADERS);
        let parsed = head(&at);
        assert_eq!(parsed.values("x-63").count(), 1);
        assert_eq!(
            chunked(&with_headers(HEADERS + 1), usize::MAX).0,
            Err(HeadError::Many)
        );
    }

    #[test]
    fn a_stream_whose_head_never_ends_gives_16_kib_and_no_more() {
        for fill in [b'a', 0, b' ', b':'] {
            let bytes = vec![fill; 2 * HEAD_BYTES];
            for chunk in [1, 7, 4_096, HEAD_BYTES, usize::MAX] {
                let mut reader = Chunked::new(&bytes, chunk);
                let read = read_head(&mut reader).map(|_| ());
                assert_eq!(
                    (read, reader.given),
                    (Err(HeadError::Long), HEAD_BYTES),
                    "fill {fill} chunk {chunk}"
                );
                let fetches = HEAD_BYTES.div_ceil(chunk.min(bytes.len()));
                assert_eq!(
                    (reader.fetched, reader.reads),
                    (fetched_for(bytes.len(), chunk, HEAD_BYTES), fetches),
                    "fill {fill} chunk {chunk}: the bytes fetched and the fetches"
                );
            }
        }
    }

    #[test]
    fn bytes_that_no_head_holds_read_ended_at_the_streams_end_while_no_line_feed_came() {
        for bytes in [&[0_u8, 1, 2][..], b" ", b"\x16\x03\x01\x00\xa5\x01"] {
            assert_eq!(
                read_head(&mut &bytes[..]).err(),
                Some(HeadError::Ended),
                "{bytes:?}"
            );
        }
    }

    #[test]
    fn an_interrupted_read_is_made_again_and_another_failed_read_ends_the_head_with_its_kind() {
        struct Failing<'a> {
            bytes: &'a [u8],
            given: usize,
            reads: usize,
            kind: io::ErrorKind,
        }
        impl Read for Failing<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.reads += 1;
                if self.reads.is_multiple_of(2) {
                    return Err(self.kind.into());
                }
                let taken = buf.len().min(1).min(self.bytes.len() - self.given);
                buf[..taken].copy_from_slice(&self.bytes[self.given..self.given + taken]);
                self.given += taken;
                Ok(taken)
            }
        }
        let bytes = b"GET /v1/health HTTP/1.1\r\nHost: h\r\n\r\n";
        let failing = |kind| Failing {
            bytes,
            given: 0,
            reads: 0,
            kind,
        };
        let mut interrupted = failing(io::ErrorKind::Interrupted);
        let parsed = read_head(&mut BufReader::new(&mut interrupted)).expect("the head parses");
        assert_eq!((parsed.method(), parsed.target()), ("GET", "/v1/health"));
        assert_eq!(interrupted.given, bytes.len());
        assert_eq!(interrupted.reads, 2 * bytes.len() - 1);
        for kind in [
            io::ErrorKind::ConnectionReset,
            io::ErrorKind::TimedOut,
            io::ErrorKind::WouldBlock,
        ] {
            let mut stream = failing(kind);
            let read = read_head(&mut BufReader::new(&mut stream)).err();
            assert_eq!(read, Some(HeadError::Stream(kind)), "{kind:?}");
            assert_eq!((stream.reads, stream.given), (2, 1), "{kind:?}");
        }
        let mut cut = failing(io::ErrorKind::UnexpectedEof);
        assert_eq!(
            read_head(&mut BufReader::new(&mut cut)).err(),
            Some(HeadError::Ended)
        );
        assert_eq!((cut.reads, cut.given), (2, 1));
    }

    #[test]
    fn the_head_reader_leaves_the_whole_body_in_the_stream() {
        let request = b"POST /v1/intake HTTP/1.1\r\nContent-Length: 40\r\n\r\n";
        let body: Vec<u8> = (0..40).map(|at| b'A' + at).collect();
        let bytes = [&request[..], &body].concat();
        for chunk in [1, 5, 16, request.len(), bytes.len()] {
            let mut reader = Chunked::new(&bytes, chunk);
            let _ = read_head(&mut reader).expect("the head parses");
            assert_eq!(reader.reads, request.len().div_ceil(chunk), "chunk {chunk}");
            assert_eq!(&bytes[reader.given..], &body, "chunk {chunk}");
            let fetched = fetched_for(bytes.len(), chunk, request.len());
            assert_eq!(reader.fetched, fetched, "chunk {chunk}");
        }
    }

    #[test]
    fn leading_empty_lines_and_bare_line_feeds_parse_at_every_read_size() {
        let heads = [
            &b"\r\n\r\nPOST /v1/intake HTTP/1.1\r\nContent-Length: 3\r\n\r\nabc"[..],
            b"\n\nPOST /v1/intake HTTP/1.1\nContent-Length: 3\n\nabc",
            b"\r\n\nPOST /v1/intake HTTP/1.1\r\nContent-Length: 3\n\r\nabc",
        ];
        for bytes in heads {
            for chunk in 1..=bytes.len() {
                let mut reader = Chunked::new(bytes, chunk);
                let head = read_head(&mut reader).expect("the head parses");
                let shown = String::from_utf8_lossy(bytes);
                assert_eq!(
                    (head.method(), head.target()),
                    ("POST", "/v1/intake"),
                    "{shown:?} {chunk}"
                );
                assert_eq!(framing(&head), Ok(3), "{shown:?} {chunk}");
                assert_eq!(&bytes[reader.given..], b"abc", "{shown:?} {chunk}");
                let fetched = fetched_for(bytes.len(), chunk, bytes.len() - 3);
                assert_eq!(reader.fetched, fetched, "{shown:?} {chunk}");
            }
        }
        for chunk in [1, 7, usize::MAX] {
            let lines = vec![b'\n'; 2 * HEAD_BYTES];
            let read = chunked(&lines, chunk);
            let fetched = fetched_for(lines.len(), chunk, HEAD_BYTES);
            let long = (Err(HeadError::Long), HEAD_BYTES, fetched);
            assert_eq!(read, long, "chunk {chunk}");
        }
        let unended = b"\r\n\rX\r\n\r\n";
        assert_eq!(
            read_head(&mut &unended[..]).err(),
            Some(HeadError::Malformed)
        );
    }

    #[test]
    fn each_framing_fault_reads_its_fault_and_a_framed_head_its_length() {
        let table = [
            ("GET /v1/health HTTP/1.1\r\n\r\n", Ok(0)),
            (
                "POST /v1/intake HTTP/1.1\r\nContent-Length: 12\r\n\r\n",
                Ok(12),
            ),
            (
                "POST /v1/intake HTTP/1.1\r\ncontent-length: 007\r\n\r\n",
                Ok(7),
            ),
            (
                "POST /v1/intake HTTP/1.1\r\nContent-Length: 0\r\n\r\n",
                Ok(0),
            ),
            (
                "POST /v1/intake HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n",
                Err(Framing::TransferEncoding),
            ),
            (
                "POST /v1/intake HTTP/1.1\r\nTRANSFER-ENCODING: gzip\r\nContent-Length: 2\r\n\r\n",
                Err(Framing::TransferEncoding),
            ),
            (
                "POST /v1/intake HTTP/1.1\r\nContent-Length: 2\r\nContent-Length: 2\r\n\r\n",
                Err(Framing::RepeatedLength),
            ),
            (
                "POST /v1/intake HTTP/1.1\r\nContent-Length: 2\r\ncontent-length: 3\r\n\r\n",
                Err(Framing::RepeatedLength),
            ),
            (
                "POST /v1/intake HTTP/1.1\r\nContent-Length: abc\r\n\r\n",
                Err(Framing::Length),
            ),
            (
                "POST /v1/intake HTTP/1.1\r\nContent-Length:\r\n\r\n",
                Err(Framing::Length),
            ),
            (
                "POST /v1/intake HTTP/1.1\r\nContent-Length: +5\r\n\r\n",
                Err(Framing::Length),
            ),
            (
                "POST /v1/intake HTTP/1.1\r\nContent-Length: -1\r\n\r\n",
                Err(Framing::Length),
            ),
            (
                "POST /v1/intake HTTP/1.1\r\nContent-Length: 5, 5\r\n\r\n",
                Err(Framing::Length),
            ),
            (
                "POST /v1/intake HTTP/1.1\r\nContent-Length: 0x10\r\n\r\n",
                Err(Framing::Length),
            ),
            (
                "POST /v1/intake HTTP/1.1\r\nContent-Length: 18446744073709551616\r\n\r\n",
                Err(Framing::Length),
            ),
            ("OPTIONS * HTTP/1.1\r\n\r\n", Err(Framing::Target)),
            ("GET /v1/health#x HTTP/1.1\r\n\r\n", Err(Framing::Target)),
            ("GET /bad%2 HTTP/1.1\r\n\r\n", Err(Framing::Target)),
            ("GET /bad% HTTP/1.1\r\n\r\n", Err(Framing::Target)),
            ("GET /bad%zz HTTP/1.1\r\n\r\n", Err(Framing::Target)),
            ("GET /bad%2g HTTP/1.1\r\n\r\n", Err(Framing::Target)),
            ("GET /bad%g2 HTTP/1.1\r\n\r\n", Err(Framing::Target)),
            ("GET /bad%2/x HTTP/1.1\r\n\r\n", Err(Framing::Target)),
            ("GET /v1%2F%7e%41 HTTP/1.1\r\n\r\n", Ok(0)),
            ("GET /bad|path HTTP/1.1\r\n\r\n", Err(Framing::Target)),
            (
                "GET http://localhost/v1/health HTTP/1.1\r\n\r\n",
                Err(Framing::Target),
            ),
            (
                "CONNECT localhost:443 HTTP/1.1\r\n\r\n",
                Err(Framing::Target),
            ),
        ];
        for (bytes, expected) in table {
            assert_eq!(framing(&head(bytes.as_bytes())), expected, "{bytes:?}");
        }
    }

    #[test]
    fn a_head_with_two_framing_faults_reads_the_fault_that_framing_judges_first() {
        let table = [
            (
                "OPTIONS * HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n",
                Framing::Target,
            ),
            (
                "OPTIONS * HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 1\r\n\r\n",
                Framing::Target,
            ),
            (
                "OPTIONS * HTTP/1.1\r\nContent-Length: abc\r\n\r\n",
                Framing::Target,
            ),
            (
                "POST /v1/intake HTTP/1.1\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\nContent-Length: 1\r\n\r\n",
                Framing::TransferEncoding,
            ),
            (
                "POST /v1/intake HTTP/1.1\r\nContent-Length: abc\r\nTransfer-Encoding: chunked\r\n\r\n",
                Framing::TransferEncoding,
            ),
            (
                "POST /v1/intake HTTP/1.1\r\nContent-Length: abc\r\nContent-Length: 1\r\n\r\n",
                Framing::RepeatedLength,
            ),
            (
                "POST /v1/intake HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: abc\r\n\r\n",
                Framing::RepeatedLength,
            ),
        ];
        for (bytes, expected) in table {
            assert_eq!(framing(&head(bytes.as_bytes())), Err(expected), "{bytes:?}");
        }
    }

    #[test]
    fn a_head_that_does_not_parse_is_malformed_and_a_stream_that_ends_inside_it_ended() {
        let malformed = [
            &b"GET /v1/health HTTP/9.9\r\n\r\n"[..],
            b"GET /v1/health HTTP/1.1\r\nX Y: z\r\n\r\n",
            b"GET /v1/health HTTP/1.1\r\nX: a\x00b\r\n\r\n",
            b"\x16\x03\x01\x00\xa5\x01\x00\x00\xa1\x03\x03\n",
        ];
        for bytes in malformed {
            let read = read_head(&mut &bytes[..]).err();
            assert_eq!(read, Some(HeadError::Malformed), "{bytes:?}");
        }
        let cut = b"GET /v1/health HTTP/1.1\r\nHost: h\r\n";
        assert_eq!(read_head(&mut &cut[..]).err(), Some(HeadError::Ended));
    }
}

mod wired {
    use std::io::{self, Read, Write};
    use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, mpsc};
    use std::time::{Duration, Instant};

    use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
    use rustls::pki_types::{PrivatePkcs8KeyDer, ServerName};
    use rustls::version::TLS13;
    use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
    use tod_listener_https::{Answer, Code, Gate, Handler, Listener, Outcome, Refusals, Serving};

    /// `GUARD` bounds each wait of `exchange`: the connect, the accept, each read and write of the probe, and the
    /// receipt of the listener's outcome.
    const GUARD: Duration = Duration::from_secs(60);

    pub(super) struct Served {
        listener: Arc<Listener>,
        socket: TcpListener,
        handler: Arc<Handler>,
        config: Arc<ClientConfig>,
        pub(super) refusals: Refusals,
        pub(super) calls: Arc<AtomicUsize>,
    }

    /// The gate trusts the client's self-signed `front` certificate.
    pub(super) fn served() -> Served {
        let authority_key = KeyPair::generate().expect("a key");
        let mut authority = CertificateParams::new(Vec::new()).expect("parameters");
        authority.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let authority_cert = authority
            .self_signed(&authority_key)
            .expect("the authority");
        let leaf_key = KeyPair::generate().expect("a key");
        let leaf = CertificateParams::new(vec!["localhost".to_owned()]).expect("parameters");
        let leaf = leaf
            .signed_by(&leaf_key, &Issuer::new(authority, authority_key))
            .expect("the leaf");
        let front_key = KeyPair::generate().expect("a key");
        let front = CertificateParams::default()
            .self_signed(&front_key)
            .expect("the front");
        let gate = Gate::anchored(&front.pem()).expect("the trust anchor");
        let refusals = gate.refusals();
        let chain = leaf.pem() + &authority_cert.pem();
        let listener =
            Listener::new(&leaf_key.serialize_pem(), &chain, gate).expect("the listener");
        let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a bind on loopback");
        socket
            .set_nonblocking(true)
            .expect("an accept that returns at once");
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let handler: Handler = Box::new(move |admission, _| {
            assert_eq!(admission.principal(), "arn:case:role/front");
            counted.fetch_add(1, Ordering::SeqCst);
            Answer {
                code: Code::Ok,
                body: b"{}".to_vec(),
            }
        });
        let mut roots = RootCertStore::empty();
        roots
            .add(authority_cert.der().clone())
            .expect("the authority");
        #[expect(
            deprecated,
            reason = "the case's client runs on the listener's one provider"
        )]
        let ring = Arc::new(rustls::crypto::ring::default_provider());
        let key = PrivatePkcs8KeyDer::from(front_key.serialize_der());
        let config = ClientConfig::builder_with_provider(ring)
            .with_protocol_versions(&[&TLS13])
            .expect("the version")
            .with_root_certificates(roots)
            .with_client_auth_cert(vec![front.der().clone()], key.into())
            .expect("the client's certificate");
        Served {
            listener: Arc::new(listener),
            socket,
            handler: Arc::new(handler),
            config: Arc::new(config),
            refusals,
            calls,
        }
    }

    /// `accepted` relies on `served` setting the listener to nonblocking mode so it can check the accept deadline.
    fn accepted(socket: &TcpListener) -> TcpStream {
        let deadline = Instant::now() + GUARD;
        loop {
            match socket.accept() {
                Ok((peer, _)) => {
                    peer.set_nonblocking(false).expect("a blocking peer");
                    return peer;
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    assert!(
                        Instant::now() < deadline,
                        "no probe connection reached the accept inside the guard"
                    );
                    std::thread::yield_now();
                }
                Err(error) => panic!("the probe connection: {error}"),
            }
        }
    }

    /// `exchange` runs `Listener::connection` on a detached thread and waits up to `GUARD` for its outcome. A
    /// receive timeout fails the case.
    pub(super) fn exchange(served: &Served, request: &[u8]) -> (Outcome, Vec<u8>) {
        let name = ServerName::try_from("localhost").expect("a name");
        let tls = ClientConnection::new(Arc::clone(&served.config), name).expect("a client");
        let address = served.socket.local_addr().expect("the bound address");
        let socket = TcpStream::connect_timeout(&address, GUARD).expect("a connection");
        let peer = accepted(&served.socket);
        let guard = Some(GUARD);
        socket
            .set_read_timeout(guard)
            .expect("the probe's hang guard");
        socket
            .set_write_timeout(guard)
            .expect("the probe's hang guard");
        let (listener, handler) = (Arc::clone(&served.listener), Arc::clone(&served.handler));
        let (sender, outcome) = mpsc::channel();
        std::thread::spawn(move || {
            let outcome = listener.connection(peer, Instant::now(), &Instant::now, &handler);
            let _ = sender.send(outcome);
        });
        let mut stream = StreamOwned::new(tls, socket);
        stream.write_all(request).expect("write request");
        stream.flush().expect("flush request");
        let mut answer = Vec::new();
        let read = stream
            .read_to_end(&mut answer)
            .map_err(|error| error.kind());
        let late = matches!(
            read,
            Err(io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
        );
        assert!(!late, "the probe ran past its hang guard");
        let outcome = outcome.recv_timeout(GUARD);
        (
            outcome.expect("the listener returned inside the guard"),
            answer,
        )
    }

    pub(super) struct Workers {
        _serving: Serving,
        address: SocketAddr,
        config: Arc<ClientConfig>,
        pub(super) refusals: Refusals,
        pub(super) calls: Arc<AtomicUsize>,
    }

    pub(super) fn workers() -> Workers {
        let Served {
            listener,
            socket,
            handler,
            config,
            refusals,
            calls,
        } = served();
        drop(socket);
        let listener = Arc::into_inner(listener).expect("the listener's one holder");
        let handler = Arc::into_inner(handler).expect("the handler's one holder");
        let bound = listener
            .bind(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
            .expect("a bind on loopback");
        let address = bound.address();
        let serving = bound.serve(handler).expect("the workers start");
        Workers {
            _serving: serving,
            address,
            config,
            refusals,
            calls,
        }
    }

    pub(super) fn answer(served: &Workers, request: &[u8]) -> Vec<u8> {
        let name = ServerName::try_from("localhost").expect("a name");
        let tls = ClientConnection::new(Arc::clone(&served.config), name).expect("a client");
        let socket = TcpStream::connect_timeout(&served.address, GUARD).expect("a connection");
        let guard = Some(GUARD);
        socket
            .set_read_timeout(guard)
            .expect("the probe's hang guard");
        socket
            .set_write_timeout(guard)
            .expect("the probe's hang guard");
        let mut stream = StreamOwned::new(tls, socket);
        stream.write_all(request).expect("write request");
        stream.flush().expect("flush request");
        let mut answer = Vec::new();
        let read = stream
            .read_to_end(&mut answer)
            .map_err(|error| error.kind());
        let late = matches!(
            read,
            Err(io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
        );
        assert!(!late, "the probe ran past its hang guard");
        answer
    }
}
