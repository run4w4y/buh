use dioxus::prelude::*;

use crate::status_dot::StatusTone;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarSegment {
    pub count: usize,
    pub tone: StatusTone,
    pub label: String,
}

impl BarSegment {
    pub fn new(count: usize, tone: StatusTone, label: impl Into<String>) -> Self {
        Self {
            count,
            tone,
            label: label.into(),
        }
    }
}

fn bar_tone_class(tone: StatusTone) -> &'static str {
    match tone {
        StatusTone::Neutral => "bg-muted-foreground/45",
        StatusTone::Primary => "bg-primary",
        StatusTone::Success => "bg-success",
        StatusTone::Warning => "bg-warning",
        StatusTone::Destructive => "bg-destructive",
    }
}

fn segment_widths(segments: &[BarSegment]) -> Vec<(&BarSegment, f64)> {
    let total: usize = segments.iter().map(|s| s.count).sum();

    if total == 0 {
        return Vec::new();
    }

    segments
        .iter()
        .filter(|s| s.count > 0)
        .map(|s| {
            let pct = (s.count as f64 / total as f64) * 100.0;
            (s, pct)
        })
        .collect()
}

#[component]
pub fn SegmentedBar(
    segments: Vec<BarSegment>,
    #[props(default)] aria_label: Option<String>,
    #[props(default)] class: String,
) -> Element {
    let slices = segment_widths(&segments);

    let computed_label = aria_label.unwrap_or_else(|| {
        if slices.is_empty() {
            "Empty distribution".to_owned()
        } else {
            slices
                .iter()
                .map(|(seg, _)| format!("{} {}", seg.count, seg.label))
                .collect::<Vec<_>>()
                .join(", ")
        }
    });

    rsx! {
        div {
            role: "img",
            aria_label: "{computed_label}",
            class: "flex h-1.5 w-full overflow-hidden rounded-full bg-secondary/80 gap-0.5 {class}",
            for (idx, (seg, pct)) in slices.iter().enumerate() {
                div {
                    key: "seg-{idx}",
                    title: "{seg.count} {seg.label}",
                    class: "h-full first:rounded-l-full last:rounded-r-full {bar_tone_class(seg.tone)}",
                    style: "width: {pct:.2}%",
                }
            }
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn segment_widths_omits_zero_counts_and_sums_to_100() {
        let segments = vec![
            BarSegment::new(3, StatusTone::Primary, "Proxy"),
            BarSegment::new(0, StatusTone::Success, "Direct"),
            BarSegment::new(1, StatusTone::Destructive, "Reject"),
        ];

        let widths = segment_widths(&segments);

        assert_eq!(widths.len(), 2);
        assert_eq!(widths[0].0.label, "Proxy");
        assert!((widths[0].1 - 75.0).abs() < 0.01);
        assert!((widths[1].1 - 25.0).abs() < 0.01);
    }

    #[test]
    fn segment_widths_empty_when_all_zero() {
        let segments = vec![BarSegment::new(0, StatusTone::Primary, "Proxy")];

        assert!(segment_widths(&segments).is_empty());
    }
}
