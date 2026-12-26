#[cfg(feature = "runner-child")]
pub use wire::{over, run};

#[cfg(feature = "runner-child")]
mod wire {
    use std::io::{self, ErrorKind, Read, Write};

    use tod_core::run::{RunReply, RunRequest};
    use tod_runner_child::wire::{read_reply, request_frame};

    use crate::cli::UnitSettings;
    use crate::peer::unit::SessionUnit;
    use crate::peer::{self, Ended, HostSide, LinkProcess};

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

    pub fn run(link: LinkProcess, unit: Option<UnitSettings>, test: bool) -> Ended {
        let host = over(io::stdin().lock(), io::stdout().lock());
        if test {
            return peer::run(host, Some(link));
        }
        let hosting = unit.map(|unit| SessionUnit::new(link.image, link.words, unit));
        peer::run(host, hosting)
    }
}

#[cfg(not(feature = "runner-child"))]
pub fn run(_: super::LinkProcess, _: Option<crate::cli::UnitSettings>, _: bool) -> super::Ended {
    super::Ended::NoRunner
}
