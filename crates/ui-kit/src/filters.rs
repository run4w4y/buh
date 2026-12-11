use std::borrow::Cow;

use dioxus::prelude::*;
use strum::{AsRefStr, EnumMessage, EnumString, IntoStaticStr};

use crate::badge::{Badge, BadgeVariant};
use crate::button::{Button, ButtonSize, ButtonVariant};
use crate::icon::{Icon, IconName, IconSize};
use crate::popover::{Popover, PopoverAlign};
use crate::tag_group::{Tag, TagGroup, TagRemoveButton};
use crate::toolbar::{ButtonGroup, ButtonGroupText};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterOption {
    pub value: String,
    pub label: String,
    pub count: Option<usize>,
}

impl FilterOption {
    pub fn new(value: impl Into<String>, label: impl Into<String>, count: Option<usize>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            count,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterFieldKind {
    Select,
    MultiSelect,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, AsRefStr, EnumMessage, EnumString, IntoStaticStr)]
pub enum FilterOperator {
    #[strum(serialize = "is", message = "is")]
    Is,
    #[strum(serialize = "neq", message = "is not")]
    IsNot,
    #[strum(serialize = "in", message = "is any of")]
    IsAnyOf,
    #[strum(serialize = "has", message = "contains")]
    Contains,
    #[strum(serialize = "nhas", message = "does not contain")]
    NotContains,
}

impl FilterOperator {
    pub fn code(self) -> &'static str {
        self.into()
    }

    pub fn from_code(code: &str) -> Option<Self> {
        code.parse().ok()
    }

