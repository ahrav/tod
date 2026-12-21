use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use retrieval_port::frames::FIND;
use retrieval_port::seeded::principals;
use retrieval_port::set::{directory, load};
use retrieval_socket::desk::wall;
use retrieval_socket::factory::Socketed;
use retrieval_socket::link::{Mend, Reading};
use retrieval_socket::scene::{Scene, query};
use retrieval_socket::served::SILENT;
use tod_core::ports::retrieval::conformance;
use tod_core::records::Timestamp;

const DEADLINE: u64 = 200;
const MARGIN: u64 = 50;
const WHOLE: &str = "whole [notes:k1@r1,notes:k2@r1] more=false";
const DROPPED: &str = "partial [] more=false gaps: notes unavailable dropped";

fn scene(name: &str, clock: Reading) -> Scene {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("the test's directory");
    let program = Path::new(env!("CARGO_BIN_EXE_provider"));
    let margin = Duration::from_millis(MARGIN);
    let people = [principals()[0]];
    let scene = Scene::watched(program, &dir, &people, clock, Mend::Fresh, margin);
    scene.record(0, "notes", "k1", "qzvkt one");
    scene.record(0, "notes", "k2", "qzvkt two");
    scene
}

fn call(scene: &mut Scene) -> (String, u128) {
    scene.timed(0, &query("qzvkt", 8, DEADLINE, &["notes"]))
}

fn returned_by_the_deadline_and_the_margin(micros: u128) {
    let (least, most) = (DEADLINE, DEADLINE + MARGIN + 40);
    assert!(micros >= u128::from(least) * 1_000, "{micros}");
    assert!(micros <= u128::from(most) * 1_000, "{micros}");
}

#[test]
fn a_call_with_no_fault_is_whole_behind_the_wrapper() {
    let mut scene = scene("plain", Arc::new(wall));
    assert_eq!(call(&mut scene).0, WHOLE);
    assert_eq!(call(&mut scene).0, WHOLE);
}

#[test]
fn an_adapter_whose_clock_stands_still_is_left_at_the_deadline_and_the_margin() {
    let built = wall();
    let mut scene = scene("still", Arc::new(move || built));
    assert_eq!(call(&mut scene).0, WHOLE);
    scene.remote.arm(SILENT, FIND, 0);
    let (told, micros) = call(&mut scene);
    assert_eq!(told, DROPPED);
    returned_by_the_deadline_and_the_margin(micros);
    let (told, micros) = call(&mut scene);
    assert_eq!(told, DROPPED, "the inner adapter is still inside its call");
    returned_by_the_deadline_and_the_margin(micros);
}

#[test]
fn an_adapter_whose_clock_runs_behind_is_left_at_the_deadline_and_the_margin() {
    let behind = || Timestamp::from_millis(wall().as_millis().saturating_sub(150));
    let mut scene = scene("behind", Arc::new(behind));
    scene.remote.arm(SILENT, FIND, 0);
    let (told, micros) = call(&mut scene);
    assert_eq!(told, DROPPED);
    returned_by_the_deadline_and_the_margin(micros);
    assert_eq!(call(&mut scene).0, WHOLE);
}

#[test]
fn the_suite_passes_over_the_wrapped_adapter_and_plays_every_step() {
    let set = load(&directory()).expect("the six files load");
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("suite{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("the test's directory");
    let program = Path::new(env!("CARGO_BIN_EXE_provider"));
    let margin = Duration::from_millis(MARGIN);
    let made = Socketed::watched(program, &dir, Arc::new(wall), margin);
    let played = conformance(&made, &set);
    assert_eq!(played.not_played, Vec::<String>::new());
    assert!(!played.accepted.is_empty());
}
