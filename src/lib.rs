//! Back up the files and databases of a Laravel Rust application to any of its disks, clean up
//! old backups, and monitor their health.
//!
//! A community port of [spatie/laravel-backup](https://github.com/spatie/laravel-backup) by
//! Rivervo, following its version 10.5.1. See the README for installation and usage.

mod cleanup;
pub mod commands;
mod config;
mod destination;
mod dumper;
mod errors;
pub mod events;
mod factory;
mod file_selection;
mod format;
mod job;
mod logger;
mod manifest;
mod monitor;
pub mod notifications;
mod provider;
mod state;
mod zip;

pub use cleanup::{CleanupJob, CleanupStrategy, DefaultStrategy, Period};
pub use config::{
    AlternateConfigs, BackupConfig, Channel, CleanupConfig, CompressionMethod, Config, DestinationConfig, DumpConfig,
    DumpFilenameBase, Encryption, LogChannel, MonitoredBackupConfig, NotificationChannels, NotificationDiscordConfig,
    NotificationMailConfig, NotificationMailSenderConfig, NotificationSlackConfig, NotificationWebhookConfig,
    NotificationsConfig, SourceConfig, SourceFilesConfig, StrategyConfig,
};
pub use destination::{Backup, BackupCollection, BackupDestination, BackupDestinationFactory};
pub use dumper::{Bzip2Compressor, Compressor, DbDumper, DumpDatabase, DumperKind, GzipCompressor};
pub use errors::{
    BackupFailed, BackupVerificationFailed, CannotCreateDbDumper, DumpFailed, InvalidBackupDestination,
    InvalidBackupFile, InvalidBackupJob, InvalidCommand, InvalidConfig, InvalidHealthCheck, NotificationCouldNotBeSent,
};
pub use factory::DbDumperFactory;
pub use file_selection::FileSelection;
pub use format::Format;
pub use job::{BackupJob, BackupJobFactory, FILENAME_FORMAT};
pub use logger::{BackupLogger, backup_logger};
pub use manifest::Manifest;
pub use monitor::{
    BackupDestinationStatus, BackupDestinationStatusFactory, HealthCheck, HealthCheckFailure, IsReachable,
    MaximumAgeInDays, MaximumStorageInMegabytes, fail, fail_if, fail_unless,
};
pub use provider::BackupServiceProvider;
pub use state::{config, disable_notifications, enable_notifications};
pub use zip::Zip;
