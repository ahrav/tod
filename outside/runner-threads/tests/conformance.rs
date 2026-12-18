use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use runner_threads::{ThreadRunner, peers};
use tod_core::ports::runner::{SuiteScript, conformance, conformance_polls};
use tod_core::records::{TaskId, Timestamp};

const IDLE_BOUND: u32 = 20_000;

fn tasks() -> [TaskId; 2] {
    [1, 2].map(|draw| {
        TaskId::mint(Timestamp::from_millis(5), draw).expect("a time inside the id range")
    })
}

fn pace() {
    std::thread::sleep(Duration::from_micros(200));
}

struct Armed {
    runner: ThreadRunner,
    script: Arc<Mutex<Option<SuiteScript>>>,
    made: Arc<AtomicU32>,
}

impl Armed {
    fn new() -> Self {
        let script = Arc::new(Mutex::new(None));
        let made = Arc::new(AtomicU32::new(0));
        let (armed, count) = (Arc::clone(&script), Arc::clone(&made));
        let runner = ThreadRunner::new(Box::new(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            let script = armed.lock().unwrap_or_else(PoisonError::into_inner).take();
            script.map_or_else(peers::hang, peers::plays)
        }));
        Self {
            runner,
            script,
            made,
        }
    }

    fn arm(&self, script: SuiteScript) {
        *self.script.lock().unwrap_or_else(PoisonError::into_inner) = Some(script);
    }

    fn polls(&self, tasks: [TaskId; 2], run: u64) {
        conformance_polls(
            &self.runner,
            &|script| self.arm(script),
            &pace,
            IDLE_BOUND,
            tasks,
            run,
        );
    }
}

#[test]
fn the_submit_suite_passes_on_one_value_and_on_a_second() {
    let runner = ThreadRunner::hanging();
    let [first, second] = tasks();
    conformance(&runner, [first, second], 1);
    conformance(&runner, [second, first], 2);
    conformance(&ThreadRunner::hanging(), [first, second], 1);
}

#[test]
fn the_poll_suite_passes_for_each_task_on_one_value() {
    let armed = Armed::new();
    let [first, second] = tasks();
    armed.polls([first, second], 3);
    armed.polls([second, first], 4);
    assert_eq!(
        armed.made.load(Ordering::SeqCst),
        10,
        "each fresh submit of the poll suite makes one peer"
    );
}

#[test]
fn both_suites_pass_on_one_value() {
    let armed = Armed::new();
    let [first, second] = tasks();
    conformance(&armed.runner, [first, second], 1);
    armed.polls([first, second], 2);
    conformance(&armed.runner, [second, first], 3);
    armed.polls([second, first], 4);
}

#[test]
fn the_poll_suite_passes_on_four_threads_over_one_value() {
    let armed = Armed::new();
    let [first, second] = tasks();
    conformance(&armed.runner, [first, second], 9);
    std::thread::scope(|scope| {
        for run in 10..14 {
            let runner = &armed.runner;
            scope.spawn(move || conformance(runner, [first, second], run));
        }
    });
}
