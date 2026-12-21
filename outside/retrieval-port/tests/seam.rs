use retrieval_port::flaw::Flaw;
use retrieval_port::frames::{FIND, Out, READ, REPLY};
use retrieval_port::made::identity;
use retrieval_port::wire::Made;
use tod_core::identity::Identity;
use tod_core::ports::retrieval::{
    BindAnswer, Binding, Call, Candidate, Cover, Dropped, Factory, FindAnswer, Freshness, Hit,
    ReadAnswer, Refusal, Revision,
};
use tod_core::records::{ClaimId, Key, Statement, Timestamp};

const USER: u128 = 0x00a1_a1a1_a1a1_a1a1_a1a1_a1a1_a1a1_a1a1;

#[test]
fn a_bind_carries_the_session_name_that_the_caller_gave() {
    for (flaw, bound) in [
        (Flaw::None, true),
        (Flaw::AnAdapterDropsTheSessionName, false),
    ] {
        let made = Made::new(flaw);
        made.wire.provider().needs_session = true;
        let mut request = made.bind_request(1, identity(USER, None), &["notes"]);
        let answer = made.port().bind(&request).accept(&request.call, made.now());
        assert_eq!(
            matches!(answer, Ok(BindAnswer::Bound(_))),
            bound,
            "{flaw:?}: {answer:?}"
        );
        request.session = None;
        request.call = made.call(2);
        let answer = made.port().bind(&request).accept(&request.call, made.now());
        assert_eq!(
            answer,
            Ok(BindAnswer::Refused(Refusal::Session)),
            "{flaw:?}"
        );
    }
}

struct Scene {
    made: Made,
    user: Identity,
    binding: Binding,
    style: Revision,
}

fn scene(flaw: Flaw) -> Scene {
    let made = Made::new(flaw);
    let user = identity(USER, None);
    let style = made.record(user, "notes", "style", "short sentences alfa", &[user]);
    made.record(user, "notes", "tone", "calm tone beta", &[user]);
    let binding = made
        .bound(&made.bind_request(1, user, &["notes"]))
        .expect("the user is bound");
    Scene {
        made,
        user,
        binding,
        style,
    }
}

impl Scene {
    fn ahead(&self, frame: Out) {
        self.made
            .wire
            .ahead
            .lock()
            .expect("the frames ahead")
            .push(frame.0);
    }

    fn head(&self, tag: u8, call: &Call, binding: &str, version: u32) -> Out {
        Out::tag(tag | REPLY)
            .id(call.id.to_bytes())
            .text(binding)
            .word(version)
    }

    fn find(&self, draw: u128, query: &str) -> (Call, Result<FindAnswer, Dropped>) {
        let request = self
            .made
            .find_request(draw, &self.binding, query, &["notes"]);
        let reply = self.made.port().find(&request);
        (
            request.call,
            reply.accept(&request.call, self.made.now(), &self.binding),
        )
    }

    fn keys(answer: &Result<FindAnswer, Dropped>) -> Vec<String> {
        let Ok(FindAnswer::Found(found)) = answer else {
            return vec![format!("{answer:?}")];
        };
        let key = |hit: &Hit| match hit {
            Hit::Memory(_, key, _) => key.as_str().to_owned(),
            Hit::Record(_, version) => format!("record at {version}"),
        };
        found.hits.iter().map(key).collect()
    }
}

#[test]
fn a_call_returns_its_own_reply_behind_an_earlier_calls_reply() {
    for (flaw, expected) in [
        (Flaw::None, "tone"),
        (Flaw::AnAdapterTakesTheFirstFrame, "style"),
    ] {
        let scene = scene(flaw);
        let (_, first) = scene.find(2, "alfa");
        assert_eq!(Scene::keys(&first), ["style"]);
        let earlier = scene.made.wire.replies.lock().expect("the log")[1].clone();
        scene.ahead(Out(earlier));
        let (_, second) = scene.find(3, "beta");
        assert_eq!(Scene::keys(&second), [expected], "{flaw:?}");
    }
}

#[test]
fn a_reply_under_another_binding_is_dropped_as_mismatched() {
    let cases = [
        (Flaw::None, Err(Dropped::Mismatched)),
        (Flaw::AnAdapterNamesTheBindingItAsked, Ok(FindAnswer::Ended)),
    ];
    for (flaw, expected) in cases {
        let scene = scene(flaw);
        let request = scene
            .made
            .find_request(2, &scene.binding, "alfa", &["notes"]);
        scene.ahead(
            scene
                .head(FIND, &request.call, "another-binding", 1)
                .byte(2),
        );
        let reply = scene.made.port().find(&request);
        let answer = reply.accept(&request.call, scene.made.now(), &scene.binding);
        assert_eq!(answer, expected, "{flaw:?}");
    }
}

