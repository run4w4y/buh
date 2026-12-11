use dioxus::prelude::*;
use domain::{BundleItem, DiagnosticSeverity, RuleCapabilities};
#[cfg(test)]
use dsl_ide::analyze_incremental;
use dsl_ide::{Analysis, DiagnosticSeverity as IdeSeverity, IncrementalCst};
use rules_opt::{CanonicalId, RuleResolver, compile_policy};
use ui_kit::{
    Button, ButtonSize, ButtonVariant, EditorDiagnostic, Icon, IconName, IconSize, Popover,
    PopoverAlign, StatusDot, StatusTone, Switch,
};

use super::{format_editor_counts, statement_line_spans};

#[derive(Clone, PartialEq)]
struct Finding {
    lines: Option<(usize, usize)>,
    include_path: Vec<String>,
    error: bool,
    message: String,
    help: Option<String>,
    clients: Vec<String>,
}

#[derive(Clone, PartialEq)]
pub(super) struct Report {
    counts: String,
    findings: Vec<Finding>,
}

impl Report {
    pub(super) fn inline_compatibility(&self, show: bool) -> Vec<EditorDiagnostic> {
        self.findings
            .iter()
            .filter(|f| !f.clients.is_empty() && (show || f.error))
            .filter_map(|f| {
                let (start, end) = f.lines?;
                Some(
                    EditorDiagnostic::builder()
                        .line(start)
                        .column(1)
                        .end_line(end)
                        .is_warning(!f.error)
                        .message(format!("{}: {}", f.clients.join(", "), f.message))
                        .maybe_help(f.help.clone())
                        .build(),
                )
            })
            .collect()
    }
}

#[cfg(test)]
pub(super) fn report(
    cst: &IncrementalCst,
    resolver: &dyn RuleResolver,
    id: Option<&CanonicalId>,
    targets: &[(String, RuleCapabilities)],
) -> Report {
    let analysis = analyze_incremental(
        cst,
        &dsl_ide::IdeContext {
            resolver,
            from: id,
            ..Default::default()
        },
    );

    report_with_analysis(cst, &analysis, resolver, id, targets)
}

pub(super) fn report_with_analysis(
    cst: &IncrementalCst,
    analysis: &Analysis,
    resolver: &dyn RuleResolver,
    id: Option<&CanonicalId>,
    targets: &[(String, RuleCapabilities)],
) -> Report {
    let includes = analysis
        .items
        .iter()
        .filter(|item| matches!(item, BundleItem::Include { .. }))
        .count();

    let mut result = Report {
        counts: format_editor_counts(analysis.rule_count, includes),
        findings: analysis
            .diagnostics
            .iter()
            .map(|diag| Finding {
                lines: Some((diag.line, diag.line)),
                include_path: Vec::new(),
                error: diag.severity == IdeSeverity::Error,
                message: diag.message.clone(),
                help: diag.help.clone(),
                clients: Vec::new(),
            })
            .collect(),
    };

    if analysis.has_errors() || analysis.items.is_empty() || targets.is_empty() {
        return result;
    }

    // The IDE already presents target-independent diagnostics (including syntax-aware
    // versions of compiler findings). Only add differences introduced by a target.
    let baseline = compile_policy(id, &analysis.items, resolver, None).diagnostics;
    let lines: Vec<_> = statement_line_spans(cst).collect();

    for (client, caps) in targets {
        let compiled = compile_policy(id, &analysis.items, resolver, Some(caps));
        for diag in compiled.diagnostics {
            if diag.severity == DiagnosticSeverity::Info || baseline.contains(&diag) {
                continue;
            }

            let (span, include_path) = diag
                .origin
                .map(|origin| {
                    (
                        lines.get(origin.root_item_index).copied(),
                        origin.include_path,
                    )
                })
                .unwrap_or_default();
            let error = diag.severity == DiagnosticSeverity::Error;
            let (message, help) = match diag.code.as_str() {
                "lowering-budget-exceeded" => (
                    "This expression is too complex for this client.".to_owned(),
                    Some("Split it into simpler rules.".to_owned()),
                ),
                "bucket-priority-conflict" => (
                    "This client may apply a later rule instead of this one.".to_owned(),
                    Some("Avoid overlapping rules with different actions.".to_owned()),
                ),
                _ => (diag.message, diag.help),
            };

            if let Some(existing) = result.findings.iter_mut().find(|f| {
                !f.clients.is_empty()
                    && f.lines == span
                    && f.include_path == include_path
                    && f.error == error
                    && f.message == message
                    && f.help == help
            }) {
                if !existing.clients.contains(client) {
                    existing.clients.push(client.clone());
                }
            } else {
                result.findings.push(Finding {
                    lines: span,
                    include_path,
                    error,
                    message,
                    help,
                    clients: vec![client.clone()],
                });
            }
        }
    }

    result
}

