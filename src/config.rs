//! The package's configuration: `config/backup.php` and the `Spatie\Backup\Config` classes of the
//! PHP package.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use laravel::config::Env;

use crate::cleanup::{CleanupStrategy, DefaultStrategy};
use crate::dumper::Compressor;
use crate::errors::InvalidConfig;
use crate::monitor::{HealthCheck, MaximumAgeInDays, MaximumStorageInMegabytes};

/// The backup configuration: `config/backup.php`.
///
/// The provider reads it from the environment like the PHP config file does (`APP_NAME`,
/// `DB_CONNECTION`, `BACKUP_ARCHIVE_PASSWORD`, `MAIL_FROM_ADDRESS`, and `MAIL_FROM_NAME`). Change
/// anything else in your application's `with_config` callback:
///
/// ```ignore
/// use laravel_backup::Config;
///
/// Application::configure()
///     .with_config(|config, _| {
///         let backup = config.section_mut::<laravel_backup::Config>();
///
///         backup.backup.destination.disks = vec!["local".into(), "s3".into()];
///         backup.notifications.mail.to = vec!["ops@example.com".into()];
///     })
/// ```
#[derive(Debug, Clone)]
pub struct Config {
    /// `backup`: what to back up and where to.
    pub backup: BackupConfig,
    /// `notifications`: when and how to notify.
    pub notifications: NotificationsConfig,
    /// `log_channel`: where the backup activity messages are logged.
    pub log_channel: LogChannel,
    /// `monitor_backups`: the backups that `backup:monitor` and `backup:list` check.
    pub monitor_backups: Vec<MonitoredBackupConfig>,
    /// `cleanup`: how `backup:clean` removes old backups.
    pub cleanup: CleanupConfig,
}

impl Config {
    /// Reads the configuration like `config/backup.php` does.
    pub fn from_env(env: &Env) -> Self {
        let app_name = env
            .get::<String>("APP_NAME")
            .unwrap_or_else(|| "laravel-backup".to_owned());

        Self {
            backup: BackupConfig {
                name: app_name.clone(),
                source: SourceConfig {
                    files: SourceFilesConfig::default(),
                    databases: vec![
                        env.get::<String>("DB_CONNECTION")
                            .unwrap_or_else(|| "postgres".to_owned()),
                    ],
                    dump: BTreeMap::new(),
                },
                database_dump_compressor: None,
                database_dump_file_timestamp_format: None,
                database_dump_filename_base: DumpFilenameBase::Database,
                database_dump_file_extension: String::new(),
                destination: DestinationConfig::default(),
                temporary_directory: None,
                password: env
                    .get::<String>("BACKUP_ARCHIVE_PASSWORD")
                    .filter(|password| !password.is_empty()),
                encryption: Encryption::Default,
                verify_backup: false,
                tries: 1,
                retry_delay: 0,
            },
            notifications: NotificationsConfig {
                notifications: NotificationChannels::default(),
                mail: NotificationMailConfig {
                    to: vec!["your@example.com".to_owned()],
                    from: NotificationMailSenderConfig {
                        address: Some(
                            env.get::<String>("MAIL_FROM_ADDRESS")
                                .unwrap_or_else(|| "hello@example.com".to_owned()),
                        ),
                        name: Some(
                            env.get::<String>("MAIL_FROM_NAME")
                                .unwrap_or_else(|| "Example".to_owned()),
                        ),
                    },
                },
                slack: NotificationSlackConfig::default(),
                discord: NotificationDiscordConfig::default(),
                webhook: NotificationWebhookConfig::default(),
            },
            log_channel: LogChannel::Default,
            monitor_backups: vec![MonitoredBackupConfig {
                name: app_name,
                disks: vec!["local".to_owned()],
                health_checks: vec![
                    Arc::new(MaximumAgeInDays::new(1.0)),
                    Arc::new(MaximumStorageInMegabytes::new(5000)),
                ],
            }],
            cleanup: CleanupConfig::default(),
        }
    }

