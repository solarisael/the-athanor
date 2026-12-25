use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use tokio::sync::watch;

/// Coordinates overlapping prefix chains within one provider/cache instance.
#[derive(Default)]
pub struct Gate(Mutex<Cache>);

#[derive(Default)]
struct Cache {
    writing: HashMap<String, watch::Receiver<()>>,
    fresh: HashMap<String, (Instant, Duration)>,
}

impl Gate {
    /// Each mark identifies the entire prefix, not just its final block.
    pub fn chain(scope: &str, blocks: &[String]) -> Vec<String> {
        use sha2::{Digest, Sha256};

        let mut keys = Vec::with_capacity(blocks.len() + 1);
        let root = Sha256::new()
            .chain_update((scope.len() as u64).to_be_bytes())
            .chain_update(scope)
            .finalize();
        keys.push(format!("scope:{root:x}"));

        for (index, block) in blocks.iter().enumerate() {
            let digest = Sha256::new()
                .chain_update((keys[index].len() as u64).to_be_bytes())
                .chain_update(&keys[index])
                .chain_update((block.len() as u64).to_be_bytes())
                .chain_update(block)
                .finalize();
            keys.push(format!("{digest:x}"));
        }

        keys
    }

    /// Dropping the waiting future cancels admission. Supply scoped keys in prefix order.
    pub async fn admit<'a>(&'a self, chain: &'a [String], lifetime: Duration) -> Admission<'a> {
        loop {
            let mut writer = {
                let mut cache = self.0.lock().unwrap_or_else(PoisonError::into_inner);
                let writer = chain.iter().find_map(|key| cache.writing.get(key).cloned());

                if let Some(writer) = writer {
                    writer
                } else {
                    cache.fresh.retain(|_, (at, ttl)| at.elapsed() < *ttl);
                    let (sender, receiver) = watch::channel(());
                    let mut writes = Vec::with_capacity(2);
                    for key in [chain.first(), chain.last()].into_iter().flatten() {
                        if let Some((at, _)) = cache.fresh.get(key)
                            && at.elapsed() < lifetime
                        {
                            continue;
                        }
                        writes.push(key.as_str());
                    }
                    writes.dedup();
                    cache
                        .writing
                        .extend(writes.iter().map(|key| (key.to_string(), receiver.clone())));
                    return Admission {
                        gate: self,
                        chain,
                        lifetime,
                        writes,
                        _sender: sender,
                    };
                }
            };
            // Dropping the admission wakes all waiters, including on cancellation.
            let _closed = writer.changed().await;
        }
    }
}

pub struct Admission<'a> {
    gate: &'a Gate,
    chain: &'a [String],
    lifetime: Duration,
    writes: Vec<&'a str>,
    _sender: watch::Sender<()>,
}

impl Admission<'_> {
    pub fn writes(&self) -> &[&str] {
        &self.writes
    }

    /// Publish freshness only after the serving operation succeeds.
    pub fn served(self) {
        let now = Instant::now();
        let mut cache = self.gate.0.lock().unwrap_or_else(PoisonError::into_inner);
        cache.fresh.extend(
            self.writes
                .iter()
                .map(|key| (key.to_string(), (now, self.lifetime))),
        );
        for key in self.chain {
            if let Some(mark) = cache.fresh.get_mut(key) {
                *mark = (now, self.lifetime);
            }
        }
    }
}

impl Drop for Admission<'_> {
    fn drop(&mut self) {
        let mut cache = self.gate.0.lock().unwrap_or_else(PoisonError::into_inner);
        for key in &self.writes {
            cache.writing.remove(*key);
        }
    }
}
