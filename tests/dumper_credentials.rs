//! Database passwords stay off the dump command's line, where other users of the machine could
//! read them in the process list.

mod common;

use laravel::testing::prelude::*;
use std::path::Path;

use laravel_backup::DbDumper;

fn app() -> Application {
    common::configure(&common::temp_dir("mongodb_credentials")).create()
}

#[laravel::test(app = app)]
async fn the_mongodb_password_is_not_on_the_command_line(_app: Application) {
    let temp = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/temp/mongodb_credentials");
    let dump = temp.join("dump.archive");

    DbDumper::mongodb()
        .set_dump_binary_path(format!("{}/tests/bin", env!("CARGO_MANIFEST_DIR")))
        .set_db_name("dbname")
        .set_user_name("username")
        .set_password("s3cret")
        .dump_to_file(&dump)
        .await
        .unwrap();

    let output = std::fs::read_to_string(&dump).unwrap();
    let arguments = output.lines().next().unwrap();
    assert!(
        arguments.starts_with("args: --db dbname --archive --username username --config="),
        "{output}"
    );
    assert!(!arguments.contains("s3cret"), "{output}");
    assert!(output.contains("password: \"s3cret\""), "{output}");
}
