//! Database dumps: spatie/db-dumper 4.2, which the PHP package uses. Each dump shells out to
//! `mysqldump`, `mariadb-dump`, `pg_dump`, `sqlite3`, or `mongodump` through Laravel's process
//! API, with the same command lines.

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use laravel::process::{Process, ProcessResult};
use laravel::time::ToSpan;

use crate::errors::DumpFailed;

/// A compressor for database dumps: db-dumper's `Compressor`. The dump is piped through
/// [`use_command`](Self::use_command), and its file gets the extension
/// [`use_extension`](Self::use_extension).
pub trait Compressor: fmt::Debug + Send + Sync + 'static {
    /// The command the dump is piped through, such as `gzip`.
    fn use_command(&self) -> String;

    /// The extension of the compressed file, without a leading dot, such as `gz`.
    fn use_extension(&self) -> String;
}

/// Compresses dumps with `gzip`: `GzipCompressor`.
#[derive(Debug, Clone, Copy, Default)]
pub struct GzipCompressor;

impl Compressor for GzipCompressor {
    fn use_command(&self) -> String {
        "gzip".into()
    }

    fn use_extension(&self) -> String {
        "gz".into()
    }
}

/// Compresses dumps with `bzip2`: `Bzip2Compressor`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Bzip2Compressor;

impl Compressor for Bzip2Compressor {
    fn use_command(&self) -> String {
        "bzip2".into()
    }

    fn use_extension(&self) -> String {
        "bz2".into()
    }
}

/// A dumper of your own, for [`BackupServiceProvider::dumper`](crate::BackupServiceProvider::dumper)
/// with [`DbDumper::custom`]: a PHP class that extends `DbDumper`.
pub trait DumpDatabase: Send + Sync + 'static {
    /// The database type in the dump's file name, such as `mysql`: the lowercased class name in
    /// the PHP package.
    fn type_name(&self) -> String;

    /// Whether the dump is a MongoDB archive, whose file gets the `.archive` extension.
    fn is_mongodb(&self) -> bool {
        false
    }

    /// Dumps the database that `dumper` describes to `path`.
    fn dump_to_file<'a>(&'a self, dumper: &'a DbDumper, path: &'a Path) -> BoxFuture<'a, laravel::Result<()>>;
}

/// The kind of database a [`DbDumper`] dumps.
#[derive(Clone)]
pub enum DumperKind {
    /// `mysqldump`: `MySql`.
    MySql,
    /// `mariadb-dump`: `MariaDb`.
    MariaDb,
    /// `pg_dump`: `PostgreSql`.
    PostgreSql,
    /// `sqlite3`: `Sqlite`.
    Sqlite,
    /// `mongodump`: `MongoDb`.
    MongoDb,
    /// A dumper of your own.
    Custom(Arc<dyn DumpDatabase>),
}

impl fmt::Debug for DumperKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MySql => f.write_str("MySql"),
            Self::MariaDb => f.write_str("MariaDb"),
            Self::PostgreSql => f.write_str("PostgreSql"),
            Self::Sqlite => f.write_str("Sqlite"),
            Self::MongoDb => f.write_str("MongoDb"),
            Self::Custom(custom) => write!(f, "Custom({})", custom.type_name()),
        }
    }
}

/// Dumps one database to a file: db-dumper's `DbDumper` and its `MySql`, `MariaDb`, `PostgreSql`,
/// `Sqlite`, and `MongoDb` subclasses, with the same setters and defaults.
#[derive(Clone)]
pub struct DbDumper {
    kind: DumperKind,
    database_url: String,
    db_name: String,
    user_name: String,
    password: String,
    host: String,
    port: u16,
    socket: String,
    timeout: u64,
    dump_binary_path: String,
    include_tables: Vec<String>,
    exclude_tables: Vec<String>,
    extra_options: Vec<String>,
    extra_options_after_db_name: Vec<String>,
    append_mode: bool,
    create_tables: bool,
    include_data: bool,
    compressor: Option<Arc<dyn Compressor>>,
    // MySQL and MariaDB...
    skip_ssl: bool,
    ssl_flag: String,
    skip_comments: bool,
    use_extended_inserts: bool,
    use_single_transaction: bool,
    skip_lock_tables: bool,
    do_not_use_column_statistics: bool,
    use_quick: bool,
    default_character_set: String,
    db_name_was_set_as_extra_option: bool,
    all_databases_was_set_as_extra_option: bool,
    set_gtid_purged: String,
    skip_auto_increment: bool,
    include_routines: bool,
    exclude_tables_data: Vec<String>,
    with_sandbox_mode: bool,
    // PostgreSQL...
    use_inserts: bool,
    // MongoDB...
    collection: Option<String>,
    authentication_database: Option<String>,
}

impl fmt::Debug for DbDumper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DbDumper")
            .field("kind", &self.kind)
            .field("db_name", &self.db_name)
            .field("host", &self.host)
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

