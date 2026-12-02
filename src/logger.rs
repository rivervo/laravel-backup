//! `Spatie\Backup\Support\BackupLogger` and the `backupLogger()` helper.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use crate::config::LogChannel;

type Listener = (usize, Arc<dyn Fn(&str, &str) + Send + Sync>);

/// Logs the backup activity messages, and passes them to listeners, such as the running command,
/// which prints them.
///
/// Messages go to the application's log through `tracing`, with the `laravel_backup` target and
/// a `[backup]` prefix, unless [`log_channel`](crate::Config::log_channel) is
/// [`LogChannel::Disabled`].
#[derive(Clone, Default)]
pub struct BackupLogger {
    inner: Arc<Inner>,
}

#[derive(Default)]
struct Inner {
    listeners: Mutex<Vec<Listener>>,
    next_id: std::sync::atomic::AtomicUsize,
}

impl fmt::Debug for BackupLogger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BackupLogger").finish_non_exhaustive()
    }
}

impl BackupLogger {
    /// Calls `listener` with the level (`info`, `warning`, or `error`) and the message of every
    /// message logged from now on: `onMessage`.
    pub fn on_message(&self, listener: impl Fn(&str, &str) + Send + Sync + 'static) {
        self.listen(listener);
    }

    /// Adds a listener, and returns the ID that [`forget`](Self::forget) takes.
    pub fn listen(&self, listener: impl Fn(&str, &str) + Send + Sync + 'static) -> usize {
        let id = self.inner.next_id.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.inner
            .listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((id, Arc::new(listener)));
        id
    }

    /// Removes the listener that [`listen`](Self::listen) returned this ID for.
    pub fn forget(&self, id: usize) {
        self.inner
            .listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(listener, _)| *listener != id);
    }

    /// Removes every listener: `clearListeners`.
    pub fn clear_listeners(&self) {
        self.inner
            .listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Logs an informational message.
    pub fn info(&self, message: impl AsRef<str>) {
        self.log("info", message.as_ref());
    }

    /// Logs an error.
    pub fn error(&self, message: impl AsRef<str>) {
        self.log("error", message.as_ref());
    }

    /// Logs a comment, at the `info` level.
    pub fn comment(&self, message: impl AsRef<str>) {
        self.log("info", message.as_ref());
    }

    /// Logs a warning.
    pub fn warn(&self, message: impl AsRef<str>) {
        self.log("warning", message.as_ref());
    }

    fn log(&self, level: &str, message: &str) {
        let listeners = self
            .inner
            .listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        for (_, listener) in listeners {
            listener(level, message);
        }

        if crate::state::log_channel() == LogChannel::Disabled {
            return;
        }

        match level {
            "error" => tracing::error!(target: "laravel_backup", "[backup] {message}"),
            "warning" => tracing::warn!(target: "laravel_backup", "[backup] {message}"),
            _ => tracing::info!(target: "laravel_backup", "[backup] {message}"),
        }
    }
}

/// The application's [`BackupLogger`]: the PHP package's `backupLogger()` helper.
///
/// # Panics
///
/// Panics outside an application context, or when the backup service provider isn't registered.
#[track_caller]
pub fn backup_logger() -> BackupLogger {
    laravel::config()
        .get::<BackupLogger>()
        .cloned()
        .expect("register `laravel_backup::BackupServiceProvider` to use the backup logger")
}
