use crate::ast::*;
use crate::diag::Diagnostic;
use crate::lexer::{Token, TokenKind};
use crate::span::Span;

pub fn parse(tokens: &[Token]) -> Result<Program, Diagnostic> {
    let mut parser = Parser {
        tokens,
        pos: 0,
        prev_end: 0,
    };
    let mut functions = Vec::new();
    while !parser.at_eof() {
        functions.push(parser.parse_function()?);
    }
    Ok(Program { functions })
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    prev_end: usize,
}

impl<'a> Parser<'a> {
    fn at(&self) -> &Token {
        &self.tokens[self.pos.min(self.tokens.len().saturating_sub(1))]
    }

    fn at_eof(&self) -> bool {
        matches!(self.at().kind, TokenKind::Eof)
    }

    fn check(&self, kind: TokenKind) -> bool {
        std::mem::discriminant(&self.at().kind) == std::mem::discriminant(&kind)
    }

    fn peek_next_kind(&self) -> Option<&TokenKind> {
        self.tokens.get(self.pos + 1).map(|t| &t.kind)
    }

    fn advance(&mut self) -> Token {
        let tok = self.at().clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        self.prev_end = tok.span.end;
        tok
    }

    fn eat(&mut self, kind: TokenKind) -> bool {
        if self.check(kind) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: TokenKind, expected: &str) -> Result<Token, Diagnostic> {
        if self.check(kind) {
            Ok(self.advance())
        } else {
            Err(self.here_error(format!(
                "expected {}, found {}",
                expected,
                describe(&self.at().kind)
            )))
        }
    }

    fn expect_ident(&mut self, expected: &str) -> Result<(String, Token), Diagnostic> {
        match self.at().kind.clone() {
            TokenKind::Ident(name) => {
                let tok = self.advance();
                Ok((name, tok))
            }
            _ => Err(self.here_error(format!(
                "expected {}, found {}",
                expected,
                describe(&self.at().kind)
            ))),
        }
    }

    fn here_error(&self, message: impl Into<String>) -> Diagnostic {
        Diagnostic::new(self.at().span, message)
    }

    fn is_type_start(&self) -> bool {
        matches!(
            self.at().kind,
            TokenKind::KwInt | TokenKind::KwBool | TokenKind::KwString | TokenKind::KwVoid
        )
    }

    fn parse_type(&mut self) -> Result<Type, Diagnostic> {
        let ty = match self.at().kind {
            TokenKind::KwInt => Type::Int,
            TokenKind::KwBool => Type::Bool,
            TokenKind::KwString => Type::String,
            TokenKind::KwVoid => Type::Void,
            _ => {
                return Err(self.here_error(format!(
                    "expected type, found {}",
                    describe(&self.at().kind)
                )))
            }
        };
        self.advance();
        Ok(ty)
    }

    fn parse_function(&mut self) -> Result<Function, Diagnostic> {
        let start = self.at().span.start;
        if !self.is_type_start() {
            return Err(self.here_error("expected function definition"));
        }
        let ret = self.parse_type()?;
        let name = match self.at().kind.clone() {
            TokenKind::Ident(name) => {
                self.advance();
                name
            }
            _ => return Err(self.here_error("expected function definition")),
        };
        if !self.check(TokenKind::LParen) {
            return Err(self.here_error("expected function definition"));
        }
        self.advance();

        let mut params = Vec::new();
        if !self.check(TokenKind::RParen) {
            loop {
                let pstart = self.at().span.start;
                let ty = self.parse_type()?;
                let (pname, ntok) = self.expect_ident("parameter name")?;
                params.push(Param {
                    ty,
                    name: pname,
                    span: Span::new(pstart, ntok.span.end),
                });
                if self.eat(TokenKind::Comma) {
                    if self.check(TokenKind::RParen) {
                        break;
                    }
                    continue;
                }
                break;
            }
        }
        self.expect(TokenKind::RParen, "')'")?;
        let body = self.parse_block()?;
        let span = Span::new(start, body.span.end);
        Ok(Function {
            name,
            params,
            ret,
            body,
            span,
        })
    }

    fn parse_block(&mut self) -> Result<Block, Diagnostic> {
        let start = self.expect(TokenKind::LBrace, "'{'")?.span.start;
        let mut stmts = Vec::new();
        while !self.check(TokenKind::RBrace) && !self.at_eof() {
            stmts.push(self.parse_stmt()?);
        }
        let end = self.expect(TokenKind::RBrace, "'}'")?.span.end;
        Ok(Block {
            stmts,
            span: Span::new(start, end),
        })
    }

