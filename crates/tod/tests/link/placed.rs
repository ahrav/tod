use std::io::{Read, Write};
use std::net::TcpStream;

use tod::link::{BODY_MAX, LinkFrame, TurnEnd, write_answer};

use super::agent::{self, Act, STREAM_REQUEST as ASKED};
use super::support::Case;
use super::{
    DOCUMENT, Linked, REFUSED, TOO_LARGE, assert_answer, closed, expected_end, fifo, guarded,
    place, placed, post, within,
};

const LIMIT: [&str; 2] = ["--output-limit", "2000"];
const SHAPED: &str =
    r#"{"max_tokens":2000,"messages":[],"anthropic_version":"bedrock-2023-05-31"}"#;
const ANSWER: &str = r#"{"content":[{"type":"text","text":"é"}],"usage":{"output_tokens":3}}"#;
const STREAM: &str = r#"event: message_start
data: {"type":"message_start","message":{"content":[],"usage":{"output_tokens":1}}}

event: content_block_start
data: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}

event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"é"}}

event: content_block_stop
data: {"type":"content_block_stop","index":0}

event: message_delta
data: {"type":"message_delta","delta":{},"usage":{"output_tokens":3}}

event: message_stop
data: {"type":"message_stop"}

"#;

fn linked(name: &str, limit: &[&str], acts: &[Act]) -> Linked {
    let case = Case::new(name);
    let mut link = placed(&case);
    link.args(limit).args(agent::pairs()).arg("--");
    link.args(agent::words("agent", &fifo(&case), acts));
    Linked::of(case, link)
}

fn call(linked: &Linked, body: &str) {
    assert_eq!(linked.frame(), LinkFrame::Call(body.into()));
}

fn whole(mut stream: TcpStream) -> String {
    let mut answer = String::new();
    stream.read_to_string(&mut answer).expect("the answer");
    answer
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_call_is_shaped_and_streamed_with_the_limit_word_and_crosses_as_it_came_without_it() {
    for (limit, framed, read) in [(&LIMIT[..], SHAPED, STREAM), (&[], ASKED, ANSWER)] {
        let acts = [
            Act::Post {
                body: ASKED.to_owned(),
                answer: read.to_owned(),
            },
            Act::Result(DOCUMENT.to_owned()),
            Act::End("end_turn".to_owned()),
        ];
        let mut linked = linked("link-placed", limit, &acts);
        let fifo = guarded("the program's start", &linked.fifo);
        call(&linked, framed);
        write_answer(&mut linked.input, ANSWER.as_bytes()).expect("the answer frame");
        assert_eq!(linked.frame(), expected_end(TurnEnd::EndTurn, DOCUMENT));
        closed(&linked.frames);
        Linked::gone(fifo);
        assert_eq!(linked.child.ended().status.code(), Some(0));
        linked.case.finish();
    }
}

struct Listening {
    linked: Linked,
    port: u16,
}

impl Listening {
    fn new(name: &str) -> Self {
        let first = Act::Post {
            body: ASKED.to_owned(),
            answer: "first".to_owned(),
        };
        let mut linked = linked(name, &LIMIT, &[first, Act::Wait, Act::Hang]);
        call(&linked, SHAPED);
        let report = agent::read_report(&place(&linked.case));
        write_answer(&mut linked.input, b"first").expect("the answer frame");
        let word = report
            .args
            .last()
            .and_then(|word| word.strip_prefix("port="));
        let port = word.expect("the port's word").parse().expect("a port");
        Self { linked, port }
    }

    fn posted(&self, body: &str) -> TcpStream {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).expect("a connection");
        let request = post(body.len()) + body;
        stream.write_all(request.as_bytes()).expect("the request");
        stream
    }

    fn answer(&mut self, answer: &str) {
        write_answer(&mut self.linked.input, answer.as_bytes()).expect("the answer frame");
    }
}

