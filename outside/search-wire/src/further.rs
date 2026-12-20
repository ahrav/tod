use std::sync::Arc;

use tod_core::port_error::PortErrorKind;
use tod_core::ports::search::Search;
use tod_core::records::{
    ClaimId, CompartmentId, ConnectionId, CorrelationId, EventId, Key, LinkId, NoteId, ScopeId,
    SourceId, SubjectId, TaskId, Timestamp, TraceId,
};

use crate::adapter::WireSearch;
use crate::provider::{Fault, Provider};
use crate::wire::{MAX_TEXT, SHARDS};

pub struct Rig {
    pub provider: Arc<Provider>,
    pub search: Box<dyn Search>,
    pub other: Box<dyn Search>,
}

impl Rig {
    #[must_use]
    pub fn sound() -> Self {
        let provider = Arc::new(Provider::default());
        Self {
            search: Box::new(WireSearch::new(provider.clone())),
            other: Box::new(WireSearch::new(provider.clone())),
            provider,
        }
    }

    #[cfg(feature = "mutants")]
    #[must_use]
    pub fn flawed(flaw: crate::flaw::Flaw) -> Self {
        let provider = Arc::new(Provider::default());
        Self {
            search: Box::new(WireSearch::flawed(provider.clone(), flaw)),
            other: Box::new(WireSearch::flawed(provider.clone(), flaw)),
            provider,
        }
    }
}

struct Made {
    home: CompartmentId,
    other: CompartmentId,
    keys: Vec<Key>,
    bits: u128,
}

const AT: Timestamp = Timestamp::from_millis(0);
const MINT: &str = "time 0 lies inside the id range";

fn made(run: u64, case: u8) -> Made {
    let draw = (u128::from(run) << 16) | (u128::from(case) << 8);
    let [home, other] = [1, 2].map(|n| CompartmentId::of(ScopeId::mint(AT, draw | n).expect(MINT)));
    let key = |n: u128| Key::Subject(SubjectId::mint(AT, draw | n).expect(MINT));
    Made {
        home,
        other,
        keys: (3..19).map(key).collect(),
        bits: draw | 0xff,
    }
}

fn space(compartment: CompartmentId) -> Vec<u8> {
    compartment.scope().to_bytes().to_vec()
}

fn index(search: &dyn Search, compartment: CompartmentId, key: &Key, text: &str) {
    let indexed = search.index(compartment, key.clone(), text);
    assert_eq!(indexed, Ok(()), "index answers");
}

fn found(search: &dyn Search, compartment: CompartmentId, text: &str, limit: usize) -> Vec<Key> {
    let mut keys = search
        .query(compartment, text, limit)
        .expect("query answers");
    keys.sort_unstable();
    keys
}

fn sorted(keys: &[Key]) -> Vec<Key> {
    let mut keys = keys.to_vec();
    keys.sort_unstable();
    keys
}

fn a_part_down_gives_every_key_or_an_error(rig: &Rig, run: u64) {
    let made = made(run, 1);
    for key in &made.keys[..4] {
        index(&*rig.search, made.home, key, "amber");
    }
    let all = sorted(&made.keys[..4]);
    for shard in 0..SHARDS {
        rig.provider.down(shard, true);
        let answer = rig.search.query(made.home, "amber", 8);
        rig.provider.down(shard, false);
        if let Ok(keys) = answer {
            let rule = "a query that a part of the index did not answer gives every matching key or an error";
            assert_eq!(sorted(&keys), all, "{rule}");
        }
    }
    let rule = "every key is found once every part answers";
    assert_eq!(found(&*rig.search, made.home, "amber", 8), all, "{rule}");
}

fn a_cut_reply_gives_every_key_or_an_error(rig: &Rig, run: u64) {
    let made = made(run, 2);
    for key in &made.keys[..4] {
        index(&*rig.search, made.home, key, "amber");
    }
    rig.provider.cut_after(Some(2));
    let answer = rig.search.query(made.home, "amber", 8);
    rig.provider.cut_after(None);
    if let Ok(keys) = answer {
        let rule = "a query whose reply was cut gives every matching key or an error";
        assert_eq!(sorted(&keys), sorted(&made.keys[..4]), "{rule}");
    }
}

