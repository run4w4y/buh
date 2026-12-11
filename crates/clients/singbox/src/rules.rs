use std::collections::BTreeSet;

use clients_core::{ImportedRules, RuleImportError};
use domain::{
    ConfigDiagnostic, DiagnosticSeverity, MatcherOption, PortSpec, RouteAction, Rule, RuleMatcher,
    TransportProtocol, parse_ip_or_cidr,
};
use rules_opt::CompiledRuleSet;
use serde_json::{Map, Value, json};

use crate::OUTBOUND_PERSONAL;
use crate::schema::SingBoxSourceRuleSet;

/// Orthogonal matching slots in a single default sing-box route/headless rule object.
///
/// Within one sing-box rule object, fields in the **same** slot are OR-ed together
/// (for example `domain || domain_suffix || domain_keyword || domain_regex || ip_cidr`,
/// or `port || port_range`), while **different** slots are AND-ed together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum SingBoxSlot {
    Destination,
    DstPort,
    SrcPort,
    SrcIp,
    Network,
    ProcessName,
    RuleSet,
}

fn leaf_slot(matcher: &RuleMatcher) -> Option<SingBoxSlot> {
    match matcher {
        RuleMatcher::Domain(_)
        | RuleMatcher::DomainSuffix(_)
        | RuleMatcher::DomainKeyword(_)
        | RuleMatcher::DomainRegex(_)
        | RuleMatcher::IpCidr { .. } => Some(SingBoxSlot::Destination),
        RuleMatcher::DstPort(_) => Some(SingBoxSlot::DstPort),
        RuleMatcher::SrcPort(_) => Some(SingBoxSlot::SrcPort),
        RuleMatcher::SrcIpCidr(_) => Some(SingBoxSlot::SrcIp),
        RuleMatcher::Network(_) => Some(SingBoxSlot::Network),
        RuleMatcher::ProcessName(_) => Some(SingBoxSlot::ProcessName),
        RuleMatcher::RuleSet { .. } => Some(SingBoxSlot::RuleSet),
        RuleMatcher::Match | RuleMatcher::All(_) | RuleMatcher::Any(_) | RuleMatcher::Not(_) => {
            None
        }
    }
}

fn push_leaf_into_object(matcher: &RuleMatcher, obj: &mut Map<String, Value>) -> bool {
    match matcher {
        RuleMatcher::Domain(v) => push_json_array(obj, "domain", json!(v)),
        RuleMatcher::DomainSuffix(v) => push_json_array(obj, "domain_suffix", json!(v)),
        RuleMatcher::DomainKeyword(v) => push_json_array(obj, "domain_keyword", json!(v)),
        RuleMatcher::DomainRegex(v) => push_json_array(obj, "domain_regex", json!(v)),
        RuleMatcher::IpCidr { cidr, .. } => {
            push_json_array(obj, "ip_cidr", json!(cidr.to_string()))
        }
        RuleMatcher::SrcIpCidr(cidr) => {
            push_json_array(obj, "source_ip_cidr", json!(cidr.to_string()))
        }
        RuleMatcher::DstPort(PortSpec::Single(port)) => push_json_array(obj, "port", json!(port)),
        RuleMatcher::DstPort(PortSpec::Range { start, end }) => {
            push_json_array(obj, "port_range", json!(format!("{start}:{end}")))
        }
        RuleMatcher::SrcPort(PortSpec::Single(port)) => {
            push_json_array(obj, "source_port", json!(port))
        }
        RuleMatcher::SrcPort(PortSpec::Range { start, end }) => {
            push_json_array(obj, "source_port_range", json!(format!("{start}:{end}")))
        }
        RuleMatcher::Network(proto) => push_json_array(obj, "network", json!(proto.as_ref())),
        RuleMatcher::ProcessName(v) => push_json_array(obj, "process_name", json!(v)),
        RuleMatcher::RuleSet { name, .. } => push_json_array(obj, "rule_set", json!(name)),
        RuleMatcher::Match | RuleMatcher::All(_) | RuleMatcher::Any(_) | RuleMatcher::Not(_) => {
            return false;
        }
    }

    true
}

fn push_json_array(obj: &mut Map<String, Value>, key: &str, value: Value) {
    let arr = obj
        .entry(key.to_owned())
        .or_insert_with(|| Value::Array(Vec::new()));

    if let Value::Array(items) = arr
        && !items.contains(&value)
    {
        items.push(value);
    }
}