    fn parse_stmt(&mut self) -> Result<Stmt, Diagnostic> {
        if self.check(TokenKind::KwConst) {
            let start = self.advance().span.start;
            let ty = self.parse_type()?;
            let (name, _) = self.expect_ident("variable name")?;
            self.expect(TokenKind::Eq, "'='")?;
            let init = self.parse_expr()?;
            let semi = self.expect(TokenKind::Semicolon, "';'")?;
            return Ok(Stmt::Let {
                is_const: true,
                ty,
                name,
                init,
                span: Span::new(start, semi.span.end),
            });
        }

        if self.is_type_start() {
            let start = self.at().span.start;
            let ty = self.parse_type()?;
            let (name, _) = self.expect_ident("variable name")?;
            self.expect(TokenKind::Eq, "'='")?;
            let init = self.parse_expr()?;
            let semi = self.expect(TokenKind::Semicolon, "';'")?;
            return Ok(Stmt::Let {
                is_const: false,
                ty,
                name,
                init,
                span: Span::new(start, semi.span.end),
            });
        }

        if let TokenKind::Ident(name) = self.at().kind.clone() {
            if matches!(self.peek_next_kind(), Some(TokenKind::Eq)) {
                let start = self.at().span.start;
                self.advance();
                self.advance();
                let value = self.parse_expr()?;
                let semi = self.expect(TokenKind::Semicolon, "';'")?;
                return Ok(Stmt::Assign {
                    name,
                    value,
                    span: Span::new(start, semi.span.end),
                });
            }
        }

        if self.check(TokenKind::KwReturn) {
            let start = self.advance().span.start;
            let value = if self.check(TokenKind::Semicolon) {
                None
            } else {
                Some(self.parse_expr()?)
            };
            let semi = self.expect(TokenKind::Semicolon, "';'")?;
            return Ok(Stmt::Return {
                value,
                span: Span::new(start, semi.span.end),
            });
        }

        if self.check(TokenKind::KwIf) {
            let if_stmt = self.parse_if()?;
            return Ok(Stmt::If(if_stmt));
        }

        if self.check(TokenKind::KwWhile) {
            let start = self.advance().span.start;
            self.expect(TokenKind::LParen, "'('")?;
            let cond = self.parse_expr()?;
            self.expect(TokenKind::RParen, "')'")?;
            let body = self.parse_block()?;
            let span = Span::new(start, body.span.end);
            return Ok(Stmt::While { cond, body, span });
        }

        if self.check(TokenKind::LBrace) {
            let block = self.parse_block()?;
            return Ok(Stmt::Block(block));
        }

        let expr = self.parse_expr()?;
        self.expect(TokenKind::Semicolon, "';'")?;
        Ok(Stmt::Expr(expr))
    }

    fn parse_if(&mut self) -> Result<IfStmt, Diagnostic> {
        let start = self.expect(TokenKind::KwIf, "'if'")?.span.start;
        self.expect(TokenKind::LParen, "'('")?;
        let cond = self.parse_expr()?;
        self.expect(TokenKind::RParen, "')'")?;
        let then_block = self.parse_block()?;
        let mut end = then_block.span.end;
        let else_branch = if self.check(TokenKind::KwElse) {
            self.advance();
            if self.check(TokenKind::KwIf) {
                let inner = self.parse_if()?;
                end = inner.span.end;
                Some(ElseBranch::ElseIf(Box::new(inner)))
            } else {
                let block = self.parse_block()?;
                end = block.span.end;
                Some(ElseBranch::Else(block))
            }
        } else {
            None
        };
        Ok(IfStmt {
            cond,
            then_block,
            else_branch,
            span: Span::new(start, end),
        })
    }

    fn parse_expr(&mut self) -> Result<Expr, Diagnostic> {
        self.parse_binary(0)
    }

