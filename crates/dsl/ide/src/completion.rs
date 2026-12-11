//! Context-aware completion suggestions for matcher kinds, options, protocols,
//! `use` imports, `@` references (in-scope and auto-import), and routing actions.

use std::collections::HashSet;

use domain::{ImportTarget, MatcherKind, RouteAction, TransportProtocol, UseDecl};
use dsl_cst::{CstBackend, ast::DocumentNode};
use dsl_lexer::Span;
use dsl_lower::lower_use;
use dsl_parser::Parser;
use rules_opt::{ModuleSummary, ResolvedBundle, ResolvedRuleSet};
use strum::VariantArray;

use crate::{DocumentKind, IdeContext, TextEdit, hints::use_import_edit, hover::format_count};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CompletionKind {
    Matcher,
    Option,
    Value,
    RuleSet,
    Action,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionItem {
    pub label: String,
    pub kind: CompletionKind,
    pub detail: String,
    pub insert_text: String,
    pub replace_span: Span,
    pub additional_edits: Vec<TextEdit>,
}

/// Computes completion candidates at `byte_offset` in `source`.
pub fn completions(source: &str, byte_offset: usize, ctx: &IdeContext<'_>) -> Vec<CompletionItem> {
    let cursor = clamp_boundary(source, byte_offset);
    let line_start = source[..cursor].rfind('\n').map_or(0, |idx| idx + 1);
    let before = &source[line_start..cursor];
    let after = &source[cursor..];

    if in_comment_or_string(before) {
        return Vec::new();
    }

    // After `use `: complete discoverable rule-sets and (for bundles) routing bundles.
    let trimmed_before = before.trim_start();
    if let Some(after_use) = trimmed_before.strip_prefix("use ")
        && !after_use.contains(char::is_whitespace)
    {
        let replace_start = cursor - after_use.len();
        let replace_span = Span::new(replace_start as u32, cursor as u32);
        let prefix = after_use.to_ascii_lowercase();
        let mut items = Vec::new();

        for summary in ctx.resolver.known_rule_sets() {
            if summary.slug.to_ascii_lowercase().starts_with(&prefix) {
                items.push(CompletionItem {
                    label: summary.slug.clone(),
                    kind: CompletionKind::RuleSet,
                    detail: rule_set_detail(ctx, &summary, "Rule set"),
                    insert_text: summary.slug,
                    replace_span,
                    additional_edits: Vec::new(),
                });
            }
        }

        if ctx.kind == DocumentKind::Bundle {
            for summary in ctx.resolver.known_bundles() {
                if summary.slug.to_ascii_lowercase().starts_with(&prefix) {
                    items.push(CompletionItem {
                        label: summary.slug.clone(),
                        kind: CompletionKind::RuleSet,
                        detail: bundle_detail(ctx, &summary, "Routing bundle"),
                        insert_text: summary.slug,
                        replace_span,
                        additional_edits: Vec::new(),
                    });
                }
            }
        }

        return items;
    }

    // After `=>`: complete routing action.
    if let Some(arrow_pos) = rfind_arrow_outside_quotes(before) {
        let after_arrow = &before[arrow_pos + 2..];
        let trimmed = after_arrow.trim_start();

        if trimmed.contains(char::is_whitespace) {
            return Vec::new();
        }

        let replace_start = cursor - trimmed.len();
        let replace_span = Span::new(replace_start as u32, cursor as u32);
        let prefix = trimmed.to_ascii_lowercase();

        return RouteAction::VARIANTS
            .iter()
            .filter(|action| action.as_ref().starts_with(&prefix))
            .map(|action| {
                let name = action.as_ref();
                let detail = match action {
                    RouteAction::Proxy => "Route via proxy",
                    RouteAction::Direct => "Bypass proxy (direct)",
                    RouteAction::Reject => "Block traffic",
                };

                CompletionItem {
                    label: name.to_owned(),
                    kind: CompletionKind::Action,
                    detail: detail.to_owned(),
                    insert_text: name.to_owned(),
                    replace_span,
                    additional_edits: Vec::new(),
                }
            })
            .collect();
    }

    // Isolate the active predicate fragment after the last delimiter.
    let frag_rel = before
        .rfind(|ch: char| ch.is_whitespace() || matches!(ch, '(' | ')' | '!' | '&' | '|'))
        .map_or(0, |idx| idx + 1);
    let fragment = &before[frag_rel..];
    let frag_start = line_start + frag_rel;

    if let Some((raw_kind, rest)) = fragment.split_once(':') {
        let Some(kind) = MatcherKind::from_dsl_name(raw_kind) else {
            return Vec::new();
        };

        // After `,`: complete allowed modifier options for this matcher kind.
        if let Some((_, opt_prefix)) = rest.rsplit_once(',') {
            return option_completions(kind, opt_prefix, cursor);
        }

        // Value completions for constrained matchers.
        let val_start = frag_start + raw_kind.len() + 1;
        let replace_span = Span::new(val_start as u32, cursor as u32);
        let prefix_lower = rest.to_ascii_lowercase();

        return match kind {
            MatcherKind::Network => TransportProtocol::VARIANTS
                .iter()
                .filter(|proto| proto.as_ref().starts_with(&prefix_lower))
                .map(|proto| CompletionItem {
                    label: proto.as_ref().to_owned(),
                    kind: CompletionKind::Value,
                    detail: "Transport protocol".to_owned(),
                    insert_text: proto.as_ref().to_owned(),
                    replace_span,
                    additional_edits: Vec::new(),
                })
                .collect(),
            _ => Vec::new(),
        };
    }

    // `@name[,option]*` completion: in-scope `use` bindings first, then auto-importable modules.
    if let Some(after_at) = fragment.strip_prefix('@') {
        if let Some((_name_part, opt_prefix)) = after_at.rsplit_once(',') {
            return option_completions(MatcherKind::RuleSet, opt_prefix, cursor);
        }

        let name_start = frag_start + 1;
        let replace_span = Span::new(name_start as u32, cursor as u32);
        let prefix = after_at.to_ascii_lowercase();
        let at_line_start = before[..frag_rel].trim().is_empty();
        let allow_bundles = at_line_start && ctx.kind == DocumentKind::Bundle;

        let mut items = Vec::new();
        let mut imported_names: HashSet<String> = HashSet::new();
        let mut imported_slugs: HashSet<String> = HashSet::new();

        for decl in collect_use_decls(source) {
            let Some(bound) = decl.bound_name() else {
                continue;
            };

            if let ImportTarget::Slug(ref slug) = decl.target {
                imported_slugs.insert(slug.clone());
            }

            if !imported_names.insert(bound.to_owned())
                || !bound.to_ascii_lowercase().starts_with(&prefix)
            {
                continue;
            }

            let is_bundle = matches!(
                ctx.resolver.resolve_bundle(ctx.from, &decl.target),
                Ok(ResolvedBundle::Loaded { .. })
            );
            let is_rule_set = matches!(
                ctx.resolver.resolve_rule_set(ctx.from, &decl.target),
                Ok(ResolvedRuleSet::Loaded { .. } | ResolvedRuleSet::Authored { .. })
            );

            if is_bundle && !is_rule_set && !allow_bundles {
                continue;
            }

            let detail = match (is_rule_set, is_bundle, &decl.target) {
                (true, _, ImportTarget::Slug(slug)) => format!(
                    "In scope · {}",
                    ctx.resolver
                        .rule_set_metadata(slug)
                        .map(|v| v.spec.name.as_str())
                        .filter(|n| !n.is_empty() && *n != slug)
                        .unwrap_or("Rule set")
                ),
                (_, true, ImportTarget::Slug(slug)) => format!(
                    "In scope · {}",
                    ctx.resolver
                        .bundle_metadata(slug)
                        .map(|b| b.name.as_str())
                        .filter(|n| !n.is_empty() && *n != slug)
                        .unwrap_or("Routing bundle")
                ),
                (_, _, ImportTarget::Path(path)) => format!("In scope · {path}"),
                _ => "In scope".to_owned(),
            };

            items.push(CompletionItem {
                label: format!("@{bound}"),
                kind: CompletionKind::RuleSet,
                detail,
                insert_text: bound.to_owned(),
                replace_span,
                additional_edits: Vec::new(),
            });
        }

        for summary in ctx.resolver.known_rule_sets() {
            if imported_slugs.contains(&summary.slug)
                || imported_names.contains(&summary.slug)
                || !summary.slug.to_ascii_lowercase().starts_with(&prefix)
            {
                continue;
            }

            let edit = use_import_edit(source, &summary.slug);
            items.push(CompletionItem {
                label: format!("@{}", summary.slug),
                kind: CompletionKind::RuleSet,
                detail: format!(
                    "Auto-import · {}",
                    rule_set_detail(ctx, &summary, "Rule set")
                ),
                insert_text: summary.slug,
                replace_span,
                additional_edits: vec![edit],
            });
        }

        if allow_bundles {
            for summary in ctx.resolver.known_bundles() {
                if imported_slugs.contains(&summary.slug)
                    || imported_names.contains(&summary.slug)
                    || !summary.slug.to_ascii_lowercase().starts_with(&prefix)
                {
                    continue;
                }

                let edit = use_import_edit(source, &summary.slug);
                items.push(CompletionItem {
                    label: format!("@{}", summary.slug),
                    kind: CompletionKind::RuleSet,
                    detail: format!(
                        "Auto-import · {}",
                        bundle_detail(ctx, &summary, "Routing bundle")
                    ),
                    insert_text: summary.slug,
                    replace_span,
                    additional_edits: vec![edit],
                });
            }
        }

        return items;
    }

    // Complete matcher kind (and top-level `*` catch-all).
    let prefix_lower = fragment.to_ascii_lowercase();
    let has_colon_ahead = after.starts_with(':');
    let replace_span = Span::new(frag_start as u32, cursor as u32);
    let at_rule_start = before[..frag_rel].trim().is_empty();

    let mut items: Vec<CompletionItem> = MatcherKind::DESCRIPTORS
        .iter()
        .filter(|desc| desc.kind != MatcherKind::RuleSet)
        .filter(|desc| desc.kind.dsl_name().starts_with(&prefix_lower))
        .map(|desc| {
            let name = desc.kind.dsl_name();
            let insert_text = if has_colon_ahead {
                name.to_owned()
            } else {
                format!("{name}:")
            };

            CompletionItem {
                label: name.to_owned(),
                kind: CompletionKind::Matcher,
                detail: desc.label.to_owned(),
                insert_text,
                replace_span,
                additional_edits: Vec::new(),
            }
        })
        .collect();

    if at_rule_start && (prefix_lower.is_empty() || "*".starts_with(&prefix_lower)) {
        let has_arrow_ahead = after.trim_start().starts_with("=>");
        items.push(CompletionItem {
            label: "*".to_owned(),
            kind: CompletionKind::Matcher,
            detail: "Catch-all fallback (matches remaining traffic)".to_owned(),
            insert_text: if has_arrow_ahead {
                "*".to_owned()
            } else {
                "* => ".to_owned()
            },
            replace_span,
            additional_edits: Vec::new(),
        });
    }

    items
}

fn collect_use_decls(source: &str) -> Vec<UseDecl> {
    let (cst, _) = Parser::new(CstBackend)
        .recovering()
        .parse(source)
        .into_parts();
    let Some(root) = cst.root() else {
        return Vec::new();
    };
    let Some(doc) = DocumentNode::cast(root) else {
        return Vec::new();
    };

    let mut decls = Vec::new();

    for item in doc.items() {
        if let Some(use_node) = item.use_decl()
            && let Some(spans) = use_node.spans()
        {
            let mut errs = Vec::new();
            if let Some(decl) = lower_use(source, &spans, &mut errs) {
                decls.push(decl);
            }
        }
    }

    decls
}

fn in_comment_or_string(line_prefix: &str) -> bool {
    let mut in_string = false;
    let mut escaped = false;

    for ch in line_prefix.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
        } else if ch == '"' {
            in_string = true;
        } else if ch == '#' {
            return true;
        }
    }

    in_string
}

