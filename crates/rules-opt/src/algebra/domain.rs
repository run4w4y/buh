//! Exact domain-matching algebra: structural reductions, closed-form reversed-label
//! exclusion tries, and general regular-language synthesis via `regexsolver`.

use std::collections::BTreeMap;
use std::slice;
#[cfg(target_arch = "wasm32")]
use std::time::Duration;

use domain::RuleMatcher;
use regex::Regex;
use regex_syntax::hir::{Hir, HirKind, Look};
use regexsolver::Term;
use regexsolver::error::EngineError;
use regexsolver::execution_profile::{ExecutionProfile, ExecutionProfileBuilder};

use super::Simplified;

/// Resource limits controlling regular-language synthesis and overlap checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DomainSolverLimits {
    pub(crate) max_dfa_states: usize,
    pub(crate) max_regex_len: usize,
    pub(crate) solver_timeout_ms: u64,
}

impl Default for DomainSolverLimits {
    fn default() -> Self {
        Self {
            max_dfa_states: 256,
            max_regex_len: 2048,
            solver_timeout_ms: 100,
        }
    }
}

/// Failure modes when attempting exact domain regex synthesis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DomainSynthError {
    BudgetExceeded(String),
    Unsupported(String),
}

pub(crate) fn is_domain_matcher(matcher: &RuleMatcher) -> bool {
    matches!(
        matcher,
        RuleMatcher::Domain(_)
            | RuleMatcher::DomainSuffix(_)
            | RuleMatcher::DomainKeyword(_)
            | RuleMatcher::DomainRegex(_)
    )
}

pub(crate) fn norm_domain(raw: &str) -> String {
    raw.trim().trim_matches('.').to_ascii_lowercase()
}

/// Returns `true` iff `candidate` equals `suffix` or is a dot-delimited subdomain of `suffix`.
pub(crate) fn is_domain_suffix_of(candidate: &str, suffix: &str) -> bool {
    if suffix.is_empty() || candidate.is_empty() {
        return false;
    }

    candidate == suffix
        || (candidate.len() > suffix.len()
            && candidate.ends_with(suffix)
            && candidate.as_bytes()[candidate.len() - suffix.len() - 1] == b'.')
}

/// Evaluates whether an exact hostname `domain` matches a domain leaf matcher.
pub(crate) fn domain_matches_leaf(domain: &str, matcher: &RuleMatcher) -> Option<bool> {
    let host = norm_domain(domain);

    match matcher {
        RuleMatcher::Domain(expected) => Some(host == norm_domain(expected)),
        RuleMatcher::DomainSuffix(suffix) => Some(is_domain_suffix_of(&host, &norm_domain(suffix))),
        RuleMatcher::DomainKeyword(keyword) => {
            let needle = keyword.trim().to_ascii_lowercase();
            Some(!needle.is_empty() && host.contains(&needle))
        }
        RuleMatcher::DomainRegex(pattern) => Regex::new(pattern).ok().map(|re| re.is_match(&host)),
        _ => None,
    }
}

/// Fast deterministic structural check for whether two domain leaves can match a common hostname.
/// Returns `None` when a `DomainRegex` requires automaton analysis.
pub(crate) fn structural_domain_overlap(a: &RuleMatcher, b: &RuleMatcher) -> Option<bool> {
    match (a, b) {
        (RuleMatcher::Domain(d), other) | (other, RuleMatcher::Domain(d)) => {
            domain_matches_leaf(d, other)
        }
        (RuleMatcher::DomainSuffix(s1), RuleMatcher::DomainSuffix(s2)) => {
            let n1 = norm_domain(s1);
            let n2 = norm_domain(s2);
            Some(is_domain_suffix_of(&n1, &n2) || is_domain_suffix_of(&n2, &n1))
        }
        // Any keyword can appear in an arbitrary subdomain label of any suffix,
        // and any two keywords can appear in a domain containing both.
        (RuleMatcher::DomainSuffix(_), RuleMatcher::DomainKeyword(_))
        | (RuleMatcher::DomainKeyword(_), RuleMatcher::DomainSuffix(_))
        | (RuleMatcher::DomainKeyword(_), RuleMatcher::DomainKeyword(_)) => Some(true),
        _ => None,
    }
}

