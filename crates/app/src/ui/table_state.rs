use std::str::FromStr;

use dioxus::prelude::*;
use ui_kit::{FilterField, FilterRule, SortDirection, decode_filters, encode_filters};

use crate::ui::query::QueryParams;

pub(crate) const TABLE_PAGE_SIZE: usize = 20;

/// Reusable reactive state for searchable, filterable, sortable, paginated data tables
/// with optional non-clobbering URL query-parameter persistence.
#[derive(Clone, Copy)]
pub(crate) struct TableState<S: 'static> {
    pub query: Signal<String>,
    pub filter_rules: Signal<Vec<FilterRule>>,
    pub filters_open: Signal<bool>,
    pub sort_col: Signal<S>,
    pub sort_dir: Signal<SortDirection>,
    pub page: Signal<usize>,
}

impl<S: Copy + PartialEq + 'static> TableState<S> {
    pub fn toggle_sort(&mut self, col: S) {
        if *self.sort_col.peek() == col {
            let next = self.sort_dir.peek().toggle();
            self.sort_dir.set(next);
        } else {
            self.sort_col.set(col);
            self.sort_dir.set(SortDirection::Asc);
        }
    }

    pub fn sort_direction_for(&self, col: S) -> Option<SortDirection> {
        (*self.sort_col.read() == col).then(|| *self.sort_dir.read())
    }

    pub fn clear_filters(&mut self) {
        self.query.set(String::new());
        self.filter_rules.set(Vec::new());
        self.page.set(0);
    }
}

pub(crate) fn use_table_state<S>(sync_url: bool, initial_schema: &[FilterField]) -> TableState<S>
where
    S: Copy + PartialEq + Default + AsRef<str> + FromStr + 'static,
{
    let initial_query = use_hook(move || {
        if sync_url {
            QueryParams::current()
        } else {
            QueryParams::default()
        }
    });

    let query = use_signal(|| initial_query.get_string("q"));
    let filter_rules = use_signal(|| {
        initial_query
            .get("f")
            .map(|raw| decode_filters(raw, initial_schema))
            .unwrap_or_default()
    });
    let filters_open = use_signal(|| false);
    let sort_col = use_signal(|| {
        initial_query
            .get("sort")
            .and_then(|raw| raw.parse::<S>().ok())
            .unwrap_or_default()
    });
    let sort_dir = use_signal(|| match initial_query.get("dir") {
        Some("desc") => SortDirection::Desc,
        _ => SortDirection::Asc,
    });
    let page = use_signal(|| {
        initial_query
            .get_usize("page")
            .and_then(|p| p.checked_sub(1))
            .unwrap_or(0)
    });

    use_effect(move || {
        if !sync_url {
            return;
        }

        let q = query.read().trim().to_owned();
        let f = encode_filters(&filter_rules.read());
        let sort = sort_col.read().as_ref().to_owned();
        let default_sort = S::default();
        let dir = match *sort_dir.read() {
            SortDirection::Asc => "asc",
            SortDirection::Desc => "desc",
        };
        let page_idx = *page.read();

        QueryParams::update_current(|params| {
            params.set("q", q);
            params.set("f", f);
            params.set_non_default("sort", &sort, default_sort.as_ref());
            params.set_non_default("dir", dir, "asc");

            if page_idx > 0 {
                params.set("page", (page_idx + 1).to_string());
            } else {
                params.set("page", "");
            }
        });
    });

    TableState {
        query,
        filter_rules,
        filters_open,
        sort_col,
        sort_dir,
        page,
    }
}

pub(crate) fn paginate_slice<T: Clone>(items: &[T], requested_page: usize) -> (usize, Vec<T>) {
    let total_pages = items.len().div_ceil(TABLE_PAGE_SIZE).max(1);
    let current_page = requested_page.min(total_pages.saturating_sub(1));
    let slice = items
        .iter()
        .skip(current_page * TABLE_PAGE_SIZE)
        .take(TABLE_PAGE_SIZE)
        .cloned()
        .collect();

    (current_page, slice)
}
