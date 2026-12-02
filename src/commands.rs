//! The package's console commands: `backup:run`, `backup:clean`, `backup:list`, and
//! `backup:monitor`.

use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use laravel::console::{Console, Signal, command};
use laravel::time::ToSpan;
use tokio::sync::{Notify, mpsc};

use crate::cleanup::CleanupJob;
use crate::config::{AlternateConfigs, Config};
use crate::destination::{Backup, BackupDestinationFactory};
use crate::errors::{BackupFailed, InvalidCommand};
use crate::events::{BackupHasFailed, HealthyBackupWasFound, UnhealthyBackupWasFound};
use crate::format::Format;
use crate::job::BackupJobFactory;
use crate::logger::backup_logger;
use crate::monitor::{BackupDestinationStatus, BackupDestinationStatusFactory};

/// Run the backup.
#[command("backup:run")]
#[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
pub async fn backup_run(
    /// The zip's file name, instead of the current time.
    #[arg(long)]
    filename: Option<String>,
    /// A suffix for the zip's file name.
    #[arg(long)]
    filename_suffix: Option<String>,
    /// Back up only the databases.
    #[arg(long)]
    only_db: bool,
    /// Back up only the databases of these connections.
    #[arg(long)]
    db_name: Vec<String>,
    /// Back up only the files.
    #[arg(long)]
    only_files: bool,
    /// Copy the zip only to this disk.
    #[arg(long)]
    only_to_disk: Option<String>,
    /// Directories or files to exclude from backup.
    #[arg(long)]
    exclude: Vec<String>,
    /// Override the backup destination path.
    #[arg(long)]
    destination_path: Option<String>,
    /// Don't send notifications.
    #[arg(long)]
    disable_notifications: bool,
    /// The maximum number of seconds an attempt may take.
    #[arg(long)]
    timeout: Option<String>,
    /// The number of attempts.
    #[arg(long)]
    tries: Option<String>,
    /// The name of an alternate backup configuration.
    #[arg(long)]
    config: Option<String>,
    /// Don't run while another instance of the command runs; exit with this code instead.
    #[arg(long, num_args = 0..=1, default_missing_value = "0", value_name = "EXIT_CODE")]
    isolated: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let options = RunOptions {
        filename,
        filename_suffix,
        only_db,
        db_name,
        only_files,
        only_to_disk,
        exclude,
        destination_path,
        disable_notifications,
        timeout,
        tries,
        config,
    };

    let Some(lock) = isolate("backup:run", isolated.as_deref(), console).await? else {
        return Ok(isolated_exit_code(isolated.as_deref()));
    };

    let interrupted = Arc::new(Notify::new());
    let notify = Arc::clone(&interrupted);
    // Ctrl+C cleans up the temporary directory, where the terminal supports signals...
    let signals = console.trap(Signal::Interrupt, move |_| notify.notify_one()).is_ok();
    let temporary = Arc::new(Mutex::new(None));

    let result = with_console_output(
        console,
        Some((interrupted, Arc::clone(&temporary))),
        run_backup(options, signals, temporary),
    )
    .await;

    release(lock).await;

    result
}

struct RunOptions {
    filename: Option<String>,
    filename_suffix: Option<String>,
    only_db: bool,
    db_name: Vec<String>,
    only_files: bool,
    only_to_disk: Option<String>,
    exclude: Vec<String>,
    destination_path: Option<String>,
    disable_notifications: bool,
    timeout: Option<String>,
    tries: Option<String>,
    config: Option<String>,
}

type Temporary = Arc<Mutex<Option<PathBuf>>>;

