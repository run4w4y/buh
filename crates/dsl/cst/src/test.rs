use dsl_parser::{Parser, SecondaryNoteKind, SyntaxDiagnosticKind, SyntaxError};

use crate::{CstBackend, IncrementalCst, Kind};

#[test]
fn cst_is_lossless_for_valid_and_broken_documents() {
    let samples = [
        "",
        "# Header\nnetwork:udp && dst-port:443 => reject\n",
        "(domain-suffix:openai.com || ip-cidr:fc00::/7,no-resolve) && !domain:cdn.openai.com => proxy\n",
        "broken line without arrow\ndomain:ok.example.com => direct # inline comment\n",
        "ip-cidr:999.0.0.0/8 => direct\n",
        "domain:\"unterminated\nnetwork:tcp => direct\n",
        "domain-regex:\"foo\\d+\\q\" => proxy\n",
        "(\n  domain-suffix:openai.com\n  || domain:chatgpt.com\n)\n  && !ip-cidr:::1/128,no-resolve\n  => proxy # ai\n",
    ];

    for sample in samples {
        let report = Parser::new(CstBackend).recovering().parse(sample);
        let syntax = report.syntax().expect("CST built");

        assert_eq!(syntax.resolve_text(), sample);
    }
}

#[test]
fn parser_builds_quoted_string_cst_node_and_reports_exact_escape_spans() {
    let source = "domain-regex:\"a\\nb\\d+\\q\" => proxy\n";
    let report = Parser::new(CstBackend).recovering().parse(source);
    let root = report.root().expect("CST root");

    let quoted = root
        .descendants()
        .find(|node| node.kind() == Kind::QuotedString)
        .expect("QuotedString CST node");

    let range = quoted.text_range();
    assert_eq!(
        &source[usize::from(range.start())..usize::from(range.end())],
        "\"a\\nb\\d+\\q\""
    );

    let bad_escapes: Vec<&str> = report
        .diagnostics()
        .iter()
        .filter(|d| d.kind == SyntaxDiagnosticKind::Syntax(SyntaxError::InvalidStringEscape))
        .map(|d| &source[d.span.range()])
        .collect();

    assert_eq!(bad_escapes, vec!["\\d", "\\q"]);

    let unclosed = "domain:\"foo => proxy\n";
    let unclosed_report = Parser::new(CstBackend).recovering().parse(unclosed);

    assert_eq!(unclosed_report.diagnostics().len(), 1);
    assert_eq!(
        unclosed_report.diagnostics()[0].kind,
        SyntaxDiagnosticKind::Syntax(SyntaxError::UnclosedString)
    );
    assert_eq!(
        unclosed_report.diagnostics()[0].secondary.map(|n| n.kind),
        Some(SecondaryNoteKind::UnclosedString)
    );
}

#[test]
fn incremental_cst_reparses_only_dirty_items_and_matches_full_parse() {
    let initial = "\
# Header
network:udp
  && dst-port:443
  => reject
domain-suffix:openai.com => proxy
ip-cidr:10.0.0.0/8,no-resolve => direct
";
    let mut session = IncrementalCst::new(initial);

    assert_eq!(session.resolve_text(), initial);
    assert_eq!(session.last_reparsed_items(), 4);
    assert!(session.is_valid());

    // Edit only the multi-line rule into an invalid rule.
    let edited = "\
# Header
network:udp
  && dst-port:
  => reject
domain-suffix:openai.com => proxy
ip-cidr:10.0.0.0/8,no-resolve => direct
";
    session.update(edited);

    assert_eq!(session.last_reparsed_items(), 1);
    assert_eq!(session.resolve_text(), edited);
    assert!(!session.is_valid());
    assert_eq!(session.diagnostics().len(), 1);

    // Diagnostics must have exact document-global byte spans matching a fresh parse.
    let fresh = Parser::new(CstBackend).recovering().parse(edited);
    assert_eq!(session.diagnostics(), fresh.diagnostics());

    // Unchanged update does zero work.
    session.update(edited);
    assert_eq!(session.last_reparsed_items(), 0);
}
