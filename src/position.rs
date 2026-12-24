//! This module changes byte offsets into the lines and columns of the protocol, and lines and
//! columns into offsets.

use std::ops::Range;

use lsp_types::Position;

/// The unit of a column. The client and the server agree on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    #[default]
    Utf16,
}

/// The offset at which each line of a text starts.
#[derive(Clone, Debug, Default)]
pub struct Lines {
    starts: Vec<u32>,
}

impl Lines {
    pub fn new(text: &str) -> Lines {
        let ends = memchr::memchr_iter(b'\n', text.as_bytes()).map(|at| at as u32 + 1);
        Lines {
            starts: std::iter::once(0).chain(ends).collect(),
        }
    }

    pub fn position(&self, text: &str, offset: u32, encoding: Encoding) -> Position {
        let offset = offset.min(text.len() as u32);
        let line = self.starts.partition_point(|start| *start <= offset) - 1;
        let start = self.starts[line];
        let column = match (encoding, text.get(start as usize..offset as usize)) {
            (Encoding::Utf16, Some(before)) if !before.is_ascii() => {
                before.chars().map(|it| it.len_utf16() as u32).sum()
            }
            _ => offset - start,
        };
        Position {
            line: line as u32,
            character: column,
        }
    }

    pub fn range(&self, text: &str, range: &Range<u32>, encoding: Encoding) -> lsp_types::Range {
        lsp_types::Range {
            start: self.position(text, range.start, encoding),
            end: self.position(text, range.end, encoding),
        }
    }

    /// Gives the offset of a position. A position after the end of a line becomes the end of that
    /// line, because this is the rule of the protocol.
    pub fn offset(&self, text: &str, position: Position, encoding: Encoding) -> u32 {
        let line = position.line as usize;
        let Some(start) = self.starts.get(line).copied() else {
            return text.len() as u32;
        };
        let end = self
            .starts
            .get(line + 1)
            .map_or(text.len() as u32, |it| it - 1);
        let written = &text[start as usize..end as usize];
        let written = written.strip_suffix('\r').unwrap_or(written);
        let mut left = position.character as usize;
        for (at, char) in written.char_indices() {
            if left == 0 {
                return start + at as u32;
            }
            let length = if encoding == Encoding::Utf16 {
                char.len_utf16()
            } else {
                char.len_utf8()
            };
            if left < length {
                return start + at as u32;
            }
            left -= length;
        }
        start + written.len() as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_count_utf16_units() {
        let text = "a ≡ b\n𝓁 x\r\n";
        let lines = Lines::new(text);
        let at = |needle: &str| text.find(needle).unwrap() as u32;
        assert_eq!(
            lines.position(text, at("b"), Encoding::Utf16),
            Position::new(0, 4)
        );
        assert_eq!(
            lines.position(text, at("b"), Encoding::Utf8),
            Position::new(0, 6)
        );
        assert_eq!(
            lines.position(text, at("x"), Encoding::Utf16),
            Position::new(1, 3)
        );
        for encoding in [Encoding::Utf8, Encoding::Utf16] {
            for (offset, _) in text
                .char_indices()
                .filter(|it| it.1 != '\r' && it.1 != '\n')
            {
                let position = lines.position(text, offset as u32, encoding);
                assert_eq!(lines.offset(text, position, encoding), offset as u32);
            }
        }
        assert_eq!(
            lines.offset(text, Position::new(1, 99), Encoding::Utf16),
            text.len() as u32 - 2
        );
        assert_eq!(
            lines.offset(text, Position::new(9, 0), Encoding::Utf16),
            text.len() as u32
        );
    }
}