async fn run_backup(options: RunOptions, signals: bool, temporary: Temporary) -> laravel::Result<u8> {
    let mut config = crate::state::config();
    let mut tries: u32 = 1;
    let mut current_try: u32 = 1;

    loop {
        backup_logger().comment(if current_try > 1 {
            format!("Attempt n°{current_try}...")
        } else {
            "Starting backup...".to_owned()
        });

        if options.disable_notifications {
            crate::state::disable_notifications();
        }

        let timeout = options
            .timeout
            .as_deref()
            .filter(|timeout| is_numeric(timeout))
            .map(php_int)
            .filter(|seconds| *seconds > 0);

        if let Some(name) = options.config.as_deref().filter(|name| !name.is_empty()) {
            config = resolve_config(name)?;
        }

        let attempt = attempt_backup(&options, &config, signals, &mut tries, &temporary);
        let result = match timeout {
            Some(seconds) => {
                match tokio::time::timeout(std::time::Duration::from_secs(seconds.unsigned_abs()), attempt).await {
                    Ok(result) => result,
                    Err(_) => {
                        return Err(laravel::Error::msg(format!(
                            "Maximum execution time of {seconds} seconds exceeded"
                        )));
                    }
                }
            }
            None => attempt.await,
        };

        let Err(error) = result else {
            backup_logger().comment("Backup completed!");

            return Ok(0);
        };

        if should_retry(tries, current_try) {
            if config.backup.retry_delay > 0 {
                laravel::task::sleep(i64::try_from(config.backup.retry_delay).unwrap_or(i64::MAX).seconds()).await;
            }

            current_try += 1;
            continue;
        }

        backup_logger().error(format!("Backup failed because: {error}."));

        laravel::report(error.clone());

        let event = match error.downcast_ref::<BackupFailed>() {
            Some(failed) => BackupHasFailed {
                exception: failed.previous.clone(),
                disk_name: failed.backup_destination.as_ref().map(|(disk, _)| disk.clone()),
                backup_name: failed.backup_destination.as_ref().map(|(_, name)| name.clone()),
            },
            None => BackupHasFailed {
                exception: error,
                disk_name: None,
                backup_name: None,
            },
        };
        event.dispatch().await?;

        return Ok(1);
    }
}

async fn attempt_backup(
    options: &RunOptions,
    config: &Arc<Config>,
    signals: bool,
    tries: &mut u32,
    temporary: &Temporary,
) -> laravel::Result<()> {
    if options.only_db && options.only_files {
        return Err(InvalidCommand::create("Cannot use `only-db` and `only-files` together").into());
    }

    let mut job = BackupJobFactory::create_from_config(config)?;

    if options.only_db {
        job.dont_backup_filesystem();
    }

    if !options.db_name.is_empty() {
        job.only_db_name(&options.db_name);
    }

    if options.only_files {
        job.dont_backup_databases();
    }

    if let Some(disk) = options.only_to_disk.as_deref().filter(|disk| !disk.is_empty()) {
        job.only_backup_to(disk)?;
    }

    if let Some(filename) = options.filename.as_deref().filter(|name| !name.is_empty()) {
        job.set_filename(filename);
    }

    if let Some(suffix) = options.filename_suffix.as_deref().filter(|suffix| !suffix.is_empty()) {
        job.append_to_filename(suffix);
    }

    if !options.exclude.is_empty() {
        job.file_selection().exclude_files_from(&options.exclude);
    }

    if let Some(path) = options.destination_path.as_deref().filter(|path| !path.is_empty()) {
        job.set_destination_path(path);
    }

    *tries = options_tries(options.tries.as_deref()).unwrap_or(config.backup.tries);

    if !signals {
        job.disable_signals();
    }

    if job.handles_signals() {
        *temporary.lock().unwrap_or_else(PoisonError::into_inner) = Some(job.temporary_directory());
    }

    let result = job.run().await;

    *temporary.lock().unwrap_or_else(PoisonError::into_inner) = None;

    Ok(result?)
}

