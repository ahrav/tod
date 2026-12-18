use tod_listener_https::{Answer, Code};

use super::unavailable;
use crate::serve::health::Shown;

/// When `shown.bytes()` is empty, `answer` returns HTTP 503 with an empty body.
#[must_use]
pub(crate) fn answer(shown: &Shown) -> Answer {
    let bytes = shown.bytes();
    if bytes.is_empty() {
        return unavailable();
    }
    Answer {
        code: Code::Ok,
        body: bytes.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::answer;
    use crate::serve::health::Shown;

    #[test]
    fn a_slot_with_no_document_answers_503_with_0_bytes_and_a_shown_one_200_with_its_bytes() {
        let shown = Shown::default();
        let head =
            b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        assert_eq!(answer(&shown).bytes(), head);
        shown.show(br#"{"v":1}"#.to_vec());
        let answer = answer(&shown);
        assert_eq!(answer.code, tod_listener_https::Code::Ok);
        assert_eq!(answer.body, br#"{"v":1}"#);
    }
}
