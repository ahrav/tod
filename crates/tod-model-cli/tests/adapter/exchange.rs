use serde_json::{Value, json};
use tod_core::ports::model_access::{
    ModelAccess, ModelAnswer, ModelError, ModelFault, ModelRequest, StopReason, Usage,
};
use tod_core::records::InstructionVersion;
use tod_core::run::RunReply;
use tod_model_cli::{Ending, Exchange, MAX_ANSWER_LEN, ModelCli};

use crate::support::{
    ANSWER, LIMIT, NEEDED, REGIONS, Scripted, adapter, answered, forward, id, model,
};

const MARKER: &str = "marker-7f3a";

fn forwarded(exchange: Exchange) -> Result<ModelAnswer, ModelError> {
    let client = Scripted::new();
    client.ends(exchange);
    let outcome = forward(&adapter(&client, &REGIONS), 1, NEEDED.as_bytes());
    assert_eq!(client.sent().len(), 1, "one exchange");
    outcome
}

fn called(
    adapter: &ModelCli,
    draw: u128,
    prompt: &[u8],
    breakpoints: &[u64],
) -> Result<ModelAnswer, ModelError> {
    called_with(adapter, draw, prompt, breakpoints, LIMIT)
}

fn called_with(
    adapter: &ModelCli,
    draw: u128,
    prompt: &[u8],
    breakpoints: &[u64],
    max_output: u32,
) -> Result<ModelAnswer, ModelError> {
    let instructions = InstructionVersion::new("instructions-1").expect("a valid label");
    let request = ModelRequest {
        prompt,
        breakpoints,
        model: &model(),
        instructions: &instructions,
        max_output,
    };
    adapter.call(id(draw), &request)
}

fn sent_whole(body: &str) {
    let client = Scripted::new();
    assert!(
        forward(&adapter(&client, &REGIONS), 1, body.as_bytes()).is_ok(),
        "{body}"
    );
    let sent: Vec<_> = client.sent().into_iter().map(|sent| sent.body).collect();
    assert_eq!(sent, [body.as_bytes()], "{body}");
}

fn refused_unsent(body: &str) {
    let client = Scripted::new();
    let adapter = adapter(&client, &REGIONS);
    for (body, detail) in [
        (body, "the body is outside the form"),
        (NEEDED, "the correlation id is spent"),
    ] {
        let error = forward(&adapter, 1, body.as_bytes()).expect_err(body);
        let read = (error.fault(), error.detail());
        assert_eq!(read, (ModelFault::Invalid, detail), "{body}");
    }
    assert_eq!(client.sent(), [], "{body}");
    assert!(forward(&adapter, 2, NEEDED.as_bytes()).is_ok());
    assert_eq!(client.sent().len(), 1, "the control is sent");
}

fn answer(stop: &str, model: &str, usage: &str) -> Exchange {
    answered(format!(
        r#"{{"content":[],"stop_reason":"{stop}",{model}"usage":{{{usage}}}}}"#
    ))
}

#[test]
fn each_ending_without_an_answer_has_its_class_and_fixed_words() {
    use Ending::{Exited, Killed, NotStarted};
    use ModelFault as F;
    const LOCAL: &str = "the client did not start or refused its input";
    const LOGIN: &str = "the client found no credentials";
    const RATE: &str = "the service limited the rate";
    const NOT_READY: &str = "the service or its model was not ready";
    const REQUEST: &str = "the service refused the request";
    const CALLER: &str = "the service refused the caller";
    const FAILED: &str = "the service failed or gave an unknown error";
    const NO_ANSWER: &str = "the client left no answer the adapter accepts";
    let coded = |code: &str| {
        format!(
            "\n{{\n  \"Message\": \"{MARKER}\",\n  \"Code\": \"{code}\",\n  \"Type\": {{\"a\": [\"{MARKER}\"]}}\n}}\n"
        )
    };
    let throttled = coded("ThrottlingException");
    let code_alone = r#"{"Code":"ThrottlingException"}"#.to_owned();
    let bare = format!("{MARKER} ThrottlingException");
    let listed = format!("[{throttled}]");
    let served = |code, fault, detail| (Exited(254), coded(code), fault, detail);
    let rows = [
        (NotStarted, MARKER.to_owned(), F::Invalid, LOCAL),
        (Exited(252), throttled.clone(), F::Invalid, LOCAL),
        (Exited(253), throttled.clone(), F::Unauthorized, LOGIN),
        served("ThrottlingException", F::Throttled, RATE),
        served("TooManyRequestsException", F::Throttled, RATE),
        served("ServiceUnavailableException", F::Overloaded, NOT_READY),
        served("ModelNotReadyException", F::Overloaded, NOT_READY),
        served("ValidationException", F::Invalid, REQUEST),
        served("ResourceNotFoundException", F::Invalid, REQUEST),
        served("AccessDeniedException", F::Unauthorized, CALLER),
        served("ExpiredTokenException", F::Unauthorized, CALLER),
        served("UnrecognizedClientException", F::Unauthorized, CALLER),
        served("InvalidSignatureException", F::Unauthorized, CALLER),
        served(MARKER, F::Server, FAILED),
        (Exited(254), bare, F::Server, FAILED),
        (Exited(254), code_alone, F::Server, FAILED),
        (Exited(254), listed, F::Server, FAILED),
        (Exited(254), String::new(), F::Server, FAILED),
        (Exited(255), throttled.clone(), F::Unknown, NO_ANSWER),
        (Exited(1), throttled.clone(), F::Unknown, NO_ANSWER),
        (Killed, throttled.clone(), F::Unknown, NO_ANSWER),
        (Exited(0), throttled, F::Unknown, NO_ANSWER),
    ];
    let body = NEEDED.replace("hi", MARKER);
    for (ending, error, fault, detail) in rows {
        let output = if ending == Exited(0) { MARKER } else { ANSWER };
        let client = Scripted::new();
        let shown = format!("{ending:?} {error}");
        client.ends(Exchange {
            ending,
            output: output.as_bytes().to_vec(),
            error: Some(error.into_bytes()),
        });
        let adapter = adapter(&client, &REGIONS);
        let got = forward(&adapter, 1, body.as_bytes()).expect_err(&shown);
        assert_eq!((got.fault(), got.detail()), (fault, detail), "{shown}");
        assert_eq!(client.sent().len(), 1, "{shown}");

        client.ends(answered(ANSWER));
        let repeat = forward(&adapter, 1, NEEDED.as_bytes()).expect_err(&shown);
        let spent = (F::Invalid, "the correlation id is spent");
        assert_eq!((repeat.fault(), repeat.detail()), spent, "{shown}");
        assert_eq!(client.sent().len(), 1, "{shown}");
    }
}