/// Returns `true` if `a` and `b` can both match at least one common hostname.
/// Conservatively returns `true` if automaton analysis hits a budget or unsupported feature.
pub(crate) fn domains_overlap(
    a: &RuleMatcher,
    b: &RuleMatcher,
    limits: DomainSolverLimits,
) -> bool {
    if let Some(exact) = structural_domain_overlap(a, b) {
        return exact;
    }

    let profile = build_execution_profile(limits);

    profile
        .run(|| -> Result<bool, DomainSynthError> {
            let has_regex = matches!(a, RuleMatcher::DomainRegex(_))
                || matches!(b, RuleMatcher::DomainRegex(_));
            let universe = hostname_universe_term()?;
            let ta = leaf_to_term(a, has_regex, &universe)?;
            let tb = leaf_to_term(b, has_regex, &universe)?;
            let inter = ta.intersection([&tb]).map_err(map_engine_err)?;
            let empty = inter.is_empty().map_err(map_engine_err)?;
            Ok(!empty)
        })
        .unwrap_or(true)
}

/// Returns `true` if `pattern` matches every valid non-empty DNS hostname.
pub(crate) fn is_catch_all_regex(pattern: &str) -> bool {
    let trimmed = pattern.trim();

    if matches!(trimmed, ".*" | "^.*$" | ".+" | "^.+$") {
        return true;
    }

    if trimmed.is_empty() {
        return true;
    }

    let limits = DomainSolverLimits {
        max_dfa_states: 128,
        max_regex_len: 2048,
        solver_timeout_ms: 50,
    };
    let profile = build_execution_profile(limits);

    profile
        .run(|| -> Result<bool, DomainSynthError> {
            let dns_universe =
                Term::from_pattern(r"[a-z0-9]([a-z0-9.-]*[a-z0-9])?").map_err(map_engine_err)?;
            let universe = hostname_universe_term()?;
            let term = leaf_to_term(
                &RuleMatcher::DomainRegex(trimmed.to_owned()),
                true,
                &universe,
            )?;
            dns_universe.subset(&term).map_err(map_engine_err)
        })
        .unwrap_or(false)
}