fn every_key_is_found_past_one_page(rig: &Rig, run: u64) {
    let made = made(run, 3);
    for key in &made.keys[..12] {
        index(&*rig.search, made.home, key, "amber");
    }
    let all = sorted(&made.keys[..12]);
    for limit in [12, 20] {
        let rule = "a query gives every matching key when they number at most limit";
        assert_eq!(
            found(&*rig.search, made.home, "amber", limit),
            all,
            "{rule}"
        );
    }
    for limit in [5, 7, 11] {
        let mut keys = found(&*rig.search, made.home, "amber", limit);
        keys.dedup();
        let known = keys.iter().all(|key| all.contains(key));
        let rule = "a query gives limit distinct matching keys when more match";
        assert!(keys.len() == limit && known, "{rule}: {limit}");
    }
}

fn a_query_answers_from_no_view_behind_an_index_call(rig: &Rig, run: u64) {
    let made = made(run, 4);
    let first = &made.keys[0];
    index(&*rig.search, made.home, first, "amber");
    index(&*rig.search, made.home, first, "emerald");
    rig.provider.rewind(1);
    let (old, new) = (
        rig.search.query(made.home, "amber", 8),
        rig.search.query(made.home, "emerald", 8),
    );
    rig.provider.settle();
    let rule = "a query made after index answers Ok sees the new text or is an error";
    assert!(
        old.is_err() || old == Ok(Vec::new()),
        "{rule}: the old text"
    );
    assert!(
        new.is_err() || new == Ok(vec![first.clone()]),
        "{rule}: the new text"
    );
}

fn index_answers_ok_once_a_query_sees_the_text(rig: &Rig, run: u64) {
    let made = made(run, 5);
    let (first, second) = (&made.keys[0], &made.keys[1]);
    let rule = "a query made after index answers Ok sees the new text";
    rig.provider.lag(true);
    if rig.search.index(made.home, first.clone(), "amber").is_ok() {
        let seen = rig.other.query(made.home, "amber", 8);
        assert_eq!(seen, Ok(vec![first.clone()]), "{rule}: a view that lags");
    }
    rig.provider.settle();
    rig.provider.stall(true);
    if rig.search.index(made.home, second.clone(), "birch").is_ok() {
        let seen = rig.other.query(made.home, "birch", 8);
        assert_eq!(seen, Ok(vec![second.clone()]), "{rule}: a view that stands");
    }
    rig.provider.settle();
}

fn a_denied_query_is_refused(rig: &Rig, run: u64) {
    let made = made(run, 6);
    let (first, second) = (&made.keys[0], &made.keys[1]);
    index(&*rig.search, made.home, first, "amber");
    index(&*rig.search, made.other, second, "amber");
    rig.provider.deny(&space(made.home), true);
    let denied = rig.search.query(made.home, "amber", 8);
    let beside = rig.search.query(made.other, "amber", 8);
    rig.provider.settle();
    let kind = denied.map_err(|error| error.kind());
    let rule = "a query that the provider denies is refused";
    assert_eq!(kind, Err(PortErrorKind::Refused), "{rule}");
    let rule = "a denial in one compartment leaves another compartment's answer";
    assert_eq!(beside, Ok(vec![second.clone()]), "{rule}");
}

fn a_denied_index_is_refused_and_changes_nothing(rig: &Rig, run: u64) {
    let made = made(run, 7);
    let first = &made.keys[0];
    index(&*rig.search, made.home, first, "amber");
    rig.provider.deny(&space(made.home), true);
    let denied = rig.search.index(made.home, first.clone(), "emerald");
    rig.provider.settle();
    let kind = denied.map_err(|error| error.kind());
    let rule = "an index call that the provider denies is refused";
    assert_eq!(kind, Err(PortErrorKind::Refused), "{rule}");
    let rule = "a refused index call leaves the text";
    let kept = found(&*rig.search, made.home, "amber", 8);
    assert_eq!(kept, vec![first.clone()], "{rule}");
    assert_eq!(
        found(&*rig.search, made.home, "emerald", 8),
        Vec::new(),
        "{rule}"
    );
}

const NO_ANSWER: [Fault; 9] = [
    Fault::NotReached,
    Fault::Status(429),
    Fault::Status(503),
    Fault::Status(500),
    Fault::Dropped,
    Fault::Lost,
    Fault::Garbled,
    Fault::ShortList,
    Fault::OddDoc,
];

