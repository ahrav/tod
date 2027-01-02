#[path = "support/scratch.rs"]
mod scratch;

mod conformance {
    mod intake {
        use std::path::Path;

        use tod_core::ports::intake::{Arrival, conformance};
        use tod_core::records::{SourceId, Timestamp};
        use tod_intake_spool::IntakeSpool;

        use crate::scratch::Scratch;

        /// The suite's `push` returns nothing, so the closure asserts that each append returns the source's new
        /// last position.
        fn push(spool: &IntakeSpool) -> impl Fn(&SourceId, Arrival) + '_ {
            move |source, arrival| {
                let at = spool.append(source, &arrival).expect("the append answers");
                assert_eq!(
                    spool.last(source),
                    Ok(at),
                    "the append took the last position"
                );
            }
        }

        /// The suite runs on a new spool, on the reopened spool, and with its pushes through a second handle,
        /// each with a `run` value no earlier call on the spool used.
        #[test]
        fn passes_the_public_suite() {
            let mut case =
                Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "conformance-intake");
            let dir = case.spool("spool");
            let spool = IntakeSpool::create(&dir, Timestamp::from_millis(1_790_000_000_000))
                .expect("create the spool");
            conformance(&spool, &push(&spool), 1);
            drop(spool);
            let reopened = IntakeSpool::open(&dir).expect("reopen the spool");
            conformance(&reopened, &push(&reopened), 2);
            let second = IntakeSpool::open(&dir).expect("open a second handle");
            conformance(&reopened, &push(&second), 3);
            drop((reopened, second));
            case.remove();
        }
    }
}