    pub fn label(self) -> &'static str {
        self.get_message().unwrap_or_else(|| self.into())
    }

    pub fn for_kind(kind: FilterFieldKind) -> &'static [Self] {
        match kind {
            FilterFieldKind::Select => &[Self::Is, Self::IsNot],
            FilterFieldKind::MultiSelect => &[Self::IsAnyOf, Self::IsNot],
            FilterFieldKind::Text => &[Self::Contains, Self::NotContains, Self::Is, Self::IsNot],
        }
    }

    pub fn default_for(kind: FilterFieldKind) -> Self {
        Self::for_kind(kind)[0]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterField {
    pub id: String,
    pub label: String,
    pub icon: Option<IconName>,
    pub kind: FilterFieldKind,
    pub options: Vec<FilterOption>,
    pub placeholder: String,
}

impl FilterField {
    pub fn select(
        id: impl Into<String>,
        label: impl Into<String>,
        options: Vec<FilterOption>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            kind: FilterFieldKind::Select,
            options,
            placeholder: "Select…".to_owned(),
        }
    }

    pub fn multi_select(
        id: impl Into<String>,
        label: impl Into<String>,
        options: Vec<FilterOption>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            kind: FilterFieldKind::MultiSelect,
            options,
            placeholder: "Select…".to_owned(),
        }
    }

    pub fn text(
        id: impl Into<String>,
        label: impl Into<String>,
        placeholder: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            kind: FilterFieldKind::Text,
            options: Vec::new(),
            placeholder: placeholder.into(),
        }
    }

    pub fn with_icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    fn option_label<'a>(&'a self, value: &'a str) -> &'a str {
        self.options
            .iter()
            .find(|opt| opt.value == value)
            .map(|opt| opt.label.as_str())
            .unwrap_or(value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterRule {
    pub id: u64,
    pub field: String,
    pub op: FilterOperator,
    pub values: Vec<String>,
}

impl FilterRule {
    pub fn is_active(&self) -> bool {
        self.values.iter().any(|val| !val.trim().is_empty())
    }

    pub fn matches_single(&self, actual: &str) -> bool {
        self.matches_any(&[actual])
    }

    pub fn matches_any(&self, actuals: &[&str]) -> bool {
        if !self.is_active() {
            return true;
        }

        match self.op {
            FilterOperator::Is | FilterOperator::IsAnyOf => self.values.iter().any(|val| {
                actuals
                    .iter()
                    .any(|actual| actual.eq_ignore_ascii_case(val))
            }),
            FilterOperator::IsNot => !self.values.iter().any(|val| {
                actuals
                    .iter()
                    .any(|actual| actual.eq_ignore_ascii_case(val))
            }),
            FilterOperator::Contains => self.values.iter().any(|val| {
                let needle = val.trim().to_ascii_lowercase();
                actuals
                    .iter()
                    .any(|actual| actual.to_ascii_lowercase().contains(&needle))
            }),
            FilterOperator::NotContains => !self.values.iter().any(|val| {
                let needle = val.trim().to_ascii_lowercase();
                actuals
                    .iter()
                    .any(|actual| actual.to_ascii_lowercase().contains(&needle))
            }),
        }
    }
}

pub fn active_filter_count(rules: &[FilterRule]) -> usize {
    rules.iter().filter(|rule| rule.is_active()).count()
}

pub fn next_filter_id(rules: &[FilterRule]) -> u64 {
    rules.iter().map(|rule| rule.id).max().unwrap_or(0) + 1
}

/// Encodes active filter rules into a compact, deterministic URL query value:
/// `field*op*val1,val2;field2*op*val`
pub fn encode_filters(rules: &[FilterRule]) -> String {
    let mut parts = Vec::new();

    for rule in rules {
        if !rule.is_active() {
            continue;
        }

        let encoded_values = rule
            .values
            .iter()
            .filter(|v| !v.trim().is_empty())
            .map(|v| escape_token(v))
            .collect::<Vec<_>>()
            .join(",");

        if encoded_values.is_empty() {
            continue;
        }

        parts.push(format!(
            "{}*{}*{}",
            escape_token(&rule.field),
            rule.op.code(),
            encoded_values
        ));
    }

    parts.join(";")
}

/// Decodes a compact URL filter query value against the allowed field schema.
pub fn decode_filters(raw: &str, fields: &[FilterField]) -> Vec<FilterRule> {
    if raw.trim().is_empty() {
        return Vec::new();
    }

    let mut rules = Vec::new();
    let mut next_id = 1u64;

    for segment in raw.split(';') {
        let mut iter = segment.splitn(3, '*');
        let (Some(raw_field), Some(raw_op), Some(raw_vals)) =
            (iter.next(), iter.next(), iter.next())
        else {
            continue;
        };

        let field_id = unescape_token(raw_field);
        let Some(field) = fields.iter().find(|f| f.id == field_id) else {
            continue;
        };

        let Some(op) = FilterOperator::from_code(raw_op) else {
            continue;
        };

        if !FilterOperator::for_kind(field.kind).contains(&op) {
            continue;
        }

        let mut values = Vec::new();

        for raw_val in raw_vals.split(',') {
            let val = unescape_token(raw_val);

            if val.trim().is_empty() {
                continue;
            }

            if field.kind != FilterFieldKind::Text
                && !field.options.is_empty()
                && !field.options.iter().any(|opt| opt.value == val)
            {
                continue;
            }

            if !values.contains(&val) {
                values.push(val);
            }
        }

        if values.is_empty() {
            continue;
        }

        if matches!(field.kind, FilterFieldKind::Select | FilterFieldKind::Text) {
            values.truncate(1);
        }

        rules.push(FilterRule {
            id: next_id,
            field: field.id.clone(),
            op,
            values,
        });
        next_id += 1;
    }

    rules
}

fn escape_token(input: &str) -> String {
    let mut out = String::with_capacity(input.len());

    for ch in input.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '*' => out.push_str("%2A"),
            ',' => out.push_str("%2C"),
            ';' => out.push_str("%3B"),
            _ => out.push(ch),
        }
    }

    out
}

fn unescape_token(input: &str) -> String {
    urlencoding::decode(input)
        .map(Cow::into_owned)
        .unwrap_or_else(|_| input.to_owned())
}

/// Toolbar toggle button matching `fair-queues` (`Filters` + active count badge).
#[component]
pub fn FilterToggleButton(
    open: bool,
    active_count: usize,
    #[props(default)] class: String,
    onclick: EventHandler<()>,
) -> Element {
    let active_cls = if open || active_count > 0 {
        "border-primary/45 bg-primary/10 text-foreground"
    } else {
        ""
    };

    rsx! {
        Button {
            variant: ButtonVariant::Outline,
            size: ButtonSize::Sm,
            class: "gap-1.5 {active_cls} {class}",
            onclick: move |_| onclick.call(()),
            Icon { name: IconName::Filter, size: IconSize::Sm }
            "Filters"
            if active_count > 0 {
                Badge {
                    variant: BadgeVariant::Default,
                    class: "h-4 min-w-4 justify-center px-1 text-[10px] tabular-nums".to_owned(),
                    "{active_count}"
                }
            }
        }
    }
}