/// Lowers one canonical [`Rule`] into a sing-box `route.rules` JSON object.
/// Returns `None` for top-level catch-all `*` (handled via `route.final`).
pub(crate) fn lower_rule_to_json(rule: &Rule) -> Option<Value> {
    if matches!(rule.matcher, RuleMatcher::Match) {
        return None;
    }

    let mut obj = matcher_to_json(&rule.matcher)?;

    match rule.action {
        RouteAction::Proxy => {
            obj.insert(
                "outbound".to_owned(),
                Value::String(OUTBOUND_PERSONAL.to_owned()),
            );
        }
        RouteAction::Direct => {
            obj.insert("outbound".to_owned(), Value::String("direct".to_owned()));
        }
        RouteAction::Reject => {
            obj.insert("action".to_owned(), Value::String("reject".to_owned()));
        }
    }

    Some(Value::Object(obj))
}

fn matcher_to_json(matcher: &RuleMatcher) -> Option<Map<String, Value>> {
    let mut obj = Map::new();

    if push_leaf_into_object(matcher, &mut obj) {
        return Some(obj);
    }

    match matcher {
        RuleMatcher::Not(inner) => {
            let mut inner_obj = matcher_to_json(inner)?;
            let prev = inner_obj
                .get("invert")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            inner_obj.insert("invert".to_owned(), Value::Bool(!prev));
            return Some(inner_obj);
        }
        RuleMatcher::Any(children) => {
            if let Some((_, flat)) = try_flatten_or_group(children) {
                return Some(flat);
            }

            let rules: Option<Vec<Value>> = children
                .iter()
                .map(|c| matcher_to_json(c).map(Value::Object))
                .collect();
            obj.insert("type".to_owned(), json!("logical"));
            obj.insert("mode".to_owned(), json!("or"));
            obj.insert("rules".to_owned(), Value::Array(rules?));
        }
        RuleMatcher::All(children) => {
            if let Some(flat) = try_flatten_and_object(children) {
                return Some(flat);
            }

            let rules: Option<Vec<Value>> = children
                .iter()
                .map(|c| matcher_to_json(c).map(Value::Object))
                .collect();
            obj.insert("type".to_owned(), json!("logical"));
            obj.insert("mode".to_owned(), json!("and"));
            obj.insert("rules".to_owned(), Value::Array(rules?));
        }
        RuleMatcher::Match => return None,
        _ => unreachable!("all leaf matchers handled by push_leaf_into_object"),
    }

    Some(obj)
}

/// Flattens an `Any` of positive leaves into one sing-box object iff every leaf
/// belongs to the same [`SingBoxSlot`].
fn try_flatten_or_group(children: &[RuleMatcher]) -> Option<(SingBoxSlot, Map<String, Value>)> {
    if children.is_empty() {
        return None;
    }

    let mut slot: Option<SingBoxSlot> = None;
    let mut obj = Map::new();

    if !collect_same_slot_or(children, &mut slot, &mut obj) {
        return None;
    }

    Some((slot?, obj))
}

fn collect_same_slot_or(
    children: &[RuleMatcher],
    slot: &mut Option<SingBoxSlot>,
    obj: &mut Map<String, Value>,
) -> bool {
    for child in children {
        if let RuleMatcher::Any(nested) = child {
            if !collect_same_slot_or(nested, slot, obj) {
                return false;
            }

            continue;
        }

        let Some(child_slot) = leaf_slot(child) else {
            return false;
        };

        if let Some(existing) = *slot {
            if existing != child_slot {
                return false;
            }
        } else {
            *slot = Some(child_slot);
        }

        if !push_leaf_into_object(child, obj) {
            return false;
        }
    }

    true
}

/// Flattens an `All` into a single idiomatic sing-box rule object iff every conjunct
/// (or same-slot `Any` conjunct) occupies a **distinct** [`SingBoxSlot`].
fn try_flatten_and_object(children: &[RuleMatcher]) -> Option<Map<String, Value>> {
    if children.is_empty() {
        return None;
    }

    let mut used_slots = Vec::with_capacity(children.len());
    let mut merged = Map::new();

    for child in children {
        let (slot, part) = match child {
            RuleMatcher::Any(items) => try_flatten_or_group(items)?,
            leaf => {
                let s = leaf_slot(leaf)?;
                let mut m = Map::new();
                push_leaf_into_object(leaf, &mut m);
                (s, m)
            }
        };

        if used_slots.contains(&slot) {
            return None;
        }

        used_slots.push(slot);

        for (k, v) in part {
            merged.insert(k, v);
        }
    }

    Some(merged)
}

