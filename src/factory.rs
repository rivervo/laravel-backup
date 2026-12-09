//! `Spatie\Backup\Tasks\Backup\DbDumperFactory`: a dumper for each configured database
//! connection.

use laravel::config::database::{ConnectionConfig, Host, Source};

use crate::config::DumpConfig;
use crate::dumper::DbDumper;
use crate::errors::{CannotCreateDbDumper, DumpFailed};

/// Creates database dumpers from the application's database connections.
pub struct DbDumperFactory;

impl DbDumperFactory {
    /// A dumper for the connection named `connection`, set up from its URL and from its
    /// [`dump`](crate::SourceConfig::dump) settings: `DbDumperFactory::createFromConnection`.
    ///
    /// The driver comes from the URL's scheme (`mysql`, `mariadb`, `postgres`, `sqlite`, or
    /// `mongodb`), unless the provider [adds a dumper](crate::BackupServiceProvider::dumper) for
    /// it. A connection with read hosts is dumped from its first read host.
    ///
    /// # Errors
    ///
    /// Fails when the connection doesn't exist, its driver isn't supported, or its URL can't be
    /// read.
    pub fn create_from_connection(connection: &str) -> laravel::Result<DbDumper> {
        let config = laravel::config();
        let Some(connection_config) = config.database.connections.get(connection) else {
            return Err(CannotCreateDbDumper::unsupported_driver(connection).into());
        };

        let Some(mut url) = source_url(connection_config) else {
            return Err(CannotCreateDbDumper::unsupported_driver(connection).into());
        };

        if let Some(read) = &connection_config.read
            && let Some(host) = read.hosts.first()
        {
            match host {
                Host::Url(read_url) => url = read_url.clone(),
                Host::Address(address) => url = replace_host(&url, address),
            }
        }

        let parsed = ParsedUrl::parse(&url);
        let driver = parsed.driver.clone();
        let base_path = config.app.base_path.clone();
        drop(config);

        let dump = crate::state::config()
            .backup
            .source
            .dump
            .get(connection)
            .cloned()
            .unwrap_or_default();

        let mut dumper = Self::for_driver(&driver)?
            .set_host(parsed.host.clone().unwrap_or_default())
            .set_db_name(match &parsed.database {
                Some(database) if driver == "sqlite" && !database.starts_with('/') && !database.starts_with(':') => {
                    base_path.join(database).to_string_lossy().into_owned()
                }
                Some(database) => database.clone(),
                None => String::new(),
            })
            .set_user_name(parsed.username.clone().unwrap_or_default())
            .set_password(parsed.password.clone().unwrap_or_default());

        if matches!(driver.as_str(), "mysql" | "mariadb") {
            dumper = dumper
                .set_skip_ssl(dump.skip_ssl)
                .set_default_character_set(parsed.query("charset").unwrap_or_default())
                .set_gtid_purged(dump.mysql_gtid_purged.clone().unwrap_or_else(|| "AUTO".into()));
        }

        if driver == "mongodb" {
            dumper = dumper.set_authentication_database(dump.mongodb_user_auth.clone().unwrap_or_default());
        }

        if let Some(port) = parsed.port.filter(|port| *port >= 1) {
            dumper = dumper.set_port(port);
        }

        dumper = Self::process_extra_dump_parameters(&dump, dumper)?;

        if let Some(socket) = parsed.query("socket").or_else(|| parsed.query("unix_socket")) {
            dumper = dumper.set_socket(socket);
        }

        Ok(dumper)
    }

    fn for_driver(driver: &str) -> laravel::Result<DbDumper> {
        let driver = driver.to_lowercase();

        if let Some(factory) = crate::state::state().dumpers.get(&driver) {
            return Ok(factory());
        }

        match driver.as_str() {
            "mysql" => Ok(DbDumper::mysql()),
            "mariadb" => Ok(DbDumper::mariadb()),
            "pgsql" => Ok(DbDumper::postgresql()),
            "sqlite" => Ok(DbDumper::sqlite()),
            "mongodb" => Ok(DbDumper::mongodb()),
            _ => Err(CannotCreateDbDumper::unsupported_driver(&driver).into()),
        }
    }

