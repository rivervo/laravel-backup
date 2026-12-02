mod common;

use laravel::event;
use laravel::testing::prelude::*;
use laravel::time::{SignedDuration, Timestamp, civil};
use laravel_backup::Config;
use laravel_backup::events::{CleanupHasFailed, CleanupWasSuccessful};

fn now() -> Timestamp {
    civil::date(2016, 1, 1)
        .at(22, 0, 0, 0)
        .in_tz("UTC")
        .unwrap()
        .timestamp()
}

fn configure(name: &str) -> (std::path::PathBuf, Application) {
    let temp = common::temp_dir(name);
    let app = common::configure(&temp).create();
    app.travel_to(now());
    (temp, app)
}

#[laravel::test]
async fn it_can_remove_old_backups_until_using_less_than_maximum_storage() {
    let temp = common::temp_dir("clean_storage");
    let root = temp.join("disks/local");
    let app = common::configure(&temp)
        .with_config(|config, _| {
            config
                .section_mut::<Config>()
                .cleanup
                .default_strategy
                .delete_oldest_backups_when_using_more_megabytes_than = Some(2);
        })
        .create();
    app.travel_to(now());

    for day in 0..5 {
        common::create_file_on_disk(&root, &format!("mysite/test{day}.zip"), days_ago(day), 1024 * 1024);
    }

    app.command("backup:clean --disable-notifications")
        .await
        .assert_successful();

    assert_eq!(common::zips_in(&root.join("mysite")), ["test0.zip", "test1.zip"]);
}

fn days_ago(days: i64) -> Timestamp {
    now() - SignedDuration::from_hours(24 * days)
}

#[laravel::test]
async fn it_keeps_daily_weekly_monthly_and_yearly_backups() {
    let (temp, app) = configure("clean_default");
    let root = temp.join("disks/local");

    // A backup every 12 hours for two years, named after its date...
    let mut expected_kept_newest = String::new();
    for half_days in 0..(2 * 365 * 2) {
        let date = now() - SignedDuration::from_hours(12 * i64::from(half_days));
        let name = date.strftime("%Y-%m-%d-%H-%M-%S.zip").to_string();
        if half_days == 0 {
            expected_kept_newest.clone_from(&name);
        }
        common::create_file_on_disk(&root, &format!("mysite/{name}"), date, 1);
    }

    let events = app.scope(async || event::fake()).await;
    app.command("backup:clean").await.assert_successful();
    events.assert_dispatched_times::<CleanupWasSuccessful>(1);

    let kept = common::zips_in(&root.join("mysite"));
    assert!(kept.contains(&expected_kept_newest));
    // All backups of the last 7 days (14), one a day for 16 days, one a week for 8 weeks, one a
    // month for 4 months, and one a year for 2 years: far fewer than the 1460 made.
    assert!(kept.len() < 60, "kept {}", kept.len());
    assert!(kept.len() > 30, "kept {}", kept.len());
    let last_week = kept.iter().filter(|name| name.as_str() >= "2015-12-25-22").count();
    // Every backup from 7 days ago up to now, both ends included...
    assert_eq!(last_week, 15);
}

#[laravel::test]
async fn it_never_deletes_the_newest_backup() {
    let (temp, app) = configure("clean_newest");
    let root = temp.join("disks/local");
    let old = days_ago(1000);
    common::create_file_on_disk(&root, "mysite/test.zip", old, 1);

    app.command("backup:clean --disable-notifications")
        .await
        .assert_successful();

    assert_eq!(common::zips_in(&root.join("mysite")), ["test.zip"]);
}

#[laravel::test]
async fn it_fails_for_an_unreachable_disk() {
    let temp = common::temp_dir("clean_unreachable");
    let app = common::configure(&temp)
        .with_config(|config, _| {
            config.section_mut::<Config>().backup.destination.disks = vec!["non-existing".into()];
        })
        .create();
    let events = app.scope(async || event::fake()).await;

    app.command("backup:clean").await.assert_failed();

    events.assert_dispatched_where::<CleanupHasFailed>(|event| {
        event.disk_name.as_deref() == Some("non-existing")
            && event
                .exception
                .to_string()
                .starts_with("Could not connect to disk non-existing because:")
    });
}

#[laravel::test]
async fn backup_list_shows_the_backups() {
    let (temp, app) = configure("list");
    common::create_file_on_disk(&temp.join("disks/local"), "mysite/test1.zip", now(), 10);

    app.command("backup:list")
        .await
        .assert_successful()
        .assert_output_contains("mysite")
        .assert_output_contains("local");
}

#[laravel::test]
async fn backup_monitor_reports_healthy_and_unhealthy_backups() {
    let temp = common::temp_dir("monitor");
    let app = common::configure(&temp)
        .with_config(|config, _| {
            config.section_mut::<Config>().monitor_backups[0].health_checks =
                vec![std::sync::Arc::new(laravel_backup::MaximumAgeInDays::new(1.0))];
        })
        .create();
    app.travel_to(now());
    let events = app.scope(async || event::fake()).await;

    app.command("backup:monitor")
        .await
        .assert_failed()
        .assert_error_output_contains("The mysite backups on the local disk are considered unhealthy!")
        .assert_error_output_contains("[Maximumageindays] There are no backups of this application at all.");
    events.assert_dispatched::<laravel_backup::events::UnhealthyBackupWasFound>();

    common::create_file_on_disk(&temp.join("disks/local"), "mysite/test.zip", now(), 1);
    app.command("backup:monitor")
        .await
        .assert_successful()
        .assert_error_output_contains("The mysite backups on the local disk are considered healthy.");
    events.assert_dispatched::<laravel_backup::events::HealthyBackupWasFound>();
}

#[laravel::test]
async fn a_failed_backup_sends_the_notification_by_mail() {
    let temp = common::temp_dir("notification");
    let app = common::configure(&temp)
        .with_config(|config, _| {
            config.section_mut::<Config>().backup.source.files.include = Some(Vec::new());
        })
        .create();
    let notifications = app.scope(async || laravel::notification::fake()).await;

    app.command("backup:run --only-files").await.assert_failed();

    notifications.assert_sent_times::<laravel_backup::notifications::BackupHasFailedNotification>(1);
    notifications.assert_sent_where::<laravel_backup::notifications::BackupHasFailedNotification>(|sent| {
        sent.mail()
            .is_some_and(|mail| mail.subject() == "Failed backup of mysite (testing)")
    });
    notifications.assert_not_sent::<laravel_backup::notifications::BackupWasSuccessfulNotification>();
}
