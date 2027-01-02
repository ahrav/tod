use super::*;

#[cfg(any(
    target_arch = "aarch64",
    target_arch = "arm",
    target_arch = "riscv64",
    target_arch = "x86",
    target_arch = "x86_64"
))]
/// The numbers of `wait4`, of `waitid` and of the call behind `poll`.
const WAITS: (u32, u32, u32) = if cfg!(any(target_arch = "aarch64", target_arch = "riscv64")) {
    (260, 95, 73)
} else if cfg!(all(target_arch = "x86_64", target_pointer_width = "32")) {
    (0x4000_0000 + 61, 0x4000_0000 + 529, 0x4000_0000 + 7)
} else if cfg!(target_arch = "x86_64") {
    (61, 247, 7)
} else if cfg!(target_arch = "arm") {
    (114, 280, 168)
} else {
    (114, 284, 168)
};

#[cfg(any(
    target_arch = "aarch64",
    target_arch = "arm",
    target_arch = "riscv64",
    target_arch = "x86",
    target_arch = "x86_64"
))]
#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_status_error_after_either_kill_outcome_suppresses_the_reason_and_document() {
    let observed = [false, true].map(|kill_refused| {
        let case = Case::new("link-status-error");
        let acts = [
            Act::Result(DOCUMENT.into()),
            Act::End("end_turn".into()),
            Act::Wait,
        ];
        let mut link = session(&case, &acts);
        refuse_kill(&mut link, WAITS.0);
        if kill_refused {
            refuse_kill(&mut link, KILL.unwrap());
        }
        let linked = Linked::of(case, link);
        let fifo = guarded("the program's start", &linked.fifo);
        let frame = linked.frame();
        closed(&linked.frames);
        assert_eq!(linked.child.ended().status.code(), Some(0));
        if kill_refused {
            released(&linked.case);
        }
        Linked::gone(fifo);
        assert_document(&linked.case);
        linked.case.finish();
        frame
    });
    assert_eq!(
        observed,
        [false, true].map(|_| LinkFrame::End(TurnEnd::Failed, Vec::new()))
    );
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn closing_input_immediately_after_the_end_preserves_status_zero() {
    let case = Case::new("link-close-after-end");
    let mut launched = launched(&case, session(&case, &ended()));
    let fifo = guarded("the program's start", &launched.fifo);
    let frames = started(move || {
        let end = read_link(&mut launched.output);
        drop(launched.input);
        (end, next(&mut launched.output))
    });
    assert_eq!(
        guarded("the complete end and EOF", &frames),
        (Ok(LinkFrame::End(TurnEnd::EndTurn, Vec::new())), Ok(None))
    );
    assert_eq!(launched.child.ended().status.code(), Some(0));
    Linked::gone(fifo);
    case.finish();
}

#[cfg(any(
    target_arch = "aarch64",
    target_arch = "arm",
    target_arch = "riscv64",
    target_arch = "x86",
    target_arch = "x86_64"
))]
/// The link's `call` answers `errno`. A status probe that answers 0 reads as a program that still runs.
fn answer(link: &mut Command, call: u32, errno: u32) {
    #[repr(C)]
    struct Step(u16, u8, u8, u32);
    #[repr(C)]
    struct Filter(u16, *const Step);
    unsafe extern "C" {
        fn prctl(option: i32, ...) -> i32;
    }
    let install = move || {
        let steps = [
            Step(0x20, 0, 0, 0),
            Step(0x15, 0, 1, call),
            Step(0x06, 0, 0, 0x0005_0000 | errno),
            Step(0x06, 0, 0, 0x7fff_0000),
        ];
        let filter = Filter(4, steps.as_ptr());
        // SAFETY: `filter` and `steps` outlive both calls, and the closure allocates nothing between fork and exec.
        let set = unsafe {
            prctl(38, 1_usize, 0_usize, 0_usize, 0_usize) == 0
                && prctl(22, 2_usize, &raw const filter) == 0
        };
        set.then_some(()).ok_or_else(io::Error::last_os_error)
    };
    // SAFETY: `install` uses stack storage and lock-free operations between fork and exec.
    unsafe { std::os::unix::process::CommandExt::pre_exec(link, install) };
}

#[cfg(any(
    target_arch = "aarch64",
    target_arch = "arm",
    target_arch = "riscv64",
    target_arch = "x86",
    target_arch = "x86_64"
))]
#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_refused_kill_behind_a_refused_status_probe_awaits_no_program_that_still_runs() {
    let case = Case::new("link-probe-refused");
    let acts = [
        Act::Result(DOCUMENT.into()),
        Act::End("end_turn".into()),
        Act::Wait,
    ];
    let mut link = session(&case, &acts);
    refuse_kill(&mut link, KILL.unwrap());
    answer(&mut link, WAITS.1, 1);
    let linked = Linked::of(case, link);
    let fifo = guarded("the program's start", &linked.fifo);
    released(&linked.case);
    Linked::gone(fifo);
    assert_eq!(linked.frame(), LinkFrame::End(TurnEnd::Failed, Vec::new()));
    closed(&linked.frames);
    assert_eq!(linked.child.ended().status.code(), Some(0));
    assert_document(&linked.case);
    linked.case.finish();
}

