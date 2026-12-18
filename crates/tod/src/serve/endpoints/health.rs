use tod_listener_https::{Answer, Code};

use crate::serve::health::Shown;

#[must_use]
pub(crate) fn answer(shown: &Shown) -> Answer {
    Answer {
        code: Code::Ok,
        body: shown.bytes().to_vec(),
    }
}
