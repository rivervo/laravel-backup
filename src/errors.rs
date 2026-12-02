//! The package's errors: `Spatie\Backup\Exceptions` in the PHP package.

use crate::destination::BackupDestination;

/// A backup failed: `BackupFailed`. It wraps the error that made it fail, and names the
/// destination when copying the zip to one destination failed.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{}", .previous)]
pub struct BackupFailed {
    /// The error that made the backup fail: `getPrevious()`.
    pub previous: laravel::Error,
    /// The disk and backup name of the destination the zip couldn't be copied to:
    /// `$backupDestination`.
    pub backup_destination: Option<(String, String)>,
}

impl BackupFailed {
    /// `BackupFailed::from($exception)`.
    pub fn from(error: impl Into<laravel::Error>) -> Self {
        Self {
            previous: error.into(),
            backup_destination: None,
        }
    }

    /// `->destination($backupDestination)`.
    #[must_use]
    pub fn destination(mut self, destination: &BackupDestination) -> Self {
        self.backup_destination = Some((destination.disk_name().to_owned(), destination.backup_name().to_owned()));
        self
    }
}

/// The zip couldn't be verified after it was created: `BackupVerificationFailed`.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct BackupVerificationFailed(pub String);

impl BackupVerificationFailed {
    pub(crate) fn could_not_open_zip(path: &str, error: impl std::fmt::Display) -> Self {
        Self(format!(
            "Backup verification failed: could not open the zip file at `{path}`. ZipArchive error code: {error}."
        ))
    }

    pub(crate) fn zip_is_empty(path: &str) -> Self {
        Self(format!(
            "Backup verification failed: the zip file at `{path}` is empty."
        ))
    }

    pub(crate) fn unexpected_file_count(expected: usize, actual: usize) -> Self {
        Self(format!(
            "Backup verification failed: expected {expected} files in the archive, but found {actual}."
        ))
    }
}

/// No database dumper can be made for a connection: `CannotCreateDbDumper`.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct CannotCreateDbDumper(pub String);

impl CannotCreateDbDumper {
    /// `CannotCreateDbDumper::unsupportedDriver($driver)`: lists the application's connections.
    pub fn unsupported_driver(driver: &str) -> Self {
        let names: Vec<String> = laravel::config()
            .database
            .connections
            .keys()
            .map(|name| format!("`{name}`"))
            .collect();

        Self(format!(
            "Cannot create a dumper for db driver `{driver}`. Use {}.",
            join_with_final(&names, ", ", " or ")
        ))
    }
}

/// `collect()->join($glue, $finalGlue)`.
pub(crate) fn join_with_final(items: &[String], glue: &str, final_glue: &str) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{}{final_glue}{last}", rest.join(glue)),
    }
}

/// A backup destination can't be written: `InvalidBackupDestination`.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct InvalidBackupDestination(pub String);

impl InvalidBackupDestination {
    /// `InvalidBackupDestination::diskNotSet($backupName)`.
    pub fn disk_not_set(backup_name: &str) -> Self {
        Self(format!("There is no disk set for the backup named `{backup_name}`."))
    }

    /// `InvalidBackupDestination::connectionError($diskName)`.
    pub fn connection_error(disk_name: &str) -> Self {
        Self(format!(
            "There is a connection error when trying to connect to disk named `{disk_name}`"
        ))
    }

    /// `InvalidBackupDestination::writeError($diskName)`.
    pub fn write_error(disk_name: &str) -> Self {
        Self(format!(
            "There was an error trying to write to disk named `{disk_name}`"
        ))
    }
}

/// A backup file can't be read or written: `InvalidBackupFile`.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct InvalidBackupFile(pub String);

impl InvalidBackupFile {
    /// `InvalidBackupFile::writeError($backupName)`.
    pub fn write_error(backup_name: &str) -> Self {
        Self(format!(
            "There has been an error writing file for the backup named `{backup_name}`."
        ))
    }

    /// `InvalidBackupFile::readError($backup)`.
    pub fn read_error(path: &str) -> Self {
        Self(format!("There has been an error reading the backup `{path}`"))
    }
}

/// A backup job can't run: `InvalidBackupJob`.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct InvalidBackupJob(pub String);

impl InvalidBackupJob {
    /// `InvalidBackupJob::noDestinationsSpecified()`.
    pub fn no_destinations_specified() -> Self {
        Self("A backup job cannot run without a destination to backup to!".into())
    }

    /// `InvalidBackupJob::destinationDoesNotExist($diskName)`.
    pub fn destination_does_not_exist(disk_name: &str) -> Self {
        Self(format!(
            "There is no backup destination with a disk named `{disk_name}`."
        ))
    }

    /// `InvalidBackupJob::noFilesToBeBackedUp()`.
    pub fn no_files_to_be_backed_up() -> Self {
        Self("There are no files to be backed up.".into())
    }
}

