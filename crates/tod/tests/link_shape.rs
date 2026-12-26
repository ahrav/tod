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
            r#"{"max_tokens":999,"anthropic_version":0}"#,
            r#"{"max_tokens":999,"anthropic_version":"bedrock-2023-05-31"}"#,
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
        "{\u{c}}",
        "{\"a\"\u{c}:1}",
        "{\"a\":\u{c}1}",
    ];
    for body in twice.into_iter().chain(malformed) {
        assert_eq!(shape(body.as_bytes()), None, "{body}");
    }
    assert_eq!(shape(b"{\"a\":\"\xff\"}"), None, "no UTF-8");
}

const OPTION: &str = "--output-limit";

fn words(word: &str, set: &[&str]) -> Vec<OsString> {
    let line = [&[word, "s", "w"], set, &["--", "/bin/p", OPTION, "7"]].concat();
    line.into_iter().map(OsString::from).collect()
}

#[test]
fn the_limit_option_stands_between_the_working_place_and_the_first_pair() {
    for (set, limit, pair) in [
        (&[OPTION, "2000", "A=1"][..], Some(2000), ("A", "1")),
        (&[OPTION, "4294967295", "A=1"], Some(u32::MAX), ("A", "1")),
        (&["--output-limit=2000"], None, (OPTION, "2000")),
    ] {
        let Ok(Line::Link(link)) = line(words("link", set)) else {
            panic!("{set:?} is refused");
        };
        assert_eq!(link.limit.map(NonZeroU32::get), limit, "{set:?}");
        assert_eq!(link.pairs, [(pair.0.into(), pair.1.into())], "{set:?}");
        assert_eq!(link.words, [OPTION, "7"], "{set:?}");
        let given = words("peer", set);
        assert_eq!(line(given.clone()), Ok(Line::Peer(given[1..].to_vec())));
    }
}

#[test]
fn a_limit_option_out_of_its_form_or_its_place_is_refused() {
    for set in [
        &[OPTION, "0"][..],
        &[OPTION, "+5"],
        &[OPTION, "02000"],
        &[OPTION, "4294967296"],
        &[OPTION],
        &[OPTION, "2000", OPTION, "2000"],
        &["A=1", OPTION, "2000"],
    ] {
        assert_eq!(line(words("link", set)), Err(LINK_USAGE), "{set:?}");
        assert_eq!(line(words("peer", set)), Err(PEER_USAGE), "{set:?}");
    }
}

const END: &str = r#""max_tokens":2000,"anthropic_version":"bedrock-2023-05-31"}"#;

#[test]
fn a_nested_object_that_holds_the_four_gives_the_body_none_of_them() {
    let inner = r#""metadata":{"model":"m","max_tokens":5,"stream":true,"anthropic_version":"v"}"#;
    assert_shaped(&format!("{{{inner}}}"), &format!("{{{inner},{END}"), false);
}

#[test]
fn a_body_with_no_member_gains_the_limit_and_the_version() {
    for body in ["{}", "{ }", "{\t\r\n}"] {
        assert_shaped(body, &format!("{{{END}"), false);
    }
}

#[test]
fn white_space_behind_a_colon_changes_no_reading_of_the_stream_or_the_limit() {
    for space in [" ", "\t", "\n", "\r"] {
        let body = format!("{{\"stream\":{space}true,\"max_tokens\":{space}7}}");
        let expected =
            format!("{{\"max_tokens\":{space}7,\"anthropic_version\":\"bedrock-2023-05-31\"}}");
        assert_shaped(&body, &expected, true);
    }
}

#[test]
fn a_limit_written_with_an_exponent_is_set_to_the_policys() {
    for asked in ["1e2", "1E2", "2e3", "1e0"] {
        let body = format!(r#"{{"max_tokens":{asked}}}"#);
        assert_shaped(&body, &format!("{{{END}"), false);
    }
}

#[test]
fn a_stream_member_that_is_no_true_asks_no_stream() {
    for value in ["1", "0", "null", r#""1""#, "[true]", r#"{"stream":true}"#] {
        let body = format!(r#"{{"stream":{value}}}"#);
        assert_shaped(&body, &format!("{{{END}"), false);
    }
}

#[test]
fn a_key_that_only_resembles_one_of_the_four_is_another_member() {
    let kept = r#""Model":"m","STREAM":true,"model_id":1,"stream_options":{"a":1},"max_tokens_to_sample":5,"Max_Tokens":6,"Anthropic_Version":"v""#;
    assert_shaped(&format!("{{{kept}}}"), &format!("{{{kept},{END}"), false);
}
