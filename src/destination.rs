//! `Spatie\Backup\BackupDestination`: the backups on a disk.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use futures_util::TryStreamExt;
use laravel::config::filesystems::DiskConfig;
use laravel::storage::{self, Disk, ReadFile};
use laravel::time::Timestamp;

use crate::config::Config;
use crate::errors::{InvalidBackupDestination, InvalidBackupFile};
use crate::logger::backup_logger;

/// One backup zip on a disk: `Backup`.
pub struct Backup {
    disk: Disk,
    path: String,
    exists: AtomicBool,
    cached_date: Mutex<Option<Timestamp>>,
    cached_size: Mutex<Option<u64>>,
}

impl fmt::Debug for Backup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Backup")
            .field("path", &self.path)
            .field("exists", &self.exists())
            .finish_non_exhaustive()
    }
}

impl Backup {
    /// A backup at `path` on `disk`. When `exists` is `None`, the disk is asked whether the file
    /// exists.
    ///
    /// # Errors
    ///
    /// Fails when the disk can't tell whether the file exists.
    pub async fn new(
        disk: Disk,
        path: impl Into<String>,
        exists: Option<bool>,
        size: Option<u64>,
    ) -> laravel::Result<Self> {
        let path = path.into();
        let exists = match exists {
            Some(exists) => exists,
            None => disk.exists(&path).await?,
        };

        Ok(Self {
            disk,
            path,
            exists: AtomicBool::new(exists),
            cached_date: Mutex::new(None),
            cached_size: Mutex::new(size),
        })
    }

    /// The disk the backup is on.
    pub fn disk(&self) -> &Disk {
        &self.disk
    }

    /// The backup's path on the disk.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Whether the backup exists, until it's deleted.
    pub fn exists(&self) -> bool {
        self.exists.load(Ordering::SeqCst)
    }

    /// When the backup was made: the date in its `Y-m-d-H-i-s.zip` file name, or else the file's
    /// modification time.
    ///
    /// # Errors
    ///
    /// Fails when the file name has no date and the disk can't tell when the file was modified.
    pub async fn date(&self) -> laravel::Result<Timestamp> {
        if let Some(date) = *self.cached_date.lock().unwrap_or_else(PoisonError::into_inner) {
            return Ok(date);
        }

        let basename = self.path.rsplit('/').next().unwrap_or(&self.path);
        let date = match date_from_filename(basename) {
            Some(date) => date,
            None => {
                let modified = self.disk.last_modified(&self.path).await?;
                modified
                    .and_then(|time| Timestamp::try_from(time).ok())
                    .unwrap_or(Timestamp::UNIX_EPOCH)
            }
        };

        *self.cached_date.lock().unwrap_or_else(PoisonError::into_inner) = Some(date);

        Ok(date)
    }

    /// The backup's size in bytes, or `0` when it doesn't exist.
    ///
    /// # Errors
    ///
    /// Fails when the disk can't tell the file's size.
    pub async fn size_in_bytes(&self) -> laravel::Result<u64> {
        if let Some(size) = *self.cached_size.lock().unwrap_or_else(PoisonError::into_inner) {
            return Ok(size);
        }

        if !self.exists() {
            return Ok(0);
        }

        let size = self.disk.size(&self.path).await?;
        *self.cached_size.lock().unwrap_or_else(PoisonError::into_inner) = Some(size);

        Ok(size)
    }

    /// Opens the backup for reading.
    ///
    /// # Errors
    ///
    /// Fails with [`InvalidBackupFile`] when the file can't be read.
    pub async fn stream(&self) -> laravel::Result<ReadFile> {
        self.disk
            .read_stream(&self.path)
            .await
            .map_err(|_| InvalidBackupFile::read_error(&self.path).into())
    }

    /// Deletes the backup, and logs whether that worked.
    pub async fn delete(&self) {
        if self.disk.delete(&self.path).await.is_err() {
            backup_logger().error(format!("Failed to delete backup `{}`.", self.path));

            return;
        }

        self.exists.store(false, Ordering::SeqCst);
        *self.cached_size.lock().unwrap_or_else(PoisonError::into_inner) = None;

        backup_logger().info(format!("Deleted backup `{}`.", self.path));
    }
}

