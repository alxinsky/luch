use crate::span::{line_col, Span};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub span: Span,
    pub message: String,
}

impl Diagnostic {
    pub fn new(span: Span, message: impl Into<String>) -> Self {
        Self {
            span,
            message: message.into(),
        }
    }

    pub fn render(&self, path: &str, source: &str) -> String {
        let (line, col) = line_col(source, self.span.start);
        format!("{}:{}:{}: error: {}", path, line, col, self.message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_formats_path_line_col_and_message() {
        let d = Diagnostic::new(Span::new(7, 8), "boom");
        assert_eq!(
            d.render("t.luch", "ab\nαβ!"),
            "t.luch:2:3: error: boom"
        );
    }
}
