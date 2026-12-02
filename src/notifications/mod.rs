//! The package's notifications: `Spatie\Backup\Notifications` in the PHP package.
//!
//! The provider listens to [`BackupHasFailed`], [`BackupWasSuccessful`], [`CleanupHasFailed`],
//! [`CleanupWasSuccessful`], [`HealthyBackupWasFound`], and [`UnhealthyBackupWasFound`], and sends
//! the matching notification to [`BackupNotifiable`] on the channels the configuration lists for
//! it, unless notifications are [disabled](crate::disable_notifications).

mod channels;

use std::sync::Arc;

use laravel::mail::{Address, Message};
use laravel::notification;
use laravel::notification::{Mail, Receives, ReceivesMail, ReceivesSlack, Selected, Slack};
use laravel::slack;
use laravel::time::Dates;
use laravel::view::{data, view};
use serde_json::{Value, json};

use self::channels::limit;
pub use self::channels::{Discord, DiscordField, DiscordMessage, Webhook};
use crate::config::{Channel, Config};
use crate::destination::BackupDestination;
use crate::events::{
    BackupHasFailed, BackupWasSuccessful, CleanupHasFailed, CleanupWasSuccessful, HealthyBackupWasFound,
    UnhealthyBackupWasFound,
};
use crate::format::Format;

/// Who receives the notifications: the addresses and webhooks of the configuration's
/// `notifications` section. `Spatie\Backup\Notifications\Notifiable`.
#[derive(Debug, Clone)]
pub struct BackupNotifiable {
    config: Arc<Config>,
}

impl BackupNotifiable {
    /// The notifiable of the configuration in use.
    pub fn new() -> Self {
        Self {
            config: crate::state::config(),
        }
    }

    /// The notifiable of `config`.
    pub fn with_config(config: Arc<Config>) -> Self {
        Self { config }
    }

    /// Where mail goes: `notifications.mail.to`.
    pub fn route_notification_for_mail(&self) -> &[String] {
        &self.config.notifications.mail.to
    }
}

impl Default for BackupNotifiable {
    fn default() -> Self {
        Self::new()
    }
}

impl PartialEq for BackupNotifiable {
    fn eq(&self, other: &Self) -> bool {
        self.config.notifications.mail.to == other.config.notifications.mail.to
    }
}

/// The first address of `notifications.mail.to`. The mail adds the others as recipients, so every
/// address receives the same email.
impl ReceivesMail for BackupNotifiable {
    fn mail_address(&self) -> Option<Address> {
        self.config.notifications.mail.to.first().map(Address::new)
    }
}

/// `notifications.slack.webhook_url`, or no Slack message when it's empty.
impl ReceivesSlack for BackupNotifiable {
    fn slack_route(&self) -> Option<slack::Route> {
        let url = &self.config.notifications.slack.webhook_url;

        (!url.is_empty()).then(|| slack::Route::webhook(url))
    }
}

/// `notifications.discord.webhook_url`.
impl Receives<Discord> for BackupNotifiable {
    fn route(&self) -> Option<String> {
        Some(self.config.notifications.discord.webhook_url.clone())
    }
}

/// `notifications.webhook.url`, or no webhook when it's empty.
impl Receives<Webhook> for BackupNotifiable {
    fn route(&self) -> Option<String> {
        let url = &self.config.notifications.webhook.url;

        (!url.is_empty()).then(|| url.clone())
    }
}

/// What every notification shares: `BaseNotification`.
#[derive(Debug, Clone)]
pub struct NotificationData {
    config: Arc<Config>,
    application_name: String,
    properties: Vec<(String, String)>,
}

impl NotificationData {
    /// Reads the backups on the event's destination for the notification's details:
    /// `backupDestinationProperties`.
    ///
    /// # Errors
    ///
    /// Fails when the backups can't be read.
    pub async fn load(disk_name: Option<&str>, backup_name: Option<&str>) -> laravel::Result<Self> {
        let config = crate::state::config();
        let application_name = application_name();

        let properties = match (disk_name, backup_name) {
            (Some(disk_name), Some(backup_name)) if !disk_name.is_empty() && !backup_name.is_empty() => {
                destination_properties(&application_name, disk_name, backup_name).await?
            }
            _ => Vec::new(),
        };

        Ok(Self {
            config,
            application_name,
            properties,
        })
    }

    /// `applicationName()`: the application's name and environment.
    pub fn application_name(&self) -> &str {
        &self.application_name
    }

    /// The destination's details, by label: the application, backup, and disk names, the newest
    /// backup's size, the number of backups, the storage used, and the newest and oldest backup
    /// dates.
    pub fn properties(&self) -> &[(String, String)] {
        &self.properties
    }