/// Renders a compacted [`CompiledRuleSet`] as a sing-box v3 `source` JSON rule-set.
///
/// Separate OR-groups (`destination`, `dst_port`, `src_port`, `src_ip`, `network`, `process_name`)
/// are emitted as distinct entries in `rules: [...]` so sing-box ORs them instead of ANDing
/// unrelated dimensions together.
pub(crate) fn render_source_rule_set(feed: &CompiledRuleSet) -> Result<String, serde_json::Error> {
    let mut dest_obj = Map::new();
    let mut dst_port_obj = Map::new();
    let mut src_port_obj = Map::new();
    let mut src_ip_obj = Map::new();
    let mut network_obj = Map::new();
    let mut process_obj = Map::new();
    let mut extra_rules = Vec::new();

    for matcher in &feed.matchers {
        match leaf_slot(matcher) {
            Some(SingBoxSlot::Destination) => {
                push_leaf_into_object(matcher, &mut dest_obj);
            }
            Some(SingBoxSlot::DstPort) => {
                push_leaf_into_object(matcher, &mut dst_port_obj);
            }
            Some(SingBoxSlot::SrcPort) => {
                push_leaf_into_object(matcher, &mut src_port_obj);
            }
            Some(SingBoxSlot::SrcIp) => {
                push_leaf_into_object(matcher, &mut src_ip_obj);
            }
            Some(SingBoxSlot::Network) => {
                push_leaf_into_object(matcher, &mut network_obj);
            }
            Some(SingBoxSlot::ProcessName) => {
                push_leaf_into_object(matcher, &mut process_obj);
            }
            // Headless v3 source rule-sets cannot reference other `rule_set` tags.
            Some(SingBoxSlot::RuleSet) => {}
            None => {
                if let Some(obj) = matcher_to_json(matcher) {
                    extra_rules.push(Value::Object(obj));
                }
            }
        }
    }

    let mut rules = Vec::new();

    for slot_obj in [
        dest_obj,
        dst_port_obj,
        src_port_obj,
        src_ip_obj,
        network_obj,
        process_obj,
    ] {
        if !slot_obj.is_empty() {
            rules.push(Value::Object(slot_obj));
        }
    }

    rules.extend(extra_rules);

    serde_json::to_string_pretty(&SingBoxSourceRuleSet { version: 3, rules })
}

// ---------------------------------------------------------------------------
// Inbound: sing-box config JSON / source rule-set JSON / rule array -> IR
// ---------------------------------------------------------------------------

pub(crate) fn import_singbox_rules(
    input: &str,
    default_action: RouteAction,
) -> Result<ImportedRules, RuleImportError> {
    let parsed: Value =
        serde_json::from_str(input).map_err(|err| RuleImportError::Parse(err.to_string()))?;

    let (raw_rules, final_action) = extract_rule_array(&parsed)?;

    let mut rules = Vec::new();
    let mut matchers = Vec::new();
    let mut skipped_lines = 0usize;
    let mut diagnostics = Vec::new();

    for entry in raw_rules {
        let Some(obj) = entry.as_object() else {
            skipped_lines += 1;
            continue;
        };

        let action = extract_action(obj).unwrap_or(default_action);

        match lift_rule_object(obj) {
            Some(lifted) => {
                for m in lifted {
                    matchers.push(m.clone());
                    rules.push(Rule::new(m, action));
                }
            }
            None => {
                skipped_lines += 1;
                diagnostics.push(ConfigDiagnostic {
                    severity: DiagnosticSeverity::Warning,
                    code: "skipped-singbox-rule".to_owned(),
                    message: format!("skipped unsupported sing-box rule `{entry}`"),
                });
            }
        }
    }

    if let Some(action) = final_action {
        rules.push(Rule::new(RuleMatcher::Match, action));
    }

    Ok(ImportedRules {
        rules,
        matchers,
        skipped_lines,
        diagnostics,
    })
}

