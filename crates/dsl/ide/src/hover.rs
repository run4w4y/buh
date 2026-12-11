//! Cursor hover documentation rendered as Markdown.
//!
//! Static language reference docs live under `docs/` and are embedded at
//! compile time; module references (`@name`, `use ...`, `rule-set:name`)
//! resolve against local `use` declarations and [`IdeContext`] metadata.

use std::fmt::Write as _;

use domain::{
    BundleItem, FeedFormat, ImportTarget, MatcherKind, MatcherOption, RouteAction, RuleBundle,
    RuleSetItem, RuleSetSource, RuleSetView, UseDecl,
};
use dsl_cst::{
    Kind, Node,
    ast::{DocumentNode, PredicateNode, RuleNode, SetRefNode, UseDeclNode},
};
use dsl_lexer::Span;
use dsl_lower::lower_use;
use rules_opt::{ResolvedBundle, ResolvedRuleSet};

use crate::{DocumentKind, IdeContext};

/// Hover card content in Markdown, anchored to the hovered token span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoverInfo {
    pub span: Span,
    pub markdown: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModulePreference {
    RuleSetFirst,
    BundleFirst,
}

/// Returns Markdown hover documentation at `byte_offset` within `root`, if any.
pub fn hover(
    source: &str,
    root: &Node,
    byte_offset: usize,
    ctx: &IdeContext<'_>,
) -> Option<HoverInfo> {
    let offset = byte_offset.min(source.len()) as u32;

    for node in root.descendants() {
        let range = node.text_range();
        let start: u32 = range.start().into();
        let end: u32 = range.end().into();

        if offset < start || offset > end {
            continue;
        }

        match node.kind() {
            Kind::UseDecl => {
                if let Some(info) = hover_use(source, node, offset, ctx) {
                    return Some(info);
                }
            }
            Kind::SetRef => {
                if let Some(info) = hover_set_ref(source, root, node, offset, ctx) {
                    return Some(info);
                }
            }
            Kind::Predicate => {
                if let Some(info) = hover_predicate(source, root, node, offset, ctx) {
                    return Some(info);
                }
            }
            Kind::WildcardExpr => {
                let span = Span::new(start, end);

                if contains(span, offset) {
                    return Some(static_hover(
                        span,
                        include_str!("../docs/keywords/wildcard.md"),
                    ));
                }
            }
            Kind::Rule => {
                if let Some(info) = hover_rule_action(source, node, offset) {
                    return Some(info);
                }
            }
            _ => {}
        }
    }

    None
}

fn hover_use(source: &str, node: &Node, offset: u32, ctx: &IdeContext<'_>) -> Option<HoverInfo> {
    let spans = UseDeclNode::cast(node)?.spans()?;

    if contains(spans.keyword, offset) {
        return Some(static_hover(
            spans.keyword,
            include_str!("../docs/keywords/use.md"),
        ));
    }

    if let Some(as_kw) = spans.as_keyword
        && contains(as_kw, offset)
    {
        return Some(static_hover(as_kw, include_str!("../docs/keywords/as.md")));
    }

    let mut errs = Vec::new();
    let decl = lower_use(source, &spans, &mut errs)?;

    if contains(spans.target, offset) {
        return Some(HoverInfo {
            span: spans.target,
            markdown: render_module_hover(&decl.target, None, ModulePreference::RuleSetFirst, ctx),
        });
    }

    if let Some(alias_span) = spans.alias
        && contains(alias_span, offset)
    {
        let alias = &source[alias_span.range()];
        return Some(HoverInfo {
            span: alias_span,
            markdown: render_module_hover(
                &decl.target,
                Some(alias),
                ModulePreference::RuleSetFirst,
                ctx,
            ),
        });
    }

    None
}