/// Reduces a domain-guarded conjunction (`positives` non-empty, `negatives` optional)
/// to its simplest exact domain matcher (exact `Domain`, `DomainSuffix`, or pure RE2 `DomainRegex`).
///
/// Soundness invariant: `positives` must be non-empty so every matching request must carry
/// a hostname (pure unbounded `!domain:...` must never be lowered to a `DomainRegex`).
pub(crate) fn reduce_guarded_domain_conjunction(
    positives: &[RuleMatcher],
    negatives: &[RuleMatcher],
    limits: DomainSolverLimits,
) -> Result<Simplified, DomainSynthError> {
    if positives.is_empty() {
        return Err(DomainSynthError::Unsupported(
            "unbounded domain negation cannot be synthesized as a domain regex".to_owned(),
        ));
    }

    // 1. If any exact `Domain(d)` is positive, evaluate every other literal at compile time.
    if let Some(exact_domain) = positives.iter().find_map(|m| match m {
        RuleMatcher::Domain(d) => Some(norm_domain(d)),
        _ => None,
    }) {
        for pos in positives {
            if domain_matches_leaf(&exact_domain, pos) == Some(false) {
                return Ok(Simplified::False);
            }
        }

        for neg in negatives {
            if domain_matches_leaf(&exact_domain, neg) == Some(true) {
                return Ok(Simplified::False);
            }
        }

        return Ok(Simplified::Expr(RuleMatcher::Domain(exact_domain)));
    }

    // 2. Intersect all positive `DomainSuffix`es into a single tightest suffix.
    let mut base_suffix: Option<String> = None;
    let mut other_positives: Vec<RuleMatcher> = Vec::new();

    for pos in positives {
        match pos {
            RuleMatcher::DomainSuffix(raw) => {
                let s = norm_domain(raw);

                match &base_suffix {
                    None => base_suffix = Some(s),
                    Some(prev) if is_domain_suffix_of(&s, prev) => base_suffix = Some(s),
                    Some(prev) if is_domain_suffix_of(prev, &s) => {}
                    Some(_) => return Ok(Simplified::False),
                }
            }
            RuleMatcher::DomainKeyword(raw) => {
                let kw = raw.trim().to_ascii_lowercase();
                if !other_positives.iter().any(
                    |existing| matches!(existing, RuleMatcher::DomainKeyword(k) if k.eq_ignore_ascii_case(&kw)),
                ) {
                    other_positives.push(RuleMatcher::DomainKeyword(kw));
                }
            }
            RuleMatcher::DomainRegex(raw) => {
                if !other_positives
                    .iter()
                    .any(|existing| matches!(existing, RuleMatcher::DomainRegex(r) if r == raw))
                {
                    other_positives.push(RuleMatcher::DomainRegex(raw.clone()));
                }
            }
            _ => {
                return Err(DomainSynthError::Unsupported(
                    "non-domain matcher inside domain reduction".to_owned(),
                ));
            }
        }
    }

    // Drop positive keywords already guaranteed by `base_suffix`.
    if let Some(ref base) = base_suffix {
        other_positives.retain(|m| match m {
            RuleMatcher::DomainKeyword(kw) => !base.contains(kw.as_str()),
            _ => true,
        });
    }

    // 3. Filter negatives against `base_suffix` when known.
    let mut relevant_negatives: Vec<RuleMatcher> = Vec::new();

    for neg in negatives {
        match (base_suffix.as_deref(), neg) {
            (Some(base), RuleMatcher::Domain(d)) => {
                let nd = norm_domain(d);
                if is_domain_suffix_of(&nd, base) {
                    relevant_negatives.push(RuleMatcher::Domain(nd));
                }
            }
            (Some(base), RuleMatcher::DomainSuffix(s)) => {
                let ns = norm_domain(s);

                if is_domain_suffix_of(base, &ns) {
                    return Ok(Simplified::False);
                }

                if is_domain_suffix_of(&ns, base) {
                    relevant_negatives.push(RuleMatcher::DomainSuffix(ns));
                }
            }
            (Some(base), RuleMatcher::DomainKeyword(k)) => {
                let nk = k.trim().to_ascii_lowercase();

                if !nk.is_empty() && base.contains(&nk) {
                    return Ok(Simplified::False);
                }

                relevant_negatives.push(RuleMatcher::DomainKeyword(nk));
            }
            (_, other) => relevant_negatives.push(other.clone()),
        }
    }

    // 4. Trivial single-leaf results without any regex synthesis.
    if relevant_negatives.is_empty() {
        match (&base_suffix, other_positives.as_slice()) {
            (Some(base), []) => {
                return Ok(Simplified::Expr(RuleMatcher::DomainSuffix(base.clone())));
            }
            (None, [single]) => return Ok(Simplified::Expr(single.clone())),
            _ => {}
        }
    }

    // 5. Fast path: `DomainSuffix(base)` minus exact domains and/or sub-suffixes via
    //    closed-form reversed-label exclusion trie (linear size, clean RE2).
    if let Some(ref base) = base_suffix
        && other_positives.is_empty()
        && relevant_negatives
            .iter()
            .all(|m| matches!(m, RuleMatcher::Domain(_) | RuleMatcher::DomainSuffix(_)))
    {
        let mut excluded_exact = Vec::new();
        let mut excluded_suffixes = Vec::new();

        for neg in &relevant_negatives {
            match neg {
                RuleMatcher::Domain(d) => excluded_exact.push(d.clone()),
                RuleMatcher::DomainSuffix(s) => excluded_suffixes.push(s.clone()),
                _ => {}
            }
        }

        return suffix_exclusion_regex(
            base,
            &excluded_exact,
            &excluded_suffixes,
            limits.max_regex_len,
        );
    }

    // 6. General path: exact regular-language algebra via `regexsolver`.
    let mut final_positives = Vec::with_capacity(other_positives.len() + 1);
    if let Some(base) = base_suffix {
        final_positives.push(RuleMatcher::DomainSuffix(base));
    }
    final_positives.extend(other_positives);

    solve_domain_with_regexsolver(&final_positives, &relevant_negatives, limits)
}

