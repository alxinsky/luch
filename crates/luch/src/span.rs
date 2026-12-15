#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    pub fn merge(self, other: Span) -> Span {
        Span::new(self.start.min(other.start), self.end.max(other.end))
    }
}

pub fn line_col(source: &str, offset: usize) -> (usize, usize) {
    let offset = offset.min(source.len());
    let mut line = 1usize;
    let mut col = 1usize;
    for (idx, ch) in source.char_indices() {
        if idx >= offset {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_col_handles_crlf() {
        let src = "a\r\nbeta\nγx";
        assert_eq!(line_col(src, 0), (1, 1));
        assert_eq!(line_col(src, 3), (2, 1));
    }

    #[test]
    fn line_col_counts_utf8_scalars() {
        assert_eq!(line_col("ab\nαβ!", 7), (1 + 1, 3));
    }

    #[test]
    fn line_col_clamps_offset() {
        assert_eq!(line_col("x", 99), (1, 2));
    }

    #[test]
    fn span_merge_covers_both() {
        assert_eq!(Span::new(5, 6).merge(Span::new(2, 4)), Span::new(2, 6));
    }
}