    /// Checks the values that the PHP package's config classes check when they're built: the
    /// tries, the compression level, and the mail addresses.
    ///
    /// # Errors
    ///
    /// Fails with [`InvalidConfig`] and the PHP package's message.
    pub fn validate(&self) -> Result<(), InvalidConfig> {
        if self.backup.tries < 1 {
            return Err(InvalidConfig::integer_must_be_positive("tries"));
        }

        if self.backup.destination.compression_level > 9 {
            return Err(InvalidConfig::integer_must_be_between("compression_level", 0, 9));
        }

        for email in &self.notifications.mail.to {
            if !valid_email(email) {
                return Err(InvalidConfig::invalid_email(email));
            }
        }

        let from = self.notifications.mail.from.address.clone().or_else(|| {
            let address = laravel::config().mail.from.email().to_owned();
            Some(address).filter(|address| !address.is_empty())
        });

        match from {
            None => return Err(InvalidConfig::missing_sender()),
            Some(address) if !address.is_empty() && !valid_email(&address) => {
                return Err(InvalidConfig::invalid_email(&address));
            }
            Some(_) => {}
        }

        if self.cleanup.tries < 1 {
            return Err(InvalidConfig::integer_must_be_positive("cleanup tries"));
        }

        Ok(())
    }
}

/// `backup`: what to back up and where to.
#[derive(Debug, Clone)]
pub struct BackupConfig {
    /// The name of this application. You can use this name to monitor the backups. The backups
    /// are stored in a directory with this name on each disk. `APP_NAME`, or `laravel-backup`.
    pub name: String,
    /// `source`: the files and databases to back up.
    pub source: SourceConfig,
    /// The database dump can be compressed to decrease disk space usage, with
    /// [`GzipCompressor`](crate::GzipCompressor), [`Bzip2Compressor`](crate::Bzip2Compressor),
    /// or your own [`Compressor`]. `None` for no compression.
    pub database_dump_compressor: Option<Arc<dyn Compressor>>,
    /// If set, the dump file name contains a timestamp in this `strftime` format, such as
    /// `%Y-%m-%d-%H-%M-%S`.
    pub database_dump_file_timestamp_format: Option<String>,
    /// Whether the dump file name contains the database name or the connection name.
    pub database_dump_filename_base: DumpFilenameBase,
    /// The extension of the dump files, without a leading dot. When empty, `.archive` for MongoDB
    /// and `.sql` for every other database.
    pub database_dump_file_extension: String,
    /// `destination`: the zip and the disks it's copied to.
    pub destination: DestinationConfig,
    /// The directory where the temporary files are stored. `None` means `storage/app/backup-temp`.
    pub temporary_directory: Option<PathBuf>,
    /// The password the zip is encrypted with. `None` disables encryption.
    /// `BACKUP_ARCHIVE_PASSWORD`; an empty value counts as `None`.
    pub password: Option<String>,
    /// The encryption algorithm of the zip.
    pub encryption: Encryption,
    /// After creating the zip, verify it can be opened and contains the expected files.
    pub verify_backup: bool,
    /// The number of attempts, in case the backup command encounters an error. At least `1`.
    pub tries: u32,
    /// The number of seconds to wait before attempting a new backup if the previous try failed.
    pub retry_delay: u64,
}

/// `backup.source`.
#[derive(Debug, Clone)]
pub struct SourceConfig {
    /// `source.files`: the files and directories to back up.
    pub files: SourceFilesConfig,
    /// The names of the database connections to back up. `DB_CONNECTION`, or `postgres`, the
    /// framework's default connection name.
    pub databases: Vec<String>,
    /// The `dump` settings of a connection, keyed by connection name: the `dump` key of a
    /// connection in the PHP application's `config/database.php`.
    pub dump: BTreeMap<String, DumpConfig>,
}

/// `backup.source.files`.
#[derive(Debug, Clone, Default)]
pub struct SourceFilesConfig {
    /// The directories and files that will be included in the backup. `None` means the
    /// application's base path.
    pub include: Option<Vec<PathBuf>>,
    /// These directories and files will be excluded from the backup. Directories used by the
    /// backup process are excluded automatically. A path may contain `*` wildcards. `None` means
    /// `vendor`, `node_modules`, and `storage/framework` in the base path, as in the PHP package, plus
    /// `target` (Cargo's build output — the Rust counterpart of `vendor`).
    pub exclude: Option<Vec<PathBuf>>,
    /// Determines if symlinks should be followed.
    pub follow_links: bool,
    /// Determines if it should skip directories it can't read.
    pub ignore_unreadable_directories: bool,
    /// The paths in the zip are made relative to this directory. `None` keeps the complete
    /// absolute path.
    pub relative_path: Option<PathBuf>,
}