/// Subtracts `excluded` domain matchers from a single positive domain matcher.
pub(crate) fn subtract_domain_matchers(
    base: &RuleMatcher,
    excluded: &[RuleMatcher],
    limits: DomainSolverLimits,
) -> Result<Simplified, DomainSynthError> {
    reduce_guarded_domain_conjunction(slice::from_ref(base), excluded, limits)
}

// ---------------------------------------------------------------------------
// Fast path: closed-form reversed-label exclusion trie -> pure RE2
// ---------------------------------------------------------------------------

#[derive(Default)]
struct LabelNode {
    exclude_self: bool,
    exclude_subtree: bool,
    children: BTreeMap<String, LabelNode>,
}

impl LabelNode {
    fn insert(&mut self, labels: &[&str], whole_subtree: bool) {
        if self.exclude_subtree {
            return;
        }

        let Some((&first, rest)) = labels.split_first() else {
            if whole_subtree {
                self.exclude_self = true;
                self.exclude_subtree = true;
                self.children.clear();
            } else {
                self.exclude_self = true;
            }
            return;
        };

        self.children
            .entry(first.to_owned())
            .or_default()
            .insert(rest, whole_subtree);
    }
}

fn suffix_exclusion_regex(
    base: &str,
    excluded_exact: &[String],
    excluded_suffixes: &[String],
    max_regex_len: usize,
) -> Result<Simplified, DomainSynthError> {
    let mut root = LabelNode::default();

    for suffix in excluded_suffixes {
        let Some(rel) = relative_reversed_labels(suffix, base) else {
            continue;
        };
        let refs: Vec<&str> = rel.iter().map(String::as_str).collect();
        root.insert(&refs, true);
    }

    for exact in excluded_exact {
        let Some(rel) = relative_reversed_labels(exact, base) else {
            continue;
        };
        let refs: Vec<&str> = rel.iter().map(String::as_str).collect();
        root.insert(&refs, false);
    }

    let Some(prefix) = emit_label_node(&root) else {
        return Ok(Simplified::False);
    };

    let escaped_base = regex::escape(base);
    let pattern = format!("(?i)^{prefix}{escaped_base}$");

    if pattern.len() > max_regex_len {
        return Err(DomainSynthError::BudgetExceeded(format!(
            "synthesized domain regex exceeded limit ({} > {max_regex_len} bytes)",
            pattern.len()
        )));
    }

    Ok(Simplified::Expr(RuleMatcher::DomainRegex(pattern)))
}

fn relative_reversed_labels(domain: &str, base: &str) -> Option<Vec<String>> {
    if domain == base {
        return Some(Vec::new());
    }

    let prefix = domain.strip_suffix(base)?.strip_suffix('.')?;
    let labels: Vec<String> = prefix
        .rsplit('.')
        .filter(|label| !label.is_empty())
        .map(str::to_owned)
        .collect();

    Some(labels)
}

