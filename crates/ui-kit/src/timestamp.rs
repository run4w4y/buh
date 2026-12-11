use chrono::{DateTime, FixedOffset, Utc};
use dioxus::prelude::*;

use crate::browser::format_local_timestamp;
use crate::tooltip::Tooltip;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TimestampDisplay {
    #[default]
    Relative,
    Short,
    Full,
}

#[component]
pub fn Timestamp(
    value: String,
    #[props(default)] display: TimestampDisplay,
    #[props(default)] class: String,
) -> Element {
    let parsed = parse_utc(&value);
    let fallback_label = parsed
        .map(|dt| match display {
            TimestampDisplay::Full => format_utc_full(dt),
            TimestampDisplay::Short | TimestampDisplay::Relative => format_utc_short(dt),
        })
        .unwrap_or_else(|| value.clone());
    let fallback_title = parsed.map(format_utc_full).unwrap_or_else(|| value.clone());

    let mut label = use_signal(|| fallback_label.clone());
    let mut tooltip = use_signal(|| fallback_title.clone());

    let value_for_effect = value.clone();
    let parsed_ts = parsed.map(|dt| dt.timestamp());

    use_effect(use_reactive!(|(parsed_ts, display, value_for_effect)| {
        let Some(target_secs) = parsed_ts else {
            label.set(value_for_effect.clone());
            tooltip.set(value_for_effect);
            return;
        };

        let Some(target_dt) = DateTime::from_timestamp(target_secs, 0) else {
            return;
        };

        if let Some(local) = format_local_timestamp((target_secs * 1000) as f64) {
            tooltip.set(local.full.clone());

            let next_label = match display {
                TimestampDisplay::Full => local.full,
                TimestampDisplay::Short => local.short,
                TimestampDisplay::Relative => {
                    format_relative_or_short(target_dt, local.now_secs, Some(&local.short))
                }
            };

            label.set(next_label);
        } else {
            tooltip.set(format_utc_full(target_dt));
            label.set(match display {
                TimestampDisplay::Full => format_utc_full(target_dt),
                TimestampDisplay::Short | TimestampDisplay::Relative => format_utc_short(target_dt),
            });
        }
    }));

    let tip = tooltip.read().clone();

    rsx! {
        Tooltip { content: tip.clone(),
            time {
                datetime: "{value}",
                title: "{tip}",
                class: "tabular-nums {class}",
                "{label}"
            }
        }
    }
}

fn parse_utc(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::<FixedOffset>::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

pub fn format_utc_short(dt: DateTime<Utc>) -> String {
    dt.format("%b %-d, %H:%M UTC").to_string()
}

pub fn format_utc_full(dt: DateTime<Utc>) -> String {
    dt.format("%b %-d, %Y, %H:%M:%S UTC").to_string()
}

pub fn format_relative_or_short(
    target: DateTime<Utc>,
    now_secs: i64,
    local_short: Option<&str>,
) -> String {
    let delta = now_secs - target.timestamp();

    if delta < -60 {
        return local_short
            .map(str::to_owned)
            .unwrap_or_else(|| format_utc_short(target));
    }

    if delta < 45 {
        return "Just now".to_owned();
    }

    if delta < 3600 {
        let mins = (delta + 30) / 60;
        return format!("{mins}m ago");
    }

    if delta < 86_400 {
        let hours = delta / 3600;
        return format!("{hours}h ago");
    }

    if delta < 7 * 86_400 {
        let days = delta / 86_400;
        return format!("{days}d ago");
    }

    local_short
        .map(str::to_owned)
        .unwrap_or_else(|| format_utc_short(target))
}

#[cfg(test)]
mod test {
    use super::{format_relative_or_short, format_utc_full, format_utc_short, parse_utc};

    #[test]
    fn formats_relative_buckets_and_falls_back_for_older_dates() {
        let target = parse_utc("2026-12-06T22:40:15.704667900+00:00").expect("valid rfc3339");
        let ts = target.timestamp();

        assert_eq!(format_relative_or_short(target, ts + 10, None), "Just now");
        assert_eq!(format_relative_or_short(target, ts + 185, None), "3m ago");
        assert_eq!(format_relative_or_short(target, ts + 7_500, None), "2h ago");
        assert_eq!(
            format_relative_or_short(target, ts + 3 * 86_400, None),
            "3d ago"
        );
        assert_eq!(
            format_relative_or_short(target, ts + 10 * 86_400, Some("Dec 6, 10:40 PM")),
            "Dec 6, 10:40 PM"
        );
        assert_eq!(format_utc_short(target), "Dec 6, 22:40 UTC");
        assert_eq!(format_utc_full(target), "Dec 6, 2026, 22:40:15 UTC");
    }
}