/// Compact dismissible summary chips for active filter rules.
#[component]
pub fn FilterChips(
    fields: Vec<FilterField>,
    rules: Vec<FilterRule>,
    #[props(default)] onedit: Option<EventHandler<()>>,
    onchange: EventHandler<Vec<FilterRule>>,
    #[props(default)] class: String,
) -> Element {
    let active: Vec<FilterRule> = rules
        .iter()
        .filter(|rule| rule.is_active())
        .cloned()
        .collect();

    if active.is_empty() {
        return rsx! {};
    }

    let rules_for_clear = rules.clone();

    rsx! {
        div { class: "flex flex-wrap items-center gap-1.5 {class}",
            TagGroup { aria_label: "Active filters".to_owned(),
                for rule in active.iter().cloned() {
                    {
                        let field = fields.iter().find(|f| f.id == rule.field);
                        let field_label = field
                            .map(|f| f.label.clone())
                            .unwrap_or_else(|| rule.field.clone());
                        let field_icon = field.and_then(|f| f.icon);
                        let value_summary = format_values(field, &rule.values);
                        let rule_id = rule.id;
                        let rules_for_remove = rules.clone();

                        rsx! {
                            Tag {
                                key: "chip-{rule_id}",
                                if let Some(icon) = field_icon {
                                    Icon {
                                        name: icon,
                                        size: IconSize::Xs,
                                        class: "text-muted-foreground".to_owned(),
                                    }
                                }
                                if let Some(edit_cb) = onedit {
                                    button {
                                        r#type: "button",
                                        class: "inline-flex min-w-0 cursor-pointer items-center gap-1 text-left focus-visible:outline-none",
                                        onclick: move |_| edit_cb.call(()),
                                        span { class: "font-medium text-foreground", "{field_label}" }
                                        span { class: "text-muted-foreground", "{rule.op.label()}" }
                                        span { class: "max-w-44 truncate font-medium text-foreground",
                                            "{value_summary}"
                                        }
                                    }
                                } else {
                                    span { class: "font-medium text-foreground", "{field_label}" }
                                    span { class: "text-muted-foreground", "{rule.op.label()}" }
                                    span { class: "max-w-44 truncate font-medium text-foreground",
                                        "{value_summary}"
                                    }
                                }
                                TagRemoveButton {
                                    aria_label: format!("Remove {field_label} filter"),
                                    onclick: move |_| {
                                        let next = rules_for_remove
                                            .iter()
                                            .filter(|r| r.id != rule_id)
                                            .cloned()
                                            .collect();
                                        onchange.call(next);
                                    },
                                }
                            }
                        }
                    }
                }
            }

            if active.len() > 1 {
                Button {
                    variant: ButtonVariant::Ghost,
                    size: ButtonSize::Sm,
                    class: "h-7 px-2 text-xs text-muted-foreground hover:text-foreground".to_owned(),
                    onclick: move |_| {
                        let _ = &rules_for_clear;
                        onchange.call(Vec::new());
                    },
                    "Clear all"
                }
            }
        }
    }
}

