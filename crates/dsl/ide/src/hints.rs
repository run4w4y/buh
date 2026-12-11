//! Single owner of human-facing diagnostic hints, typo/alias suggestions, and
//! quick-fix edits for the `buh` routing rule DSL.

use domain::{
    LeafParseError, MatcherKind, MatcherOption, PortParseError, RouteAction, TransportProtocol,
};
use dsl_lexer::{LexError, Span};
use dsl_lower::{LowerError, LowerErrorKind};
use dsl_parser::{SyntaxDiagnostic, SyntaxDiagnosticKind, SyntaxError};
use strsim::levenshtein;
use strum::VariantArray;

/// Single source-byte text replacement emitted by a [`QuickFix`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    pub span: Span,
    pub replacement: String,
}

/// Actionable quick fix attached to a diagnostic (used by both CodeMirror 6 and LSP).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickFix {
    pub title: String,
    pub edits: Vec<TextEdit>,
}

impl QuickFix {
    pub(crate) fn replace(
        title: impl Into<String>,
        span: Span,
        replacement: impl Into<String>,
    ) -> Self {
        Self {
            title: title.into(),
            edits: vec![TextEdit {
                span,
                replacement: replacement.into(),
            }],
        }
    }

    pub(crate) fn delete(title: impl Into<String>, span: Span) -> Self {
        Self::replace(title, span, "")
    }
}

/// Computes a [`TextEdit`] inserting `use <slug>` into the document's `use` header.
pub(crate) fn use_import_edit(source: &str, slug: &str) -> TextEdit {
    let mut last_use_end: Option<usize> = None;
    let mut cursor = 0usize;

    for line in source.split_inclusive('\n') {
        let trimmed = line.trim();

        if trimmed.is_empty() || trimmed.starts_with('#') {
            cursor += line.len();
            continue;
        }

        if trimmed.starts_with("use ") || trimmed.starts_with("use\t") {
            cursor += line.len();
            last_use_end = Some(cursor);
            continue;
        }

        break;
    }

    if let Some(end) = last_use_end {
        let needs_leading_newline = end > 0 && !source.as_bytes()[end - 1].eq(&b'\n');
        let text = if needs_leading_newline {
            format!("\nuse {slug}\n")
        } else {
            format!("use {slug}\n")
        };

        return TextEdit {
            span: Span::new(end as u32, end as u32),
            replacement: text,
        };
    }

    let replacement = if source.trim().is_empty() || source.starts_with('\n') {
        format!("use {slug}\n")
    } else {
        format!("use {slug}\n\n")
    };

    TextEdit {
        span: Span::new(0, 0),
        replacement,
    }
}

/// Expands `span` to include its full line and trailing newline for clean line deletion.
pub(crate) fn line_delete_span(source: &str, span: Span) -> Span {
    let mut start = (span.start as usize).min(source.len());
    let mut end = (span.end as usize).min(source.len());

    while start > 0 && source.as_bytes()[start - 1] != b'\n' {
        start -= 1;
    }

    while end < source.len() && source.as_bytes()[end] != b'\n' {
        end += 1;
    }

    if end < source.len() && source.as_bytes()[end] == b'\n' {
        end += 1;
    }

    Span::new(start as u32, end as u32)
}

/// Formats human message, optional help hint, and quick fixes for a lexer/parser diagnostic.
pub(crate) fn syntax_details(
    source: &str,
    diag: &SyntaxDiagnostic,
) -> (String, Option<String>, Vec<QuickFix>) {
    match &diag.kind {
        SyntaxDiagnosticKind::Lexical(err) => {
            let (help, fixes) = lex_error_details(*err, diag.span);
            (err.to_string(), help, fixes)
        }
        SyntaxDiagnosticKind::Syntax(err) => {
            let message = match err {
                SyntaxError::InvalidStringEscape => {
                    let raw = source.get(diag.span.range()).unwrap_or("\\?");
                    format!("unsupported escape sequence `{raw}` in quoted string")
                }
                other => other.to_string(),
            };
            let (help, fixes) = syntax_error_details(source, err, diag.span);

            (message, help, fixes)
        }
        SyntaxDiagnosticKind::Limit(err) => (err.to_string(), None, Vec::new()),
    }
}

