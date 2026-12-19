use crate::report::Case;
use crate::roles::refusals::Refuser;
use crate::scenarios::Scenario;
use crate::scenarios::strays::strayed;

pub const I2_FAILED: &str = "sim::i2::a_failed_operation_takes_no_receipt_and_bars_its_finish";

fn refuse(scenario: &mut Scenario) {
    let refuser = Refuser::new(scenario.expected.clone(), false);
    scenario.slots.push(vec![Box::new(refuser)]);
}

#[must_use]
pub fn cases() -> Vec<Case> {
    vec![Case {
        name: I2_FAILED,
        invariant: 2,
        run: |seed, oracle| strayed(I2_FAILED, refuse, seed, oracle),
    }]
}
