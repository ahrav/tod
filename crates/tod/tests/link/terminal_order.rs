use super::*;

#[cfg(any(
    target_arch = "aarch64",
    target_arch = "arm",
    target_arch = "riscv64",
    target_arch = "x86",
    target_arch = "x86_64"
))]
#[test]
fn a_status_error_after_either_kill_outcome_suppresses_the_reason_and_document() {
    let wait4 = if cfg!(any(target_arch = "aarch64", target_arch = "riscv64")) {
        260
    } else if cfg!(all(target_arch = "x86_64", target_pointer_width = "32")) {
        0x4000_0000 + 61
    } else if cfg!(target_arch = "x86_64") {
        61
    } else {
        114
    };
    let observed = [false, true].map(|kill_refused| {
        let case = Case::new("link-status-error");
        let acts = [
            Act::Result(DOCUMENT.into()),
            Act::End("end_turn".into()),
            Act::Wait,
        ];
        let mut link = session(&case, &acts);
        refuse_kill(&mut link, wait4);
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
