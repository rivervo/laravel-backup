//! The Discord and webhook notification channels: `Notifications\Channels` in the PHP package.

use laravel::http::client;
use laravel::notification;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Posts a [`DiscordMessage`] to a Discord webhook: `DiscordChannel`.
#[derive(Debug, Clone, Copy)]
pub struct Discord;

#[notification::channel(name = "laravel-backup-discord")]
impl Discord {
    async fn send(webhook_url: String, message: DiscordMessage) -> laravel::Result<()> {
        client::post(webhook_url).json(message.to_array()).await?;

        Ok(())
    }
}

/// Posts JSON to a URL: `WebhookChannel`. Useful for Mattermost, Microsoft Teams, or custom
/// integrations.
#[derive(Debug, Clone, Copy)]
pub struct Webhook;

#[notification::channel(name = "laravel-backup-webhook")]
impl Webhook {
    async fn send(url: String, data: Value) -> laravel::Result<()> {
        client::post(url).json(&data).await?;

        Ok(())
    }
}

/// A Discord webhook message with one embed: `DiscordMessage`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscordMessage {
    username: String,
    avatar_url: Option<String>,
    title: String,
    description: String,
    fields: Vec<DiscordField>,
    timestamp: Option<String>,
    footer: Option<String>,
    color: Option<String>,
    url: String,
}

/// One field of a [`DiscordMessage`]'s embed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscordField {
    /// The field's name.
    pub name: String,
    /// The field's value.
    pub value: String,
    /// Whether the field shows inline.
    pub inline: bool,
}

impl Default for DiscordMessage {
    fn default() -> Self {
        Self {
            username: "Laravel Backup".into(),
            avatar_url: None,
            title: String::new(),
            description: String::new(),
            fields: Vec::new(),
            timestamp: None,
            footer: None,
            color: None,
            url: String::new(),
        }
    }
}

impl DiscordMessage {
    /// `COLOR_SUCCESS`.
    pub const COLOR_SUCCESS: &'static str = "0b6623";
    /// `COLOR_WARNING`.
    pub const COLOR_WARNING: &'static str = "fD6a02";
    /// `COLOR_ERROR`.
    pub const COLOR_ERROR: &'static str = "e32929";

    /// An empty message from `Laravel Backup`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the sender's name, and its avatar when given.
    #[must_use]
    pub fn from(mut self, username: impl Into<String>, avatar_url: Option<String>) -> Self {
        self.username = username.into();
        if let Some(avatar_url) = avatar_url {
            self.avatar_url = Some(avatar_url);
        }
        self
    }

    /// Sets the embed's URL.
    #[must_use]
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = url.into();
        self
    }

    /// Sets the embed's title.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// Sets the embed's description.
    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// Sets the embed's timestamp.
    #[must_use]
    pub fn timestamp(mut self, timestamp: laravel::time::Timestamp) -> Self {
        self.timestamp = Some(iso8601(timestamp));
        self
    }

    /// Sets the embed's footer.
    #[must_use]
    pub fn footer(mut self, footer: impl Into<String>) -> Self {
        self.footer = Some(footer.into());
        self
    }

    /// Colors the embed green.
    #[must_use]
    pub fn success(mut self) -> Self {
        self.color = Some(Self::COLOR_SUCCESS.into());
        self
    }

    /// Colors the embed orange.
    #[must_use]
    pub fn warning(mut self) -> Self {
        self.color = Some(Self::COLOR_WARNING.into());
        self
    }

    /// Colors the embed red.
    #[must_use]
    pub fn error(mut self) -> Self {
        self.color = Some(Self::COLOR_ERROR.into());
        self
    }

    /// Adds fields, by label and value.
    #[must_use]
    pub fn fields<L, V>(mut self, fields: impl IntoIterator<Item = (L, V)>, inline: bool) -> Self
    where
        L: Into<String>,
        V: Into<String>,
    {
        for (label, value) in fields {
            self.fields.push(DiscordField {
                name: limit(&label.into(), 250),
                value: limit(&value.into(), 1000),
                inline,
            });
        }
        self
    }

    /// The fields.
    pub fn field_list(&self) -> &[DiscordField] {
        &self.fields
    }

    /// The JSON body Discord receives: `toArray()`.
    pub fn to_array(&self) -> Value {
        let color = self
            .color
            .as_deref()
            .and_then(|color| i64::from_str_radix(color, 16).ok())
            .unwrap_or(0);

        let mut data = json!({
            "avatar_url": self.avatar_url,
            "embeds": [{
                "title": limit(&self.title, 250),
                "url": self.url,
                "type": "rich",
                "description": limit(&self.description, 4000),
                "fields": self.fields.iter().take(25).collect::<Vec<_>>(),
                "color": color,
                "footer": {
                    "text": self.footer.as_deref().map(|footer| limit(footer, 2000)).unwrap_or_default(),
                },
                "timestamp": self.timestamp.clone().unwrap_or_else(|| json_date(laravel::now().timestamp())),
            }],
        });

        if !self.username.is_empty() {
            data["username"] = Value::String(self.username.clone());
        }

        data
    }
}