fn assert_stream(stream: TcpStream) {
    let length = STREAM.len();
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
    );
    assert_eq!(whole(stream), format!("{head}{STREAM}"));
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_stream_goes_to_the_request_that_asked_it_and_a_refused_call_closes_with_no_answer() {
    within(|| {
        let mut listening = Listening::new("link-placed-listener");
        let first = listening.posted(ASKED);
        let second = listening.posted(r#"{"second":1,"stream":false}"#);
        call(&listening.linked, SHAPED);
        listening.answer(ANSWER);
        assert_stream(first);
        let shaped = r#"{"second":1,"max_tokens":2000,"anthropic_version":"bedrock-2023-05-31"}"#;
        call(&listening.linked, shaped);
        listening.answer(ANSWER);
        assert_answer(&second, "200 OK", ANSWER.as_bytes());
        let error = r#"{"type":"error","error":{"type":"api_error"}}"#;
        let asked = listening.posted(ASKED);
        call(&listening.linked, SHAPED);
        listening.answer(error);
        assert_answer(&asked, "200 OK", error.as_bytes());

        let refused = listening.posted(ASKED);
        call(&listening.linked, SHAPED);
        let linked = listening.linked;
        drop(linked.input);
        assert_eq!(whole(refused), "", "a refused call writes nothing");
        closed(&linked.frames);
        assert_eq!(linked.child.ended().status.code(), Some(1));
        linked.case.finish();
    });
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_body_that_does_not_shape_reads_its_document_and_the_next_request_is_served() {
    within(|| {
        let mut listening = Listening::new("link-placed-refused");
        let end = r#","max_tokens":2000,"anthropic_version":"bedrock-2023-05-31"}"#;
        let long = |more| format!(r#"{{"a":"{}""#, "x".repeat(BODY_MAX - 7 - end.len() + more));
        let twice = r#"{"model":1,"model":1}"#.to_owned();
        let mut held = Vec::new();
        for (body, status, document) in [
            (twice, "400 Bad Request", REFUSED),
            (long(1) + "}", "413 Content Too Large", TOO_LARGE),
        ] {
            let stream = listening.posted(&body);
            assert_answer(&stream, status, document.as_bytes());
            held.push(stream);
            let next = listening.posted(&(long(0) + "}"));
            let frame = listening.linked.frame();
            assert!(frame == LinkFrame::Call((long(0) + end).into()), "{status}");
            listening.answer("next");
            assert_answer(&next, "200 OK", b"next");
        }
        drop(listening.linked.input);
        closed(&listening.linked.frames);
        assert_eq!(listening.linked.child.ended().status.code(), Some(1));
        listening.linked.case.finish();
    });
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_body_that_is_json_and_no_object_reads_400_and_nothing_of_it_is_framed() {
    within(|| {
        let mut listening = Listening::new("link-placed-no-object");
        let asked = r#"{"second":1,"stream":false}"#;
        let shaped = r#"{"second":1,"max_tokens":2000,"anthropic_version":"bedrock-2023-05-31"}"#;
        for body in ["[]", r#""text""#, "7", "null", "true"] {
            let refused = listening.posted(body);
            let next = listening.posted(asked);
            call(&listening.linked, shaped);
            listening.answer("next");
            assert_answer(&refused, "400 Bad Request", REFUSED.as_bytes());
            assert_answer(&next, "200 OK", b"next");
        }
        drop(listening.linked.input);
        closed(&listening.linked.frames);
        assert_eq!(listening.linked.child.ended().status.code(), Some(1));
        listening.linked.case.finish();
    });
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_request_refused_on_its_head_has_its_stated_body_taken() {
    within(|| {
        let mut listening = Listening::new("link-placed-head");
        let head = post(BODY_MAX).replace("/messages", "/other");
        let mut stream = TcpStream::connect(("127.0.0.1", listening.port)).expect("a connection");
        stream.write_all(head.as_bytes()).expect("the head");
        assert_answer(&stream, "400 Bad Request", REFUSED.as_bytes());
        for part in vec![b'b'; BODY_MAX].chunks(4096) {
            stream.write_all(part).expect("the link takes the body");
        }
        drop(stream);
        let next = listening.posted(ASKED);
        call(&listening.linked, SHAPED);
        listening.answer("next");
        assert_answer(&next, "200 OK", b"next");
        drop(listening.linked.input);
        closed(&listening.linked.frames);
        assert_eq!(listening.linked.child.ended().status.code(), Some(1));
        listening.linked.case.finish();
    });
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_call_whose_frame_the_link_cannot_write_closes_its_connection_with_no_answer() {
    within(|| {
        let case = Case::new("link-placed-unframed");
        let first = Act::Post {
            body: ASKED.to_owned(),
            answer: "first".to_owned(),
        };
        let mut link = placed(&case);
        link.args(LIMIT).args(agent::pairs()).arg("--");
        link.args(agent::words(
            "agent",
            &fifo(&case),
            &[first, Act::Wait, Act::Hang],
        ));
        let super::Launched {
            child,
            mut input,
            mut output,
            fifo,
        } = super::launched(&case, link);
        let frame = tod::link::read_link(&mut output);
        assert!(
            frame == Ok(LinkFrame::Call(SHAPED.into())),
            "the first call"
        );
        let report = agent::read_report(&place(&case));
        write_answer(&mut input, b"first").expect("the answer frame");
        let word = report
            .args
            .last()
            .and_then(|word| word.strip_prefix("port="));
        let port: u16 = word.expect("the port's word").parse().expect("a port");
        drop(output);
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("a connection");
        let request = post(ASKED.len()) + ASKED;
        stream.write_all(request.as_bytes()).expect("the request");
        assert_eq!(
            whole(stream),
            "",
            "a call that is not framed writes nothing"
        );
        assert_eq!(child.ended().status.code(), Some(1));
        drop((input, fifo));
        case.finish();
    });
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_body_past_the_bound_reads_413_on_its_head_though_its_shaped_form_would_fit() {
    within(|| {
        let mut listening = Listening::new("link-placed-past");
        let long = format!(r#"{{"model":"{}"}}"#, "x".repeat(BODY_MAX + 1 - 12));
        assert_eq!(long.len(), BODY_MAX + 1);
        let asked = r#"{"second":1,"stream":false}"#;
        let shaped = r#"{"second":1,"max_tokens":2000,"anthropic_version":"bedrock-2023-05-31"}"#;
        let refused = listening.posted(&long);
        let next = listening.posted(asked);
        call(&listening.linked, shaped);
        listening.answer("next");
        assert_answer(&refused, "413 Content Too Large", TOO_LARGE.as_bytes());
        assert_answer(&next, "200 OK", b"next");
        drop(listening.linked.input);
        closed(&listening.linked.frames);
        assert_eq!(listening.linked.child.ended().status.code(), Some(1));
        listening.linked.case.finish();
    });
}
