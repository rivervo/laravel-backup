# Laravel Backup for Laravel Rust

`laravel-backup` is a port of [spatie/laravel-backup](https://github.com/spatie/laravel-backup) to [Laravel Rust](https://crates.io/crates/laravel-rust). It creates a zip of your application's files and database dumps, copies it to any of your [filesystem disks](https://docs.rs/laravel-rust), cleans up old backups, and monitors their health:

```shell
laravel backup:run
```

> [!NOTE]
> This is a community port maintained by [Rivervo](https://github.com/rivervo). It is not an official package of [Spatie](https://spatie.be), who wrote and maintain the original. It follows **spatie/laravel-backup 10.5.1**, and for the database dumps **spatie/db-dumper 4.2.0**: the same configuration, commands, events, notifications, and command lines, with Rust naming.

- [Installation](#installation)
- [Configuration](#configuration)
- [Taking backups](#taking-backups)
- [Database dumps](#database-dumps)
- [Encrypting the archive](#encrypting-the-archive)
- [Cleaning up old backups](#cleaning-up-old-backups)
- [Monitoring the health of the backups](#monitoring-the-health-of-the-backups)
- [Notifications](#notifications)
- [Events](#events)
- [Testing](#testing)
- [Differences from the PHP package](#differences-from-the-php-package)
- [Not yet ported (planned for a later release)](#not-yet-ported-planned-for-a-later-release)
- [License](#license)

## Installation

```shell
cargo add laravel-backup
```

Register the service provider in `src/app.rs`:

```rust
use laravel::Application;
use laravel_backup::BackupServiceProvider;

Application::configure()
    .with_providers(|providers| {
        providers.add(BackupServiceProvider::new());
    })
```

The package has no migrations. Database dumps shell out to `mysqldump`, `mariadb-dump`, `pg_dump`, `sqlite3`, or `mongodump`, so install the ones for your databases on the server. The crate works with the SQLite, PostgreSQL, and MySQL drivers of `laravel-rust`; its `sqlite`, `postgres`, and `mysql` features only matter when nothing else enables a driver.

The environment variables are the PHP config file's:

| Variable | Setting | Default |
| --- | --- | --- |
| `APP_NAME` | `backup.name` and the monitored backup's name | `laravel-backup` |
| `DB_CONNECTION` | the connection in `backup.source.databases` | `postgres` |
| `BACKUP_ARCHIVE_PASSWORD` | `backup.password` | none |
| `MAIL_FROM_ADDRESS`, `MAIL_FROM_NAME` | `notifications.mail.from` | `hello@example.com`, `Example` |

To run the backups every day, schedule the commands in `src/console/mod.rs`:

```rust
#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.command("backup:clean").daily_at("01:00");
    schedule.command("backup:run").daily_at("01:30");
}
```

## Configuration

`config/backup.php` is the `laravel_backup::Config` section, with the same structure: `backup` (`name`, `source.files.include/exclude/follow_links/ignore_unreadable_directories/relative_path`, `source.databases`, `database_dump_compressor`, `database_dump_file_timestamp_format`, `database_dump_filename_base`, `database_dump_file_extension`, `destination.compression_method/compression_level/filename_prefix/disks/continue_on_failure`, `temporary_directory`, `password`, `encryption`, `verify_backup`, `tries`, `retry_delay`), `notifications`, `log_channel`, `monitor_backups`, and `cleanup` (`strategy`, `default_strategy.keep_*`, `delete_oldest_backups_when_using_more_megabytes_than`, `tries`, `retry_delay`). Change it in `with_config`:

```rust
use laravel_backup::{Channel, Config, GzipCompressor};

Application::configure()
    .with_config(|config, _| {
        let backup = config.section_mut::<Config>();

        backup.backup.source.files.include = Some(vec!["/srv/app".into()]);
        backup.backup.source.files.exclude = Some(vec!["/srv/app/target".into(), "/srv/app/storage/*.log".into()]);
        backup.backup.source.databases = vec!["postgres".into()];
        backup.backup.database_dump_compressor = Some(std::sync::Arc::new(GzipCompressor));
        backup.backup.destination.disks = vec!["local".into(), "s3".into()];
        backup.notifications.mail.to = vec!["ops@example.com".into()];
        backup.notifications.notifications.backup_has_failed = vec![Channel::Mail, Channel::Slack];
        backup.cleanup.default_strategy.keep_all_backups_for_days = 14;
    })
```

`include` and `exclude` default to the base path, and to `vendor`, `node_modules`, and `storage/framework` in it, as in the PHP package, plus `target` (Cargo's build output, which can take gigabytes). `temporary_directory` defaults to `storage/app/backup-temp`. `Config::validate` checks what the PHP config classes check (tries, compression level, email addresses); every command runs it first.

## Taking backups

```shell
laravel backup:run
laravel backup:run --only-db
laravel backup:run --only-files --only-to-disk=s3
laravel backup:run --db-name=postgres --filename=before-deploy.zip
```

All options of the PHP command are there: `--filename`, `--filename-suffix`, `--only-db`, `--db-name=*`, `--only-files`, `--only-to-disk`, `--exclude=*`, `--destination-path`, `--disable-notifications`, `--timeout`, `--tries`, `--config`, and `--isolated[=EXIT_CODE]`. The zip is named `Y-m-d-H-i-s.zip` (with the `filename_prefix`) and stored in a directory named after `backup.name` on each disk. Database dumps go into the zip's `db-dumps` directory, as `<type>-<database>.sql`.

`--config=<name>` uses an alternate configuration that you add to the `AlternateConfigs` section, instead of a config key:

```rust
use laravel_backup::{AlternateConfigs, Config};

.with_config(|config, env| {
    let mut database_only = Config::from_env(env);
    database_only.backup.source.files.include = Some(Vec::new());

    config.section_mut::<AlternateConfigs>().configs.insert("backup_database".into(), database_only);
})
```

To add files to a backup, listen to `BackupManifestWasCreated` and append to its manifest:

```rust
use laravel::event::Event;
use laravel_backup::events::BackupManifestWasCreated;

events.listen(async |event: Event<BackupManifestWasCreated>| -> laravel::Result<()> {
    event.manifest.add_files(["/srv/app/extra.txt"])?;
    Ok(())
});
```

`backup:list` shows every monitored backup: whether its disk is reachable and healthy, the number of backups, the newest one's age, and the storage used.

## Database dumps

Each name in `backup.source.databases` is a connection in your `database` configuration. Its URL's scheme picks the dumper (`mysql`, `mariadb`, `postgres`, `sqlite`, `mongodb`), and its host, port, database, user, password, `charset`, and `socket` come from the URL; a connection with read hosts is dumped from its first one. The PHP package's per-connection `dump` array is `backup.source.dump`, keyed by connection name, with a field for each db-dumper setter:

```rust
use laravel_backup::{Config, DumpConfig};

let backup = config.section_mut::<Config>();
backup.backup.source.dump.insert(
    "mysql".into(),
    DumpConfig {
        use_single_transaction: Some(true),
        exclude_tables: vec!["sessions".into()],
        dump_binary_path: Some("/usr/local/mysql/bin".into()),
        timeout: Some(600),
        ..DumpConfig::default()
    },
);
```

For binary PostgreSQL dumps, add `add_extra_option: vec!["--format=c".into()]` and set `database_dump_file_extension` to `backup`. To dump a driver with a dumper of your own (`DbDumperFactory::extend`), pass a factory to the provider: `BackupServiceProvider::new().dumper("mysql", || DbDumper::mysql().set_dump_binary_path("/opt/bin"))`, or `DbDumper::custom(..)` with your own `DumpDatabase`.

## Encrypting the archive

Set `BACKUP_ARCHIVE_PASSWORD`, and every file in the zip is encrypted with AES-256 (`encryption`: `None`, `Default`, `Aes128`, `Aes192`, `Aes256`). The zip is written with the pure-Rust [`zip`](https://crates.io/crates/zip) crate (zip-rs, version 9), which writes WinZip AES like PHP's `ZipArchive`. Try restoring a backup before you rely on it.

## Cleaning up old backups

```shell
laravel backup:clean
```

The default strategy keeps all backups for 7 days, then one a day for 16 days, one a week for 8 weeks, one a month for 4 months, and one a year for 2 years, and then deletes the oldest backups until they use less than 5000 MB. It never deletes the newest backup. Implement `CleanupStrategy` and set `cleanup.strategy` for your own.

## Monitoring the health of the backups

```shell
laravel backup:monitor
```

Each entry of `monitor_backups` lists a backup name, its disks, and its health checks: `MaximumAgeInDays` (1 day by default) and `MaximumStorageInMegabytes` (5000). Every disk is checked with `IsReachable` first. Implement `HealthCheck` for checks of your own, failing with `fail`, `fail_if`, or `fail_unless`.

## Notifications

The six notifications (`BackupHasFailed`, `UnhealthyBackupWasFound`, `CleanupHasFailed`, `BackupWasSuccessful`, `HealthyBackupWasFound`, `CleanupWasSuccessful`) go by mail by default. Set the channels of each in `notifications.notifications` to any of `Channel::Mail`, `Channel::Slack` (an incoming webhook in `notifications.slack.webhook_url`), `Channel::Discord`, and `Channel::Webhook` (JSON posted to `notifications.webhook.url`). `--disable-notifications` or `laravel_backup::disable_notifications()` turns them off; the events are still dispatched.

## Events

`BackupWasSuccessful`, `BackupHasFailed`, `BackupManifestWasCreated`, `BackupZipWasCreated`, `DumpingDatabase`, `CleanupWasSuccessful`, `CleanupHasFailed`, `HealthyBackupWasFound`, and `UnhealthyBackupWasFound`, in `laravel_backup::events`, with the PHP events' fields.

## Testing

```shell
cargo test --features sqlite
```

The tests use local disks in `tests/temp` and a stand-in `sqlite3` script in `tests/bin`. The tests with the real `sqlite3`, `mysqldump`, and `pg_dump` binaries are ignored; run them with `--ignored` and `BACKUP_TEST_MYSQL_URL` / `BACKUP_TEST_POSTGRES_URL`.

## Differences from the PHP package

- **Configuration in Rust.** `config/backup.php` is the `Config` section; class names become values: the compressor is an `Arc<dyn Compressor>`, the cleanup strategy an `Arc<dyn CleanupStrategy>`, the health checks `Arc<dyn HealthCheck>`, the notification channels `Channel` values. A connection's `dump` array lives in `backup.source.dump`, because Laravel Rust's database connections are URLs without extra keys. `--config` selects an `AlternateConfigs` entry instead of a config key.
- **Database connections** are read from their URL. Connections set up with typed options (`PostgresOptions`, `MySqlOptions`, `SqliteOptions`) can't be dumped (there's no URL or password to read). The default database is `DB_CONNECTION`, or `postgres` (the framework's default connection name) where PHP falls back to `mysql`.
- **`database_dump_file_timestamp_format`** takes a `strftime` format (`%Y-%m-%d-%H-%M-%S`) instead of a PHP date format.
- **Excluding a SQLite table** reads the table names with the `sqlite3` binary instead of PHP's SQLite3 extension.
- **Zip:** directory entries and AES encryption as in PHP. Compression methods are `Default` (deflate), `Store`, `Deflate`, `Bzip2`, `Xz`, and `Zstd`; level `0` means the method's default. A file added twice keeps the last copy, as `ZipArchive::addFile` does. Files are walked in sorted order (Symfony Finder uses the directory's order).
- **Times are UTC**: Laravel Rust has no application timezone, so file names, notification dates, and the cleanup periods use UTC (PHP: `app.timezone`).
- **Logging** goes through `tracing` with the `laravel_backup` target. `log_channel` is `LogChannel::Default` or `LogChannel::Disabled`; a named log channel isn't possible, because Laravel Rust has no per-message channels (filter the target with `LOG_LEVEL` instead).
- **`--timeout`** stops an attempt after that many wall-clock seconds and fails the command (PHP's `set_time_limit` counts CPU time and kills the process). **Ctrl+C** removes the temporary directory and exits with 130.
- **`--isolated`** uses a cache lock named `framework/command-<name>`, as Laravel's `Isolatable` commands do.
- **`backup:list`** right-aligns the count and size columns by padding; unhealthy disks aren't shown in red.
- **Notifications** are English only (the PHP package ships 31 translations; Laravel Rust has no localization). The mail uses Laravel Rust's mail layout with the notification's greeting, lines, and "Regards". Slack messages are Block Kit sections on an incoming webhook (no attachment colors; `channel` can't be set on a webhook route; long texts are cut to Slack's limits). The notifiable is the config-driven `BackupNotifiable`: a custom notifiable class or custom notification classes can't be swapped in by name; listen to the events to send your own. Several `mail.to` addresses receive one email together. Mail and dates use UTC. The trace in failure notifications is the error's chain of causes (or backtrace when recorded).
- **The cleanup** stops deleting for storage when a backup can't be deleted (PHP would loop on it).
- **`DumpingDatabase`** carries a copy of the dumper, so a listener can't change it before the dump.
- Not ported: the deprecated `EncryptBackupArchive` listener (encryption happens while zipping, as in 10.5.1), the disks' `backup_options` (Laravel Rust's disks have no write options), and the faster S3 listing with sizes (`createFromListing`).

## Not yet ported (planned for a later release)

Everything in 10.5.1 is ported, with the differences above. Owner decisions that may change it in a later release: excluding `target` by default, a named log channel, translations, and swappable notification classes.

## License

The MIT License (MIT). Please see [License File](LICENSE.md) for more information. Original work copyright Spatie bvba; port copyright Rivervo.