    fn mail(&self, error: bool, subject: String, lines: Vec<String>) -> Message {
        let from = &self.config.notifications.mail.from;
        let app_from = laravel::config().mail.from.clone();
        let mut address = Address::new(from.address.clone().unwrap_or_else(|| app_from.email().to_owned()));
        if let Some(name) = from.name.clone().or_else(|| app_from.name().map(str::to_owned)) {
            address = address.with_name(name);
        }

        let mut lines = lines;
        lines.extend(self.properties.iter().map(|(name, value)| format!("{name}: {value}")));

        let greeting = if error { "Whoops!" } else { "Hello!" };
        let app_name = laravel::config().app.name.clone();

        let mut message = Message::new()
            .from(address)
            .subject(subject)
            .view(view("backup::notification", data! { greeting, lines, app_name }));

        let others: Vec<Address> = self
            .config
            .notifications
            .mail
            .to
            .iter()
            .skip(1)
            .map(Address::new)
            .collect();
        if !others.is_empty() {
            message = message.to(others);
        }

        message
    }

    fn slack(&self, content: String, attachments: Vec<(String, String)>) -> slack::Message {
        let config = &self.config.notifications.slack;
        let mut message = slack::Message::new(content.clone()).section(slack::Section::new(limit(&content, 2900)));

        for (title, body) in attachments {
            message = message.section(slack::Section::new(limit(&format!("*{title}*\n{body}"), 2900)));
        }

        if !self.properties.is_empty() {
            message = message.section(
                slack::Section::default().fields(
                    self.properties
                        .iter()
                        .take(10)
                        .map(|(name, value)| (name.clone(), limit(value, 1900))),
                ),
            );
        }

        if let Some(username) = &config.username {
            message = message.username(username);
        }
        if let Some(icon) = &config.icon {
            message = if icon.starts_with(':') {
                message.icon_emoji(icon)
            } else {
                message.icon_url(icon)
            };
        }

        message
    }

    fn discord(&self) -> DiscordMessage {
        let config = &self.config.notifications.discord;

        DiscordMessage::new().from(&config.username, Some(config.avatar_url.clone()))
    }
}

/// `applicationName()`: `"<APP_NAME> (<environment>)"`.
pub(crate) fn application_name() -> String {
    let config = laravel::config();
    let name = if !config.app.name.is_empty() {
        config.app.name.clone()
    } else if !config.app.url.is_empty() {
        config.app.url.clone()
    } else {
        "Laravel".to_owned()
    };

    format!("{name} ({})", config.app.env)
}

async fn destination_properties(
    application_name: &str,
    disk_name: &str,
    backup_name: &str,
) -> laravel::Result<Vec<(String, String)>> {
    let destination = BackupDestination::create(disk_name, backup_name);
    destination.fresh();

    let newest = destination.newest_backup().await?;
    let oldest = destination.oldest_backup().await?;
    let backups = destination.backups().await?;

    let no_backups = "No backups were made yet".to_owned();
    let date = |date: laravel::time::Timestamp| date.format("%Y/%m/%d %H:%M:%S");

    let newest_size = match &newest {
        Some(backup) => Format::human_readable_size(backup.size_in_bytes().await? as f64),
        None => no_backups.clone(),
    };
    let newest_date = match &newest {
        Some(backup) => date(backup.date().await?),
        None => no_backups.clone(),
    };
    let oldest_date = match &oldest {
        Some(backup) => date(backup.date().await?),
        None => no_backups.clone(),
    };

    let properties = vec![
        ("Application name".to_owned(), application_name.to_owned()),
        ("Backup name".to_owned(), backup_name.to_owned()),
        ("Disk".to_owned(), disk_name.to_owned()),
        ("Newest backup size".to_owned(), newest_size),
        ("Number of backups".to_owned(), backups.len().to_string()),
        (
            "Total storage used".to_owned(),
            Format::human_readable_size(backups.size().await? as f64),
        ),
        ("Newest backup date".to_owned(), newest_date),
        ("Oldest backup date".to_owned(), oldest_date),
    ];

    // `collect()->filter()` drops the values PHP counts as false: empty strings and "0"...
    Ok(properties
        .into_iter()
        .filter(|(_, value)| !value.is_empty() && value != "0")
        .collect())
}

