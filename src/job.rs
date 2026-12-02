//! `Spatie\Backup\Tasks\Backup\BackupJob` and `BackupJobFactory`: making a backup.

use std::path::{Path, PathBuf};

use laravel::time::Dates;

use crate::config::{Config, DumpFilenameBase};
use crate::destination::{BackupDestination, BackupDestinationFactory};
use crate::dumper::DbDumper;
use crate::errors::{BackupFailed, BackupVerificationFailed, InvalidBackupJob};
use crate::events::{
    BackupHasFailed, BackupManifestWasCreated, BackupWasSuccessful, BackupZipWasCreated, DumpingDatabase,
};
use crate::factory::DbDumperFactory;
use crate::file_selection::FileSelection;
use crate::logger::backup_logger;
use crate::manifest::Manifest;
use crate::zip::Zip;

/// The `strftime` format of a backup's file name: `BackupJob::FILENAME_FORMAT`, `Y-m-d-H-i-s.zip`.
pub const FILENAME_FORMAT: &str = "%Y-%m-%d-%H-%M-%S.zip";

/// Dumps the databases, zips them with the selected files, and copies the zip to every
/// destination.
#[derive(Debug)]
pub struct BackupJob {
    config: Config,
    file_selection: FileSelection,
    db_dumpers: Vec<(String, DbDumper)>,
    backup_destinations: Vec<BackupDestination>,
    filename: String,
    temporary_directory: PathBuf,
    signals: bool,
}

impl BackupJob {
    /// A job that backs up nothing, to no destination, under the current time's file name.
    pub fn new(config: Config) -> Self {
        let temporary_directory = config
            .backup
            .temporary_directory
            .clone()
            .unwrap_or_else(|| laravel::config().app.storage_path("app/backup-temp"));

        let mut job = Self {
            config,
            file_selection: FileSelection::default(),
            db_dumpers: Vec::new(),
            backup_destinations: Vec::new(),
            filename: String::new(),
            temporary_directory,
            signals: true,
        };
        job.set_default_filename();
        job
    }

    /// Backs up no files.
    pub fn dont_backup_filesystem(&mut self) -> &mut Self {
        self.file_selection = FileSelection::default();
        self
    }

    /// Backs up only the databases of these connections.
    pub fn only_db_name<S: AsRef<str>>(&mut self, allowed: &[S]) -> &mut Self {
        self.db_dumpers
            .retain(|(name, _)| allowed.iter().any(|allowed| allowed.as_ref() == name));
        self
    }

    /// Backs up no databases.
    pub fn dont_backup_databases(&mut self) -> &mut Self {
        self.db_dumpers.clear();
        self
    }

    /// Doesn't clean up the temporary directory on Ctrl+C.
    pub fn disable_signals(&mut self) -> &mut Self {
        self.signals = false;
        self
    }

    /// Whether the temporary directory is cleaned up on Ctrl+C.
    pub fn handles_signals(&self) -> bool {
        self.signals
    }

    /// Names the zip after the current time, as `Y-m-d-H-i-s.zip`.
    pub fn set_default_filename(&mut self) -> &mut Self {
        self.filename = laravel::now().format(FILENAME_FORMAT);
        self
    }

    /// The zip's file name, without the prefix.
    pub fn filename(&self) -> &str {
        &self.filename
    }

    /// The selected files.
    pub fn file_selection(&mut self) -> &mut FileSelection {
        &mut self.file_selection
    }

    /// Replaces the selected files.
    pub fn set_file_selection(&mut self, file_selection: FileSelection) -> &mut Self {
        self.file_selection = file_selection;
        self
    }

    /// Replaces the database dumpers, keyed by connection name.
    pub fn set_db_dumpers(&mut self, db_dumpers: Vec<(String, DbDumper)>) -> &mut Self {
        self.db_dumpers = db_dumpers;
        self
    }

    /// Names the zip.
    pub fn set_filename(&mut self, filename: impl Into<String>) -> &mut Self {
        self.filename = filename.into();
        self
    }

    /// Appends `-<suffix>` to the zip's name, before its extension.
    pub fn append_to_filename(&mut self, suffix: &str) -> &mut Self {
        let (basename, extension) = match self.filename.rsplit_once('.') {
            Some((basename, extension)) => (basename.to_owned(), extension.to_owned()),
            None => (self.filename.clone(), String::new()),
        };
        self.filename = format!("{basename}-{suffix}.{extension}");
        self
    }

    /// Stores the zip in this directory on every destination, instead of the backup's name.
    pub fn set_destination_path(&mut self, path: &str) -> &mut Self {
        for destination in &self.backup_destinations {
            destination.set_backup_name(path);
        }
        self
    }

    /// Copies the zip only to the destination on this disk.
    ///
    /// # Errors
    ///
    /// Fails when no destination has the disk.
    pub fn only_backup_to(&mut self, disk_name: &str) -> Result<&mut Self, InvalidBackupJob> {
        self.backup_destinations
            .retain(|destination| destination.disk_name() == disk_name);

        if self.backup_destinations.is_empty() {
            return Err(InvalidBackupJob::destination_does_not_exist(disk_name));
        }

        Ok(self)
    }