/// Expandable `fair-queues`-style inline filter builder using `ButtonGroup` rows
/// and a searchable `Add filter` field picker popover.
#[component]
pub fn FilterBuilder(
    fields: Vec<FilterField>,
    rules: Vec<FilterRule>,
    onchange: EventHandler<Vec<FilterRule>>,
    #[props(default)] class: String,
) -> Element {
    let mut add_open = use_signal(|| false);
    let mut add_query = use_signal(String::new);
    let mut auto_open_rule_id = use_signal(|| Option::<u64>::None);

    let query_lower = add_query.read().trim().to_ascii_lowercase();
    let filtered_fields: Vec<FilterField> = fields
        .iter()
        .filter(|field| {
            query_lower.is_empty() || field.label.to_ascii_lowercase().contains(&query_lower)
        })
        .cloned()
        .collect();

    let rules_for_add = rules.clone();
    let show_field_search = fields.len() > 6;

    rsx! {
        div { class: "flex flex-wrap items-center gap-2 {class}",
            for rule in rules.iter().cloned() {
                if let Some(field) = fields.iter().find(|f| f.id == rule.field).cloned() {
                    {
                        let rule_id = rule.id;
                        let initial_value_open = *auto_open_rule_id.read() == Some(rule_id);
                        let rules_for_update = rules.clone();
                        let rules_for_remove = rules.clone();

                        rsx! {
                            FilterRowItem {
                                key: "filter-row-{rule_id}",
                                field,
                                rule,
                                auto_open_value: initial_value_open,
                                on_auto_opened: move |()| {
                                    if *auto_open_rule_id.peek() == Some(rule_id) {
                                        auto_open_rule_id.set(None);
                                    }
                                },
                                onupdate: move |updated: FilterRule| {
                                    let next = rules_for_update
                                        .iter()
                                        .map(|r| if r.id == rule_id { updated.clone() } else { r.clone() })
                                        .collect();
                                    onchange.call(next);
                                },
                                onremove: move |()| {
                                    let next = rules_for_remove
                                        .iter()
                                        .filter(|r| r.id != rule_id)
                                        .cloned()
                                        .collect();
                                    onchange.call(next);
                                },
                            }
                        }
                    }
                }
            }

            Popover {
                open: *add_open.read(),
                onopenchange: move |next| {
                    add_open.set(next);
                    if !next {
                        add_query.set(String::new());
                    }
                },
                align: PopoverAlign::Start,
                content_class: "w-56 p-1.5".to_owned(),
                trigger: rsx! {
                    Button {
                        variant: ButtonVariant::Outline,
                        size: ButtonSize::Sm,
                        class: "h-8 border-dashed".to_owned(),
                        onclick: move |_| {
                            let next = !*add_open.read();
                            add_open.set(next);
                        },
                        Icon { name: IconName::Plus, size: IconSize::Sm }
                        "Add filter"
                    }
                },
                div { class: "space-y-1",
                    if show_field_search {
                        div { class: "px-1 pb-1",
                            input {
                                r#type: "text",
                                value: "{add_query}",
                                placeholder: "Search fields…",
                                aria_label: "Search filter fields",
                                class: "surface-input h-7 w-full rounded-md border border-border px-2 text-xs text-foreground placeholder:text-muted-foreground focus:border-primary/50 focus:outline-none",
                                oninput: move |evt: FormEvent| add_query.set(evt.value()),
                            }
                        }
                    }

                    if filtered_fields.is_empty() {
                        div { class: "px-2 py-3 text-center text-xs text-muted-foreground",
                            "No matching fields"
                        }
                    } else {
                        for field in filtered_fields {
                            {
                                let field_id = field.id.clone();
                                let field_kind = field.kind;
                                let rules_snapshot = rules_for_add.clone();

                                rsx! {
                                    button {
                                        key: "add-field-{field_id}",
                                        r#type: "button",
                                        role: "menuitem",
                                        class: "ui-transition flex w-full cursor-pointer items-center gap-2 rounded-lg px-2 py-1.5 text-left text-xs text-foreground hover:bg-secondary/80",
                                        onclick: move |_| {
                                            let new_id = next_filter_id(&rules_snapshot);
                                            let mut next = rules_snapshot.clone();
                                            next.push(FilterRule {
                                                id: new_id,
                                                field: field_id.clone(),
                                                op: FilterOperator::default_for(field_kind),
                                                values: Vec::new(),
                                            });
                                            auto_open_rule_id.set(Some(new_id));
                                            add_open.set(false);
                                            add_query.set(String::new());
                                            onchange.call(next);
                                        },
                                        if let Some(icon) = field.icon {
                                            Icon {
                                                name: icon,
                                                size: IconSize::Sm,
                                                class: "text-muted-foreground".to_owned(),
                                            }
                                        }
                                        span { class: "truncate font-medium", "{field.label}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if !rules.is_empty() {
                Button {
                    variant: ButtonVariant::Ghost,
                    size: ButtonSize::Sm,
                    class: "h-8 text-muted-foreground hover:text-foreground".to_owned(),
                    onclick: move |_| onchange.call(Vec::new()),
                    Icon { name: IconName::Close, size: IconSize::Sm }
                    "Clear"
                }
            }
        }
    }
}

#[component]
fn FilterRowItem(
    field: FilterField,
    rule: FilterRule,
    auto_open_value: bool,
    on_auto_opened: EventHandler<()>,
    onupdate: EventHandler<FilterRule>,
    onremove: EventHandler<()>,
) -> Element {
    let mut op_open = use_signal(|| false);
    let mut val_open = use_signal(|| auto_open_value);
    let mut val_query = use_signal(String::new);

    use_effect(use_reactive!(|(auto_open_value,)| {
        if auto_open_value {
            val_open.set(true);
            on_auto_opened.call(());
        }
    }));

    let allowed_ops = FilterOperator::for_kind(field.kind);
    let value_label = if rule.values.is_empty() {
        field.placeholder.clone()
    } else {
        format_values(Some(&field), &rule.values)
    };
    let value_is_empty = rule.values.is_empty();

    let val_query_lower = val_query.read().trim().to_ascii_lowercase();
    let visible_options: Vec<FilterOption> = field
        .options
        .iter()
        .filter(|opt| {
            val_query_lower.is_empty()
                || opt.label.to_ascii_lowercase().contains(&val_query_lower)
                || opt.value.to_ascii_lowercase().contains(&val_query_lower)
        })
        .cloned()
        .collect();

    let rule_for_op = rule.clone();
    let rule_for_val = rule.clone();
    let rule_for_text = rule.clone();

    rsx! {
        ButtonGroup { aria_label: Some(format!("{} filter", field.label)),
            ButtonGroupText {
                if let Some(icon) = field.icon {
                    Icon {
                        name: icon,
                        size: IconSize::Sm,
                        class: "text-muted-foreground".to_owned(),
                    }
                }
                span { "{field.label}" }
            }

            // Operator dropdown
            Popover {
                open: *op_open.read(),
                onopenchange: move |next| op_open.set(next),
                align: PopoverAlign::Start,
                content_class: "min-w-36 p-1".to_owned(),
                trigger: rsx! {
                    button {
                        r#type: "button",
                        aria_label: format!("{} operator", field.label),
                        class: "ui-transition inline-flex h-8 cursor-pointer items-center gap-1 border border-border bg-card/75 px-2 text-xs text-muted-foreground hover:bg-secondary/70 hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                        onclick: move |_| {
                            let next = !*op_open.read();
                            op_open.set(next);
                        },
                        span { "{rule.op.label()}" }
                        Icon { name: IconName::ChevronDown, size: IconSize::Xs }
                    }
                },
                div { class: "space-y-0.5",
                    for candidate in allowed_ops.iter().copied() {
                        {
                            let is_current = rule_for_op.op == candidate;
                            let next_rule = FilterRule {
                                op: candidate,
                                ..rule_for_op.clone()
                            };

                            rsx! {
                                button {
                                    key: "op-{candidate.code()}",
                                    r#type: "button",
                                    role: "menuitemradio",
                                    aria_checked: "{is_current}",
                                    class: if is_current {
                                        "ui-transition flex w-full cursor-pointer items-center justify-between gap-2 rounded-lg bg-primary/15 px-2 py-1.5 text-left text-xs font-medium text-primary"
                                    } else {
                                        "ui-transition flex w-full cursor-pointer items-center justify-between gap-2 rounded-lg px-2 py-1.5 text-left text-xs text-foreground hover:bg-secondary/80"
                                    },
                                    onclick: move |_| {
                                        op_open.set(false);
                                        onupdate.call(next_rule.clone());
                                    },
                                    span { "{candidate.label()}" }
                                    if is_current {
                                        Icon { name: IconName::Check, size: IconSize::Xs }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Value selector (Select / MultiSelect popover or Text input)
            match field.kind {
                FilterFieldKind::Text => {
                    let text_val = rule.values.first().cloned().unwrap_or_default();

                    rsx! {
                        input {
                            r#type: "text",
                            value: "{text_val}",
                            placeholder: "{field.placeholder}",
                            aria_label: format!("{} value", field.label),
                            class: "surface-input h-8 w-40 border border-border px-2.5 text-xs text-foreground placeholder:text-muted-foreground focus:border-primary/60 focus:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                            oninput: move |evt: FormEvent| {
                                let raw = evt.value();
                                let next_values = if raw.is_empty() {
                                    Vec::new()
                                } else {
                                    vec![raw]
                                };
                                onupdate.call(FilterRule {
                                    values: next_values,
                                    ..rule_for_text.clone()
                                });
                            },
                        }
                    }
                }
                FilterFieldKind::Select | FilterFieldKind::MultiSelect => {
                    let is_multi = field.kind == FilterFieldKind::MultiSelect;
                    let show_search = field.options.len() > 6;

                    rsx! {
                        Popover {
                            open: *val_open.read(),
                            onopenchange: move |next| {
                                val_open.set(next);
                                if !next {
                                    val_query.set(String::new());
                                }
                            },
                            align: PopoverAlign::Start,
                            content_class: "w-56 p-1.5".to_owned(),
                            trigger: rsx! {
                                button {
                                    r#type: "button",
                                    aria_label: format!("{} value", field.label),
                                    class: if value_is_empty {
                                        "ui-transition inline-flex h-8 max-w-52 cursor-pointer items-center gap-1.5 border border-border bg-card/75 px-2.5 text-xs text-muted-foreground hover:bg-secondary/70 hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                                    } else {
                                        "ui-transition inline-flex h-8 max-w-52 cursor-pointer items-center gap-1.5 border border-border bg-card/75 px-2.5 text-xs font-medium text-foreground hover:bg-secondary/70 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                                    },
                                    onclick: move |_| {
                                        let next = !*val_open.read();
                                        val_open.set(next);
                                    },
                                    span { class: "truncate", "{value_label}" }
                                    Icon {
                                        name: IconName::ChevronDown,
                                        size: IconSize::Xs,
                                        class: "shrink-0 text-muted-foreground".to_owned(),
                                    }
                                }
                            },
                            div { class: "space-y-1",
                                if show_search {
                                    div { class: "px-1 pb-1",
                                        input {
                                            r#type: "text",
                                            value: "{val_query}",
                                            placeholder: "Filter options…",
                                            aria_label: format!("Search {} options", field.label),
                                            class: "surface-input h-7 w-full rounded-md border border-border px-2 text-xs text-foreground placeholder:text-muted-foreground focus:border-primary/50 focus:outline-none",
                                            oninput: move |evt: FormEvent| val_query.set(evt.value()),
                                        }
                                    }
                                }

                                if visible_options.is_empty() {
                                    div { class: "px-2 py-3 text-center text-xs text-muted-foreground",
                                        "No options"
                                    }
                                } else {
                                    div { class: "ui-scrollbar max-h-56 space-y-0.5 overflow-y-auto",
                                        for opt in visible_options {
                                            {
                                                let opt_val = opt.value.clone();
                                                let is_checked = rule_for_val.values.contains(&opt_val);
                                                let rule_snapshot = rule_for_val.clone();

                                                rsx! {
                                                    button {
                                                        key: "opt-{opt_val}",
                                                        r#type: "button",
                                                        role: if is_multi { "menuitemcheckbox" } else { "menuitemradio" },
                                                        aria_checked: "{is_checked}",
                                                        class: "ui-transition flex w-full cursor-pointer items-center justify-between gap-2 rounded-lg px-2 py-1.5 text-left text-xs text-foreground hover:bg-secondary/80",
                                                        onclick: move |_| {
                                                            let mut next_vals = rule_snapshot.values.clone();

                                                            if is_multi {
                                                                if let Some(pos) = next_vals.iter().position(|v| v == &opt_val) {
                                                                    next_vals.remove(pos);
                                                                } else {
                                                                    next_vals.push(opt_val.clone());
                                                                }
                                                            } else {
                                                                next_vals = vec![opt_val.clone()];
                                                                val_open.set(false);
                                                            }

                                                            onupdate.call(FilterRule {
                                                                values: next_vals,
                                                                ..rule_snapshot.clone()
                                                            });
                                                        },
                                                        div { class: "flex min-w-0 items-center gap-2",
                                                            if is_multi {
                                                                span {
                                                                    class: if is_checked {
                                                                        "inline-flex h-4 w-4 shrink-0 items-center justify-center rounded-[4px] border border-primary bg-primary text-primary-foreground"
                                                                    } else {
                                                                        "inline-flex h-4 w-4 shrink-0 items-center justify-center rounded-[4px] border border-input bg-background"
                                                                    },
                                                                    if is_checked {
                                                                        Icon { name: IconName::Check, size: IconSize::Xs }
                                                                    }
                                                                }
                                                            } else {
                                                                span { class: "inline-flex h-3.5 w-3.5 shrink-0 items-center justify-center text-primary",
                                                                    if is_checked {
                                                                        Icon { name: IconName::Check, size: IconSize::Xs }
                                                                    }
                                                                }
                                                            }
                                                            span { class: "truncate", "{opt.label}" }
                                                        }
                                                        if let Some(count) = opt.count {
                                                            span { class: "font-mono text-[11px] text-muted-foreground tabular-nums",
                                                                "{count}"
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Remove button
            button {
                r#type: "button",
                aria_label: format!("Remove {} filter", field.label),
                class: "ui-transition inline-flex h-8 w-8 cursor-pointer items-center justify-center rounded-r-lg border border-border bg-card/75 text-muted-foreground hover:bg-destructive/12 hover:text-destructive focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                onclick: move |_| onremove.call(()),
                Icon { name: IconName::Close, size: IconSize::Xs }
            }
        }
    }
}

fn format_values(field: Option<&FilterField>, values: &[String]) -> String {
    let labels: Vec<&str> = values
        .iter()
        .map(|val| {
            field
                .map(|f| f.option_label(val))
                .unwrap_or_else(|| val.as_str())
        })
        .collect();

    match labels.as_slice() {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [first, second] => format!("{first}, {second}"),
        [first, rest @ ..] => format!("{first} +{}", rest.len()),
    }
}

#[cfg(test)]
mod test {
    use super::*;

    fn sample_fields() -> Vec<FilterField> {
        vec![
            FilterField::multi_select(
                "client",
                "Client",
                vec![
                    FilterOption::new("mihomo", "mihomo", Some(3)),
                    FilterOption::new("sing-box", "sing-box", Some(2)),
                ],
            ),
            FilterField::select(
                "status",
                "Status",
                vec![
                    FilterOption::new("enabled", "Enabled", None),
                    FilterOption::new("disabled", "Disabled", None),
                ],
            ),
            FilterField::text("note", "Note", "Contains…"),
        ]
    }

    #[test]
    fn round_trips_encoded_filters_including_special_delimiters() {
        let fields = sample_fields();
        let rules = vec![
            FilterRule {
                id: 1,
                field: "client".to_owned(),
                op: FilterOperator::IsAnyOf,
                values: vec!["mihomo".to_owned(), "sing-box".to_owned()],
            },
            FilterRule {
                id: 2,
                field: "status".to_owned(),
                op: FilterOperator::IsNot,
                values: vec!["disabled".to_owned()],
            },
            FilterRule {
                id: 3,
                field: "note".to_owned(),
                op: FilterOperator::Contains,
                values: vec!["a*b,c;100%".to_owned()],
            },
        ];

        let encoded = encode_filters(&rules);
        assert_eq!(
            encoded,
            "client*in*mihomo,sing-box;status*neq*disabled;note*has*a%2Ab%2Cc%3B100%25"
        );

        let decoded = decode_filters(&encoded, &fields);
        assert_eq!(decoded, rules);
    }

    #[test]
    fn decode_filters_drops_unknown_fields_operators_and_options() {
        let fields = sample_fields();
        let decoded = decode_filters(
            "unknown*is*foo;status*has*enabled;client*in*bogus,mihomo",
            &fields,
        );

        assert_eq!(
            decoded,
            vec![FilterRule {
                id: 1,
                field: "client".to_owned(),
                op: FilterOperator::IsAnyOf,
                values: vec!["mihomo".to_owned()],
            }]
        );
    }

    #[test]
    fn matches_single_and_multi_values() {
        let any_rule = FilterRule {
            id: 1,
            field: "protocol".to_owned(),
            op: FilterOperator::IsAnyOf,
            values: vec!["xray".to_owned()],
        };
        assert!(any_rule.matches_any(&["xray", "hysteria2"]));
        assert!(!any_rule.matches_any(&["hysteria2"]));

        let not_rule = FilterRule {
            id: 2,
            field: "status".to_owned(),
            op: FilterOperator::IsNot,
            values: vec!["disabled".to_owned()],
        };
        assert!(not_rule.matches_single("enabled"));
        assert!(!not_rule.matches_single("disabled"));
    }
}
