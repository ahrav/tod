use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use retrieval_port::seeded::principals;
use retrieval_port::set::{directory, load};
use retrieval_socket::factory::Socketed;
use tod_core::ports::retrieval::{
    BindAnswer, BindRequest, Call, Factory, Operation, VERSION, conformance,
};
use tod_core::records::{CorrelationId, Timestamp};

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

/// `bind` returns `Ok(taken)` for a bound reply and `Err` with the refusal or the dropped kind otherwise.
fn bind(made: &Socketed, draw: u128) -> Result<bool, String> {
    let id = CorrelationId::mint(Timestamp::from_millis(0), draw).expect("time 0");
    let deadline = Timestamp::from_millis(made.now().as_millis() + 1_000);
    let request = BindRequest {
        call: Call { id, deadline },
        identity: principals()[0],
        sources: BTreeSet::new(),
        operations: BTreeSet::from([Operation::Find]),
        session: None,
        versions: BTreeSet::from([VERSION]),
    };
    match made.port().bind(&request).accept(&request.call, made.now()) {
        Ok(BindAnswer::Bound(offer)) => Ok(request.take(offer).is_some()),
        Ok(BindAnswer::Refused(refusal)) => Err(format!("{refusal:?}")),
        Err(dropped) => Err(format!("{dropped:?}")),
    }
}

#[test]
fn a_binding_that_states_an_earlier_binds_request_id_is_not_taken_behind_the_socket() {
    let made = Socketed::new(
        Path::new(env!("CARGO_BIN_EXE_provider")),
        &scratch("earlier"),
    );
    assert_eq!(bind(&made, 1), Ok(true));
    made.remote.earlier();
    assert_eq!(bind(&made, 2), Err("Rejected".to_owned()));
    assert_eq!(bind(&made, 3), Ok(true));
}
