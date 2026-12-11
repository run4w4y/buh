mod grammar;
mod prepare;
mod state;

use std::borrow::Cow;

use dsl_lexer::DEFAULT_MAX_TOKENS;

use crate::{Construction, ParseError, ParseReport, SyntaxDiagnostic, SyntaxDiagnosticKind};

/// Admission limits enforced during lexing and parsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrontendLimits {
    pub max_tokens: usize,
}

impl Default for FrontendLimits {
    fn default() -> Self {
        Self {
            max_tokens: DEFAULT_MAX_TOKENS,
        }
    }
}

/// Fast strict parsing with zero recovery or diagnostic allocation.
pub(crate) fn strict<'src, B: Construction<'src> + 'src>(
    source: Cow<'src, str>,
    limits: FrontendLimits,
) -> Result<B::Output, ParseError> {
    let (prepared, retained) = prepare::prepare::<B::Tokens, bool>(&source, limits)?;

    if prepared.errors {
        return Err(ParseError::InvalidSyntax);
    }

    let mut state = state::State::new(B::new(source));

    for chunk in &prepared.chunks {
        let ok = grammar::parse_statement_strict(
            &prepared.tokens[chunk.tokens.clone()],
            chunk.span,
            &mut state,
        );

        if !ok {
            return Err(ParseError::InvalidSyntax);
        }
    }

    Ok(state.backend.finish(retained, true))
}

/// Recovering parsing: always returns a syntax product alongside bounded diagnostics.
pub(crate) fn recovering<'src, B: Construction<'src> + 'src>(
    source: Cow<'src, str>,
    limits: FrontendLimits,
    max_diagnostics: usize,
) -> ParseReport<B::Output> {
    let (prepared, retained) =
        match prepare::prepare::<B::Tokens, Vec<SyntaxDiagnostic>>(&source, limits) {
            Ok(prepared) => prepared,
            Err(error) => {
                let diag = SyntaxDiagnostic {
                    span: error.span(),
                    kind: SyntaxDiagnosticKind::Limit(error),
                    secondary: None,
                };
                let syntax = B::rejected(source);

                return ParseReport::new(syntax, vec![diag], max_diagnostics);
            }
        };

    let mut diagnostics = prepared.errors;
    let mut state = state::State::new(B::new(source));
    let mut had_error = !diagnostics.is_empty();

    for chunk in &prepared.chunks {
        let line_errors = grammar::parse_statement_detailed(
            &prepared.tokens[chunk.tokens.clone()],
            chunk.span,
            chunk.has_lex_error,
            &mut state,
        );

        if chunk.has_lex_error || !line_errors.is_empty() {
            had_error = true;

            for diag in line_errors {
                if diagnostics.len() < max_diagnostics {
                    diagnostics.push(diag);
                }
            }
        }
    }

    diagnostics.sort_by_key(|d| (d.span.start, d.span.end));

    if diagnostics.len() > max_diagnostics {
        diagnostics.truncate(max_diagnostics);
    }

    let output = state.backend.finish(retained, !had_error);

    ParseReport::new(output, diagnostics, max_diagnostics)
}
