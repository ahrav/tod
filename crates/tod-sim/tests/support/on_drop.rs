//! A capture type of the wrappers' unit tests in `src/ports.rs`, which includes this file by its path inside its
//! `cfg(test)` module. The file stands under `tests/support/`, so cargo builds it as no test target of its own.

/// A capture whose `Drop` runs the closure it holds, so a case sees what the scripted engine allows at the
/// point where it drops a script that a test supplied.
pub(super) struct OnDrop(Option<Box<dyn FnOnce() + Send>>);

impl OnDrop {
    pub(super) fn new(run: impl FnOnce() + Send + 'static) -> Self {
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