/// Implements the notification traits for one of the package's notifications.
macro_rules! backup_notification {
    ($name:ident, $channels:ident) => {
        #[notification]
        impl $name {
            fn mail(&self, _notifiable: &BackupNotifiable) -> laravel::Result<Message> {
                Ok(self.to_mail())
            }

            fn slack(&self, _notifiable: &BackupNotifiable) -> laravel::Result<slack::Message> {
                Ok(self.to_slack())
            }

            #[via(Discord)]
            fn discord(&self, _notifiable: &BackupNotifiable) -> laravel::Result<DiscordMessage> {
                Ok(self.to_discord())
            }

            #[via(Webhook)]
            fn webhook(&self, _notifiable: &BackupNotifiable) -> laravel::Result<Value> {
                Ok(self.to_webhook())
            }

            fn channels(&self, _notifiable: &BackupNotifiable, channels: &mut Selected<Self, BackupNotifiable>) {
                for channel in self
                    .data
                    .config
                    .notifications
                    .notifications
                    .$channels
                    .iter()
                    .copied()
                {
                    match channel {
                        Channel::Mail => {
                            channels.add(Mail);
                        }
                        Channel::Slack => {
                            channels.add(Slack);
                        }
                        Channel::Discord => {
                            channels.add(Discord);
                        }
                        Channel::Webhook => {
                            channels.add(Webhook);
                        }
                    }
                }
            }
        }
    };
}

/// A backup failed: `BackupHasFailedNotification`.
#[derive(Debug, Clone)]
pub struct BackupHasFailedNotification {
    /// The event.
    pub event: BackupHasFailed,
    /// What the notification shares with the others.
    pub data: NotificationData,
}

backup_notification!(BackupHasFailedNotification, backup_has_failed);

impl BackupHasFailedNotification {
    /// The email.
    pub fn to_mail(&self) -> Message {
        let app = self.data.application_name();
        let message = self.event.exception.to_string();

        self.data.mail(
            true,
            format!("Failed backup of {app}"),
            vec![
                format!("Important: An error occurred while backing up {app}"),
                format!("Exception message: {message}"),
                format!("Exception trace: {}", crate::job::trace(&self.event.exception)),
            ],
        )
    }

    /// The Slack message.
    pub fn to_slack(&self) -> slack::Message {
        self.data.slack(
            format!("Failed backup of {}", self.data.application_name()),
            vec![
                ("Exception message".into(), self.event.exception.to_string()),
                ("Exception trace".into(), crate::job::trace(&self.event.exception)),
            ],
        )
    }

    /// The Discord message.
    pub fn to_discord(&self) -> DiscordMessage {
        self.data
            .discord()
            .error()
            .title(format!("Failed backup of {}", self.data.application_name()))
            .fields([("Exception message", self.event.exception.to_string())], true)
    }

    /// The webhook's JSON.
    pub fn to_webhook(&self) -> Value {
        json!({
            "type": "backup_failed",
            "application_name": self.data.application_name(),
            "exception": self.event.exception.to_string(),
            "disk_name": self.event.disk_name,
            "backup_name": self.event.backup_name,
        })
    }
}

/// A backup was copied to a disk: `BackupWasSuccessfulNotification`.
#[derive(Debug, Clone)]
pub struct BackupWasSuccessfulNotification {
    /// The event.
    pub event: BackupWasSuccessful,
    /// What the notification shares with the others.
    pub data: NotificationData,
}

backup_notification!(BackupWasSuccessfulNotification, backup_was_successful);

impl BackupWasSuccessfulNotification {
    /// The email.
    pub fn to_mail(&self) -> Message {
        let app = self.data.application_name();

        self.data.mail(
            false,
            format!("Successful new backup of {app}"),
            vec![format!(
                "Great news, a new backup of {app} was successfully created on the disk named {}.",
                self.event.disk_name
            )],
        )
    }

    /// The Slack message.
    pub fn to_slack(&self) -> slack::Message {
        self.data.slack("Successful new backup!".into(), Vec::new())
    }

    /// The Discord message.
    pub fn to_discord(&self) -> DiscordMessage {
        self.data
            .discord()
            .success()
            .title("Successful new backup!")
            .fields(self.data.properties().iter().cloned(), true)
    }

    /// The webhook's JSON.
    pub fn to_webhook(&self) -> Value {
        json!({
            "type": "backup_successful",
            "application_name": self.data.application_name(),
            "disk_name": self.event.disk_name,
            "backup_name": self.event.backup_name,
        })
    }
}

/// Cleaning up failed: `CleanupHasFailedNotification`.
#[derive(Debug, Clone)]
pub struct CleanupHasFailedNotification {
    /// The event.
    pub event: CleanupHasFailed,
    /// What the notification shares with the others.
    pub data: NotificationData,
}

