//! The peer draws a turn count per task and a think time per turn. The operator runs `tod pause`,
//! `tod resume` and `tod cancel` at drawn times beside the hosts of a fed root.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tod_core::records::EventId;
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{Step, StepEnd};

use crate::{PEER_LOG, Shape, draw, lines_of, number, operator, report};

/// The turns a goal needs: one count, or `low-high` for a count drawn per task.
pub const WORK: &str = "TOD_WHOLE_WORK";
/// The milliseconds the peer sleeps before a turn: one figure, or `low-high` for a time drawn per turn.
pub const THINK: &str = "TOD_WHOLE_THINK";
/// At each positive multiple of `STEP_EVERY`, the peer commits a continuing step. On other turns, the peer
/// reads the task's row keys.
pub const STEP_EVERY: &str = "TOD_WHOLE_STEP_EVERY";
pub const HANDLE_FIRST: &str = "TOD_WHOLE_HANDLE_FIRST";
pub const TURN_MODEL: &str = "TOD_WHOLE_TURN_MODEL";
const OPS: &str = "TOD_WHOLE_FEED_OPS";
const OPS_SPAN_MS: &str = "TOD_WHOLE_FEED_OPS_SPAN_MS";
const OPS_FROM_MS: &str = "TOD_WHOLE_FEED_OPS_FROM_MS";
const OPS_WORDS: &str = "TOD_WHOLE_FEED_OPS_WORDS";
const PAUSE: &str = "TOD_WHOLE_FEED_PAUSE_MS";
const WORK_DIR: &str = "work";
pub const OPS_LOG: &str = "ops.log";

fn span(name: &str) -> Option<(u64, u64)> {
    let text = std::env::var(name).ok()?;
    let (low, high) = text.split_once('-').unwrap_or((&text, &text));
    let (low, high): (u64, u64) = (low.parse().ok()?, high.parse().ok()?);
    Some((low, high.max(low)))
}

fn within((low, high): (u64, u64), drawn: u64) -> u64 {
    low + drawn % (high - low + 1)
}