#[test]
fn a_fault_between_two_good_entries_of_a_list_is_refused() {
    let turn = r#"{"role":"user","content":"hi"}"#;
    let text = r#"{"type":"text","text":"t"}"#;
    let tool = r#"{"name":"n","input_schema":{}}"#;
    let in_body = |member: &str| NEEDED.replace(r#""messages""#, member);
    let in_turn = |content: &str| NEEDED.replace(r#""hi""#, content);
    let result = r#"[{"type":"tool_result","tool_use_id":"u","content":[@]}]"#;
    for (body, good, faulty) in [
        (NEEDED.replace(turn, "@"), turn, r#"{"role":"user"}"#),
        (in_turn("[@]"), text, r#"{"type":"text"}"#),
        (in_turn(result), text, r#"{"type":"text"}"#),
        (
            in_body(r#""system":[@],"messages""#),
            text,
            r#"{"type":"text"}"#,
        ),
        (
            in_body(r#""tools":[@],"messages""#),
            tool,
            r#"{"name":"n"}"#,
        ),
    ] {
        sent_whole(&body.replace('@', &[good; 3].join(",")));
        refused_unsent(&body.replace('@', &[good, faulty, good].join(",")));
    }
}

#[test]
fn blocks_are_sent_up_to_the_readers_depth_and_refused_one_level_past_it() {
    let nested = |levels: usize| {
        let open = r#"{"type":"tool_result","tool_use_id":"u","content":["#.repeat(levels);
        let blocks = format!("[{open}{}]", "]}".repeat(levels));
        NEEDED.replace(r#""hi""#, &blocks)
    };
    sent_whole(&nested(61));
    refused_unsent(&nested(62));
}

#[test]
fn an_answer_counts_every_input_and_costs_at_most_its_quote() {
    let counted = r#""input_tokens":2,"cache_read_input_tokens":6,"cache_creation_input_tokens":1,"output_tokens":5,"further":{"input_tokens":3,"output_tokens":7},"word":"x""#;
    let read = forwarded(answer("end_turn", "", counted)).expect("an answer");
    let usage = Usage {
        input: 9,
        cached: 6,
        output: 5,
    };
    assert_eq!((read.usage, read.cost.billionths()), (usage, 510_000));

    let large = r#""input_tokens":1000000,"cache_read_input_tokens":null,"cache_creation_input_tokens":null,"output_tokens":5"#;
    let read = forwarded(answer("end_turn", "", large)).expect("an answer");
    let usage = Usage {
        input: 1_000_000,
        cached: 0,
        output: 5,
    };
    let quote = 15_000 * (3 * NEEDED.len() as u64 + 64) + 75_000 * u64::from(LIMIT);
    assert_eq!((read.usage, read.cost.billionths()), (usage, quote));
    let quoted = adapter(&Scripted::new(), &REGIONS).quote(&model(), NEEDED.len() as u64, LIMIT);
    assert_eq!(quoted.billionths(), quote);

    let widest = format!(
        r#""input_tokens":{0},"cache_read_input_tokens":{0},"cache_creation_input_tokens":{0},"output_tokens":{0}"#,
        u64::MAX
    );
    let read = forwarded(answer("end_turn", "", &widest)).expect("an answer");
    assert_eq!(
        (read.usage.input, read.cost.billionths()),
        (u64::MAX, quote)
    );

    let output = u64::MAX / 75_000 + 1;
    assert!(output.wrapping_mul(75_000) + 15_000 < quote);
    let long = format!(r#""input_tokens":1,"output_tokens":{output}"#);
    let read = forwarded(answer("end_turn", "", &long)).expect("an answer");
    let usage = Usage {
        input: 1,
        cached: 0,
        output,
    };
    assert_eq!((read.usage, read.cost.billionths()), (usage, quote));
}

#[test]
fn an_answer_at_its_quote_sets_no_mark_and_one_above_it_refuses_each_call_until_the_mark_leaves() {
    let client = Scripted::new();
    let adapter = adapter(&client, &REGIONS);
    let send = |draw| forward(&adapter, draw, NEEDED.as_bytes());
    let counts = |read: u64| {
        let input = format!(r#""input_tokens":0,"cache_read_input_tokens":{read}"#);
        let rest = r#""cache_creation_input_tokens":1,"output_tokens":16"#;
        client.ends(answer("end_turn", "", &format!("{input},{rest}")));
    };
    let input = 3 * NEEDED.len() as u64 + 64;
    let quote = 15_000 * input + 75_000 * u64::from(LIMIT);
    counts(input - 1);
    assert_eq!(send(1).unwrap().cost.billionths(), quote);
    assert_eq!(adapter.excess(), None);
    counts(input);
    assert_eq!(send(2).unwrap().cost.billionths(), quote, "a call is made");
    let over = format!(
        "an answer of {} input tokens to a body of {} bytes priced at {} billionths, above its quote of {quote}",
        input + 1,
        NEEDED.len(),
        quote + 15_000
    );
    for refused in [send(3), called(&adapter, 4, b"", &[])] {
        let error = refused.expect_err("no call");
        let detail = "an earlier answer was billed above its quote";
        assert_eq!(
            (error.fault(), error.detail()),
            (ModelFault::Invalid, detail)
        );
    }
    assert_eq!(client.sent().len(), 2);
    assert_eq!(adapter.excess(), Some(over));
    adapter.clear_excess();
    let cost = called(&adapter, 5, b"", &[]).unwrap().cost;
    let empty = adapter.quote(&model(), 0, LIMIT);
    assert_eq!(cost, empty, "a call above its quote is held to it too");
    assert!(adapter.excess().is_some());
}

/// A price under the quote sets no mark, also where the answer counts more input than the quote allows.
#[test]
fn more_input_than_allowed_at_a_price_under_the_quote_sets_no_mark() {
    let (client, input) = (Scripted::new(), 3 * NEEDED.len() + 65);
    let counts = format!(r#""input_tokens":{input},"output_tokens":1"#);
    client.ends(answer("end_turn", "", &counts));
    let adapter = adapter(&client, &REGIONS);
    assert!(forward(&adapter, 1, NEEDED.as_bytes()).is_ok());
    assert_eq!(adapter.excess(), None);
}

#[test]
fn a_quote_saturates() {
    let adapter = adapter(&Scripted::new(), &REGIONS);
    let quote = |len, limit| adapter.quote(&model(), len, limit).billionths();
    assert_eq!(quote(0, 0), 960_000);
    assert_eq!(quote(u64::MAX, 0), u64::MAX);
    assert_eq!(quote(u64::MAX / 3 + 1, 0), u64::MAX);
    assert_eq!(quote(u64::MAX / 15_000 - 64, u32::MAX), u64::MAX);
}

#[test]
fn an_answer_names_its_model_or_takes_the_model_asked() {
    let long = format!(r#""model":"{}","#, "m".repeat(257));
    for (named, want) in [
        (r#""model":"model-2","#, "model-2"),
        ("", "model-1"),
        (r#""model":null,"#, "model-1"),
        (r#""model":"","#, "model-1"),
        (long.as_str(), "model-1"),
    ] {
        let counts = r#""input_tokens":1,"output_tokens":1"#;
        let read = forwarded(answer("end_turn", named, counts)).expect(named);
        assert_eq!(read.model.as_str(), want, "{named}");
    }
}

#[test]
fn each_stop_word_has_its_reason_and_another_word_is_no_answer() {
    for (word, stop) in [
        ("end_turn", Some(StopReason::End)),
        ("stop_sequence", Some(StopReason::End)),
        ("tool_use", Some(StopReason::End)),
        ("max_tokens", Some(StopReason::OutputLimit)),
        (
            "model_context_window_exceeded",
            Some(StopReason::OutputLimit),
        ),
        ("refusal", Some(StopReason::Refused)),
        ("pause_turn", None),
    ] {
        let read = forwarded(answer(word, "", r#""input_tokens":1,"output_tokens":1"#));
        match stop {
            Some(stop) => assert_eq!(read.expect(word).stop, stop, "{word}"),
            None => assert_eq!(read.expect_err(word).fault(), ModelFault::Unknown, "{word}"),
        }
    }
}

#[test]
fn an_output_out_of_the_answers_form_is_no_answer() {
    let whole = r#"{"content":[],"stop_reason":"end_turn","model":"model-2","usage":{"input_tokens":1,"output_tokens":1,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}"#;
    assert!(forwarded(answered(whole)).is_ok());
    let outside_utf8 = [&b"{\"id\":\"\xff\","[..], &whole.as_bytes()[1..]].concat();
    let error = forwarded(answered(outside_utf8)).expect_err("no text");
    assert_eq!(error.fault(), ModelFault::Unknown);
    let twice = |member: &str| whole.replacen(member, &format!("{member},{member}"), 1);
    for output in [
        twice(r#""content":[]"#),
        twice(r#""stop_reason":"end_turn""#),
        twice(r#""model":"model-2""#),
        twice(
            r#""usage":{"input_tokens":1,"output_tokens":1,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}"#,
        ),
        twice(r#""input_tokens":1"#),
        twice(r#""output_tokens":1"#),
        twice(r#""cache_read_input_tokens":0"#),
        twice(r#""cache_creation_input_tokens":0"#),
        whole.replace(r#""content":[],"#, ""),
        whole.replace("[]", r#""text""#),
        whole.replace(r#""stop_reason":"end_turn","#, ""),
        whole.replace(r#""input_tokens":1,"#, ""),
        whole.replace(r#""output_tokens":1,"#, ""),
        r#"{"content":[],"stop_reason":"end_turn"}"#.to_owned(),
        whole.replace(r#""input_tokens":1"#, r#""input_tokens":1.0"#),
        whole.replace(r#""output_tokens":1"#, r#""output_tokens":-1"#),
        whole.replace(r#""model-2""#, "2"),
        r#"{"content":[],"stop_reason":"end_turn","usage":[1,1,0,0]}"#.to_owned(),
        r#"[[],"end_turn",{"input_tokens":1,"output_tokens":1},null]"#.to_owned(),
        format!("{whole}{whole}"),
    ] {
        assert_ne!(output, whole);
        let error = forwarded(answered(&output)).expect_err(&output);
        assert_eq!(error.fault(), ModelFault::Unknown, "{output}");
    }
}

#[test]
fn an_answer_at_the_bound_is_returned_and_one_byte_more_is_not() {
    let of = |len: usize| {
        let text = "a".repeat(len - ANSWER.len() + 2);
        let output = ANSWER.replace("\"ok\"", &format!("\"{text}\""));
        assert_eq!(output.len(), len);
        forwarded(answered(&output)).map(|read| read.output == output.as_bytes())
    };
    assert_eq!(of(1_048_577), Ok(true));
    let error = of(1_048_578).expect_err("one byte past the bound");
    assert_eq!(error.fault(), ModelFault::Unknown);
    let framed = |len: usize| RunReply::Model(vec![0; len]).fits_one_frame();
    assert!(framed(MAX_ANSWER_LEN));
    assert!(!framed(MAX_ANSWER_LEN + 1));
}

#[test]
fn a_call_sends_its_instructions_as_system_and_the_rest_as_one_turn() {
    let client = Scripted::new();
    let text = r#"{"content":[{"type":"text","text":"one "},{"type":"thinking","thinking":"no","text":"no"},{"type":"text","text":"two"}],"stop_reason":"end_turn","usage":{"input_tokens":1,"output_tokens":16}}"#;
    let adapter = adapter(&client, &REGIONS);
    let shapes: [(&str, &[u64], Option<&str>, &str); 12] = [
        ("say \"é\"", &[], None, "say \"é\""),
        ("say \"é\"", &[1, 9], None, "say \"é\""),
        ("say \"é\"", &[8, 0], None, "say \"é\""),
        ("say \"é\"", &[9, 0], None, "say \"é\""),
        ("say \"é\"", &[8, 8], Some("say \"é\""), "(no data)"),
        ("say \"é\"", &[0, 8], None, "say \"é\""),
        ("say \"é\"", &[4, 8], Some("say "), "\"é\""),
        ("say \"é\"", &[4], Some("say "), "\"é\""),
        ("say \"é\"", &[4, 7], Some("say "), "\"é\""),
        ("say \"é\"", &[4, 2, 8], None, "say \"é\""),
        ("", &[], None, "(no data)"),
        ("", &[0, 0], None, "(no data)"),
    ];
    for (draw, (prompt, breakpoints, system, turn)) in (1..).zip(shapes) {
        let shown = format!("{prompt:?} {breakpoints:?}");
        let input = format!("\"input_tokens\":{}", 3 * prompt.len() + 64);
        client.ends(answered(text.replace(r#""input_tokens":1"#, &input)));
        let read = called(&adapter, draw, prompt.as_bytes(), breakpoints).expect(&shown);
        assert_eq!(read.output, b"one two", "{shown}");
        let quote = 15_000 * (3 * prompt.len() as u64 + 64) + 75_000 * u64::from(LIMIT);
        assert_eq!(read.cost.billionths(), quote, "{shown}");
        let mut want = json!({
            "anthropic_version": "bedrock-2023-05-31",
            "max_tokens": LIMIT,
            "messages": [{"role": "user", "content": turn}],
        });
        if let Some(system) = system {
            want["system"] = system.into();
        }
        let sent = client.sent().pop().expect("an exchange");
        assert_eq!(
            (sent.region.as_str(), sent.model.as_str()),
            ("region-a", "model-1")
        );
        let body: Value = serde_json::from_slice(&sent.body).expect("a JSON body");
        assert_eq!(body, want, "{shown}");
        let repeat = forward(&adapter, draw + 100, &sent.body);
        assert!(repeat.is_ok(), "the body built is of the form: {shown}");
    }
    assert_eq!(client.sent().len(), 2 * shapes.len());
    for (draw, part) in (201..).zip([
        r#"["text","no"]"#,
        r#""no""#,
        r#"{"text":"no"}"#,
        r#"{"type":1,"text":"no"}"#,
        r#"{"type":"thinking","type":"text","text":"no"}"#,
        r#"{"type":"text"}"#,
        r#"{"type":"text","text":1}"#,
        r#"{"type":"text","text":"no","text":"no"}"#,
    ]) {
        let output = text.replace(r#"{"type":"thinking","thinking":"no","text":"no"}"#, part);
        client.ends(answered(&output));
        let error = called(&adapter, draw, b"data", &[]).expect_err(part);
        assert_eq!(error.fault(), ModelFault::Unknown, "{part}");
        let read = forward(&adapter, draw + 100, NEEDED.as_bytes()).expect(part);
        assert_eq!(read.output, output.as_bytes(), "{part}");
    }
}

#[test]
fn a_call_skips_tool_input_when_joining_answer_text() {
    let client = Scripted::new();
    let tool = r#"{"id":"u","name":"n","input":{"value":1e400},"type":"tool_use"}"#;
    let output = ANSWER.replace(
        r#"{"type": "text", "text": "ok"}"#,
        &format!(r#"{tool},{{"text":"ok","type":"text"}}"#),
    );
    client.ends(answered(output));
    let adapter = adapter(&client, &REGIONS);
    assert_eq!(called(&adapter, 1, b"data", &[]).unwrap().output, b"ok");
}

#[test]
fn a_call_joins_the_parts_typed_text_of_the_member_content_alone() {
    let client = Scripted::new();
    let adapter = adapter(&client, &REGIONS);
    let part = |kind: &str, text: &str| format!(r#"{{"type":"{kind}","text":"{text}"}}"#);
    let (a, b) = (part("text", "a"), part("text", "b"));
    let no = |kind: &str| part(kind, "no");
    let decoy = format!("[{0},{0}]", no("text"));
    let rows = [
        (
            format!(
                r#""content":[{},{a},{},{},{},{b},{}]"#,
                no("Text"),
                no("TEXT"),
                no("texts"),
                no(" text"),
                no("text "),
            ),
            "ab",
        ),
        (
            format!(
                r#""contents":{decoy},"Content":{decoy},"content":[{a},{b}]," content":{decoy},"content ":{decoy}"#
            ),
            "ab",
        ),
        (
            format!(r#""scale":1e400,"content":[{a},{b}],"scales":[1e400,{{"scale":-1e400}}]"#),
            "ab",
        ),
        (
            r#""content":[{"type":"tool_use","id":"u","name":"n","input":{}}]"#.to_owned(),
            "",
        ),
        (r#""content":[]"#.to_owned(), ""),
    ];
    for (draw, (members, want)) in (1..).zip(rows) {
        let output = format!(
            r#"{{{members},"stop_reason":"end_turn","usage":{{"input_tokens":2,"output_tokens":5}}}}"#
        );
        client.ends(answered(&output));
        let read = called(&adapter, draw, b"data", &[]).expect(&members);
        assert_eq!(read.output, want.as_bytes(), "{members}");
    }
}

#[test]
fn a_call_takes_no_part_written_as_a_list_of_its_fields() {
    let client = Scripted::new();
    let adapter = adapter(&client, &REGIONS);
    let with = |part: &str| ANSWER.replace("[{", &format!("[{part},{{"));
    client.ends(answered(with(r#"{"type":"thinking"}"#)));
    let control = called(&adapter, 1, b"data", &[]).expect("the control");
    assert_eq!(control.output, b"ok");
    for (draw, part) in (2..).zip([r#"["thinking"]"#, r#"["tool_use"]"#, r#"["text"]"#]) {
        let output = with(part);
        client.ends(answered(&output));
        let error = called(&adapter, draw, b"data", &[]).expect_err(part);
        assert_eq!(error.fault(), ModelFault::Unknown, "{part}");
        let read = forward(&adapter, draw + 100, NEEDED.as_bytes()).expect(part);
        assert_eq!(read.output, output.as_bytes(), "{part}");
    }
}

#[test]
fn a_call_with_a_limit_of_zero_is_sent() {
    let client = Scripted::new();
    let adapter = adapter(&client, &REGIONS);
    assert!(called_with(&adapter, 1, b"data", &[], 0).is_ok());
    let sent = client.sent();
    assert_eq!(sent.len(), 1);
    let body: Value = serde_json::from_slice(&sent[0].body).expect("a JSON body");
    assert_eq!(body["max_tokens"], json!(0));
}

#[test]
fn a_call_with_a_part_outside_utf_8_sends_nothing_and_spends_its_id() {
    let client = Scripted::new();
    let adapter = adapter(&client, &REGIONS);
    let shapes: [(&[u8], &[u64]); 3] = [
        (b"\xffdata", &[]),
        ("é".as_bytes(), &[1, 2]),
        (b"\xffdata", &[1, 5]),
    ];
    for (draw, (prompt, breakpoints)) in (1..).zip(shapes) {
        for (prompt, detail) in [
            (prompt, "a part of the prompt is no UTF-8 text"),
            (b"data", "the correlation id is spent"),
        ] {
            let error = called(&adapter, draw, prompt, breakpoints).expect_err(detail);
            assert_eq!(
                (error.fault(), error.detail()),
                (ModelFault::Invalid, detail)
            );
        }
    }
    assert_eq!(client.sent(), []);
}

#[test]
fn an_error_object_out_of_its_form_or_with_a_longer_code_reads_server() {
    let object = r#"{"Code":"ThrottlingException","Message":"m"}"#;
    let failed = |error: &str| {
        let exchange = Exchange {
            ending: Ending::Exited(254),
            output: Vec::new(),
            error: Some(error.as_bytes().to_vec()),
        };
        forwarded(exchange).expect_err(error).fault()
    };
    assert_eq!(failed(object), ModelFault::Throttled, "the control");
    for error in [
        object.replace("Exception", "ExceptionV2"),
        object.replace("Throttling", " Throttling"),
        object.replace("Exception", "Exception\\n"),
        object.replace("Code", "code").replace("Message", "message"),
        object.replace(r#""m""#, "7"),
        format!("a line ahead\n{object}"),
    ] {
        assert_eq!(failed(&error), ModelFault::Server, "{error}");
    }
}

#[test]
fn a_truncated_service_error_cannot_release_the_hold() {
    let prefix = br#"{"Code":"ThrottlingException","Message":"m"}"#;
    let hold = tod_core::records::Cost::from_billionths(123);
    for (error, expected) in [
        (Some(prefix.to_vec()), ModelFault::Throttled),
        (
            Some([prefix.as_slice(), b" diagnostic"].concat()),
            ModelFault::Server,
        ),
        (None, ModelFault::Server),
    ] {
        let got = forwarded(Exchange {
            ending: Ending::Exited(254),
            output: Vec::new(),
            error,
        })
        .unwrap_err();
        assert_eq!(got.fault(), expected);
        let charged = if expected == ModelFault::Server {
            123
        } else {
            0
        };
        assert_eq!(got.fault().charge(hold).billionths(), charged);
    }
}

#[test]
fn an_ending_reads_the_same_with_no_error_text_as_with_an_empty_one() {
    use Ending::{Exited, Killed, NotStarted};
    for (ending, fault) in [
        (NotStarted, Some(ModelFault::Invalid)),
        (Exited(252), Some(ModelFault::Invalid)),
        (Exited(253), Some(ModelFault::Unauthorized)),
        (Exited(254), Some(ModelFault::Server)),
        (Exited(255), Some(ModelFault::Unknown)),
        (Killed, Some(ModelFault::Unknown)),
        (Exited(0), None),
    ] {
        let ended = |error: Option<Vec<u8>>| {
            forwarded(Exchange {
                ending,
                output: ANSWER.as_bytes().to_vec(),
                error,
            })
        };
        let read = ended(None);
        let class = read.as_ref().err().map(ModelError::fault);
        assert_eq!(class, fault, "{ending:?}");
        assert_eq!(read, ended(Some(Vec::new())), "{ending:?}");
    }
    let client = Scripted::new();
    client.ends(Exchange {
        error: None,
        ..answered(ANSWER)
    });
    let read = called(&adapter(&client, &REGIONS), 1, b"data", &[]).expect("an answer");
    assert_eq!(read.output, b"ok");
}

#[test]
fn an_id_stays_spent_behind_a_fault_of_each_class() {
    let coded = |code: &str| format!(r#"{{"Code":"{code}","Message":"m"}}"#).into_bytes();
    for (ending, error, fault) in [
        (Ending::Killed, Vec::new(), ModelFault::Unknown),
        (Ending::Exited(254), Vec::new(), ModelFault::Server),
        (
            Ending::Exited(254),
            coded("ThrottlingException"),
            ModelFault::Throttled,
        ),
        (
            Ending::Exited(254),
            coded("ServiceUnavailableException"),
            ModelFault::Overloaded,
        ),
        (Ending::Exited(253), Vec::new(), ModelFault::Unauthorized),
        (Ending::NotStarted, Vec::new(), ModelFault::Invalid),
    ] {
        let client = Scripted::new();
        let adapter = adapter(&client, &REGIONS);
        client.ends(Exchange {
            ending,
            output: Vec::new(),
            error: Some(error),
        });
        let shown = format!("{ending:?}, {fault:?}");
        let first = forward(&adapter, 1, NEEDED.as_bytes()).expect_err(&shown);
        let second = called(&adapter, 2, b"data", &[]).expect_err(&shown);
        assert_eq!((first.fault(), second.fault()), (fault, fault), "{shown}");
        client.ends(answered(ANSWER));
        for draw in [1, 2] {
            for repeat in [
                forward(&adapter, draw, NEEDED.as_bytes()),
                called(&adapter, draw, b"data", &[]),
            ] {
                let error = repeat.expect_err(&shown);
                assert_eq!(
                    (error.fault(), error.detail()),
                    (ModelFault::Invalid, "the correlation id is spent"),
                    "{shown}"
                );
            }
        }
        assert_eq!(client.sent().len(), 2, "{shown}");
        assert!(forward(&adapter, 3, NEEDED.as_bytes()).is_ok(), "{shown}");
    }
}

#[test]
fn an_id_is_spent_while_the_exchange_of_its_call_runs() {
    use std::sync::{Arc, Mutex};
    let client = Scripted::new();
    let adapter = Arc::new(adapter(&client, &REGIONS));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (inner, kept) = (Arc::downgrade(&adapter), seen.clone());
    client.during_next(Box::new(move || {
        let adapter = inner.upgrade().expect("the adapter stands");
        let repeats = [
            called(&adapter, 1, b"data", &[]),
            forward(&adapter, 1, NEEDED.as_bytes()),
        ];
        let faults = repeats.map(|repeat| repeat.err().map(|error| error.fault()));
        *kept.lock().unwrap() = faults.to_vec();
    }));
    assert!(called(&adapter, 1, b"data", &[]).is_ok());
    assert_eq!(*seen.lock().unwrap(), [Some(ModelFault::Invalid); 2]);
    assert_eq!(client.sent().len(), 1);
}

#[test]
fn each_count_stays_as_given_where_the_cost_is_held_and_no_sum_or_price_wraps() {
    let quote = 15_000 * (3 * NEEDED.len() as u64 + 64) + 75_000 * u64::from(LIMIT);
    let below = forwarded(answer(
        "end_turn",
        "",
        r#""input_tokens":1,"output_tokens":1"#,
    ));
    let below = below.expect("an answer").cost.billionths();
    assert_eq!(below, 90_000, "the control costs less than its quote");
    for (input, read, written, output, summed) in [
        (1_000, 2_000, 3_000, 4_000, 6_000),
        (u64::MAX, 1, 0, 1, u64::MAX),
        (u64::MAX, 0, 1, 1, u64::MAX),
        (1 << 61, 0, 0, 1, 1 << 61),
        (1, 0, 0, 1 << 61, 1),
        (u64::MAX / 15_000, 0, 0, 1, u64::MAX / 15_000),
    ] {
        let counts = format!(
            r#""input_tokens":{input},"cache_read_input_tokens":{read},"cache_creation_input_tokens":{written},"output_tokens":{output}"#
        );
        let got = forwarded(answer("end_turn", "", &counts)).expect(&counts);
        let usage = Usage {
            input: summed,
            cached: read,
            output,
        };
        assert_eq!(
            (got.usage, got.cost.billionths()),
            (usage, quote),
            "{counts}"
        );
    }
}

#[test]
fn a_count_or_a_stop_word_written_another_way_is_no_answer() {
    let counts = r#""input_tokens":1,"output_tokens":1"#;
    assert!(
        forwarded(answer("end_turn", "", counts)).is_ok(),
        "the control"
    );
    for (stop, counts) in [
        ("End_Turn", counts),
        (" end_turn", counts),
        ("end_turn ", counts),
        ("end_turn", r#""input_tokens":"1","output_tokens":1"#),
        ("end_turn", r#""input_tokens":1,"output_tokens":"1""#),
        ("end_turn", r#""input_tokens":true,"output_tokens":1"#),
    ] {
        let error = forwarded(answer(stop, "", counts)).expect_err(counts);
        assert_eq!(error.fault(), ModelFault::Unknown, "{stop:?} {counts}");
    }
}

#[test]
fn a_call_with_no_region_sends_nothing_and_spends_its_id() {
    let client = Scripted::new();
    let unplaced = adapter(&client, &[]);
    for detail in ["no region is given", "the correlation id is spent"] {
        let error = called(&unplaced, 1, b"data", &[]).expect_err(detail);
        assert_eq!(
            (error.fault(), error.detail()),
            (ModelFault::Invalid, detail)
        );
    }
    assert_eq!(client.sent(), []);
    let placed = adapter(&client, &REGIONS);
    assert!(called(&placed, 1, b"data", &[]).is_ok(), "the control");
    assert_eq!(client.sent().len(), 1);
}

fn refused_bodies(bodies: impl IntoIterator<Item = String>) {
    let client = Scripted::new();
    let adapter = adapter(&client, &REGIONS);
    for (draw, body) in (1..).zip(bodies) {
        for (body, detail) in [
            (body.as_str(), "the body is outside the form"),
            (NEEDED, "the correlation id is spent"),
        ] {
            let error = forward(&adapter, draw, body.as_bytes()).expect_err(body);
            let read = (error.fault(), error.detail());
            assert_eq!(read, (ModelFault::Invalid, detail), "{body:?}");
        }
        assert_eq!(client.sent(), [], "{body:?}");
    }
    assert!(forward(&adapter, 0, NEEDED.as_bytes()).is_ok());
    assert_eq!(client.sent().len(), 1, "the control is sent");
}

fn with_block(block: &str) -> String {
    NEEDED.replace(r#""hi""#, &format!("[{block}]"))
}

#[test]
fn a_further_block_kind_source_and_tool_type_outside_the_table_is_refused() {
    let blocks = [
        r#"{"type":"server_tool_use","id":"u","name":"n","input":{}}"#,
        r#"{"type":"web_search_tool_result","tool_use_id":"u","content":[]}"#,
        r#"{"type":"search_result","source":"s","title":"t","content":[]}"#,
        r#"{"type":"container_upload","file_id":"f"}"#,
        r#"{"type":"image","source":{"type":"file","file_id":"f"}}"#,
        r#"{"type":"document","source":{"type":"url","url":"https://example.invalid/a"}}"#,
        r#"{"type":"document","source":{"type":"base64","media_type":"application/pdf","data":""}}"#,
        r#"{"type":"document","source":{"type":"text","media_type":"text/plain","data":"d"}}"#,
        r#"{"type":"Text","text":"t"}"#,
        r#"{"type":"text ","text":"t"}"#,
    ];
    let kinds = [
        "text_editor_20250124",
        "computer_20250124",
        "web_search_20250305",
        "code_execution_20250522",
        "Custom",
        "custom ",
    ];
    let entry = |kind: &&str| {
        let open = NEEDED.strip_suffix('}').expect("an object");
        format!(r#"{open},"tools":[{{"name":"n","input_schema":{{}},"type":"{kind}"}}]}}"#)
    };
    let custom = entry(&"custom");
    let text = with_block(r#"{"type":"text","text":"t"}"#);
    let client = Scripted::new();
    for (draw, body) in (1..).zip([&custom, &text]) {
        assert!(forward(&adapter(&client, &REGIONS), draw, body.as_bytes()).is_ok());
    }
    assert_eq!(client.sent().len(), 2, "the two controls are sent");
    let blocks = blocks.iter().map(|block| with_block(block));
    refused_bodies(blocks.chain(kinds.iter().map(entry)));
}

#[test]
fn a_free_part_of_any_shape_is_sent_as_received() {
    let form = r#"{"anthropic_version":"bedrock-2023-05-31","max_tokens":16,
 "system":[{"type":"text","text":@,"cache_control":@,"citations":@}],
 "messages":[{"role":@,"content":[
  {"type":"tool_use","id":@,"name":@,"input":@,"cache_control":@},
  {"type":"tool_result","tool_use_id":@,"is_error":@,"cache_control":@},
  {"type":"thinking","thinking":@,"signature":@},
  {"type":"redacted_thinking","data":@}]}],
 "tools":[{"name":@,"input_schema":@,"description":@,"cache_control":@}],
 "tool_choice":@,"stop_sequences":@,"temperature":@,"top_p":@,"top_k":@,"thinking":@}"#;
    let client = Scripted::new();
    let shapes = [
        r#"{"a":1,"a":2}"#,
        r#"[{"type":"image","type":"image"}]"#,
        r#""t""#,
        "-0.5e1",
        "true",
        "null",
    ];
    for (draw, shape) in (1..).zip(shapes) {
        let body = form.replace('@', shape);
        assert!(forward(&adapter(&client, &REGIONS), draw, body.as_bytes()).is_ok());
        let last = client.sent().pop().expect("an exchange");
        assert_eq!(last.body, body.as_bytes(), "{shape}");
    }
    assert_eq!(client.sent().len(), shapes.len());
}

#[test]
fn a_byte_that_is_no_json_white_space_around_the_object_is_refused() {
    let client = Scripted::new();
    let spaced = format!(" \t\r\n{NEEDED} \t\r\n");
    assert!(forward(&adapter(&client, &REGIONS), 1, spaced.as_bytes()).is_ok());
    assert_eq!(client.sent()[0].body, spaced.as_bytes(), "the control");
    let around = [
        "\u{b}", "\u{c}", "\0", "\u{85}", "\u{a0}", "\u{2028}", "\u{3000}", "\u{feff}", "//", "#",
    ];
    let bodies = around.iter().flat_map(|byte| {
        [
            format!("{byte}{NEEDED}"),
            format!("{NEEDED}{byte}"),
            format!(" {byte} {NEEDED}"),
            format!("{NEEDED} {byte} "),
        ]
    });
    refused_bodies(bodies);
}

#[test]
fn a_limit_or_a_version_written_another_way_is_refused() {
    let limits = [
        "016", "00", "+16", "-0", "16.0", "1.6e1", "16e0", "16E0", "0x10", "[16]", "null", "true",
    ];
    let limits = limits
        .iter()
        .map(|limit| NEEDED.replace(r#""max_tokens":16"#, &format!(r#""max_tokens":{limit}"#)));
    let versions = [
        r#""BEDROCK-2023-05-31""#,
        r#""Bedrock-2023-05-31""#,
        r#"" bedrock-2023-05-31""#,
        r#""bedrock-2023-05-31 ""#,
        r#""bedrock-2023-05-31\u0000""#,
        r#""bedrock-2023-05""#,
        r#""""#,
        r#"["bedrock-2023-05-31"]"#,
        "20230531",
    ];
    let versions = versions
        .iter()
        .map(|version| NEEDED.replace(r#""bedrock-2023-05-31""#, version));
    refused_bodies(limits.chain(versions));
}