backup_notification!(CleanupHasFailedNotification, cleanup_has_failed);

impl CleanupHasFailedNotification {
    /// The email.
    pub fn to_mail(&self) -> Message {
        let app = self.data.application_name();

        self.data.mail(
            true,
            format!("Cleaning up the backups of {app} failed."),
            vec![
                format!("An error occurred while cleaning up the backups of {app}"),
                format!("Exception message: {}", self.event.exception),
                format!("Exception trace: {}", crate::job::trace(&self.event.exception)),
            ],
        )
    }

    /// The Slack message. The PHP package titles the trace with the untranslated key
    /// `backup::notifications.exception_message_trace`, and so does this port.
    pub fn to_slack(&self) -> slack::Message {
        self.data.slack(
            format!("Cleaning up the backups of {} failed.", self.data.application_name()),
            vec![
                ("Exception message".into(), self.event.exception.to_string()),
                (
                    "backup::notifications.exception_message_trace".into(),
                    crate::job::trace(&self.event.exception),
                ),
            ],
        )
    }

    /// The Discord message.
    pub fn to_discord(&self) -> DiscordMessage {
        self.data
            .discord()
            .error()
            .title(format!(
                "Cleaning up the backups of {} failed.",
                self.data.application_name()
            ))
            .fields([("Exception message", self.event.exception.to_string())], true)
    }

    /// The webhook's JSON.
    pub fn to_webhook(&self) -> Value {
        json!({
            "type": "cleanup_failed",
            "application_name": self.data.application_name(),
            "exception": self.event.exception.to_string(),
            "disk_name": self.event.disk_name,
            "backup_name": self.event.backup_name,
        })
    }
}

/// The backups on a disk were cleaned up: `CleanupWasSuccessfulNotification`.
#[derive(Debug, Clone)]
pub struct CleanupWasSuccessfulNotification {
    /// The event.
    pub event: CleanupWasSuccessful,
    /// What the notification shares with the others.
    pub data: NotificationData,
}

backup_notification!(CleanupWasSuccessfulNotification, cleanup_was_successful);

impl CleanupWasSuccessfulNotification {
    /// The email.
    pub fn to_mail(&self) -> Message {
        let app = self.data.application_name();

        self.data.mail(
            false,
            format!("Clean up of {app} backups successful"),
            vec![format!(
                "The clean up of the {app} backups on the disk named {} was successful.",
                self.event.disk_name
            )],
        )
    }

    /// The Slack message.
    pub fn to_slack(&self) -> slack::Message {
        self.data.slack("Clean up of backups successful!".into(), Vec::new())
    }

    /// The Discord message.
    pub fn to_discord(&self) -> DiscordMessage {
        self.data
            .discord()
            .success()
            .title("Clean up of backups successful!")
            .fields(self.data.properties().iter().cloned(), true)
    }

    /// The webhook's JSON.
    pub fn to_webhook(&self) -> Value {
        json!({
            "type": "cleanup_successful",
            "application_name": self.data.application_name(),
            "disk_name": self.event.disk_name,
            "backup_name": self.event.backup_name,
        })
    }
}

/// The backups on a disk are healthy: `HealthyBackupWasFoundNotification`.
#[derive(Debug, Clone)]
pub struct HealthyBackupWasFoundNotification {
    /// The event.
    pub event: HealthyBackupWasFound,
    /// What the notification shares with the others.
    pub data: NotificationData,
}

backup_notification!(HealthyBackupWasFoundNotification, healthy_backup_was_found);

impl HealthyBackupWasFoundNotification {
    /// The email.
    pub fn to_mail(&self) -> Message {
        let app = self.data.application_name();

        self.data.mail(
            false,
            format!("The backups for {app} on disk {} are healthy", self.event.disk_name),
            vec![format!("The backups for {app} are considered healthy. Good job!")],
        )
    }

    /// The Slack message.
    pub fn to_slack(&self) -> slack::Message {
        self.data.slack(
            format!("The backups for {} are healthy", self.data.application_name()),
            Vec::new(),
        )
    }

    /// The Discord message.
    pub fn to_discord(&self) -> DiscordMessage {
        self.data
            .discord()
            .success()
            .title(format!("The backups for {} are healthy", self.data.application_name()))
            .fields(self.data.properties().iter().cloned(), true)
    }

    /// The webhook's JSON.
    pub fn to_webhook(&self) -> Value {
        json!({
            "type": "healthy_backup_found",
            "application_name": self.data.application_name(),
            "disk_name": self.event.disk_name,
            "backup_name": self.event.backup_name,
        })
    }
}

