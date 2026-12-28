use anyhow::{Result, ensure};
use proof_gate::{Query, Receipt, Record};
use tokio_util::task::task_tracker::TaskTrackerToken;

use crate::House;

impl House {
    // Register before checking shutdown so the pool cannot close between admission and use.
    fn proof_lease(&self) -> Result<TaskTrackerToken> {
        let lease = self.runtime.tasks.token();
        ensure!(!self.runtime.cancel.is_cancelled(), "House is stopping");
        Ok(lease)
    }

    pub async fn record_proof(&self, input: Record) -> Result<Receipt> {
        let lease = self.proof_lease()?;
        let proofs = self.proofs.clone();

        // Once admitted, finish the write even if the HTTP caller disconnects.
        tokio::spawn(async move {
            let _lease = lease;
            proofs.record(input).await
        })
        .await?
    }

    pub async fn query_proofs(&self, input: Query) -> Result<Vec<Receipt>> {
        let _lease = self.proof_lease()?;
        self.proofs.query(input).await
    }
}
