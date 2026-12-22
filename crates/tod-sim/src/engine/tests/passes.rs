use std::sync::{Arc, Mutex};

use tod_core::ports::record_store::PageLimit;
use tod_core::records::WorkerId;
use tod_kernel::{Kernel, PassKind, WorkerPass};

use super::{CASE, execute, one_arrival, passed, pump, run, run_handle, scenario, script, source};
use crate::ports::hold;
use crate::report::Oracle;
use crate::roles::Did;
use crate::slot::Phase;

#[test]
fn a_swept_pass_s_seeking_round_counts_until_two_sweeps_are_spent() {
    let (hooks, handle) = run_handle();
    let credits = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&credits);
    let role = script(move |ctx| {
        if ctx.phase() == Phase::Fault || !hold(&sink, "credits").is_empty() {
            return Ok(Did::Idle);
        }
        let run = hold(&handle, "run").upgrade().expect("a live run");
        let stored = ctx.world().pending_events(&source(0));
        assert_eq!(stored.len(), 1, "one stored event");
        ctx.scans(&source(0), PageLimit::new(1).expect("a page of one row"));
        let worker = WorkerId::mint(crate::engine::STORE_START, 98).expect("an id");
        let kernel = Kernel::new(ctx.ports(), worker);
        for _ in 0..6 {
            ctx.marked(|| {
                let taken = kernel.intake(&source(0), 1).expect("an intake");
                assert_eq!(taken.stored, []);
                WorkerPass {
                    renewed: false,
                    did: PassKind::Quiet,
                }
            });
            hold(&sink, "credits").push(run.core().credit);
        }
        Ok(Did::Acted)
    });
    let case = scenario(vec![vec![pump()], vec![role]], one_arrival());
    let (report, _) = execute(case, CASE, 0, Oracle::Off, hooks);
    passed(&report);
    let counted = [16, 32, 48, 64, 80, 80].map(|credit| [0, credit]);
    assert_eq!(*hold(&credits, "credits"), counted);
}

#[test]
fn a_started_pass_raises_the_bound_of_its_phase_and_the_run_s_cap() {
    let rows = [
        (
            Phase::Fault,
            [1_226, 0],
            "the run reached its cap of 1226 port calls across both phases",
        ),
        (
            Phase::Liveness,
            [0, 54],
            "the liveness phase reached its bound of 54 port calls, 28 planned and 26 for the passes of its workers, where",
        ),
    ];
    for (phase, calls, text) in rows {
        let role = script(move |ctx| {
            if ctx.phase() != phase {
                return Ok(Did::Idle);
            }
            ctx.marked(|| WorkerPass {
                renewed: false,
                did: PassKind::Started,
            });
            while ctx.store().now().is_ok() {}
            Ok(Did::Acted)
        });
        let report = run(scenario(vec![vec![role]], Vec::new()), CASE, 0, Oracle::Off);
        assert_eq!([report.fault_calls, report.liveness_calls], calls);
        let failure = report.failure.expect("the loop reaches the bound");
        assert!(failure.detail.starts_with(text), "{}", failure.detail);
    }
}