/// Produces optional help text and quick fixes for a semantic lowering error.
pub(crate) fn lower_details(
    err: &LowerError,
    option_removal: Option<Span>,
) -> (Option<String>, Vec<QuickFix>) {
    match &err.kind {
        LowerErrorKind::UnknownMatcher { name } => {
            if let Some(suggested) = suggest_matcher(name) {
                let target = suggested.dsl_name();
                return (
                    Some(format!("did you mean `{target}`?")),
                    vec![QuickFix::replace(
                        format!("Replace `{name}` with `{target}`"),
                        err.span,
                        target,
                    )],
                );
            }

            let valid = MatcherKind::VARIANTS
                .iter()
                .map(|k| format!("`{}`", k.dsl_name()))
                .collect::<Vec<_>>()
                .join(", ");

            (Some(format!("valid matchers: {valid}")), Vec::new())
        }
        LowerErrorKind::UnknownAction { raw } => {
            let choices = RouteAction::choices_text("");

            if let Some(suggested) = suggest_action(raw) {
                let target = suggested.as_ref();
                return (
                    Some(format!("did you mean `{target}`? (expected {choices})")),
                    vec![QuickFix::replace(
                        format!("Replace `{raw}` with `{target}`"),
                        err.span,
                        target,
                    )],
                );
            }

            (Some(format!("expected {choices}")), Vec::new())
        }
        LowerErrorKind::LegacyRuleSetSyntax { name } => (
            Some(format!("use `@{name}` to reference a rule-set")),
            vec![QuickFix::replace(
                format!("Replace with `@{name}`"),
                err.span,
                format!("@{name}"),
            )],
        ),
        LowerErrorKind::WildcardInRuleSet => (
            Some("remove `*`; headless rule-sets only contain matchers".to_owned()),
            Vec::new(),
        ),
        LowerErrorKind::ActionInRuleSet => (
            Some("remove `=> <action>`; actions are assigned by bundles".to_owned()),
            Vec::new(),
        ),
        LowerErrorKind::OptionOnBundleInclude => (
            Some("remove modifier options or add `=> proxy | direct | reject`".to_owned()),
            Vec::new(),
        ),
        LowerErrorKind::MixedDocument => (
            Some("keep headless matchers and `=> action` rules in separate files".to_owned()),
            Vec::new(),
        ),
        LowerErrorKind::InvalidUseTarget { .. } => (
            Some(
                "use a slug (`use ru-ip as ru`) or quoted path (`use \"./ru.buh\" as ru`)"
                    .to_owned(),
            ),
            Vec::new(),
        ),
        LowerErrorKind::NestedWildcard => (
            Some("use `* => <action>` as a standalone fallback rule".to_owned()),
            Vec::new(),
        ),
        LowerErrorKind::UnknownOption { option } => {
            let mut fixes = Vec::new();
            let lower = option.to_ascii_lowercase();
            let normalized = lower.replace('_', "-");
            let best = MatcherOption::VARIANTS
                .iter()
                .map(|&opt| {
                    let name = opt.dsl_name();
                    let dist = levenshtein(&normalized, name).min(levenshtein(
                        &lower.replace(['_', '-'], ""),
                        &name.replace('-', ""),
                    ));
                    (opt, dist)
                })
                .min_by_key(|(_, dist)| *dist);

            let help = if let Some((suggestion, dist)) = best
                && dist <= 3
            {
                let name = suggestion.dsl_name();
                fixes.push(QuickFix::replace(
                    format!("Replace `{option}` with `{name}`"),
                    err.span,
                    name,
                ));
                format!("did you mean `{name}`?")
            } else {
                let valid = MatcherOption::VARIANTS
                    .iter()
                    .map(|opt| format!("`{}`", opt.dsl_name()))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("supported options: {valid}")
            };

            if let Some(rm_span) = option_removal {
                fixes.push(QuickFix::delete(format!("Remove `,{option}`"), rm_span));
            }

            (Some(help), fixes)
        }
        LowerErrorKind::Leaf(leaf_err) => {
            let mut fixes = Vec::new();

            match leaf_err {
                LeafParseError::BareIpWithoutPrefix {
                    raw,
                    suggested_prefix,
                } => {
                    let fixed = format!("{raw}/{suggested_prefix}");
                    fixes.push(QuickFix::replace(format!("Use `{fixed}`"), err.span, fixed));
                }
                LeafParseError::InvalidPort(PortParseError::ReversedRange { start, end }) => {
                    let fixed = format!("{end}-{start}");
                    fixes.push(QuickFix::replace(
                        format!("Swap range to `{fixed}`"),
                        err.span,
                        fixed,
                    ));
                }
                LeafParseError::UnsupportedOption { option, .. } => {
                    if let Some(rm_span) = option_removal {
                        fixes.push(QuickFix::delete(format!("Remove `,{option}`"), rm_span));
                    }
                }
                _ => {}
            }

            (leaf_error_help(leaf_err), fixes)
        }
        LowerErrorKind::Lex(lex_err) => lex_error_details(*lex_err, err.span),
        LowerErrorKind::Syntax(syn_err) => syntax_error_details("", syn_err, err.span),
        LowerErrorKind::Limit(_) => (None, Vec::new()),
    }
}

