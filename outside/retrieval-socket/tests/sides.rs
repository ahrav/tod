use std::path::Path;
use std::sync::Arc;

use retrieval_port::frames::{BIND, FIND};
use retrieval_port::seeded::principals;
use retrieval_socket::desk::wall;
use retrieval_socket::link::{Mend, Reading, Wait};
use retrieval_socket::scene::{Scene, query};
use retrieval_socket::served::{
    DIE_INSIDE, EARLIER_AHEAD, EARLIER_BEHIND, HUGE, LONG, SHORT, SILENT, STALL,
};
use tod_core::records::Timestamp;

const DEADLINE: u64 = 200;
const WHOLE: &str = "whole [notes:k1@r1,notes:k2@r1] more=false";
const DROPPED: &str = "partial [] more=false gaps: notes unavailable dropped";
const UNAVAILABLE: &str = "partial [] more=false gaps: notes unavailable unavailable";

fn lay(scene: &Scene) {
    scene.record(0, "notes", "k1", "qzvkt one");
    scene.record(0, "notes", "k2", "qzvkt two");
}

fn scene(name: &str, clock: Reading, mend: Mend) -> Scene {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("the test's directory");
    let program = Path::new(env!("CARGO_BIN_EXE_provider"));
    let scene = Scene::new(program, &dir, &[principals()[0]], clock, Wait::Clock, mend);
    lay(&scene);
    scene
}

fn call(scene: &mut Scene) -> (String, u128) {
    scene.timed(0, &query("qzvkt", 8, DEADLINE, &["notes"]))
}

fn moved(by: i64) -> Reading {
    Arc::new(move || Timestamp::from_millis(wall().as_millis().saturating_add_signed(by)))
}

#[test]
fn a_silent_provider_is_dropped_at_the_deadline_and_the_next_call_is_whole() {
    let mut scene = scene("silent", Arc::new(wall), Mend::Fresh);
    assert_eq!(call(&mut scene).0, WHOLE);
    scene.remote.arm(SILENT, FIND, 0);
    let (told, micros) = call(&mut scene);
    assert_eq!(told, DROPPED);
    assert!(micros >= u128::from(DEADLINE) * 1_000, "{micros}");
    assert_eq!(call(&mut scene).0, WHOLE);
}

#[test]
fn a_stalled_reply_leaves_the_next_call_whole_behind_a_new_connection() {
    let mut scene = scene("fresh", Arc::new(wall), Mend::Fresh);
    scene.remote.arm(STALL, FIND, 5);
    assert_eq!(call(&mut scene).0, DROPPED);
    assert_eq!(call(&mut scene).0, WHOLE);
}

#[test]
fn a_stalled_reply_fails_the_next_call_over_the_kept_connection() {
    let mut scene = scene("keep", Arc::new(wall), Mend::Keep);
    scene.remote.arm(STALL, FIND, 5);
    assert_eq!(call(&mut scene).0, DROPPED);
    assert_eq!(call(&mut scene).0, DROPPED);
}

#[test]
fn a_provider_that_dies_inside_a_reply_reads_unavailable_and_a_new_start_serves_again() {
    let mut scene = scene("dies", Arc::new(wall), Mend::Fresh);
    scene.remote.arm(DIE_INSIDE, FIND, 5);
    let (told, micros, (longest, _)) = scene.ported(0, &query("qzvkt", 8, DEADLINE, &["notes"]));
    assert_eq!(told, UNAVAILABLE);
    eprintln!("dies: the longest port call {longest} us; the gather {micros} us");
    assert!(longest < DEADLINE * 1_000, "{longest}");
    assert_eq!(call(&mut scene).0, UNAVAILABLE);
    scene.remote.again();
    lay(&scene);
    assert_eq!(call(&mut scene).0, WHOLE);
}

#[test]
fn a_clock_ahead_of_the_kernels_gives_up_before_the_deadline() {
    let mut scene = scene("ahead", moved(100), Mend::Fresh);
    scene.remote.arm(SILENT, FIND, 0);
    let (told, micros, (longest, _)) = scene.ported(0, &query("qzvkt", 8, DEADLINE, &["notes"]));
    assert_eq!(told, UNAVAILABLE);
    eprintln!("ahead: the longest port call {longest} us; the gather {micros} us");
    assert!(longest < DEADLINE * 1_000, "{longest}");
}

#[test]
fn a_clock_behind_the_kernels_outlasts_the_deadline_by_the_difference() {
    let mut scene = scene("behind", moved(-100), Mend::Fresh);
    scene.remote.arm(SILENT, FIND, 0);
    let (told, micros) = call(&mut scene);
    assert_eq!(told, DROPPED);
    assert!(micros >= u128::from(DEADLINE + 100) * 1_000, "{micros}");
}

#[test]
fn crossing_replies_are_passed_over_and_unreadable_ones_read_unavailable() {
    let mut scene = scene("cross", Arc::new(wall), Mend::Fresh);
    assert_eq!(call(&mut scene).0, WHOLE);
    for (kind, on, told) in [
        (EARLIER_AHEAD, BIND, WHOLE),
        (EARLIER_AHEAD, FIND, WHOLE),
        (EARLIER_BEHIND, FIND, WHOLE),
        (LONG, FIND, WHOLE),
        (SHORT, BIND, UNAVAILABLE),
        (SHORT, FIND, UNAVAILABLE),
        (HUGE, FIND, UNAVAILABLE),
    ] {
        scene.remote.arm(kind, on, 0);
        assert_eq!(call(&mut scene).0, told, "fault {kind} at {on}");
        assert_eq!(call(&mut scene).0, WHOLE, "behind fault {kind} at {on}");
    }
}
