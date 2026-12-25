//! When a driver that finds its devices by a search looks for them again.

use std::time::Duration;

/// After a start, the second search comes this soon, and each of the next
/// ones after twice as long, up to the driver's usual wait: a device in good
/// health can miss a broadcast on Wi-Fi.
pub const SEARCH_SOON: Duration = Duration::from_secs(3);

/// The wait before the next search: `usual`, or `soon` while that is
/// shorter. `soon` starts at [`SEARCH_SOON`] in each run and doubles here.
pub fn search_wait(soon: &mut Duration, usual: Duration) -> Duration {
    let wait = usual.min(*soon);
    *soon = soon.saturating_mul(2);
    wait
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_are_close_after_a_start_then_usual() {
        let mut soon = SEARCH_SOON;
        let mut waits = |usual, times| -> Vec<u64> {
            (0..times)
                .map(|_| search_wait(&mut soon, Duration::from_secs(usual)).as_secs())
                .collect()
        };
        // A device is missing, then none is, then one is again.
        assert_eq!(waits(60, 6), [3, 6, 12, 24, 48, 60]);
        assert_eq!(waits(300, 3), [192, 300, 300]);
        assert_eq!(waits(60, 200), [60; 200]);
    }
}