    /// Calls the dumper's setters for the connection's `dump` settings:
    /// `processExtraDumpParameters`.
    fn process_extra_dump_parameters(dump: &DumpConfig, mut dumper: DbDumper) -> Result<DbDumper, DumpFailed> {
        if let Some(path) = &dump.dump_binary_path {
            dumper = dumper.set_dump_binary_path(path);
        }
        if let Some(timeout) = dump.timeout {
            dumper = dumper.set_timeout(timeout);
        }
        if let Some(url) = &dump.database_url {
            dumper = dumper.set_database_url(url);
        }
        if let Some(db_name) = &dump.db_name {
            dumper = dumper.set_db_name(db_name);
        }
        if let Some(user_name) = &dump.user_name {
            dumper = dumper.set_user_name(user_name);
        }
        if let Some(password) = &dump.password {
            dumper = dumper.set_password(password);
        }
        if let Some(host) = &dump.host {
            dumper = dumper.set_host(host);
        }
        if let Some(port) = dump.port {
            dumper = dumper.set_port(port);
        }
        if let Some(socket) = &dump.socket {
            dumper = dumper.set_socket(socket);
        }
        if !dump.include_tables.is_empty() {
            dumper = dumper.include_tables(dump.include_tables.clone())?;
        }
        if !dump.exclude_tables.is_empty() {
            dumper = dumper.exclude_tables(dump.exclude_tables.clone())?;
        }
        for option in &dump.add_extra_option {
            dumper = dumper.add_extra_option(option);
        }
        for option in &dump.add_extra_option_after_db_name {
            dumper = dumper.add_extra_option_after_db_name(option);
        }
        if dump.do_not_create_tables {
            dumper = dumper.do_not_create_tables();
        }
        if dump.do_not_dump_data {
            dumper = dumper.do_not_dump_data();
        }
        if dump.use_inserts {
            dumper = dumper.use_inserts();
        }
        if let Some(collection) = &dump.collection {
            dumper = dumper.set_collection(collection);
        }

        if matches!(
            dumper.kind(),
            crate::dumper::DumperKind::MySql | crate::dumper::DumperKind::MariaDb
        ) {
            if let Some(flag) = &dump.ssl_flag {
                dumper = dumper.set_ssl_flag(flag);
            }
            if let Some(skip) = dump.skip_comments {
                dumper = dumper.skip_comments(skip);
            }
            if let Some(use_them) = dump.use_extended_inserts {
                dumper = dumper.use_extended_inserts(use_them);
            }
            if let Some(single) = dump.use_single_transaction {
                dumper = dumper.use_single_transaction(single);
            }
            if let Some(skip) = dump.skip_lock_tables {
                dumper = dumper.skip_lock_tables(skip);
            }
            if dump.do_not_use_column_statistics {
                dumper = dumper.do_not_use_column_statistics();
            }
            if let Some(quick) = dump.use_quick {
                dumper = dumper.use_quick(quick);
            }
            if let Some(charset) = &dump.default_character_set {
                dumper = dumper.set_default_character_set(charset);
            }
            if let Some(skip) = dump.skip_auto_increment {
                dumper = dumper.skip_auto_increment(skip);
            }
            if dump.include_routines {
                dumper = dumper.include_routines();
            }
            if !dump.exclude_tables_data.is_empty() {
                dumper = dumper.exclude_tables_data(dump.exclude_tables_data.clone());
            }
            if dump.use_append_mode {
                dumper = dumper.use_append_mode()?;
            }
            if dump.without_sandbox_mode && matches!(dumper.kind(), crate::dumper::DumperKind::MariaDb) {
                dumper = dumper.without_sandbox_mode();
            }
        }

        Ok(dumper)
    }
}

/// The connection's URL. Connections set up with typed options (`PostgresOptions` and the like) have no URL to read.
fn source_url(connection: &ConnectionConfig) -> Option<String> {
    match &connection.source {
        Source::Url(url) => Some(url.clone()),
        #[allow(unreachable_patterns)]
        _ => None,
    }
}

/// Replaces the host (and the port, when the address has one) of a URL, as a read host does.
fn replace_host(url: &str, address: &str) -> String {
    let Ok(mut parsed) = url::Url::parse(url) else {
        return url.to_owned();
    };

    let (host, port) = split_address(address);
    if parsed.set_host(Some(host)).is_err() {
        return url.to_owned();
    }
    if let Some(port) = port {
        let _ = parsed.set_port(Some(port));
    }

    parsed.to_string()
}

fn split_address(address: &str) -> (&str, Option<u16>) {
    if let Some(rest) = address.strip_prefix('[')
        && let Some((host, after)) = rest.split_once(']')
    {
        return (host, after.strip_prefix(':').and_then(|port| port.parse().ok()));
    }

    match address.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => (host, port.parse().ok()),
        _ => (address, None),
    }
}