fn hover_set_ref(
    source: &str,
    root: &Node,
    node: &Node,
    offset: u32,
    ctx: &IdeContext<'_>,
) -> Option<HoverInfo> {
    let spans = SetRefNode::cast(node)?.spans()?;

    for opt_span in &spans.options {
        if let Some(span) = opt_span.option
            && contains(span, offset)
            && let Some(opt) = MatcherOption::from_dsl_name(&source[span.range()])
        {
            return Some(static_hover(span, option_doc(opt)));
        }
    }

    let ref_span = Span::new(spans.at.start, spans.name.end);
    if !contains(ref_span, offset) {
        return None;
    }

    let name = &source[spans.name.range()];
    let pref = if ctx.kind == DocumentKind::Bundle
        && node.parent().is_some_and(|p| p.kind() == Kind::ExprStmt)
    {
        ModulePreference::BundleFirst
    } else {
        ModulePreference::RuleSetFirst
    };

    Some(HoverInfo {
        span: ref_span,
        markdown: resolve_and_render_ref(source, root, name, pref, ctx),
    })
}

fn hover_predicate(
    source: &str,
    root: &Node,
    node: &Node,
    offset: u32,
    ctx: &IdeContext<'_>,
) -> Option<HoverInfo> {
    let spans = PredicateNode::cast(node)?.spans()?;

    if contains(spans.kind, offset) {
        let raw = &source[spans.kind.range()];
        let kind = MatcherKind::from_dsl_name(raw)?;

        return Some(static_hover(spans.kind, matcher_doc(kind)));
    }

    for opt_span in &spans.options {
        if let Some(span) = opt_span.option
            && contains(span, offset)
            && let Some(opt) = MatcherOption::from_dsl_name(&source[span.range()])
        {
            return Some(static_hover(span, option_doc(opt)));
        }
    }

    if contains(spans.value, offset) {
        let kind = MatcherKind::from_dsl_name(&source[spans.kind.range()])?;

        if kind == MatcherKind::RuleSet
            && let Ok(name) = spans.decode(source).value
            && !name.trim().is_empty()
        {
            return Some(HoverInfo {
                span: spans.value,
                markdown: resolve_and_render_ref(
                    source,
                    root,
                    name.trim(),
                    ModulePreference::RuleSetFirst,
                    ctx,
                ),
            });
        }
    }

    None
}

fn hover_rule_action(source: &str, node: &Node, offset: u32) -> Option<HoverInfo> {
    let action_span = RuleNode::cast(node)?.action_span()?;

    if !contains(action_span, offset) {
        return None;
    }

    let action: RouteAction = source[action_span.range()]
        .to_ascii_lowercase()
        .parse()
        .ok()?;

    Some(static_hover(action_span, action_doc(action)))
}

fn resolve_and_render_ref(
    source: &str,
    root: &Node,
    name: &str,
    pref: ModulePreference,
    ctx: &IdeContext<'_>,
) -> String {
    if let Some(decl) = resolve_local_alias(source, root, name) {
        let alias = match &decl.target {
            ImportTarget::Slug(slug) if slug == name => None,
            ImportTarget::Slug(_) | ImportTarget::Path(_) => Some(name),
        };

        return render_module_hover(&decl.target, alias, pref, ctx);
    }

    let mut out = format!(
        "### {}\n\n*Not in scope — import with {}*",
        code_span(&format!("@{name}")),
        code_span(&format!("use {name}"))
    );

    let target = ImportTarget::Slug(name.to_owned());
    let has_bundle = matches!(
        ctx.resolver.resolve_bundle(ctx.from, &target),
        Ok(ResolvedBundle::Loaded { .. })
    );
    let has_rule_set = matches!(
        ctx.resolver.resolve_rule_set(ctx.from, &target),
        Ok(ResolvedRuleSet::Loaded { .. } | ResolvedRuleSet::Authored { .. })
    );

    if has_bundle || has_rule_set {
        let kind = match (pref, has_bundle, has_rule_set) {
            (ModulePreference::BundleFirst, true, _) | (_, true, false) => "routing bundle",
            _ => "rule-set",
        };
        let _ = write!(
            out,
            "\n\nA {kind} named {} is available in this workspace.",
            code_span(name)
        );
    }

    out
}

