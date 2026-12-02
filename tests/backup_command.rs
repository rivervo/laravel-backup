mod common;

use laravel::event;
use laravel::testing::prelude::*;
use laravel::time::civil;
use laravel_backup::events::{
    BackupHasFailed, BackupManifestWasCreated, BackupWasSuccessful, BackupZipWasCreated, DumpingDatabase,
};
use laravel_backup::{Config, DumpConfig, GzipCompressor};

fn bin() -> String {
    format!("{}/tests/bin", env!("CARGO_MANIFEST_DIR"))
}

/// Points `db1` at the stand-in `sqlite3` of `tests/bin`.
fn with_database(config: &mut Config) {
    config.backup.source.databases = vec!["db1".into()];
    config.backup.source.dump.insert(
        "db1".into(),
        DumpConfig {
            dump_binary_path: Some(bin()),
            ..DumpConfig::default()
        },
    );
}

#[laravel::test]
async fn it_can_backup_only_the_files() {
    let temp = common::temp_dir("only_files");
    let app = common::configure(&temp).create();
    app.travel_to(civil::date(2016, 1, 1).at(21, 1, 1, 0).in_tz("UTC").unwrap());

    app.command("backup:run --only-files --disable-notifications")
        .await
        .assert_successful();

    let zip = temp.join("disks/local/mysite/2016-01-01-21-01-01.zip");
    assert!(zip.is_file());

    let names = common::zip_names(&zip);
    let stubs = common::stubs().to_string_lossy().trim_start_matches('/').to_owned();
    assert!(names.contains(&format!("{stubs}/file1.txt")));
    assert!(names.contains(&format!("{stubs}/.dotfile")));
    assert!(names.contains(&format!("{stubs}/directory1/directory1/file1.txt")));
    assert!(!names.iter().any(|name| name.starts_with("db-dumps")));
}

#[laravel::test]
async fn it_can_backup_using_a_custom_filename_and_relative_path() {
    let temp = common::temp_dir("custom_filename");
    let relative = common::stubs();
    let app = common::configure(&temp)
        .with_config(move |config, _| {
            config.section_mut::<Config>().backup.source.files.relative_path = Some(relative.clone());
        })
        .create();

    app.command("backup:run --only-files --filename=testing.zip --disable-notifications")
        .await
        .assert_successful();

    let names = common::zip_names(&temp.join("disks/local/mysite/testing.zip"));
    assert!(names.contains(&"file1.txt".to_owned()));
    assert!(names.contains(&"directory1/file2.txt".to_owned()));
}

#[laravel::test]
async fn it_backs_up_to_every_disk_or_only_the_one_given() {
    let temp = common::temp_dir("disks");
    let app = common::configure(&temp)
        .with_config(|config, _| {
            config.section_mut::<Config>().backup.destination.disks = vec!["local".into(), "secondLocal".into()];
        })
        .create();

    app.command("backup:run --only-files --filename=both.zip --disable-notifications")
        .await
        .assert_successful();
    app.command("backup:run --only-files --filename=one.zip --only-to-disk=secondLocal --disable-notifications")
        .await
        .assert_successful();

    assert_eq!(common::zips_in(&temp.join("disks/local/mysite")), ["both.zip"]);
    assert_eq!(
        common::zips_in(&temp.join("disks/secondLocal/mysite")),
        ["both.zip", "one.zip"]
    );
}

#[laravel::test]
async fn it_dumps_the_sqlite_database_into_the_zip() {
    let temp = common::temp_dir("sqlite");
    std::fs::write(temp.join("database1.sqlite"), b"").unwrap();
    let app = common::configure(&temp)
        .with_config(|config, _| with_database(config.section_mut::<Config>()))
        .create();
    let events = app.scope(async || event::fake().only::<DumpingDatabase>()).await;

    app.command("backup:run --only-db --filename=db.zip --disable-notifications")
        .await
        .assert_successful();

    events.assert_dispatched_times::<DumpingDatabase>(1);
    let names = common::zip_names(&temp.join("disks/local/mysite/db.zip"));
    assert_eq!(names, ["db-dumps/sqlite-db1-database.sql"]);
}

#[laravel::test]
async fn it_compresses_the_dump_and_names_it_after_the_connection() {
    let temp = common::temp_dir("compressed");
    std::fs::write(temp.join("database1.sqlite"), b"").unwrap();
    let app = common::configure(&temp)
        .with_config(|config, _| {
            let backup = config.section_mut::<Config>();
            with_database(backup);
            backup.backup.database_dump_compressor = Some(std::sync::Arc::new(GzipCompressor));
            backup.backup.database_dump_file_extension = "backup".into();
        })
        .create();

    app.command("backup:run --only-db --filename=db.zip --disable-notifications")
        .await
        .assert_successful();

    let names = common::zip_names(&temp.join("disks/local/mysite/db.zip"));
    assert_eq!(names, ["db-dumps/sqlite-db1-database.backup.gz"]);
}

#[laravel::test]
async fn it_dispatches_the_backup_events() {
    let temp = common::temp_dir("events");
    let app = common::configure(&temp).create();
    let events = app.scope(async || event::fake()).await;

    app.command("backup:run --only-files").await.assert_successful();

    events.assert_dispatched_times::<BackupManifestWasCreated>(1);
    events.assert_dispatched_times::<BackupZipWasCreated>(1);
    events.assert_dispatched_where::<BackupWasSuccessful>(|event| {
        event.disk_name == "local" && event.backup_name == "mysite"
    });
    events.assert_not_dispatched::<BackupHasFailed>();
}