impl DbDumper {
    fn new(kind: DumperKind) -> Self {
        let port = match kind {
            DumperKind::MySql | DumperKind::MariaDb => 3306,
            DumperKind::MongoDb => 27017,
            _ => 5432,
        };
        let ssl_flag = if matches!(kind, DumperKind::MariaDb) {
            "skip-ssl"
        } else {
            ""
        };

        Self {
            kind,
            database_url: String::new(),
            db_name: String::new(),
            user_name: String::new(),
            password: String::new(),
            host: "localhost".into(),
            port,
            socket: String::new(),
            timeout: 0,
            dump_binary_path: String::new(),
            include_tables: Vec::new(),
            exclude_tables: Vec::new(),
            extra_options: Vec::new(),
            extra_options_after_db_name: Vec::new(),
            append_mode: false,
            create_tables: true,
            include_data: true,
            compressor: None,
            skip_ssl: false,
            ssl_flag: ssl_flag.into(),
            skip_comments: true,
            use_extended_inserts: true,
            use_single_transaction: false,
            skip_lock_tables: false,
            do_not_use_column_statistics: false,
            use_quick: false,
            default_character_set: String::new(),
            db_name_was_set_as_extra_option: false,
            all_databases_was_set_as_extra_option: false,
            set_gtid_purged: "AUTO".into(),
            skip_auto_increment: false,
            include_routines: false,
            exclude_tables_data: Vec::new(),
            with_sandbox_mode: true,
            use_inserts: false,
            collection: None,
            authentication_database: None,
        }
    }

    /// A MySQL dumper: `MySql::create()`.
    pub fn mysql() -> Self {
        Self::new(DumperKind::MySql)
    }

    /// A MariaDB dumper: `MariaDb::create()`.
    pub fn mariadb() -> Self {
        Self::new(DumperKind::MariaDb)
    }

    /// A PostgreSQL dumper: `PostgreSql::create()`.
    pub fn postgresql() -> Self {
        Self::new(DumperKind::PostgreSql)
    }

    /// A SQLite dumper: `Sqlite::create()`.
    pub fn sqlite() -> Self {
        Self::new(DumperKind::Sqlite)
    }

    /// A MongoDB dumper: `MongoDb::create()`.
    pub fn mongodb() -> Self {
        Self::new(DumperKind::MongoDb)
    }

    /// A dumper of your own.
    pub fn custom(dumper: impl DumpDatabase) -> Self {
        Self::new(DumperKind::Custom(Arc::new(dumper)))
    }

    /// The kind of database.
    pub fn kind(&self) -> &DumperKind {
        &self.kind
    }

    /// The database type in dump file names: the lowercased class name, such as `postgresql`.
    pub fn type_name(&self) -> String {
        match &self.kind {
            DumperKind::MySql => "mysql".into(),
            DumperKind::MariaDb => "mariadb".into(),
            DumperKind::PostgreSql => "postgresql".into(),
            DumperKind::Sqlite => "sqlite".into(),
            DumperKind::MongoDb => "mongodb".into(),
            DumperKind::Custom(custom) => custom.type_name().to_lowercase(),
        }
    }

    pub(crate) fn is_mongodb(&self) -> bool {
        match &self.kind {
            DumperKind::MongoDb => true,
            DumperKind::Custom(custom) => custom.is_mongodb(),
            _ => false,
        }
    }

    pub(crate) fn is_sqlite(&self) -> bool {
        matches!(self.kind, DumperKind::Sqlite)
    }

    fn is_mysql_like(&self) -> bool {
        matches!(self.kind, DumperKind::MySql | DumperKind::MariaDb)
    }

    /// `getDbName()`.
    pub fn db_name(&self) -> &str {
        &self.db_name
    }

    /// `setDbName()`.
    #[must_use]
    pub fn set_db_name(mut self, db_name: impl Into<String>) -> Self {
        self.db_name = db_name.into();
        self
    }

    /// `getDatabaseUrl()`.
    pub fn database_url(&self) -> &str {
        &self.database_url
    }

    /// `setDatabaseUrl()`: reads the host, port, database, user, and password from the URL.
    #[must_use]
    pub fn set_database_url(mut self, url: impl Into<String>) -> Self {
        self.database_url = url.into();
        let parsed = crate::factory::ParsedUrl::parse(&self.database_url);

        if let Some(host) = parsed.host.filter(|value| !value.is_empty() && value != "null") {
            self.host = host;
        }
        if let Some(port) = parsed.port {
            self.port = port;
        }
        if let Some(database) = parsed.database.filter(|value| !value.is_empty() && value != "null") {
            self.db_name = database;
        }
        if let Some(user) = parsed.username.filter(|value| !value.is_empty() && value != "null") {
            self.user_name = user;
        }
        if let Some(password) = parsed.password.filter(|value| !value.is_empty() && value != "null") {
            self.password = password;
        }

        self
    }

    /// `setUserName()`.
    #[must_use]
    pub fn set_user_name(mut self, user_name: impl Into<String>) -> Self {
        self.user_name = user_name.into();
        self
    }

    /// The user name.
    pub fn user_name(&self) -> &str {
        &self.user_name
    }

