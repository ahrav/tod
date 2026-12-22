use std::path::{Path, PathBuf};

use retrieval_port::frames::FIND;
use retrieval_port::seeded::principals;
use retrieval_port::set::{directory, load};
use retrieval_socket::factory::Socketed;
use retrieval_socket::link::Waiting;
use retrieval_socket::scene::{Scene, query};
use retrieval_socket::served::{DIE_INSIDE, EARLIER_AHEAD, SHORT, SILENT, STALL};
use tod_core::ports::retrieval::conformance;

const WHOLE: &str = "whole [notes:k1@r1,notes:k2@r1] more=false";
const DROPPED: &str = "partial [] more=false gaps: notes unavailable dropped";
const UNAVAILABLE: &str = "partial [] more=false gaps: notes unavailable unavailable";

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("the test's directory");
    dir
}

fn program() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_provider"))
}

const FORMS: [(Waiting, &str); 2] = [(Waiting::BySocket, "s"), (Waiting::ByThread, "t")];

#[test]
fn the_suite_passes_over_the_routed_adapter_and_plays_every_step() {
    let set = load(&directory()).expect("the six files load");
    for (waiting, name) in FORMS {
        let made = Socketed::routed_by(program(), &scratch(&format!("rsuite{name}")), waiting);
        let played = conformance(&made, &set);
        assert_eq!(played.not_played, Vec::<String>::new(), "{waiting:?}");
        let calls = set.steps().filter(|step| step.stage.is_none()).count();
        assert_eq!(played.calls.len(), calls, "{waiting:?}");
    }
}

#[test]
fn the_routed_adapter_serves_the_call_behind_each_fault() {
    for (waiting, name) in FORMS {
        served_behind_each_fault(waiting, &scratch(&format!("rsides{name}")));
    }
}

fn served_behind_each_fault(waiting: Waiting, dir: &Path) {
    let mut scene = Scene::routed_by(program(), dir, &[principals()[0]], waiting);
    let lay = |scene: &Scene| {
        scene.record(0, "notes", "k1", "qzvkt one");
        scene.record(0, "notes", "k2", "qzvkt two");
    };
    lay(&scene);
    let asked = query("qzvkt", 8, 200, &["notes"]);
    assert_eq!(scene.timed(0, &asked).0, WHOLE, "{waiting:?}");
    for (kind, value, told) in [
        (EARLIER_AHEAD, 0, WHOLE),
        (SILENT, 0, DROPPED),
        (STALL, 5, DROPPED),
        (SHORT, 3, UNAVAILABLE),
    ] {
        scene.remote.arm(kind, FIND, value);
        assert_eq!(scene.timed(0, &asked).0, told, "fault {kind} {waiting:?}");
        assert_eq!(
            scene.timed(0, &asked).0,
            WHOLE,
            "behind fault {kind} {waiting:?}"
        );
    }
    scene.remote.arm(DIE_INSIDE, FIND, 5);
    assert_eq!(scene.timed(0, &asked).0, UNAVAILABLE);
    assert_eq!(scene.timed(0, &asked).0, UNAVAILABLE);
    scene.remote.again();
    lay(&scene);
    assert_eq!(scene.timed(0, &asked).0, WHOLE);
}