fn resolve_local_alias(source: &str, root: &Node, name: &str) -> Option<UseDecl> {
    let doc = DocumentNode::cast(root)?;

    for item in doc.items() {
        let Some(use_node) = item.use_decl() else {
            continue;
        };
        let Some(spans) = use_node.spans() else {
            continue;
        };

        let mut errs = Vec::new();
        if let Some(decl) = lower_use(source, &spans, &mut errs)
            && decl.bound_name() == Some(name)
        {
            return Some(decl);
        }
    }

    None
}

fn render_module_hover(
    target: &ImportTarget,
    alias: Option<&str>,
    pref: ModulePreference,
    ctx: &IdeContext<'_>,
) -> String {
    let slug = match target {
        ImportTarget::Slug(slug) => slug.as_str(),
        ImportTarget::Path(path) => return render_file_import_hover(path, alias),
    };

    let module_ref = ImportTarget::Slug(slug.to_owned());
    let is_bundle = matches!(
        ctx.resolver.resolve_bundle(ctx.from, &module_ref),
        Ok(ResolvedBundle::Loaded { .. })
    );
    let is_rule_set = matches!(
        ctx.resolver.resolve_rule_set(ctx.from, &module_ref),
        Ok(ResolvedRuleSet::Loaded { .. } | ResolvedRuleSet::Authored { .. })
    );

    match pref {
        ModulePreference::BundleFirst => {
            if let Some(bundle) = ctx.resolver.bundle_metadata(slug) {
                return render_bundle_hover(bundle, alias);
            }

            if let Some(view) = ctx.resolver.rule_set_metadata(slug) {
                return render_rule_set_hover(view, alias);
            }

            if is_bundle {
                return render_bare_module_hover(slug, "Routing bundle", alias);
            }

            if is_rule_set {
                return render_bare_module_hover(slug, "Rule set", alias);
            }
        }
        ModulePreference::RuleSetFirst => {
            if let Some(view) = ctx.resolver.rule_set_metadata(slug) {
                return render_rule_set_hover(view, alias);
            }

            if let Some(bundle) = ctx.resolver.bundle_metadata(slug) {
                return render_bundle_hover(bundle, alias);
            }

            if is_rule_set {
                return render_bare_module_hover(slug, "Rule set", alias);
            }

            if is_bundle {
                return render_bare_module_hover(slug, "Routing bundle", alias);
            }
        }
    }

    let mut out = format!("### {}\n\n*Unknown module", code_span(&format!("@{slug}")));

    if let Some(alias) = alias {
        let _ = write!(out, " · aliased as {}", code_span(&format!("@{alias}")));
    }
    out.push('*');

    let _ = write!(
        out,
        "\n\nNo rule-set or routing bundle named {} was found.",
        code_span(slug)
    );
    out
}

fn render_file_import_hover(path: &str, alias: Option<&str>) -> String {
    match alias {
        Some(alias) => format!(
            "### {}\n\n*Local file import*\n\nImported from {}.",
            code_span(&format!("@{alias}")),
            code_span(path)
        ),
        None => format!("### {}\n\n*Local file import*", code_span(path)),
    }
}

fn render_bare_module_hover(slug: &str, kind_label: &str, alias: Option<&str>) -> String {
    let mut out = format!("### {}\n\n*{kind_label}", code_span(&format!("@{slug}")));

    if let Some(alias) = alias {
        let _ = write!(out, " · aliased as {}", code_span(&format!("@{alias}")));
    }
    out.push('*');

    out
}