fn a_query_with_no_valid_answer_is_an_error(rig: &Rig, run: u64) {
    let made = made(run, 8);
    let first = &made.keys[0];
    index(&*rig.search, made.home, first, "amber");
    for fault in NO_ANSWER {
        rig.provider.arm(fault);
        let answer = rig.search.query(made.home, "amber", 8);
        rig.provider.settle();
        let rule = "a query that got no valid answer is an error";
        assert!(answer.is_err(), "{rule}: {fault:?} gave {answer:?}");
    }
    let rule = "the key is found once the provider answers";
    let kept = found(&*rig.search, made.home, "amber", 8);
    assert_eq!(kept, vec![first.clone()], "{rule}");
}

fn a_failed_index_is_an_error(rig: &Rig, run: u64) {
    let made = made(run, 9);
    let first = &made.keys[0];
    index(&*rig.search, made.home, first, "amber");
    for fault in &NO_ANSWER[..7] {
        rig.provider.arm(*fault);
        let answer = rig.search.index(made.home, first.clone(), "emerald");
        rig.provider.settle();
        let rule = "an index call that got no valid answer is an error";
        assert!(answer.is_err(), "{rule}: {fault:?}");
        let applied = matches!(fault, Fault::Lost | Fault::Garbled);
        let known = answer.is_err_and(|error| error.kind() != PortErrorKind::OutcomeUnknown);
        let rule = "an index call that answers Unavailable or Refused took no effect";
        assert!(!(known && applied), "{rule}: {fault:?}");
        if !applied {
            let kept = found(&*rig.search, made.home, "amber", 8);
            assert_eq!(
                kept,
                vec![first.clone()],
                "a failed index call leaves the text"
            );
        }
        index(&*rig.search, made.home, first, "amber");
    }
}

fn a_second_handle_sees_an_index_call(rig: &Rig, run: u64) {
    let made = made(run, 10);
    let first = &made.keys[0];
    index(&*rig.search, made.home, first, "amber");
    let rule = "a query on a second handle sees the text";
    let seen = found(&*rig.other, made.home, "amber", 8);
    assert_eq!(seen, vec![first.clone()], "{rule}");
    assert_eq!(found(&*rig.search, made.home, "amber", 8), seen, "{rule}");
    index(&*rig.other, made.home, first, "emerald");
    let rule = "a query sees a replacement made through a second handle";
    assert_eq!(
        found(&*rig.search, made.home, "amber", 8),
        Vec::new(),
        "{rule}"
    );
    let seen = found(&*rig.search, made.home, "emerald", 8);
    assert_eq!(seen, vec![first.clone()], "{rule}");
}

fn keys_of_every_kind_stand_apart(rig: &Rig, run: u64) {
    let made = made(run, 11);
    let (at, bits) = (AT, made.bits);
    let keys = [
        Key::Scope(ScopeId::mint(at, bits).expect(MINT)),
        Key::Event(EventId::mint(at, bits).expect(MINT)),
        Key::Task(TaskId::mint(at, bits).expect(MINT)),
        Key::Wait(CorrelationId::mint(at, bits).expect(MINT)),
        Key::TraceEntry(TraceId::mint(at, bits).expect(MINT)),
        Key::Subject(SubjectId::mint(at, bits).expect(MINT)),
        Key::Link(LinkId::mint(at, bits).expect(MINT)),
        Key::Claim(ClaimId::mint(at, bits).expect(MINT)),
        Key::Note(NoteId::mint(at, bits).expect(MINT)),
        Key::Spend(ScopeId::mint(at, bits).expect(MINT)),
        Key::SourceCursor(SourceId::new("feed").expect("a source id")),
        Key::Connection(ConnectionId::new("feed").expect("a connection id")),
    ];
    let text = |at: usize| format!("kind {at:02} of a key");
    for (at, key) in keys.iter().enumerate() {
        index(&*rig.search, made.home, key, &text(at));
    }
    for (at, key) in keys.iter().enumerate() {
        let rule = "keys of two kinds with the same bytes each hold their own text";
        let seen = found(&*rig.search, made.home, &text(at), 8);
        assert_eq!(seen, vec![key.clone()], "{rule}");
    }
}

fn a_limit_past_32_bits_is_a_limit(rig: &Rig, run: u64) {
    let made = made(run, 12);
    for key in &made.keys[..2] {
        index(&*rig.search, made.home, key, "amber");
    }
    for limit in [1 << 32, usize::MAX] {
        let rule = "a query gives every matching key under a limit past 32 bits";
        let seen = found(&*rig.search, made.home, "amber", limit);
        assert_eq!(seen, sorted(&made.keys[..2]), "{rule}");
    }
}

