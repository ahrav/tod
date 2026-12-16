use std::io::{self, Read};

use tod_listener_https::{
    Action, Cause, Connection, Framing, HEAD_BYTES, HEADERS, Head, HeadError, framing, read_head,
    refusal,
};

const REFUSAL: &[u8] = b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

/// The exhaustive match makes each new `Cause` or `Framing` variant a compile error until `listed` handles it.
fn causes() -> Vec<Cause> {
    let all = [
        Cause::Unwired,
        Cause::Framing(Framing::Target),
        Cause::Framing(Framing::TransferEncoding),
        Cause::Framing(Framing::RepeatedLength),
        Cause::Framing(Framing::Length),
        Cause::Pair,
    ];
    let listed = |cause: Cause| match cause {
        Cause::Unwired => 0,
        Cause::Framing(Framing::Target) => 1,
        Cause::Framing(Framing::TransferEncoding) => 2,
        Cause::Framing(Framing::RepeatedLength) => 3,
        Cause::Framing(Framing::Length) => 4,
        Cause::Pair => 5,
    };
    for (at, cause) in all.iter().enumerate() {
        assert_eq!(listed(*cause), at, "{cause:?} stands once, in its place");
    }
    all.to_vec()
}

fn head(bytes: &[u8]) -> Head {
    let (head, _) = read_head(&mut &bytes[..])
        .unwrap_or_else(|error| panic!("{:?} parses: {error:?}", String::from_utf8_lossy(bytes)));
    head
}

struct Chunked<'a> {
    bytes: &'a [u8],
    chunk: usize,
    given: usize,
    reads: usize,
}

impl Read for Chunked<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.reads += 1;
        let taken = buf.len().min(self.chunk).min(self.bytes.len() - self.given);
        buf[..taken].copy_from_slice(&self.bytes[self.given..self.given + taken]);
        self.given += taken;
        Ok(taken)
    }
}

mod gt_2_one_refusal {
    use super::*;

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

    #[test]
    fn each_near_miss_selects_no_action() {
        let misses = [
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
        ];
        for (method, target) in misses {
            assert_eq!(
                Action::select(method, target),
                None,
                "{method:?} {target:?}"
            );
        }
    }

    #[test]
    fn a_parsed_near_miss_reaches_the_pair_step_unchanged() {
        let parsed = head(b"GET /v1/h%65alth?x=1 HTTP/1.1\r\nHost: h\r\n\r\n");
        assert_eq!(
            (parsed.method(), parsed.target()),
            ("GET", "/v1/h%65alth?x=1")
        );
        assert_eq!(framing(&parsed), Ok(0));
        assert_eq!(Action::select(parsed.method(), parsed.target()), None);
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

    fn chunked(bytes: &[u8], chunk: usize) -> (Result<usize, HeadError>, usize) {
        let mut reader = Chunked {
            bytes,
            chunk,
            given: 0,
            reads: 0,
        };
        let read = read_head(&mut reader).map(|(_, rest)| rest.len());
        (read, reader.given)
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
            assert_eq!(chunked(&at, chunk), (Ok(0), HEAD_BYTES), "chunk {chunk}");
            let past = sized(HEAD_BYTES + 1);
            let read = chunked(&past, chunk);
            assert_eq!(read, (Err(HeadError::Long), HEAD_BYTES), "chunk {chunk}");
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
        struct Endless(usize);
        impl Read for Endless {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let given = buf.len().min(2 * HEAD_BYTES - self.0);
                buf[..given].fill(b'a');
                self.0 += given;
                Ok(given)
            }
        }
        let mut endless = Endless(0);
        assert_eq!(read_head(&mut endless).err(), Some(HeadError::Long));
        assert_eq!(endless.0, HEAD_BYTES);
    }

    #[test]
    fn no_read_follows_the_read_that_ends_the_head() {
        let request = b"POST /v1/intake HTTP/1.1\r\nContent-Length: 40\r\n\r\n";
        let body: Vec<u8> = (0..40).map(|at| b'A' + at).collect();
        let bytes = [&request[..], &body].concat();
        for chunk in [1, 5, 16, request.len(), bytes.len()] {
            let mut reader = Chunked {
                bytes: &bytes,
                chunk,
                given: 0,
                reads: 0,
            };
            let (_, rest) = read_head(&mut reader).expect("the head parses");
            assert_eq!(reader.reads, request.len().div_ceil(chunk), "chunk {chunk}");
            assert_eq!(reader.given, request.len() + rest.len(), "chunk {chunk}");
            assert_eq!(rest, bytes[request.len()..reader.given], "chunk {chunk}");
            assert!(rest.len() < chunk.max(1), "chunk {chunk}: {}", rest.len());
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
                let mut reader = Chunked {
                    bytes,
                    chunk,
                    given: 0,
                    reads: 0,
                };
                let (head, rest) = read_head(&mut reader).expect("the head parses");
                let shown = String::from_utf8_lossy(bytes);
                assert_eq!(
                    (head.method(), head.target()),
                    ("POST", "/v1/intake"),
                    "{shown:?} {chunk}"
                );
                assert_eq!(framing(&head), Ok(3), "{shown:?} {chunk}");
                let end = bytes.len() - 3;
                assert_eq!(rest, bytes[end..reader.given], "{shown:?} {chunk}");
            }
        }
        for chunk in [1, 7, usize::MAX] {
            let lines = vec![b'\n'; 2 * HEAD_BYTES];
            let read = chunked(&lines, chunk);
            assert_eq!(read, (Err(HeadError::Long), HEAD_BYTES), "chunk {chunk}");
        }
        let unended = b"\r\n\rX\r\n\r\n";
        assert_eq!(
            read_head(&mut &unended[..]).err(),
            Some(HeadError::Malformed)
        );
    }

    #[test]
    fn each_framing_fault_reads_its_fault_and_a_framed_head_its_length() {
        let table: [(&str, Result<u64, Framing>); 18] = [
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
