use tod_core::ports::intake::Arrival;

use crate::engine::run;
use crate::plan_tasks::{Shape, TaskPlan};
use crate::report::{Case, Oracle, Report};
use crate::roles::knots::Knot;
use crate::roles::strays::Stray;
use crate::scenarios::authority::LINKS;
use crate::scenarios::tasks::{captured, scenario};
use crate::scenarios::waits::{I6_CRASH_SHAPE, I11_SHAPE};
use crate::scenarios::{Push, Scenario};

pub const I1_STRAY: &str = "sim::i1::a_call_on_an_absent_or_another_task_s_record_is_refused";

pub const I3_UNBOUND: &str = "sim::i3::a_completion_that_names_no_task_binds_to_its_wait_s_task";

pub const I4_KNOT: &str = "sim::i4::a_chain_tied_under_itself_blocks_a_send_and_a_finish";

fn knotted(seed: u64, oracle: Oracle) -> Report {
    captured(I4_KNOT, seed, || {
        let plan = TaskPlan::new(&I6_CRASH_SHAPE, I4_KNOT, seed);
        let mut scenario = scenario(&plan, &I6_CRASH_SHAPE);
        scenario.fixture.links = LINKS;
        scenario.slots.insert(0, vec![Box::new(Knot::default())]);
        run(scenario, I4_KNOT, seed, oracle)
    })
}

pub const I1_STRAY_SHAPE: Shape = Shape {
    cancel: true,
    ..I11_SHAPE
};

/// Each completion of the plan arrives with its correlation id and with no task.
fn unbound(push: Push) -> Push {
    let Push {
        source,
        ready,
        content,
    } = push;
    let content = Box::new(move |view: &crate::scenarios::View<'_>| {
        let planned = content(view);
        match planned.correlation_id() {
            Some(id) => Arrival::new(
                planned.key().clone(),
                planned.kind().clone(),
                planned.subjects().to_vec(),
                planned.payload().to_vec(),
            )
            .with_correlation_id(id),
            None => planned,
        }
    });
    Push {
        source,
        ready,
        content,
    }
}

pub(crate) fn strayed(
    case: &'static str,
    edit: fn(&mut Scenario),
    seed: u64,
    oracle: Oracle,
) -> Report {
    captured(case, seed, || {
        let plan = TaskPlan::new(&I1_STRAY_SHAPE, case, seed);
        let mut scenario = scenario(&plan, &I1_STRAY_SHAPE);
        for slot in scenario.slots.iter_mut().take(plan.slots) {
            slot.push(Box::new(Stray::default()));
        }
        edit(&mut scenario);
        run(scenario, case, seed, oracle)
    })
}

fn unbind(scenario: &mut Scenario) {
    let planned = std::mem::take(&mut scenario.arrivals);
    scenario.arrivals = planned.into_iter().map(unbound).collect();
}

#[must_use]
pub fn cases() -> Vec<Case> {
    vec![
        Case {
            name: I1_STRAY,
            invariant: 1,
            run: |seed, oracle| strayed(I1_STRAY, |_| (), seed, oracle),
        },
        Case {
            name: I3_UNBOUND,
            invariant: 3,
            run: |seed, oracle| strayed(I3_UNBOUND, unbind, seed, oracle),
        },
        Case {
            name: I4_KNOT,
            invariant: 4,
            run: knotted,
        },
    ]
}
