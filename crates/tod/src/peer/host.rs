#[cfg(feature = "runner-child")]
pub use wire::{live, over, run};

#[cfg(feature = "runner-child")]
mod wire {
    use std::ffi::OsString;
    use std::io::{self, ErrorKind, Read, Write};
    use std::path::PathBuf;

    use tod_core::run::{RunReply, RunRequest};
    use tod_runner_child::wire::{read_reply, request_frame};

    use crate::cli;
    use crate::peer::unit::SessionUnit;
    use crate::peer::{self, Ended, HostSide, Hosting};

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

    pub fn run(hosting: Option<impl Hosting>) -> Ended {
        peer::run(over(io::stdin().lock(), io::stdout().lock()), hosting)
    }

    pub fn live(image: PathBuf, words: Vec<OsString>, unit: Option<cli::Unit>) -> Ended {
        run(unit.map(|unit| SessionUnit::new(image, words, unit)))
    }
}

#[cfg(not(feature = "runner-child"))]
pub fn run(_: Option<impl super::Hosting>) -> super::Ended {
    super::Ended::NoRunner
}

#[cfg(not(feature = "runner-child"))]
pub fn live(
    _: std::path::PathBuf,
    _: Vec<std::ffi::OsString>,
    _: Option<crate::cli::Unit>,
) -> super::Ended {
    super::Ended::NoRunner
}