#[test]
fn a_reply_that_speaks_another_version_is_dropped_for_its_version() {
    let cases = [
        (Flaw::None, Err(Dropped::Version)),
        (Flaw::AnAdapterSpeaksItsOwnVersion, Ok(FindAnswer::Ended)),
    ];
    for (flaw, expected) in cases {
        let scene = scene(flaw);
        let request = scene
            .made
            .find_request(2, &scene.binding, "alfa", &["notes"]);
        let named = scene.binding.id().as_str();
        scene.ahead(scene.head(FIND, &request.call, named, 2).byte(2));
        let reply = scene.made.port().find(&request);
        let answer = reply.accept(&request.call, scene.made.now(), &scene.binding);
        assert_eq!(answer, expected, "{flaw:?}");
    }
}

#[test]
fn content_states_the_revision_that_the_provider_served() {
    let cases = [
        (Flaw::None, "r9"),
        (Flaw::AnAdapterGivesContentTheExpectedRevision, "r1"),
    ];
    for (flaw, expected) in cases {
        let scene = scene(flaw);
        let request = scene
            .made
            .read_request(2, &scene.binding, "notes", "style", &scene.style);
        let head = scene.head(READ, &request.call, scene.binding.id().as_str(), 1);
        scene.ahead(
            head.byte(0)
                .bytes(b"other text")
                .text("r9")
                .text("session=made")
                .byte(2)
                .text(""),
        );
        let reply = scene.made.port().read(&request);
        let answer = reply.accept(&request.call, scene.made.now(), &scene.binding);
        let Ok(ReadAnswer::Content(served)) = answer else {
            panic!("{flaw:?}: {answer:?}");
        };
        assert_eq!(served.revision.as_str(), expected, "{flaw:?}");
        assert_eq!(scene.style.as_str(), "r1");
    }
}

#[test]
fn a_record_hit_states_the_version_that_the_provider_stated() {
    let cases = [
        (Flaw::None, 99),
        (Flaw::AnAdapterGivesARecordHitItsCandidatesVersion, 3),
    ];
    for (flaw, expected) in cases {
        let scene = scene(flaw);
        let mut request = scene
            .made
            .find_request(2, &scene.binding, "alfa", &["notes"]);
        let claim = ClaimId::mint(Timestamp::from_millis(0), 7).expect("time 0");
        let text = Statement::new("a record alfa").expect("a statement");
        request.candidates.push(Candidate {
            key: Key::Claim(claim),
            version: 3,
            text,
        });
        let head = scene.head(FIND, &request.call, scene.binding.id().as_str(), 1);
        let hit = head.byte(0).word(1).byte(0).word(0).long(99).byte(0);
        scene.ahead(hit.word(1).text("tod").byte(0).byte(2).text(""));
        let reply = scene.made.port().find(&request);
        let answer = reply.accept(&request.call, scene.made.now(), &scene.binding);
        assert_eq!(
            Scene::keys(&answer),
            [format!("record at {expected}")],
            "{flaw:?}"
        );
    }
}

#[test]
fn a_source_that_the_reply_does_not_report_has_no_cover() {
    let whole = Some(Cover::Whole(Freshness::Unstated));
    for (flaw, expected) in [
        (Flaw::None, None),
        (Flaw::AnAdapterFillsAnUnreportedCover, whole),
    ] {
        let scene = scene(flaw);
        let request = scene
            .made
            .find_request(2, &scene.binding, "alfa", &["notes"]);
        let head = scene.head(FIND, &request.call, scene.binding.id().as_str(), 1);
        scene.ahead(head.byte(0).word(0).byte(0).word(0));
        let reply = scene.made.port().find(&request);
        let answer = reply.accept(&request.call, scene.made.now(), &scene.binding);
        let Ok(FindAnswer::Found(found)) = answer else {
            panic!("{flaw:?}: {answer:?}");
        };
        assert_eq!(
            found.covers.get(&request.sources[0]).cloned(),
            expected,
            "{flaw:?}"
        );
    }
}

#[test]
fn a_reply_that_cannot_be_read_is_unavailable_and_never_an_empty_result() {
    for flaw in [Flaw::None, Flaw::AnAdapterReadsAnUnreadableReplyAsEmpty] {
        let scene = scene(flaw);
        let request = scene
            .made
            .find_request(2, &scene.binding, "alfa", &["notes"]);
        let head = scene.head(FIND, &request.call, scene.binding.id().as_str(), 1);
        scene.ahead(head.byte(9));
        let reply = scene.made.port().find(&request);
        let answer = reply.accept(&request.call, scene.made.now(), &scene.binding);
        let empty = matches!(&answer, Ok(FindAnswer::Found(found)) if found.hits.is_empty());
        assert_eq!(empty, flaw != Flaw::None, "{flaw:?}: {answer:?}");
        assert!(flaw != Flaw::None || answer == Ok(FindAnswer::Unavailable));
        assert_eq!(scene.user, scene.binding.identity());
    }
}