    /// Replaces the destinations.
    pub fn set_backup_destinations(&mut self, destinations: Vec<BackupDestination>) -> &mut Self {
        self.backup_destinations = destinations;
        self
    }

    /// The destinations.
    pub fn backup_destinations(&self) -> &[BackupDestination] {
        &self.backup_destinations
    }

    /// The directory the job works in: `temp` inside the configured temporary directory.
    pub fn temporary_directory(&self) -> PathBuf {
        self.temporary_directory.join("temp")
    }

    /// Makes the backup.
    ///
    /// # Errors
    ///
    /// Fails with [`BackupFailed`] when anything fails. The temporary directory is removed either
    /// way.
    pub async fn run(&mut self) -> Result<(), BackupFailed> {
        let temporary = self.temporary_directory();

        if let Err(error) = empty_directory(&temporary) {
            return Err(BackupFailed::from(error));
        }

        let result = self.backup(&temporary).await;
        let _ = std::fs::remove_dir_all(&temporary);

        if let Err(error) = result {
            backup_logger().error(format!("Backup failed because: {error}.\n{}", trace(&error)));

            return Err(BackupFailed::from(error));
        }

        Ok(())
    }

    async fn backup(&mut self, temporary: &Path) -> laravel::Result<()> {
        if self.backup_destinations.is_empty() {
            return Err(InvalidBackupJob::no_destinations_specified().into());
        }

        let manifest = self.create_backup_manifest(temporary).await?;

        if manifest.count()? == 0 {
            return Err(InvalidBackupJob::no_files_to_be_backed_up().into());
        }

        let zip_file = self
            .create_zip_containing_every_file_in_manifest(&manifest, temporary)
            .await?;

        self.copy_to_backup_destinations(&zip_file).await
    }