/// Reads the date of a `Y-m-d-H-i-s.zip` file name, as Carbon's `createFromFormat` does.
pub(crate) fn date_from_filename(basename: &str) -> Option<Timestamp> {
    let stem = basename.strip_suffix(".zip")?;
    let parts: Vec<&str> = stem.split('-').collect();
    let [year, month, day, hour, minute, second] = parts.as_slice() else {
        return None;
    };

    let number = |text: &str, min: usize, max: usize| -> Option<i64> {
        (text.len() >= min && text.len() <= max && text.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| text.parse().ok())
            .flatten()
    };

    let year = number(year, 4, 4)?;
    let month = number(month, 1, 2)?;
    let day = number(day, 1, 2)?;
    let hour = number(hour, 1, 2)?;
    let minute = number(minute, 2, 2)?;
    let second = number(second, 2, 2)?;

    // Like PHP, a day or a time past its end rolls over into the next unit...
    let date = laravel::time::civil::date(i16::try_from(year).ok()?, 1, 1)
        .to_datetime(laravel::time::civil::Time::midnight())
        .checked_add(laravel::time::Span::new().months(month - 1).days(day - 1))
        .ok()?
        .checked_add(laravel::time::Span::new().hours(hour).minutes(minute).seconds(second))
        .ok()?;

    date.to_zoned_datetime(laravel::time::tz::TimeZone::UTC)
        .ok()
        .map(|zoned| zoned.timestamp())
}

/// The backups on a disk, newest first: `BackupCollection`.
#[derive(Debug, Clone, Default)]
pub struct BackupCollection {
    backups: Vec<Arc<Backup>>,
}

impl BackupCollection {
    /// The zips among `files` on `disk`, newest first: `BackupCollection::createFromFiles`.
    ///
    /// # Errors
    ///
    /// Fails when the disk can't be read.
    pub async fn create_from_files(disk: &Disk, files: Vec<String>) -> laravel::Result<Self> {
        let mut backups = Vec::new();

        for path in files {
            if !is_zip_file(disk, &path).await {
                continue;
            }

            let backup = Backup::new(disk.clone(), path, None, None).await?;
            let date = backup.date().await?;
            backups.push((date, Arc::new(backup)));
        }

        backups.sort_by(|(a, _), (b, _)| b.cmp(a));

        Ok(Self {
            backups: backups.into_iter().map(|(_, backup)| backup).collect(),
        })
    }

    /// A collection of these backups, in this order.
    pub fn from_backups(backups: Vec<Arc<Backup>>) -> Self {
        Self { backups }
    }

    /// The backups.
    pub fn iter(&self) -> std::slice::Iter<'_, Arc<Backup>> {
        self.backups.iter()
    }

    /// The backups, as a slice.
    pub fn as_slice(&self) -> &[Arc<Backup>] {
        &self.backups
    }

    /// The number of backups.
    pub fn len(&self) -> usize {
        self.backups.len()
    }

    /// Whether there are no backups.
    pub fn is_empty(&self) -> bool {
        self.backups.is_empty()
    }

    /// Removes and returns the newest backup: `shift()`.
    pub fn shift(&mut self) -> Option<Arc<Backup>> {
        (!self.backups.is_empty()).then(|| self.backups.remove(0))
    }

    /// The backups for which `keep` returns `true`, in the same order: `filter()`.
    #[must_use]
    pub fn filter(&self, mut keep: impl FnMut(&Backup) -> bool) -> Self {
        Self {
            backups: self.backups.iter().filter(|backup| keep(backup)).cloned().collect(),
        }
    }

    /// The newest backup.
    pub fn newest(&self) -> Option<Arc<Backup>> {
        self.backups.first().cloned()
    }

    /// The oldest backup that still exists.
    pub fn oldest(&self) -> Option<Arc<Backup>> {
        self.backups.iter().rev().find(|backup| backup.exists()).cloned()
    }

    /// The total size of the backups in bytes.
    ///
    /// # Errors
    ///
    /// Fails when the disk can't tell a file's size.
    pub async fn size(&self) -> laravel::Result<u64> {
        let mut total = 0;
        for backup in &self.backups {
            total += backup.size_in_bytes().await?;
        }

        Ok(total)
    }
}

impl<'a> IntoIterator for &'a BackupCollection {
    type Item = &'a Arc<Backup>;
    type IntoIter = std::slice::Iter<'a, Arc<Backup>>;

    fn into_iter(self) -> Self::IntoIter {
        self.backups.iter()
    }
}

