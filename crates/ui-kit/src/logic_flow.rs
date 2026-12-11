use dioxus::prelude::*;

use crate::icon::{Icon, IconName, IconSize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogicConnectorKind {
    And,
    Or,
}

impl LogicConnectorKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::And => "AND",
            Self::Or => "OR",
        }
    }
}

/// Vertical hairline spine connecting sibling logic clauses and nested groups.
#[component]
pub fn LogicSpine(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        div { class: "logic-spine {class}", {children} }
    }
}

/// One node attached via a horizontal branch stub to its enclosing `LogicSpine`.
#[component]
pub fn LogicNode(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        div { class: "logic-node {class}", {children} }
    }
}

/// Interactive `AND` / `OR` connector pill centered directly on a `LogicSpine` wire.
#[component]
pub fn LogicConnector(
    kind: LogicConnectorKind,
    #[props(default)] aria_label: Option<String>,
    #[props(default)] title: Option<String>,
    onclick: EventHandler<MouseEvent>,
) -> Element {
    let tone = match kind {
        LogicConnectorKind::And => {
            "border-warning/40 bg-card text-warning hover:border-warning/70 hover:bg-warning/10"
        }
        LogicConnectorKind::Or => {
            "border-primary/45 bg-card text-primary hover:border-primary/75 hover:bg-primary/10"
        }
    };
    let label = kind.label();

    rsx! {
        div { class: "relative flex h-6 items-center",
            button {
                r#type: "button",
                aria_label,
                title,
                class: "ui-transition absolute -left-5 z-10 inline-flex h-5 -translate-x-1/2 cursor-pointer items-center gap-0.5 rounded-full border px-2 font-mono text-[10px] font-semibold tracking-wider shadow-[0_0_0_3px_var(--card)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring {tone}",
                onclick: move |evt| onclick.call(evt),
                "{label}"
                Icon { name: IconName::ChevronDown, size: IconSize::Xs }
            }
        }
    }
}

/// Bounded nested condition group container with header, internal spine slot, and footer.
#[component]
pub fn LogicGroup(
    title: String,
    #[props(default)] badge: Option<String>,
    #[props(default)] negated: bool,
    #[props(default)] header_actions: Option<Element>,
    #[props(default)] footer: Option<Element>,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    let border = if negated {
        "border-destructive/40 bg-destructive/[0.03]"
    } else {
        "border-border-strong/80 bg-secondary/25"
    };

    rsx! {
        div { class: "min-w-0 flex-1 rounded-xl border px-3 py-2.5 {border} {class}",
            div { class: "mb-2 flex flex-wrap items-center justify-between gap-2 border-b border-border/70 pb-1.5",
                div { class: "flex flex-wrap items-center gap-1.5 text-xs font-medium text-muted-foreground",
                    Icon { name: IconName::Blocks, size: IconSize::Xs, class: "text-muted-foreground/80".to_owned() }
                    span { "{title}" }
                    if let Some(badge) = badge {
                        span { class: "rounded-md bg-primary/12 px-1.5 py-0.5 font-mono text-[10.5px] font-medium text-primary",
                            "{badge}"
                        }
                    }
                    if negated {
                        span { class: "rounded-md bg-destructive/15 px-1.5 py-0.5 font-mono text-[10.5px] font-semibold text-destructive",
                            "NOT"
                        }
                    }
                }
                if let Some(actions) = header_actions {
                    div { class: "flex items-center gap-1", {actions} }
                }
            }

            {children}

            if let Some(footer) = footer {
                div { class: "mt-2 flex flex-wrap items-center gap-1.5 pl-10", {footer} }
            }
        }
    }
}

/// Compact obsidian clause row holding subject, operator/negation, value, and row actions.
#[component]
pub fn LogicClauseRow(
    #[props(default)] invalid: bool,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    let border = if invalid {
        "border-destructive/60 focus-within:border-destructive"
    } else {
        "border-border focus-within:border-primary/50"
    };

    rsx! {
        div { class: "ui-transition surface-input flex min-h-9 min-w-0 flex-1 flex-wrap items-center gap-1.5 rounded-lg border px-2 py-1 {border} {class}",
            {children}
        }
    }
}

/// Dashed-top causal footer connecting a rule's `WHEN` conditions to its `THEN` outcome.
#[component]
pub fn LogicThenBar(
    #[props(default)] meta: Option<Element>,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    rsx! {
        div { class: "mt-2.5 flex flex-wrap items-center justify-between gap-2 border-t border-dashed border-border pt-2.5 {class}",
            div { class: "flex flex-wrap items-center gap-2",
                span { class: "rounded-md bg-secondary/70 px-1.5 py-0.5 font-mono text-[10.5px] font-semibold tracking-wider text-muted-foreground uppercase",
                    "Then"
                }
                {children}
            }
            if let Some(meta) = meta {
                {meta}
            }
        }
    }
}
