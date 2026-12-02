//! The package's service provider: `BackupServiceProvider`.

use std::collections::BTreeMap;
use std::sync::Arc;

use laravel::config::{Config as AppConfig, Env};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;

use crate::config::{AlternateConfigs, Config};
use crate::dumper::DbDumper;
use crate::logger::BackupLogger;
use crate::state::{DumperFactory, State};

/// Registers the backup configuration, the `backup:*` commands, the notification listeners, and
/// the mail view.
///
/// ```ignore
/// use laravel_backup::BackupServiceProvider;
///
/// Application::configure()
///     .with_providers(|providers| {
///         providers.add(BackupServiceProvider::new());
///     })
/// ```
#[derive(Clone, Default)]
pub struct BackupServiceProvider {
    dumpers: BTreeMap<String, DumperFactory>,
}

impl BackupServiceProvider {
    /// The provider.
    pub fn new() -> Self {
        Self::default()
    }

    /// Dumps the connections of this driver (`mysql`, `mariadb`, `pgsql`, `sqlite`, `mongodb`, or
    /// a driver of your own) with the dumper `factory` returns: `DbDumperFactory::extend`.
    ///
    /// ```ignore
    /// use laravel_backup::{BackupServiceProvider, DbDumper};
    ///
    /// BackupServiceProvider::new().dumper("mysql", || DbDumper::mysql().set_dump_binary_path("/opt/mysql/bin"));
    /// ```
    #[must_use]
    pub fn dumper(mut self, driver: &str, factory: impl Fn() -> DbDumper + Send + Sync + 'static) -> Self {
        self.dumpers.insert(driver.to_lowercase(), Arc::new(factory));
        self
    }
}

impl ServiceProvider for BackupServiceProvider {
    fn config(&self, config: &mut AppConfig, env: &Env) {
        config.set(Config::from_env(env));
        config.set(AlternateConfigs::default());
        config.set(BackupLogger::default());
        config.set(Arc::new(State::new(self.dumpers.clone())));
    }

    fn register(&self, app: &mut Registrar) {
        app.views().namespace("backup", laravel::embed!("resources/views"));
        app.discover(env!("CARGO_CRATE_NAME"));

        crate::notifications::listen(app.events());
    }
}
