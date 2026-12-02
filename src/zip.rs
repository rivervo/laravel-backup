//! `Spatie\Backup\Tasks\Backup\Zip`: builds the backup's zip from its manifest.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufWriter};
use std::path::{MAIN_SEPARATOR, Path};

use zip::write::SimpleFileOptions;

use crate::config::{CompressionMethod, Config};
use crate::errors::BackupFailed;
use crate::format::Format;
use crate::manifest::Manifest;

/// A zip that [`create_for_manifest`](Self::create_for_manifest) built.
#[derive(Debug, Clone)]
pub struct Zip {
    path: String,
    file_count: usize,
}

enum Entry {
    Directory(String),
    File { source: std::path::PathBuf, name: String },
}

impl Zip {
    /// Builds a zip at `path_to_zip` with every file and directory of the manifest, compressed
    /// and encrypted as the configuration says: `Zip::createForManifest`.
    ///
    /// Files inside the zip's own directory, such as the database dumps, are named relative to
    /// that directory. Other files are named relative to `relative_path` when they're inside it,
    /// or else by their absolute path without the leading separator.
    ///
    /// # Errors
    ///
    /// Fails when the zip can't be written or a file can't be read.
    pub fn create_for_manifest(manifest: &Manifest, path_to_zip: &str, config: &Config) -> laravel::Result<Self> {
        let relative_path = config
            .backup
            .source
            .files
            .relative_path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .filter(|path| !path.is_empty())
            .map(|path| format!("{}{MAIN_SEPARATOR}", path.trim_end_matches(MAIN_SEPARATOR)));

        let mut entries = Vec::new();
        let mut file_count = 0;
        manifest.each_file(&mut |file| {
            file_count += 1;
            let name = name_of_file_in_zip(&file, path_to_zip, relative_path.as_deref());
            let name = name.trim_start_matches(MAIN_SEPARATOR).to_owned();

            if file.is_dir() {
                entries.push(Entry::Directory(name.clone()));
            }

            if file.is_file() {
                entries.push(Entry::File { source: file, name });
            }

            Ok(())
        })?;

        let password = config.backup.password.clone();
        let encryption = password.as_ref().and_then(|_| config.backup.encryption.algorithm());

        let file = File::create(path_to_zip).map_err(|error| {
            BackupFailed::from(laravel::Error::msg(format!(
                "Failed to open zip file at '{path_to_zip}'. ZipArchive error code: {error}"
            )))
        })?;
        let mut writer = zip::ZipWriter::new(BufWriter::new(file));

        // A later file with a name already in the zip replaces it, as `ZipArchive::addFile` does,
        // and a directory that's already in the zip is skipped, as `addEmptyDir` does...
        let mut last_file = HashMap::new();
        for (index, entry) in entries.iter().enumerate() {
            if let Entry::File { name, .. } = entry {
                last_file.insert(name.clone(), index);
            }
        }
        let mut directories = std::collections::HashSet::new();

        let (method, level) = compression(
            config.backup.destination.compression_method,
            config.backup.destination.compression_level,
        );

        for (index, entry) in entries.iter().enumerate() {
            match entry {
                Entry::Directory(name) => {
                    if directories.insert(name.clone()) {
                        writer
                            .add_directory(name.as_str(), SimpleFileOptions::default())
                            .map_err(zip_error)?;
                    }
                }
                Entry::File { source, name } => {
                    if last_file.get(name) != Some(&index) {
                        continue;
                    }

                    let mut input = File::open(source)?;
                    let metadata = input.metadata()?;
                    let mut options = SimpleFileOptions::default()
                        .compression_method(method)
                        .compression_level(level)
                        .large_file(metadata.len() >= u64::from(u32::MAX));

                    if let Some(modified) = metadata.modified().ok().and_then(zip_time) {
                        options = options.last_modified_time(modified);
                    }

                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        options = options.unix_permissions(metadata.permissions().mode());
                    }

                    let options = match (encryption, &password) {
                        (Some(mode), Some(password)) => options.with_aes_encryption(mode, password),
                        _ => options,
                    };

                    writer.start_file(name.as_str(), options).map_err(|error| {
                        if encryption.is_some() {
                            BackupFailed::from(laravel::Error::msg(format!(
                                "Failed to set encryption for '{name}' in zip file at '{path_to_zip}'."
                            )))
                            .into()
                        } else {
                            zip_error(error)
                        }
                    })?;
                    io::copy(&mut input, &mut writer)?;
                }
            }
        }

