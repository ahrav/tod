use std::path::{Path, PathBuf};

use retrieval_port::set::{directory, load};
use retrieval_socket::factory::Socketed;
use tod_core::ports::retrieval::conformance;

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("the test's directory");
    dir
}

#[test]
fn the_suite_passes_over_the_adapter_behind_a_socket_and_plays_every_step() {
    let set = load(&directory()).expect("the six files load");
    let made = Socketed::new(Path::new(env!("CARGO_BIN_EXE_provider")), &scratch("suite"));
    let played = conformance(&made, &set);
    assert_eq!(played.not_played, Vec::<String>::new());
    let calls = set.steps().filter(|step| step.stage.is_none()).count();
    assert_eq!(played.calls.len(), calls);
    assert!(!played.accepted.is_empty());
    for accepted in &played.accepted {
        assert!(accepted.ends > accepted.accepted_at);
    }
}