    /// `setPassword()`.
    #[must_use]
    pub fn set_password(mut self, password: impl Into<String>) -> Self {
        self.password = password.into();
        self
    }

    /// `setHost()`.
    #[must_use]
    pub fn set_host(mut self, host: impl Into<String>) -> Self {
        self.host = host.into();
        self
    }

    /// `getHost()`.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// `setPort()`.
    #[must_use]
    pub fn set_port(mut self, port: u16) -> Self {
        self.port = port;
        self
    }

    /// The port.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// `setSocket()`.
    #[must_use]
    pub fn set_socket(mut self, socket: impl Into<String>) -> Self {
        self.socket = socket.into();
        self
    }

    /// `setTimeout()`: seconds before the dump is stopped, or `0` for no limit.
    #[must_use]
    pub fn set_timeout(mut self, timeout: u64) -> Self {
        self.timeout = timeout;
        self
    }

    /// `setDumpBinaryPath()`: the directory of the dump binary.
    #[must_use]
    pub fn set_dump_binary_path(mut self, path: impl Into<String>) -> Self {
        let mut path = path.into();
        if !path.is_empty() && !path.ends_with('/') {
            path.push('/');
        }
        self.dump_binary_path = path;
        self
    }

    /// `getCompressorExtension()`: the compressor's extension, or nothing.
    pub fn compressor_extension(&self) -> String {
        self.compressor
            .as_ref()
            .map(|compressor| compressor.use_extension())
            .unwrap_or_default()
    }

    /// `useCompressor()`.
    ///
    /// # Errors
    ///
    /// Fails in append mode.
    pub fn use_compressor(mut self, compressor: Arc<dyn Compressor>) -> Result<Self, DumpFailed> {
        if self.append_mode {
            return Err(DumpFailed::conflicting_parameters("compressor", "append mode"));
        }
        self.compressor = Some(compressor);
        Ok(self)
    }

