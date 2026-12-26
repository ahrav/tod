use std::ffi::OsString;
use std::num::NonZeroU32;

use tod::cli::{LINK_USAGE, Line, PEER_USAGE, line};
use tod::link::shape::{Shaped, shaped};

const TOKENS: u32 = 2000;

fn shape(body: &[u8]) -> Option<Shaped> {
    shaped(body, NonZeroU32::new(TOKENS).expect("a limit above 0"))
}

fn assert_shaped(body: &str, expected: &str, streamed: bool) {
    let found = shape(body.as_bytes()).unwrap_or_else(|| panic!("{body} is refused"));
    let text = String::from_utf8(found.body).expect("a text");
    assert_eq!((&*text, found.streamed), (expected, streamed), "{body}");
}

#[test]
fn the_model_and_the_stream_leave_and_the_limit_and_the_version_are_set() {
    for (body, expected, streamed) in [
        (
            r#"{"model":"other","max_tokens":64000,"stream":true,"messages":[]}"#,
            r#"{"max_tokens":2000,"messages":[],"anthropic_version":"bedrock-2023-05-31"}"#,
            true,
        ),
        (
            r#"{"anthropic_version":"2023-06-01","max_tokens":1,"stream":false}"#,
            r#"{"anthropic_version":"bedrock-2023-05-31","max_tokens":1}"#,
            false,
        ),
        (
            r#"{"system":"s","stream":"true"}"#,
            r#"{"system":"s","max_tokens":2000,"anthropic_version":"bedrock-2023-05-31"}"#,
            false,
        ),
        (
            " {\"model\":null}\n",
            r#"{"max_tokens":2000,"anthropic_version":"bedrock-2023-05-31"}"#,
            false,
        ),
    ] {
        assert_shaped(body, expected, streamed);
    }
}

#[test]
fn a_limit_that_is_no_integer_from_1_to_the_policys_is_set_to_the_policys() {
    for asked in [
        "0",
        "-1",
        "1.0",
        "4294967297",
        "18446744073709551617",
        r#""5""#,
        "2001",
    ] {
        let body = format!(r#"{{"max_tokens":{asked},"anthropic_version":0}}"#);
        let expected = r#"{"max_tokens":2000,"anthropic_version":"bedrock-2023-05-31"}"#;
        assert_shaped(&body, expected, false);
    }
}

#[test]
fn a_key_is_compared_as_a_reader_decodes_it() {
    assert_shaped(
        r#"{"mod\u0065l":"m","str\u0065am":true,"max\u005ftokens":9000,"\u0061nthropic_version":1}"#,
        r#"{"max\u005ftokens":2000,"\u0061nthropic_version":"bedrock-2023-05-31"}"#,
        true,
    );
}

#[test]
fn every_other_member_keeps_its_bytes_and_its_place() {
    let messages = r#""messages" : [ { "model" : "inner" , "stream":true,"max_tokens":9 } ] "#;
    let rest =
        "\"z\"\t:1.50 , \"s\":\"\\ud83d\", \"a\": \"\\u0061 } , \\\" { \u{e9}\" ,\"z\":2\r\n";
    let body = format!("{{ {messages},\n \"model\" : \"m\" , {rest}}}");
    let end = r#","max_tokens":2000,"anthropic_version":"bedrock-2023-05-31"}"#;
    assert_shaped(&body, &format!("{{ {messages}, {rest}{end}"), false);
    let deep = format!(r#""a":{}{}"#, "[".repeat(200_000), "]".repeat(200_000));
    assert_shaped(&format!("{{{deep}}}"), &format!("{{{deep}{end}"), false);
}

#[test]
fn a_body_that_is_no_one_object_or_holds_one_of_the_four_twice_is_refused() {
    let twice = [
        r#"{"model":"a","model":"a"}"#,
        r#"{"max_tokens":1,"a":2,"max_tokens":1}"#,
        r#"{"stream":true,"stream":true}"#,
        r#"{"anthropic_version":"a","anthropic_version":"a"}"#,
        r#"{"model":"a","mod\u0065l":"a"}"#,
    ];
    let malformed = [
        "[]",
        r#"{"a":1}{"b":2}"#,
        r#"{"a":1,}"#,
        r#"{"a":1 "b":2}"#,
        r#"{"a" 1}"#,
        r#"{"a":[1}"#,
        r#"{"a":1"#,
        r#"{"\ud83d":1}"#,
        "{\"a\":\"\n\"}",
        "{\"a\":\"x\"\u{c}}",
        "{}\u{c}",
    ];
    for body in twice.into_iter().chain(malformed) {
        assert_eq!(shape(body.as_bytes()), None, "{body}");
    }
    assert_eq!(shape(b"{\"a\":\"\xff\"}"), None, "no UTF-8");
}

fn words(word: &str, set: &[&str]) -> Vec<OsString> {
    let line = [&[word, "s", "w"], set, &["--", "/bin/p", "=output-limit=7"]].concat();
    line.into_iter().map(OsString::from).collect()
}

#[test]
fn the_limit_word_stands_between_the_working_place_and_the_first_pair() {
    let pairs = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
        let owned = pairs.iter().copied();
        owned
            .map(|(name, value)| (name.into(), value.into()))
            .collect()
    };
    for (set, limit, expected) in [
        (
            &["=output-limit=2000", "A=1"][..],
            Some(2000),
            pairs(&[("A", "1")]),
        ),
        (
            &["output-limit=2000"],
            None,
            pairs(&[("output-limit", "2000")]),
        ),
    ] {
        let Ok(Line::Link(link)) = line(words("link", set)) else {
            panic!("{set:?} is refused");
        };
        assert_eq!(link.limit.map(NonZeroU32::get), limit, "{set:?}");
        assert_eq!(link.pairs, expected, "{set:?}");
        assert_eq!(link.words, ["=output-limit=7"], "{set:?}");
        let given = words("peer", set);
        assert_eq!(line(given.clone()), Ok(Line::Peer(given[1..].to_vec())));
    }
}

#[test]
fn a_limit_word_out_of_its_form_or_its_place_is_refused() {
    let limit = "=output-limit=2000";
    for set in [
        &["=output-limit=0"][..],
        &["=output-limit=+5"],
        &["=output-limit=02000"],
        &["=output-limit=4294967296"],
        &[limit, limit],
        &["A=1", limit],
    ] {
        assert_eq!(line(words("link", set)), Err(LINK_USAGE), "{set:?}");
        assert_eq!(line(words("peer", set)), Err(PEER_USAGE), "{set:?}");
    }
}
