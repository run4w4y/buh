use std::collections::BTreeMap;

use dioxus::prelude::*;

/// Canonical, sorted URL query parameters for persisting page UI state
/// (search, filter builder rules, sorting, pagination, wizard steps, editor layout).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QueryParams {
    entries: BTreeMap<String, String>,
}

impl QueryParams {
    pub fn current() -> Self {
        let route = history().current_route();
        Self::from_route_str(&route)
    }

    pub fn from_route_str(route: &str) -> Self {
        let without_hash = route.split('#').next().unwrap_or(route);
        let Some((_, query)) = without_hash.split_once('?') else {
            return Self::default();
        };

        Self::from_query_str(query)
    }

    pub fn from_query_str(raw: &str) -> Self {
        let mut entries = BTreeMap::new();

        for part in raw.split('&') {
            if part.is_empty() {
                continue;
            }

            let (k, v) = part.split_once('=').unwrap_or((part, ""));
            let key = decode_component(k);
            let value = decode_component(v);

            if !key.is_empty() && !value.is_empty() {
                entries.insert(key, value);
            }
        }

        Self { entries }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(String::as_str)
    }

    pub fn get_string(&self, key: &str) -> String {
        self.get(key).unwrap_or_default().to_owned()
    }

    pub fn get_usize(&self, key: &str) -> Option<usize> {
        self.get(key)?.parse().ok()
    }

    pub fn set(&mut self, key: impl Into<String>, value: impl Into<String>) {
        let key = key.into();
        let value = value.into();

        if value.trim().is_empty() {
            self.entries.remove(&key);
        } else {
            self.entries.insert(key, value);
        }
    }

    pub fn set_non_default(&mut self, key: impl Into<String>, value: &str, default: &str) {
        if value.is_empty() || value == default {
            self.entries.remove(&key.into());
        } else {
            self.entries.insert(key.into(), value.to_owned());
        }
    }

    pub fn encode(&self) -> String {
        self.entries
            .iter()
            .map(|(k, v)| format!("{}={}", encode_component(k), encode_component(v)))
            .collect::<Vec<_>>()
            .join("&")
    }

    /// Replaces the current browser URL query string in-place without adding a
    /// history entry or emitting a trailing `?` when all parameters are default.
    pub fn replace_current(&self) {
        let hist = history();
        let current = hist.current_route();
        let next = apply_query_to_route(&current, self);

        if next != current {
            hist.replace(next);
        }
    }

    /// Reads the current URL query, applies `edit` to only the caller's keys,
    /// and writes back via `replace_current` so sibling components never clobber
    /// each other's parameters.
    pub fn update_current(edit: impl FnOnce(&mut Self)) {
        let mut params = Self::current();
        edit(&mut params);
        params.replace_current();
    }
}

fn apply_query_to_route(route: &str, query: &QueryParams) -> String {
    let (before_hash, hash) = match route.split_once('#') {
        Some((head, tail)) => (head, Some(tail)),
        None => (route, None),
    };
    let path = before_hash
        .split_once('?')
        .map_or(before_hash, |(head, _)| head);
    let encoded = query.encode();

    let mut out = String::from(path);

    if !encoded.is_empty() {
        out.push('?');
        out.push_str(&encoded);
    }

    if let Some(fragment) = hash {
        out.push('#');
        out.push_str(fragment);
    }

    out
}

fn encode_component(input: &str) -> String {
    // Keep readable filter-DSL delimiters (`*`, `,`, `;`, `:`) unescaped in the address bar.
    urlencoding::encode(input)
        .replace("%2A", "*")
        .replace("%2C", ",")
        .replace("%3B", ";")
        .replace("%3A", ":")
}

fn decode_component(input: &str) -> String {
    let normalized = input.replace('+', " ");

    urlencoding::decode(&normalized)
        .map(|decoded| decoded.into_owned())
        .unwrap_or(normalized)
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn round_trips_query_params_without_trailing_question_mark() {
        let mut params = QueryParams::default();
        params.set("q", "mac book");
        params.set("f", "client*in*mihomo,sing-box;status*is*enabled");
        params.set_non_default("sort", "name", "name");
        params.set_non_default("dir", "desc", "asc");

        let route = apply_query_to_route("/console/devices?old=1#top", &params);
        assert_eq!(
            route,
            "/console/devices?dir=desc&f=client*in*mihomo,sing-box;status*is*enabled&q=mac%20book#top"
        );

        let parsed = QueryParams::from_route_str(&route);
        assert_eq!(parsed.get("q"), Some("mac book"));
        assert_eq!(
            parsed.get("f"),
            Some("client*in*mihomo,sing-box;status*is*enabled")
        );
        assert_eq!(parsed.get("sort"), None);
        assert_eq!(parsed.get("dir"), Some("desc"));

        let empty = QueryParams::default();
        assert_eq!(
            apply_query_to_route("/console/devices?q=abc", &empty),
            "/console/devices"
        );
    }
}