/// Remove all backups older than specified number of days in config.
#[command("backup:clean")]
pub async fn backup_clean(
    /// Don't send notifications.
    #[arg(long)]
    disable_notifications: bool,
    /// The number of attempts.
    #[arg(long)]
    tries: Option<String>,
    /// The name of an alternate backup configuration.
    #[arg(long)]
    config: Option<String>,
    /// Don't run while another instance of the command runs; exit with this code instead.
    #[arg(long, num_args = 0..=1, default_missing_value = "0", value_name = "EXIT_CODE")]
    isolated: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(lock) = isolate("backup:clean", isolated.as_deref(), console).await? else {
        return Ok(isolated_exit_code(isolated.as_deref()));
    };

    let result = with_console_output(console, None, async move {
        let mut active = crate::state::config();
        let mut current_try: u32 = 1;

        loop {
            backup_logger().comment(if current_try > 1 {
                format!("Attempt n°{current_try}...")
            } else {
                "Starting cleanup...".to_owned()
            });

            if disable_notifications {
                crate::state::disable_notifications();
            }

            let attempts = options_tries(tries.as_deref()).unwrap_or(active.cleanup.tries);

            if let Some(name) = config.as_deref().filter(|name| !name.is_empty()) {
                active = resolve_config(name)?;
            }

            let destinations = BackupDestinationFactory::create_from_array(&active);
            let result = CleanupJob::new(destinations, (*active).clone()).run().await;

            if result.is_ok() {
                backup_logger().comment("Cleanup completed!");

                return Ok(0);
            }

            if should_retry(attempts, current_try) {
                if active.cleanup.retry_delay > 0 {
                    laravel::task::sleep(i64::try_from(active.cleanup.retry_delay).unwrap_or(i64::MAX).seconds()).await;
                }

                current_try += 1;
                continue;
            }

            return Ok(1);
        }
    })
    .await;

    release(lock).await;

    result
}

/// Display a list of all backups.
#[command("backup:list")]
pub async fn backup_list(console: &mut Console) -> laravel::Result<u8> {
    let config = crate::state::config();
    config.validate()?;

    let mut statuses = BackupDestinationStatusFactory::create_for_monitor_config(&config.monitor_backups);

    let mut rows = Vec::new();
    for status in &mut statuses {
        rows.push(convert_to_row(status).await?);
    }

    let headers = [
        "Name",
        "Disk",
        "Reachable",
        "Healthy",
        "# of backups",
        "Newest backup",
        "Used storage",
    ]
    .map(str::to_owned);
    let (headers, rows) = right_align(headers, rows, &[4, 6]);
    console.table(headers, rows);

    let failed: Vec<[String; 4]> = statuses
        .iter()
        .flat_map(|status| {
            status.health_check_failures().iter().map(|failure| {
                [
                    status.backup_destination().backup_name(),
                    status.backup_destination().disk_name().to_owned(),
                    failure.health_check().name(),
                    failure.exception().to_string(),
                ]
            })
        })
        .collect();

    if !failed.is_empty() {
        console.warn("");
        console.warn("Unhealthy backup destinations");
        console.warn("-----------------------------");
        console.table(["Name", "Disk", "Failed check", "Description"], failed);
    }

    Ok(0)
}

/// `ListCommand::convertToRow`.
async fn convert_to_row(status: &mut BackupDestinationStatus) -> laravel::Result<[String; 7]> {
    let destination = status.backup_destination();
    let is_reachable = destination.is_reachable().await;
    let name = destination.backup_name();
    let disk = destination.disk_name().to_owned();

    let healthy = status.is_healthy().await;
    let destination = status.backup_destination();

    let mut row = [
        name,
        disk,
        Format::emoji(is_reachable).to_owned(),
        Format::emoji(healthy).to_owned(),
        destination.backups().await?.len().to_string(),
        formatted_backup_date(destination.newest_backup().await?.as_deref()).await?,
        Format::human_readable_size(destination.used_storage().await? as f64),
    ];

    if !is_reachable {
        for index in [4, 5, 6] {
            row[index] = "/".to_owned();
        }
    }

    Ok(row)
}