#[component]
pub(super) fn StudioFooter(report: Memo<Report>, mut show_compatibility: Signal<bool>) -> Element {
    let mut open = use_signal(|| false);
    let report = report.read();
    let findings: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.error || f.clients.is_empty() || *show_compatibility.read())
        .collect();
    let errors = findings.iter().filter(|f| f.error).count();
    let warnings = findings.len() - errors;
    let tone = if errors > 0 {
        StatusTone::Destructive
    } else if warnings > 0 {
        StatusTone::Warning
    } else {
        StatusTone::Success
    };

    rsx! {
        footer { aria_label: "Rule diagnostics", class: "flex h-9 shrink-0 items-center justify-between gap-2 border-t border-border bg-card px-4 text-xs text-muted-foreground tabular-nums",
            span { class: "inline-flex items-center gap-2", StatusDot { tone } "{report.counts}" }
            Popover {
                open: *open.read(), onopenchange: move |next| open.set(next), above: true, align: PopoverAlign::End,
                content_class: "w-96 max-w-[calc(100vw-2rem)]".to_owned(),
                trigger: rsx! {
                    Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm,
                        onclick: move |_| open.toggle(),
                        Icon { name: IconName::AlertTriangle, size: IconSize::Xs }
                        if errors > 0 { span { class: "text-destructive", "Errors ({errors}) · " } }
                        "Warnings ({warnings})"
                    }
                },
                div { class: "flex items-center justify-between gap-3 px-2 py-1.5 text-xs font-medium",
                    "Show compatibility warnings"
                    Switch { checked: *show_compatibility.read(), aria_label: "Show compatibility warnings", onchange: move |next| show_compatibility.set(next) }
                }
                div { class: "ui-scrollbar mt-1 max-h-[40vh] overflow-y-auto border-t border-border",
                    if findings.is_empty() {
                        p { class: "px-2 py-3 text-xs text-muted-foreground", "No warnings to show." }
                    }
                    for (idx, finding) in findings.into_iter().enumerate() {
                        div { key: "{idx}", class: "space-y-1 border-b border-border px-2 py-2 text-xs last:border-0",
                            div { class: "flex items-center gap-2 font-medium",
                                StatusDot { tone: if finding.error { StatusTone::Destructive } else { StatusTone::Warning } }
                                if let Some((line, _)) = finding.lines { span { "Line {line}" } }
                                if !finding.include_path.is_empty() { span { "@" {finding.include_path.join(" → @")} } }
                                {finding.clients.join(", ")}
                            }
                            p { "{finding.message}" }
                            if let Some(help) = &finding.help { p { class: "text-muted-foreground", "{help}" } }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod test {
    use domain::{
        ActionCapabilities, FeatureSupport, MatcherKind, RouteAction, RuleEngine, RuleSetSupport,
        SupportLevel,
    };

    use super::*;

    #[test]
    fn groups_one_source_warning_across_only_the_affected_clients() {
        let cst = IncrementalCst::new("# desktop only\nprocess-name:browser => proxy");
        let caps = RuleCapabilities::builder()
            .engine(RuleEngine::Ordered)
            .actions(
                ActionCapabilities::builder()
                    .rules(vec![FeatureSupport::new(
                        RouteAction::Proxy,
                        SupportLevel::Supported,
                    )])
                    .build(),
            )
            .rule_sets(RuleSetSupport::None)
            .build();
        let mut supported = caps.clone();
        supported.matchers.push(FeatureSupport::new(
            MatcherKind::ProcessName,
            SupportLevel::Supported,
        ));
        let targets = [
            ("A".to_owned(), caps.clone()),
            ("B".to_owned(), supported),
            ("C".to_owned(), caps),
        ];
        let resolver = dsl_ide::IdeContext::default().resolver;

        let all = report(&cst, resolver, None, &targets);
        let [warning] = all.findings.as_slice() else {
            panic!("expected one shared warning")
        };
        assert_eq!(warning.lines, Some((2, 2)));
        assert_eq!(warning.clients, ["A", "C"]);
        assert!(warning.help.as_deref().unwrap().contains("skipped"));

        let device = report(&cst, resolver, None, &targets[1..2]);
        assert!(device.findings.is_empty());
    }
}