fn emit_label_node(node: &LabelNode) -> Option<String> {
    if node.exclude_subtree {
        return None;
    }

    let allow_empty = !node.exclude_self;

    if node.children.is_empty() {
        return Some(if allow_empty {
            r"(?:.+\.)?".to_owned()
        } else {
            r".+\.".to_owned()
        });
    }

    let mut branches = Vec::new();
    let child_keys: Vec<&str> = node.children.keys().map(String::as_str).collect();
    let other_label = complement_label_set(&child_keys);

    branches.push(format!(r"(?:.+\.)?{other_label}\."));

    for (label, child) in &node.children {
        if let Some(child_prefix) = emit_label_node(child) {
            branches.push(format!(r"{child_prefix}{}\.", regex::escape(label)));
        }
    }

    if branches.is_empty() {
        return allow_empty.then(String::new);
    }

    let body = if branches.len() == 1 && !allow_empty {
        branches.pop().unwrap()
    } else {
        format!("(?:{})", branches.join("|"))
    };

    if allow_empty {
        Some(format!("{body}?"))
    } else {
        Some(body)
    }
}

#[derive(Default)]
struct CharNode {
    is_end: bool,
    edges: BTreeMap<char, CharNode>,
}

impl CharNode {
    fn insert(&mut self, word: &str) {
        let mut cursor = self;

        for ch in word.chars() {
            cursor = cursor.edges.entry(ch).or_default();
        }

        cursor.is_end = true;
    }
}

/// Emits a pure RE2 pattern matching any single non-empty DNS label (`[^.]+`)
/// that is NOT equal to any string in `excluded`.
fn complement_label_set(excluded: &[&str]) -> String {
    let mut root = CharNode::default();

    for &word in excluded {
        if !word.is_empty() {
            root.insert(word);
        }
    }

    emit_char_node(&root, true)
}

fn emit_char_node(node: &CharNode, is_root: bool) -> String {
    let mut branches = Vec::new();

    // Any char other than `.` and the explicit edge chars, followed by arbitrary label chars.
    let mut neg_class = String::from("[^.");
    for &ch in node.edges.keys() {
        push_char_class_escaped(&mut neg_class, ch);
    }
    neg_class.push(']');
    branches.push(format!("{neg_class}[^.]*"));

    for (&ch, child) in &node.edges {
        let escaped = escape_single_char(ch);

        if child.edges.is_empty() {
            // Leaf forbidden word: must continue with at least one more label character.
            branches.push(format!("{escaped}[^.]+"));
        } else {
            let tail = emit_char_node(child, false);
            branches.push(format!("{escaped}{tail}"));
        }
    }

    let combined = if branches.len() == 1 {
        branches.pop().unwrap()
    } else {
        format!("(?:{})", branches.join("|"))
    };

    if !is_root && !node.is_end {
        format!("{combined}?")
    } else {
        combined
    }
}

fn push_char_class_escaped(buf: &mut String, ch: char) {
    if matches!(ch, '\\' | '-' | ']' | '[' | '^') {
        buf.push('\\');
    }
    buf.push(ch);
}

fn escape_single_char(ch: char) -> String {
    let mut tmp = [0u8; 4];
    regex::escape(ch.encode_utf8(&mut tmp))
}

// ---------------------------------------------------------------------------
// General path: `regexsolver` finite-automaton boolean algebra -> pure RE2
// ---------------------------------------------------------------------------

fn build_execution_profile(limits: DomainSolverLimits) -> ExecutionProfile {
    let builder = ExecutionProfileBuilder::new()
        .max_number_of_states(limits.max_dfa_states)
        .execution_timeout(limits.solver_timeout_ms);

    #[cfg(target_arch = "wasm32")]
    let builder = builder.clock(wasm_clock);

    builder.build()
}

#[cfg(target_arch = "wasm32")]
fn wasm_clock() -> Duration {
    thread_local! {
        static ORIGIN: web_time::Instant = web_time::Instant::now();
    }

    ORIGIN.with(|origin| origin.elapsed())
}

fn hostname_universe_term() -> Result<Term, DomainSynthError> {
    Term::from_pattern(r"[^\n]+").map_err(map_engine_err)
}

fn map_engine_err(err: EngineError) -> DomainSynthError {
    match err {
        EngineError::AutomatonHasTooManyStates | EngineError::OperationTimeOutError => {
            DomainSynthError::BudgetExceeded(err.to_string())
        }
        other => DomainSynthError::Unsupported(other.to_string()),
    }
}