impl SourceFilesConfig {
    /// The included paths, with the default resolved against the application's base path.
    pub fn include_paths(&self) -> Vec<PathBuf> {
        self.include
            .clone()
            .unwrap_or_else(|| vec![laravel::config().app.base_path.clone()])
    }

    /// The excluded paths, with the default resolved against the application's base path.
    pub fn exclude_paths(&self) -> Vec<PathBuf> {
        self.exclude.clone().unwrap_or_else(|| {
            let app = &laravel::config().app;
            vec![
                app.base_path.join("vendor"),
                app.base_path.join("node_modules"),
                app.base_path.join("target"),
                app.storage_path("framework"),
            ]
        })
    }
}

/// The base of the dump file name: `DumpFilenameBase`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DumpFilenameBase {
    /// The dump file name contains the database name. `database`.
    Database,
    /// The dump file name contains the connection name. `connection`.
    Connection,
}

/// `backup.destination`.
#[derive(Debug, Clone)]
pub struct DestinationConfig {
    /// The compression algorithm of the zip's entries.
    pub compression_method: CompressionMethod,
    /// The compression level, from 0 to 9. `0` uses the algorithm's default level.
    pub compression_level: u8,
    /// The prefix of the zip's file name.
    pub filename_prefix: String,
    /// The disks the backups are stored on.
    pub disks: Vec<String>,
    /// Whether a backup continues to the other disks when copying to one disk fails, instead of
    /// failing completely.
    pub continue_on_failure: bool,
}

impl Default for DestinationConfig {
    fn default() -> Self {
        Self {
            compression_method: CompressionMethod::Default,
            compression_level: 9,
            filename_prefix: String::new(),
            disks: vec!["local".to_owned()],
            continue_on_failure: false,
        }
    }
}

/// How the zip's entries are compressed: PHP's `ZipArchive::CM_*` constants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressionMethod {
    /// `ZipArchive::CM_DEFAULT`: deflate.
    Default,
    /// `ZipArchive::CM_STORE`: no compression at all.
    Store,
    /// `ZipArchive::CM_DEFLATE`.
    Deflate,
    /// `ZipArchive::CM_BZIP2`.
    Bzip2,
    /// `ZipArchive::CM_XZ`.
    Xz,
    /// `ZipArchive::CM_ZSTD`.
    Zstd,
}

/// How the zip is encrypted when a password is set: `Encryption`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encryption {
    /// `none`: no encryption.
    None,
    /// `default`: AES-256.
    Default,
    /// `aes128`.
    Aes128,
    /// `aes192`.
    Aes192,
    /// `aes256`.
    Aes256,
}

impl Encryption {
    /// `Encryption::algorithm()`: the AES mode, or `None` for no encryption.
    pub fn algorithm(self) -> Option<zip::AesMode> {
        match self {
            Self::None => None,
            Self::Default | Self::Aes256 => Some(zip::AesMode::Aes256),
            Self::Aes128 => Some(zip::AesMode::Aes128),
            Self::Aes192 => Some(zip::AesMode::Aes192),
        }
    }

    /// `Encryption::shouldEncrypt()`.
    pub fn should_encrypt(self) -> bool {
        self.algorithm().is_some()
    }
}

