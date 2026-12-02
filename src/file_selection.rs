//! `Spatie\Backup\Tasks\Backup\FileSelection`: the files and directories a backup includes.

use std::io;
use std::path::{Path, PathBuf};

use crate::logger::backup_logger;

/// The files and directories to back up, and the ones to leave out.
///
/// Like Symfony's Finder in the PHP package, the selection lists every file and directory below
/// the included directories, including dot files and version control directories. Included files
/// are listed as they are; the exclusions apply to what is found in the included directories.
#[derive(Debug, Clone, Default)]
pub struct FileSelection {
    include: Vec<PathBuf>,
    exclude: Vec<PathBuf>,
    follow_links: bool,
    ignore_unreadable_dirs: bool,
}

#[derive(Debug, Clone)]
struct Exclusion {
    path: PathBuf,
    prefix: String,
    is_file: bool,
}

impl FileSelection {
    /// `FileSelection::create($includeFilesAndDirectories)`.
    pub fn create<I, P>(include: I) -> Self
    where
        I: IntoIterator<Item = P>,
        P: Into<PathBuf>,
    {
        Self {
            include: include.into_iter().map(Into::into).collect(),
            ..Self::default()
        }
    }

    /// Leaves these files and directories out. A path may contain `*` wildcards, which also match
    /// dot files. Paths that don't exist are ignored.
    pub fn exclude_files_from<I, P>(&mut self, paths: I) -> &mut Self
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        for path in paths {
            let path = path.as_ref();
            if path.as_os_str().is_empty() {
                continue;
            }
            for matching in matching_paths(path) {
                if let Ok(real) = std::fs::canonicalize(&matching) {
                    self.exclude.push(real);
                }
            }
        }

        self
    }

    /// Whether symlinked directories are descended into.
    pub fn should_follow_links(&mut self, follow_links: bool) -> &mut Self {
        self.follow_links = follow_links;
        self
    }

    /// Whether directories that can't be read are skipped, instead of failing the backup.
    pub fn should_ignore_unreadable_dirs(&mut self, ignore: bool) -> &mut Self {
        self.ignore_unreadable_dirs = ignore;
        self
    }

    /// The excluded paths, resolved.
    pub fn excluded(&self) -> &[PathBuf] {
        &self.exclude
    }

    /// Lists the selected files and directories, calling `each` with every path in order.
    ///
    /// # Errors
    ///
    /// Fails when `each` fails, or when a directory can't be read and unreadable directories
    /// aren't ignored.
    pub fn select(&self, each: &mut dyn FnMut(PathBuf) -> io::Result<()>) -> io::Result<()> {
        if self.include.is_empty() {
            return Ok(());
        }

        for file in self.include.iter().filter(|path| path.is_file()) {
            each(file.clone())?;
        }

        let directories = self.included_directories();
        if directories.is_empty() {
            return Ok(());
        }

        let exclusions = self.resolve_exclusions();

        for directory in directories {
            let root = normalize_dir(&directory);
            self.walk(&root, &exclusions, each)?;
        }

        Ok(())
    }

    /// Collects every selected path.
    ///
    /// # Errors
    ///
    /// Fails when a directory can't be read and unreadable directories aren't ignored.
    pub fn selected_files(&self) -> io::Result<Vec<PathBuf>> {
        let mut files = Vec::new();
        self.select(&mut |path| {
            files.push(path);
            Ok(())
        })?;

        Ok(files)
    }

    fn included_directories(&self) -> Vec<PathBuf> {
        self.include
            .iter()
            .filter(|path| {
                if path.is_file() {
                    return false;
                }

                if !path.exists() {
                    backup_logger().warn(format!("Include path `{}` does not exist, skipping.", path.display()));

                    return false;
                }

                true
            })
            .cloned()
            .collect()
    }

    fn resolve_exclusions(&self) -> Vec<Exclusion> {
        self.exclude
            .iter()
            .map(|path| {
                let mut prefix = path.to_string_lossy().into_owned();
                if path.is_dir() {
                    prefix.push(std::path::MAIN_SEPARATOR);
                }

                Exclusion {
                    path: path.clone(),
                    prefix,
                    is_file: path.is_file(),
                }
            })
            .collect()
    }

    fn walk(
        &self,
        directory: &Path,
        exclusions: &[Exclusion],
        each: &mut dyn FnMut(PathBuf) -> io::Result<()>,
    ) -> io::Result<()> {
        let entries = match std::fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(_) if self.ignore_unreadable_dirs => return Ok(()),
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!("Unable to read directory \"{}\": {error}", directory.display()),
                ));
            }
        };

        let mut names = entries
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<io::Result<Vec<_>>>()?;
        names.sort();

        for name in names {
            let path = directory.join(name);

            if !should_exclude(&path, exclusions) {
                each(path.clone())?;
            }

            let descend = match std::fs::symlink_metadata(&path) {
                Ok(metadata) if metadata.file_type().is_symlink() => self.follow_links && path.is_dir(),
                Ok(metadata) => metadata.is_dir(),
                Err(_) => false,
            };

            if descend {
                self.walk(&path, exclusions, each)?;
            }
        }

        Ok(())
    }
}

/// `FileSelection::shouldExclude`: compares the real path of `path` with the exclusions.
fn should_exclude(path: &Path, exclusions: &[Exclusion]) -> bool {
    let real = std::fs::canonicalize(path).unwrap_or_default();
    let mut text = real.to_string_lossy().into_owned();
    if !text.is_empty() && real.is_dir() {
        text.push(std::path::MAIN_SEPARATOR);
    }

    for exclusion in exclusions {
        if text.starts_with(&exclusion.prefix) {
            if real != exclusion.path && exclusion.is_file {
                continue;
            }

            return true;
        }
    }

    false
}

/// Finder's `normalizeDir`: drops trailing separators, except for the root.
fn normalize_dir(directory: &Path) -> PathBuf {
    let text = directory.to_string_lossy();
    let trimmed = text.trim_end_matches(std::path::MAIN_SEPARATOR);

    if trimmed.is_empty() {
        directory.to_path_buf()
    } else {
        PathBuf::from(trimmed)
    }
}

/// `FileSelection::getMatchingPaths`: a `*` also matches names that start with a dot, as PHP's
/// `glob` with `GLOB_BRACE` and `{.[!.],}*` does.
fn matching_paths(path: &Path) -> Vec<PathBuf> {
    let pattern = path.to_string_lossy();
    let options = glob::MatchOptions {
        case_sensitive: true,
        require_literal_separator: true,
        require_literal_leading_dot: !pattern.contains('*'),
    };

    match glob::glob_with(&pattern, options) {
        Ok(paths) => paths.filter_map(Result::ok).collect(),
        Err(_) => Vec::new(),
    }
}
