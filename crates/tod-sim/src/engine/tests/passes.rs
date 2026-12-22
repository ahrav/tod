use std::sync::{Arc, Mutex};

use tod_kernel::{Kernel, PassKind, WorkerPass};

use super::{
    CASE, Did, FailureId, Oracle, Verb, execute, hold, one_arrival, run_handle, scenario, script,
    source,
};
use crate::report::Report;

const QUIET: WorkerPass = WorkerPass {
    renewed: false,
    did: PassKind::Quiet,
};

fn clause(report: &Report) -> Option<String> {
    match &report.failure.as_ref()?.id {
        FailureId::Clause(clause) => Some(clause.clone()),
        other => Some(other.to_string()),
    }
}

/// With one stored event and a page size of one, the engine credits the seeking rounds of five slack passes
/// in a row and leaves the sixth uncredited.
#[test]
fn a_swept_pass_s_seeking_round_counts_until_two_sweeps_are_spent() {
    let (hooks, cell) = run_handle();
    let credited = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&credited);
    let mut done = false;
    let role = script(move |ctx| {
        if std::mem::replace(&mut done, true) {
            return Ok(Did::Idle);
        }
        let run = hold(&cell, "run").upgrade().expect("the run stands");
        run.core().plan.stop();
        ctx.scans(source(0), 1);
        let taken = ctx.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        assert_eq!(taken.expect("an intake").stored.len(), 1);
        let unmarked = Kernel::new(ctx.ports(), ctx.worker());
        for _ in 0..6 {
            ctx.marked(Vec::new(), |_| {
                unmarked.intake(&source(0), 1).expect("an empty chunk");
                QUIET
            });
            let core = run.core();
            hold(&seen, "credits").push(core.pass_calls[0] + core.pass_calls[1]);
        }
        Ok(Did::Acted)
    });
    let scenario = scenario(vec![vec![role]], one_arrival());
    let report = execute(scenario, CASE, 0, Oracle::Off, hooks).0;
    assert_eq!(clause(&report), None, "{:?}", report.failure);
    let per = crate::liveness::PER_SEEK;
    let credits = hold(&credited, "credits").clone();
    assert_eq!(credits, [per, 2 * per, 3 * per, 4 * per, 5 * per, 5 * per]);
}
