//! Precomputed line-start table converting UTF-8 byte offsets to 1-based UI
//! `(line, col)`, 0-based LSP UTF-16 `(line, character)`, and flat UTF-16 JS
//! code-unit offsets (for CodeMirror 6).

use dsl_lexer::Span;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineIndex {
    starts: Vec<usize>,
}

impl LineIndex {
    pub fn new(source: &str) -> Self {
        let mut starts = vec![0];

        for (idx, byte) in source.bytes().enumerate() {
            if byte == b'\n' {
                starts.push(idx + 1);
            }
        }

        Self { starts }
    }

    /// Returns 1-based `(line, column)` in Unicode scalar values for a UTF-8 byte offset.
    pub fn line_col(&self, source: &str, byte_offset: usize) -> (usize, usize) {
        let clamped = clamp_char_boundary(source, byte_offset);
        let line_idx = self.starts.partition_point(|&start| start <= clamped) - 1;
        let line_start = self.starts[line_idx];
        let column = source[line_start..clamped].chars().count() + 1;

        (line_idx + 1, column)
    }

    /// Returns 1-based `(line, col_start, col_end)` for `span`.
    /// When a span crosses a newline, `col_end` clamps to the end of the starting line.
    pub fn line_col_span(&self, source: &str, span: Span) -> (usize, usize, usize) {
        let start = clamp_char_boundary(source, span.start as usize);
        let end = clamp_char_boundary(source, span.end as usize).max(start);
        let line_idx = self.starts.partition_point(|&s| s <= start) - 1;
        let line_start = self.starts[line_idx];
        let line_end = self
            .starts
            .get(line_idx + 1)
            .map_or(source.len(), |&next| next.saturating_sub(1));

        let col_start = source[line_start..start].chars().count() + 1;
        let end_in_line = end.min(line_end).max(start);
        let col_end = source[line_start..end_in_line].chars().count() + 1;

        (line_idx + 1, col_start, col_end.max(col_start))
    }

    /// Returns 0-based `(line, utf16_col)` for LSP `Position`.
    pub fn utf16_line_col(&self, source: &str, byte_offset: usize) -> (u32, u32) {
        let clamped = clamp_char_boundary(source, byte_offset);
        let line_idx = self.starts.partition_point(|&start| start <= clamped) - 1;
        let line_start = self.starts[line_idx];
        let col: usize = source[line_start..clamped]
            .chars()
            .map(char::len_utf16)
            .sum();

        (line_idx as u32, col as u32)
    }

    /// Converts a 0-based LSP UTF-16 `(line, character)` into a UTF-8 byte offset.
    pub fn byte_offset_from_utf16(&self, source: &str, line: u32, character: u32) -> usize {
        let line_idx = (line as usize).min(self.starts.len().saturating_sub(1));
        let line_start = self.starts[line_idx];
        let line_end = self
            .starts
            .get(line_idx + 1)
            .map_or(source.len(), |&next| next.saturating_sub(1));

        let mut utf16_seen = 0u32;

        for (rel_byte, ch) in source[line_start..line_end].char_indices() {
            if utf16_seen >= character {
                return line_start + rel_byte;
            }

            utf16_seen = utf16_seen.saturating_add(ch.len_utf16() as u32);
        }

        line_end
    }

    /// Converts a UTF-8 byte offset into a flat UTF-16 code-unit offset (for JS/CodeMirror 6).
    pub fn utf16_offset(source: &str, byte_offset: usize) -> usize {
        let clamped = clamp_char_boundary(source, byte_offset);
        source[..clamped].chars().map(char::len_utf16).sum()
    }

    /// Converts a flat UTF-16 code-unit offset (from JS/CodeMirror 6) into a UTF-8 byte offset.
    pub fn byte_offset_from_utf16_flat(source: &str, utf16_offset: usize) -> usize {
        let mut seen = 0usize;

        for (byte_idx, ch) in source.char_indices() {
            if seen >= utf16_offset {
                return byte_idx;
            }

            seen += ch.len_utf16();
        }

        source.len()
    }
}

fn clamp_char_boundary(source: &str, byte_offset: usize) -> usize {
    let mut idx = byte_offset.min(source.len());

    while idx > 0 && !source.is_char_boundary(idx) {
        idx -= 1;
    }

    idx
}
