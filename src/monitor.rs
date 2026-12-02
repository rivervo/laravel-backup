//! `Spatie\Backup\Tasks\Monitor`: the health of the backups.

use std::fmt;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use laravel::time::Dates;

use crate::config::MonitoredBackupConfig;
use crate::destination::BackupDestination;
use crate::errors::InvalidHealthCheck;
use crate::events::FailureMessage;
use crate::format::Format;

/// A check of the backups on one destination: `HealthCheck`.
///
/// Fail with [`fail`], [`fail_if`], or [`fail_unless`], which return an [`InvalidHealthCheck`].
/// Any other error counts as an unexpected failure.
///
/// ```ignore
/// use futures_util::future::BoxFuture;
/// use laravel_backup::{BackupDestination, HealthCheck, fail_if};
///
/// #[derive(Debug)]
/// struct AtLeastTwoBackups;
///
/// impl HealthCheck for AtLeastTwoBackups {
///     fn check_health<'a>(&'a self, destination: &'a BackupDestination) -> BoxFuture<'a, laravel::Result<()>> {
///         Box::pin(async move {
///             let count = destination.backups().await?.len();
///
///             fail_if(count < 2, format!("Only {count} backups were found."))
///         })
///     }
/// }
/// ```
pub trait HealthCheck: fmt::Debug + Send + Sync + 'static {
    /// Checks the backups on `destination`.
    fn check_health<'a>(&'a self, destination: &'a BackupDestination) -> BoxFuture<'a, laravel::Result<()>>;

    /// The check's name: its type's name in title case, as `Str::title(class_basename($this))`
    /// gives, such as `Maximumageindays`.
    fn name(&self) -> String {
        let full = std::any::type_name::<Self>();
        let base = full.split('<').next().unwrap_or(full);
        let base = base.rsplit("::").next().unwrap_or(base);

        title(base)
    }
}

/// `Str::title`: lowercases the text and capitalizes the first letter of each word.
pub(crate) fn title(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut start_of_word = true;

    for c in text.chars() {
        if start_of_word {
            result.extend(c.to_uppercase());
        } else {
            result.extend(c.to_lowercase());
        }
        start_of_word = c.is_whitespace() || c == '-' || c == '_';
    }

    result
}

/// Fails a health check: `HealthCheck::fail`.
///
/// # Errors
///
/// Always fails with [`InvalidHealthCheck`].
pub fn fail(message: impl Into<String>) -> laravel::Result<()> {
    Err(InvalidHealthCheck::because(message).into())
}

/// Fails a health check when `condition` holds: `HealthCheck::failIf`.
///
/// # Errors
///
/// Fails with [`InvalidHealthCheck`] when `condition` is `true`.
pub fn fail_if(condition: bool, message: impl Into<String>) -> laravel::Result<()> {
    if condition { fail(message) } else { Ok(()) }
}

/// Fails a health check unless `condition` holds: `HealthCheck::failUnless`.
///
/// # Errors
///
/// Fails with [`InvalidHealthCheck`] when `condition` is `false`.
pub fn fail_unless(condition: bool, message: impl Into<String>) -> laravel::Result<()> {
    fail_if(!condition, message)
}

/// The destination can be reached. Every destination is checked with it first.
#[derive(Debug, Clone, Copy, Default)]
pub struct IsReachable;

impl HealthCheck for IsReachable {
    fn check_health<'a>(&'a self, destination: &'a BackupDestination) -> BoxFuture<'a, laravel::Result<()>> {
        Box::pin(async move {
            let reachable = destination.is_reachable().await;

            fail_unless(
                reachable,
                format!(
                    "The backup destination cannot be reached. {}",
                    destination.connection_error_message()
                ),
            )
        })
    }
}

/// The newest backup is at most this many days old: `MaximumAgeInDays`.
#[derive(Debug, Clone, Copy)]
pub struct MaximumAgeInDays {
    days: f64,
}

impl MaximumAgeInDays {
    /// The check, with a maximum age in days; fractions of a day are allowed.
    pub fn new(days: f64) -> Self {
        Self { days }
    }
}

impl Default for MaximumAgeInDays {
    fn default() -> Self {
        Self::new(1.0)
    }
}

impl HealthCheck for MaximumAgeInDays {
    fn check_health<'a>(&'a self, destination: &'a BackupDestination) -> BoxFuture<'a, laravel::Result<()>> {
        Box::pin(async move {
            let backups = destination.backups().await?;

            fail_if(backups.is_empty(), "There are no backups of this application at all.")?;

            let Some(newest) = backups.newest() else {
                return Ok(());
            };
            let date = newest.date().await?;
            let seconds = (self.days * 86_400.0).round() as i64;
            let limit = laravel::now().timestamp() - laravel::time::SignedDuration::from_secs(seconds);

            fail_if(
                date <= limit,
                format!(
                    "The latest backup made on {} is considered too old.",
                    date.format("%Y/%m/%d %I:%M:%S")
                ),
            )
        })
    }
}

/// The backups use at most this many megabytes: `MaximumStorageInMegabytes`.
#[derive(Debug, Clone, Copy)]
pub struct MaximumStorageInMegabytes {
    maximum_size_in_megabytes: u64,
}

impl MaximumStorageInMegabytes {
    /// The check, with a maximum size in megabytes.
    pub fn new(maximum_size_in_megabytes: u64) -> Self {
        Self {
            maximum_size_in_megabytes,
        }
    }
}

impl Default for MaximumStorageInMegabytes {
    fn default() -> Self {
        Self::new(5000)
    }
}