/// The backups on a disk are unhealthy: `UnhealthyBackupWasFoundNotification`.
#[derive(Debug, Clone)]
pub struct UnhealthyBackupWasFoundNotification {
    /// The event.
    pub event: UnhealthyBackupWasFound,
    /// What the notification shares with the others.
    pub data: NotificationData,
}

backup_notification!(UnhealthyBackupWasFoundNotification, unhealthy_backup_was_found);

impl UnhealthyBackupWasFoundNotification {
    fn problem(&self) -> String {
        self.event
            .failure_messages
            .iter()
            .map(|failure| format!("[{}] {}", failure.check, failure.message))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The email.
    pub fn to_mail(&self) -> Message {
        let app = self.data.application_name();
        let mut lines = vec![format!(
            "The backups for {app} on disk {} are unhealthy.",
            self.event.disk_name
        )];
        lines.extend(
            self.event
                .failure_messages
                .iter()
                .map(|failure| format!("- [{}] {}", failure.check, failure.message)),
        );

        self.data
            .mail(true, format!("Important: The backups for {app} are unhealthy"), lines)
    }

    /// The Slack message.
    pub fn to_slack(&self) -> slack::Message {
        self.data.slack(
            format!(
                "Important: The backups for {} are unhealthy. {}",
                self.data.application_name(),
                self.problem()
            ),
            Vec::new(),
        )
    }

    /// The Discord message.
    pub fn to_discord(&self) -> DiscordMessage {
        self.data
            .discord()
            .error()
            .title(format!(
                "Important: The backups for {} are unhealthy. {}",
                self.data.application_name(),
                self.problem()
            ))
            .fields(self.data.properties().iter().cloned(), true)
    }

    /// The webhook's JSON.
    pub fn to_webhook(&self) -> Value {
        json!({
            "type": "unhealthy_backup_found",
            "application_name": self.data.application_name(),
            "disk_name": self.event.disk_name,
            "backup_name": self.event.backup_name,
            "failures": self.event.failure_messages,
        })
    }
}

/// Registers the listeners that send the notifications: `EventHandler::subscribe`.
pub(crate) fn listen(events: &mut laravel::event::Dispatcher) {
    use laravel::event::Event;

    events
        .listen(async |event: Event<BackupHasFailed>| {
            if !crate::state::notifications_enabled() {
                return Ok(());
            }
            let data = NotificationData::load(event.disk_name.as_deref(), event.backup_name.as_deref()).await?;
            send(BackupHasFailedNotification {
                event: (*event).clone(),
                data,
            })
            .await
        })
        .listen(async |event: Event<BackupWasSuccessful>| {
            if !crate::state::notifications_enabled() {
                return Ok(());
            }
            let data = NotificationData::load(Some(&event.disk_name), Some(&event.backup_name)).await?;
            send(BackupWasSuccessfulNotification {
                event: (*event).clone(),
                data,
            })
            .await
        })
        .listen(async |event: Event<CleanupHasFailed>| {
            if !crate::state::notifications_enabled() {
                return Ok(());
            }
            let data = NotificationData::load(event.disk_name.as_deref(), event.backup_name.as_deref()).await?;
            send(CleanupHasFailedNotification {
                event: (*event).clone(),
                data,
            })
            .await
        })
        .listen(async |event: Event<CleanupWasSuccessful>| {
            if !crate::state::notifications_enabled() {
                return Ok(());
            }
            let data = NotificationData::load(Some(&event.disk_name), Some(&event.backup_name)).await?;
            send(CleanupWasSuccessfulNotification {
                event: (*event).clone(),
                data,
            })
            .await
        })
        .listen(async |event: Event<HealthyBackupWasFound>| {
            if !crate::state::notifications_enabled() {
                return Ok(());
            }
            let data = NotificationData::load(Some(&event.disk_name), Some(&event.backup_name)).await?;
            send(HealthyBackupWasFoundNotification {
                event: (*event).clone(),
                data,
            })
            .await
        })
        .listen(async |event: Event<UnhealthyBackupWasFound>| {
            if !crate::state::notifications_enabled() {
                return Ok(());
            }
            let data = NotificationData::load(Some(&event.disk_name), Some(&event.backup_name)).await?;
            send(UnhealthyBackupWasFoundNotification {
                event: (*event).clone(),
                data,
            })
            .await
        });
}

async fn send<T: notification::Notification<BackupNotifiable>>(notification: T) -> laravel::Result<()> {
    let notifiable = BackupNotifiable::new();

    notification::to(&notifiable).send(notification).await?;

    Ok(())
}
