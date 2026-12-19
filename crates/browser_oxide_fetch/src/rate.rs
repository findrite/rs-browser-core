//! Per-host spacing of requests.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use tokio::time::Instant;

/// Gives each host a queue of time slots `delay` apart.
#[derive(Default)]
pub(crate) struct HostGate {
    next: Mutex<HashMap<String, Instant>>,
}

impl HostGate {
    /// Wait for this host's next slot. Returns how long the caller waited.
    pub(crate) async fn wait(&self, host: &str, delay: Duration) -> Duration {
        let now = Instant::now();
        let slot = {
            let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
            // Forget hosts whose slot passed long ago, so the map stays small.
            if next.len() > 4096 {
                next.retain(|_, at| *at + Duration::from_secs(300) > now);
            }
            let slot = next
                .get(host)
                .copied()
                .filter(|at| *at > now)
                .unwrap_or(now);
            next.insert(host.to_string(), slot + delay);
            slot
        };
        tokio::time::sleep_until(slot).await;
        slot.saturating_duration_since(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn same_host_is_spaced_and_other_hosts_are_not() {
        let gate = HostGate::default();
        let d = Duration::from_millis(500);
        assert_eq!(gate.wait("a.test", d).await, Duration::ZERO);
        assert_eq!(gate.wait("b.test", d).await, Duration::ZERO);
        assert_eq!(gate.wait("a.test", d).await, d);
        assert_eq!(gate.wait("a.test", d).await, d);
    }

    #[tokio::test(start_paused = true)]
    async fn concurrent_callers_get_separate_slots() {
        let gate = std::sync::Arc::new(HostGate::default());
        let d = Duration::from_millis(200);
        let start = Instant::now();
        let mut tasks = Vec::new();
        for _ in 0..4 {
            let gate = gate.clone();
            tasks.push(tokio::spawn(async move {
                gate.wait("a.test", d).await;
                Instant::now()
            }));
        }
        let mut offsets = Vec::new();
        for t in tasks {
            offsets.push(t.await.unwrap().duration_since(start).as_millis());
        }
        offsets.sort_unstable();
        assert_eq!(offsets, [0, 200, 400, 600]);
    }

    #[tokio::test(start_paused = true)]
    async fn an_idle_host_does_not_wait() {
        let gate = HostGate::default();
        let d = Duration::from_millis(500);
        gate.wait("a.test", d).await;
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(gate.wait("a.test", d).await, Duration::ZERO);
    }
}