impl HealthCheck for MaximumStorageInMegabytes {
    fn check_health<'a>(&'a self, destination: &'a BackupDestination) -> BoxFuture<'a, laravel::Result<()>> {
        Box::pin(async move {
            let usage = destination.used_storage().await?;
            let limit = self.maximum_size_in_megabytes.saturating_mul(1024 * 1024);

            fail_if(
                usage > limit,
                format!(
                    "The backups are using too much storage. Current usage is {} which is higher than the allowed limit of {}.",
                    Format::human_readable_size(usage as f64),
                    Format::human_readable_size(limit as f64)
                ),
            )
        })
    }
}

/// A failed health check: `HealthCheckFailure`.
#[derive(Debug, Clone)]
pub struct HealthCheckFailure {
    health_check: Arc<dyn HealthCheck>,
    exception: laravel::Error,
}

impl HealthCheckFailure {
    /// The check that failed.
    pub fn health_check(&self) -> &Arc<dyn HealthCheck> {
        &self.health_check
    }

    /// Why it failed.
    pub fn exception(&self) -> &laravel::Error {
        &self.exception
    }

    /// Whether it failed with another error than [`InvalidHealthCheck`].
    pub fn was_unexpected(&self) -> bool {
        !self.exception.is::<InvalidHealthCheck>()
    }
}

/// The health of the backups on one destination: `BackupDestinationStatus`.
#[derive(Debug)]
pub struct BackupDestinationStatus {
    backup_destination: BackupDestination,
    health_checks: Vec<Arc<dyn HealthCheck>>,
    health_check_failures: Vec<HealthCheckFailure>,
}

impl BackupDestinationStatus {
    /// The status of `destination`, with these checks after [`IsReachable`].
    pub fn new(backup_destination: BackupDestination, health_checks: Vec<Arc<dyn HealthCheck>>) -> Self {
        Self {
            backup_destination,
            health_checks,
            health_check_failures: Vec::new(),
        }
    }

    /// The destination.
    pub fn backup_destination(&self) -> &BackupDestination {
        &self.backup_destination
    }

    /// Runs one check.
    pub async fn check(&self, check: &Arc<dyn HealthCheck>) -> Option<HealthCheckFailure> {
        match check.check_health(&self.backup_destination).await {
            Ok(()) => None,
            Err(exception) => Some(HealthCheckFailure {
                health_check: Arc::clone(check),
                exception,
            }),
        }
    }

    /// [`IsReachable`], then the configured checks.
    pub fn health_checks(&self) -> Vec<Arc<dyn HealthCheck>> {
        let mut checks: Vec<Arc<dyn HealthCheck>> = vec![Arc::new(IsReachable)];
        checks.extend(self.health_checks.iter().cloned());
        checks
    }

    /// The failures of the last [`is_healthy`](Self::is_healthy).
    pub fn health_check_failures(&self) -> &[HealthCheckFailure] {
        &self.health_check_failures
    }

    /// The first failure of the last [`is_healthy`](Self::is_healthy).
    pub fn health_check_failure(&self) -> Option<&HealthCheckFailure> {
        self.health_check_failures.first()
    }

    /// Runs every check, and returns whether none failed. When the destination can't be reached,
    /// the other checks are skipped.
    pub async fn is_healthy(&mut self) -> bool {
        self.health_check_failures.clear();

        for (index, check) in self.health_checks().iter().enumerate() {
            if let Some(failure) = self.check(check).await {
                self.health_check_failures.push(failure);

                if index == 0 {
                    break;
                }
            }
        }

        self.health_check_failures.is_empty()
    }

    /// Each failure's check name and message.
    pub fn failure_messages(&self) -> Vec<FailureMessage> {
        self.health_check_failures
            .iter()
            .map(|failure| FailureMessage {
                check: failure.health_check.name(),
                message: failure.exception.to_string(),
            })
            .collect()
    }
}

/// `BackupDestinationStatusFactory`.
pub struct BackupDestinationStatusFactory;

impl BackupDestinationStatusFactory {
    /// A status for each disk of each monitored backup, sorted by backup name and disk name.
    pub fn create_for_monitor_config(monitor_backups: &[MonitoredBackupConfig]) -> Vec<BackupDestinationStatus> {
        let mut statuses: Vec<BackupDestinationStatus> = monitor_backups
            .iter()
            .flat_map(Self::create_for_single_monitor)
            .collect();

        statuses.sort_by_key(|status| {
            format!(
                "{}-{}",
                status.backup_destination.backup_name(),
                status.backup_destination.disk_name()
            )
        });

        statuses
    }

    /// A status for each disk of one monitored backup.
    pub fn create_for_single_monitor(monitor: &MonitoredBackupConfig) -> Vec<BackupDestinationStatus> {
        monitor
            .disks
            .iter()
            .map(|disk| {
                BackupDestinationStatus::new(
                    BackupDestination::create(disk, &monitor.name),
                    monitor.health_checks.clone(),
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{HealthCheck, IsReachable, MaximumAgeInDays, MaximumStorageInMegabytes, title};

    #[test]
    fn names_are_title_cased_class_names() {
        assert_eq!(MaximumAgeInDays::new(1.0).name(), "Maximumageindays");
        assert_eq!(MaximumStorageInMegabytes::new(1).name(), "Maximumstorageinmegabytes");
        assert_eq!(IsReachable.name(), "Isreachable");
        assert_eq!(title("hello world"), "Hello World");
    }
}