fn solve_domain_with_regexsolver(
    positives: &[RuleMatcher],
    negatives: &[RuleMatcher],
    limits: DomainSolverLimits,
) -> Result<Simplified, DomainSynthError> {
    let has_regex = positives
        .iter()
        .chain(negatives.iter())
        .any(|m| matches!(m, RuleMatcher::DomainRegex(_)));
    let profile = build_execution_profile(limits);

    profile.run(|| {
        let universe = hostname_universe_term()?;
        let mut acc = leaf_to_term(&positives[0], has_regex, &universe)?;

        for pos in &positives[1..] {
            let term = leaf_to_term(pos, has_regex, &universe)?;
            acc = acc.intersection([&term]).map_err(map_engine_err)?;
            if acc.is_empty().map_err(map_engine_err)? {
                return Ok(Simplified::False);
            }
        }

        for neg in negatives {
            let term = leaf_to_term(neg, has_regex, &universe)?;
            acc = acc.difference(&term).map_err(map_engine_err)?;
            if acc.is_empty().map_err(map_engine_err)? {
                return Ok(Simplified::False);
            }
        }

        acc = acc.minimize().map_err(map_engine_err)?;
        let raw_pattern = acc.to_pattern().map_err(map_engine_err)?;

        let wrapped = if has_regex {
            format!("^(?:{raw_pattern})$")
        } else {
            format!("(?i)^(?:{raw_pattern})$")
        };

        if wrapped.len() > limits.max_regex_len {
            return Err(DomainSynthError::BudgetExceeded(format!(
                "synthesized domain regex exceeded limit ({} > {} bytes)",
                wrapped.len(),
                limits.max_regex_len
            )));
        }

        Regex::new(&wrapped).map_err(|err| {
            DomainSynthError::Unsupported(format!("invalid synthesized regex: {err}"))
        })?;

        Ok(Simplified::Expr(RuleMatcher::DomainRegex(wrapped)))
    })
}

fn leaf_to_term(
    matcher: &RuleMatcher,
    case_sensitive_space: bool,
    universe: &Term,
) -> Result<Term, DomainSynthError> {
    let pattern = match matcher {
        RuleMatcher::Domain(raw) => {
            let d = norm_domain(raw);
            let escaped = regex::escape(&d);
            if case_sensitive_space {
                case_fold_pattern(&escaped)?
            } else {
                escaped
            }
        }
        RuleMatcher::DomainSuffix(raw) => {
            let s = norm_domain(raw);
            let escaped = regex::escape(&s);
            let folded = if case_sensitive_space {
                case_fold_pattern(&escaped)?
            } else {
                escaped
            };
            format!(r"([^\n]+\.)?{folded}")
        }
        RuleMatcher::DomainKeyword(raw) => {
            let k = raw.trim().to_ascii_lowercase();
            let escaped = regex::escape(&k);
            let folded = if case_sensitive_space {
                case_fold_pattern(&escaped)?
            } else {
                escaped
            };
            format!(r"[^\n]*{folded}[^\n]*")
        }
        RuleMatcher::DomainRegex(raw) => normalize_user_regex_for_solver(raw)?,
        _ => {
            return Err(DomainSynthError::Unsupported(
                "non-domain matcher passed to regexsolver".to_owned(),
            ));
        }
    };

    let term = Term::from_pattern(&pattern).map_err(map_engine_err)?;
    term.intersection([universe]).map_err(map_engine_err)
}

fn case_fold_pattern(escaped_lowercase: &str) -> Result<String, DomainSynthError> {
    let hir = regex_syntax::ParserBuilder::new()
        .case_insensitive(true)
        .build()
        .parse(escaped_lowercase)
        .map_err(|err| DomainSynthError::Unsupported(err.to_string()))?;

    Ok(hir.to_string())
}

