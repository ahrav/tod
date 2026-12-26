mod model_access {
    use std::sync::{Arc, Mutex};

    use tod_core::ports::model_access::{
        ModelAccess, ModelFault, ModelRequest, ProviderRequest, conformance, conformance_calls,
        conformance_forward, conformance_offsets,
    };
    use tod_core::records::{InstructionVersion, ModelVersion};

    use crate::support::{ANSWER, LIMIT, NEEDED, REGIONS, Scripted, Sent, adapter, forward, model};

    const EVERY_MEMBER: &str = r#"{"anthropic_version": "bedrock-2023-05-31", "max_tokens": 1,
 "system": [{"type": "text", "text": "s", "cache_control": {"type": "ephemeral"}}],
 "messages": [
  {"role": {"a": 1, "a": 2}, "content": [{"text": "t", "citations": [], "type": "text"}]},
  {"role": "assistant", "content": [
   {"type": "thinking", "thinking": "h", "signature": "g"},
   {"type": "redacted_thinking", "data": "d"},
   {"type": "tool_use", "id": "u", "name": "n", "input": {"a": 1, "a": 2}, "cache_control": null}]},
  {"role": "user", "content": [
   {"type": "tool_result", "tool_use_id": "u", "content": "r", "is_error": false, "cache_control": null},
   {"type": "tool_result", "tool_use_id": "u", "content": [{"type": "text", "text": "r"}]},
   {"type": "tool_result", "tool_use_id": "u"}]}],
 "tools": [
  {"name": "n", "input_schema": {"a": 1, "a": 2}, "description": "e", "cache_control": null, "type": "custom"},
  {"name": "m", "input_schema": {}}],
 "tool_choice": {"type": "auto"}, "stop_sequences": ["x"], "temperature": 0.5, "top_p": 1, "top_k": 4,
 "thinking": {"type": "enabled", "budget_tokens": 1024}}"#;

    const SPACED: &str = "\r\n\t { \"messages\" : [ ] , \"max_\\u0074okens\" : 16 ,\n \"anthropic_version\" : \"bedrock-2023-05-31\" } \n";

    fn with(member: &str) -> String {
        let open = NEEDED.strip_suffix('}').expect("an object");
        format!("{open},{member}}}")
    }

    fn limited(limit: &str) -> String {
        NEEDED.replace("\"max_tokens\":16", limit)
    }

    fn turn(turn: &str) -> String {
        NEEDED.replace(r#"{"role":"user","content":"hi"}"#, turn)
    }

    fn block(block: &str) -> String {
        turn(&format!(r#"{{"role":"user","content":[{block}]}}"#))
    }

    fn tool(entry: &str) -> String {
        with(&format!(r#""tools":[{entry}]"#))
    }

    /// The second forward of each body's id carries a body of the form, so its detail shows a spent id.
    fn refused<B: AsRef<[u8]>>(bodies: impl IntoIterator<Item = B>) {
        let client = Scripted::new();
        let adapter = adapter(&client, &REGIONS);
        for (draw, body) in (1..).zip(bodies) {
            let shown = String::from_utf8_lossy(body.as_ref());
            for (body, detail) in [
                (body.as_ref(), "the body is outside the form"),
                (NEEDED.as_bytes(), "the correlation id is spent"),
            ] {
                let error = forward(&adapter, draw, body).expect_err(&shown);
                let read = (error.fault(), error.detail());
                assert_eq!(read, (ModelFault::Invalid, detail), "{shown}");
            }
            assert_eq!(client.sent(), [], "{shown}");
        }
        assert!(forward(&adapter, 0, NEEDED.as_bytes()).is_ok());
        assert_eq!(client.sent().len(), 1, "the control is sent");
    }

    #[test]
    fn the_ports_suites_pass_over_one_adapter_value() {
        let client = Scripted::new();
        let adapter = adapter(&client, &REGIONS);
        let instructions = InstructionVersion::new("instructions-1").expect("a valid label");
        let model = model();
        let first = ModelRequest {
            prompt: b"first",
            breakpoints: &[],
            model: &model,
            instructions: &instructions,
            max_output: LIMIT,
        };
        let second = ModelRequest {
            prompt: b"second",
            ..first
        };
        let spaced = ProviderRequest {
            body: SPACED.as_bytes(),
            model: &model,
            max_output: LIMIT,
        };
        let needed = ProviderRequest {
            body: NEEDED.as_bytes(),
            ..spaced
        };
        let count = || client.sent().len();
        conformance(&adapter, [b"first", b"second"], 1);
        assert_eq!(count(), 0, "submit starts no work");
        conformance_calls(&adapter, [&first, &second], 1);
        assert_eq!(count(), 3);
        conformance_offsets(&adapter, &first, 1);
        assert_eq!(count(), 9);
        conformance_forward(&adapter, [&spaced, &needed], &first, 1);
        let sent = client.sent();
        assert_eq!(sent.len(), 13);
        let forwarded = [9, 10, 12].map(|at| sent[at].body.as_slice());
        assert_eq!(forwarded, [needed.body, spaced.body, spaced.body]);
    }

    #[test]
    fn a_body_of_the_form_is_sent_byte_for_byte() {
        let client = Scripted::new();
        let adapter = adapter(&client, &REGIONS);
        for (draw, body) in (1..).zip([EVERY_MEMBER, NEEDED, SPACED]) {
            let answer = forward(&adapter, draw, body.as_bytes()).expect(body);
            assert_eq!(answer.output, ANSWER.as_bytes());
            let last = client.sent().pop();
            let want = Sent {
                region: "region-a".to_owned(),
                model: "model-1".to_owned(),
                body: body.as_bytes().to_vec(),
            };
            assert_eq!(last, Some(want));
        }
        assert_eq!(client.sent().len(), 3);
    }

    #[test]
    fn each_request_uses_its_model_and_the_first_configured_region() {
        let client = Scripted::new();
        let adapter = adapter(&client, &["region-b", "region-a"]);
        for (draw, name) in [(1, "model-2"), (2, "model-3")] {
            let request = ProviderRequest {
                body: NEEDED.as_bytes(),
                model: &ModelVersion::new(name).unwrap(),
                max_output: LIMIT,
            };
            assert!(adapter.forward(crate::support::id(draw), &request).is_ok());
        }
        let sent = client.sent();
        let routes: Vec<_> = sent
            .iter()
            .map(|s| (s.region.as_str(), s.model.as_str()))
            .collect();
        assert_eq!(routes, [("region-b", "model-2"), ("region-b", "model-3")]);
    }

    #[test]
    fn an_id_is_spent_while_its_exchange_runs() {
        let client = Scripted::new();
        let adapter = Arc::new(adapter(&client, &REGIONS));
        let seen = Arc::new(Mutex::new(None));
        let (inner, kept) = (Arc::downgrade(&adapter), seen.clone());
        client.during_next(Box::new(move || {
            let adapter = inner.upgrade().expect("the adapter stands");
            let repeat = forward(&adapter, 1, NEEDED.as_bytes());
            *kept.lock().unwrap() = repeat.err().map(|error| error.fault());
        }));
        assert!(forward(&adapter, 1, NEEDED.as_bytes()).is_ok());
        assert_eq!(*seen.lock().unwrap(), Some(ModelFault::Invalid));
        assert_eq!(client.sent().len(), 1);
    }

    #[test]
    fn a_model_a_stream_a_version_and_a_limit_out_of_the_form_are_refused() {
        refused([
            with(r#""model":"model-1""#),
            with(r#""model":"model-2""#),
            with(r#""stream":true"#),
            with(r#""stream":false"#),
            with(r#""stream":null"#),
            NEEDED.replace(r#""anthropic_version":"bedrock-2023-05-31","#, ""),
            NEEDED.replace("2023-05-31", "2023-06-01"),
            NEEDED.replace(r#""bedrock-2023-05-31""#, "null"),
            limited(r#""max_tokens":17"#),
            limited(r#""max_tokens":0"#),
            limited(r#""max_tokens":4294967304"#),
            NEEDED.replace(r#""max_tokens":16,"#, ""),
        ]);
        let client = Scripted::new();
        let adapter = adapter(&client, &[]);
        for detail in ["no region is given", "the correlation id is spent"] {
            let error = forward(&adapter, 1, NEEDED.as_bytes()).expect_err(detail);
            assert_eq!(
                (error.fault(), error.detail()),
                (ModelFault::Invalid, detail)
            );
        }
        assert_eq!(client.sent(), []);
    }

    #[test]
    fn a_body_that_is_not_one_object_with_a_plain_limit_and_turns_is_refused() {
        refused([
            format!("{NEEDED}{NEEDED}"),
            format!("{NEEDED} 1"),
            format!("[{NEEDED}]"),
            format!("\u{feff}{NEEDED}"),
            limited(r#""max_tokens":-1"#),
            limited(r#""max_tokens":8.0"#),
            limited(r#""max_tokens":1e1"#),
            limited(r#""max_tokens":"8""#),
            NEEDED.replace(r#","messages":[{"role":"user","content":"hi"}]"#, ""),
            NEEDED.replace(r#"[{"role":"user","content":"hi"}]"#, r#""hi""#),
            turn(r#""hi""#),
            turn(r#"{"content":"hi"}"#),
            turn(r#"{"role":"user"}"#),
            turn(r#"{"role":"user","content":null}"#),
            block(r#"[{"type":"text","text":"t"}]"#),
            with(r#""tools":"n""#),
            block(r#""hi""#),
            block(r#"{"text":"t"}"#),
            block(r#"{"type":"text"}"#),
            block(r#"{"type":"tool_use","id":"u","name":"n"}"#),
            block(r#"{"type":"tool_use","id":"u","input":{}}"#),
            block(r#"{"type":"tool_use","name":"n","input":{}}"#),
            block(r#"{"type":"tool_result"}"#),
            block(r#"{"type":"thinking","thinking":"h"}"#),
            block(r#"{"type":"thinking","signature":"g"}"#),
            block(r#"{"type":"redacted_thinking"}"#),
            tool(r#"{"name":"n"}"#),
            tool(r#"{"input_schema":{}}"#),
        ]);
        let outside_utf8 = &b"{\"tool_choice\":\"\xff\","[..];
        refused([[outside_utf8, &NEEDED.as_bytes()[1..]].concat()]);
    }

    #[test]
    fn a_key_that_stands_twice_in_an_object_the_check_reads_is_refused() {
        refused([
            limited(r#""max_tokens":16,"max_tokens":16"#),
            limited(r#""max_tokens":16,"max_\u0074okens":16"#),
            limited(r#""max_\u0074okens":16,"max_tokens":16"#),
            with(r#""top_k":1,"top_k":1"#),
            turn(r#"{"role":"user","role":"user","content":"hi"}"#),
            turn(r#"{"role":"user","content":"hi","content":"hi"}"#),
            block(r#"{"type":"image","type":"text","text":"t"}"#),
            block(r#"{"type":"text","type":"text","text":"t"}"#),
            block(r#"{"type":"text","text":"t","text":"t"}"#),
            tool(r#"{"name":"n","input_schema":{},"type":"bash_20250124","type":"custom"}"#),
            tool(r#"{"name":"n","input_schema":{},"name":"n"}"#),
        ]);
    }

    #[test]
    fn a_body_that_asks_more_than_a_models_answer_is_refused() {
        let image = r#"{"type":"image","source":{"type":"url","url":"https://example.invalid/a"}}"#;
        let nested = format!(r#"{{"type":"tool_result","tool_use_id":"u","content":[{image}]}}"#);
        refused([
            tool(r#"{"name":"n","input_schema":{},"type":"bash_20250124"}"#),
            tool(r#"{"name":"n","input_schema":{},"type":null}"#),
            block(image),
            block(
                r#"{"type":"image","source":{"type":"base64","media_type":"image/png","data":""}}"#,
            ),
            block(r#"{"type":"document","source":{"type":"file","file_id":"f"}}"#),
            block(&nested),
            block(r#"{"type":"other"}"#),
            with(&format!(r#""system":[{image}]"#)),
            with(r#""anthropic_beta":[]"#),
            with(r#""output_config":{}"#),
            with(r#""service_tier":"auto""#),
            with(r#""metadata":{}"#),
        ]);
    }

    #[test]
    fn an_unknown_member_is_refused_at_each_place() {
        refused([
            with(r#""other":1"#),
            turn(r#"{"role":"user","content":"hi","other":1}"#),
            block(r#"{"type":"text","text":"t","other":1}"#),
            block(r#"{"type":"text","text":"t","is_error":true}"#),
            block(r#"{"type":"tool_use","id":"u","name":"n","input":{},"other":1}"#),
            block(r#"{"type":"tool_result","tool_use_id":"u","other":1}"#),
            block(r#"{"type":"thinking","thinking":"h","signature":"g","other":1}"#),
            block(r#"{"type":"redacted_thinking","data":"d","other":1}"#),
            tool(r#"{"name":"n","input_schema":{},"other":1}"#),
        ]);
    }

    #[test]
    fn a_deep_free_part_is_sent_and_blocks_past_the_readers_depth_are_refused() {
        let deep = 100_000;
        let free = with(&format!(
            "\"tool_choice\":{}{}",
            "[".repeat(deep),
            "]".repeat(deep)
        ));
        let client = Scripted::new();
        assert!(forward(&adapter(&client, &REGIONS), 1, free.as_bytes()).is_ok());
        assert_eq!(client.sent()[0].body, free.as_bytes());
        let open = r#"{"type":"tool_result","tool_use_id":"u","content":["#;
        refused([block(&format!(
            "{}{}",
            open.repeat(deep),
            "]}".repeat(deep)
        ))]);
    }
}
