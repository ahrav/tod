use serde::{Deserialize, Deserializer};
use tod_core::records::Statement;

use crate::link::TurnEnd;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    New(Option<Statement>),
    Quiet,
    Replay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Turn,
    Form,
    Act,
    Parts,
    Text,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    act: String,
    #[serde(default, deserialize_with = "given")]
    cause: Option<String>,
}

/// `check` returns the first refusal that applies, in the order `Turn`, `Form`, `Act`, `Parts`, `Text`. `Text`
/// judges the decoded cause: `Statement::new` refuses it, or it holds a control character other than `\n` and `\t`.
pub fn check(end: TurnEnd, bytes: &[u8]) -> Result<Act, Refusal> {
    if end != TurnEnd::EndTurn {
        return Err(Refusal::Turn);
    }
    let Document { act, cause } = object(bytes).ok_or(Refusal::Form)?;
    match (act.as_str(), cause) {
        ("new", cause) => cause.map(claim).transpose().map(Act::New),
        ("quiet", None) => Ok(Act::Quiet),
        ("replay", None) => Ok(Act::Replay),
        ("quiet" | "replay", Some(_)) => Err(Refusal::Parts),
        _ => Err(Refusal::Act),
    }
}

fn given<'de, D: Deserializer<'de>>(cause: D) -> Result<Option<String>, D::Error> {
    String::deserialize(cause).map(Some)
}

fn claim(cause: String) -> Result<Statement, Refusal> {
    let control = |letter: char| letter.is_control() && !matches!(letter, '\n' | '\t');
    let claim = Statement::new(&cause).ok();
    claim
        .filter(|_| !cause.contains(control))
        .ok_or(Refusal::Text)
}

fn object(bytes: &[u8]) -> Option<Document> {
    let text = std::str::from_utf8(bytes).ok()?;
    if !text.trim_start().starts_with('{') {
        return None;
    }
    serde_json::from_str(text).ok()
}

#[cfg(test)]
mod tests {
    use tod_core::records::Statement;

    use super::{Act, Refusal, check};
    use crate::link::TurnEnd;

    #[test]
    fn a_quiet_document_behind_end_turn_is_taken_with_or_without_white_space() {
        for document in [r#"{"act":"quiet"}"#, " \t\r\n{ \"act\"\n:\t\"quiet\"\r} \n"] {
            let checked = check(TurnEnd::EndTurn, document.as_bytes());
            assert_eq!(checked, Ok(Act::Quiet), "{document:?}");
        }
    }

    #[test]
    fn every_other_end_of_the_turn_is_refused_whatever_the_document() {
        for end in [
            TurnEnd::MaxTokens,
            TurnEnd::MaxTurnRequests,
            TurnEnd::Refusal,
            TurnEnd::Cancelled,
            TurnEnd::Failed,
        ] {
            for document in [r#"{"act":"quiet"}"#, "", r#"{"act":"unknown"}"#] {
                let checked = check(end, document.as_bytes());
                assert_eq!(checked, Err(Refusal::Turn), "{end:?} {document:?}");
            }
        }
    }

    #[test]
    fn a_document_that_is_no_object_of_the_one_member_act_is_refused_by_its_form() {
        for document in [
            "",
            r#"["quiet"]"#,
            r#"{"act":"quiet"}{"act":"quiet"}"#,
            r#"{"act":"new","act":"quiet"}"#,
            r#"{"act":"quiet","v":1}"#,
            "{}",
        ] {
            let checked = check(TurnEnd::EndTurn, document.as_bytes());
            assert_eq!(checked, Err(Refusal::Form), "{document:?}");
        }
    }