    async fn create_backup_manifest(&mut self, temporary: &Path) -> laravel::Result<Manifest> {
        let database_dumps = self.dump_databases(temporary).await?;

        backup_logger().info("Determining files to backup...");

        let manifest = Manifest::create(temporary.join("manifest.txt"))?;
        manifest.add_files(&database_dumps)?;

        self.exclude_directories_used_by_backup_job(temporary);
        let selection = self.file_selection.clone();
        let writer = manifest.clone();
        laravel::task::spawn_blocking(move || {
            let mut batch = Vec::new();
            selection.select(&mut |path| {
                batch.push(path);
                if batch.len() >= 1000 {
                    writer.add_files(batch.drain(..))?;
                }
                Ok(())
            })?;
            writer.add_files(batch)?;
            Ok::<_, std::io::Error>(())
        })
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))??;

        BackupManifestWasCreated {
            manifest: manifest.clone(),
        }
        .dispatch()
        .await?;

        Ok(manifest)
    }

    /// `directoriesUsedByBackupJob`: the backup's directory on each local destination, and the
    /// temporary directory.
    fn exclude_directories_used_by_backup_job(&mut self, temporary: &Path) {
        let mut directories: Vec<PathBuf> = self
            .backup_destinations
            .iter()
            .filter(|destination| destination.filesystem_type() == "localfilesystemadapter")
            .filter_map(|destination| {
                destination
                    .local_root()
                    .map(|root| root.join(destination.backup_name()))
            })
            .collect();
        directories.push(temporary.to_path_buf());

        self.file_selection.exclude_files_from(directories);
    }

    async fn create_zip_containing_every_file_in_manifest(
        &self,
        manifest: &Manifest,
        temporary: &Path,
    ) -> laravel::Result<PathBuf> {
        backup_logger().info(format!("Zipping {} files and directories...", manifest.count()?));

        let path_to_zip = temporary.join(format!(
            "{}{}",
            self.config.backup.destination.filename_prefix, self.filename
        ));
        let zip_path = path_to_zip.to_string_lossy().into_owned();

        let config = self.config.clone();
        let for_zip = manifest.clone();
        let path = zip_path.clone();
        let zip = laravel::task::spawn_blocking(move || Zip::create_for_manifest(&for_zip, &path, &config))
            .await
            .map_err(|error| laravel::Error::msg(error.to_string()))??;

        backup_logger().info(format!(
            "Created zip containing {} files and directories. Size is {}",
            zip.count(),
            zip.human_readable_size()
        ));

        BackupZipWasCreated {
            path_to_zip: zip_path.clone(),
        }
        .dispatch()
        .await?;

        if self.config.backup.verify_backup {
            self.verify_backup(&zip_path, manifest.count()?)?;
        }

        Ok(path_to_zip)
    }

    fn verify_backup(&self, path_to_zip: &str, expected_file_count: usize) -> laravel::Result<()> {
        backup_logger().info("Verifying backup integrity...");

        let actual_count = crate::zip::count_entries(path_to_zip)
            .map_err(|error| BackupVerificationFailed::could_not_open_zip(path_to_zip, error))?;

        if actual_count == 0 {
            return Err(BackupVerificationFailed::zip_is_empty(path_to_zip).into());
        }

        if actual_count != expected_file_count {
            return Err(BackupVerificationFailed::unexpected_file_count(expected_file_count, actual_count).into());
        }

        backup_logger().info(format!("Backup verified: {actual_count} files in archive."));

        Ok(())
    }

    /// Dumps each database into `db-dumps` in the temporary directory, and returns the dump files.
    async fn dump_databases(&self, temporary: &Path) -> laravel::Result<Vec<PathBuf>> {
        let mut dumps = Vec::new();

        for (key, dumper) in &self.db_dumpers {
            backup_logger().info(format!("Dumping database {}...", dumper.db_name()));

            let db_type = dumper.type_name();
            let db_name = if self.config.backup.database_dump_filename_base == DumpFilenameBase::Connection {
                key.clone()
            } else if dumper.is_sqlite() {
                format!("{key}-database")
            } else {
                dumper.db_name().to_owned()
            };

            let time_stamp = match &self.config.backup.database_dump_file_timestamp_format {
                Some(format) if !format.is_empty() => format!("-{}", laravel::now().format(format)),
                _ => String::new(),
            };

            let mut file_name = format!("{db_type}-{db_name}{time_stamp}.{}", self.extension(dumper));

            let mut dumper = dumper.clone();
            if let Some(compressor) = &self.config.backup.database_dump_compressor {
                dumper = dumper.use_compressor(compressor.clone())?;
                file_name = format!("{file_name}.{}", dumper.compressor_extension());
            }

            let directory = temporary.join("db-dumps");
            std::fs::create_dir_all(&directory)?;
            let path = directory.join(file_name);

            DumpingDatabase {
                db_dumper: dumper.clone(),
            }
            .dispatch()
            .await?;

            dumper.dump_to_file(&path).await?;

            dumps.push(path);
        }

        Ok(dumps)
    }

    async fn copy_to_backup_destinations(&self, path: &Path) -> laravel::Result<()> {
        let continue_on_failure = self.config.backup.destination.continue_on_failure;
        let mut failures = 0;

        for destination in &self.backup_destinations {
            let result = async {
                if !destination.is_reachable().await {
                    return Err(laravel::Error::msg(format!(
                        "Could not connect to disk {} because: {}",
                        destination.disk_name(),
                        destination.connection_error_message()
                    )));
                }

                backup_logger().info(format!("Copying zip to disk named {}...", destination.disk_name()));

                destination.write(path).await?;

                backup_logger().info(format!(
                    "Successfully copied zip to disk named {}.",
                    destination.disk_name()
                ));

                BackupWasSuccessful {
                    disk_name: destination.disk_name().to_owned(),
                    backup_name: destination.backup_name(),
                }
                .dispatch()
                .await
            }
            .await;

            if let Err(error) = result {
                backup_logger().error(format!("Copying zip failed because: {error}."));

                if !continue_on_failure {
                    return Err(BackupFailed::from(error).destination(destination).into());
                }

                failures += 1;

                BackupHasFailed {
                    exception: error,
                    disk_name: Some(destination.disk_name().to_owned()),
                    backup_name: Some(destination.backup_name()),
                }
                .dispatch()
                .await?;
            }
        }

        if continue_on_failure && failures == self.backup_destinations.len() {
            return Err(BackupFailed::from(laravel::Error::msg("Backup failed on all destinations.")).into());
        }

        Ok(())
    }

    fn extension(&self, dumper: &DbDumper) -> String {
        if !self.config.backup.database_dump_file_extension.is_empty() {
            return self.config.backup.database_dump_file_extension.clone();
        }

        if dumper.is_mongodb() {
            "archive".into()
        } else {
            "sql".into()
        }
    }
}

/// Creates the directory, or empties it when it exists.
fn empty_directory(directory: &Path) -> std::io::Result<()> {
    if directory.exists() {
        std::fs::remove_dir_all(directory)?;
    }

    std::fs::create_dir_all(directory)
}

/// The error's backtrace when one was recorded, or else its chain of causes.
pub(crate) fn trace(error: &laravel::Error) -> String {
    match error.backtrace() {
        Some(backtrace) => format!("{backtrace:?}"),
        None => format!("{error:#}"),
    }
}

/// `BackupJobFactory::createFromConfig`.
pub struct BackupJobFactory;

impl BackupJobFactory {
    /// A job for the configuration's files, databases, and disks.
    ///
    /// # Errors
    ///
    /// Fails when a database connection has no dumper.
    pub fn create_from_config(config: &Config) -> laravel::Result<BackupJob> {
        let files = &config.backup.source.files;
        let mut selection = FileSelection::create(files.include_paths());
        selection
            .exclude_files_from(files.exclude_paths())
            .should_follow_links(files.follow_links)
            .should_ignore_unreadable_dirs(files.ignore_unreadable_directories);

        let mut dumpers = Vec::new();
        for connection in &config.backup.source.databases {
            dumpers.push((connection.clone(), DbDumperFactory::create_from_connection(connection)?));
        }

        let mut job = BackupJob::new(config.clone());
        job.set_file_selection(selection)
            .set_db_dumpers(dumpers)
            .set_backup_destinations(BackupDestinationFactory::create_from_array(config));

        Ok(job)
    }
}
