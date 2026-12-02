#![allow(dead_code)]

use std::path::{Path, PathBuf};

use laravel::config::database::ConnectionConfig;
use laravel::config::filesystems::LocalDisk;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use laravel_backup::{BackupServiceProvider, Config};

/// A directory of its own for each test, under `tests/temp`.
pub fn temp_dir(name: &str) -> PathBuf {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/temp").join(name);
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

pub fn stubs() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/stubs")
}

/// An application with the provider, a local `local` and `secondLocal` disk in `temp`, and a
/// configuration that backs up the stub files and no databases.
pub fn configure(temp: &Path) -> ApplicationBuilder {
    let temp = temp.to_path_buf();

    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("DATABASE_URL", "sqlite::memory:"), ("APP_NAME", "mysite")])
        .with_providers(|providers| {
            providers.add(BackupServiceProvider::new());
        })
        .with_config(move |config, _| {
            config
                .filesystems
                .add_disk("local", LocalDisk::new(temp.join("disks/local")))
                .add_disk("secondLocal", LocalDisk::new(temp.join("disks/secondLocal")));
            config.database.add_connection(
                "db1",
                ConnectionConfig::new(format!("sqlite://{}", temp.join("database1.sqlite").display())),
            );

            let backup = config.section_mut::<Config>();
            backup.backup.source.files.include = Some(vec![stubs()]);
            backup.backup.source.files.exclude = Some(Vec::new());
            backup.backup.source.databases = Vec::new();
            backup.backup.temporary_directory = Some(temp.join("backup-temp"));
            backup.monitor_backups[0].health_checks = Vec::new();
        })
}

/// The names of the entries in a zip.
pub fn zip_names(path: &Path) -> Vec<String> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    (0..archive.len())
        .map(|index| archive.by_index_raw(index).unwrap().name().unwrap().into_owned())
        .collect()
}

/// The zips in a directory, by file name.
pub fn zips_in(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(directory)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.ends_with(".zip"))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// Writes a backup file and sets its modification time.
pub fn create_file_on_disk(root: &Path, path: &str, modified: laravel::time::Timestamp, size: usize) {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, vec![b'x'; size]).unwrap();
    let handle = std::fs::File::options().write(true).open(&file).unwrap();
    handle
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(modified.as_second().unsigned_abs()))
        .unwrap();
}