fn rfind_arrow_outside_quotes(line_prefix: &str) -> Option<usize> {
    let bytes = line_prefix.as_bytes();
    let mut in_string = false;
    let mut escaped = false;
    let mut found = None;
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];

        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
        } else if b == b'"' {
            in_string = true;
        } else if b == b'=' && bytes.get(i + 1) == Some(&b'>') {
            found = Some(i);
            i += 2;
            continue;
        }

        i += 1;
    }

    found
}

fn option_completions(kind: MatcherKind, opt_prefix: &str, cursor: usize) -> Vec<CompletionItem> {
    let allowed = kind.allowed_options();
    if allowed.is_empty() {
        return Vec::new();
    }

    let prefix_lower = opt_prefix.to_ascii_lowercase();
    let replace_start = cursor - opt_prefix.len();
    let replace_span = Span::new(replace_start as u32, cursor as u32);

    allowed
        .iter()
        .filter(|opt| opt.dsl_name().starts_with(&prefix_lower))
        .map(|opt| {
            let desc = opt.descriptor();
            CompletionItem {
                label: opt.dsl_name().to_owned(),
                kind: CompletionKind::Option,
                detail: desc.description.to_owned(),
                insert_text: opt.dsl_name().to_owned(),
                replace_span,
                additional_edits: Vec::new(),
            }
        })
        .collect()
}