/// Help hint for a leaf matcher parse error (also used directly by Visual rule inputs).
pub fn leaf_error_help(err: &LeafParseError) -> Option<String> {
    match err {
        LeafParseError::EmptyValue { kind } => Some(format!(
            "provide a value such as `{}:{}`",
            kind.dsl_name(),
            kind.descriptor().placeholder
        )),
        LeafParseError::InvalidRegex { .. } => None,
        LeafParseError::BareIpWithoutPrefix {
            raw,
            suggested_prefix,
        } => Some(format!("use `{raw}/{suggested_prefix}`")),
        LeafParseError::InvalidCidr { .. } => {
            Some("expected an IPv4/IPv6 CIDR like `10.0.0.0/8` or `fc00::/7`".to_owned())
        }
        LeafParseError::InvalidPort(port_err) => port_error_help(port_err),
        LeafParseError::InvalidProtocol { .. } => {
            let choices = TransportProtocol::VARIANTS
                .iter()
                .map(|p| format!("`{}`", p.as_ref()))
                .collect::<Vec<_>>()
                .join(" or ");
            Some(format!("expected {choices}"))
        }
        LeafParseError::UnsupportedOption { option, .. } => {
            let supported_kinds = MatcherKind::DESCRIPTORS
                .iter()
                .filter(|desc| {
                    MatcherOption::from_dsl_name(option)
                        .is_some_and(|opt| desc.allowed_options.contains(&opt))
                })
                .map(|desc| {
                    if desc.kind == MatcherKind::RuleSet {
                        "`@rule-set`".to_owned()
                    } else {
                        format!("`{}`", desc.kind.dsl_name())
                    }
                })
                .collect::<Vec<_>>()
                .join(" and ");

            Some(if supported_kinds.is_empty() {
                format!("remove `,{option}`")
            } else {
                format!("remove `,{option}`; only {supported_kinds} accept `{option}`")
            })
        }
    }
}

/// Help hint for an unknown `rule-set` warning (also used directly by Visual rule inputs).
pub fn rule_set_help(raw: &str, available: &[String]) -> String {
    let lower = raw.to_ascii_lowercase();

    if let Some(best) = closest_match(&lower, available.iter().map(String::as_str), 3) {
        return format!("did you mean `{best}`?");
    }

    "create this rule-set in Rule Sets or check the slug spelling".to_owned()
}