async fn formatted_backup_date(backup: Option<&Backup>) -> laravel::Result<String> {
    match backup {
        None => Ok("No backups present".to_owned()),
        Some(backup) => Ok(Format::age_in_days(backup.date().await?)),
    }
}

/// Pads the cells of these columns on the left, as `RightAlignedTableStyle` does.
fn right_align<const N: usize>(
    mut headers: [String; N],
    mut rows: Vec<[String; N]>,
    columns: &[usize],
) -> ([String; N], Vec<[String; N]>) {
    for &column in columns {
        let width = rows
            .iter()
            .map(|row| row[column].chars().count())
            .chain(std::iter::once(headers[column].chars().count()))
            .max()
            .unwrap_or(0);

        let pad = |cell: &mut String| {
            let missing = width - cell.chars().count();
            *cell = format!("{}{cell}", " ".repeat(missing));
        };

        pad(&mut headers[column]);
        for row in &mut rows {
            pad(&mut row[column]);
        }
    }

    (headers, rows)
}

/// Monitor the health of all backups.
#[command("backup:monitor")]
pub async fn backup_monitor(
    /// Don't run while another instance of the command runs; exit with this code instead.
    #[arg(long, num_args = 0..=1, default_missing_value = "0", value_name = "EXIT_CODE")]
    isolated: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(lock) = isolate("backup:monitor", isolated.as_deref(), console).await? else {
        return Ok(isolated_exit_code(isolated.as_deref()));
    };

    let result = monitor(console).await;

    release(lock).await;

    result
}

async fn monitor(console: &mut Console) -> laravel::Result<u8> {
    let config = crate::state::config();
    config.validate()?;

    let mut has_error = false;

    let statuses = BackupDestinationStatusFactory::create_for_monitor_config(&config.monitor_backups);

    for mut status in statuses {
        let backup_name = status.backup_destination().backup_name();
        let disk_name = status.backup_destination().disk_name().to_owned();

        if status.is_healthy().await {
            console.info(format!(
                "The {backup_name} backups on the {disk_name} disk are considered healthy."
            ));

            HealthyBackupWasFound { disk_name, backup_name }.dispatch().await?;
        } else {
            has_error = true;
            console.error(format!(
                "The {backup_name} backups on the {disk_name} disk are considered unhealthy!"
            ));

            for failure in status.health_check_failures() {
                console.error(format!(
                    "  - [{}] {}",
                    failure.health_check().name(),
                    failure.exception()
                ));
            }

            UnhealthyBackupWasFound {
                disk_name,
                backup_name,
                failure_messages: status.failure_messages(),
            }
            .dispatch()
            .await?;
        }
    }

    Ok(u8::from(has_error))
}

/// Prints the backup logger's messages while `work` runs, as `BaseCommand::run` does. On Ctrl+C,
/// stops the work and removes the backup's temporary directory.
async fn with_console_output(
    console: &mut Console,
    interrupt: Option<(Arc<Notify>, Temporary)>,
    work: impl Future<Output = laravel::Result<u8>>,
) -> laravel::Result<u8> {
    crate::state::config().validate()?;

    let (sender, mut receiver) = mpsc::unbounded_channel::<(String, String)>();
    let listener = backup_logger().listen(move |level, message| {
        let _ = sender.send((level.to_owned(), message.to_owned()));
    });

    let print = |console: &mut Console, (level, message): (String, String)| match level.as_str() {
        "error" => console.error(message),
        "warning" => console.warn(message),
        _ => console.info(message),
    };

    let mut work = std::pin::pin!(work);
    let interrupted = async {
        match &interrupt {
            Some((notify, _)) => notify.notified().await,
            None => std::future::pending().await,
        }
    };
    let mut interrupted = std::pin::pin!(interrupted);

    let result = loop {
        tokio::select! {
            biased;
            Some(message) = receiver.recv() => print(console, message),
            () = &mut interrupted => {
                console.info("Cleaning up temporary directory...");
                if let Some((_, temporary)) = &interrupt
                    && let Some(directory) = temporary.lock().unwrap_or_else(PoisonError::into_inner).take()
                {
                    let _ = std::fs::remove_dir_all(directory);
                }
                break Ok(130);
            }
            result = &mut work => break result,
        }
    };

    backup_logger().forget(listener);
    while let Ok(message) = receiver.try_recv() {
        print(console, message);
    }

    result
}

