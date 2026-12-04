//! One plug, two things behind it: a computer drawing all the time, a 3D
//! printer drawing only while it prints. The plug measures them together;
//! while the printer works, what the plug draws above what it drew just
//! before is the printer's, the rest stays the computer's (`share` in a
//! meter of `[energy]`). An estimate: the computer may draw more or less
//! during the job than in the minutes before it.

use std::collections::VecDeque;

/// How far back « just before » goes, and how long the plug must stay
/// under the base before the base follows it down (the computer was put to
/// sleep during the job).
pub const WINDOW_MS: u64 = 10 * 60 * 1000;

#[derive(Debug, Default)]
pub struct Split {
    /// The plug's readings (ts, power) while the second thing is idle, over
    /// the last `WINDOW_MS`.
    recent: VecDeque<(u64, f64)>,
    active: bool,
    /// What stays the first thing's while the second works (kW): the
    /// average of the window before it started; unknown after a restart
    /// in the middle of a job, then the lowest reading since.
    base: Option<f64>,
    /// Under the base since then, at most that much: long enough, the
    /// base follows.
    below: Option<(u64, f64)>,
}

impl Split {
    /// The second thing starts or stops working at `ts`.
    pub fn set_active(&mut self, on: bool, ts: u64) {
        if on == self.active {
            return;
        }
        self.active = on;
        self.below = None;
        if on {
            self.forget_before(ts);
            self.base = median(self.recent.iter().map(|(_, kw)| *kw).collect());
        } else {
            // What the plug drew during the job says nothing of « before ».
            self.base = None;
            self.recent.clear();
        }
    }

    #[must_use]
    pub fn active(&self) -> bool {
        self.active
    }

    /// Working, with nothing known of « before ».
    #[cfg(test)]
    fn needs_base(&self) -> bool {
        self.active && self.base.is_none()
    }

    /// The base found in the history of the minutes before the job began:
    /// it wins over the readings in memory, which may come from after the
    /// start (Moli started during the job, the plug spoke first).
    pub fn resume(&mut self, base: f64) {
        if self.active && base.is_finite() {
            self.base = Some(base.max(0.0));
            self.below = None;
        }
    }

    /// The plug draws `kw` at `ts`: (the first thing's part, the second's).
    pub fn reading(&mut self, ts: u64, kw: f64) -> (f64, f64) {
        let kw = kw.max(0.0);
        if !self.active {
            self.recent.push_back((ts, kw));
            self.forget_before(ts);
            return (kw, 0.0);
        }
        let base = match self.base {
            None => {
                // Restarted during a job: the lowest seen since.
                self.base = Some(kw);
                kw
            }
            Some(base) if kw < base => {
                let (since, most) = self.below.map_or((ts, kw), |(s, m)| (s, m.max(kw)));
                if ts.saturating_sub(since) >= WINDOW_MS {
                    // Lower for long: the first thing draws less now.
                    self.base = Some(most);
                    self.below = None;
                } else {
                    self.below = Some((since, most));
                }
                self.base.unwrap_or(base)
            }
            Some(base) => {
                self.below = None;
                base
            }
        };
        let second = (kw - base).clamp(0.0, kw);
        (kw - second, second)
    }

    fn forget_before(&mut self, ts: u64) {
        let from = ts.saturating_sub(WINDOW_MS);
        while self.recent.front().is_some_and(|(t, _)| *t < from) {
            self.recent.pop_front();
        }
    }
}

/// The middle reading: what « before » drew, deaf to a printer's heaters
/// starting a few seconds before it says it prints.
#[must_use]
pub fn median(mut values: Vec<f64>) -> Option<f64> {
    values.retain(|v| v.is_finite());
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    Some(if values.len().is_multiple_of(2) {
        f64::midpoint(values[mid - 1], values[mid])
    } else {
        values[mid]
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_median_ignores_a_heating_spike() {
        assert!((super::median(vec![0.2, 0.25, 1.38, 0.21]).unwrap() - 0.23).abs() < 1e-9);
        assert_eq!(super::median(vec![0.3]), Some(0.3));
        assert_eq!(super::median(Vec::new()), None);
    }

    use super::*;

    const MIN: u64 = 60 * 1000;

    #[test]
    fn idle_everything_is_the_first_things() {
        let mut s = Split::default();
        assert_eq!(s.reading(0, 0.2), (0.2, 0.0));
        assert_eq!(s.reading(MIN, 0.3), (0.3, 0.0));
    }

    #[test]
    fn while_active_what_goes_above_the_minutes_before() {
        let mut s = Split::default();
        s.reading(0, 0.30); // too old by the start
        s.reading(20 * MIN, 0.18);
        s.reading(25 * MIN, 0.22);
        s.set_active(true, 30 * MIN);
        let (first, second) = s.reading(31 * MIN, 0.35);
        assert!(
            (first - 0.20).abs() < 1e-9 && (second - 0.15).abs() < 1e-9,
            "{first} {second}"
        );
        // Under the base for a moment: nothing for the second, base kept.
        assert_eq!(s.reading(32 * MIN, 0.15), (0.15, 0.0));
        let (_, second) = s.reading(33 * MIN, 0.30);
        assert!((second - 0.10).abs() < 1e-9);
        // Done: all the first thing's again, and « before » starts over.
        s.set_active(false, 40 * MIN);
        assert_eq!(s.reading(41 * MIN, 0.4), (0.4, 0.0));
    }

    #[test]
    fn a_long_drop_lowers_the_base() {
        let mut s = Split::default();
        s.reading(0, 0.20);
        s.set_active(true, MIN);
        // The computer goes to sleep: the plug draws the printer alone.
        for m in 2..=12 {
            s.reading(m * MIN, if m % 2 == 0 { 0.06 } else { 0.08 });
        }
        let (first, second) = s.reading(13 * MIN, 0.15);
        assert!(
            (first - 0.08).abs() < 1e-9 && (second - 0.07).abs() < 1e-9,
            "{first} {second}"
        );
    }

    #[test]
    fn started_mid_job_takes_the_history_when_there_is_one() {
        let mut s = Split::default();
        s.set_active(true, 0);
        assert!(s.needs_base());
        s.resume(0.2);
        assert!(!s.needs_base());
        let (first, second) = s.reading(MIN, 0.39);
        assert!((first - 0.2).abs() < 1e-9 && (second - 0.19).abs() < 1e-9);
        // Moli just started, the plug spoke before the printer: its reading
        // made the base, the history corrects it.
        let mut s = Split::default();
        s.reading(0, 0.39);
        s.set_active(true, MIN);
        assert!(!s.needs_base());
        s.resume(0.24);
        let (_, second) = s.reading(2 * MIN, 0.39);
        assert!((second - 0.15).abs() < 1e-9);
        // Idle: nothing to resume.
        s.set_active(false, 3 * MIN);
        s.resume(0.1);
        assert_eq!(s.reading(4 * MIN, 0.3), (0.3, 0.0));
    }

    #[test]
    fn started_mid_job_takes_the_lowest_since() {
        let mut s = Split::default();
        s.set_active(true, 0);
        assert_eq!(s.reading(MIN, 0.25), (0.25, 0.0));
        let (_, second) = s.reading(2 * MIN, 0.32);
        assert!((second - 0.07).abs() < 1e-9);
    }
}