/// The `dump` settings of a database connection: the methods of spatie/db-dumper that the PHP
/// package calls for the keys of a connection's `dump` array.
///
/// `None` and `false` leave the dumper's own default.
#[derive(Debug, Clone, Default)]
pub struct DumpConfig {
    /// `setDumpBinaryPath`: the directory of `mysqldump`, `pg_dump`, `sqlite3`, and the others.
    pub dump_binary_path: Option<String>,
    /// `setTimeout`: seconds before the dump is stopped. `0` or `None` for no limit.
    pub timeout: Option<u64>,
    /// `setDatabaseUrl`: reads the host, port, database, user, and password from a URL.
    pub database_url: Option<String>,
    /// `setDbName`.
    pub db_name: Option<String>,
    /// `setUserName`.
    pub user_name: Option<String>,
    /// `setPassword`.
    pub password: Option<String>,
    /// `setHost`.
    pub host: Option<String>,
    /// `setPort`.
    pub port: Option<u16>,
    /// `setSocket`.
    pub socket: Option<String>,
    /// `includeTables`: dump only these tables.
    pub include_tables: Vec<String>,
    /// `excludeTables`: leave these tables out of the dump.
    pub exclude_tables: Vec<String>,
    /// `addExtraOption`: options passed to the dump binary.
    pub add_extra_option: Vec<String>,
    /// `addExtraOptionAfterDbName`: options passed after the database name.
    pub add_extra_option_after_db_name: Vec<String>,
    /// `doNotCreateTables`.
    pub do_not_create_tables: bool,
    /// `doNotDumpData`.
    pub do_not_dump_data: bool,
    /// MySQL and MariaDB: `skip_ssl`.
    pub skip_ssl: bool,
    /// MySQL and MariaDB: `setSslFlag`, one of `skip-ssl`, `ssl-mode=DISABLED`, and
    /// `ssl-mode=PREFERRED`.
    pub ssl_flag: Option<String>,
    /// MySQL and MariaDB: `skipComments` (`true`) or `doNotSkipComments` (`false`).
    pub skip_comments: Option<bool>,
    /// MySQL and MariaDB: `useExtendedInserts` or `doNotUseExtendedInserts`.
    pub use_extended_inserts: Option<bool>,
    /// MySQL and MariaDB: `useSingleTransaction` or `doNotUseSingleTransaction`.
    pub use_single_transaction: Option<bool>,
    /// MySQL and MariaDB: `skipLockTables` or `doNotSkipLockTables`.
    pub skip_lock_tables: Option<bool>,
    /// MySQL and MariaDB: `doNotUseColumnStatistics`.
    pub do_not_use_column_statistics: bool,
    /// MySQL and MariaDB: `useQuick` or `doNotUseQuick`.
    pub use_quick: Option<bool>,
    /// MySQL and MariaDB: `setDefaultCharacterSet`. Defaults to the URL's `charset`.
    pub default_character_set: Option<String>,
    /// MySQL and MariaDB: `mysql_gtid_purged`, the `--set-gtid-purged` value. `AUTO` by default.
    pub mysql_gtid_purged: Option<String>,
    /// MySQL and MariaDB: `skipAutoIncrement` or `doNotSkipAutoIncrement`.
    pub skip_auto_increment: Option<bool>,
    /// MySQL and MariaDB: `includeRoutines`.
    pub include_routines: bool,
    /// MySQL and MariaDB: `excludeTablesData`.
    pub exclude_tables_data: Vec<String>,
    /// MySQL and MariaDB: `useAppendMode`.
    pub use_append_mode: bool,
    /// MariaDB: `withoutSandboxMode`.
    pub without_sandbox_mode: bool,
    /// PostgreSQL: `useInserts`.
    pub use_inserts: bool,
    /// MongoDB: `setCollection`.
    pub collection: Option<String>,
    /// MongoDB: `mongodb_user_auth`, the authentication database.
    pub mongodb_user_auth: Option<String>,
}

/// `notifications`.
#[derive(Debug, Clone)]
pub struct NotificationsConfig {
    /// `notifications.notifications`: the channels of each notification.
    pub notifications: NotificationChannels,
    /// `notifications.mail`.
    pub mail: NotificationMailConfig,
    /// `notifications.slack`.
    pub slack: NotificationSlackConfig,
    /// `notifications.discord`.
    pub discord: NotificationDiscordConfig,
    /// `notifications.webhook`: a generic webhook channel that POSTs JSON to a URL. Useful for
    /// Mattermost, Microsoft Teams, or custom integrations.
    pub webhook: NotificationWebhookConfig,
}

