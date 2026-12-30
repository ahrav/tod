use std::sync::Mutex;

use tod_core::ports::entropy::Entropy;

pub(super) struct Draws(pub(super) Mutex<Vec<u128>>);
impl Entropy for Draws {
    fn next_u128(&self) -> u128 {
        self.0.lock().expect("the draws").pop().expect("a draw")
    }
}
