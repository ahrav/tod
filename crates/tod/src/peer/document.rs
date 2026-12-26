use serde::Deserialize;

use crate::link::TurnEnd;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Quiet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Turn,
    Form,
    Act,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    act: String,
}

pub fn check(end: TurnEnd, bytes: &[u8]) -> Result<Act, Refusal> {
    if end != TurnEnd::EndTurn {
        return Err(Refusal::Turn);
    }
    let document = object(bytes).ok_or(Refusal::Form)?;
    match document.act.as_str() {
        "quiet" => Ok(Act::Quiet),
        _ => Err(Refusal::Act),
    }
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
}
