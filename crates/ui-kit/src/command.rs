use std::cell::RefCell;
use std::rc::Rc;

use dioxus::prelude::*;

use crate::browser::{EventGuard, scroll_element_into_view, subscribe_cmd_k};
use crate::hooks::use_scroll_lock;
use crate::icon::{Icon, IconName, IconSize};
use crate::kbd::Kbd;
use crate::status_dot::{StatusDot, StatusTone};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandEntry {
    pub id: String,
    pub group: String,
    pub label: String,
    pub description: Option<String>,
    pub icon: IconName,
    pub status_tone: Option<StatusTone>,
    pub shortcut: Option<String>,
    pub keywords: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RankedGroup {
    name: String,
    items: Vec<(usize, CommandEntry)>,
    hidden_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CommandSearchResult {
    grouped: Vec<RankedGroup>,
    flat_ids: Vec<String>,
    total_matches: usize,
    truncated_matches: usize,
}

fn token_field_score(
    field_lower: &str,
    token: &str,
    exact: u32,
    prefix: u32,
    word: u32,
    sub: u32,
) -> u32 {
    if field_lower == token {
        return exact;
    }

    if field_lower.starts_with(token) {
        return prefix;
    }

    if field_lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|part| !part.is_empty() && part.starts_with(token))
    {
        return word;
    }

    if field_lower.contains(token) {
        return sub;
    }

    0
}

fn score_entry(entry: &CommandEntry, tokens: &[String]) -> Option<u32> {
    let label = entry.label.to_ascii_lowercase();
    let desc = entry
        .description
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let group = entry.group.to_ascii_lowercase();
    let keywords = entry.keywords.to_ascii_lowercase();

    let mut total = 0_u32;

    for token in tokens {
        let best = [
            token_field_score(&label, token, 1000, 700, 500, 350),
            token_field_score(&desc, token, 260, 220, 190, 160),
            token_field_score(&keywords, token, 240, 190, 160, 120),
            token_field_score(&group, token, 140, 110, 90, 70),
        ]
        .into_iter()
        .max()
        .unwrap_or(0);

        if best == 0 {
            return None;
        }

        total = total.saturating_add(best);
    }

    Some(total)
}

fn build_search_results(
    entries: &[CommandEntry],
    raw_query: &str,
    empty_group_limit: usize,
    max_results: usize,
) -> CommandSearchResult {
    let tokens: Vec<String> = raw_query
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .filter(|t| !t.is_empty())
        .collect();

    if tokens.is_empty() {
        let mut group_order: Vec<String> = Vec::new();
        let mut group_counts: Vec<usize> = Vec::new();
        let mut group_items: Vec<Vec<CommandEntry>> = Vec::new();

        for entry in entries {
            if let Some(pos) = group_order.iter().position(|g| g == &entry.group) {
                group_counts[pos] += 1;

                if empty_group_limit == 0 || group_items[pos].len() < empty_group_limit {
                    group_items[pos].push(entry.clone());
                }
            } else {
                group_order.push(entry.group.clone());
                group_counts.push(1);
                group_items.push(vec![entry.clone()]);
            }
        }

        let mut flat_ids = Vec::new();
        let mut grouped = Vec::with_capacity(group_order.len());

        for ((name, total_in_group), items) in
            group_order.into_iter().zip(group_counts).zip(group_items)
        {
            let hidden_count = total_in_group.saturating_sub(items.len());
            let mut indexed = Vec::with_capacity(items.len());

            for item in items {
                let idx = flat_ids.len();
                flat_ids.push(item.id.clone());
                indexed.push((idx, item));
            }

            grouped.push(RankedGroup {
                name,
                items: indexed,
                hidden_count,
            });
        }

        return CommandSearchResult {
            grouped,
            flat_ids,
            total_matches: entries.len(),
            truncated_matches: 0,
        };
    }

    let mut scored: Vec<(u32, usize, &CommandEntry)> = entries
        .iter()
        .enumerate()
        .filter_map(|(idx, entry)| score_entry(entry, &tokens).map(|score| (score, idx, entry)))
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

    let total_matches = scored.len();
    let visible_limit = if max_results == 0 {
        total_matches
    } else {
        max_results
    };
    let truncated_matches = total_matches.saturating_sub(visible_limit);

    let mut raw_groups: Vec<(String, Vec<CommandEntry>)> = Vec::new();

    for (_, _, entry) in scored.into_iter().take(visible_limit) {
        if let Some((_, items)) = raw_groups.iter_mut().find(|(name, _)| *name == entry.group) {
            items.push(entry.clone());
        } else {
            raw_groups.push((entry.group.clone(), vec![entry.clone()]));
        }
    }

    let mut grouped: Vec<RankedGroup> = Vec::with_capacity(raw_groups.len());
    let mut flat_ids: Vec<String> = Vec::new();

    for (name, items) in raw_groups {
        let mut indexed = Vec::with_capacity(items.len());

        for item in items {
            let flat_idx = flat_ids.len();
            flat_ids.push(item.id.clone());
            indexed.push((flat_idx, item));
        }

        grouped.push(RankedGroup {
            name,
            items: indexed,
            hidden_count: 0,
        });
    }

    CommandSearchResult {
        grouped,
        flat_ids,
        total_matches,
        truncated_matches,
    }
}

#[component]
pub fn CommandPalette(
    open: bool,
    entries: Vec<CommandEntry>,
    #[props(default = "Jump to a device, bundle, rule set, node, or action…".to_owned())]
    placeholder: String,
    #[props(default = 5)] empty_group_limit: usize,
    #[props(default = 40)] max_results: usize,
    onopenchange: EventHandler<bool>,
    onselect: EventHandler<String>,
) -> Element {
    let mut query = use_signal(String::new);
    let mut active_idx = use_signal(|| 0_usize);
    let mut is_open = use_signal(|| open);

    use_scroll_lock(open);

    use_effect(use_reactive!(|open| {
        is_open.set(open);
    }));

    // Global Cmd+K / Ctrl+K shortcut toggles the palette open and closed.
    let key_guard: Rc<RefCell<Option<EventGuard>>> = use_hook(|| Rc::new(RefCell::new(None)));
    let guard_for_effect = Rc::clone(&key_guard);
    use_effect(move || {
        let guard = subscribe_cmd_k(move || {
            let next = !*is_open.peek();
            onopenchange.call(next);
        });
        *guard_for_effect.borrow_mut() = guard;
    });

    use_drop(move || {
        let _ = key_guard.borrow_mut().take();
    });

    // Reset query and active selection whenever the palette opens.
    use_effect(use_reactive!(|open| {
        if open {
            query.set(String::new());
            active_idx.set(0);
        }
    }));

    let raw_query = query.read().clone();
    let results = if open {
        build_search_results(&entries, &raw_query, empty_group_limit, max_results)
    } else {
        CommandSearchResult {
            grouped: Vec::new(),
            flat_ids: Vec::new(),
            total_matches: 0,
            truncated_matches: 0,
        }
    };

    let total = results.flat_ids.len();
    let selected_index = if total == 0 {
        0
    } else {
        (*active_idx.read()).min(total - 1)
    };

    // Keep the keyboard-selected item scrolled into view inside the list.
    use_effect(use_reactive!(|(open, selected_index, total)| {
        if open && total > 0 {
            scroll_element_into_view(&format!("command-palette-opt-{selected_index}"));
        }
    }));

    if !open {
        return rsx! {};
    }

    let filtered_ids = results.flat_ids;
    let total_matches = results.total_matches;
    let truncated_matches = results.truncated_matches;
    let has_query = !raw_query.trim().is_empty();

    rsx! {
        div {
            class: "fixed inset-0 z-50 flex items-start justify-center bg-black/60 px-4 pt-[12vh] backdrop-blur-xs",
            onclick: move |_| onopenchange.call(false),
            onkeydown: move |evt: KeyboardEvent| match evt.key() {
                Key::Escape => {
                    evt.prevent_default();
                    onopenchange.call(false);
                }
                Key::ArrowDown => {
                    evt.prevent_default();
                    if total > 0 {
                        active_idx.set((selected_index + 1) % total);
                    }
                }
                Key::ArrowUp => {
                    evt.prevent_default();
                    if total > 0 {
                        active_idx.set((selected_index + total - 1) % total);
                    }
                }
                Key::Enter => {
                    if let Some(id) = filtered_ids.get(selected_index).cloned() {
                        evt.prevent_default();
                        onopenchange.call(false);
                        onselect.call(id);
                    }
                }
                _ => {}
            },

            div {
                role: "dialog",
                aria_modal: "true",
                aria_label: "Command palette",
                class: "glass-popover animate-popover-in w-full max-w-lg overflow-hidden rounded-2xl border border-border-strong text-card-foreground",
                onclick: move |evt| evt.stop_propagation(),

                // Search bar
                div { class: "flex items-center gap-2.5 border-b border-border px-4 py-3",
                    Icon {
                        name: IconName::Search,
                        size: IconSize::Md,
                        class: "text-muted-foreground".to_owned(),
                    }
                    input {
                        id: "command-palette-input",
                        r#type: "text",
                        value: "{query}",
                        placeholder: "{placeholder}",
                        aria_label: "Search commands",
                        class: "min-w-0 flex-1 bg-transparent text-sm text-foreground placeholder:text-muted-foreground/75 focus:outline-none",
                        onmounted: move |evt| async move {
                            let _ = evt.set_focus(true).await;
                        },
                        oninput: move |evt: FormEvent| {
                            query.set(evt.value());
                            active_idx.set(0);
                        },
                    }
                    Kbd { "Esc" }
                }

                // Results list
                div { class: "ui-scrollbar max-h-96 overflow-y-auto overscroll-contain p-2",
                    if results.grouped.is_empty() {
                        div { class: "px-3 py-8 text-center text-xs text-muted-foreground",
                            "No matching commands."
                        }
                    } else {
                        for group in results.grouped {
                            div {
                                key: "grp-{group.name}",
                                class: "mb-2 last:mb-0",
                                div { class: "flex items-center justify-between px-2.5 py-1 text-[11px] font-medium uppercase tracking-wider text-muted-foreground",
                                    span { "{group.name}" }
                                    if group.hidden_count > 0 {
                                        span { class: "font-normal normal-case tracking-normal text-muted-foreground/75",
                                            "+{group.hidden_count} more — type to search"
                                        }
                                    }
                                }
                                for (idx, item) in group.items {
                                    {
                                        let is_active = idx == selected_index;
                                        let item_id = item.id.clone();

                                        rsx! {
                                            button {
                                                id: "command-palette-opt-{idx}",
                                                key: "{item.id}",
                                                r#type: "button",
                                                aria_current: is_active.then_some("true"),
                                                class: if is_active {
                                                    "ui-transition flex w-full cursor-pointer items-center justify-between gap-3 rounded-lg bg-primary/14 px-2.5 py-2 text-left text-foreground"
                                                } else {
                                                    "ui-transition flex w-full cursor-pointer items-center justify-between gap-3 rounded-lg px-2.5 py-2 text-left text-muted-foreground hover:bg-secondary/70 hover:text-foreground"
                                                },
                                                onmouseenter: move |_| active_idx.set(idx),
                                                onclick: move |_| {
                                                    onopenchange.call(false);
                                                    onselect.call(item_id.clone());
                                                },

                                                div { class: "flex min-w-0 items-center gap-2.5",
                                                    Icon {
                                                        name: item.icon,
                                                        size: IconSize::Md,
                                                        class: if is_active { "text-primary".to_owned() } else { "text-muted-foreground".to_owned() },
                                                    }
                                                    div { class: "min-w-0",
                                                        div { class: "flex items-center gap-2",
                                                            if let Some(tone) = item.status_tone {
                                                                StatusDot { tone }
                                                            }
                                                            p { class: "truncate text-[13px] font-medium text-foreground",
                                                                "{item.label}"
                                                            }
                                                        }
                                                        if let Some(desc) = &item.description {
                                                            p { class: "truncate text-[11.5px] text-muted-foreground",
                                                                "{desc}"
                                                            }
                                                        }
                                                    }
                                                }
                                                if let Some(shortcut) = &item.shortcut {
                                                    Kbd { "{shortcut}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // Footer hint bar
                div { class: "flex items-center justify-between gap-2 border-t border-border bg-secondary/35 px-4 py-2 text-[11px] text-muted-foreground",
                    if has_query && truncated_matches > 0 {
                        span { class: "truncate tabular-nums",
                            "Showing {total} of {total_matches} matches — refine search"
                        }
                    } else {
                        div { class: "flex items-center gap-3",
                            span { class: "inline-flex items-center gap-1",
                                Kbd { "↑" }
                                Kbd { "↓" }
                                span { "Navigate" }
                            }
                            span { class: "inline-flex items-center gap-1",
                                Kbd { "↵" }
                                span { "Select" }
                            }
                        }
                    }
                    span { class: "inline-flex shrink-0 items-center gap-1",
                        Kbd { "⌘K" }
                        span { "Toggle" }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod test {
    use super::{CommandEntry, build_search_results};
    use crate::icon::IconName;

    fn entry(id: &str, group: &str, label: &str, desc: &str, keywords: &str) -> CommandEntry {
        CommandEntry {
            id: id.to_owned(),
            group: group.to_owned(),
            label: label.to_owned(),
            description: (!desc.is_empty()).then(|| desc.to_owned()),
            icon: IconName::Devices,
            status_tone: None,
            shortcut: None,
            keywords: keywords.to_owned(),
        }
    }

    #[test]
    fn multi_token_search_ranks_exact_and_prefix_above_keyword_matches() {
        let entries = vec![
            entry("a", "Devices", "Work iPad", "mihomo", "laptop backup"),
            entry("b", "Devices", "Work Laptop", "mihomo", "desktop"),
            entry("c", "Devices", "Laptop", "sing-box", "personal"),
        ];

        let res = build_search_results(&entries, "laptop", 5, 40);
        assert_eq!(res.flat_ids, vec!["c", "b", "a"]);

        let multi = build_search_results(&entries, "work lap", 5, 40);
        assert_eq!(multi.flat_ids, vec!["b", "a"]);

        let tied = build_search_results(&entries, "work mihomo", 5, 40);
        assert_eq!(tied.flat_ids, vec!["a", "b"]);
    }

    #[test]
    fn empty_query_caps_each_group_and_tracks_hidden_counts() {
        let entries: Vec<CommandEntry> = (0..8)
            .map(|i| {
                entry(
                    &format!("dev-{i}"),
                    "Devices",
                    &format!("Device {i}"),
                    "",
                    "",
                )
            })
            .collect();

        let res = build_search_results(&entries, "", 5, 40);
        assert_eq!(res.flat_ids.len(), 5);
        assert_eq!(res.grouped.len(), 1);
        assert_eq!(res.grouped[0].hidden_count, 3);
    }

    #[test]
    fn non_empty_query_caps_rendered_results_and_reports_truncation() {
        let entries: Vec<CommandEntry> = (0..12)
            .map(|i| {
                entry(
                    &format!("node-{i}"),
                    "Edge nodes",
                    &format!("Node {i}"),
                    "",
                    "edge",
                )
            })
            .collect();

        let res = build_search_results(&entries, "node", 5, 4);
        assert_eq!(res.flat_ids.len(), 4);
        assert_eq!(res.total_matches, 12);
        assert_eq!(res.truncated_matches, 8);
    }

    #[test]
    fn grouped_search_assigns_flat_indices_in_visual_render_order() {
        let entries = vec![
            entry("a1", "Devices", "alpha", "", ""),
            entry("b1", "Rule sets", "alpha-set", "", ""),
            entry("a2", "Devices", "my alpha backup", "", ""),
        ];

        let res = build_search_results(&entries, "alpha", 5, 40);
        let rendered_indices: Vec<(usize, &str)> = res
            .grouped
            .iter()
            .flat_map(|g| g.items.iter().map(|(idx, e)| (*idx, e.id.as_str())))
            .collect();

        assert_eq!(rendered_indices, vec![(0, "a1"), (1, "a2"), (2, "b1")]);
        assert_eq!(res.flat_ids, vec!["a1", "a2", "b1"]);
    }
}