/// Converts a user RE2/Rust regex (unanchored by default, possibly with inline flags like `(?i)`)
/// into a whole-string, flag-free pattern acceptable by `regexsolver`.
fn normalize_user_regex_for_solver(raw: &str) -> Result<String, DomainSynthError> {
    let hir = regex_syntax::Parser::new()
        .parse(raw)
        .map_err(|err| DomainSynthError::Unsupported(err.to_string()))?;

    normalize_hir_top(&hir)
}

fn normalize_hir_top(hir: &Hir) -> Result<String, DomainSynthError> {
    match hir.kind() {
        HirKind::Alternation(branches) => {
            let parts: Result<Vec<String>, DomainSynthError> =
                branches.iter().map(normalize_hir_branch).collect();
            Ok(format!("({})", parts?.join("|")))
        }
        _ => normalize_hir_branch(hir),
    }
}

fn normalize_hir_branch(hir: &Hir) -> Result<String, DomainSynthError> {
    let mut flat = Vec::new();
    flatten_concat(hir, &mut flat);

    let mut anchored_start = false;
    let mut anchored_end = false;

    while matches!(
        flat.first().map(Hir::kind),
        Some(HirKind::Look(Look::Start | Look::StartLF | Look::StartCRLF))
    ) {
        anchored_start = true;
        flat.remove(0);
    }

    while matches!(
        flat.last().map(Hir::kind),
        Some(HirKind::Look(Look::End | Look::EndLF | Look::EndCRLF))
    ) {
        anchored_end = true;
        flat.pop();
    }

    for node in &flat {
        if hir_contains_look(node) {
            return Err(DomainSynthError::Unsupported(
                "regex contains mid-pattern anchors or word boundaries unsupported by solver"
                    .to_owned(),
            ));
        }
    }

    let body = Hir::concat(flat).to_string();
    let prefix = if anchored_start { "" } else { r"[^\n]*" };
    let suffix = if anchored_end { "" } else { r"[^\n]*" };

    Ok(format!("{prefix}{body}{suffix}"))
}

fn flatten_concat(hir: &Hir, out: &mut Vec<Hir>) {
    match hir.kind() {
        HirKind::Concat(items) => {
            for item in items {
                flatten_concat(item, out);
            }
        }
        HirKind::Capture(cap) => flatten_concat(&cap.sub, out),
        HirKind::Empty => {}
        _ => out.push(hir.clone()),
    }
}

fn hir_contains_look(hir: &Hir) -> bool {
    match hir.kind() {
        HirKind::Look(_) => true,
        HirKind::Empty | HirKind::Literal(_) | HirKind::Class(_) => false,
        HirKind::Repetition(rep) => hir_contains_look(&rep.sub),
        HirKind::Capture(cap) => hir_contains_look(&cap.sub),
        HirKind::Concat(items) | HirKind::Alternation(items) => items.iter().any(hir_contains_look),
    }
}

#[cfg(test)]
mod test {
    use super::*;

    fn eval_domain_direct(
        host: &str,
        positives: &[RuleMatcher],
        negatives: &[RuleMatcher],
    ) -> bool {
        positives
            .iter()
            .all(|m| domain_matches_leaf(host, m) == Some(true))
            && negatives
                .iter()
                .all(|m| domain_matches_leaf(host, m) == Some(false))
    }

