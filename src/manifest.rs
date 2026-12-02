//! `Spatie\Backup\Tasks\Backup\Manifest`: the list of paths that go into the zip, one per line.

use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

/// A file that lists the paths of a backup, one per line.
///
/// Listeners of [`BackupManifestWasCreated`](crate::events::BackupManifestWasCreated) add files to
/// the backup with [`add_files`](Self::add_files).
#[derive(Debug, Clone)]
pub struct Manifest {
    path: PathBuf,
}

impl Manifest {
    /// Creates the manifest file, or keeps an existing one: `Manifest::create($manifestPath)`.
    ///
    /// # Errors
    ///
    /// Fails when the file can't be created.
    pub fn create(path: impl Into<PathBuf>) -> io::Result<Self> {
        let path = path.into();
        OpenOptions::new().create(true).append(true).open(&path)?;

        Ok(Self { path })
    }

    /// The manifest file's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends paths, in order. Empty paths and `0` are skipped, as PHP's `empty()` skips them,
    /// and the file is only opened when there's a path to write.
    ///
    /// # Errors
    ///
    /// Fails when the file can't be opened or written. The paths written before stay written.
    pub fn add_files<I, P>(&self, paths: I) -> io::Result<&Self>
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        let mut file: Option<File> = None;

        for path in paths {
            let path = path.as_ref();
            if is_empty(path) {
                continue;
            }

            let handle = match &mut file {
                Some(handle) => handle,
                None => file.insert(OpenOptions::new().append(true).create(true).open(&self.path).map_err(
                    |error| {
                        io::Error::new(
                            error.kind(),
                            format!("Could not open manifest file at `{}`.", self.path.display()),
                        )
                    },
                )?),
            };

            let mut line = path_bytes(path);
            line.push(b'\n');
            handle.write_all(&line).map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!("Could not write manifest file at `{}`.", self.path.display()),
                )
            })?;
        }

        if let Some(mut handle) = file {
            handle.flush().map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!("Could not close manifest file at `{}`.", self.path.display()),
                )
            })?;
        }

        Ok(self)
    }

    /// Every path in the manifest, in order, without blank lines.
    ///
    /// # Errors
    ///
    /// Fails when the file can't be read.
    pub fn files(&self) -> io::Result<Vec<PathBuf>> {
        let mut files = Vec::new();
        self.each_file(&mut |path| {
            files.push(path);
            Ok(())
        })?;

        Ok(files)
    }

    /// Calls `each` with every path in the manifest, in order, without blank lines.
    ///
    /// # Errors
    ///
    /// Fails when the file can't be read, or when `each` fails.
    pub fn each_file(&self, each: &mut dyn FnMut(PathBuf) -> io::Result<()>) -> io::Result<()> {
        let mut reader = BufReader::new(File::open(&self.path)?);
        let mut line = Vec::new();

        loop {
            line.clear();
            if reader.read_until(b'\n', &mut line)? == 0 {
                return Ok(());
            }

            let trimmed = line.trim_ascii();
            if !trimmed.is_empty() {
                each(bytes_path(trimmed))?;
            }
        }
    }

    /// The number of paths in the manifest.
    ///
    /// # Errors
    ///
    /// Fails when the file can't be read.
    pub fn count(&self) -> io::Result<usize> {
        let contents = std::fs::read(&self.path)?;
        if contents.is_empty() {
            return Ok(0);
        }

        let lines = contents.iter().filter(|byte| **byte == b'\n').count();

        Ok(if contents.ends_with(b"\n") { lines } else { lines + 1 })
    }
}

fn is_empty(path: &Path) -> bool {
    let bytes = path_bytes(path);

    bytes.is_empty() || bytes == b"0"
}

#[cfg(unix)]
fn path_bytes(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;

    path.as_os_str().as_bytes().to_vec()
}

#[cfg(not(unix))]
fn path_bytes(path: &Path) -> Vec<u8> {
    path.to_string_lossy().as_bytes().to_vec()
}

#[cfg(unix)]
fn bytes_path(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;

    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

#[cfg(not(unix))]
fn bytes_path(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}
