//! The package's state in one application: the configuration `--config` selects, whether
//! notifications are sent, and the database dumpers the provider adds.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::config::{Config, LogChannel};
use crate::dumper::DbDumper;

pub(crate) type DumperFactory = Arc<dyn Fn() -> DbDumper + Send + Sync>;

pub(crate) struct State {
    active_config: Mutex<Option<Arc<Config>>>,
    notifications_enabled: AtomicBool,
    pub(crate) dumpers: BTreeMap<String, DumperFactory>,
}

impl State {
    pub(crate) fn new(dumpers: BTreeMap<String, DumperFactory>) -> Self {
        Self {
            active_config: Mutex::new(None),
            notifications_enabled: AtomicBool::new(true),
            dumpers,
        }
    }
}

pub(crate) fn state() -> Arc<State> {
    laravel::config()
        .get::<Arc<State>>()
        .cloned()
        .expect("register `laravel_backup::BackupServiceProvider` to back up")
}

/// The backup configuration in use: the one `--config` selected for this process, or else the
/// application's [`Config`] section.
///
/// # Panics
///
/// Panics outside an application context.
pub fn config() -> Arc<Config> {
    if let Some(config) = state()
        .active_config
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
    {
        return config;
    }

    Arc::new(laravel::config().section::<Config>().clone())
}

/// Makes `config` the backup configuration for the rest of this process, as `--config` does.
pub(crate) fn set_active_config(config: Config) {
    *state().active_config.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(config));
}

pub(crate) fn log_channel() -> LogChannel {
    config().log_channel
}

/// Turns the package's notifications off: `EventHandler::disable()`. The events are still
/// dispatched.
pub fn disable_notifications() {
    state().notifications_enabled.store(false, Ordering::SeqCst);
}

/// Turns the package's notifications back on: `EventHandler::enable()`.
pub fn enable_notifications() {
    state().notifications_enabled.store(true, Ordering::SeqCst);
}

pub(crate) fn notifications_enabled() -> bool {
    state().notifications_enabled.load(Ordering::SeqCst)
}