/// The parts of a database URL that the dumper reads: Laravel's `ConfigurationUrlParser` and
/// db-dumper's `DsnParser`.
#[derive(Debug, Clone, Default)]
pub(crate) struct ParsedUrl {
    pub driver: String,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub database: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub query: Vec<(String, String)>,
}

impl ParsedUrl {
    pub(crate) fn parse(url: &str) -> Self {
        let decode = |value: &str| {
            percent_encoding::percent_decode_str(value)
                .decode_utf8_lossy()
                .into_owned()
        };

        let Some((scheme, rest)) = url.split_once(':') else {
            return Self::default();
        };
        let driver = match scheme.to_lowercase().as_str() {
            "postgres" | "postgresql" | "pgsql" => "pgsql".to_owned(),
            "mongodb" | "mongodb+srv" => "mongodb".to_owned(),
            other => other.to_owned(),
        };

        let (without_query, query) = match rest.split_once('?') {
            Some((before, query)) => (before, query),
            None => (rest, ""),
        };
        let query = query
            .split('&')
            .filter(|pair| !pair.is_empty())
            .map(|pair| match pair.split_once('=') {
                Some((key, value)) => (decode(key), decode(value)),
                None => (decode(pair), String::new()),
            })
            .collect::<Vec<_>>();

        if driver == "sqlite" {
            let path = without_query.strip_prefix("//").unwrap_or(without_query);
            let database = Some(decode(path)).filter(|path| !path.is_empty());

            return Self {
                driver,
                database,
                query,
                ..Self::default()
            };
        }

        let authority_and_path = without_query.strip_prefix("//").unwrap_or(without_query);
        let (authority, path) = match authority_and_path.find('/') {
            Some(index) => (&authority_and_path[..index], &authority_and_path[index + 1..]),
            None => (authority_and_path, ""),
        };
        let (credentials, host_port) = match authority.rsplit_once('@') {
            Some((credentials, host_port)) => (Some(credentials), host_port),
            None => (None, authority),
        };
        let (username, password) = match credentials {
            Some(credentials) => match credentials.split_once(':') {
                Some((user, password)) => (Some(decode(user)), Some(decode(password))),
                None => (Some(decode(credentials)), None),
            },
            None => (None, None),
        };
        // A MongoDB URL may list several hosts; the first one is dumped...
        let first_host = host_port.split(',').next().unwrap_or_default();
        let (host, port) = split_address(first_host);

        let mut parsed = Self {
            driver,
            host: Some(decode(host)).filter(|host| !host.is_empty()),
            port,
            database: Some(decode(path)).filter(|path| !path.is_empty()),
            username,
            password,
            query,
        };

        if parsed.host.is_none() {
            parsed.host = parsed.query("host");
        }

        parsed
    }

    pub(crate) fn query(&self, key: &str) -> Option<String> {
        self.query
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::ParsedUrl;

    #[test]
    fn it_parses_database_urls() {
        let url = ParsedUrl::parse("mysql://user:p%40ss@db.example.com:3307/shop?charset=utf8mb4");
        assert_eq!(url.driver, "mysql");
        assert_eq!(url.host.as_deref(), Some("db.example.com"));
        assert_eq!(url.port, Some(3307));
        assert_eq!(url.database.as_deref(), Some("shop"));
        assert_eq!(url.username.as_deref(), Some("user"));
        assert_eq!(url.password.as_deref(), Some("p@ss"));
        assert_eq!(url.query("charset").as_deref(), Some("utf8mb4"));

        let url = ParsedUrl::parse("postgres://postgres@127.0.0.1/laravel");
        assert_eq!(url.driver, "pgsql");
        assert_eq!(url.port, None);
        assert_eq!(url.password, None);

        let url = ParsedUrl::parse("sqlite://storage/app/database.sqlite?mode=rwc");
        assert_eq!(url.driver, "sqlite");
        assert_eq!(url.database.as_deref(), Some("storage/app/database.sqlite"));

        let url = ParsedUrl::parse("sqlite:///var/db/app.sqlite");
        assert_eq!(url.database.as_deref(), Some("/var/db/app.sqlite"));

        let url = ParsedUrl::parse("postgres://app@/app?host=/var/run/postgresql");
        assert_eq!(url.host.as_deref(), Some("/var/run/postgresql"));
    }
}