fn extract_rule_array(parsed: &Value) -> Result<(&[Value], Option<RouteAction>), RuleImportError> {
    if let Some(arr) = parsed.as_array() {
        return Ok((arr.as_slice(), None));
    }

    let Some(obj) = parsed.as_object() else {
        return Err(RuleImportError::Parse(
            "expected JSON object or array".to_owned(),
        ));
    };

    if let Some(route) = obj.get("route").and_then(Value::as_object)
        && let Some(arr) = route.get("rules").and_then(Value::as_array)
    {
        let final_act = route
            .get("final")
            .and_then(Value::as_str)
            .and_then(parse_outbound_action);
        return Ok((arr.as_slice(), final_act));
    }

    if let Some(arr) = obj.get("rules").and_then(Value::as_array) {
        return Ok((arr.as_slice(), None));
    }

    Err(RuleImportError::Parse(
        "JSON does not contain `rules` or `route.rules`".to_owned(),
    ))
}

fn extract_action(obj: &Map<String, Value>) -> Option<RouteAction> {
    if let Some(action) = obj.get("action").and_then(Value::as_str)
        && action.eq_ignore_ascii_case("reject")
    {
        return Some(RouteAction::Reject);
    }

    obj.get("outbound")
        .and_then(Value::as_str)
        .and_then(parse_outbound_action)
}

fn parse_outbound_action(tag: &str) -> Option<RouteAction> {
    match tag.trim().to_ascii_lowercase().as_str() {
        "direct" => Some(RouteAction::Direct),
        "block" | "reject" => Some(RouteAction::Reject),
        "" => None,
        _ => Some(RouteAction::Proxy),
    }
}