/// A command was called with options that can't go together: `InvalidCommand`.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct InvalidCommand(pub String);

impl InvalidCommand {
    /// `InvalidCommand::create($reason)`.
    pub fn create(reason: impl Into<String>) -> Self {
        Self(reason.into())
    }
}

/// The backup configuration is invalid: `InvalidConfig`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct InvalidConfig(pub String);

impl InvalidConfig {
    /// `InvalidConfig::invalidEmail($email)`.
    pub fn invalid_email(email: &str) -> Self {
        Self(format!("{email} is not a valid email address."))
    }

    /// `InvalidConfig::missingSender()`.
    pub fn missing_sender() -> Self {
        Self(
            "No sender email address specified. Make sure it's set in your config file or as `MAIL_FROM_ADDRESS` in your .env file."
                .into(),
        )
    }

    /// `InvalidConfig::integerMustBePositive($name)`.
    pub fn integer_must_be_positive(name: &str) -> Self {
        Self(format!("`{name}` must be a positive number."))
    }

    /// `InvalidConfig::integerMustBeBetween($name, $low, $high)`.
    pub fn integer_must_be_between(name: &str, low: i64, high: i64) -> Self {
        Self(format!("`{name}` must be between {low} and {high}."))
    }
}

/// A health check failed: `InvalidHealthCheck`. Health checks fail with it through
/// [`fail`](crate::fail), [`fail_if`](crate::fail_if), and [`fail_unless`](crate::fail_unless).
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct InvalidHealthCheck(pub String);

impl InvalidHealthCheck {
    /// `InvalidHealthCheck::because($message)`.
    pub fn because(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

/// A database dump couldn't be made: db-dumper's `CannotSetParameter`, `CannotStartDump`, and
/// `DumpFailed`.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct DumpFailed(pub String);

impl DumpFailed {
    /// `CannotSetParameter::conflictingParameters($name, $conflictName)`.
    pub fn conflicting_parameters(name: &str, conflict: &str) -> Self {
        Self(format!(
            "Cannot set `{name}` because it conflicts with parameter `{conflict}`."
        ))
    }

    /// `CannotStartDump::emptyParameter($name)`.
    pub fn empty_parameter(name: &str) -> Self {
        Self(format!("Parameter `{name}` cannot be empty."))
    }

    pub(crate) fn process(reason: &str, result: &laravel::process::ProcessResult) -> Self {
        let output = Some(result.output()).filter(|output| !output.is_empty());
        let error_output = Some(result.error_output()).filter(|output| !output.is_empty());
        let code = result.exit_code().map_or_else(String::new, |code| code.to_string());
        let text = result.exit_code().and_then(exit_code_text).unwrap_or("<no exit text>");

        Self(format!(
            "{reason}\n\nExitcode\n========\n{code}: {text}\n\nOutput\n======\n{}\n\nError Output\n============\n{}",
            output.as_deref().unwrap_or("<no output>"),
            error_output.as_deref().unwrap_or("<no output>"),
        ))
    }
}

/// Symfony Process's `$exitCodes` texts.
fn exit_code_text(code: i32) -> Option<&'static str> {
    Some(match code {
        0 => "OK",
        1 => "General error",
        2 => "Misuse of shell builtins",
        126 => "Invoked command cannot execute",
        127 => "Command not found",
        128 => "Invalid exit argument",
        129 => "Hangup",
        130 => "Interrupt",
        131 => "Quit and dump core",
        132 => "Illegal instruction",
        133 => "Trace/breakpoint trap",
        134 => "Process aborted",
        135 => "Bus error: \"access to undefined portion of memory object\"",
        136 => "Floating point exception: \"erroneous arithmetic operation\"",
        137 => "Kill (terminate immediately)",
        138 => "User-defined 1",
        139 => "Segmentation violation",
        140 => "User-defined 2",
        141 => "Write to pipe with no one reading",
        142 => "Signal raised by alarm",
        143 => "Termination (request to terminate)",
        145 => "Child process terminated, stopped (or continued*)",
        146 => "Continue if stopped",
        147 => "Stop executing temporarily",
        148 => "Terminal stop signal",
        149 => "Background process attempting to read from tty (\"in\")",
        150 => "Background process attempting to write to tty (\"out\")",
        151 => "Urgent data available on socket",
        152 => "CPU time limit exceeded",
        153 => "File size limit exceeded",
        154 => "Signal raised by timer counting virtual time: \"virtual timer expired\"",
        155 => "Profiling timer expired",
        157 => "Pollable event",
        159 => "Bad syscall",
        _ => return None,
    })
}

/// No notification can be sent for an event: `NotificationCouldNotBeSent`.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct NotificationCouldNotBeSent(pub String);