    #[test]
    fn every_other_act_is_refused_and_the_case_of_a_letter_counts() {
        for act in ["unknown", "Quiet"] {
            let document = format!(r#"{{"act":"{act}"}}"#);
            let checked = check(TurnEnd::EndTurn, document.as_bytes());
            assert_eq!(checked, Err(Refusal::Act), "{act}");
        }
    }

    #[track_caller]
    fn reads(document: &str, expected: Result<Act, Refusal>) {
        let checked = check(TurnEnd::EndTurn, document.as_bytes());
        assert_eq!(checked, expected, "{document:?}");
    }

    fn caused(cause: &str) -> String {
        format!(r#"{{"act":"new","cause":{cause}}}"#)
    }

    fn new(cause: &str) -> Result<Act, Refusal> {
        Ok(Act::New(Some(Statement::new(cause).unwrap())))
    }

    #[test]
    fn a_new_document_is_taken_with_and_without_a_cause() {
        reads(r#"{"act":"new"}"#, Ok(Act::New(None)));
        reads(" {\n\"act\" :\t\"new\" } \r\n", Ok(Act::New(None)));
        reads(&caused(r#""c""#), new("c"));
        reads(" { \"cause\" : \"c\" ,\n\"act\":\"new\"}\t", new("c"));
    }

    #[test]
    fn a_cause_is_1_to_4096_bytes_of_its_decoded_text() {
        let long = "x".repeat(4_096);
        let wide = "\u{e9}".repeat(2_048);
        for cause in ["c", &long, &wide] {
            reads(&caused(&format!("\"{cause}\"")), new(cause));
        }
        reads(&caused(r#""a\nb\tc""#), new("a\nb\tc"));
        let refused = [
            String::new(),
            format!("{long}x"),
            format!("{wide}x"),
            r"\u001b".into(),
            r"a\rb".into(),
            "a\u{85}b".into(),
        ];
        for cause in refused {
            reads(&caused(&format!("\"{cause}\"")), Err(Refusal::Text));
        }
    }

    #[test]
    fn a_cause_outside_the_form_is_refused_by_the_first_rule_it_breaks() {
        for (document, refusal) in [
            (r#"{"act":"new","destination":"d"}"#, Refusal::Form),
            (r#"{"act":"new","build":"b"}"#, Refusal::Form),
            (r#"{"act":"new","cause":"a","cause":"b"}"#, Refusal::Form),
            (r#"{"act":"new","cause":7}"#, Refusal::Form),
            (r#"{"act":"new","cause":null}"#, Refusal::Form),
            ("{\"act\":\"new\",\"cause\":\"a\nb\"}", Refusal::Form),
            (r#"{"act":"quiet","cause":null}"#, Refusal::Form),
            (r#"{"act":"post","v":1}"#, Refusal::Form),
            (r#"{"act":"post","cause":"c"}"#, Refusal::Act),
            (r#"{"act":"quiet","cause":"c"}"#, Refusal::Parts),
            (r#"{"act":"quiet","cause":""}"#, Refusal::Parts),
        ] {
            reads(document, Err(refusal));
        }
    }

    #[test]
    fn a_replay_document_holds_the_act_alone() {
        for document in [r#"{"act":"replay"}"#, "\n{ \"act\" : \"replay\" }\t"] {
            reads(document, Ok(Act::Replay));
        }
        for (document, refusal) in [
            (r#"{"act":"replay","build":"b"}"#, Refusal::Form),
            (r#"{"act":"replay","command":"b 7"}"#, Refusal::Form),
            (r#"{"act":"replay","cause":"c"}"#, Refusal::Parts),
            (r#"{"act":"replay","cause":""}"#, Refusal::Parts),
        ] {
            reads(document, Err(refusal));
        }
    }

    #[test]
    fn the_end_of_the_turn_is_judged_ahead_of_every_rule_of_the_document() {
        for (document, later) in [
            ("", Refusal::Form),
            (r#"{"act":"post"}"#, Refusal::Act),
            (r#"{"act":"quiet","cause":"c"}"#, Refusal::Parts),
            (r#"{"act":"new","cause":""}"#, Refusal::Text),
        ] {
            reads(document, Err(later));
            let checked = check(TurnEnd::Failed, document.as_bytes());
            assert_eq!(checked, Err(Refusal::Turn), "{document:?}");
        }
    }

    #[test]
    fn the_turn_is_judged_ahead_of_the_form_and_the_act_ahead_of_the_text() {
        let cut = check(TurnEnd::MaxTokens, b"no object");
        assert_eq!(cut, Err(Refusal::Turn));
        reads(r#"{"act":"post","cause":""}"#, Err(Refusal::Act));
    }

    #[test]
    fn the_case_of_a_letter_counts_in_the_act_replay() {
        for act in ["Replay", "REPLAY", "replaY"] {
            reads(&format!(r#"{{"act":"{act}"}}"#), Err(Refusal::Act));
        }
    }
}
