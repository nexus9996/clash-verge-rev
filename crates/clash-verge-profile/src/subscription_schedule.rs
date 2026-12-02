use super::PrfItem;
use std::time::Duration;

/// Longest accepted update interval (one year). Larger values overflow the delay queue's
/// `Instant + Duration` and panic the whole scheduler.
pub const MAX_INTERVAL_MINUTES: u64 = 525_600;

/// Scheduling policy for a Profile, independent of the task queue and clock.
#[derive(Debug, PartialEq, Eq)]
pub struct SubscriptionSchedule {
    pub interval_minutes: u64,
    pub first_delay: Duration,
}

impl SubscriptionSchedule {
    pub fn for_profile(item: &PrfItem, initializing: bool, now: i64) -> Option<Self> {
        let option = item.option.as_ref()?;
        let interval = option.update_interval.filter(|interval| *interval > 0)?;
        if !option.allow_auto_update.unwrap_or(true) {
            return None;
        }

        let mut schedule = Self::new(interval, item.updated, now);
        // Startup historically treats an explicit zero timestamp as overdue.
        if initializing && item.updated == Some(0) {
            schedule.first_delay = Duration::ZERO;
        }
        Some(schedule)
    }

    pub fn new(interval_minutes: u64, updated: Option<usize>, now: i64) -> Self {
        let interval_minutes = interval_minutes.min(MAX_INTERVAL_MINUTES);
        let full = Self::interval_duration(interval_minutes);
        let elapsed = updated
            .filter(|updated| *updated > 0)
            .map_or(0, |updated| now.saturating_sub(updated as i64).max(0) as u64);

        Self {
            interval_minutes,
            first_delay: full.saturating_sub(Duration::from_secs(elapsed)),
        }
    }

    pub const fn interval_duration(interval_minutes: u64) -> Duration {
        Duration::from_secs(interval_minutes.saturating_mul(60))
    }

    /// The UI deadline is based on the last saved update. The queue can delay retries further.
    pub fn reported_deadline(interval_minutes: u64, updated: Option<usize>) -> Option<i64> {
        let updated = i64::try_from(updated.filter(|updated| *updated > 0)?).ok()?;
        let interval = i64::try_from(interval_minutes).ok()?.checked_mul(60)?;
        updated.checked_add(interval)
    }
}
