#[cfg(feature = "runner-child")]
pub use wire::{over, run};

#[cfg(feature = "runner-child")]
mod wire {
    use std::fs::{self, OpenOptions};
    use std::io::{self, ErrorKind, Read, Write};
    use std::os::unix::fs::OpenOptionsExt;

    use tod_core::run::{RunReply, RunRequest};
    use tod_runner_child::wire::{read_reply, request_frame};

    use crate::cli::{Inputs, UnitSettings};
    use crate::peer::unit::SessionUnit;
    use crate::peer::{Cause, Course, Ended, HostSide, LinkProcess, Plain, run_course};
    use crate::serve::setup::sink;
    use crate::triage::course::Triage;
    use crate::triage::inputs::Snapshot;

    struct Wire<I, O> {
        input: I,
        output: O,
    }

    impl<I: Read, O: Write> HostSide for Wire<I, O> {
        fn send(&mut self, request: &RunRequest) -> io::Result<()> {
            let frame = request_frame(request).map_err(|_| ErrorKind::InvalidData)?;
            self.output.write_all(&frame)?;
            self.output.flush()
        }

        fn reply(&mut self) -> io::Result<Option<RunReply>> {
            read_reply(&mut self.input).map_err(|_| ErrorKind::InvalidData.into())
        }
    }

    pub fn over(input: impl Read, output: impl Write) -> impl HostSide {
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
        let mut course: Box<dyn Course> = match inputs {
            None => Box::new(Plain::default()),
            Some(Inputs { file, task, .. }) => match Snapshot::read(&file) {
                Ok(inputs) => Box::new(Triage::new(sink(), inputs)),
                Err(_) => return Ended::NoResult(task, Cause::Host),
            },
        };
        let host = over(io::stdin().lock(), io::stdout().lock());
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
