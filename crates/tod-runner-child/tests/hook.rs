#[path = "support/peer.rs"]
mod peer;

use std::io::{PipeReader, Read, pipe};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::runner::{Runner, Submitted};
use tod_core::records::{CorrelationId, TaskId};
use tod_runner_child::{ChildRunner, Launch};

use peer::{guarded, run_id, task_of};

/// Each child writes the id in its launch to the case's pipe and then reads its input to the end.
struct Hooked {
    runner: Arc<ChildRunner>,
    calls: Arc<Mutex<Vec<TaskId>>>,
    started: PipeReader,
}

impl Hooked {
    fn new(failures: usize) -> Self {
        let (started, writer) = pipe().expect("the case's pipe");
        let runner = Arc::new(ChildRunner::new(Launch::new("/nonexistent/program")));
        let (calls, left) = (Arc::default(), AtomicUsize::new(failures));
        let hooked = Self {
            runner: Arc::clone(&runner),
            calls: Arc::clone(&calls),
            started,
        };
        runner.on_submit(move |task| {
            calls.lock().expect("the calls").push(task);
            let failed = left.try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                left.checked_sub(1)
            });
            if failed.is_ok() {
                return Err(refusal());
            }
            let pipe = format!("/proc/{}/fd/{}", std::process::id(), writer.as_raw_fd());
            let line = format!("printf {task} >{pipe}; exec /bin/cat");
            Ok(Launch::new("/bin/sh").arg("-c").arg(line))
        });
        hooked
    }

    fn submit(&self, run: u128, task: u128) -> Result<Submitted, PortError> {
        let runner = Arc::clone(&self.runner);
        let (run, task): (CorrelationId, TaskId) = (run_id(run), task_of(task));
        guarded("submit", move || runner.submit(run, task))
    }

    fn started(&self) -> String {
        let mut started = self.started.try_clone().expect("the pipe's reader");
        guarded("the child's id", move || {
            let mut id = [0; 32];
            started.read_exact(&mut id).expect("a child writes its id");
            String::from_utf8(id.to_vec()).expect("a task's id")
        })
    }

    fn calls(&self) -> Vec<TaskId> {
        self.calls.lock().expect("the calls").clone()
    }
}

fn refusal() -> PortError {
    PortError::new(PortErrorKind::Unavailable, "the case gives no launch")
}

#[test]
fn each_task_starts_under_the_launch_that_the_function_gives_for_it() {
    let hooked = Hooked::new(0);
    for (run, task) in [(1, 7), (2, 8)] {
        assert_eq!(hooked.submit(run, task), Ok(Submitted::New));
        assert_eq!(hooked.started(), task_of(task).to_string());
    }
    assert_eq!(hooked.calls(), [task_of(7), task_of(8)]);
}

#[test]
fn a_repeated_submit_of_one_id_calls_the_function_once() {
    let hooked = Hooked::new(0);
    assert_eq!(hooked.submit(1, 7), Ok(Submitted::New));
    assert_eq!(hooked.submit(1, 7), Ok(Submitted::Duplicate));
    let other = hooked.submit(1, 8).expect_err("another task's submit");
    assert_eq!(other.kind(), PortErrorKind::Refused);
    assert_eq!(hooked.calls(), [task_of(7)]);
}

#[test]
fn a_function_that_fails_accepts_nothing_and_a_later_submit_of_the_id_is_new() {
    let hooked = Hooked::new(1);
    assert_eq!(hooked.submit(1, 7), Err(refusal()));
    let polled = hooked.runner.poll(run_id(1), task_of(7));
    let unknown = polled.expect_err("no run stands under the id");
    assert_eq!(unknown.kind(), PortErrorKind::Refused);
    assert_eq!(hooked.submit(1, 7), Ok(Submitted::New));
    assert_eq!(hooked.started(), task_of(7).to_string());
    assert_eq!(hooked.calls(), [task_of(7); 2]);
}
