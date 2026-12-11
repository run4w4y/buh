use std::marker::PhantomData;

use chumsky::{
    input::{Checkpoint, Cursor, Input},
    inspector::Inspector,
};
use dsl_lexer::{Span, TokenKind};

use crate::Construction;

#[derive(Debug, Clone, Copy)]
pub(super) struct Completed<E> {
    pub value: E,
    pub span: Span,
}

/// Parser state synchronized with Chumsky backtracking via `Inspector`.
#[derive(Debug)]
pub(super) struct State<'text, B> {
    pub backend: B,
    pub line_errored: bool,
    pub unclosed_string: bool,
    source: PhantomData<&'text str>,
}

impl<B> State<'_, B> {
    pub fn new(backend: B) -> Self {
        Self {
            backend,
            line_errored: false,
            unclosed_string: false,
            source: PhantomData,
        }
    }
}

impl<'src, 'text, I: Input<'src, Token = TokenKind>, B: Construction<'text>> Inspector<'src, I>
    for State<'text, B>
{
    type Checkpoint = (B::Checkpoint, bool, bool);

    fn on_token(&mut self, _: &TokenKind) {}

    fn on_save<'parse>(&self, _: &Cursor<'src, 'parse, I>) -> Self::Checkpoint {
        (
            self.backend.checkpoint(),
            self.line_errored,
            self.unclosed_string,
        )
    }

    fn on_rewind<'parse>(&mut self, checkpoint: &Checkpoint<'src, 'parse, I, Self::Checkpoint>) {
        let (backend, line_errored, unclosed_string) = checkpoint.inspector();
        self.backend.rewind(backend);
        self.line_errored = *line_errored;
        self.unclosed_string = *unclosed_string;
    }
}
