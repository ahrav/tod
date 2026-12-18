use tod_listener_https::{Answer, Code};

use crate::serve::health::Shown;

/// `answer` serves the last document the loop showed from `shown`.
#[must_use]
pub fn answer(shown: &Shown) -> Answer {
    Answer {
        code: Code::Ok,
        body: shown.bytes().to_vec(),
    }
}