        let mut inner = writer.finish().map_err(zip_error)?;
        io::Write::flush(&mut inner)?;

        Ok(Self {
            path: path_to_zip.to_owned(),
            file_count,
        })
    }

    /// The zip's path.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The zip's size in bytes, or `0` when it has no files.
    pub fn size(&self) -> f64 {
        if self.file_count == 0 {
            return 0.0;
        }

        std::fs::metadata(&self.path).map_or(0.0, |metadata| metadata.len() as f64)
    }

    /// The zip's size, such as `1.5 MB`.
    pub fn human_readable_size(&self) -> String {
        Format::human_readable_size(self.size())
    }

    /// The number of manifest entries the zip was built from.
    pub fn count(&self) -> usize {
        self.file_count
    }
}

/// `Zip::determineNameOfFileInZip`.
fn name_of_file_in_zip(file: &Path, path_to_zip: &str, relative_path: Option<&str>) -> String {
    let file = file.to_string_lossy();
    let file_directory = format!("{}{MAIN_SEPARATOR}", dirname(&file));
    let zip_directory = format!("{}{MAIN_SEPARATOR}", dirname(path_to_zip));

    if file_directory.starts_with(&zip_directory) {
        return file[zip_directory.len()..].to_owned();
    }

    if let Some(relative_path) = relative_path
        && relative_path != MAIN_SEPARATOR.to_string()
        && file_directory.starts_with(relative_path)
    {
        return file[relative_path.len()..].to_owned();
    }

    file.into_owned()
}

/// PHP's `pathinfo($path, PATHINFO_DIRNAME)`.
fn dirname(path: &str) -> &str {
    match path.rfind(MAIN_SEPARATOR) {
        Some(0) => "",
        Some(index) => &path[..index],
        None => ".",
    }
}

fn compression(method: CompressionMethod, level: u8) -> (zip::CompressionMethod, Option<i64>) {
    let method = match method {
        CompressionMethod::Default | CompressionMethod::Deflate => zip::CompressionMethod::Deflated,
        CompressionMethod::Store => return (zip::CompressionMethod::Stored, None),
        CompressionMethod::Bzip2 => zip::CompressionMethod::Bzip2,
        CompressionMethod::Xz => zip::CompressionMethod::Xz,
        CompressionMethod::Zstd => zip::CompressionMethod::Zstd,
    };

    // libzip reads a level of 0 as the algorithm's default...
    let level = (level > 0).then_some(i64::from(level));

    (method, level)
}

fn zip_time(modified: std::time::SystemTime) -> Option<zip::DateTime> {
    let timestamp = laravel::time::Timestamp::try_from(modified).ok()?;
    let local = timestamp.to_zoned_datetime(laravel::time::tz::TimeZone::system());

    zip::DateTime::from_date_and_time(
        u16::try_from(local.year()).ok()?,
        u8::try_from(local.month()).ok()?,
        u8::try_from(local.day()).ok()?,
        u8::try_from(local.hour()).ok()?,
        u8::try_from(local.minute()).ok()?,
        u8::try_from(local.second()).ok()?,
    )
    .ok()
}

fn zip_error(error: zip::result::ZipError) -> laravel::Error {
    laravel::Error::msg(error.to_string())
}

/// Counts the entries of a zip: `ZipArchive::numFiles`.
pub(crate) fn count_entries(path: &str) -> Result<usize, zip::result::ZipError> {
    let file = File::open(path)?;
    let archive = zip::ZipArchive::new(file)?;

    Ok(archive.len())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{dirname, name_of_file_in_zip};

    #[test]
    fn it_names_files_like_the_php_package() {
        assert_eq!(dirname("/tmp/temp/backup.zip"), "/tmp/temp");
        assert_eq!(
            name_of_file_in_zip(Path::new("/tmp/temp/db-dumps/sqlite.sql"), "/tmp/temp/a.zip", None),
            "db-dumps/sqlite.sql"
        );
        assert_eq!(
            name_of_file_in_zip(Path::new("/app/src/main.rs"), "/tmp/temp/a.zip", Some("/app/")),
            "src/main.rs"
        );
        assert_eq!(
            name_of_file_in_zip(Path::new("/app/src/main.rs"), "/tmp/temp/a.zip", Some("/")),
            "/app/src/main.rs"
        );
        assert_eq!(
            name_of_file_in_zip(Path::new("/app/src/main.rs"), "/tmp/temp/a.zip", None),
            "/app/src/main.rs"
        );
    }
}
