use serde_json::{Value, json};
use tod_core::ports::model_access::{
    ModelAccess, ModelAnswer, ModelError, ModelFault, ModelRequest, StopReason, Usage,
};
use tod_core::records::InstructionVersion;
use tod_model_cli::{Ending, Exchange, ModelCli};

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
    let instructions = InstructionVersion::new("instructions-1").expect("a valid label");
    let request = ModelRequest {
        prompt,
        breakpoints,
        model: &model(),
        instructions: &instructions,
        max_output: LIMIT,
    };
    adapter.call(id(draw), &request)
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
            error: error.into_bytes(),
        });
        let got = forward(&adapter(&client, &REGIONS), 1, body.as_bytes()).expect_err(&shown);
        assert_eq!((got.fault(), got.detail()), (fault, detail), "{shown}");
        assert_eq!(client.sent().len(), 1, "{shown}");
    }
}

#[test]
fn an_answer_counts_every_input_and_costs_at_most_its_quote() {
    let counted = r#""input_tokens":2,"cache_read_input_tokens":6,"cache_creation_input_tokens":1,"output_tokens":5"#;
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
    let quote = 15_000 * (NEEDED.len() as u64 + 64) + 75_000 * u64::from(LIMIT);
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
}

#[test]
fn a_quote_saturates() {
    let adapter = adapter(&Scripted::new(), &REGIONS);
    let quote = |len, limit| adapter.quote(&model(), len, limit).billionths();
    assert_eq!(quote(0, 0), 960_000);
    assert_eq!(quote(u64::MAX, 0), u64::MAX);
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
}

#[test]
fn a_call_sends_its_instructions_as_system_and_the_rest_as_one_turn() {
    let client = Scripted::new();
    let text = r#"{"content":[{"type":"text","text":"one "},{"type":"thinking","thinking":"no"},{"type":"text","text":"two"}],"stop_reason":"end_turn","usage":{"input_tokens":9999999,"output_tokens":1}}"#;
    client.ends(answered(text));
    let adapter = adapter(&client, &REGIONS);
    let shapes: [(&str, &[u64], Option<&str>, &str); 10] = [
        ("say \"é\"", &[], None, "say \"é\""),
        ("say \"é\"", &[1, 9], None, "say \"é\""),
        ("say \"é\"", &[8, 0], None, "say \"é\""),
        ("say \"é\"", &[9, 0], None, "say \"é\""),
        ("say \"é\"", &[8, 8], Some("say \"é\""), "(no data)"),
        ("say \"é\"", &[0, 8], None, "say \"é\""),
        ("say \"é\"", &[4, 8], Some("say "), "\"é\""),
        ("say \"é\"", &[4, 2, 8], None, "say \"é\""),
        ("", &[], None, "(no data)"),
        ("", &[0, 0], None, "(no data)"),
    ];
    for (draw, (prompt, breakpoints, system, turn)) in (1..).zip(shapes) {
        let shown = format!("{prompt:?} {breakpoints:?}");
        let read = called(&adapter, draw, prompt.as_bytes(), breakpoints).expect(&shown);
        assert_eq!(read.output, b"one two", "{shown}");
        let quote = 15_000 * (prompt.len() as u64 + 64) + 75_000 * u64::from(LIMIT);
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
    client.ends(answered(text.replace(
        r#"{"type":"thinking","thinking":"no"}"#,
        r#"["text","no"]"#,
    )));
    let listed = called(&adapter, 99, b"data", &[]).expect_err("a part is an object");
    assert_eq!(listed.fault(), ModelFault::Unknown);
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
