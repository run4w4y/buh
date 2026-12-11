use std::fs;
use std::slice;

use dsl_ide::{IdeContext, analyze_code};
use tempfile::tempdir;

use crate::{collect_buh_files, format_document, lsp::encode_semantic_tokens, run_check, run_fmt};

#[test]
fn formats_and_checks_buh_files_in_directory() {
    let dir = tempdir().expect("tempdir");
    let file = dir.path().join("rules.buh");
    fs::write(&file, "(domain:a.com && dst-port:443) => proxy").expect("write");

    assert_eq!(
        collect_buh_files(&[dir.path().to_path_buf()]).unwrap(),
        vec![file.clone()]
    );
    assert!(!run_fmt(true, false, &[dir.path().to_path_buf()]).unwrap());
    assert!(run_fmt(false, false, &[dir.path().to_path_buf()]).unwrap());
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "domain:a.com && dst-port:443 => proxy\n"
    );
    assert!(run_fmt(true, false, &[dir.path().to_path_buf()]).unwrap());
    assert!(run_check(&[], slice::from_ref(&file)).unwrap());

    fs::write(&file, "host:bad.com => block\n").expect("write bad");
    assert!(!run_check(&[], &[file]).unwrap());
}

#[test]
fn semantic_token_delta_encoding_uses_utf16_lengths() {
    let source = "# 😀\nnetwork:udp => proxy\n";
    let code = analyze_code(source, &IdeContext::default());
    let encoded = encode_semantic_tokens(source, &code.analysis.tokens);

    // `# 😀` is `#` (1) + ` ` (1) + `😀` (2 UTF-16 code units) = 4.
    assert_eq!(encoded[0].delta_line, 0);
    assert_eq!(encoded[0].delta_start, 0);
    assert_eq!(encoded[0].length, 4);

    // `network` starts on line 1, col 0.
    assert_eq!(encoded[1].delta_line, 1);
    assert_eq!(encoded[1].delta_start, 0);
    assert_eq!(encoded[1].length, 7);

    assert_eq!(
        format_document("domain:a.com => proxy"),
        "domain:a.com => proxy\n"
    );
}
