//! Aggregated daily/monthly statistics with pure calendar conversion.
//! Only integer counters and day keys are stored: no text, hashes or per-word lists.

use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StatsCounters {
    pub auto_layout_fixes: u64,
    pub auto_typo_fixes: u64,
    pub user_undos: u64,
    pub manual_operations: u64,
    pub false_aborts: u64,
}

impl StatsCounters {
    pub fn add(&mut self, other: &Self) {
        self.auto_layout_fixes = self
            .auto_layout_fixes
            .saturating_add(other.auto_layout_fixes);
        self.auto_typo_fixes = self.auto_typo_fixes.saturating_add(other.auto_typo_fixes);
        self.user_undos = self.user_undos.saturating_add(other.user_undos);
        self.manual_operations = self
            .manual_operations
            .saturating_add(other.manual_operations);
        self.false_aborts = self.false_aborts.saturating_add(other.false_aborts);
    }

    pub fn record(&mut self, event: StatsEvent) {
        match event {
            StatsEvent::AutoLayoutFix => {
                self.auto_layout_fixes = self.auto_layout_fixes.saturating_add(1);
            }
            StatsEvent::AutoTypoFix => {
                self.auto_typo_fixes = self.auto_typo_fixes.saturating_add(1);
            }
            StatsEvent::UserUndo => {
                self.user_undos = self.user_undos.saturating_add(1);
            }
            StatsEvent::ManualOperation => {
                self.manual_operations = self.manual_operations.saturating_add(1);
            }
            StatsEvent::FalseAbort => {
                self.false_aborts = self.false_aborts.saturating_add(1);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatsEvent {
    AutoLayoutFix,
    AutoTypoFix,
    UserUndo,
    ManualOperation,
    FalseAbort,
}

/// Converts days since 1970-01-01 to a proleptic Gregorian `(year, month, day)`.
pub fn civil_from_days(days: u64) -> (i32, u32, u32) {
    let z = days as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (y as i32, m as u32, d as u32)
}

/// `(year, month, day)` from a day key (days since Unix epoch).
pub fn date_from_day_key(day_key: u32) -> (i32, u32, u32) {
    civil_from_days(u64::from(day_key))
}

/// `(year, month)` for a day key.
pub fn year_month_for_day(day_key: u32) -> (i32, u32) {
    let (y, m, _) = civil_from_days(u64::from(day_key));
    (y, m)
}

pub const SECONDS_PER_DAY: u64 = 86_400;
pub const DEFAULT_SECONDS_PER_LAYOUT_RETYPE: u64 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeSavedEstimate {
    pub seconds_estimate: u64,
    pub auto_layout_fixes: u64,
    pub seconds_per_word: u64,
    pub formula_description: &'static str,
    /// Always true: the value is a transparent estimate, not a measurement.
    pub is_estimate: bool,
}

pub const TIME_SAVED_FORMULA: &str = "estimate = auto_layout_fixes x seconds_per_manual_layout_retype; typo fixes, manual commands and undos are excluded";

/// Transparent time-saved estimate, counting only automatic layout fixes.
pub fn estimate_time_saved(
    counters: &StatsCounters,
    seconds_per_manual_layout_retype: u64,
) -> TimeSavedEstimate {
    TimeSavedEstimate {
        seconds_estimate: counters
            .auto_layout_fixes
            .saturating_mul(seconds_per_manual_layout_retype),
        auto_layout_fixes: counters.auto_layout_fixes,
        seconds_per_word: seconds_per_manual_layout_retype,
        formula_description: TIME_SAVED_FORMULA,
        is_estimate: true,
    }
}

impl TimeSavedEstimate {
    pub fn with_default_rate(counters: &StatsCounters) -> Self {
        estimate_time_saved(counters, DEFAULT_SECONDS_PER_LAYOUT_RETYPE)
    }

    /// Human-readable summary for the UI.
    pub fn summary(&self) -> String {
        format!(
            "оценка: {} исправлений × {} с (примерно {} с)",
            self.auto_layout_fixes, self.seconds_per_word, self.seconds_estimate
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DailyBucket {
    pub day_index: u32,
    pub counters: StatsCounters,
}

#[derive(Debug, Clone)]
pub struct StatsBook {
    max_days: usize,
    days: BTreeMap<u32, StatsCounters>,
}

impl Default for StatsBook {
    fn default() -> Self {
        Self::with_max_days(400)
    }
}

impl StatsBook {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_max_days(max_days: usize) -> Self {
        Self {
            max_days: max_days.max(1),
            days: BTreeMap::new(),
        }
    }

    pub fn max_days(&self) -> usize {
        self.max_days
    }

    pub fn day_count(&self) -> usize {
        self.days.len()
    }

    pub fn day(&self, day_key: u32) -> Option<DailyBucket> {
        self.days.get(&day_key).map(|c| DailyBucket {
            day_index: day_key,
            counters: *c,
        })
    }

    pub fn record(&mut self, day_key: u32, event: StatsEvent) {
        self.days.entry(day_key).or_default().record(event);
        while self.days.len() > self.max_days {
            self.days.pop_first();
        }
    }

    pub fn record_at(&mut self, unix_ts_secs: u64, event: StatsEvent) {
        let day_key = u32::try_from(unix_ts_secs / SECONDS_PER_DAY).unwrap_or(u32::MAX);
        self.record(day_key, event);
    }

    pub fn day_totals(&self, day_key: u32) -> StatsCounters {
        self.days.get(&day_key).copied().unwrap_or_default()
    }

    pub fn month_totals(&self, year: i32, month: u32) -> StatsCounters {
        let mut total = StatsCounters::default();
        for (day_key, counters) in &self.days {
            if year_month_for_day(*day_key) == (year, month) {
                total.add(counters);
            }
        }
        total
    }

    pub fn total_totals(&self) -> StatsCounters {
        let mut total = StatsCounters::default();
        for counters in self.days.values() {
            total.add(counters);
        }
        total
    }

    pub fn day_time_saved(&self, day_key: u32, seconds_per_word: u64) -> TimeSavedEstimate {
        estimate_time_saved(&self.day_totals(day_key), seconds_per_word)
    }

    pub fn month_time_saved(
        &self,
        year: i32,
        month: u32,
        seconds_per_word: u64,
    ) -> TimeSavedEstimate {
        estimate_time_saved(&self.month_totals(year, month), seconds_per_word)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_handles_leap_day() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
        assert_eq!(year_month_for_day(19_782), (2024, 2));
    }

    #[test]
    fn counters_saturate_and_prune() {
        let mut book = StatsBook::with_max_days(2);
        book.record(1, StatsEvent::AutoLayoutFix);
        book.record(2, StatsEvent::AutoLayoutFix);
        book.record(3, StatsEvent::AutoLayoutFix);
        assert_eq!(book.day_count(), 2);
        assert_eq!(book.day_totals(1), StatsCounters::default());
        let mut c = StatsCounters {
            auto_layout_fixes: u64::MAX,
            ..Default::default()
        };
        c.add(&StatsCounters {
            auto_layout_fixes: 1,
            ..Default::default()
        });
        assert_eq!(c.auto_layout_fixes, u64::MAX);
    }
}
