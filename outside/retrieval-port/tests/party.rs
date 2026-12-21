use retrieval_port::flaw::Flaw;
use retrieval_port::made::identity;
use retrieval_port::wire::Made;
use tod_core::ports::retrieval::{BindAnswer, Factory, FindAnswer, Hit, ReadAnswer, Refusal};

const USER: u128 = 0x00a1_a1a1_a1a1_a1a1_a1a1_a1a1_a1a1_a1a1;
const HARNESS: u128 = 0x00aa_2222_bbbb_2222_cccc_2222_dddd_2222;

/// The transport delivers, as the reply to the user's Bind, the binding that the provider made for the harness.
fn a_binding_of_another_party(flaw: Flaw) -> (Made, Result<BindAnswer, String>) {
    let made = Made::new(flaw);
    let (user, harness) = (identity(USER, None), identity(USER, Some(HARNESS)));
    made.record(user, "notes", "open", "for both readers", &[user, harness]);
    made.record(user, "notes", "secret", "for the harness alone", &[harness]);
    let first = made.bind_request(1, harness, &["notes"]);
    made.bound(&first).expect("the harness is bound");
    let second = made.bind_request(2, user, &["notes"]);
    let mut stray = made.wire.replies.lock().expect("the log")[0].clone();
    stray[1..17].copy_from_slice(&second.call.id.to_bytes());
    made.wire
        .ahead
        .lock()
        .expect("the frames ahead")
        .push(stray);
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
