//! The `cfg(test)` modules in `src/ports.rs` and `src/engine/tests.rs` include the capture type from
//! `tests/support/` by path. Cargo discovers top-level `tests/*.rs` files as integration test targets.

/// A capture whose `Drop` runs the closure it holds, so a case sees what the scripted engine allows at the
/// point where it drops a script that a test supplied.
pub(crate) struct OnDrop(Option<Box<dyn FnOnce() + Send>>);

impl OnDrop {
    pub(crate) fn new(run: impl FnOnce() + Send + 'static) -> Self {
        Self(Some(Box::new(run)))
    }
}

impl Drop for OnDrop {
    fn drop(&mut self) {
        if let Some(run) = self.0.take() {
            run();
        }
    }
}