#[laravel::test]
async fn it_will_fail_when_using_only_files_and_only_db() {
    let temp = common::temp_dir("only_both");
    let app = common::configure(&temp).create();
    let events = app.scope(async || event::fake()).await;

    app.command("backup:run --only-files --only-db")
        .await
        .assert_failed()
        .assert_error_output_contains("Cannot use `only-db` and `only-files` together");

    events.assert_dispatched_times::<BackupHasFailed>(1);
}

#[laravel::test]
async fn it_will_fail_for_a_missing_database_or_disk_or_no_files() {
    let temp = common::temp_dir("failures");
    let app = common::configure(&temp)
        .with_config(|config, _| {
            config.section_mut::<Config>().backup.source.databases = vec!["non-existing".into()];
        })
        .create();
    let _events = app.scope(async || event::fake()).await;

    app.command("backup:run --only-db")
        .await
        .assert_failed()
        .assert_error_output_contains("Cannot create a dumper for db driver `non-existing`");

    let app = common::configure(&temp)
        .with_config(|config, _| {
            config.section_mut::<Config>().backup.source.files.include = Some(Vec::new());
        })
        .create();
    let _events = app.scope(async || event::fake()).await;
    app.command("backup:run --only-files --only-to-disk=non-existing")
        .await
        .assert_failed()
        .assert_error_output_contains("There is no backup destination with a disk named `non-existing`.");
    app.command("backup:run --only-files")
        .await
        .assert_failed()
        .assert_error_output_contains("There are no files to be backed up.");
}

#[laravel::test]
async fn it_excludes_the_backup_destination_and_given_paths() {
    let temp = common::temp_dir("excludes");
    let include = temp.join("site");
    std::fs::create_dir_all(include.join("keep")).unwrap();
    std::fs::create_dir_all(include.join("skip")).unwrap();
    std::fs::write(include.join("keep/a.txt"), "a").unwrap();
    std::fs::write(include.join("skip/b.txt"), "b").unwrap();

    let local = include.join("backups");
    let site = include.clone();
    let app = common::configure(&temp)
        .with_config(move |config, _| {
            config
                .filesystems
                .add_disk("local", laravel::config::filesystems::LocalDisk::new(local.clone()));
            let backup = config.section_mut::<Config>();
            backup.backup.source.files.include = Some(vec![site.clone()]);
            backup.backup.source.files.relative_path = Some(site.clone());
        })
        .create();

    app.command("backup:run --only-files --filename=first.zip --disable-notifications")
        .await
        .assert_successful();
    app.command(&format!(
        "backup:run --only-files --filename=second.zip --disable-notifications --exclude={}",
        include.join("skip").display()
    ))
    .await
    .assert_successful();

    let names = common::zip_names(&include.join("backups/mysite/second.zip"));
    assert!(names.contains(&"keep/a.txt".to_owned()));
    assert!(!names.iter().any(|name| name.starts_with("skip/b.txt")));
    assert!(!names.iter().any(|name| name.contains("first.zip")));
}

#[laravel::test]
async fn it_retries_with_the_tries_option() {
    let temp = common::temp_dir("retries");
    let app = common::configure(&temp)
        .with_config(|config, _| {
            config.section_mut::<Config>().backup.source.files.include = Some(Vec::new());
        })
        .create();
    let events = app.scope(async || event::fake()).await;

    app.command("backup:run --only-files --tries=3")
        .await
        .assert_failed()
        .assert_error_output_contains("Attempt n°3...");

    events.assert_dispatched_times::<BackupHasFailed>(1);
}

#[laravel::test]
async fn it_uses_an_alternate_config() {
    let temp = common::temp_dir("alternate");
    let alternate_temp = temp.clone();
    let app = common::configure(&temp)
        .with_config(move |config, _| {
            let mut alternate = config.section::<Config>().clone();
            alternate.backup.name = "other".into();
            alternate.backup.destination.filename_prefix = "alt-".into();
            alternate.backup.temporary_directory = Some(alternate_temp.join("alt-temp"));
            config
                .section_mut::<laravel_backup::AlternateConfigs>()
                .configs
                .insert("backup_alternate".into(), alternate);
        })
        .create();

    app.command("backup:run --only-files --filename=x.zip --config=backup_alternate --disable-notifications")
        .await
        .assert_successful();

    assert_eq!(common::zips_in(&temp.join("disks/local/other")), ["alt-x.zip"]);
}

#[laravel::test]
async fn it_encrypts_the_zip_with_the_password() {
    let temp = common::temp_dir("encrypted");
    let app = common::configure(&temp)
        .with_config(|config, _| {
            config.section_mut::<Config>().backup.password = Some("24dsjF6BPjWgUfTu".into());
        })
        .create();

    app.command("backup:run --only-files --filename=e.zip --disable-notifications")
        .await
        .assert_successful();

    let file = std::fs::File::open(temp.join("disks/local/mysite/e.zip")).unwrap();
    let mut archive = zip::ZipArchive::new(file).unwrap();
    let index = (0..archive.len())
        .find(|index| {
            archive
                .by_index_raw(*index)
                .unwrap()
                .name()
                .unwrap()
                .ends_with("/file1.txt")
        })
        .unwrap();
    assert!(archive.by_index(index).is_err());

    let mut contents = String::new();
    std::io::Read::read_to_string(
        &mut archive.by_index_decrypt(index, b"24dsjF6BPjWgUfTu").unwrap(),
        &mut contents,
    )
    .unwrap();
    assert_eq!(
        contents,
        std::fs::read_to_string(common::stubs().join("file1.txt")).unwrap()
    );
}
