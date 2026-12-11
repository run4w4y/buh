use crate::{
    LexError, LexLimitError, LexLimits, TokenKind, decode_quoted_string, format_value, lex,
    lex_with_limits, split_item_ranges, split_item_ranges_from_tokens,
};

#[test]
fn lexer_is_lossless_across_valid_and_invalid_inputs() {
    let samples = [
        "",
        "# comment\nnetwork:udp && dst-port:443 => reject\n",
        "ip-cidr:::1/128,no-resolve => direct",
        r#"domain-regex:"^(foo|bar)\\.com$ #1 => x" && !ip-cidr:10.0.0.0/8 => proxy"#,
        "broken & single | -> = > \"unterminated\nnext:ok => direct",
        "domain:\"bad\\d\\q\\\"\r\nnext:ok => direct",
        "domain:\"trailing\\",
        "domain:\"trailing\\\nnext:ok => direct",
    ];

    for sample in samples {
        let output = lex(sample).expect("sample fits default limits");
        let reconstructed: String = output
            .tokens
            .iter()
            .map(|tok| &sample[tok.span.range()])
            .collect();

        assert_eq!(reconstructed, sample);
    }
}

#[test]
fn lexer_distinguishes_typed_lex_errors_and_stops_at_token_limit() {
    let input = "domain:ok & domain:b | domain:c -> proxy = > ;\n";
    let output = lex(input).expect("lexes under default limits");

    let kinds: Vec<LexError> = output.diagnostics.iter().map(|d| d.error).collect();
    assert_eq!(
        kinds,
        vec![
            LexError::SingleAmpersand,
            LexError::SinglePipe,
            LexError::ThinArrow,
            LexError::StrayEquals,
            LexError::StrayGreater,
            LexError::UnknownCharacter,
        ]
    );

    let err = lex_with_limits("a:b && c:d => proxy", LexLimits { max_tokens: 3 })
        .expect_err("must stop at token limit");
    assert!(matches!(
        err,
        LexLimitError::TokenLimitExceeded { limit: 3, .. }
    ));
}

#[test]
fn modal_string_lexer_isolates_delimiters_and_classifies_escapes() {
    let input = r#"domain-regex:"^(a|b) # not comment => x\n\d\"\\""#;
    let output = lex(input).expect("lexes");

    assert!(output.diagnostics.is_empty());

    let tokens: Vec<(TokenKind, &str)> = output
        .tokens
        .iter()
        .map(|tok| (tok.kind, &input[tok.span.range()]))
        .collect();

    assert_eq!(
        tokens,
        vec![
            (TokenKind::Atom, "domain-regex"),
            (TokenKind::Colon, ":"),
            (TokenKind::QuoteOpen, "\""),
            (TokenKind::StringText, "^(a|b) # not comment => x"),
            (TokenKind::StringEscape, r"\n"),
            (TokenKind::StringInvalidEscape, r"\d"),
            (TokenKind::StringEscape, r#"\""#),
            (TokenKind::StringEscape, r"\\"),
            (TokenKind::QuoteClose, "\""),
        ]
    );

    let incomplete = "domain:\"abc\\\nnext:ok => direct";
    let inc_out = lex(incomplete).expect("lexes");
    assert!(inc_out.diagnostics.is_empty());
    assert!(
        inc_out
            .tokens
            .iter()
            .any(|tok| tok.kind == TokenKind::StringIncompleteEscape)
    );
    assert!(
        inc_out
            .tokens
            .iter()
            .any(|tok| tok.kind == TokenKind::Arrow)
    );
}

#[test]
fn quoted_string_codec_round_trips_escapes_including_carriage_return() {
    let tricky = "line1\r\nline2\t\"quoted\"\\end";
    let formatted = format_value(tricky);
    let lexed = lex(&formatted).expect("formatted literal lexes");

    assert!(lexed.diagnostics.is_empty());
    assert_eq!(lexed.tokens.first().unwrap().kind, TokenKind::QuoteOpen);
    assert_eq!(lexed.tokens.last().unwrap().kind, TokenKind::QuoteClose);
    assert!(
        lexed
            .tokens
            .iter()
            .all(|tok| tok.kind != TokenKind::StringInvalidEscape)
    );
    assert_eq!(decode_quoted_string(&formatted).unwrap(), tricky);
}

#[test]
fn splits_single_and_multiline_indented_items_consistently() {
    let source = "\
# Header
(
  domain-suffix:openai.com
  || domain-regex:\"foo (bar) # not comment => fake\"
)
  && !ip-cidr:10.0.0.0/8,no-resolve
  => proxy # ai

network:udp
  # drop quic
  && dst-port:443
  => reject
(domain:unclosed.com => proxy
domain:next.com => direct
";

    let ranges = split_item_ranges(source);
    let lexed = lex(source).expect("lexes");
    assert_eq!(ranges, split_item_ranges_from_tokens(source, &lexed.tokens));

    let slices: Vec<&str> = ranges.iter().map(|sp| &source[sp.range()]).collect();
    assert_eq!(slices.concat(), source);
    assert_eq!(
        slices,
        vec![
            "# Header\n",
            "(\n  domain-suffix:openai.com\n  || domain-regex:\"foo (bar) # not comment => fake\"\n)\n  && !ip-cidr:10.0.0.0/8,no-resolve\n  => proxy # ai\n",
            "\n",
            "network:udp\n  # drop quic\n  && dst-port:443\n  => reject\n",
            "(domain:unclosed.com => proxy\n",
            "domain:next.com => direct\n",
        ]
    );
}
