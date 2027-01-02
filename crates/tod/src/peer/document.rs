use serde::{Deserialize, Deserializer};
use tod_core::records::{Statement, SubjectId};

use crate::link::TurnEnd;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    New(Option<Statement>),
    Quiet,
    Replay,
    Cause(Cause),
    Same(SubjectId, String),
    NoneFound,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cause {
    pub file: String,
    pub function: String,
    pub cause: Statement,
    pub quote: String,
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
    #[serde(default, deserialize_with = "given")]
    file: Option<String>,
    #[serde(default, deserialize_with = "given")]
    function: Option<String>,
    #[serde(default, deserialize_with = "given")]
    quote: Option<String>,
    #[serde(default, deserialize_with = "given")]
    finding: Option<String>,
}

/// `check` returns the first refusal that applies, in the order `Turn`, `Form`, `Act`, `Parts`, `Text`. `Text`
/// judges the decoded members. In `new`, `Statement::new` refuses the cause, or it holds a control character other
/// than `\n` and `\t`. In `cause` and `same`, `is_plain`, `is_identifier`, `is_line` or the parse of `finding` refuses.
pub fn check(end: TurnEnd, bytes: &[u8]) -> Result<Act, Refusal> {
    if end != TurnEnd::EndTurn {
        return Err(Refusal::Turn);
    }
    let doc = object(bytes).ok_or(Refusal::Form)?;
    let parts = [doc.cause, doc.file, doc.function, doc.quote, doc.finding];
    match (doc.act.as_str(), parts) {
        ("new", [cause, None, None, None, None]) => cause.map(claim).transpose().map(Act::New),
        ("quiet", [None, None, None, None, None]) => Ok(Act::Quiet),
        ("replay", [None, None, None, None, None]) => Ok(Act::Replay),
        ("none", [None, None, None, None, None]) => Ok(Act::NoneFound),
        ("cause", [Some(cause), Some(file), Some(function), Some(quote), None]) => {
            let named = is_plain(&file) && is_identifier(&function) && function.len() <= 128;
            let sound = named && is_line(&cause, 1) && is_line(&quote, 16);
            let cause = claim(cause)?;
            let cause = Cause {
                file,
                function,
                cause,
                quote,
            };
            sound.then_some(Act::Cause(cause)).ok_or(Refusal::Text)
        }
        ("same", [None, None, None, Some(quote), Some(finding)]) => {
            let finding = finding.parse().map_err(|_| Refusal::Text)?;
            let same = is_line(&quote, 16).then_some(Act::Same(finding, quote));
            same.ok_or(Refusal::Text)
        }
        ("new" | "quiet" | "replay" | "none" | "cause" | "same", _) => Err(Refusal::Parts),
        _ => Err(Refusal::Act),
    }
}

pub(crate) fn is_plain(path: &str) -> bool {
    let barred = |letter: char| letter.is_control() || letter == '\\';
    let plain = |name: &str| !matches!(name, "" | "." | "..") && !name.contains(barred);
    path.len() <= 256 && path.split('/').all(plain)
}

pub(crate) fn is_identifier(word: &str) -> bool {
    let part = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    word.bytes().all(part) && word.starts_with(|first: char| !first.is_ascii_digit())
}