#[cfg(any(
    target_arch = "aarch64",
    target_arch = "arm",
    target_arch = "riscv64",
    target_arch = "x86",
    target_arch = "x86_64"
))]
#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_status_that_the_wait_alone_reads_says_how_the_program_ended() {
    for (errno, script, expected) in [
        (0, "exit 3", ProgramEnd::Exit(3)),
        // The system refuses the look, so signal 9 can be the link's own kill.
        (1, "echo plain; exec sleep 600", ProgramEnd::Killed),
    ] {
        let case = Case::new("link-status-of-the-wait");
        let mut link = word(&case);
        answer(&mut link, WAITS.1, errno);
        let (given, _input) = io::pipe().expect("a pipe");
        let (mut frames, output) = io::pipe().expect("a pipe");
        link.args(["/bin/sh", "-c", script]).env(VARIABLE, "1");
        link.stdin(given).stdout(output);
        let child = Child::grouped(link, "link");
        let read = started(move || (read_link(&mut frames), next(&mut frames)));
        let (frame, behind) = guarded("the failed frame and EOF", &read);
        let failed = matches!(frame, Ok(LinkFrame::Failed { ended, .. }) if ended == expected);
        assert!(failed && behind == Ok(None), "{frame:?} {behind:?}");
        assert_eq!(child.ended().status.code(), Some(0));
        case.finish();
    }
}

/// A program that asks its parent to trace it stops at a signal, and a wait of the link then reads that stop.
#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_stop_of_a_program_that_its_link_traces_is_no_end_of_it() {
    for reason in [None, Some("end_turn".to_owned())] {
        let ends = reason.is_some();
        let acts = [Act::Result(DOCUMENT.into()), Act::Stopped(reason)];
        let linked = Linked::new("link-stopped", &acts);
        let fifo = guarded("the program's start", &linked.fifo);
        if ends {
            let end = expected_end(TurnEnd::EndTurn, DOCUMENT);
            assert_eq!(linked.frame(), end);
        } else {
            assert_eq!(linked.failed(), ProgramEnd::Killed);
        }
        closed(&linked.frames);
        Linked::gone(fifo);
        assert_eq!(linked.child.ended().status.code(), Some(0));
        let seen = fs::read_to_string(place(&linked.case).join(agent::ENDED));
        assert_eq!(seen.expect("the program's last state"), "stopped");
        linked.case.finish();
    }
}

const OPEN_FILES: i32 = if cfg!(any(
    target_arch = "mips",
    target_arch = "mips32r6",
    target_arch = "mips64",
    target_arch = "mips64r6"
)) {
    5
} else if cfg!(any(target_arch = "sparc", target_arch = "sparc64")) {
    6
} else {
    7
};

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_refused_wait_for_the_write_end_ends_the_link_failed_with_its_end_frame_cut() {
    let acts = [Act::Ask(1), Act::Wait, Act::End("end_turn".to_owned())];
    refuse_waits(&acts, FrameFault::Cut);
}

/// With no reader of its error stream a program waits on a full pipe.
#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_refused_wait_for_the_error_stream_ends_the_turn_of_a_program_that_writes_on() {
    let acts = [Act::Ask(1), Act::Wait, Act::Flood];
    refuse_waits(&acts, FrameFault::FailedCut);
}

/// Each `poll` of the link answers `EINVAL`, the first one too, and the program's answer waits at a gate that stays shut.
#[cfg(any(
    target_arch = "aarch64",
    target_arch = "arm",
    target_arch = "riscv64",
    target_arch = "x86",
    target_arch = "x86_64"
))]
#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_refused_first_wait_for_the_error_stream_ends_the_turn_ahead_of_the_programs_answer() {
    const EINVAL: u32 = 22;
    let case = Case::new("link-first-poll-refused");
    let acts = [Act::Wait, Act::End("end_turn".to_owned())];
    let mut link = session(&case, &acts);
    answer(&mut link, WAITS.2, EINVAL);
    let linked = Linked::of(case, link);
    let end = guarded("the failed turn's end", &linked.frames);
    assert_eq!(end, Err(FrameFault::FailedCut), "a failed frame, cut");
    assert_eq!(linked.child.ended().status.code(), Some(1));
    linked.case.finish();
}

/// A process that the program left behind holds its output open and writes nothing.
#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_refused_wait_for_the_programs_output_ends_the_turn_of_a_program_that_failed() {
    let acts = [Act::Ask(1), Act::Wait, Act::Left];
    refuse_waits(&acts, FrameFault::FailedCut);
}