/// `Str::limit`: the first `limit` characters and `...` when the text is longer.
pub(crate) fn limit(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }

    let truncated: String = text.chars().take(limit).collect();

    format!("{}...", truncated.trim_end())
}

/// How a Carbon date serializes to JSON: `2026-12-02T07:35:00.000000Z`.
fn json_date(timestamp: laravel::time::Timestamp) -> String {
    format!(
        "{}.{:06}Z",
        timestamp.strftime("%Y-%m-%dT%H:%M:%S"),
        timestamp.subsec_microsecond()
    )
}

/// Carbon's `toIso8601String`.
fn iso8601(timestamp: laravel::time::Timestamp) -> String {
    timestamp.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string()
}

#[cfg(test)]
mod tests {
    use super::{DiscordMessage, limit};

    #[test]
    fn it_resizes_the_embed_title_description_and_footer() {
        let long = "a".repeat(5000);
        let message = DiscordMessage::new()
            .timestamp(laravel::time::Timestamp::UNIX_EPOCH)
            .title(&long)
            .description(&long)
            .footer(&long);
        let data = message.to_array();
        let embed = &data["embeds"][0];

        assert!(embed["title"].as_str().unwrap().len() < 256);
        assert!(embed["description"].as_str().unwrap().len() < 4096);
        assert!(embed["footer"]["text"].as_str().unwrap().len() < 2048);
    }

    #[test]
    fn it_resizes_fields() {
        let fields: Vec<(String, String)> = (0..50).map(|n| (format!("word{n}"), "value".into())).collect();
        let message = DiscordMessage::new()
            .timestamp(laravel::time::Timestamp::UNIX_EPOCH)
            .fields(fields, true);
        assert_eq!(message.to_array()["embeds"][0]["fields"].as_array().unwrap().len(), 25);

        let message = DiscordMessage::new()
            .timestamp(laravel::time::Timestamp::UNIX_EPOCH)
            .fields([("n".repeat(300), "v".repeat(2000))], true);
        let field = &message.to_array()["embeds"][0]["fields"][0];
        assert!(field["name"].as_str().unwrap().len() < 256);
        assert!(field["value"].as_str().unwrap().len() < 1024);
    }

    #[test]
    fn it_leaves_out_an_empty_username_and_colors_the_embed() {
        let data = DiscordMessage::new()
            .timestamp(laravel::time::Timestamp::UNIX_EPOCH)
            .from("", Some(String::new()))
            .error()
            .to_array();

        assert!(data.get("username").is_none());
        assert_eq!(data["avatar_url"], "");
        assert_eq!(data["embeds"][0]["color"], 0xe32929);
        assert_eq!(limit("abcdef", 3), "abc...");
    }
}