fn is_line(text: &str, least: usize) -> bool {
    (least..=512).contains(&text.len()) && !text.contains(char::is_control)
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
    use serde_json::{Value, json};
    use tod_core::records::{Statement, SubjectId, Timestamp};

    use super::{Act, Cause, Refusal, check};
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

    const ID: &str = "000000000005000000000000000000ab";

    fn sound(act: &str) -> Value {
        match act {
            "cause" => json!({"act": act, "file": "a/b.rs", "function": "tick",
                "cause": "The timer stalls.", "quote": "timer never advanced"}),
            "same" => json!({"act": act, "finding": ID, "quote": "timer never advanced"}),
            _ => json!({"act": act}),
        }
    }

    fn with(act: &str, member: &str, value: impl Into<Value>) -> String {
        let mut document = sound(act);
        document[member] = value.into();
        document.to_string()
    }

    #[test]
    fn each_answer_of_an_investigation_gives_its_act_with_its_members() {
        let quote = "timer never advanced".to_owned();
        let cause = Act::Cause(Cause {
            file: "a/b.rs".into(),
            function: "tick".into(),
            cause: Statement::new("The timer stalls.").unwrap(),
            quote: quote.clone(),
        });
        let finding = SubjectId::mint(Timestamp::from_millis(5), 0xab).unwrap();
        assert_eq!(finding.to_string(), ID);
        reads(&sound("cause").to_string(), Ok(cause));
        reads(&sound("same").to_string(), Ok(Act::Same(finding, quote)));
        reads("\n{ \"act\" : \"none\" }\t", Ok(Act::NoneFound));
    }

    fn taken<'a>(act: &str, member: &str, values: impl IntoIterator<Item = &'a str>) {
        for value in values {
            let document = with(act, member, value);
            let held = match (check(TurnEnd::EndTurn, document.as_bytes()), member) {
                (Ok(Act::Cause(said)), "file") => said.file,
                (Ok(Act::Cause(said)), "function") => said.function,
                (Ok(Act::Cause(said)), "cause") => said.cause.as_str().to_owned(),
                (Ok(Act::Cause(Cause { quote, .. }) | Act::Same(_, quote)), "quote") => quote,
                (Ok(Act::Same(finding, _)), "finding") => finding.to_string(),
                (other, _) => panic!("{document}: {other:?}"),
            };
            assert_eq!(held, value);
        }
    }

    fn refused<'a>(act: &str, member: &str, values: impl IntoIterator<Item = &'a str>) {
        for value in values {
            reads(&with(act, member, value), Err(Refusal::Text));
        }
    }

    #[test]
    fn a_path_is_1_to_256_bytes_of_plain_components() {
        let long = |last: &str| format!("{}{last}", "abc/".repeat(63));
        let (most, wide) = (long("abcd"), long("ab\u{e9}"));
        assert_eq!((most.len(), wide.len()), (256, 256));
        taken(
            "cause",
            "file",
            ["a", "..a/b..", "...", "a b/c", &most, &wide],
        );
        let broken = "|.|..|../x|/x|x/|a//b|a/./b|a/../b|a/..|a\\b|a/\u{1}b|a\nb|a\u{7f}|\u{85}/b";
        refused("cause", "file", broken.split('|'));
        refused("cause", "file", [&*long("abcde"), &long("abc\u{e9}")]);
    }

    #[test]
    fn a_function_is_an_ascii_identifier_of_1_to_128_bytes() {
        let long = |last: &str| format!("{}{last}", "x".repeat(126));
        taken("cause", "function", ["t", "_", "_9Z", "T_1", &long("xx")]);
        let broken = "|9a|\u{e9}|ti\u{e9}ck|a-b|a b|a::b|a\n|a(";
        refused("cause", "function", broken.split('|'));
        refused("cause", "function", [&*long("xxx"), &long("\u{e9}")]);
    }

    #[test]
    fn a_cause_and_a_quote_are_each_one_line_within_their_bounds() {
        let long = |last: &str| format!("{}{last}", "x".repeat(510));
        let wide = |last: &str| format!("{}{last}", "\u{e9}".repeat(7));
        for (act, member) in [("cause", "cause"), ("cause", "quote"), ("same", "quote")] {
            taken(
                act,
                member,
                [&*long("xx"), &long("\u{e9}"), &wide("xx"), &"x".repeat(16)],
            );
            refused(act, member, ["", &long("xxx"), &long("x\u{e9}")]);
            for control in ['\n', '\r', '\t', '\0', '\u{1b}', '\u{85}'] {
                refused(act, member, [&*format!("timer never{control}advanced")]);
            }
            let short = ["x", &"x".repeat(15), &wide("x")];
            match member {
                "cause" => taken(act, member, short),
                _ => refused(act, member, short),
            }
        }
    }

    #[test]
    fn a_finding_is_32_small_hexadecimal_digits() {
        let (long, capital, other) = (format!("{ID}0"), ID.replace('a', "A"), ID.replace('a', "g"));
        taken("same", "finding", [ID, &"f".repeat(32)]);
        refused("same", "finding", ["", &ID[1..], &long, &capital, &other]);
    }

    #[test]
    fn an_act_takes_its_own_members_each_one_time_and_no_member_of_another() {
        for act in ["cause", "same", "none", "quiet", "replay", "new", "post"] {
            for member in ["file", "function", "cause", "quote", "finding"] {
                let mut short = sound(act);
                if short.as_object_mut().unwrap().remove(member).is_some() {
                    reads(&short.to_string(), Err(Refusal::Parts));
                    let first = format!(r#"{{"{member}":"x","#);
                    let twice = sound(act).to_string().replacen('{', &first, 1);
                    reads(&twice, Err(Refusal::Form));
                } else if act == "post" {
                    reads(&with(act, member, ""), Err(Refusal::Act));
                } else if (act, member) != ("new", "cause") {
                    reads(&with(act, member, ""), Err(Refusal::Parts));
                }
                reads(&with(act, member, Value::Null), Err(Refusal::Form));
                reads(&with(act, member, 7), Err(Refusal::Form));
            }
            reads(&with(act, "line", "x"), Err(Refusal::Form));
            let failed = check(TurnEnd::Failed, sound(act).to_string().as_bytes());
            assert_eq!(failed, Err(Refusal::Turn), "{act}");
        }
    }
}
