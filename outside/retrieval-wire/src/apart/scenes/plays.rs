use std::io;
use std::path::Path;

use super::super::control::Control;
use super::super::served::Served;
use super::{Row, Stand};
use crate::cases::{ANA, NOTES};
use crate::host::Ports;
use crate::seeded::apart::{Stage, WAIT};
use crate::step::Verdict;
use crate::wire::Key;

const WHOLE: (&str, &str, usize) = ("go, 7 items", "", 0);

fn first_keys(verdict: &Verdict) -> Vec<Key> {
    match verdict {
        Verdict::Go(evidence) => evidence.items.iter().take(2).map(|item| item.key).collect(),
        _ => Vec::new(),
    }
}

fn timing(served: &Served, ports: &Ports, rows: &mut Vec<Row>) -> io::Result<()> {
    let mut stand = Stand::new(served, ports)?;
    stand.step("no upset", "the step", WHOLE);
    rows.append(&mut stand.rows);

    let scene = "a Find's reply behind its deadline";
    let mut stand = Stand::new(served, ports)?;
    stand.link.delays(&[0, WAIT + 1]);
    stand.step(scene, "the step", ("stop", "3 NoReply", 0));
    stand.step(scene, "the next step", ("go, 7 items", "", 1));
    rows.append(&mut stand.rows);

    let scene = "a cancel with the Find out";
    let mut stand = Stand::new(served, ports)?;
    stand.link.delays(&[0, 3]);
    stand.link.cancel_in(2);
    stand.step(scene, "the step", ("cancelled", "", 0));
    stand.step(scene, "the next step", ("go, 7 items", "", 1));
    rows.append(&mut stand.rows);

    let scene = "a cancel with two Reads out";
    let mut stand = Stand::new(served, ports)?;
    stand.link.delays(&[0, 0, 3, 3]);
    stand.link.cancel_in(3);
    stand.step(scene, "the step", ("cancelled", "", 0));
    stand.step(scene, "the next step", ("go, 7 items", "", 2));
    rows.append(&mut stand.rows);

    let scene = "one of two Reads behind its deadline";
    let mut stand = Stand::new(served, ports)?;
    stand.link.delays(&[0, 0, 0, WAIT + 1]);
    stand.step(scene, "the step", ("go, 6 items", "1 NoReply", 0));
    stand.step(scene, "the next step", WHOLE);
    rows.append(&mut stand.rows);

    let scene = "the second Read's reply ahead of the first's";
    let mut stand = Stand::new(served, ports)?;
    stand.link.delays(&[0, 0, 2, 0]);
    let verdict = stand.step(scene, "the step", WHOLE);
    let in_order = first_keys(&verdict) == [Key("n2"), Key("m1")];
    stand.rows.iter_mut().for_each(|row| row.holds &= in_order);
    rows.append(&mut stand.rows);
    Ok(())
}

fn terms(served: &Served, ports: &Ports, rows: &mut Vec<Row>) -> io::Result<()> {
    let scenes = [
        (1, "a term that ends ahead of the Find", "stop", "3 Ended"),
        (
            2,
            "a term that ends between the Find and the Reads",
            "stop",
            "3 Ended",
        ),
        (
            3,
            "a term that ends between two pairs of Reads",
            "stop",
            "3 Ended",
        ),
        (40, "a term past the step", "go, 7 items", ""),
    ];
    for (term, scene, verdict, lacks) in scenes {
        let mut stand = Stand::new(served, ports)?;
        stand.link.control(&Control::Term(Some(term)));
        stand.step(scene, "the step", (verdict, lacks, 0));
        stand.step(scene, "the next step", WHOLE);
        rows.append(&mut stand.rows);
    }
    Ok(())
}

fn ended(program: &Path, tick: u64, ports: &Ports, rows: &mut Vec<Row>) -> io::Result<()> {
    let scene = "the provider's process ends at the first Read";
    let mut lone = Served::spawn(program, tick)?;
    let mut stand = Stand::new(&lone, ports)?;
    stand.link.control(&Control::ExitAt(2));
    stand.step(scene, "the step", ("stop", "5 NoReply", 0));
    stand.step(scene, "the next step", ("stop", "3 NoReply", 0));
    let gone = lone.has_ended() && stand.link.closed;
    stand.rows.iter_mut().for_each(|row| row.holds &= gone);
    rows.append(&mut stand.rows);
    Ok(())
}

pub fn scenes(program: &Path, tick: u64, ports: &Ports) -> io::Result<Vec<Row>> {
    let served = Served::spawn(program, tick)?;
    let mut rows = Vec::new();
    timing(&served, ports, &mut rows)?;
    terms(&served, ports, &mut rows)?;
    ended(program, tick, ports, &mut rows)?;
    Ok(rows)
}

pub const NARROWED: &str =
    "a grant narrowed between two steps, the first step's Bind reply held back";

fn narrowed_over<S: Stage>(mut stand: Stand<S>, place: &'static str) -> Vec<Row> {
    stand.link.delays(&[WAIT + 1]);
    stand.step(NARROWED, place, ("stop", "3 NoReply", 0));
    stand.link.revoke(ANA, NOTES);
    stand.link.delays(&[2]);
    stand.step(NARROWED, place, ("stop", "1 Denied", 1));
    stand.rows
}

/// `narrowed` plays the scene with and without a request id on Bind, over the provider's process and in process.
pub fn narrowed(served: &Served, ports: &Ports) -> io::Result<Vec<(bool, Row)>> {
    let mut rows = Vec::new();
    for ids_on_bind in [false, true] {
        let apart = Stand::with(served, ports, ids_on_bind)?;
        let made = Stand::made(ports, ids_on_bind);
        let played = narrowed_over(apart, "over the provider's process")
            .into_iter()
            .chain(narrowed_over(made, "in process"));
        rows.extend(played.map(|row| (ids_on_bind, row)));
    }
    Ok(rows)
}