    /// `includeTables()`.
    ///
    /// # Errors
    ///
    /// Fails when tables are excluded.
    pub fn include_tables<I, S>(mut self, tables: I) -> Result<Self, DumpFailed>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        if !self.exclude_tables.is_empty() {
            return Err(DumpFailed::conflicting_parameters("includeTables", "excludeTables"));
        }
        self.include_tables = tables.into_iter().map(Into::into).collect();
        Ok(self)
    }

    /// `excludeTables()`.
    ///
    /// # Errors
    ///
    /// Fails when tables are included.
    pub fn exclude_tables<I, S>(mut self, tables: I) -> Result<Self, DumpFailed>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        if !self.include_tables.is_empty() {
            return Err(DumpFailed::conflicting_parameters("excludeTables", "includeTables"));
        }
        self.exclude_tables = tables.into_iter().map(Into::into).collect();
        Ok(self)
    }

    /// `addExtraOption()`. On MySQL and MariaDB, `--all-databases` and `--databases <name>` take
    /// the place of the database name.
    #[must_use]
    pub fn add_extra_option(mut self, option: impl Into<String>) -> Self {
        let option = option.into();

        if self.is_mysql_like() {
            if option.contains("--all-databases") {
                self.db_name_was_set_as_extra_option = true;
                self.all_databases_was_set_as_extra_option = true;
            }
            if let Some(rest) = option.strip_prefix("--databases ")
                && let Some(name) = rest.split_whitespace().next()
                && rest.starts_with(|c: char| !c.is_whitespace())
            {
                self.db_name = name.to_owned();
                self.db_name_was_set_as_extra_option = true;
            }
        }

        if !option.is_empty() {
            self.extra_options.push(option);
        }
        self
    }

    /// `addExtraOptionAfterDbName()`.
    #[must_use]
    pub fn add_extra_option_after_db_name(mut self, option: impl Into<String>) -> Self {
        let option = option.into();
        if !option.is_empty() {
            self.extra_options_after_db_name.push(option);
        }
        self
    }

    /// `doNotCreateTables()`.
    #[must_use]
    pub fn do_not_create_tables(mut self) -> Self {
        self.create_tables = false;
        self
    }

    /// `doNotDumpData()`.
    #[must_use]
    pub fn do_not_dump_data(mut self) -> Self {
        self.include_data = false;
        self
    }

    /// MySQL: `setSkipSsl()`.
    #[must_use]
    pub fn set_skip_ssl(mut self, skip_ssl: bool) -> Self {
        self.skip_ssl = skip_ssl;
        self
    }

    /// MySQL: `setSslFlag()`. Only `skip-ssl`, `ssl-mode=DISABLED`, and `ssl-mode=PREFERRED` are
    /// taken; anything else is ignored.
    #[must_use]
    pub fn set_ssl_flag(mut self, flag: impl Into<String>) -> Self {
        let flag = flag.into();
        if ["skip-ssl", "ssl-mode=DISABLED", "ssl-mode=PREFERRED"].contains(&flag.as_str()) {
            self.ssl_flag = flag;
        }
        self
    }

    /// MySQL: `skipComments()` (`true`) or `doNotSkipComments()` (`false`).
    #[must_use]
    pub fn skip_comments(mut self, skip: bool) -> Self {
        self.skip_comments = skip;
        self
    }

    /// MySQL: `useExtendedInserts()` (`true`) or `doNotUseExtendedInserts()` (`false`).
    #[must_use]
    pub fn use_extended_inserts(mut self, use_them: bool) -> Self {
        self.use_extended_inserts = use_them;
        self
    }

    /// MySQL: `useSingleTransaction()` (`true`) or `doNotUseSingleTransaction()` (`false`).
    #[must_use]
    pub fn use_single_transaction(mut self, single: bool) -> Self {
        self.use_single_transaction = single;
        self
    }

    /// MySQL: `skipLockTables()` (`true`) or `doNotSkipLockTables()` (`false`).
    #[must_use]
    pub fn skip_lock_tables(mut self, skip: bool) -> Self {
        self.skip_lock_tables = skip;
        self
    }

    /// MySQL: `doNotUseColumnStatistics()`.
    #[must_use]
    pub fn do_not_use_column_statistics(mut self) -> Self {
        self.do_not_use_column_statistics = true;
        self
    }

    /// MySQL: `useQuick()` (`true`) or `doNotUseQuick()` (`false`).
    #[must_use]
    pub fn use_quick(mut self, quick: bool) -> Self {
        self.use_quick = quick;
        self
    }

    /// MySQL: `setDefaultCharacterSet()`.
    #[must_use]
    pub fn set_default_character_set(mut self, charset: impl Into<String>) -> Self {
        self.default_character_set = charset.into();
        self
    }

    /// MySQL: `setGtidPurged()`.
    #[must_use]
    pub fn set_gtid_purged(mut self, value: impl Into<String>) -> Self {
        self.set_gtid_purged = value.into();
        self
    }

    /// MySQL: `skipAutoIncrement()` (`true`) or `doNotSkipAutoIncrement()` (`false`).
    #[must_use]
    pub fn skip_auto_increment(mut self, skip: bool) -> Self {
        self.skip_auto_increment = skip;
        self
    }

    /// MySQL: `includeRoutines()`.
    #[must_use]
    pub fn include_routines(mut self) -> Self {
        self.include_routines = true;
        self
    }

    /// MySQL: `excludeTablesData()`.
    #[must_use]
    pub fn exclude_tables_data<I, S>(mut self, tables: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.exclude_tables_data = tables.into_iter().map(Into::into).collect();
        self
    }

    /// MySQL: `useAppendMode()`.
    ///
    /// # Errors
    ///
    /// Fails when a compressor is set.
    pub fn use_append_mode(mut self) -> Result<Self, DumpFailed> {
        if self.compressor.is_some() {
            return Err(DumpFailed::conflicting_parameters("append mode", "compress"));
        }
        self.append_mode = true;
        Ok(self)
    }

    /// MariaDB: `withoutSandboxMode()`.
    #[must_use]
    pub fn without_sandbox_mode(mut self) -> Self {
        self.with_sandbox_mode = false;
        self
    }

    /// PostgreSQL: `useInserts()`.
    #[must_use]
    pub fn use_inserts(mut self) -> Self {
        self.use_inserts = true;
        self
    }

    /// MongoDB: `setCollection()`.
    #[must_use]
    pub fn set_collection(mut self, collection: impl Into<String>) -> Self {
        self.collection = Some(collection.into());
        self
    }

    /// MongoDB: `setAuthenticationDatabase()`.
    #[must_use]
    pub fn set_authentication_database(mut self, database: impl Into<String>) -> Self {
        self.authentication_database = Some(database.into());
        self
    }

    /// Dumps the database to `dump_file`: `dumpToFile()`.
    ///
    /// # Errors
    ///
    /// Fails when the credentials are incomplete, the dump process fails or times out, or the
    /// dump file is missing or empty afterwards.
    pub async fn dump_to_file(&self, dump_file: &Path) -> laravel::Result<()> {
        let dump_file_text = dump_file.to_string_lossy().into_owned();

        let result = match &self.kind {
            DumperKind::Custom(custom) => return custom.dump_to_file(self, dump_file).await,
            DumperKind::Sqlite => {
                let tables = if self.include_tables.is_empty() && !self.exclude_tables.is_empty() {
                    self.sqlite_tables().await?
                } else {
                    Vec::new()
                };
                let command = self.sqlite_dump_command(&dump_file_text, &tables);
                self.process(command).run().await?
            }
            DumperKind::MySql | DumperKind::MariaDb => {
                self.guard_against_incomplete_credentials()?;
                let credentials = temporary_file(&self.mysql_credentials())?;
                let path = credentials.path().to_string_lossy().into_owned();
                let command = self.mysql_dump_command(&dump_file_text, &path);
                let result = self.process(command).run().await?;
                drop(credentials);
                result
            }
            DumperKind::PostgreSql => {
                self.guard_against_incomplete_credentials()?;
                let credentials = temporary_file(&self.postgres_credentials())?;
                let command = self.postgres_dump_command(&dump_file_text);
                let result = self
                    .process(command)
                    .env("PGPASSFILE", credentials.path())
                    .env("PGDATABASE", &self.db_name)
                    .run()
                    .await?;
                drop(credentials);
                result
            }
            DumperKind::MongoDb => {
                self.guard_against_incomplete_credentials()?;
                // The password goes in a `--config` file, as MySQL's and PostgreSQL's do, rather
                // than on the command line, where other users could read it in `ps`.
                if php_truthy(&self.password) {
                    let credentials = temporary_file(&self.mongodb_credentials())?;
                    let path = credentials.path().to_string_lossy().into_owned();
                    let command = self.mongodb_command(&dump_file_text, Some(&path));
                    let result = self.process(command).run().await?;
                    drop(credentials);
                    result
                } else {
                    let command = self.mongodb_command(&dump_file_text, None);
                    self.process(command).run().await?
                }
            }
        };

        check_if_dump_was_successful(&result, dump_file)?;

        Ok(())
    }

    fn process(&self, command: String) -> Process {
        let process = Process::shell(command);

        if self.timeout == 0 {
            process.forever()
        } else {
            process.timeout(i64::try_from(self.timeout).unwrap_or(i64::MAX).seconds())
        }
    }

    /// `guardAgainstIncompleteCredentials()`.
    ///
    /// # Errors
    ///
    /// Fails with the first required parameter that's empty.
    pub fn guard_against_incomplete_credentials(&self) -> Result<(), DumpFailed> {
        let required: &[(&str, &str)] = match self.kind {
            DumperKind::MySql | DumperKind::MariaDb => &[("userName", &self.user_name), ("host", &self.host)],
            DumperKind::PostgreSql => &[
                ("userName", &self.user_name),
                ("dbName", &self.db_name),
                ("host", &self.host),
            ],
            DumperKind::MongoDb => &[("dbName", &self.db_name), ("host", &self.host)],
            _ => &[],
        };

        for (name, value) in required {
            if value.is_empty() {
                return Err(DumpFailed::empty_parameter(name));
            }
        }

        if self.is_mysql_like() && self.db_name.is_empty() && !self.all_databases_was_set_as_extra_option {
            return Err(DumpFailed::empty_parameter("dbName"));
        }

        Ok(())
    }

    /// The `sqlite3` command line: `Sqlite::getDumpCommand()`. `tables` are the database's
    /// tables, needed only when tables are excluded.
    pub fn sqlite_dump_command(&self, dump_file: &str, tables: &[String]) -> String {
        let mut include_tables = format!(" {}", self.include_tables.join(" ")).trim_end().to_owned();

        if include_tables.is_empty() && !self.exclude_tables.is_empty() {
            let remaining: Vec<&str> = tables
                .iter()
                .filter(|table| !self.exclude_tables.contains(table))
                .map(String::as_str)
                .collect();
            include_tables = format!(" {}", remaining.join(" ")).trim_end().to_owned();
        }

        let dump_in_sqlite = if cfg!(windows) {
            format!("(echo BEGIN; & echo .dump{include_tables})")
        } else {
            format!("echo 'BEGIN;\n.dump{include_tables}'")
        };
        let quote = quote();

        let command = format!(
            "{dump_in_sqlite} | {quote}{}sqlite3{quote} --bail {quote}{}{quote}",
            self.dump_binary_path, self.db_name
        );

        self.redirect_command_output(&command, dump_file)
    }

    /// `Sqlite::getDbTables()`, through the `sqlite3` binary.
    async fn sqlite_tables(&self) -> laravel::Result<Vec<String>> {
        let program = format!("{}sqlite3", self.dump_binary_path);
        let result = Process::new([
            program.as_str(),
            self.db_name.as_str(),
            "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%';",
        ])
        .forever()
        .run()
        .await?
        .ensure_successful()?;

        Ok(result
            .output()
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect())
    }

    /// The `pg_dump` command line: `PostgreSql::getDumpCommand()`.
    pub fn postgres_dump_command(&self, dump_file: &str) -> String {
        let quote = quote();
        let mut command = vec![
            format!("{quote}{}pg_dump{quote}", self.dump_binary_path),
            format!("-U \"{}\"", self.user_name),
            format!(
                "-h {}",
                if self.socket.is_empty() {
                    &self.host
                } else {
                    &self.socket
                }
            ),
            format!("-p {}", self.port),
        ];

        if self.use_inserts {
            command.push("--inserts".into());
        }
        if !self.create_tables {
            command.push("--data-only".into());
        }
        if !self.include_data {
            command.push("--schema-only".into());
        }
        command.extend(self.extra_options.iter().cloned());
        if !self.include_tables.is_empty() {
            command.push(format!("-t {}", self.include_tables.join(" -t ")));
        }
        if !self.exclude_tables.is_empty() {
            command.push(format!("-T {}", self.exclude_tables.join(" -T ")));
        }

        self.redirect_command_output(&command.join(" "), dump_file)
    }

    /// The `.pgpass` contents: `PostgreSql::getContentsOfCredentialsFile()`.
    pub fn postgres_credentials(&self) -> String {
        [
            &self.host,
            &self.port.to_string(),
            &self.db_name,
            &self.user_name,
            &self.password,
        ]
        .iter()
        .map(|entry| entry.replace('\\', "\\\\").replace(':', "\\:"))
        .collect::<Vec<_>>()
        .join(":")
    }

    /// The `mysqldump` or `mariadb-dump` command line: `MySql::getDumpCommand()` and
    /// `MariaDb::getDumpCommand()`.
    pub fn mysql_dump_command(&self, dump_file: &str, credentials_file: &str) -> String {
        let quote = quote();
        let binary = if matches!(self.kind, DumperKind::MariaDb) {
            "mariadb-dump"
        } else {
            "mysqldump"
        };
        let command = vec![
            format!("{quote}{}{binary}{quote}", self.dump_binary_path),
            format!("--defaults-extra-file=\"{credentials_file}\""),
        ];

        let mut final_command = self.common_mysql_command(command);
        if matches!(self.kind, DumperKind::MariaDb) && !self.with_sandbox_mode {
            final_command.push_str("|tail +2");
        }

        self.redirect_command_output(&final_command, dump_file)
    }

    fn common_mysql_command(&self, mut command: Vec<String>) -> String {
        if !self.create_tables {
            command.push("--no-create-info".into());
        }
        if !self.include_data {
            command.push("--no-data".into());
        }
        if self.skip_comments {
            command.push("--skip-comments".into());
        }
        command.push(if self.use_extended_inserts {
            "--extended-insert".into()
        } else {
            "--skip-extended-insert".into()
        });
        if self.use_single_transaction {
            command.push("--single-transaction".into());
        }
        if self.skip_lock_tables {
            command.push("--skip-lock-tables".into());
        }
        if self.do_not_use_column_statistics {
            command.push("--column-statistics=0".into());
        }
        if self.use_quick {
            command.push("--quick".into());
        }
        if self.include_routines {
            command.push("--routines".into());
        }
        if !self.socket.is_empty() {
            command.push(format!("--socket={}", self.socket));
        }
        for table in &self.exclude_tables {
            command.push(format!("--ignore-table={}.{table}", self.db_name));
        }
        for table in &self.exclude_tables_data {
            command.push(format!("--ignore-table-data={}.{table}", self.db_name));
        }
        if !self.default_character_set.is_empty() {
            command.push(format!("--default-character-set={}", self.default_character_set));
        }
        command.extend(self.extra_options.iter().cloned());
        if self.set_gtid_purged != "AUTO" {
            command.push(format!("--set-gtid-purged={}", self.set_gtid_purged));
        }
        if !self.db_name_was_set_as_extra_option {
            command.push(self.db_name.clone());
        }
        if !self.include_tables.is_empty() {
            command.push(format!("--tables {}", self.include_tables.join(" ")));
        }
        command.extend(self.extra_options_after_db_name.iter().cloned());

        let mut final_command = command.join(" ");
        if self.skip_auto_increment {
            final_command.push_str(" | sed 's/ AUTO_INCREMENT=[0-9]*\\b//'");
        }

        final_command
    }

    /// The MySQL option file: `MySql::getContentsOfCredentialsFile()`.
    pub fn mysql_credentials(&self) -> String {
        let mut contents = vec![
            "[client]".to_owned(),
            format!("user = '{}'", self.user_name),
            format!("password = '{}'", self.password),
            format!("port = '{}'", self.port),
        ];

        if self.socket.is_empty() {
            contents.push(format!("host = '{}'", self.host));
        }

        if self.skip_ssl {
            contents.push(if self.ssl_flag.is_empty() {
                "ssl-mode=DISABLED".to_owned()
            } else {
                self.ssl_flag.clone()
            });
        }

        contents.join("\n")
    }

    /// The `mongodump` command line: `MongoDb::getDumpCommand()`, with the password on the
    /// command line as db-dumper puts it. [`dump_to_file`](Self::dump_to_file) passes the
    /// password in a `--config` file instead.
    pub fn mongodb_dump_command(&self, dump_file: &str) -> String {
        self.mongodb_command(dump_file, None)
    }

    /// The `mongodump` `--config` file with the password, in YAML.
    pub fn mongodb_credentials(&self) -> String {
        let password = self
            .password
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n");
        format!("password: \"{password}\"\n")
    }

    /// The `mongodump` command line. With `config_file`, the password is read from that file.
    fn mongodb_command(&self, dump_file: &str, config_file: Option<&str>) -> String {
        let quote = quote();
        let mut command = vec![
            format!("{quote}{}mongodump{quote}", self.dump_binary_path),
            format!("--db {}", self.db_name),
            "--archive".to_owned(),
        ];

        if php_truthy(&self.user_name) {
            command.push(format!("--username {quote}{}{quote}", self.user_name));
        }
        match config_file {
            Some(config_file) => command.push(format!("--config=\"{config_file}\"")),
            None if php_truthy(&self.password) => {
                command.push(format!("--password {quote}{}{quote}", self.password));
            }
            None => {}
        }
        command.push(format!("--host {}", self.host));
        command.push(format!("--port {}", self.port));
        if let Some(collection) = &self.collection {
            command.push(format!("--collection {collection}"));
        }
        if let Some(database) = self
            .authentication_database
            .as_deref()
            .filter(|value| php_truthy(value))
        {
            command.push(format!("--authenticationDatabase {database}"));
        }

        self.redirect_command_output(&command.join(" "), dump_file)
    }

    /// `redirectCommandOutput()`.
    fn redirect_command_output(&self, command: &str, dump_file: &str) -> String {
        let dump_file = format!("\"{}\"", dump_file.replace('\\', "\\\\").replace('"', "\\\""));

        if let Some(compressor) = &self.compressor {
            let compress = compressor.use_command();
            if cfg!(windows) {
                return format!("{command} | {compress} > {dump_file}");
            }

            return format!("(((({command}; echo $? >&3) | {compress} > {dump_file}) 3>&1) | (read x; exit $x))");
        }

        if self.append_mode {
            return format!("{command} >> {dump_file}");
        }

        format!("{command} > {dump_file}")
    }
}

