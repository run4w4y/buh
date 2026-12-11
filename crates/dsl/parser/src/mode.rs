//! Static dispatch over strict and recovering parse modes.

use std::borrow::Cow;

use crate::{
    Backend, Construction, DEFAULT_MAX_DIAGNOSTICS, FrontendLimits, ParseError, ParseReport, parse,
};

/// Reject invalid syntax without recovery or diagnostic collection.
#[derive(Debug, Clone, Copy, Default)]
pub struct Strict;

/// Statement- and expression-level recovery returning a syntax product alongside diagnostics.
#[derive(Debug, Clone, Copy)]
pub struct Recovering {
    pub(crate) max_diagnostics: usize,
}

impl Default for Recovering {
    fn default() -> Self {
        Self {
            max_diagnostics: DEFAULT_MAX_DIAGNOSTICS,
        }
    }
}

#[doc(hidden)]
pub trait ParseMode {
    type Output<T>;

    fn run<'src, C: Construction<'src> + 'src>(
        &self,
        source: Cow<'src, str>,
        limits: FrontendLimits,
    ) -> Self::Output<C::Output>;
}

impl ParseMode for Strict {
    type Output<T> = Result<T, ParseError>;

    fn run<'src, C: Construction<'src> + 'src>(
        &self,
        source: Cow<'src, str>,
        limits: FrontendLimits,
    ) -> Self::Output<C::Output> {
        parse::strict::<C>(source, limits)
    }
}

impl ParseMode for Recovering {
    type Output<T> = ParseReport<T>;

    fn run<'src, C: Construction<'src> + 'src>(
        &self,
        source: Cow<'src, str>,
        limits: FrontendLimits,
    ) -> Self::Output<C::Output> {
        parse::recovering::<C>(source, limits, self.max_diagnostics)
    }
}

/// Reusable backend and admission configuration.
#[derive(Debug, Clone)]
#[must_use]
pub struct Parser<B, M = Strict> {
    backend: B,
    limits: FrontendLimits,
    mode: M,
}

impl<B: Backend> Parser<B> {
    pub fn new(backend: B) -> Self {
        Self {
            backend,
            limits: FrontendLimits::default(),
            mode: Strict,
        }
    }

    pub fn recovering(self) -> Parser<B, Recovering> {
        Parser {
            backend: self.backend,
            limits: self.limits,
            mode: Recovering::default(),
        }
    }
}

impl<B, M> Parser<B, M> {
    pub fn with_limits(mut self, limits: FrontendLimits) -> Self {
        self.limits = limits;
        self
    }
}

impl<B> Parser<B, Recovering> {
    pub fn with_max_diagnostics(mut self, max_diagnostics: usize) -> Self {
        self.mode.max_diagnostics = max_diagnostics;
        self
    }
}

impl<B: Backend, M: ParseMode> Parser<B, M> {
    pub fn parse<'src>(&self, source: impl Into<Cow<'src, str>>) -> M::Output<B::Output<'src>> {
        self.backend.run(source.into(), self.limits, &self.mode)
    }
}