fn rule_set_detail(ctx: &IdeContext<'_>, summary: &ModuleSummary, fallback: &str) -> String {
    if let Some(view) = ctx.resolver.rule_set_metadata(&summary.slug) {
        let title = if view.spec.name.is_empty() || view.spec.name == view.spec.slug {
            fallback
        } else {
            view.spec.name.as_str()
        };

        return if view.status.compacted_count > 0 {
            format!("{title} · {}", format_count(view.status.compacted_count))
        } else {
            title.to_owned()
        };
    }

    let title = if summary.name.is_empty() || summary.name == summary.slug {
        fallback
    } else {
        summary.name.as_str()
    };

    match summary.entry_count {
        Some(count) if count > 0 => format!("{title} · {}", format_count(count)),
        _ => title.to_owned(),
    }
}

fn bundle_detail(ctx: &IdeContext<'_>, summary: &ModuleSummary, fallback: &str) -> String {
    if let Some(bundle) = ctx.resolver.bundle_metadata(&summary.slug) {
        return if bundle.name.is_empty() || bundle.name == bundle.slug {
            fallback.to_owned()
        } else {
            bundle.name.clone()
        };
    }

    if summary.name.is_empty() || summary.name == summary.slug {
        fallback.to_owned()
    } else {
        summary.name.clone()
    }
}

fn clamp_boundary(source: &str, byte_offset: usize) -> usize {
    let mut idx = byte_offset.min(source.len());

    while idx > 0 && !source.is_char_boundary(idx) {
        idx -= 1;
    }

    idx
}