/// The channels each notification is sent on. Every notification goes to [`Channel::Mail`] by
/// default.
#[derive(Debug, Clone)]
pub struct NotificationChannels {
    /// `BackupHasFailedNotification`.
    pub backup_has_failed: Vec<Channel>,
    /// `UnhealthyBackupWasFoundNotification`.
    pub unhealthy_backup_was_found: Vec<Channel>,
    /// `CleanupHasFailedNotification`.
    pub cleanup_has_failed: Vec<Channel>,
    /// `BackupWasSuccessfulNotification`.
    pub backup_was_successful: Vec<Channel>,
    /// `HealthyBackupWasFoundNotification`.
    pub healthy_backup_was_found: Vec<Channel>,
    /// `CleanupWasSuccessfulNotification`.
    pub cleanup_was_successful: Vec<Channel>,
}

impl Default for NotificationChannels {
    fn default() -> Self {
        Self {
            backup_has_failed: vec![Channel::Mail],
            unhealthy_backup_was_found: vec![Channel::Mail],
            cleanup_has_failed: vec![Channel::Mail],
            backup_was_successful: vec![Channel::Mail],
            healthy_backup_was_found: vec![Channel::Mail],
            cleanup_was_successful: vec![Channel::Mail],
        }
    }
}

/// A notification channel: `'mail'`, `'slack'`, `'discord'`, or `'webhook'`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    /// `mail`.
    Mail,
    /// `slack`.
    Slack,
    /// `discord`.
    Discord,
    /// `webhook`.
    Webhook,
}

/// `notifications.mail`.
#[derive(Debug, Clone)]
pub struct NotificationMailConfig {
    /// The addresses the mail goes to.
    pub to: Vec<String>,
    /// The sender.
    pub from: NotificationMailSenderConfig,
}

/// `notifications.mail.from`.
#[derive(Debug, Clone)]
pub struct NotificationMailSenderConfig {
    /// `MAIL_FROM_ADDRESS`, or `hello@example.com`. `None` falls back to the application's
    /// `mail.from` address.
    pub address: Option<String>,
    /// `MAIL_FROM_NAME`, or `Example`. `None` falls back to the application's `mail.from` name.
    pub name: Option<String>,
}

/// `notifications.slack`: Slack messages go to an incoming webhook.
#[derive(Debug, Clone, Default)]
pub struct NotificationSlackConfig {
    /// The incoming webhook's URL. Empty skips Slack.
    pub webhook_url: String,
    /// If this is `None` the default channel of the webhook is used.
    pub channel: Option<String>,
    /// The sender's name.
    pub username: Option<String>,
    /// The sender's icon, an emoji such as `:ghost:` or an image URL.
    pub icon: Option<String>,
}

/// `notifications.discord`.
#[derive(Debug, Clone, Default)]
pub struct NotificationDiscordConfig {
    /// The Discord webhook's URL.
    pub webhook_url: String,
    /// If this is empty, the name field on the webhook is used.
    pub username: String,
    /// If this is empty, the avatar on the webhook is used.
    pub avatar_url: String,
}

/// `notifications.webhook`.
#[derive(Debug, Clone, Default)]
pub struct NotificationWebhookConfig {
    /// The URL the JSON is posted to. Empty skips the channel.
    pub url: String,
}

/// `log_channel`: where the backup activity messages go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LogChannel {
    /// `null`: the application's log, through `tracing` with the `laravel_backup` target.
    #[default]
    Default,
    /// `false`: backup logging is disabled entirely. Commands still print the messages.
    Disabled,
}

/// One entry of `monitor_backups`.
#[derive(Debug, Clone)]
pub struct MonitoredBackupConfig {
    /// The backup's name, the directory on each disk.
    pub name: String,
    /// The disks the backup is stored on.
    pub disks: Vec<String>,
    /// The health checks, as `health_checks`.
    pub health_checks: Vec<Arc<dyn HealthCheck>>,
}

/// `cleanup`.
#[derive(Clone)]
pub struct CleanupConfig {
    /// The strategy that is used to clean up old backups: `DefaultStrategy` by default.
    pub strategy: Arc<dyn CleanupStrategy>,
    /// `default_strategy`.
    pub default_strategy: StrategyConfig,
    /// The number of attempts, in case the cleanup command encounters an error. At least `1`.
    pub tries: u32,
    /// The number of seconds to wait before attempting a new cleanup if the previous try failed.
    pub retry_delay: u64,
}

