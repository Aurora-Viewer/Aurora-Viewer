//! Passive hint shared by the services of one viewer. Only the simulator
//! loop writes it. Keep the existing pings, ACKs and long polls running:
//! they are also the recovery signal, with no external reachability test.

use std::time::{Duration, Instant};
use tokio::sync::watch;

#[derive(Debug)]
pub struct Connectivity {
    quiet: watch::Sender<bool>,
    since: parking_lot::Mutex<Option<Instant>>,
}

impl Default for Connectivity {
    fn default() -> Self {
        Self {
            quiet: watch::channel(false).0,
            since: Default::default(),
        }
    }
}

impl Connectivity {
    pub fn subscribe(&self) -> watch::Receiver<bool> {
        self.quiet.subscribe()
    }

    pub fn interrupted(&self) -> bool {
        *self.quiet.borrow()
    }

    /// The freshest packet across all circuits. One stalled region is not
    /// sufficient when its neighbours still answer. Two missed 5 s pings
    /// plus slack are evidence to defer optional work, not to end a login.
    pub(crate) fn observe(&self, now: Instant, silence: Option<Duration>) {
        let quiet = silence.is_some_and(|age| age >= Duration::from_secs(12));
        if quiet == self.interrupted() {
            return;
        }
        let mut since = self.since.lock();
        if quiet {
            *since = Some(now);
            log::warn!("network: simulator circuits silent, deferring background traffic");
        } else if let Some(at) = since.take() {
            log::info!(
                "network: background traffic {} after {} ms",
                if silence.is_some() { "resuming" } else { "reset at session end" },
                now.saturating_duration_since(at).as_millis()
            );
        }
        self.quiet.send_replace(quiet);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn repeated_outages_recover_without_a_probe() {
        let link = Connectivity::default();
        let mut voice = link.subscribe();
        let mut assets = link.subscribe();
        for _ in 0..223 {
            let at = tokio::time::Instant::now();
            for second in 1..=45 {
                tokio::time::advance(Duration::from_secs(1)).await;
                link.observe(tokio::time::Instant::now().into_std(), Some(at.elapsed()));
                assert_eq!(link.interrupted(), second >= 12);
                assert_eq!(voice.has_changed().unwrap(), second == 12);
                voice.borrow_and_update();
            }
            assert!(*assets.borrow_and_update());
            link.observe(tokio::time::Instant::now().into_std(), Some(Duration::ZERO));
            for rx in [&mut voice, &mut assets] {
                assert!(rx.has_changed().unwrap());
                assert!(!*rx.borrow_and_update());
            }
            tokio::time::advance(Duration::from_secs(95)).await;
            assert_eq!(at.elapsed(), Duration::from_secs(140));
        }
        link.observe(Instant::now(), Some(Duration::from_secs(90)));
        link.observe(Instant::now(), None);
        assert!(!link.interrupted());
    }
}