fn render_rule_set_hover(view: &RuleSetView, alias: Option<&str>) -> String {
    let slug = &view.spec.slug;
    let mut out = String::new();

    write_module_heading(&mut out, slug, &view.spec.name);

    let (source_label, sync_note) = match &view.spec.source {
        RuleSetSource::Authored { .. } => ("Authored", None),
        RuleSetSource::Synced { .. } if view.status.last_error.is_some() => {
            ("Synced", Some("Sync error"))
        }
        RuleSetSource::Synced { .. } if !view.status.synced => ("Synced", Some("Pending sync")),
        RuleSetSource::Synced { .. } => ("Synced", None),
    };

    let _ = write!(out, "\n\n*Rule set · {source_label}");
    if let Some(note) = sync_note {
        let _ = write!(out, " · {note}");
    }
    if let Some(alias) = alias {
        let _ = write!(out, " · aliased as {}", code_span(&format!("@{alias}")));
    }
    out.push('*');

    let description = view.spec.description.trim();
    if !description.is_empty() {
        let _ = write!(out, "\n\n{description}");
    }

    let mut details = vec![format!("**Matchers:** {}", format_rule_set_counts(view))];

    if let RuleSetSource::Synced {
        url,
        format,
        geo_alias,
        ..
    } = &view.spec.source
    {
        if let Some(tag) = geo_alias {
            details.push(format!("**Geo tag:** {}", code_span(&tag.to_string())));
        }

        if !url.trim().is_empty() {
            let link = format_feed_link(url.trim());
            if *format == FeedFormat::Auto {
                details.push(format!("**Source:** {link}"));
            } else {
                details.push(format!("**Source:** {link} ({})", format.label()));
            }
        }

        if let Some(synced_at) = view.status.last_synced_at.as_deref()
            && !synced_at.trim().is_empty()
        {
            details.push(format!("**Last synced:** {}", code_span(synced_at.trim())));
        }
    }

    if !details.is_empty() {
        out.push('\n');
        for line in details {
            let _ = write!(out, "\n- {line}");
        }
    }

    if let Some(err) = view.status.last_error.as_deref()
        && !err.trim().is_empty()
    {
        let quoted = err.trim().replace('\n', "\n> ");
        let _ = write!(out, "\n\n> **Sync error:** {quoted}");
    }

    out
}

fn render_bundle_hover(bundle: &RuleBundle, alias: Option<&str>) -> String {
    let mut out = String::new();

    write_module_heading(&mut out, &bundle.slug, &bundle.name);

    out.push_str("\n\n*Routing bundle");
    if let Some(alias) = alias {
        let _ = write!(out, " · aliased as {}", code_span(&format!("@{alias}")));
    }
    out.push('*');

    let description = bundle.description.trim();
    if !description.is_empty() {
        let _ = write!(out, "\n\n{description}");
    }

    let mut rule_count = 0usize;
    let mut includes = Vec::new();

    for item in &bundle.items {
        match item {
            BundleItem::Rule(_) => rule_count += 1,
            BundleItem::Include { name } => includes.push(name.as_str()),
            BundleItem::Use(_) => {}
        }
    }

    let mut parts = Vec::new();
    if rule_count > 0 {
        parts.push(plural(rule_count, "rule", "rules"));
    }
    if !includes.is_empty() {
        parts.push(plural(includes.len(), "include", "includes"));
    }

    let contents = if parts.is_empty() {
        "Empty".to_owned()
    } else {
        parts.join(", ")
    };

    let _ = write!(out, "\n\n- **Contents:** {contents}");

    if !includes.is_empty() {
        let shown: Vec<String> = includes
            .iter()
            .take(5)
            .map(|name| code_span(&format!("@{name}")))
            .collect();
        let extra = includes.len().saturating_sub(shown.len());

        let _ = write!(out, "\n- **Includes:** {}", shown.join(", "));
        if extra > 0 {
            let _ = write!(out, ", +{extra} more");
        }
    }

    out
}

fn format_rule_set_counts(view: &RuleSetView) -> String {
    let status = &view.status;

    if status.compacted_count == 0 {
        if let RuleSetSource::Authored { items } = &view.spec.source {
            let matchers = items
                .iter()
                .filter(|item| matches!(item, RuleSetItem::Matcher(_)))
                .count();

            return if matchers == 0 {
                "Empty".to_owned()
            } else {
                plural(matchers, "matcher", "matchers")
            };
        }

        return if status.synced {
            "Empty".to_owned()
        } else {
            "Not yet synced".to_owned()
        };
    }

    let mut breakdown = Vec::new();
    if status.domain_count > 0 {
        breakdown.push(plural(status.domain_count, "domain", "domains"));
    }
    if status.ip_cidr_count > 0 {
        breakdown.push(plural(status.ip_cidr_count, "IP CIDR", "IP CIDRs"));
    }
    if status.other_count > 0 {
        breakdown.push(plural(status.other_count, "other", "other"));
    }

    let mut out = format_count(status.compacted_count);

    if !breakdown.is_empty() {
        let _ = write!(out, " ({})", breakdown.join(" · "));
    }

    if status.raw_count > status.compacted_count {
        let _ = write!(out, " from {} raw", format_count(status.raw_count));
    }

    out
}

