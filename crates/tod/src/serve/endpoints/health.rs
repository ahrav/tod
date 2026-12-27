use tod_listener_https::{Answer, Code};

use crate::serve::health::Shown;

#[must_use]
pub(crate) fn answer(shown: &Shown) -> Answer {
    Answer {
        code: Code::Ok,
        body: shown.bytes().to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use tod_core::ports::clock::InMemoryClock;
    use tod_core::records::Timestamp;

    use super::answer;
    use crate::serve::Stops;
    use crate::serve::args;
    use crate::serve::health::{Figures, HealthFile, Shown};
    use crate::serve::layout::Layout;

    #[test]
    fn a_shown_document_answers_200_with_its_bytes() {
        let words = [
            "--mode",
            "shadow",
            "--port",
            "8443",
            "--destination",
            "private",
            "--region",
            "r1",
        ];
        let Ok(args) = args::parse(words.map(Into::into)) else {
            panic!("the words of a start");
        };
        let layout = Layout::new(Path::new("/")).expect("a layout");
        let clock = Arc::new(InMemoryClock::new(Timestamp::from_millis(1)));
        let stops: Stops = Arc::new(|_| {});
        let file = HealthFile::new(&layout, args.region().clone(), clock, stops);
        let figures = Figures {
            at_ms: None,
            paused: None,
            leases_held: 0,
            state: "unreadable",
            accepted: None,
            pending: None,
            oldest_pending_age_ms: None,
            append_failure_kind: None,
            append_failure_age_ms: None,
            unread: None,
            pending_after_ms: None,
            old_work: None,
            refused_direct: 0,
            refused_verified: 0,
            passes: 0,
        };
        let document = file.document(&figures);
        let supplied = document.bytes().to_vec();
        let shown = Shown::new(document);
        let answer = answer(&shown);
        assert_eq!(answer.code, tod_listener_https::Code::Ok);
        assert_eq!(answer.body, supplied);
    }
}