/// `Helpers\File::isZipFile`: a `.zip` extension, or a zip or gzip MIME type.
async fn is_zip_file(disk: &Disk, path: &str) -> bool {
    let extension = path
        .rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, extension)| extension);
    if extension == Some("zip") {
        return true;
    }

    matches!(
        disk.mime_type(path).await.ok().flatten().as_deref(),
        Some("application/zip" | "application/x-zip" | "application/x-gzip")
    )
}

/// The backups of one application on one disk: `BackupDestination`.
pub struct BackupDestination {
    disk: Option<Disk>,
    backup_name: Mutex<String>,
    disk_name: String,
    connection_error: Mutex<Option<laravel::Error>>,
    backup_collection_cache: Mutex<Option<BackupCollection>>,
}

impl fmt::Debug for BackupDestination {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BackupDestination")
            .field("disk_name", &self.disk_name)
            .field("backup_name", &self.backup_name())
            .finish_non_exhaustive()
    }
}

impl BackupDestination {
    /// A destination on `disk`.
    pub fn new(disk: Option<Disk>, backup_name: impl Into<String>, disk_name: impl Into<String>) -> Self {
        Self {
            disk,
            backup_name: Mutex::new(backup_name.into()),
            disk_name: disk_name.into(),
            connection_error: Mutex::new(None),
            backup_collection_cache: Mutex::new(None),
        }
    }

    /// The destination for the backups named `backup_name` on the disk named `disk_name`. When
    /// the disk can't be found, the destination keeps the error as its connection error.
    pub fn create(disk_name: &str, backup_name: &str) -> Self {
        match storage::disk(disk_name) {
            Ok(disk) => Self::new(Some(disk), backup_name, disk_name),
            Err(error) => {
                let destination = Self::new(None, backup_name, disk_name);
                *destination
                    .connection_error
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = Some(error);
                destination
            }
        }
    }

    /// The disk.
    pub fn disk(&self) -> Option<&Disk> {
        self.disk.as_ref()
    }

    /// The disk's name.
    pub fn disk_name(&self) -> &str {
        &self.disk_name
    }

    /// The kind of disk, as the lowercased Flysystem adapter name of the PHP package:
    /// `localfilesystemadapter` for a local disk, `awss3v3adapter` for S3, and `unknown` without a
    /// disk.
    pub fn filesystem_type(&self) -> String {
        if self.disk.is_none() {
            return "unknown".into();
        }

        match laravel::config().filesystems.disks.get(&self.disk_name) {
            Some(DiskConfig::Local(_)) => "localfilesystemadapter".into(),
            Some(DiskConfig::S3(_)) => "awss3v3adapter".into(),
            Some(DiskConfig::LaravelCloud(_)) => "laravelcloudadapter".into(),
            Some(DiskConfig::ReadThrough(_)) => "readthroughadapter".into(),
            _ => "unknown".into(),
        }
    }

    /// The root directory of a local disk, from the filesystem configuration.
    pub(crate) fn local_root(&self) -> Option<PathBuf> {
        let config = laravel::config();
        match config.filesystems.disks.get(&self.disk_name) {
            Some(DiskConfig::Local(local)) => Some(config.app.base_path.join(&local.root)),
            _ => None,
        }
    }