impl fmt::Debug for CleanupConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CleanupConfig")
            .field("strategy", &self.strategy.name())
            .field("default_strategy", &self.default_strategy)
            .field("tries", &self.tries)
            .field("retry_delay", &self.retry_delay)
            .finish()
    }
}

impl Default for CleanupConfig {
    fn default() -> Self {
        Self {
            strategy: Arc::new(DefaultStrategy),
            default_strategy: StrategyConfig::default(),
            tries: 1,
            retry_delay: 0,
        }
    }
}

/// `cleanup.default_strategy`.
#[derive(Debug, Clone)]
pub struct StrategyConfig {
    /// The number of days for which backups must be kept.
    pub keep_all_backups_for_days: i64,
    /// After the `keep_all_backups_for_days` period is over, the most recent backup of that day
    /// is kept. Older backups within the same day are removed.
    pub keep_daily_backups_for_days: i64,
    /// After the `keep_daily_backups_for_days` period is over, the most recent backup of that
    /// week is kept. Older backups within the same week are removed.
    pub keep_weekly_backups_for_weeks: i64,
    /// After the `keep_weekly_backups_for_weeks` period is over, the most recent backup of that
    /// month is kept. Older backups within the same month are removed.
    pub keep_monthly_backups_for_months: i64,
    /// After the `keep_monthly_backups_for_months` period is over, the most recent backup of that
    /// year is kept. Older backups within the same year are removed.
    pub keep_yearly_backups_for_years: i64,
    /// After cleaning up the backups, remove the oldest backup until this amount of megabytes
    /// has been reached. `None` for unlimited size.
    pub delete_oldest_backups_when_using_more_megabytes_than: Option<u64>,
}

impl Default for StrategyConfig {
    fn default() -> Self {
        Self {
            keep_all_backups_for_days: 7,
            keep_daily_backups_for_days: 16,
            keep_weekly_backups_for_weeks: 8,
            keep_monthly_backups_for_months: 4,
            keep_yearly_backups_for_years: 2,
            delete_oldest_backups_when_using_more_megabytes_than: Some(5000),
        }
    }
}

/// Alternate backup configurations that `--config=<name>` selects: the PHP package reads
/// `config('<name>')`.
///
/// ```ignore
/// use laravel_backup::{AlternateConfigs, Config};
///
/// Application::configure()
///     .with_config(|config, env| {
///         let mut database_only = Config::from_env(env);
///         database_only.backup.source.files.include = Some(Vec::new());
///
///         config
///             .section_mut::<AlternateConfigs>()
///             .configs
///             .insert("backup_database".into(), database_only);
///     })
/// ```
#[derive(Debug, Clone, Default)]
pub struct AlternateConfigs {
    /// The configurations, by name.
    pub configs: BTreeMap<String, Config>,
}

/// `filter_var($email, FILTER_VALIDATE_EMAIL)`, approximately: a local part of RFC 5322 atoms
/// and a domain of at least two labels.
pub(crate) fn valid_email(email: &str) -> bool {
    let Some((local, domain)) = email.rsplit_once('@') else {
        return false;
    };

    if local.is_empty() || local.len() > 64 || email.len() > 254 {
        return false;
    }

    let atom = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+/=?^_`{|}~-".contains(c);
    if local.starts_with('.') || local.ends_with('.') || local.contains("..") {
        return false;
    }
    if !local.chars().all(|c| atom(c) || c == '.') {
        return false;
    }

    let labels: Vec<&str> = domain.split('.').collect();
    labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

#[cfg(test)]
mod tests {
    use super::valid_email;

    #[test]
    fn it_validates_emails_like_filter_var() {
        assert!(valid_email("your@example.com"));
        assert!(valid_email("first.last+tag@sub.example.co"));
        assert!(!valid_email("not-an-email"));
        assert!(!valid_email("a@localhost"));
        assert!(!valid_email("a..b@example.com"));
        assert!(!valid_email("@example.com"));
    }
}
