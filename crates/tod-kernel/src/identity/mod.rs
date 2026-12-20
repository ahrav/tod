use tod_core::identity::Identity;
use tod_core::records::{Key, Task, TaskId};

use crate::{DenialKind, Kernel, KernelError, Plan};

impl Kernel {
    /// The kernel derives `task`'s identity with [`Identity::of_chain`], following the task row's `scope` to the
    /// root. The kernel propagates errors from `fetch`, and returns `Denied(Read)` when the task row is
    /// ill-formed or the scope chain yields no identity.
    ///
    /// Before it answers an identity or `Denied(Read)`, the read compares the version of each row it read with
    /// the store's current one, so the answer rests on rows that held their values at one instant. A mismatch
    /// starts a fresh pass.
    pub fn identity(&self, task: TaskId) -> Result<Identity, KernelError> {
        self.attempt(|| {
            let key = Key::Task(task);
            let (row, version) = self.fetch::<Task>(key.clone())?;
            let mut rows = vec![(key, Some(version))];
            let chain = if row.is_well_formed() {
                self.scope_chain(row.scope, &mut rows)?
            } else {
                None
            };
            let identity = chain
                .as_deref()
                .and_then(|chain| Identity::of_chain(chain.iter().map(|(scope, _)| scope)));
            if !self.unchanged(&rows)? {
                return Ok(Plan::Retry);
            }
            identity
                .map(Plan::Done)
                .ok_or(KernelError::Denied(DenialKind::Read))
        })
    }
}