    /// The backup's name: the directory on the disk.
    pub fn backup_name(&self) -> String {
        self.backup_name.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Changes the backup's name: `setBackupName`.
    pub fn set_backup_name(&self, backup_name: impl Into<String>) -> &Self {
        *self.backup_name.lock().unwrap_or_else(PoisonError::into_inner) = backup_name.into();
        self
    }

    /// The error of the last failed connection to the disk.
    pub fn connection_error(&self) -> Option<laravel::Error> {
        self.connection_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn connection_error_message(&self) -> String {
        self.connection_error()
            .map(|error| error.to_string())
            .unwrap_or_default()
    }

    /// Copies the file at `file` to `<backup name>/<file name>` on the disk.
    ///
    /// # Errors
    ///
    /// Fails when the disk couldn't be found, or when the file can't be read or written.
    pub async fn write(&self, file: &Path) -> laravel::Result<()> {
        if self.connection_error().is_some() {
            return Err(InvalidBackupDestination::connection_error(&self.disk_name).into());
        }

        let Some(disk) = &self.disk else {
            return Err(InvalidBackupDestination::disk_not_set(&self.backup_name()).into());
        };

        let basename = file
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let destination = format!("{}/{basename}", self.backup_name());

        let handle = tokio::fs::File::open(file).await?;
        disk.write_stream(&destination, file_stream(handle)).await
    }

    /// The backups, newest first. The result is kept until [`fresh`](Self::fresh). A disk that
    /// can't be listed has no backups.
    ///
    /// # Errors
    ///
    /// Fails when a listed file's date or existence can't be read.
    pub async fn backups(&self) -> laravel::Result<BackupCollection> {
        if let Some(cached) = self
            .backup_collection_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            return Ok(cached);
        }

        let mut files = Vec::new();
        if let Some(disk) = &self.disk {
            // Listing may fail when the disk isn't reachable; the notification is still sent...
            if let Ok(listed) = disk.all_files(&self.backup_name()).try_collect::<Vec<_>>().await {
                files = listed;
            }
        }

        let collection = match &self.disk {
            Some(disk) => BackupCollection::create_from_files(disk, files).await?,
            None => BackupCollection::default(),
        };

        *self
            .backup_collection_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(collection.clone());

        Ok(collection)
    }

    /// Whether the disk can be listed. Keeps the error when it can't.
    pub async fn is_reachable(&self) -> bool {
        let Some(disk) = &self.disk else {
            return false;
        };

        match disk.files(&self.backup_name()).try_collect::<Vec<_>>().await {
            Ok(_) => true,
            Err(error) => {
                *self.connection_error.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
                false
            }
        }
    }

    /// The total size of the backups in bytes.
    ///
    /// # Errors
    ///
    /// Fails when the backups can't be read.
    pub async fn used_storage(&self) -> laravel::Result<u64> {
        self.backups().await?.size().await
    }

    /// The newest backup.
    ///
    /// # Errors
    ///
    /// Fails when the backups can't be read.
    pub async fn newest_backup(&self) -> laravel::Result<Option<Arc<Backup>>> {
        Ok(self.backups().await?.newest())
    }

    /// The oldest backup.
    ///
    /// # Errors
    ///
    /// Fails when the backups can't be read.
    pub async fn oldest_backup(&self) -> laravel::Result<Option<Arc<Backup>>> {
        Ok(self.backups().await?.oldest())
    }

    /// Whether the newest backup is newer than `date`, or there's no backup:
    /// `newestBackupIsOlderThan`, which the PHP package deprecates and which returns what this
    /// says rather than what its name says.
    ///
    /// # Errors
    ///
    /// Fails when the backups can't be read.
    #[deprecated = "deprecated in the PHP package, which will remove it in its next major version"]
    pub async fn newest_backup_is_older_than(&self, date: Timestamp) -> laravel::Result<bool> {
        let Some(newest) = self.newest_backup().await? else {
            return Ok(true);
        };

        Ok(newest.date().await? > date)
    }

    /// Forgets the backups read so far: `fresh()`.
    pub fn fresh(&self) -> &Self {
        *self
            .backup_collection_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        self
    }
}

/// Streams a file in 64 KiB chunks.
fn file_stream(
    file: tokio::fs::File,
) -> impl futures_util::Stream<Item = std::io::Result<laravel::storage::Bytes>> + Send + 'static {
    use tokio::io::AsyncReadExt;

    futures_util::stream::try_unfold(file, |mut file| async move {
        let mut buffer = vec![0; 64 * 1024];
        let read = file.read(&mut buffer).await?;
        if read == 0 {
            return Ok(None);
        }
        buffer.truncate(read);

        Ok(Some((laravel::storage::Bytes::from(buffer), file)))
    })
}

/// `BackupDestinationFactory::createFromArray`: a destination on each configured disk.
pub struct BackupDestinationFactory;

impl BackupDestinationFactory {
    /// A destination on each of the configuration's disks.
    pub fn create_from_array(config: &Config) -> Vec<BackupDestination> {
        config
            .backup
            .destination
            .disks
            .iter()
            .map(|disk| BackupDestination::create(disk, &config.backup.name))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::date_from_filename;

    #[test]
    fn it_reads_dates_from_backup_file_names() {
        let date = date_from_filename("2016-01-01-21-00-00.zip").unwrap();
        assert_eq!(date.to_string(), "2016-01-01T21:00:00Z");

        assert!(date_from_filename("prefix-2016-01-01-21-00-00.zip").is_none());
        assert!(date_from_filename("test1.zip").is_none());
        assert!(date_from_filename("2016-01-01-21-00-00.tar").is_none());
    }
}
