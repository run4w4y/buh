//! Indentation- and parenthesis-aware top-level item boundary tracking shared
//! by `dsl-parser` (statement chunking) and `dsl-cst` (lossless CST & incremental updates).

use crate::{Scanner, Span, Token, TokenKind};

/// Summary of a single source line's tokens used to decide whether it continues
/// the preceding multi-line statement.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LineSummary {
    pub indent: usize,
    seen_non_ws: bool,
    pub has_code: bool,
    pub has_comment: bool,
    pub first_code: Option<TokenKind>,
    open_remaining: usize,
    close_before_open: usize,
    has_arrow: bool,
    has_atom: bool,
    action_after_arrow: bool,
}

impl LineSummary {
    pub fn observe(&mut self, source: &str, token: Token) {
        match token.kind {
            TokenKind::Newline => {}
            TokenKind::Whitespace => {
                if !self.seen_non_ws {
                    self.indent += indent_width(&source[token.span.range()]);
                }
            }
            TokenKind::Comment => {
                self.seen_non_ws = true;
                self.has_comment = true;
            }
            kind => {
                self.seen_non_ws = true;
                self.has_code = true;
                self.first_code.get_or_insert(kind);

                match kind {
                    TokenKind::LParen => self.open_remaining += 1,
                    TokenKind::RParen => {
                        if self.open_remaining > 0 {
                            self.open_remaining -= 1;
                        } else {
                            self.close_before_open += 1;
                        }
                    }
                    TokenKind::Arrow => self.has_arrow = true,
                    TokenKind::Atom => {
                        self.has_atom = true;

                        if self.has_arrow {
                            self.action_after_arrow = true;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

/// Classification of how a source line relates to the preceding top-level item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineDecision {
    /// Line continues the active multi-line statement.
    Continue,
    /// Preceding active statement (if any) ended; this line starts a new statement.
    StartStatement,
    /// Preceding active statement (if any) ended; this line is a standalone blank or comment item.
    StandaloneTrivia,
}

/// Stateful line-continuation classifier for top-level DSL items.
#[derive(Debug, Clone, Copy, Default)]
pub struct ItemTracker {
    active: bool,
    base_indent: usize,
    paren_depth: usize,
    seen_arrow: bool,
    completed_action: bool,
}

impl ItemTracker {
    pub fn feed_line(&mut self, line: LineSummary) -> LineDecision {
        if !line.has_code {
            if !line.has_comment {
                self.reset();
                return LineDecision::StandaloneTrivia;
            }

            if self.active && !self.completed_action && line.indent > self.base_indent {
                return LineDecision::Continue;
            }

            self.reset();
            return LineDecision::StandaloneTrivia;
        }

        let continues = self.active
            && !self.completed_action
            && (line.indent > self.base_indent
                || (self.paren_depth > 0
                    && !self.seen_arrow
                    && line.first_code == Some(TokenKind::RParen)));

        if continues {
            self.apply_code(line);
            LineDecision::Continue
        } else {
            self.active = true;
            self.base_indent = line.indent;
            self.paren_depth = 0;
            self.seen_arrow = false;
            self.completed_action = false;
            self.apply_code(line);
            LineDecision::StartStatement
        }
    }

    fn apply_code(&mut self, line: LineSummary) {
        self.paren_depth =
            self.paren_depth.saturating_sub(line.close_before_open) + line.open_remaining;

        if self.seen_arrow {
            if line.has_atom {
                self.completed_action = true;
            }
        } else if line.has_arrow {
            self.seen_arrow = true;

            if line.action_after_arrow {
                self.completed_action = true;
            }
        }
    }

    fn reset(&mut self) {
        self.active = false;
        self.base_indent = 0;
        self.paren_depth = 0;
        self.seen_arrow = false;
        self.completed_action = false;
    }
}

/// Partitions `source` into contiguous top-level item byte spans (each covering a
/// single- or multi-line statement, standalone comment, or blank line, including
/// its trailing newline).
pub fn split_item_ranges(source: &str) -> Vec<Span> {
    if source.is_empty() {
        return Vec::new();
    }

    let tokens = Scanner::new(source).map(|(token, _)| token);

    split_item_ranges_iter(source, tokens)
}

/// Partitions an already-lexed lossless token stream into contiguous top-level
/// item byte spans matching [`split_item_ranges`].
pub fn split_item_ranges_from_tokens(source: &str, tokens: &[Token]) -> Vec<Span> {
    if tokens.is_empty() {
        return Vec::new();
    }

    split_item_ranges_iter(source, tokens.iter().copied())
}

fn split_item_ranges_iter(source: &str, tokens: impl Iterator<Item = Token>) -> Vec<Span> {
    let mut out = Vec::new();
    let mut tracker = ItemTracker::default();
    let mut active_item: Option<Span> = None;

    let mut line_start: Option<u32> = None;
    let mut line_end = 0u32;
    let mut summary = LineSummary::default();

    for token in tokens {
        line_start.get_or_insert(token.span.start);
        line_end = token.span.end;
        summary.observe(source, token);

        if token.kind == TokenKind::Newline {
            let line_span = Span::new(line_start.take().unwrap_or(token.span.start), line_end);
            commit_line(&mut tracker, summary, line_span, &mut active_item, &mut out);
            summary = LineSummary::default();
        }
    }

    if let Some(start) = line_start {
        let line_span = Span::new(start, line_end);
        commit_line(&mut tracker, summary, line_span, &mut active_item, &mut out);
    }

    if let Some(item) = active_item {
        out.push(item);
    }

    out
}

fn commit_line(
    tracker: &mut ItemTracker,
    summary: LineSummary,
    line_span: Span,
    active_item: &mut Option<Span>,
    out: &mut Vec<Span>,
) {
    match tracker.feed_line(summary) {
        LineDecision::Continue => {
            if let Some(item) = active_item {
                item.end = line_span.end;
            }
        }
        LineDecision::StartStatement => {
            if let Some(prev) = active_item.replace(line_span) {
                out.push(prev);
            }
        }
        LineDecision::StandaloneTrivia => {
            if let Some(prev) = active_item.take() {
                out.push(prev);
            }

            out.push(line_span);
        }
    }
}

fn indent_width(ws: &str) -> usize {
    ws.bytes().fold(0usize, |acc, byte| match byte {
        b' ' => acc + 1,
        b'\t' => acc + 4,
        _ => acc,
    })
}