fn refuse_waits(acts: &[Act], cut: FrameFault) {
    unsafe extern "C" {
        fn prlimit(process: i32, resource: i32, new: *const [u64; 2], old: *mut [u64; 2]) -> i32;
    }
    let linked = Linked::new("link-poll-refused", acts);
    let fifo = guarded("the program's start", &linked.fifo);
    assert_eq!(linked.frame(), LinkFrame::Call(b"b".to_vec()));
    let link = i32::try_from(linked.child.id()).expect("a process id");
    // A wait that stands is not refused. `poll` and `ppoll` have the count of descriptors as their second argument. The case
    // `a_refused_first_wait_for_the_error_stream_ends_the_turn_ahead_of_the_programs_answer` holds a refused first wait.
    let polls = started(move || {
        let call = |task: &Path| fs::read_to_string(task.join("syscall")).unwrap_or_default();
        let polls = |task: PathBuf| call(&task).split(' ').nth(2) == Some("0x1");
        let tasks = || fs::read_dir(format!("/proc/{link}/task")).expect("the link's threads");
        while tasks().flatten().filter(|task| polls(task.path())).count() < 2 {}
    });
    guarded("the link's waits for its program's two streams", &polls);
    // SAFETY: `prlimit` reads the two zeros behind `new` and takes a null `old`.
    let set = unsafe { prlimit(link, OPEN_FILES, &[0, 0], std::ptr::null_mut()) };
    assert_eq!(set, 0, "{}", io::Error::last_os_error());
    released(&linked.case);
    let end = guarded("the output's end", &linked.frames);
    assert_eq!(end, Err(cut), "a whole end frame");
    Linked::gone(fifo);
    assert_eq!(linked.child.ended().status.code(), Some(1));
    linked.case.finish();
}

fn awaiting(name: &str, document: &str) -> (Case, Child, PipeWriter, PipeReader, File, usize) {
    let case = Case::new(name);
    let length = if RESULT_FLAGS_KNOWN {
        document.len()
    } else {
        0
    };
    let mut acts = vec![Act::Wait, Act::End("end_turn".to_owned())];
    if length > 0 {
        acts.insert(1, Act::Result(document.to_owned()));
    }
    let Launched {
        child,
        input,
        mut output,
        fifo,
    } = launched(&case, session(&case, &acts));
    let fifo = guarded("the program's start", &fifo);
    // On Linux, `poll` reports a pipe of one buffer writable only while the pipe holds no byte.
    one_page(&output);
    released(&case);
    let taken = if length > 0 { 7 } else { 1 };
    let first = started(move || output.read_exact(&mut [0; 7][..taken]).map(|()| output));
    let output = guarded("the frame's first bytes", &first).expect("the output reads");
    (case, child, input, output, fifo, 5 + length - taken)
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn the_inputs_end_finds_an_end_frame_that_awaits_its_write_end_short_of_its_last_byte() {
    for document in ["", DOCUMENT] {
        let (case, child, input, output, fifo, left) = awaiting("link-await-input", document);
        drop(input);
        Linked::gone(fifo);
        assert_eq!(child.ended().status.code(), Some(1));
        assert_eq!(rest(output), left, "the end frame less its last byte");
        case.finish();
    }
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn an_output_closed_ahead_of_the_last_byte_ends_the_link_with_the_failed_status() {
    let (case, child, _input, output, fifo, _) = awaiting("link-await-closed", DOCUMENT);
    drop(output);
    Linked::gone(fifo);
    assert_eq!(child.ended().status.code(), Some(1));
    case.finish();
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_reader_that_takes_the_rest_of_an_awaited_end_frame_reads_its_last_byte_and_status_zero() {
    let (case, child, _input, output, fifo, left) = awaiting("link-await-read", DOCUMENT);
    assert_eq!(rest(output), left + 1, "the end frame with its last byte");
    Linked::gone(fifo);
    assert_eq!(child.ended().status.code(), Some(0));
    case.finish();
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn an_output_that_is_a_regular_file_takes_the_whole_end_frame_and_status_zero() {
    let case = Case::new("link-file-output");
    let acts = [
        Act::Result(DOCUMENT.to_owned()),
        Act::End("end_turn".to_owned()),
    ];
    let mut link = session(&case, &acts);
    let frames = case.root().join("frames");
    let output = File::create(&frames).expect("the output's file");
    let (given, _input) = io::pipe().expect("a pipe");
    link.env(VARIABLE, "1").stdin(given).stdout(output);
    let child = Child::grouped(link, "link");
    let fifo = fifo(&case);
    let fifo = started(move || File::open(fifo).expect("the FIFO opens"));
    Linked::gone(guarded("the program's start", &fifo));
    assert_eq!(child.ended().status.code(), Some(0));
    let written = fs::read(frames).expect("the output's file");
    let mut bytes = &*written;
    let end = expected_end(TurnEnd::EndTurn, DOCUMENT);
    assert_eq!(read_link(&mut bytes), Ok(end));
    assert_eq!(bytes, b"", "no byte behind the end frame");
    case.finish();
}