fn lift_rule_object(obj: &Map<String, Value>) -> Option<Vec<RuleMatcher>> {
    let invert = obj.get("invert").and_then(Value::as_bool).unwrap_or(false);

    if obj.get("type").and_then(Value::as_str) == Some("logical") {
        let mode = obj.get("mode").and_then(Value::as_str)?;
        let sub_rules = obj.get("rules").and_then(Value::as_array)?;
        let mut children = Vec::new();

        for sub in sub_rules {
            let sub_obj = sub.as_object()?;
            let mut lifted = lift_rule_object(sub_obj)?;
            if lifted.len() == 1 {
                children.push(lifted.pop().unwrap());
            } else if !lifted.is_empty() {
                children.push(RuleMatcher::Any(lifted));
            }
        }

        if children.is_empty() {
            return None;
        }

        let combined = match mode {
            "and" => RuleMatcher::All(children),
            "or" => RuleMatcher::Any(children),
            _ => return None,
        };

        return Some(vec![if invert {
            RuleMatcher::Not(Box::new(combined))
        } else {
            combined
        }]);
    }

    // Group fields by sing-box's documented OR-groups:
    //   1. Destination: domain || domain_suffix || domain_keyword || domain_regex || ip_cidr
    //   2. DstPort:     port || port_range
    //   3. SrcPort:     source_port || source_port_range
    //   4..7.           source_ip_cidr, network, process_name, rule_set
    // Distinct non-empty slots are AND-ed together.
    let mut and_slots: Vec<Vec<RuleMatcher>> = Vec::new();

    let mut dest_group = Vec::new();
    collect_string_list(obj, "domain", &mut dest_group, |s| {
        Some(RuleMatcher::Domain(s.to_owned()))
    });
    collect_string_list(obj, "domain_suffix", &mut dest_group, |s| {
        Some(RuleMatcher::DomainSuffix(
            s.trim_start_matches('.').to_owned(),
        ))
    });
    collect_string_list(obj, "domain_keyword", &mut dest_group, |s| {
        Some(RuleMatcher::DomainKeyword(s.to_owned()))
    });
    collect_string_list(obj, "domain_regex", &mut dest_group, |s| {
        Some(RuleMatcher::DomainRegex(s.to_owned()))
    });
    collect_string_list(obj, "ip_cidr", &mut dest_group, |s| {
        parse_ip_or_cidr(s).map(|cidr| RuleMatcher::IpCidr {
            cidr,
            options: BTreeSet::from([MatcherOption::NoResolve]),
        })
    });
    if !dest_group.is_empty() {
        and_slots.push(dest_group);
    }

    let mut dst_port_group = Vec::new();
    collect_port_list(obj, "port", &mut dst_port_group, RuleMatcher::DstPort);
    collect_port_range_list(obj, "port_range", &mut dst_port_group, RuleMatcher::DstPort);
    if !dst_port_group.is_empty() {
        and_slots.push(dst_port_group);
    }

    let mut src_port_group = Vec::new();
    collect_port_list(
        obj,
        "source_port",
        &mut src_port_group,
        RuleMatcher::SrcPort,
    );
    collect_port_range_list(
        obj,
        "source_port_range",
        &mut src_port_group,
        RuleMatcher::SrcPort,
    );
    if !src_port_group.is_empty() {
        and_slots.push(src_port_group);
    }

    let mut src_ip_group = Vec::new();
    collect_string_list(obj, "source_ip_cidr", &mut src_ip_group, |s| {
        parse_ip_or_cidr(s).map(RuleMatcher::SrcIpCidr)
    });
    if !src_ip_group.is_empty() {
        and_slots.push(src_ip_group);
    }

    let mut network_group = Vec::new();
    collect_string_list(obj, "network", &mut network_group, |s| {
        s.to_ascii_lowercase()
            .parse::<TransportProtocol>()
            .ok()
            .map(RuleMatcher::Network)
    });
    if !network_group.is_empty() {
        and_slots.push(network_group);
    }

    let mut process_group = Vec::new();
    collect_string_list(obj, "process_name", &mut process_group, |s| {
        Some(RuleMatcher::ProcessName(s.to_owned()))
    });
    if !process_group.is_empty() {
        and_slots.push(process_group);
    }

    let mut rule_set_group = Vec::new();
    collect_string_list(obj, "rule_set", &mut rule_set_group, |s| {
        Some(RuleMatcher::RuleSet {
            name: s.to_owned(),
            options: BTreeSet::new(),
        })
    });
    if !rule_set_group.is_empty() {
        and_slots.push(rule_set_group);
    }

    if and_slots.is_empty() {
        return None;
    }

    // A non-inverted headless rule object with a single OR-slot flattens directly into
    // individual matchers; multiple slots remain AND-ed just as sing-box evaluates them.
    let is_headless = !invert && !obj.contains_key("outbound") && !obj.contains_key("action");

    if is_headless && and_slots.len() == 1 {
        return Some(and_slots.pop().unwrap());
    }

    let and_terms: Vec<RuleMatcher> = and_slots
        .into_iter()
        .map(|mut group| {
            if group.len() == 1 {
                group.pop().unwrap()
            } else {
                RuleMatcher::Any(group)
            }
        })
        .collect();

    let combined = if and_terms.len() == 1 {
        and_terms.into_iter().next().unwrap()
    } else {
        RuleMatcher::All(and_terms)
    };

    Some(vec![if invert {
        RuleMatcher::Not(Box::new(combined))
    } else {
        combined
    }])
}

fn collect_string_list(
    obj: &Map<String, Value>,
    key: &str,
    out: &mut Vec<RuleMatcher>,
    convert: impl Fn(&str) -> Option<RuleMatcher>,
) {
    let Some(val) = obj.get(key) else {
        return;
    };

    match val {
        Value::String(s) => {
            if let Some(m) = convert(s) {
                out.push(m);
            }
        }
        Value::Array(arr) => {
            for elem in arr {
                if let Some(s) = elem.as_str()
                    && let Some(m) = convert(s)
                {
                    out.push(m);
                }
            }
        }
        _ => {}
    }
}

fn collect_port_list(
    obj: &Map<String, Value>,
    key: &str,
    out: &mut Vec<RuleMatcher>,
    wrap: impl Fn(PortSpec) -> RuleMatcher,
) {
    let Some(val) = obj.get(key) else {
        return;
    };

    match val {
        Value::Number(n) => {
            if let Some(port) = n.as_u64().and_then(|v| u16::try_from(v).ok())
                && port > 0
            {
                out.push(wrap(PortSpec::Single(port)));
            }
        }
        Value::Array(arr) => {
            for elem in arr {
                if let Some(port) = elem.as_u64().and_then(|v| u16::try_from(v).ok())
                    && port > 0
                {
                    out.push(wrap(PortSpec::Single(port)));
                }
            }
        }
        _ => {}
    }
}