fn quote() -> &'static str {
    if cfg!(windows) { "\"" } else { "'" }
}

/// PHP's truthiness of a string: not empty and not `0`.
fn php_truthy(value: &str) -> bool {
    !value.is_empty() && value != "0"
}

fn temporary_file(contents: &str) -> laravel::Result<tempfile::NamedTempFile> {
    use std::io::Write;

    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(contents.as_bytes())?;
    file.flush()?;

    Ok(file)
}

/// `checkIfDumpWasSuccessful()`.
fn check_if_dump_was_successful(result: &ProcessResult, dump_file: &Path) -> Result<(), DumpFailed> {
    if !result.successful() {
        return Err(DumpFailed::process(
            "The dump process failed with a non-successful exit code.",
            result,
        ));
    }

    let Ok(metadata) = std::fs::metadata(dump_file) else {
        return Err(DumpFailed::process("The dumpfile could not be created.", result));
    };

    if metadata.len() == 0 {
        return Err(DumpFailed::process("The created dumpfile is empty.", result));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{DbDumper, GzipCompressor};

    #[test]
    fn sqlite_commands_match_db_dumper() {
        let dumper = DbDumper::sqlite().set_db_name("dbname.sqlite");
        assert_eq!(
            dumper.sqlite_dump_command("dump.sql", &[]),
            "echo 'BEGIN;\n.dump' | 'sqlite3' --bail 'dbname.sqlite' > \"dump.sql\""
        );

        let dumper = DbDumper::sqlite()
            .set_db_name("dbname.sqlite")
            .use_compressor(Arc::new(GzipCompressor))
            .unwrap();
        assert_eq!(
            dumper.sqlite_dump_command("dump.sql", &[]),
            "((((echo 'BEGIN;\n.dump' | 'sqlite3' --bail 'dbname.sqlite'; echo $? >&3) | gzip > \"dump.sql\") 3>&1) | (read x; exit $x))"
        );

        let dumper = DbDumper::sqlite()
            .set_db_name("dbname.sqlite")
            .set_dump_binary_path("/usr/bin");
        assert_eq!(
            dumper.sqlite_dump_command("/save/to/new (directory)/dump.sql", &[]),
            "echo 'BEGIN;\n.dump' | '/usr/bin/sqlite3' --bail 'dbname.sqlite' > \"/save/to/new (directory)/dump.sql\""
        );

        let dumper = DbDumper::sqlite()
            .set_db_name("dbname.sqlite")
            .include_tables(["users", "posts"])
            .unwrap();
        assert_eq!(
            dumper.sqlite_dump_command("dump.sql", &[]),
            "echo 'BEGIN;\n.dump users posts' | 'sqlite3' --bail 'dbname.sqlite' > \"dump.sql\""
        );

        let dumper = DbDumper::sqlite()
            .set_db_name("dbname.sqlite")
            .exclude_tables(["users"])
            .unwrap();
        assert_eq!(
            dumper.sqlite_dump_command("dump.sql", &["users".into(), "posts".into()]),
            "echo 'BEGIN;\n.dump posts' | 'sqlite3' --bail 'dbname.sqlite' > \"dump.sql\""
        );
    }

    #[test]
    fn postgres_commands_match_db_dumper() {
        let dumper = DbDumper::postgresql()
            .set_db_name("dbname")
            .set_user_name("username")
            .set_password("password");
        assert_eq!(
            dumper.postgres_dump_command("dump.sql"),
            "'pg_dump' -U \"username\" -h localhost -p 5432 > \"dump.sql\""
        );

        let dumper = dumper.clone().set_host("hostname").set_port(1234).use_inserts();
        assert_eq!(
            dumper.postgres_dump_command("dump.sql"),
            "'pg_dump' -U \"username\" -h hostname -p 1234 --inserts > \"dump.sql\""
        );

        let dumper = DbDumper::postgresql()
            .set_db_name("dbname")
            .set_user_name("username")
            .exclude_tables(["tb2", "tb3"])
            .unwrap();
        assert_eq!(
            dumper.postgres_dump_command("dump.sql"),
            "'pg_dump' -U \"username\" -h localhost -p 5432 -T tb2 -T tb3 > \"dump.sql\""
        );

        let dumper = DbDumper::postgresql()
            .set_db_name("dbname")
            .set_user_name("username")
            .set_password("pass:word")
            .set_socket("/var/socket.1234");
        assert_eq!(
            dumper.postgres_dump_command("dump.sql"),
            "'pg_dump' -U \"username\" -h /var/socket.1234 -p 5432 > \"dump.sql\""
        );
        assert_eq!(
            dumper.postgres_credentials(),
            "localhost:5432:dbname:username:pass\\:word"
        );
    }

    #[test]
    fn mysql_commands_match_db_dumper() {
        let dumper = DbDumper::mysql()
            .set_db_name("dbname")
            .set_user_name("username")
            .set_password("password");
        assert_eq!(
            dumper.mysql_dump_command("dump.sql", "credentials.txt"),
            "'mysqldump' --defaults-extra-file=\"credentials.txt\" --skip-comments --extended-insert dbname > \"dump.sql\""
        );

        let dumper = dumper
            .clone()
            .use_single_transaction(true)
            .skip_lock_tables(true)
            .exclude_tables(["tb1"])
            .unwrap()
            .set_gtid_purged("OFF")
            .skip_auto_increment(true);
        assert_eq!(
            dumper.mysql_dump_command("dump.sql", "credentials.txt"),
            "'mysqldump' --defaults-extra-file=\"credentials.txt\" --skip-comments --extended-insert --single-transaction --skip-lock-tables --ignore-table=dbname.tb1 --set-gtid-purged=OFF dbname | sed 's/ AUTO_INCREMENT=[0-9]*\\b//' > \"dump.sql\""
        );

        let dumper = DbDumper::mysql()
            .set_user_name("username")
            .add_extra_option("--databases dbname")
            .add_extra_option("--all-databases");
        assert_eq!(dumper.db_name(), "dbname");
        assert_eq!(
            dumper.mysql_dump_command("dump.sql", "credentials.txt"),
            "'mysqldump' --defaults-extra-file=\"credentials.txt\" --skip-comments --extended-insert --databases dbname --all-databases > \"dump.sql\""
        );

        let dumper = DbDumper::mysql()
            .set_user_name("username")
            .set_password("password")
            .set_skip_ssl(true);
        assert_eq!(
            dumper.mysql_credentials(),
            "[client]\nuser = 'username'\npassword = 'password'\nport = '3306'\nhost = 'localhost'\nssl-mode=DISABLED"
        );

        let dumper = DbDumper::mariadb()
            .set_db_name("dbname")
            .set_user_name("username")
            .set_skip_ssl(true)
            .without_sandbox_mode();
        assert!(dumper.mysql_credentials().ends_with("\nskip-ssl"));
        assert_eq!(
            dumper.mysql_dump_command("dump.sql", "credentials.txt"),
            "'mariadb-dump' --defaults-extra-file=\"credentials.txt\" --skip-comments --extended-insert dbname|tail +2 > \"dump.sql\""
        );
    }

    #[test]
    fn mongodb_commands_match_db_dumper() {
        let dumper = DbDumper::mongodb().set_db_name("dbname");
        assert_eq!(
            dumper.mongodb_dump_command("dbname.gz"),
            "'mongodump' --db dbname --archive --host localhost --port 27017 > \"dbname.gz\""
        );

        let dumper = dumper
            .set_user_name("username")
            .set_password("password")
            .set_collection("mycollection")
            .set_authentication_database("admin");
        assert_eq!(
            dumper.mongodb_dump_command("dbname.gz"),
            "'mongodump' --db dbname --archive --username 'username' --password 'password' --host localhost --port 27017 --collection mycollection --authenticationDatabase admin > \"dbname.gz\""
        );
    }

    #[test]
    fn the_mongodb_password_is_kept_off_the_command_line() {
        let dumper = DbDumper::mongodb()
            .set_db_name("dbname")
            .set_user_name("username")
            .set_password("pa\"ss\\word");
        let command = dumper.mongodb_command("dbname.gz", Some("credentials.yaml"));
        assert_eq!(
            command,
            "'mongodump' --db dbname --archive --username 'username' --config=\"credentials.yaml\" --host localhost --port 27017 > \"dbname.gz\""
        );
        assert!(!command.contains("pa\"ss"));
        assert_eq!(dumper.mongodb_credentials(), "password: \"pa\\\"ss\\\\word\"\n");
    }

    #[test]
    fn include_and_exclude_tables_conflict() {
        let error = DbDumper::mysql()
            .include_tables(["a"])
            .unwrap()
            .exclude_tables(["b"])
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Cannot set `excludeTables` because it conflicts with parameter `includeTables`."
        );
    }
}
