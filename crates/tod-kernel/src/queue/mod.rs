//! `next_work` returns claimable task ids and settlement offers for due waits.

use tod_core::ports::record_store::{DueIndex, PageLimit, Versioned};
use tod_core::records::{Task, Timestamp, Wait};
use tod_core::verbs::{DueWait, Settlement, Work};

use crate::tasks::Reach;
use crate::{Kernel, KernelError, unavailable, unpack};

impl Kernel {
    /// `next_work` returns candidates; `claim` rechecks task eligibility and `settle_wait` rechecks wait
    /// eligibility.
    pub fn next_work(&self, limit: PageLimit) -> Result<Work, KernelError> {
        let now = self.now()?;
        let rows = self.due_rows(DueIndex::ClaimableFrom, now, limit)?;
        let mut claimable = Vec::with_capacity(rows.len());
        for row in rows {
            claimable.push(unpack::<Task>(row)?.0.id);
        }
        let rows = self.due_rows(DueIndex::OpenWaitDeadline, now, limit)?;
        let mut due = Vec::with_capacity(rows.len());
        for row in rows {
            let (wait, _) = unpack::<Wait>(row)?;
            let offer = match self.completion_of(&wait, Reach::OnePage)? {
                Some((event, _)) => Settlement::Completion(event.id),
                None => Settlement::Timeout,
            };
            due.push(DueWait::new(wait.correlation_id, offer));
        }
        Ok(Work::new(claimable, due))
    }

    fn due_rows(
        &self,
        index: DueIndex,
        now: Timestamp,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, KernelError> {
        self.ports
            .record_store
            .records_due(index, now, None, limit)
            .map_err(unavailable)
    }
}