pub(crate) fn module_details<'a>(
    raw: &str,
    span: Span,
    available: impl IntoIterator<Item = &'a str>,
    not_found_hint: &str,
) -> (String, Vec<QuickFix>) {
    let lower = raw.to_ascii_lowercase();

    if let Some(best) = closest_match(&lower, available, 3) {
        return (
            format!("did you mean `{best}`?"),
            vec![QuickFix::replace(
                format!("Replace `{raw}` with `{best}`"),
                span,
                best,
            )],
        );
    }

    (not_found_hint.to_owned(), Vec::new())
}

fn port_error_help(err: &PortParseError) -> Option<String> {
    match err {
        PortParseError::Zero => {
            Some("ports start at 1 (for example `443` or `8000-8080`)".to_owned())
        }
        PortParseError::OutOfRange(_) => Some("valid TCP/UDP ports are 1..=65535".to_owned()),
        PortParseError::ReversedRange { start, end } => Some(format!("use `{end}-{start}`")),
        PortParseError::Invalid(_) => {
            Some("expected a single port like `443` or a range like `8000-8080`".to_owned())
        }
    }
}

fn lex_error_details(err: LexError, span: Span) -> (Option<String>, Vec<QuickFix>) {
    match err {
        LexError::SingleAmpersand => (
            Some("use `&&` for logical AND".to_owned()),
            vec![QuickFix::replace("Replace `&` with `&&`", span, "&&")],
        ),
        LexError::SinglePipe => (
            Some("use `||` for logical OR".to_owned()),
            vec![QuickFix::replace("Replace `|` with `||`", span, "||")],
        ),
        LexError::ThinArrow => (
            Some("use `=>` before the routing action".to_owned()),
            vec![QuickFix::replace("Replace `->` with `=>`", span, "=>")],
        ),
        LexError::StrayEquals | LexError::StrayGreater => (
            Some("use `=>` before the routing action".to_owned()),
            Vec::new(),
        ),
        LexError::UnknownCharacter => (None, Vec::new()),
    }
}

fn syntax_error_details(
    source: &str,
    err: &SyntaxError,
    span: Span,
) -> (Option<String>, Vec<QuickFix>) {
    match err {
        SyntaxError::ExpectedValue => (
            Some("add a value after `:` (for example `domain:example.com`)".to_owned()),
            Vec::new(),
        ),
        SyntaxError::ExpectedSetRefName => (
            Some("add a rule-set or bundle name after `@` (for example `@ads`)".to_owned()),
            Vec::new(),
        ),
        SyntaxError::ExpectedUseTarget => (
            Some("provide a slug or quoted path after `use` (for example `use ads as a`)".to_owned()),
            Vec::new(),
        ),
        SyntaxError::ExpectedAlias => (
            Some("provide an alias identifier after `as`".to_owned()),
            Vec::new(),
        ),
        SyntaxError::UnexpectedTokenInUse => (
            Some("expected `use <slug | \"path\"> [as <alias>]`".to_owned()),
            Vec::new(),
        ),
        SyntaxError::MissingColon => (
            Some(
                "predicates use `kind:value` syntax (for example `domain-suffix:example.com`)"
                    .to_owned(),
            ),
            Vec::new(),
        ),
        SyntaxError::MissingOption => {
            let valid = MatcherOption::VARIANTS
                .iter()
                .map(|opt| format!("`,{}`", opt.dsl_name()))
                .collect::<Vec<_>>()
                .join(", ");
            (
                Some(format!("use {valid} or remove the trailing `,`")),
                vec![QuickFix::delete("Remove trailing `,`", span)],
            )
        }
        SyntaxError::UnclosedParen => (Some("add a matching `)`".to_owned()), Vec::new()),
        SyntaxError::UnclosedString => (Some("add a closing `\"`".to_owned()), Vec::new()),
        SyntaxError::InvalidStringEscape => {
            let mut fixes = Vec::new();

            if let Some(raw) = source.get(span.range())
                && raw.starts_with('\\')
            {
                fixes.push(QuickFix::replace(
                    "Escape literal backslash",
                    span,
                    format!("\\{raw}"),
                ));
            }

            (
                Some("use `\\\\` for a literal backslash or `\\\"` for a literal quote".to_owned()),
                fixes,
            )
        }
        SyntaxError::IncompleteStringEscape => (
            Some(
                "use `\\\\` for a literal backslash or complete the escape before the closing `\"`"
                    .to_owned(),
            ),
            Vec::new(),
        ),
        SyntaxError::MissingRuleExpr => (
            Some(
                "write a matcher expression before `=>` (for example `domain:example.com => proxy`)"
                    .to_owned(),
            ),
            Vec::new(),
        ),
        SyntaxError::UnexpectedClosingParen => (
            Some("remove the extra `)` or add a matching `(`".to_owned()),
            vec![QuickFix::delete("Remove extra `)`", span)],
        ),
        SyntaxError::UnexpectedTokenAfterAction => (
            Some("start each rule on a new unindented line".to_owned()),
            Vec::new(),
        ),
        SyntaxError::MissingAction => (
            Some(format!("expected {}", RouteAction::choices_text(""))),
            Vec::new(),
        ),
        SyntaxError::MissingArrow => (
            Some(format!("append {}", RouteAction::choices_text("=> "))),
            Vec::new(),
        ),
        SyntaxError::MissingGroupExpr
        | SyntaxError::MissingRightOperand { .. }
        | SyntaxError::UnexpectedLeadingOperator { .. }
        | SyntaxError::MissingNotOperand
        | SyntaxError::UnexpectedTokenBeforeArrow { .. }
        | SyntaxError::Unexpected { .. } => (None, Vec::new()),
    }
}