fn seed_of(task: &str) -> u64 {
    let seed = number("TOD_SEED").unwrap_or(0) as u64;
    task.bytes().fold(seed ^ 0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Share {
    /// `work` stops at turn `needs / 2`, rounded down.
    Half,
    Whole,
    Skip,
}

pub fn work(
    root: &Path,
    task: &str,
    share: Share,
    pending: &mut Vec<EventId>,
    ask: &dyn Fn(&RunRequest) -> RunReply,
    note: &dyn Fn(&str),
) -> Result<(), Box<RunReply>> {
    let Some(needs) = span(WORK) else {
        return Ok(());
    };
    let seed = seed_of(task);
    let needs = within(needs, draw(&mut seed.clone()));
    let upto = match share {
        Share::Half => needs / 2,
        Share::Whole => needs,
        Share::Skip => return Ok(()),
    };
    let file = root.join(WORK_DIR).join(task);
    let stored = std::fs::read_to_string(&file).ok();
    let done: u64 = stored.and_then(|text| text.trim().parse().ok()).unwrap_or(0);
    let keep = |turn: u64| {
        let _ = std::fs::create_dir_all(root.join(WORK_DIR));
        let _ = std::fs::write(&file, turn.to_string());
    };
    let every = number(STEP_EVERY).unwrap_or(0) as u64;
    let think = span(THINK);
    let first = std::env::var(HANDLE_FIRST).is_ok_and(|set| !set.is_empty());
    let models = std::env::var(TURN_MODEL).is_ok_and(|set| !set.is_empty());
    note(&format!("work needs={needs} done={done} upto={upto}"));
    for turn in done + 1..=upto {
        if let Some(think) = think {
            let drawn = draw(&mut (seed ^ turn.wrapping_mul(0x9e37_79b9)));
            std::thread::sleep(Duration::from_millis(within(think, drawn)));
        }
        if every > 0 && turn % every == 0 {
            let step = if first && !pending.is_empty() {
                let handled = std::mem::take(pending);
                Step::new(handled, vec![], vec![crate::effect()], StepEnd::Continue)
            } else {
                Step::new(vec![], vec![], vec![], StepEnd::Continue)
            };
            match ask(&RunRequest::CommitStep(step)) {
                RunReply::Stepped => keep(turn),
                other => return Err(Box::new(other)),
            }
            note(&format!("stepped work {turn}"));
        } else if models {
            let question = format!("turn {turn} of the task").into_bytes();
            match ask(&RunRequest::ModelCall(question)) {
                RunReply::Model(_) => note(&format!("model work {turn}")),
                other => return Err(Box::new(other)),
            }
        } else {
            match ask(&RunRequest::RowKeys { after: None }) {
                RunReply::RowKeys { .. } => note(&format!("read work {turn}")),
                other => return Err(Box::new(other)),
            }
        }
    }
    if done < upto {
        keep(upto);
    }
    Ok(())
}

fn woken(root: &Path) -> (Option<String>, BTreeSet<String>) {
    let (mut live, mut finished) = (Vec::new(), BTreeSet::new());
    for line in lines_of(&root.join(PEER_LOG)) {
        let Some((pid, rest)) = line.split_once(' ') else {
            continue;
        };
        if rest.starts_with("wake ") {
            let named = rest.split(' ').find_map(|word| word.strip_prefix("task="));
            live.extend(named.map(|task| (pid.to_owned(), task.to_owned())));
        } else if rest.starts_with("end") || rest.starts_with("stepped park") {
            if rest.starts_with("end finished") {
                let task = live.iter().find(|(peer, _)| peer == pid);
                finished.extend(task.map(|(_, task)| task.clone()));
            }
            live.retain(|(peer, _)| peer != pid);
        }
    }
    let alive = |(pid, _): &&(String, String)| Path::new("/proc").join(pid).exists();
    let running = live.iter().rev().find(alive).map(|(_, task)| task.clone());
    (running, finished)
}

pub fn operate(root: &Path, shape: Shape, began: Instant, over: &AtomicBool) -> Vec<String> {
    let count = number(OPS).unwrap_or(0);
    let span_ms = number(OPS_SPAN_MS).unwrap_or(60_000) as u64;
    let words = std::env::var(OPS_WORDS).unwrap_or_else(|_| "pause,running,waiting".to_owned());
    let words: Vec<&str> = words.split(',').collect();
    let stay = span(PAUSE).unwrap_or((5_000, 20_000));
    let mut state = number("TOD_SEED").unwrap_or(0) as u64 ^ 0x0b5;
    let from = number(OPS_FROM_MS).unwrap_or(0) as u64;
    let mut times: Vec<u64> = (0..count)
        .map(|_| from + draw(&mut state) % span_ms.max(1))
        .collect();
    times.sort_unstable();
    let mut lines = Vec::new();
    let rest = |until: Duration| {
        while began.elapsed() < until && !over.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let mut named: BTreeSet<String> = BTreeSet::new();
    for (nth, at) in times.into_iter().enumerate() {
        rest(Duration::from_millis(at));
        if over.load(Ordering::SeqCst) {
            break;
        }
        let word = words[nth % words.len()];
        let stamp = |what: &str, line: &str| {
            let ms = began.elapsed().as_millis();
            format!("op {nth} {what} at_ms={ms} unix_ms={} {line}", crate::feed::unix_ms())
        };
        if word == "pause" {
            lines.push(stamp("pause", &operator(root, "pause", None)));
            rest(began.elapsed() + Duration::from_millis(within(stay, draw(&mut state))));
            lines.push(stamp("resume", &operator(root, "resume", None)));
            continue;
        }
        let (running, finished) = woken(root);
        let target = if word == "running" {
            running
        } else {
            let listed = report(root, shape);
            let ids = listed.iter().find_map(|line| line.strip_prefix("~ tasks="));
            let ids: Vec<&str> = ids.unwrap_or_default().split(',').collect();
            let free = |id: &&&str| {
                !id.is_empty()
                    && !finished.contains(**id)
                    && !named.contains(**id)
                    && running.as_deref() != Some(**id)
            };
            let free: Vec<&&str> = ids.iter().filter(free).collect();
            let pick = draw(&mut state) as usize;
            (!free.is_empty()).then(|| (*free[pick % free.len()]).to_owned())
        };
        match target {
            Some(task) => {
                let line = operator(root, "cancel", Some(&task));
                lines.push(stamp(&format!("cancel-{word} task={task}"), &line));
                named.insert(task);
            }
            None => lines.push(stamp(&format!("cancel-{word} no-target"), "")),
        }
    }
    lines
}
