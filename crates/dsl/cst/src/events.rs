//! Append-only CST construction event log; never instantiated by `dsl-ast`.

use std::borrow::Cow;

use dsl_lexer::Token;
use dsl_parser::{Construction, PredicateSpans, SetRefSpans, Span, UseSpans};

use crate::{Cst, Kind, sink};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Marker(pub(crate) usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    Mark { at: u32 },
    Wrap { start: Marker, end: u32, kind: Kind },
}

#[derive(Debug, Default)]
struct EventLog {
    events: Vec<Event>,
    markers: usize,
}

impl EventLog {
    fn checkpoint(&self) -> (usize, usize) {
        (self.events.len(), self.markers)
    }

    fn rewind(&mut self, &(events, markers): &(usize, usize)) {
        self.events.truncate(events);
        self.markers = markers;
    }

    fn start(&mut self, span: Span) -> Marker {
        let marker = Marker(self.markers);
        self.markers += 1;
        self.events.push(Event::Mark { at: span.start });
        marker
    }

    fn wrap(&mut self, start: Marker, span: Span, kind: Kind) -> Marker {
        self.events.push(Event::Wrap {
            start,
            end: span.end,
            kind,
        });
        start
    }
}

pub(crate) trait EventTarget<'src> {
    type Output;

    fn init(source: Cow<'src, str>) -> Self;

    fn source(&self) -> &str;

    fn rejected(source: Cow<'src, str>) -> Self::Output;

    fn finish(self, tokens: Vec<Token>, events: Vec<Event>, valid: bool) -> Self::Output;
}

#[derive(Debug)]
pub(crate) struct EventRecorder<T> {
    target: T,
    log: EventLog,
}

impl<'src, T: EventTarget<'src>> Construction<'src> for EventRecorder<T> {
    type Expr = Marker;
    type Mark = Marker;
    type Checkpoint = (usize, usize);
    type Tokens = Vec<Token>;
    type Output = T::Output;

    fn new(source: Cow<'src, str>) -> Self {
        Self {
            target: T::init(source),
            log: EventLog::default(),
        }
    }

    fn source(&self) -> &str {
        self.target.source()
    }

    fn rejected(source: Cow<'src, str>) -> Self::Output {
        T::rejected(source)
    }

    fn finish(self, tokens: Vec<Token>, valid: bool) -> Self::Output {
        self.target.finish(tokens, self.log.events, valid)
    }

    fn checkpoint(&self) -> Self::Checkpoint {
        self.log.checkpoint()
    }

    fn rewind(&mut self, cp: &Self::Checkpoint) {
        self.log.rewind(cp);
    }

    fn start(&mut self, span: Span) -> Marker {
        self.log.start(span)
    }

    fn quoted_string(&mut self, start: Marker, span: Span) {
        self.log.wrap(start, span, Kind::QuotedString);
    }

    fn predicate(&mut self, start: Marker, node: PredicateSpans) -> Marker {
        self.log.wrap(start, node.span, Kind::Predicate)
    }

    fn set_ref(&mut self, start: Marker, node: SetRefSpans) -> Marker {
        self.log.wrap(start, node.span, Kind::SetRef)
    }

    fn wildcard(&mut self, start: Marker, span: Span) -> Marker {
        self.log.wrap(start, span, Kind::WildcardExpr)
    }

    fn not(&mut self, start: Marker, _: Marker, span: Span) -> Marker {
        self.log.wrap(start, span, Kind::NotExpr)
    }

    fn binary(&mut self, left: Marker, _: Marker, span: Span, is_and: bool) -> Marker {
        let kind = if is_and { Kind::AndExpr } else { Kind::OrExpr };
        self.log.wrap(left, span, kind)
    }

    fn group(&mut self, start: Marker, _: Marker, span: Span) -> Marker {
        self.log.wrap(start, span, Kind::GroupExpr)
    }

    fn error_expr(&mut self, start: Marker, span: Span) -> Marker {
        self.log.wrap(start, span, Kind::ErrorNode)
    }

    fn use_decl(&mut self, start: Marker, node: UseSpans) {
        self.log.wrap(start, node.span, Kind::UseDecl);
    }

    fn expr_statement(&mut self, start: Marker, _: Marker, span: Span) {
        self.log.wrap(start, span, Kind::ExprStmt);
    }

    fn rule(&mut self, start: Marker, _: Marker, _: Span, _: Span, span: Span) {
        self.log.wrap(start, span, Kind::Rule);
    }

    fn error_statement(&mut self, start: Marker, span: Span) {
        self.log.wrap(start, span, Kind::ErrorNode);
    }
}

#[derive(Debug)]
pub(crate) struct FullCst<'src>(Cow<'src, str>);

impl<'src> EventTarget<'src> for FullCst<'src> {
    type Output = Cst<'src>;

    fn init(source: Cow<'src, str>) -> Self {
        Self(source)
    }

    fn source(&self) -> &str {
        &self.0
    }

    fn rejected(source: Cow<'src, str>) -> Cst<'src> {
        Cst {
            syntax: Err(source),
            valid: false,
        }
    }

    fn finish(self, tokens: Vec<Token>, events: Vec<Event>, valid: bool) -> Cst<'src> {
        Cst {
            syntax: Ok(sink::build(self.0, &tokens, &events)),
            valid,
        }
    }
}

/// Captures raw tokens and CST events for a single top-level item (used by `IncrementalCst`).
#[derive(Debug, Default)]
pub(crate) struct ItemCapture {
    pub tokens: Vec<Token>,
    pub events: Vec<Event>,
    pub valid: bool,
}

#[derive(Debug)]
pub(crate) struct SingleItem<'src>(Cow<'src, str>);

impl<'src> EventTarget<'src> for SingleItem<'src> {
    type Output = ItemCapture;

    fn init(source: Cow<'src, str>) -> Self {
        Self(source)
    }

    fn source(&self) -> &str {
        &self.0
    }

    fn rejected(_: Cow<'src, str>) -> ItemCapture {
        ItemCapture::default()
    }

    fn finish(self, tokens: Vec<Token>, events: Vec<Event>, valid: bool) -> ItemCapture {
        ItemCapture {
            tokens,
            events,
            valid,
        }
    }
}

pub(crate) type Events<'src> = EventRecorder<FullCst<'src>>;
pub(crate) type ItemEvents<'src> = EventRecorder<SingleItem<'src>>;
