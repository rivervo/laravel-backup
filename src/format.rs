//! `Spatie\Backup\Helpers\Format`.

use laravel::time::{Dates, Timestamp};

/// Formatting helpers for sizes and dates.
pub struct Format;

impl Format {
    /// `Format::humanReadableSize`: `1.5 MB`, or `0 KB` for nothing.
    pub fn human_readable_size(size_in_bytes: f64) -> String {
        const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];

        if size_in_bytes == 0.0 {
            return format!("0 {}", UNITS[1]);
        }

        let mut size = size_in_bytes;
        let mut unit = 0;
        while size > 1024.0 {
            size /= 1024.0;
            unit += 1;
        }

        let rounded = (size * 100.0).round() / 100.0;
        // PHP's units stop at TB; a larger size reads past the end of the array there.
        let unit = UNITS.get(unit).copied().unwrap_or("");

        format!("{} {unit}", php_float(rounded))
    }

    /// `Format::emoji`: ✅ or ❌.
    pub fn emoji(value: bool) -> &'static str {
        if value { "✅" } else { "❌" }
    }

    /// `Format::ageInDays`: `1.50 (1 day ago)`.
    pub fn age_in_days(date: Timestamp) -> String {
        let minutes = laravel::now().timestamp().duration_since(date).as_secs_f64() / 60.0;
        let days = (minutes / (24.0 * 60.0) * 100.0).round() / 100.0;

        format!("{days:.2} ({})", date.for_humans())
    }
}

/// A float as PHP prints it: no trailing `.0`.
fn php_float(value: f64) -> String {
    let text = format!("{value}");

    text.strip_suffix(".0").map(str::to_owned).unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use super::Format;

    #[test]
    fn it_can_determine_a_human_readable_filesize() {
        assert_eq!(Format::human_readable_size(10.0), "10 B");
        assert_eq!(Format::human_readable_size(100.0), "100 B");
        assert_eq!(Format::human_readable_size(1000.0), "1000 B");
        assert_eq!(Format::human_readable_size(10000.0), "9.77 KB");
        assert_eq!(Format::human_readable_size(1_000_000.0), "976.56 KB");
        assert_eq!(Format::human_readable_size(10_000_000.0), "9.54 MB");
        assert_eq!(Format::human_readable_size(10_000_000_000.0), "9.31 GB");
        assert_eq!(Format::human_readable_size(0.0), "0 KB");
    }

    #[test]
    fn it_formats_emoji() {
        assert_eq!(Format::emoji(true), "✅");
        assert_eq!(Format::emoji(false), "❌");
    }
}
