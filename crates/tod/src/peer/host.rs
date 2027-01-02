#[cfg(feature = "runner-child")]
pub use wire::{over, run};

#[cfg(feature = "runner-child")]
mod wire {
    use std::fs::{self, File, OpenOptions};
    use std::io::{self, ErrorKind, Read, Write};
    use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    use std::path::{Path, PathBuf};

    use tod_core::run::{RunReply, RunRequest};
    use tod_host_os::nowait;
    use tod_runner_child::wire::{read_reply, request_frame};

    use crate::cli::{Inputs, UnitSettings};
    use crate::peer::unit::SessionUnit;
    use crate::peer::{Cause, Course, Ended, HostSide, LinkProcess, Plain, run_course};
    use crate::serve::layout::ERRORS;
    use crate::serve::setup::sink;
    use crate::triage::course::Triage;
    use crate::triage::inputs::Snapshot;

    struct Wire<I, O> {
        input: I,
        output: O,
    }

    impl<I: Read + AsFd, O: Write> HostSide for Wire<I, O> {
        fn send(&mut self, request: &RunRequest) -> io::Result<()> {
            let frame = request_frame(request).map_err(|_| ErrorKind::InvalidData)?;
            self.output.write_all(&frame)?;
            self.output.flush()
        }

        fn reply(&mut self) -> io::Result<Option<RunReply>> {
            read_reply(&mut self.input).map_err(|_| ErrorKind::InvalidData.into())
        }

        fn link_alone(&self, link: BorrowedFd<'_>) -> io::Result<bool> {
            let ready = nowait::wait_either_readable([self.input.as_fd(), link]);
            ready.map(|[answer, _]| !answer)
        }
    }

    /// The peer's wait beside a link sees the descriptor of `input` alone. A `File` reads with no buffer, so each answer that
    /// is not read yet stands there.
    pub fn over(input: impl Read + AsFd, output: impl Write) -> impl HostSide {
        Wire { input, output }
    }

    /// The file stands in the directory of `inputs.errors` under the name of `inputs.task`. Its path starts at the returned
    /// handle of the directory, so a rename or a link above the directory moves no write.
    /// `None` answers a directory other than the `errors` of `cover`, and a file that is the one of the run's inputs.
    pub(super) fn errors_of(inputs: &Inputs, cover: Option<&Path>) -> Option<(File, PathBuf)> {
        // Behind `.` a name that is no directory fails the open, a FIFO too.
        let dir = File::open(inputs.errors.as_ref()?.parent()?.join(".")).ok()?;
        let held = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
        let (at, name) = (fs::read_link(&held).ok()?, inputs.task.to_string());
        let hidden = cover.is_none_or(|cover| at == cover.join(ERRORS));
        let apart = fs::canonicalize(&inputs.file).ok()? != at.join(&name);
        (hidden && apart).then(|| (dir, held.join(name)))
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
            // No link starts, so nothing waits beside this input and the peer needs no further descriptor.
            (false, None, None) => {
                let host = over(io::stdin().lock(), io::stdout().lock());
                return crate::peer::run(host, None::<LinkProcess>);
            }
            _ => {}
        }
        let task = inputs.as_ref().map(|inputs| inputs.task);
        let mut course: Box<dyn Course> = match &inputs {
            None => Box::new(Plain::default()),
            Some(Inputs { file, task, .. }) => match Snapshot::read(file) {
                Ok(inputs) => Box::new(Triage::new(sink(), inputs)),
                Err(_) => return Ended::NoResult(*task, Cause::Host),
            },
        };
        let Ok(input) = io::stdin().as_fd().try_clone_to_owned() else {
            return task.map_or(Ended::NoStep, |task| Ended::NoResult(task, Cause::Host));
        };
        // The run needs its inputs, so their read comes ahead of a handle that the words alone need.
        let cover = unit.as_ref().map(|unit| &*unit.cover);
        let errors = inputs.and_then(|inputs| errors_of(&inputs, cover));
        let host = over(File::from(input), io::stdout().lock());
        let (ended, words) = match unit {
            Some(unit) => {
                let hosting = SessionUnit::new(link.image, link.words, unit);
                run_course(host, Some(hosting), &mut *course)
            }
            None => run_course(host, test.then_some(link), &mut *course),
        };
        let named = matches!(ended, Ended::NoResult(named, _) if Some(named) == task);
        if let (true, Some((_dir, file)), Some(words)) = (named, errors, words) {
            #[cfg(feature = "host-os")]
            tod_host_os::signals::ignore_file_size();
            let _ = fs::remove_file(&file);
            let mut new = OpenOptions::new();
            new.write(true).create_new(true).mode(0o600);
            // The process's mask and a default access list of the directory can narrow the mode of the create.
            let mode = fs::Permissions::from_mode(0o600);
            // A failed write changes neither the run's line nor its end.
            if !words.is_empty()
                && let Ok(mut new) = new.open(&file)
                && (new.set_permissions(mode).is_err() || new.write_all(&words).is_err())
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

#[cfg(all(test, feature = "runner-child"))]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;

    use tod_core::records::{TaskId, Timestamp};

    use crate::cli::Inputs;
    use crate::stores::Scratch;

    #[test]
    fn the_words_go_to_the_covers_errors_alone_and_never_to_the_runs_inputs() {
        let binary = std::env::current_exe().unwrap();
        let case = Scratch::new(binary.parent().unwrap(), "peer-errors").unwrap();
        let root = fs::canonicalize(case.path()).unwrap();
        for dir in ["errors", "inputs", "shown", "other"] {
            fs::create_dir(root.join(dir)).unwrap();
        }
        symlink("inputs", root.join("led")).unwrap();
        symlink("../shown", root.join("other/errors")).unwrap();
        let task = TaskId::mint(Timestamp::from_millis(5), 1).unwrap();
        let given = root.join("inputs").join(task.to_string());
        fs::write(&given, "").unwrap();
        let taken = |errors: &str, cover: Option<&Path>| {
            let (file, errors) = (given.clone(), Some(root.join(errors)));
            super::wire::errors_of(&Inputs { file, task, errors }, cover).is_some()
        };
        let other = root.join("other");
        for (errors, cover, expected) in [
            ("errors/t", Some(&*root), true),
            ("shown/t", Some(&*root), false),
            ("other/errors/t", Some(&*other), false),
            ("shown/t", None, true),
            ("inputs/t", None, false),
            ("led/t", None, false),
        ] {
            assert_eq!(taken(errors, cover), expected, "{errors} {cover:?}");
        }
        fs::remove_dir_all(root).unwrap();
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