fn a_compartment_with_no_text_gives_an_empty_result(rig: &Rig, run: u64) {
    let made = made(run, 13);
    let rule = "a compartment that holds no text gives an empty result";
    assert_eq!(
        rig.search.query(made.home, "amber", 8),
        Ok(Vec::new()),
        "{rule}"
    );
}

fn a_long_text_is_held_whole_or_refused(rig: &Rig, run: u64) {
    let made = made(run, 14);
    let first = &made.keys[0];
    let [held, near] = ["x", "y"].map(|end| format!("{}{end}", "a".repeat(3_000)));
    index(&*rig.search, made.home, first, &held);
    let rule = "a text of 3,001 bytes is held whole";
    let seen = found(&*rig.search, made.home, &held, 8);
    assert_eq!(seen, vec![first.clone()], "{rule}");
    assert_eq!(
        found(&*rig.search, made.home, &near, 8),
        Vec::new(),
        "{rule}"
    );
    let long = "b".repeat(MAX_TEXT + 1);
    let refused = rig.search.index(made.home, first.clone(), &long);
    let kind = refused.map_err(|error| error.kind());
    let rule = "a text past the provider's bound is refused";
    assert_eq!(kind, Err(PortErrorKind::Refused), "{rule}");
    assert_eq!(found(&*rig.search, made.home, &held, 8), seen, "{rule}");
}

fn an_empty_text_replaces_the_text(rig: &Rig, run: u64) {
    let made = made(run, 15);
    let first = &made.keys[0];
    index(&*rig.search, made.home, first, "amber");
    if rig.search.index(made.home, first.clone(), "").is_ok() {
        let rule = "indexing a key again with an empty text replaces its text";
        assert_eq!(
            found(&*rig.search, made.home, "amber", 8),
            Vec::new(),
            "{rule}"
        );
    }
}

fn each_failure_has_its_kind(rig: &Rig, run: u64) {
    use PortErrorKind::{OutcomeUnknown, Unavailable};
    let made = made(run, 16);
    let first = &made.keys[0];
    index(&*rig.search, made.home, first, "amber");
    let kinds = [
        (Fault::NotReached, Unavailable),
        (Fault::Status(429), Unavailable),
        (Fault::Status(503), Unavailable),
        (Fault::Status(500), OutcomeUnknown),
        (Fault::Dropped, OutcomeUnknown),
        (Fault::Garbled, OutcomeUnknown),
    ];
    for (fault, kind) in kinds {
        rig.provider.arm(fault);
        let read = rig.search.query(made.home, "amber", 8);
        rig.provider.arm(fault);
        let write = rig.search.index(made.home, first.clone(), "amber");
        rig.provider.settle();
        let rule = "a declined call is Unavailable and a call with no valid answer OutcomeUnknown";
        assert_eq!(
            read.map_err(|error| error.kind()),
            Err(kind),
            "{rule}: {fault:?}"
        );
        assert_eq!(
            write.map_err(|error| error.kind()),
            Err(kind),
            "{rule}: {fault:?}"
        );
    }
}

pub type Case = fn(&Rig, u64);

pub const CASES: [(&str, Case); 16] = [
    ("A part down", a_part_down_gives_every_key_or_an_error),
    ("B cut reply", a_cut_reply_gives_every_key_or_an_error),
    ("C past one page", every_key_is_found_past_one_page),
    (
        "D view behind",
        a_query_answers_from_no_view_behind_an_index_call,
    ),
    (
        "E index then seen",
        index_answers_ok_once_a_query_sees_the_text,
    ),
    ("F denied query", a_denied_query_is_refused),
    (
        "G denied index",
        a_denied_index_is_refused_and_changes_nothing,
    ),
    (
        "H query no answer",
        a_query_with_no_valid_answer_is_an_error,
    ),
    ("I index no answer", a_failed_index_is_an_error),
    ("J second handle", a_second_handle_sees_an_index_call),
    ("K key kinds", keys_of_every_kind_stand_apart),
    ("L wide limit", a_limit_past_32_bits_is_a_limit),
    (
        "M no text",
        a_compartment_with_no_text_gives_an_empty_result,
    ),
    ("N long text", a_long_text_is_held_whole_or_refused),
    ("O empty text", an_empty_text_replaces_the_text),
    ("P kinds", each_failure_has_its_kind),
];

pub fn further(rig: &Rig, run: u64) {
    for (_, case) in CASES {
        case(rig, run);
    }
}