fn write_module_heading(out: &mut String, slug: &str, name: &str) {
    let trimmed = name.trim();
    let ref_code = code_span(&format!("@{slug}"));

    if trimmed.is_empty() || trimmed == slug {
        let _ = write!(out, "### {ref_code}");
    } else {
        let _ = write!(out, "### {ref_code} — {trimmed}");
    }
}

fn format_feed_link(url: &str) -> String {
    let is_http = url.starts_with("https://") || url.starts_with("http://");

    if !is_http || url.chars().any(char::is_whitespace) {
        return code_span(url);
    }

    let stripped = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);

    let label = if stripped.chars().count() > 56 {
        match (stripped.split_once('/'), stripped.rsplit_once('/')) {
            (Some((host, _)), Some((_, tail))) if !tail.is_empty() => format!("{host}/…/{tail}"),
            _ => stripped.to_owned(),
        }
    } else {
        stripped.to_owned()
    };

    let escaped_label = label.replace('[', "\\[").replace(']', "\\]");
    let escaped_href = url.replace('(', "%28").replace(')', "%29");

    format!("[{escaped_label}]({escaped_href})")
}

fn code_span(text: &str) -> String {
    if !text.contains('`') {
        return format!("`{text}`");
    }

    let mut longest = 0usize;
    let mut current = 0usize;

    for ch in text.chars() {
        if ch == '`' {
            current += 1;
            longest = longest.max(current);
        } else {
            current = 0;
        }
    }

    let fence = "`".repeat(longest + 1);
    format!("{fence} {text} {fence}")
}

fn plural(count: usize, singular: &str, plural: &str) -> String {
    let unit = if count == 1 { singular } else { plural };
    format!("{} {unit}", format_count(count))
}

pub(crate) fn format_count(n: usize) -> String {
    let raw = n.to_string();
    let mut out = String::with_capacity(raw.len() + raw.len() / 3);

    for (idx, ch) in raw.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }

    out.chars().rev().collect()
}

fn static_hover(span: Span, markdown: &str) -> HoverInfo {
    HoverInfo {
        span,
        markdown: markdown.trim_end().to_owned(),
    }
}

fn action_doc(action: RouteAction) -> &'static str {
    match action {
        RouteAction::Proxy => include_str!("../docs/actions/proxy.md"),
        RouteAction::Direct => include_str!("../docs/actions/direct.md"),
        RouteAction::Reject => include_str!("../docs/actions/reject.md"),
    }
}

fn matcher_doc(kind: MatcherKind) -> &'static str {
    match kind {
        MatcherKind::DomainSuffix => include_str!("../docs/matchers/domain-suffix.md"),
        MatcherKind::Domain => include_str!("../docs/matchers/domain.md"),
        MatcherKind::DomainKeyword => include_str!("../docs/matchers/domain-keyword.md"),
        MatcherKind::DomainRegex => include_str!("../docs/matchers/domain-regex.md"),
        MatcherKind::IpCidr => include_str!("../docs/matchers/ip-cidr.md"),
        MatcherKind::SrcIpCidr => include_str!("../docs/matchers/src-ip-cidr.md"),
        MatcherKind::DstPort => include_str!("../docs/matchers/dst-port.md"),
        MatcherKind::SrcPort => include_str!("../docs/matchers/src-port.md"),
        MatcherKind::Network => include_str!("../docs/matchers/network.md"),
        MatcherKind::ProcessName => include_str!("../docs/matchers/process-name.md"),
        MatcherKind::RuleSet => include_str!("../docs/matchers/rule-set.md"),
    }
}

fn option_doc(opt: MatcherOption) -> &'static str {
    match opt {
        MatcherOption::NoResolve => include_str!("../docs/options/no-resolve.md"),
    }
}

const fn contains(span: Span, offset: u32) -> bool {
    offset >= span.start && offset <= span.end
}
