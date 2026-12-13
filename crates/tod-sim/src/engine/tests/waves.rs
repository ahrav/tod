use super::{
    CASE, Did, Oracle, Push, arrival, execute, held_pump, hold, passed, run, run_handle, scenario,
    script, source,
};

#[test]
fn successive_single_arrival_waves_on_one_source_finish_in_liveness() {
    for waves in [2, 45] {
        let pushes = (0..waves)
            .map(|at| Push {
                source: 0,
                ready: Box::new(move |view| {
                    view.in_flight.is_empty()
                        && view.world.host().intake().acked(&source(0)).get() == at
                }),
                content: Box::new(move |_| arrival(&format!("k{at}"))),
            })
            .collect();
        let report = run(
            scenario(vec![vec![held_pump(2..=2)]], pushes),
            CASE,
            0,
            Oracle::On,
        );
        passed(&report);
        assert_eq!(report.fault_calls, 0);
        assert_eq!(u64::from(report.liveness_calls), 14 * waves);
        assert_eq!(report.premises.get("end_intake"), Some(&waves));
    }
}

#[test]
fn a_fifty_arrival_burst_with_grouped_ready_pushes_keeps_its_planned_bound() {
    let pushes = (0..50)
        .map(|at| Push {
            source: 0,
            ready: Box::new(move |view| {
                let after = if (1..=25).contains(&at) { 1 } else { at };
                view.in_flight.is_empty()
                    && view.world.host().intake().acked(&source(0)).get() >= after
            }),
            content: Box::new(move |_| arrival(&format!("k{at}"))),
        })
        .collect();
    let (hooks, cell) = run_handle();
    let observe = script(move |_| {
        assert_eq!(hold(&cell, "run").upgrade().unwrap().liveness_bound(), 600);
        Ok(Did::Idle)
    });
    let slots = vec![vec![held_pump(2..=2)], vec![observe]];
    let (report, _) = execute(scenario(slots, pushes), CASE, 0, Oracle::On, hooks);
    passed(&report);
    assert_eq!(report.premises.get("end_intake"), Some(&50));
}
