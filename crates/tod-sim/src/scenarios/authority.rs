//! An operator slot pauses, narrows and restores the fixture's scope rows while the slots of the `tasks`
//! scenario bind, dispatch and finish.

use crate::plan_tasks::Shape;
use crate::report::Case;
use crate::scenarios::tasks::{I2_SHAPE, run_shape};

pub const I4: &str = "sim::i4::a_bind_and_a_send_commit_under_the_stored_authority";

pub const I4_SHAPE: Shape = Shape {
    operator: true,
    ..I2_SHAPE
};

#[must_use]
pub fn cases() -> Vec<Case> {
    vec![Case {
        name: I4,
        invariant: 4,
        run: |seed, oracle| run_shape(&I4_SHAPE, I4, seed, oracle),
    }]
}