fn collect_port_range_list(
    obj: &Map<String, Value>,
    key: &str,
    out: &mut Vec<RuleMatcher>,
    wrap: impl Fn(PortSpec) -> RuleMatcher,
) {
    let Some(val) = obj.get(key) else {
        return;
    };

    let parse_range = |raw: &str| -> Option<PortSpec> {
        let normalized = raw.replace(':', "-");
        normalized.parse::<PortSpec>().ok()
    };

    match val {
        Value::String(s) => {
            if let Some(spec) = parse_range(s) {
                out.push(wrap(spec));
            }
        }
        Value::Array(arr) => {
            for elem in arr {
                if let Some(s) = elem.as_str()
                    && let Some(spec) = parse_range(s)
                {
                    out.push(wrap(spec));
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod test {
    use rules_opt::compact_matchers;

    use super::*;

    #[test]
    fn flattens_idiomatic_or_and_and_rules_while_keeping_same_slot_and_logical() {
        let flat_rule = Rule::new(
            RuleMatcher::All(vec![
                RuleMatcher::Any(vec![
                    RuleMatcher::DomainSuffix("openai.com".to_owned()),
                    RuleMatcher::Domain("chatgpt.com".to_owned()),
                ]),
                RuleMatcher::DstPort(PortSpec::Single(443)),
                RuleMatcher::Network(TransportProtocol::Tcp),
            ]),
            RouteAction::Proxy,
        );

        let json_val = lower_rule_to_json(&flat_rule).expect("flat json");
        assert!(json_val.get("type").is_none());
        assert_eq!(json_val["domain_suffix"], json!(["openai.com"]));
        assert_eq!(json_val["domain"], json!(["chatgpt.com"]));
        assert_eq!(json_val["port"], json!([443]));
        assert_eq!(json_val["network"], json!(["tcp"]));

        // Round-trip lift must preserve the exact OR-within-destination AND port AND network logic
        // (JSON objects are unordered, so `domain` lifts ahead of `domain_suffix`).
        let lifted = lift_rule_object(json_val.as_object().unwrap()).expect("lifted");
        assert_eq!(lifted.len(), 1);
        assert_eq!(
            lifted[0],
            RuleMatcher::All(vec![
                RuleMatcher::Any(vec![
                    RuleMatcher::Domain("chatgpt.com".to_owned()),
                    RuleMatcher::DomainSuffix("openai.com".to_owned()),
                ]),
                RuleMatcher::DstPort(PortSpec::Single(443)),
                RuleMatcher::Network(TransportProtocol::Tcp),
            ])
        );

        // Same-slot AND (`domain_suffix && ip_cidr`) MUST remain a `logical` AND rule.
        let same_slot_and = Rule::new(
            RuleMatcher::All(vec![
                RuleMatcher::DomainSuffix("openai.com".to_owned()),
                RuleMatcher::IpCidr {
                    cidr: "1.2.3.4/32".parse().unwrap(),
                    options: BTreeSet::new(),
                },
            ]),
            RouteAction::Proxy,
        );
        let logical = lower_rule_to_json(&same_slot_and).expect("logical");
        assert_eq!(logical["type"], json!("logical"));
        assert_eq!(logical["mode"], json!("and"));
    }

    #[test]
    fn source_rule_set_separates_distinct_and_slots_into_or_entries() {
        let compiled = compact_matchers(
            "mixed",
            None,
            &[
                RuleMatcher::DomainSuffix("openai.com".to_owned()),
                RuleMatcher::IpCidr {
                    cidr: "10.0.0.0/8".parse().unwrap(),
                    options: BTreeSet::new(),
                },
                RuleMatcher::DstPort(PortSpec::Single(443)),
                RuleMatcher::ProcessName("curl".to_owned()),
            ],
        );

        let rendered = render_source_rule_set(&compiled).expect("render v3");
        let parsed: Value = serde_json::from_str(&rendered).expect("valid json");
        let rules = parsed["rules"].as_array().expect("rules array");

        // Destination (domain_suffix + ip_cidr), port, and process_name must be 3 separate objects!
        assert_eq!(rules.len(), 3);
        assert!(rules[0].get("domain_suffix").is_some());
        assert!(rules[0].get("ip_cidr").is_some());
        assert!(rules[0].get("port").is_none());
        assert_eq!(rules[1]["port"], json!([443]));
        assert_eq!(rules[2]["process_name"], json!(["curl"]));
    }
}