fn suggest_matcher(raw: &str) -> Option<MatcherKind> {
    let lower = raw.to_ascii_lowercase();

    let alias = match lower.as_str() {
        "host" | "hostname" => Some(MatcherKind::Domain),
        "suffix" | "domain_suffix" => Some(MatcherKind::DomainSuffix),
        "keyword" | "domain_keyword" => Some(MatcherKind::DomainKeyword),
        "regex" | "regexp" | "domain_regex" => Some(MatcherKind::DomainRegex),
        "ip" | "cidr" | "ip-cidr6" | "ip_cidr" | "ip_cidr6" => Some(MatcherKind::IpCidr),
        "src-ip" | "src_ip_cidr" | "src-cidr" => Some(MatcherKind::SrcIpCidr),
        "port" | "dst_port" => Some(MatcherKind::DstPort),
        "src_port" => Some(MatcherKind::SrcPort),
        "proto" | "protocol" => Some(MatcherKind::Network),
        "process" | "app" | "process_name" => Some(MatcherKind::ProcessName),
        "ruleset" | "rule_set" => Some(MatcherKind::RuleSet),
        _ => None,
    };

    if alias.is_some() {
        return alias;
    }

    let names = MatcherKind::VARIANTS.iter().map(|k| k.dsl_name());
    closest_match(&lower, names, 3).and_then(MatcherKind::from_dsl_name)
}

fn suggest_action(raw: &str) -> Option<RouteAction> {
    let lower = raw.to_ascii_lowercase();

    let alias = match lower.as_str() {
        "block" | "deny" | "drop" | "refuse" => Some(RouteAction::Reject),
        "allow" | "pass" | "bypass" | "local" => Some(RouteAction::Direct),
        "vpn" | "tunnel" | "forward" => Some(RouteAction::Proxy),
        _ => None,
    };

    if alias.is_some() {
        return alias;
    }

    let names = RouteAction::VARIANTS.iter().map(AsRef::as_ref);
    closest_match(&lower, names, 2).and_then(|best| best.parse().ok())
}

fn closest_match<'a>(
    needle_lower: &str,
    candidates: impl IntoIterator<Item = &'a str>,
    max_distance: usize,
) -> Option<&'a str> {
    let mut best: Option<(&'a str, usize)> = None;

    for cand in candidates {
        let dist = levenshtein(needle_lower, &cand.to_ascii_lowercase());

        if dist <= max_distance && best.is_none_or(|(_, best_dist)| dist < best_dist) {
            best = Some((cand, dist));
        }
    }

    best.map(|(cand, _)| cand)
}
