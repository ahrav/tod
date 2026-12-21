use retrieval_port::flaw::Flaw;
use retrieval_port::set::{directory, load};
use retrieval_port::wire::Made;
use tod_core::ports::retrieval::conformance;

#[test]
fn the_suite_passes_over_the_adapter_and_plays_every_step() {
    let set = load(&directory()).expect("the six files load");
    let made = Made::new(Flaw::None);
    let played = conformance(&made, &set);
    assert_eq!(played.not_played, Vec::<String>::new());
    let calls = set.steps().filter(|step| step.stage.is_none()).count();
    assert_eq!(played.calls.len(), calls);
    assert!(!played.accepted.is_empty());
    for accepted in &played.accepted {
        assert!(accepted.ends > accepted.accepted_at);
    }
}
