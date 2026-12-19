use retrieval_wire::cases::{controls, plain, run};
use retrieval_wire::flaw::Flaw;

#[test]
fn the_consumer_passes_every_case_with_no_control() {
    for case in plain() {
        assert_eq!(run(&case, Flaw::None), Ok(()), "{}", case.name);
    }
}

#[test]
fn the_consumer_passes_every_case_under_a_control() {
    for case in controls() {
        assert_eq!(run(&case, Flaw::None), Ok(()), "{}", case.name);
    }
}
