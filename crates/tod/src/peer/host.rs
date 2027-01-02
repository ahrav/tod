#[cfg(feature = "runner-child")]
pub use wire::{over, run};

#[cfg(feature = "runner-child")]
mod wire {
    use std::fs::{self, File, OpenOptions};
    use std::io::{self, ErrorKind, Write};
    use std::os::fd::{AsFd, BorrowedFd};
    use std::os::unix::fs::OpenOptionsExt;

    use tod_core::run::{RunReply, RunRequest};
    use tod_host_os::nowait;
    use tod_runner_child::wire::{read_reply, request_frame};

    use crate::cli::{Inputs, UnitSettings};
    use crate::peer::unit::SessionUnit;
    use crate::peer::{Cause, Course, Ended, HostSide, LinkProcess, Plain, run_course};
    use crate::serve::setup::sink;
    use crate::triage::course::Triage;
    use crate::triage::inputs::Snapshot;

    struct Wire<O> {
        input: File,
        output: O,
    }

    impl<O: Write> HostSide for Wire<O> {
        fn send(&mut self, request: &RunRequest) -> io::Result<()> {
            let frame = request_frame(request).map_err(|_| ErrorKind::InvalidData)?;
            self.output.write_all(&frame)?;
            self.output.flush()
        }

        fn reply(&mut self) -> io::Result<Option<RunReply>> {
            read_reply(&mut self.input).map_err(|_| ErrorKind::InvalidData.into())
        }

        /// Where the system refuses the wait, the answer is read.
        fn link_alone(&self, link: BorrowedFd<'_>) -> bool {
            let ready = nowait::wait_either_readable([self.input.as_fd(), link]);
            ready.is_ok_and(|[answer, _]| !answer)
        }
    }

    /// A `File` reads with no buffer, so each answer that is not read yet stands where the peer's wait sees it.
    pub fn over(input: File, output: impl Write) -> impl HostSide {
        Wire { input, output }
    }

    pub fn run(
        link: LinkProcess,
        unit: Option<UnitSettings>,
        inputs: Option<Inputs>,
        test: bool,
    ) -> Ended {
        let test = cfg!(feature = "test-no-unit") && test;
        match (test, &unit, &inputs) {
            (true, Some(_), _) => return Ended::UnitInTest,
            (false, None, Some(_)) => return Ended::OutsideTest,
            _ => {}
        }
        let task = inputs.as_ref().map(|inputs| inputs.task);
        let errors = inputs.as_ref().and_then(|inputs| inputs.errors.clone());
        let Ok(input) = io::stdin().as_fd().try_clone_to_owned() else {
            return task.map_or(Ended::NoStep, |task| Ended::NoResult(task, Cause::Host));
        };
        let mut course: Box<dyn Course> = match inputs {
            None => Box::new(Plain::default()),
            Some(Inputs { file, task, .. }) => match Snapshot::read(&file) {
                Ok(inputs) => Box::new(Triage::new(sink(), inputs)),
                Err(_) => return Ended::NoResult(task, Cause::Host),
            },
        };
        let host = over(input.into(), io::stdout().lock());
        let (ended, words) = match unit {
            Some(unit) => {
                let hosting = SessionUnit::new(link.image, link.words, unit);
                run_course(host, Some(hosting), &mut *course)
            }
            None => run_course(host, test.then_some(link), &mut *course),
        };
        if let (Some(file), Some(words)) = (errors, words) {
            let _ = fs::remove_file(&file);
            let mut new = OpenOptions::new();
            new.write(true).create_new(true).mode(0o600);
            // A failed write changes neither the run's line nor its end.
            if !words.is_empty()
                && let Ok(mut new) = new.open(&file)
                && new.write_all(&words).is_err()
            {
                let _ = fs::remove_file(file);
            }
        }
        match (ended, task) {
            (Ended::NoStep, Some(task)) => Ended::NoResult(task, Cause::Host),
            _ => ended,
        }
    }
}

#[cfg(not(feature = "runner-child"))]
pub fn run(
    _: super::LinkProcess,
    _: Option<crate::cli::UnitSettings>,
    _: Option<crate::cli::Inputs>,
    _: bool,
) -> super::Ended {
    super::Ended::NoRunner
}