    fn parse_binary(&mut self, min_prec: u8) -> Result<Expr, Diagnostic> {
        let start = self.at().span.start;
        let mut left = self.parse_unary()?;
        loop {
            let Some((op, prec)) = binary_op(&self.at().kind) else {
                break;
            };
            if prec < min_prec {
                break;
            }
            self.advance();
            let right = self.parse_binary(prec + 1)?;
            let span = Span::new(start, self.prev_end);
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
                span,
            };
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.at().span.start;
        if self.check(TokenKind::Minus) {
            self.advance();
            let expr = self.parse_unary()?;
            let span = Span::new(start, self.prev_end);
            return Ok(Expr::Unary {
                op: UnaryOp::Neg,
                expr: Box::new(expr),
                span,
            });
        }
        if self.check(TokenKind::Bang) {
            self.advance();
            let expr = self.parse_unary()?;
            let span = Span::new(start, self.prev_end);
            return Ok(Expr::Unary {
                op: UnaryOp::Not,
                expr: Box::new(expr),
                span,
            });
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.at().span.start;
        match self.at().kind.clone() {
            TokenKind::Int(n) => {
                let tok = self.advance();
                Ok(Expr::Int(n, tok.span))
            }
            TokenKind::Str(s) => {
                let tok = self.advance();
                Ok(Expr::Str(s, tok.span))
            }
            TokenKind::KwTrue => {
                let tok = self.advance();
                Ok(Expr::Bool(true, tok.span))
            }
            TokenKind::KwFalse => {
                let tok = self.advance();
                Ok(Expr::Bool(false, tok.span))
            }
            TokenKind::Ident(name) => {
                let name_tok = self.advance();
                if self.check(TokenKind::LParen) {
                    self.advance();
                    let mut args = Vec::new();
                    if !self.check(TokenKind::RParen) {
                        loop {
                            args.push(self.parse_expr()?);
                            if self.eat(TokenKind::Comma) {
                                if self.check(TokenKind::RParen) {
                                    break;
                                }
                                continue;
                            }
                            break;
                        }
                    }
                    self.expect(TokenKind::RParen, "')'")?;
                    let span = Span::new(start, self.prev_end);
                    Ok(Expr::Call { name, args, span })
                } else {
                    Ok(Expr::Ident(name, name_tok.span))
                }
            }
            TokenKind::LParen => {
                self.advance();
                let expr = self.parse_expr()?;
                self.expect(TokenKind::RParen, "')'")?;
                Ok(expr)
            }
            _ => Err(self.here_error(format!(
                "expected expression, found {}",
                describe(&self.at().kind)
            ))),
        }
    }
}

fn binary_op(kind: &TokenKind) -> Option<(BinaryOp, u8)> {
    Some(match kind {
        TokenKind::OrOr => (BinaryOp::Or, 1),
        TokenKind::AndAnd => (BinaryOp::And, 2),
        TokenKind::EqEq => (BinaryOp::Eq, 3),
        TokenKind::BangEq => (BinaryOp::Ne, 3),
        TokenKind::Lt => (BinaryOp::Lt, 4),
        TokenKind::LtEq => (BinaryOp::Le, 4),
        TokenKind::Gt => (BinaryOp::Gt, 4),
        TokenKind::GtEq => (BinaryOp::Ge, 4),
        TokenKind::Plus => (BinaryOp::Add, 5),
        TokenKind::Minus => (BinaryOp::Sub, 5),
        TokenKind::Star => (BinaryOp::Mul, 6),
        TokenKind::Slash => (BinaryOp::Div, 6),
        TokenKind::Percent => (BinaryOp::Rem, 6),
        _ => return None,
    })
}

fn describe(kind: &TokenKind) -> &'static str {
    match kind {
        TokenKind::Eof => "end of file",
        TokenKind::LBrace => "'{'",
        TokenKind::RBrace => "'}'",
        TokenKind::LParen => "'('",
        TokenKind::RParen => "')'",
        TokenKind::Semicolon => "';'",
        TokenKind::Comma => "','",
        TokenKind::Eq => "'='",
        TokenKind::EqEq => "'=='",
        TokenKind::BangEq => "'!='",
        TokenKind::Lt => "'<'",
        TokenKind::LtEq => "'<='",
        TokenKind::Gt => "'>'",
        TokenKind::GtEq => "'>='",
        TokenKind::Plus => "'+'",
        TokenKind::Minus => "'-'",
        TokenKind::Star => "'*'",
        TokenKind::Slash => "'/'",
        TokenKind::Percent => "'%'",
        TokenKind::Bang => "'!'",
        TokenKind::AndAnd => "'&&'",
        TokenKind::OrOr => "'||'",
        TokenKind::KwConst => "'const'",
        TokenKind::KwIf => "'if'",
        TokenKind::KwElse => "'else'",
        TokenKind::KwWhile => "'while'",
        TokenKind::KwReturn => "'return'",
        TokenKind::KwTrue => "'true'",
        TokenKind::KwFalse => "'false'",
        TokenKind::KwInt => "'int'",
        TokenKind::KwBool => "'bool'",
        TokenKind::KwString => "'string'",
        TokenKind::KwVoid => "'void'",
        TokenKind::Int(_) => "integer literal",
        TokenKind::Str(_) => "string literal",
        TokenKind::Ident(_) => "identifier",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::lex;

    fn parse_src(src: &str) -> Result<Program, Diagnostic> {
        let tokens = lex(src)?;
        parse(&tokens)
    }

    fn ret_expr(src: &str) -> Expr {
        let program = parse_src(src).unwrap();
        let stmt = &program.functions[0].body.stmts[0];
        match stmt {
            Stmt::Return {
                value: Some(expr), ..
            } => expr.clone(),
            other => panic!("expected return with value, got {:?}", other),
        }
    }

    #[test]
    fn parses_function_signature() {
        let program = parse_src("int add(int a, int b) { return a + b; }").unwrap();
        assert_eq!(program.functions.len(), 1);
        let f = &program.functions[0];
        assert_eq!(f.name, "add");
        assert_eq!(f.ret, Type::Int);
        assert_eq!(
            f.params
                .iter()
                .map(|p| (p.ty, p.name.as_str()))
                .collect::<Vec<_>>(),
            vec![(Type::Int, "a"), (Type::Int, "b")]
        );
    }

    #[test]
    fn binary_precedence_is_c_like() {
        let expr = ret_expr("int f() { return 1 + 2 * 3 == 7 && true; }");
        match expr {
            Expr::Binary {
                op: BinaryOp::And,
                left,
                right,
                ..
            } => {
                assert!(matches!(*right, Expr::Bool(true, _)));
                match *left {
                    Expr::Binary {
                        op: BinaryOp::Eq,
                        left,
                        right,
                        ..
                    } => {
                        assert!(matches!(*right, Expr::Int(7, _)));
                        match *left {
                            Expr::Binary {
                                op: BinaryOp::Add,
                                left,
                                right,
                                ..
                            } => {
                                assert!(matches!(*left, Expr::Int(1, _)));
                                match *right {
                                    Expr::Binary {
                                        op: BinaryOp::Mul,
                                        left,
                                        right,
                                        ..
                                    } => {
                                        assert!(matches!(*left, Expr::Int(2, _)));
                                        assert!(matches!(*right, Expr::Int(3, _)));
                                    }
                                    other => panic!("expected multiplication, got {:?}", other),
                                }
                            }
                            other => panic!("unexpected add lhs shape: {:?}", other),
                        }
                    }
                    other => panic!("unexpected eq lhs shape: {:?}", other),
                }
            }
            other => panic!("expected && at top, got {:?}", other),
        }
    }

    #[test]
    fn parses_if_else_if_else_chain() {
        let program = parse_src(
            "int f() { if (true) { return 1; } else if (false) { return 2; } else { return 3; } }",
        )
        .unwrap();
        match &program.functions[0].body.stmts[0] {
            Stmt::If(outer) => match &outer.else_branch {
                Some(ElseBranch::ElseIf(inner)) => {
                    assert!(matches!(inner.else_branch, Some(ElseBranch::Else(_))));
                }
                other => panic!("expected else-if branch, got {:?}", other),
            },
            other => panic!("expected if, got {:?}", other),
        }
    }

    #[test]
    fn parses_let_assign_while_return() {
        let program =
            parse_src("int f() { const int x = 1; x = 2; while (x < 3) { x = x + 1; } return x; }")
                .unwrap();
        let stmts = &program.functions[0].body.stmts;
        assert!(matches!(
            stmts[0],
            Stmt::Let {
                is_const: true,
                ty: Type::Int,
                ..
            }
        ));
        assert!(matches!(stmts[1], Stmt::Assign { .. }));
        assert!(matches!(stmts[2], Stmt::While { .. }));
        assert!(matches!(stmts[3], Stmt::Return { value: Some(_), .. }));
    }

    #[test]
    fn reports_syntax_errors_with_spans() {
        let err = parse_src("int f() { return 1 }").unwrap_err();
        assert!(
            err.message.contains("expected ';'"),
            "message was {}",
            err.message
        );

        let src = "int f() { return 1;";
        let err = parse_src(src).unwrap_err();
        assert_eq!(err.span, Span::new(src.len(), src.len()));

        let src = "int f() { if true { return 1; } }";
        let err = parse_src(src).unwrap_err();
        assert!(
            err.message.contains("expected '('"),
            "message was {}",
            err.message
        );
        assert_eq!(err.span.start, src.find("true").unwrap());

        let err = parse_src("int x = 1;").unwrap_err();
        assert!(
            err.message.contains("expected function definition"),
            "message was {}",
            err.message
        );
    }

    #[test]
    fn allows_trailing_commas_in_parameter_and_argument_lists() {
        let program = parse_src("int add(int a, int b,) { return a + b; }").unwrap();
        assert_eq!(program.functions[0].params.len(), 2);

        let program = parse_src("int main() { print_int(add(1, 2,),); return 0; }").unwrap();
        assert_eq!(program.functions[0].name, "main");
    }
}
