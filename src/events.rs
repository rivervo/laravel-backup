//! The package's events: `Spatie\Backup\Events`.

use laravel::event::Event;

use crate::dumper::DbDumper;
use crate::manifest::Manifest;

/// A backup failed. With `continue_on_failure`, it's dispatched for each disk the zip couldn't be
/// copied to, with the disk's name.
#[derive(Debug, Clone, Event)]
pub struct BackupHasFailed {
    /// Why the backup failed.
    pub exception: laravel::Error,
    /// The disk the zip couldn't be copied to.
    pub disk_name: Option<String>,
    /// The backup's name on that disk.
    pub backup_name: Option<String>,
}

/// The manifest of a backup was created, and the zip wasn't yet. Listeners may add files to the
/// backup with [`Manifest::add_files`].
#[derive(Debug, Clone, Event)]
pub struct BackupManifestWasCreated {
    /// The manifest.
    pub manifest: Manifest,
}

/// The zip was copied to a disk.
#[derive(Debug, Clone, Event)]
pub struct BackupWasSuccessful {
    /// The disk's name.
    pub disk_name: String,
    /// The backup's name on the disk.
    pub backup_name: String,
}

/// The backup's zip was created, before it's copied to the disks.
#[derive(Debug, Clone, Event)]
pub struct BackupZipWasCreated {
    /// The zip's path in the temporary directory.
    pub path_to_zip: String,
}

/// Cleaning up the backups on a disk failed.
#[derive(Debug, Clone, Event)]
pub struct CleanupHasFailed {
    /// Why the cleanup failed.
    pub exception: laravel::Error,
    /// The disk's name.
    pub disk_name: Option<String>,
    /// The backup's name on the disk.
    pub backup_name: Option<String>,
}

/// The backups on a disk were cleaned up.
#[derive(Debug, Clone, Event)]
pub struct CleanupWasSuccessful {
    /// The disk's name.
    pub disk_name: String,
    /// The backup's name on the disk.
    pub backup_name: String,
}

/// A database is about to be dumped.
#[derive(Debug, Clone, Event)]
pub struct DumpingDatabase {
    /// The dumper that will dump it.
    pub db_dumper: DbDumper,
}

/// `backup:monitor` found the backups on a disk healthy.
#[derive(Debug, Clone, Event)]
pub struct HealthyBackupWasFound {
    /// The disk's name.
    pub disk_name: String,
    /// The backup's name on the disk.
    pub backup_name: String,
}

/// `backup:monitor` found the backups on a disk unhealthy.
#[derive(Debug, Clone, Event)]
pub struct UnhealthyBackupWasFound {
    /// The disk's name.
    pub disk_name: String,
    /// The backup's name on the disk.
    pub backup_name: String,
    /// Each failed check's name and message.
    pub failure_messages: Vec<FailureMessage>,
}

/// One failed health check: `['check' => .., 'message' => ..]`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FailureMessage {
    /// The check's name, such as `Maximumageindays`.
    pub check: String,
    /// Why it failed.
    pub message: String,
}
