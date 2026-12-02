//! Dumps with the real binaries, which the build image doesn't have. Run them where the binaries
//! and databases exist:
//!
//! ```shell
//! BACKUP_TEST_MYSQL_URL=mysql://root:secret@127.0.0.1/backup \
//! BACKUP_TEST_POSTGRES_URL=postgres://postgres:secret@127.0.0.1/backup \
//! cargo test --features sqlite --test real_dumps -- --ignored
//! ```

mod common;

use laravel::config::database::ConnectionConfig;
use laravel::testing::prelude::*;
use laravel_backup::Config;

async fn dump(name: &str, url: String, expected: &str) {
    let temp = common::temp_dir(name);
    let app = common::configure(&temp)
        .with_config(move |config, _| {
            config
                .database
                .add_connection("dumped", ConnectionConfig::new(url.clone()));
            config.section_mut::<Config>().backup.source.databases = vec!["dumped".into()];
        })
        .create();

    app.command("backup:run --only-db --filename=db.zip --disable-notifications")
        .await
        .assert_successful();

    let names = common::zip_names(&temp.join("disks/local/mysite/db.zip"));
    assert_eq!(names.len(), 1);
    assert!(names[0].starts_with(expected), "{names:?}");
}

#[laravel::test]
#[ignore = "needs the sqlite3 binary"]
async fn it_dumps_sqlite_with_the_real_binary() {
    let temp = common::temp_dir("real_sqlite_source");
    let path = temp.join("real.sqlite");
    let status = std::process::Command::new("sqlite3")
        .arg(&path)
        .arg("CREATE TABLE test_models (id integer primary key, name varchar); INSERT INTO test_models (name) VALUES ('a');")
        .status()
        .unwrap();
    assert!(status.success());

    dump(
        "real_sqlite",
        format!("sqlite://{}", path.display()),
        "db-dumps/sqlite-dumped-database.sql",
    )
    .await;
}

#[laravel::test]
#[ignore = "needs mysqldump and BACKUP_TEST_MYSQL_URL"]
async fn it_dumps_mysql_with_mysqldump() {
    let url = std::env::var("BACKUP_TEST_MYSQL_URL").expect("BACKUP_TEST_MYSQL_URL");
    dump("real_mysql", url, "db-dumps/mysql-").await;
}

#[laravel::test]
#[ignore = "needs pg_dump and BACKUP_TEST_POSTGRES_URL"]
async fn it_dumps_postgres_with_pg_dump() {
    let url = std::env::var("BACKUP_TEST_POSTGRES_URL").expect("BACKUP_TEST_POSTGRES_URL");
    dump("real_postgres", url, "db-dumps/postgresql-").await;
}