    #[test]
    fn label_exclusion_trie_matches_exact_semantics_for_exact_and_suffix_exclusions() {
        let positives = vec![RuleMatcher::DomainSuffix("openai.com".to_owned())];
        let negatives = vec![
            RuleMatcher::Domain("chat.openai.com".to_owned()),
            RuleMatcher::DomainSuffix("internal.api.openai.com".to_owned()),
            RuleMatcher::Domain("openai.com".to_owned()),
        ];

        let Simplified::Expr(RuleMatcher::DomainRegex(pattern)) =
            reduce_guarded_domain_conjunction(
                &positives,
                &negatives,
                DomainSolverLimits::default(),
            )
            .expect("synthesizes clean RE2")
        else {
            panic!("expected DomainRegex");
        };

        let re = Regex::new(&pattern).expect("valid RE2 regex");
        let samples = [
            "openai.com",
            "OPENAI.COM",
            "chat.openai.com",
            "CHAT.OPENAI.COM",
            "v1.chat.openai.com",
            "chats.openai.com",
            "cha.openai.com",
            "c.openai.com",
            "api.openai.com",
            "v2.api.openai.com",
            "internal.api.openai.com",
            "sub.internal.api.openai.com",
            "notinternal.api.openai.com",
            "internal.other.openai.com",
            "notopenai.com",
            "google.com",
        ];

        for host in samples {
            assert_eq!(
                re.is_match(host),
                eval_domain_direct(host, &positives, &negatives),
                "mismatch on `{host}` with pattern `{pattern}`"
            );
        }
    }

    #[test]
    fn label_exclusion_handles_overlapping_prefix_labels() {
        let positives = vec![RuleMatcher::DomainSuffix("example.com".to_owned())];
        let negatives = vec![
            RuleMatcher::DomainSuffix("a.example.com".to_owned()),
            RuleMatcher::DomainSuffix("ab.example.com".to_owned()),
        ];

        let Simplified::Expr(RuleMatcher::DomainRegex(pattern)) =
            reduce_guarded_domain_conjunction(
                &positives,
                &negatives,
                DomainSolverLimits::default(),
            )
            .expect("synthesizes")
        else {
            panic!("expected DomainRegex");
        };

        let re = Regex::new(&pattern).expect("valid regex");
        for host in [
            "example.com",
            "a.example.com",
            "sub.a.example.com",
            "ab.example.com",
            "sub.ab.example.com",
            "abc.example.com",
            "ac.example.com",
            "b.example.com",
        ] {
            assert_eq!(
                re.is_match(host),
                eval_domain_direct(host, &positives, &negatives),
                "mismatch on `{host}` with `{pattern}`"
            );
        }
    }

    #[test]
    fn regexsolver_handles_suffix_and_keyword_and_user_regex_combinations() {
        let positives = vec![
            RuleMatcher::DomainSuffix("openai.com".to_owned()),
            RuleMatcher::DomainKeyword("api".to_owned()),
        ];
        let negatives = vec![RuleMatcher::DomainRegex(r"^dev-".to_owned())];

        let Simplified::Expr(RuleMatcher::DomainRegex(pattern)) =
            reduce_guarded_domain_conjunction(
                &positives,
                &negatives,
                DomainSolverLimits::default(),
            )
            .expect("synthesizes via regexsolver")
        else {
            panic!("expected DomainRegex");
        };

        let re = Regex::new(&pattern).expect("valid RE2");
        for host in [
            "openai.com",
            "api.openai.com",
            "v1.api.openai.com",
            "rapid.openai.com",
            "dev-api.openai.com",
            "prod-api.openai.com",
            "chat.openai.com",
            "api.google.com",
        ] {
            assert_eq!(
                re.is_match(host),
                eval_domain_direct(host, &positives, &negatives),
                "mismatch on `{host}` with `{pattern}`"
            );
        }
    }

    #[test]
    fn detects_non_trivial_catch_all_and_disjoint_regexes() {
        assert!(is_catch_all_regex(".*"));
        assert!(is_catch_all_regex("a|.+"));
        assert!(!is_catch_all_regex(r"\.openai\.com$"));
        assert!(!is_catch_all_regex("^$"));

        assert!(!domains_overlap(
            &RuleMatcher::DomainRegex("^api\\.".to_owned()),
            &RuleMatcher::DomainRegex("^cdn\\.".to_owned()),
            DomainSolverLimits::default(),
        ));
        assert!(domains_overlap(
            &RuleMatcher::DomainSuffix("openai.com".to_owned()),
            &RuleMatcher::DomainRegex("^api\\.".to_owned()),
            DomainSolverLimits::default(),
        ));
    }
}
