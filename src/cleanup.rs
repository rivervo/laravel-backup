//! `Spatie\Backup\Tasks\Cleanup`: removing old backups.

use futures_util::future::BoxFuture;
use laravel::time::{Dates, Timestamp, ZonedDateTime};

use crate::config::Config;
use crate::destination::{Backup, BackupCollection, BackupDestination};
use crate::events::{CleanupHasFailed, CleanupWasSuccessful};
use crate::format::Format;
use crate::logger::backup_logger;

/// Decides which backups on a destination to delete: `CleanupStrategy`.
///
/// ```ignore
/// use futures_util::future::BoxFuture;
/// use laravel_backup::{BackupCollection, BackupDestination, CleanupStrategy, Config};
///
/// struct KeepTen;
///
/// impl CleanupStrategy for KeepTen {
///     fn delete_old_backups<'a>(
///         &'a self,
///         backups: BackupCollection,
///         _destination: &'a BackupDestination,
///         _config: &'a Config,
///     ) -> BoxFuture<'a, laravel::Result<()>> {
///         Box::pin(async move {
///             for backup in backups.iter().skip(10) {
///                 backup.delete().await;
///             }
///             Ok(())
///         })
///     }
/// }
/// ```
pub trait CleanupStrategy: Send + Sync + 'static {
    /// Deletes the old backups among `backups`, the backups on `destination`, newest first.
    fn delete_old_backups<'a>(
        &'a self,
        backups: BackupCollection,
        destination: &'a BackupDestination,
        config: &'a Config,
    ) -> BoxFuture<'a, laravel::Result<()>>;

    /// The strategy's name, for debugging.
    fn name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }
}

/// A period of time, from its newer `start_date` back to its older `end_date`: `Period`.
#[derive(Debug, Clone)]
pub struct Period {
    start_date: ZonedDateTime,
    end_date: ZonedDateTime,
}

impl Period {
    /// A period.
    pub fn new(start_date: ZonedDateTime, end_date: ZonedDateTime) -> Self {
        Self { start_date, end_date }
    }

    /// The period's start.
    pub fn start_date(&self) -> ZonedDateTime {
        self.start_date.clone()
    }

    /// The period's end.
    pub fn end_date(&self) -> ZonedDateTime {
        self.end_date.clone()
    }

    /// Whether `date` is in the period, both ends included, as Carbon's `between` checks.
    fn contains(&self, date: Timestamp) -> bool {
        let (a, b) = (self.start_date.timestamp(), self.end_date.timestamp());
        let (low, high) = if a <= b { (a, b) } else { (b, a) };

        low <= date && date <= high
    }
}

/// The default strategy: keeps all backups for a number of days, then one a day, one a week, one
/// a month, and one a year, then deletes the oldest backups until they fit the storage limit. It
/// never deletes the newest backup.
#[derive(Debug, Clone, Copy, Default)]
pub struct DefaultStrategy;

impl CleanupStrategy for DefaultStrategy {
    fn delete_old_backups<'a>(
        &'a self,
        mut backups: BackupCollection,
        _destination: &'a BackupDestination,
        config: &'a Config,
    ) -> BoxFuture<'a, laravel::Result<()>> {
        Box::pin(async move {
            // Don't ever delete the newest backup...
            let newest_backup = backups.shift();

            let ranges = calculate_date_ranges(config);

            let mut dated = Vec::new();
            for backup in &backups {
                dated.push((backup.date().await?, backup.clone()));
            }

            for (name, period) in &ranges {
                let format = match *name {
                    "daily" => "%Y%m%d",
                    "weekly" => "%Y%V",
                    "monthly" => "%Y%m",
                    _ => "%Y",
                };

                let mut groups: Vec<(String, Vec<&Backup>)> = Vec::new();
                for (date, backup) in dated.iter().filter(|(date, _)| period.contains(*date)) {
                    let key = date.format(format);
                    match groups.iter_mut().find(|(existing, _)| *existing == key) {
                        Some((_, group)) => group.push(backup),
                        None => groups.push((key, vec![backup])),
                    }
                }

                for (_, group) in groups {
                    for backup in group.into_iter().skip(1) {
                        backup.delete().await;
                    }
                }
            }

            let yearly_end = ranges
                .iter()
                .find(|(name, _)| *name == "yearly")
                .map(|(_, period)| period.end_date().timestamp())
                .unwrap_or(Timestamp::MIN);
            for (date, backup) in &dated {
                if backup.exists() && *date < yearly_end {
                    backup.delete().await;
                }
            }

            remove_old_backups_until_using_less_than_maximum_storage(backups, newest_backup.as_deref(), config).await
        })
    }
}

/// `DefaultStrategy::calculateDateRanges`.
fn calculate_date_ranges(config: &Config) -> Vec<(&'static str, Period)> {
    let strategy = &config.cleanup.default_strategy;
    let now = laravel::now();

    let all_end = sub_days(&now, strategy.keep_all_backups_for_days);
    let daily = Period::new(
        all_end.clone(),
        sub_days(&all_end, strategy.keep_daily_backups_for_days),
    );
    let weekly = Period::new(
        daily.end_date(),
        sub_days(
            &daily.end_date(),
            strategy.keep_weekly_backups_for_weeks.saturating_mul(7),
        ),
    );
    let monthly = Period::new(
        weekly.end_date(),
        sub_months_with_overflow(&weekly.end_date(), strategy.keep_monthly_backups_for_months),
    );
    let yearly = Period::new(
        monthly.end_date(),
        sub_months_with_overflow(
            &monthly.end_date(),
            strategy.keep_yearly_backups_for_years.saturating_mul(12),
        ),
    );

    vec![
        ("daily", daily),
        ("weekly", weekly),
        ("monthly", monthly),
        ("yearly", yearly),
    ]
}