/// `--isolated`: holds the command's lock while it runs, as Laravel's `Isolatable` commands do.
/// Returns `None` when another instance holds it.
async fn isolate(
    name: &str,
    isolated: Option<&str>,
    console: &mut Console,
) -> laravel::Result<Option<Option<laravel::cache::Lock>>> {
    if isolated.is_none() {
        return Ok(Some(None));
    }

    let lock = laravel::cache::lock(&format!("framework/command-{name}"), 1.hour())?;
    if lock.acquire().await? {
        return Ok(Some(Some(lock)));
    }

    console.info(format!("The [{name}] command is already running."));

    Ok(None)
}

fn isolated_exit_code(isolated: Option<&str>) -> u8 {
    isolated
        .filter(|value| is_numeric(value))
        .map(php_int)
        .and_then(|code| u8::try_from(code).ok())
        .unwrap_or(0)
}

async fn release(lock: Option<laravel::cache::Lock>) {
    if let Some(lock) = lock {
        let _ = lock.release().await;
    }
}

/// `--config=<name>`: makes the named configuration the one in use for the rest of the process.
fn resolve_config(name: &str) -> laravel::Result<Arc<Config>> {
    let config = if name == "backup" {
        laravel::config().section::<Config>().clone()
    } else {
        laravel::config()
            .get::<AlternateConfigs>()
            .and_then(|alternates| alternates.configs.get(name).cloned())
            .ok_or_else(|| laravel::Error::msg(format!("There is no backup configuration named `{name}`.")))?
    };

    config.validate()?;
    crate::state::set_active_config(config);

    Ok(crate::state::config())
}

/// `Retryable::shouldRetry`.
fn should_retry(tries: u32, current_try: u32) -> bool {
    tries > 1 && current_try < tries
}

/// `--tries`: PHP's `(int)` of a truthy option.
fn options_tries(tries: Option<&str>) -> Option<u32> {
    let tries = tries.filter(|tries| !tries.is_empty() && *tries != "0")?;

    Some(u32::try_from(php_int(tries)).unwrap_or(0))
}

/// PHP's `is_numeric`.
fn is_numeric(value: &str) -> bool {
    let value = value.trim_start();
    let value = value.trim_end();

    !value.is_empty() && value.parse::<f64>().is_ok_and(f64::is_finite)
}

/// PHP's `(int)` of a string: its leading integer, or `0`.
fn php_int(value: &str) -> i64 {
    let value = value.trim_start();
    let mut end = 0;
    for (index, c) in value.char_indices() {
        if c.is_ascii_digit() || (index == 0 && (c == '-' || c == '+')) {
            end = index + c.len_utf8();
        } else {
            break;
        }
    }

    value[..end].parse().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::{is_numeric, options_tries, php_int, should_retry};

    #[test]
    fn options_are_read_like_php() {
        assert_eq!(php_int("12abc"), 12);
        assert_eq!(php_int("abc"), 0);
        assert!(is_numeric("10"));
        assert!(!is_numeric("ten"));
        assert_eq!(options_tries(Some("3")), Some(3));
        assert_eq!(options_tries(Some("0")), None);
        assert_eq!(options_tries(None), None);
        assert!(should_retry(3, 1));
        assert!(!should_retry(3, 3));
        assert!(!should_retry(1, 1));
    }
}
