use std::collections::BTreeMap;
use std::sync::Arc;

use parking_lot::Mutex;

type Picks = Arc<Mutex<BTreeMap<String, i64>>>;

/// The starts that were given to a machine and that no stored delegation or session shows yet.
#[derive(Default)]
pub struct StartPicks {
    /// Held from the count of the starts in flight until the pick is reserved, so that the next pick counts this one.
    picking: tokio::sync::Mutex<()>,
    picks: Picks,
}

/// One start that a machine was picked for. Dropping it ends the reservation.
pub struct StartReservation {
    picks: Picks,
    pub host: String,
}

impl Drop for StartReservation {
    fn drop(&mut self) {
        let mut picks = self.picks.lock();
        if let Some(count) = picks.get_mut(&self.host) {
            *count -= 1;
            if *count <= 0 {
                picks.remove(&self.host);
            }
        }
    }
}

impl StartPicks {
    /// Hands `pick` the starts in flight for each machine, and reserves the machine it returns. A start that is stored and
    /// then released while `stored` reads is counted twice, never missed, because the reservations are read first.
    pub async fn reserve<T>(
        &self,
        stored: impl Future<Output = BTreeMap<String, i64>>,
        pick: impl FnOnce(&BTreeMap<String, i64>) -> Result<(String, T), String>,
    ) -> Result<(StartReservation, T), String> {
        let _picking = self.picking.lock().await;
        let mut in_flight = self.picks.lock().clone();
        for (host, count) in stored.await {
            *in_flight.entry(host).or_default() += count;
        }
        let (host, with) = pick(&in_flight)?;
        *self.picks.lock().entry(host.clone()).or_default() += 1;
        let picks = self.picks.clone();
        Ok((StartReservation { picks, host }, with))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(of: &[(&str, i64)]) -> BTreeMap<String, i64> {
        of.iter()
            .map(|(host, count)| (host.to_string(), *count))
            .collect()
    }

    #[tokio::test]
    async fn a_pick_counts_the_stored_starts_and_the_reservations_that_still_stand() {
        let starts = StartPicks::default();
        let on = |host: &'static str| {
            move |seen: &BTreeMap<String, i64>| Ok((host.to_string(), seen.clone()))
        };
        let none = || async { BTreeMap::new() };

        let (first, seen) = starts.reserve(none(), on("a")).await.unwrap();
        assert_eq!((first.host.as_str(), seen), ("a", counts(&[])));
        let stored = async { counts(&[("a", 1), ("b", 2)]) };
        let (second, seen) = starts.reserve(stored, on("a")).await.unwrap();
        assert_eq!(seen, counts(&[("a", 2), ("b", 2)]));

        drop(first);
        let refused = starts.reserve(none(), |seen| {
            assert_eq!(seen, &counts(&[("a", 1)]));
            Err::<(String, ()), _>("no machine".to_string())
        });
        assert_eq!(refused.await.err().as_deref(), Some("no machine"));
        drop(second);
        let (_, seen) = starts.reserve(none(), on("b")).await.unwrap();
        assert_eq!(seen, counts(&[]));
    }

    #[tokio::test]
    async fn a_start_that_is_stored_and_released_during_the_count_is_still_counted() {
        let starts = StartPicks::default();
        let on = |host: &'static str| {
            move |seen: &BTreeMap<String, i64>| Ok((host.to_string(), seen.clone()))
        };
        let none = async { BTreeMap::new() };
        let (first, _) = starts.reserve(none, on("a")).await.unwrap();
        let read_before_it_was_stored = async {
            drop(first);
            BTreeMap::new()
        };
        let (_, seen) = starts
            .reserve(read_before_it_was_stored, on("b"))
            .await
            .unwrap();
        assert_eq!(seen, counts(&[("a", 1)]));
    }

    #[tokio::test]
    async fn picks_at_the_same_moment_count_each_other() {
        let starts = StartPicks::default();
        let least_busy = |seen: &BTreeMap<String, i64>| {
            let busy = |host: &str| seen.get(host).copied().unwrap_or_default();
            let host = if busy("a") <= busy("b") { "a" } else { "b" };
            Ok((host.to_string(), ()))
        };
        let slow = || async {
            tokio::task::yield_now().await;
            BTreeMap::new()
        };
        let (one, two) = tokio::join!(
            starts.reserve(slow(), least_busy),
            starts.reserve(slow(), least_busy)
        );
        let (one, two) = (one.unwrap().0, two.unwrap().0);
        assert_eq!((one.host.as_str(), two.host.as_str()), ("a", "b"));
    }
}