fn sub_days(date: &ZonedDateTime, days: i64) -> ZonedDateTime {
    date.minus(laravel::time::Span::new().days(days))
}

/// Carbon's `subMonths`, which overflows: March 31 minus one month is March 3 (February 31).
pub(crate) fn sub_months_with_overflow(date: &ZonedDateTime, months: i64) -> ZonedDateTime {
    let total = i64::from(date.year()) * 12 + i64::from(date.month()) - 1 - months;
    let year = total.div_euclid(12);
    let month = total.rem_euclid(12) + 1;

    let Ok(first) = laravel::time::civil::date(i16::try_from(year).unwrap_or(i16::MAX), month as i8, 1)
        .to_datetime(date.datetime().time())
        .to_zoned_datetime(date.time_zone().clone())
    else {
        return date.clone();
    };

    first.plus(laravel::time::Span::new().days(i64::from(date.day()) - 1))
}

/// `DefaultStrategy::removeOldBackupsUntilUsingLessThanMaximumStorage`.
async fn remove_old_backups_until_using_less_than_maximum_storage(
    mut backups: BackupCollection,
    newest_backup: Option<&Backup>,
    config: &Config,
) -> laravel::Result<()> {
    let Some(maximum_size) = config
        .cleanup
        .default_strategy
        .delete_oldest_backups_when_using_more_megabytes_than
    else {
        return Ok(());
    };

    loop {
        let Some(oldest) = backups.oldest() else {
            return Ok(());
        };

        let newest_size = match newest_backup {
            Some(newest) => newest.size_in_bytes().await?,
            None => 0,
        };
        if backups.size().await? + newest_size <= maximum_size.saturating_mul(1024 * 1024) {
            return Ok(());
        }

        oldest.delete().await;

        // A backup that couldn't be deleted would be picked again forever...
        if oldest.exists() {
            return Ok(());
        }

        backups = backups.filter(Backup::exists);
    }
}

/// Runs the cleanup strategy on every destination: `CleanupJob`.
pub struct CleanupJob {
    backup_destinations: Vec<BackupDestination>,
    config: Config,
}

impl CleanupJob {
    /// A cleanup of these destinations with the configuration's strategy.
    pub fn new(backup_destinations: Vec<BackupDestination>, config: Config) -> Self {
        Self {
            backup_destinations,
            config,
        }
    }

    /// Cleans up each destination, and dispatches [`CleanupWasSuccessful`] or
    /// [`CleanupHasFailed`] for it.
    ///
    /// # Errors
    ///
    /// Stops at the first destination that fails, with its error.
    pub async fn run(&self) -> laravel::Result<()> {
        for destination in &self.backup_destinations {
            if let Err(error) = self.clean(destination).await {
                backup_logger().error(format!("Cleanup failed because: {error}."));

                CleanupHasFailed {
                    exception: error.clone(),
                    disk_name: Some(destination.disk_name().to_owned()),
                    backup_name: Some(destination.backup_name()),
                }
                .dispatch()
                .await?;

                return Err(error);
            }
        }

        Ok(())
    }

    async fn clean(&self, destination: &BackupDestination) -> laravel::Result<()> {
        if !destination.is_reachable().await {
            return Err(laravel::Error::msg(format!(
                "Could not connect to disk {} because: {}",
                destination.disk_name(),
                destination.connection_error_message()
            )));
        }

        backup_logger().info(format!(
            "Cleaning backups of {} on disk {}...",
            destination.backup_name(),
            destination.disk_name()
        ));

        let backups = destination.backups().await?;
        self.config
            .cleanup
            .strategy
            .delete_old_backups(backups, destination, &self.config)
            .await?;

        CleanupWasSuccessful {
            disk_name: destination.disk_name().to_owned(),
            backup_name: destination.backup_name(),
        }
        .dispatch()
        .await?;

        let used_storage = destination.fresh().used_storage().await?;
        backup_logger().info(format!(
            "Used storage after cleanup: {}.",
            Format::human_readable_size(used_storage as f64)
        ));

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use laravel::time::ZonedDateTime;

    use super::sub_months_with_overflow;

    #[test]
    fn months_overflow_like_carbon() {
        let date: ZonedDateTime = "2016-03-31T12:00:00+00:00[UTC]".parse().unwrap();
        assert_eq!(
            sub_months_with_overflow(&date, 1).to_string(),
            "2016-03-02T12:00:00+00:00[UTC]"
        );

        let date: ZonedDateTime = "2016-05-15T00:00:00+00:00[UTC]".parse().unwrap();
        assert_eq!(
            sub_months_with_overflow(&date, 4).to_string(),
            "2016-01-15T00:00:00+00:00[UTC]"
        );
        assert_eq!(
            sub_months_with_overflow(&date, 24).to_string(),
            "2014-05-15T00:00:00+00:00[UTC]"
        );
    }
}
