use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use retrieval_port::frames::READ;
use retrieval_port::seeded::principals;
use retrieval_socket::desk::wall;
use retrieval_socket::link::{Mend, Sending, Wait};
use retrieval_socket::relay::{CUT_DOWN, DEAF, SPLIT_DOWN, TWICE_DOWN};
use retrieval_socket::remote::Hand;
use retrieval_socket::scene::{Scene, entry, query};
use retrieval_socket::served::SILENT;
use tod_core::ports::retrieval::{MemoryKey, SourceName, Staging};

const DEADLINE: u64 = 200;
const WHOLE: &str = "whole [notes:k1@r1,notes:k2@r1] more=false";

fn dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("the test's directory");
    dir
}

fn lay(scene: &Scene) {
    scene.record(0, "notes", "k1", "qzvkt one");
    scene.record(0, "notes", "k2", "qzvkt two");
}

fn direct(name: &str) -> (Scene, PathBuf) {
    let (dir, program) = (dir(name), Path::new(env!("CARGO_BIN_EXE_provider")));
    let people = [principals()[0]];
    let scene = Scene::new(
        program,
        &dir,
        &people,
        Arc::new(wall),
        Wait::Clock,
        Mend::Fresh,
    );
    lay(&scene);
    (scene, dir)
}

fn relayed(name: &str) -> Scene {
    let (dir, program) = (dir(name), Path::new(env!("CARGO_BIN_EXE_provider")));
    assert!(Path::new(env!("CARGO_BIN_EXE_relay")).exists());
    let people = [principals()[0]];
    let scene = Scene::relayed(
        program,
        &dir,
        &people,
        Mend::Fresh,
        None,
        Sending::ByDeadline,
    );
    lay(&scene);
    scene
}

fn call(scene: &mut Scene, deadline: u64) -> (String, u128) {
    scene.timed(0, &query("qzvkt", 8, deadline, &["notes"]))
}

fn ported(scene: &mut Scene, deadline: u64) -> (String, u128, (u64, u64)) {
    scene.ported(0, &query("qzvkt", 8, deadline, &["notes"]))
}

/// `staged` lays `staging` through a control connection of its own ahead of the Read at offset `read`.
fn staged(scene: &Scene, dir: &Path, read: usize, staging: Staging) {
    let dir = dir.to_owned();
    scene.hook.ahead(read, move || {
        Hand::open(&dir).lay(&staging);
    });
}

fn notes() -> SourceName {
    SourceName::new("notes").expect("a source name")
}

#[test]
fn a_key_written_ahead_of_its_read_is_read_again_at_the_new_revision() {
    let (mut scene, dir) = direct("again");
    let who = principals()[0];
    let written = Staging::Record(entry(who, "notes", "k1", "qzvkt again"));
    staged(&scene, &dir, 0, written);
    let told = call(&mut scene, DEADLINE).0;
    assert_eq!(told, "whole [notes:k1@r2,notes:k2@r1] more=false");
    assert_eq!(scene.hook.reads(), 3);
}

#[test]
fn a_key_deleted_ahead_of_its_read_is_a_gap_beside_the_other_key() {
    let (mut scene, dir) = direct("deleted");
    let who = principals()[0];
    let key = MemoryKey::new("k1").expect("a key");
    staged(
        &scene,
        &dir,
        0,
        Staging::Delete(who.workspace(), notes(), key),
    );
    let told = call(&mut scene, DEADLINE).0;
    assert_eq!(told, "partial [notes:k2@r1] more=false gaps: notes missing");
}

#[test]
fn a_source_taken_ahead_of_the_second_read_hands_on_no_item_of_it() {
    let (mut scene, dir) = direct("taken");
    staged(
        &scene,
        &dir,
        1,
        Staging::TakeSource(principals()[0], notes()),
    );
    let told = call(&mut scene, DEADLINE).0;
    assert_eq!(told, "partial [] more=false gaps: notes denied");
}

#[test]
fn a_restart_ahead_of_the_second_read_keeps_the_first_item() {
    let (mut scene, dir) = direct("ended");
    staged(&scene, &dir, 1, Staging::Restart);
    let told = call(&mut scene, DEADLINE).0;
    let ended = "partial [notes:k1@r1] more=false gaps: notes unavailable ended";
    assert_eq!(told, ended);
}

#[test]
fn a_read_with_no_reply_is_dropped_at_the_deadline_beside_the_first_item() {
    let (mut scene, _) = direct("silent-read");
    scene.remote.arm(0, READ, 0);
    scene.remote.arm(SILENT, READ, 0);
    let (told, micros) = call(&mut scene, DEADLINE);
    let dropped = "partial [notes:k1@r1] more=false gaps: notes unavailable dropped";
    assert_eq!(told, dropped);
    assert!(micros >= u128::from(DEADLINE) * 1_000, "{micros}");
    assert_eq!(call(&mut scene, DEADLINE).0, WHOLE);
}

#[test]
fn a_reply_in_two_writes_and_a_reply_passed_on_twice_are_whole() {
    let mut scene = relayed("pieces");
    let relay = scene.relay.as_ref().expect("a relayed scene");
    relay.arm(SPLIT_DOWN, READ, 5 | 20 << 16);
    relay.arm(TWICE_DOWN, READ, 0);
    assert_eq!(call(&mut scene, DEADLINE).0, WHOLE);
    assert_eq!(call(&mut scene, DEADLINE).0, WHOLE);
}

#[test]
fn a_reply_cut_inside_its_bytes_is_unavailable_at_once() {
    let mut scene = relayed("cut");
    let relay = scene.relay.as_ref().expect("a relayed scene");
    relay.arm(0, READ, 0);
    relay.arm(CUT_DOWN, READ, 10);
    let (told, micros, (longest, _)) = ported(&mut scene, DEADLINE);
    let cut = "partial [notes:k1@r1] more=false gaps: notes unavailable unavailable";
    assert_eq!(told, cut);
    eprintln!("cut: the longest port call {longest} us; the gather {micros} us");
    assert!(longest < DEADLINE * 1_000, "{longest}");
    assert_eq!(call(&mut scene, DEADLINE).0, WHOLE);
}

#[test]
fn a_peer_that_stops_reading_ends_each_call_by_its_deadline() {
    let mut scene = relayed("deaf");
    let relay = scene.relay.as_ref().expect("a relayed scene");
    relay.arm(DEAF, 0, 0);
    let bound = Duration::from_millis(150).as_micros() as u64;
    let (mut dropped, mut furthest, mut slowest) = (0, 0, 0);
    let whole = (0..600).any(|_| {
        let (told, micros, (_, past)) = ported(&mut scene, 20);
        assert!(
            past < bound,
            "call {dropped}: a port call {past} us past its deadline"
        );
        (furthest, slowest) = (furthest.max(past), slowest.max(micros));
        dropped += 1;
        told == WHOLE
    });
    eprintln!(
        "deaf: {dropped} calls; the furthest port call {furthest} us past its deadline; the longest gather \
         {slowest} us of 20,000"
    );
    assert!(whole, "no call was whole behind {dropped} dropped calls");
    assert!(dropped > 2, "{dropped}");
}
