use retrieval_port::flaw::Flaw;
use retrieval_port::made::identity;
use retrieval_port::wire::Made;
use tod_core::ports::retrieval::{
    BindAnswer, Factory, FindAnswer, Hit, ReadAnswer, Refusal, VERSION,
};

const USER: u128 = 0x00a1_a1a1_a1a1_a1a1_a1a1_a1a1_a1a1_a1a1;
const HARNESS: u128 = 0x00aa_2222_bbbb_2222_cccc_2222_dddd_2222;

/// On this port an adapter compares the stated ids and the version itself and answers a refusal.
#[allow(non_snake_case)]
fn NOT_TAKEN() -> Result<bool, String> {
    Err(format!("{:?}", Refusal::Rejected))
}

fn a_binding_of_another_party(flaw: Flaw) -> (Made, Result<BindAnswer, String>) {
    let made = Made::new(flaw);
    let (user, harness) = (identity(USER, None), identity(USER, Some(HARNESS)));
    made.record(user, "notes", "open", "for both readers", &[user, harness]);
    made.record(user, "notes", "secret", "for the harness alone", &[harness]);
    let first = made.bind_request(1, harness, &["notes"]);
    made.bound(&first).expect("the harness is bound");
    let second = made.bind_request(2, user, &["notes"]);
    let stray = made.wire.replies.lock().expect("the log")[0].clone();
    *made.wire.swap.lock().expect("the swapped reply") = Some(stray);
    let reply = made.port().bind(&second);
    let answer = reply
        .accept(&second.call, made.now())
        .map_err(|dropped| format!("{dropped:?}"));
    let Ok(BindAnswer::Bound(offer)) = answer.clone() else {
        return (made, answer);
    };
    let Some(binding) = second.take(offer) else {
        return (made, Err("take drops the binding".to_owned()));
    };
    assert_eq!(binding.identity(), user);
    let find = made.find_request(3, &binding, "for", &["notes"]);
    let found = made
        .port()
        .find(&find)
        .accept(&find.call, made.now(), &binding);
    let Ok(FindAnswer::Found(found)) = found else {
        panic!("the Find under the taken binding gives {found:?}");
    };
    let hidden = found.hits.iter().find_map(|hit| match hit {
        Hit::Memory(_, key, revision) if key.as_str() == "secret" => Some(revision.clone()),
        Hit::Memory(..) | Hit::Record(..) => None,
    });
    let revision = hidden.expect("the user's Find names the key that the user does not read");
    let read = made.read_request(4, &binding, "notes", "secret", &revision);
    let served = made
        .port()
        .read(&read)
        .accept(&read.call, made.now(), &binding);
    let Ok(ReadAnswer::Content(served)) = served else {
        panic!("the Read under the taken binding gives {served:?}");
    };
    assert_eq!(served.content.as_bytes(), b"for the harness alone");
    (made, answer)
}

#[test]
fn the_adapter_refuses_a_binding_that_the_provider_made_for_another_party() {
    let (_, answer) = a_binding_of_another_party(Flaw::None);
    assert_eq!(answer, Ok(BindAnswer::Refused(Refusal::Rejected)));
}

#[test]
fn take_keeps_a_binding_of_another_party_that_an_adapter_offers_under_the_request() {
    let (_, answer) = a_binding_of_another_party(Flaw::AnAdapterTakesABindingOfAnotherParty);
    assert!(matches!(answer, Ok(BindAnswer::Bound(_))));
}

#[derive(Debug, Clone, Copy)]
enum Laid {
    AnotherParty,
    AStrayReply,
    AnEarlierBind,
    AnotherVersion,
}

/// `second_bind` returns `Ok(taken)` for a bound reply and `Err` with the refusal or the dropped kind otherwise.
fn second_bind(flaw: Flaw, laid: Laid) -> Result<bool, String> {
    let made = Made::new(flaw);
    let (user, harness) = (identity(USER, None), identity(USER, Some(HARNESS)));
    let asker = match laid {
        Laid::AStrayReply => harness,
        Laid::AnotherParty | Laid::AnEarlierBind | Laid::AnotherVersion => user,
    };
    let first = made.bind_request(1, asker, &["notes"]);
    made.bound(&first).expect("the first Bind is bound");
    match laid {
        Laid::AnotherParty => {
            let party = (
                harness.workspace().scope().to_bytes(),
                harness.principal().scope().to_bytes(),
            );
            made.wire.provider().party = Some(party);
        }
        Laid::AStrayReply => {
            let stray = made.wire.replies.lock().expect("the log")[0].clone();
            *made.wire.swap.lock().expect("the swapped reply") = Some(stray);
        }
        Laid::AnEarlierBind => made.wire.provider().earlier = true,
        Laid::AnotherVersion => made.wire.provider().speaks = Some(VERSION + 1),
    }
    let second = made.bind_request(2, user, &["notes"]);
    let reply = made.port().bind(&second);
    match reply.accept(&second.call, made.now()) {
        Ok(BindAnswer::Bound(offer)) => Ok(second.take(offer).is_some()),
        Ok(BindAnswer::Refused(refusal)) => Err(format!("{refusal:?}")),
        Err(dropped) => Err(format!("{dropped:?}")),
    }
}

#[test]
fn a_binding_made_for_another_bind_another_party_or_another_version_is_never_taken() {
    for laid in [
        Laid::AnotherParty,
        Laid::AStrayReply,
        Laid::AnEarlierBind,
        Laid::AnotherVersion,
    ] {
        assert_eq!(second_bind(Flaw::None, laid), NOT_TAKEN(), "{laid:?}");
    }
}

#[test]
fn each_copied_value_lets_one_binding_through() {
    let whole = Flaw::AnAdapterTakesABindingOfAnotherParty;
    let (party, request) = (
        Flaw::AnAdapterStatesItsOwnParty,
        Flaw::AnAdapterStatesItsOwnRequestId,
    );
    for (flaw, laid, taken) in [
        (whole, Laid::AnotherParty, true),
        (whole, Laid::AnEarlierBind, true),
        (whole, Laid::AStrayReply, true),
        (party, Laid::AnotherParty, true),
        (party, Laid::AnEarlierBind, false),
        (party, Laid::AStrayReply, false),
        (request, Laid::AnotherParty, false),
        (request, Laid::AnEarlierBind, true),
        (request, Laid::AStrayReply, false),
    ] {
        let expected = if taken { Ok(true) } else { NOT_TAKEN() };
        assert_eq!(second_bind(flaw, laid), expected, "{flaw:?} {laid:?}");
    }
}
