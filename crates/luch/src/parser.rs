use crate::ast::*;
use crate::diag::Diagnostic;
use crate::lexer::{Token, TokenKind};
use crate::span::Span;

pub fn parse(tokens: &[Token]) -> Result<Program, Diagnostic> {
    let mut parser = Parser {
        tokens,
        pos: 0,
        prev_end: 0,
        allow_explicit_struct_literal: true,
    };
    let mut types = Vec::new();
    let mut functions = Vec::new();
    let mut interfaces = Vec::new();
    while !parser.at_eof() {
        match parser.at().kind {
            TokenKind::KwStruct => types.push(TypeDecl::Struct(parser.parse_struct()?)),
            TokenKind::KwEnum => types.push(TypeDecl::Enum(parser.parse_enum()?)),
            TokenKind::KwInterface => interfaces.push(parser.parse_interface()?),
            _ => functions.push(parser.parse_function()?),
        }
    }
    Ok(Program {
        types,
        functions,
        interfaces,
    })
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    prev_end: usize,
    allow_explicit_struct_literal: bool,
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
            TokenKind::KwInt
                | TokenKind::KwBool
                | TokenKind::KwString
                | TokenKind::KwVoid
                | TokenKind::Ident(_)
        )
    }

    fn is_local_decl_start(&self) -> bool {
        match &self.at().kind {
            TokenKind::KwInt | TokenKind::KwBool | TokenKind::KwString | TokenKind::KwVoid => true,
            TokenKind::Ident(_) => {
                if matches!(self.peek_next_kind(), Some(TokenKind::Ident(_))) {
                    return true;
                }
                self.generic_type_precedes_decl()
            }
            _ => false,
        }
    }

    fn generic_type_precedes_decl(&self) -> bool {
        if !matches!(
            self.tokens.get(self.pos + 1).map(|t| &t.kind),
            Some(TokenKind::Lt)
        ) {
            return false;
        }
        let mut depth = 0usize;
        let mut i = self.pos + 1;
        while let Some(tok) = self.tokens.get(i) {
            match tok.kind {
                TokenKind::Lt => depth += 1,
                TokenKind::Gt => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return matches!(
                            self.tokens.get(i + 1).map(|t| &t.kind),
                            Some(TokenKind::Ident(_))
                        ) && matches!(
                            self.tokens.get(i + 2).map(|t| &t.kind),
                            Some(TokenKind::Eq)
                        );
                    }
                }
                TokenKind::Eof
                | TokenKind::Semicolon
                | TokenKind::LBrace
                | TokenKind::RBrace
                | TokenKind::EqEq
                | TokenKind::BangEq
                | TokenKind::LtEq
                | TokenKind::GtEq => return false,
                _ => {}
            }
            i += 1;
        }
        false
    }

    fn parse_type(&mut self) -> Result<(Type, Span), Diagnostic> {
        let start = self.at().span.start;
        let ty = match &self.at().kind {
            TokenKind::KwInt => {
                self.advance();
                Type::Int
            }
            TokenKind::KwBool => {
                self.advance();
                Type::Bool
            }
            TokenKind::KwString => {
                self.advance();
                Type::String
            }
            TokenKind::KwVoid => {
                self.advance();
                Type::Void
            }
            TokenKind::Ident(name) => {
                let name = name.clone();
                self.advance();
                if name == "Self" {
                    Type::SelfType
                } else if self.eat(TokenKind::Lt) {
                    if self.check(TokenKind::Gt) {
                        return Err(self.here_error(format!(
                            "expected type, found {}",
                            describe(&self.at().kind)
                        )));
                    }
                    let mut args = Vec::new();
                    loop {
                        let (arg, _) = self.parse_type()?;
                        args.push(arg);
                        if self.eat(TokenKind::Comma) {
                            if self.check(TokenKind::Gt) {
                                break;
                            }
                            continue;
                        }
                        break;
                    }
                    self.expect(TokenKind::Gt, "'>'")?;
                    Type::Generic { name, args }
                } else {
                    Type::Named(name)
                }
            }
            _ => {
                return Err(self.here_error(format!(
                    "expected type, found {}",
                    describe(&self.at().kind)
                )))
            }
        };
        let end = self.prev_end;
        Ok((ty, Span::new(start, end)))
    }

    fn parse_type_params(&mut self) -> Result<Vec<TypeParamDecl>, Diagnostic> {
        if !self.eat(TokenKind::Lt) {
            return Ok(Vec::new());
        }
        if self.check(TokenKind::Gt) {
            return Err(self.here_error(format!(
                "expected type parameter name, found {}",
                describe(&self.at().kind)
            )));
        }
        let mut params = Vec::new();
        loop {
            let start = self.at().span.start;
            let (name, name_tok) = self.expect_ident("type parameter name")?;
            let mut bounds = Vec::new();
            if self.eat(TokenKind::Colon) {
                loop {
                    let (bound, bound_tok) = self.expect_ident("interface name")?;
                    bounds.push(TypeParamBound {
                        name: bound,
                        span: bound_tok.span,
                    });
                    if self.eat(TokenKind::Plus) {
                        continue;
                    }
                    break;
                }
            }
            let end = self.prev_end;
            params.push(TypeParamDecl {
                name,
                name_span: name_tok.span,
                bounds,
                span: Span::new(start, end),
            });
            if self.eat(TokenKind::Comma) {
                if self.check(TokenKind::Gt) {
                    break;
                }
                continue;
            }
            break;
        }
        self.expect(TokenKind::Gt, "'>'")?;
        Ok(params)
    }

    fn parse_struct(&mut self) -> Result<StructDecl, Diagnostic> {
        let start = self.expect(TokenKind::KwStruct, "'struct'")?.span.start;
        let (name, name_tok) = self.expect_ident("struct name")?;
        let type_params = self.parse_type_params()?;
        self.expect(TokenKind::LBrace, "'{'")?;
        let mut fields = Vec::new();
        while !self.check(TokenKind::RBrace) && !self.at_eof() {
            let fstart = self.at().span.start;
            let (ty, ty_span) = self.parse_type()?;
            let (fname, fname_tok) = self.expect_ident("field name")?;
            let default = if self.eat(TokenKind::Eq) {
                Some(self.parse_expr()?)
            } else {
                None
            };
            let semi = self.expect(TokenKind::Semicolon, "';'")?;
            fields.push(FieldDecl {
                ty,
                ty_span,
                name: fname,
                name_span: fname_tok.span,
                default,
                span: Span::new(fstart, semi.span.end),
            });
        }
        let end = self.expect(TokenKind::RBrace, "'}'")?.span.end;
        Ok(StructDecl {
            name,
            name_span: name_tok.span,
            type_params,
            fields,
            span: Span::new(start, end),
        })
    }

    fn parse_enum(&mut self) -> Result<EnumDecl, Diagnostic> {
        let start = self.expect(TokenKind::KwEnum, "'enum'")?.span.start;
        let (name, name_tok) = self.expect_ident("enum name")?;
        let type_params = self.parse_type_params()?;
        self.expect(TokenKind::LBrace, "'{'")?;
        let mut variants = Vec::new();
        while !self.check(TokenKind::RBrace) && !self.at_eof() {
            let vstart = self.at().span.start;
            let (vname, vname_tok) = self.expect_ident("variant name")?;
            let mut fields = Vec::new();
            if self.eat(TokenKind::LParen) {
                if !self.check(TokenKind::RParen) {
                    loop {
                        let fstart = self.at().span.start;
                        let (ty, ty_span) = self.parse_type()?;
                        let (fname, fname_tok) = self.expect_ident("field name")?;
                        fields.push(FieldDecl {
                            ty,
                            ty_span,
                            name: fname,
                            name_span: fname_tok.span,
                            default: None,
                            span: Span::new(fstart, fname_tok.span.end),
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
            }
            let vend = self.prev_end;
            variants.push(VariantDecl {
                name: vname,
                name_span: vname_tok.span,
                fields,
                span: Span::new(vstart, vend),
            });
            if self.eat(TokenKind::Comma) {
                if self.check(TokenKind::RBrace) {
                    break;
                }
                continue;
            }
            break;
        }
        let end = self.expect(TokenKind::RBrace, "'}'")?.span.end;
        Ok(EnumDecl {
            name,
            name_span: name_tok.span,
            type_params,
            variants,
            span: Span::new(start, end),
        })
    }

    fn parse_interface(&mut self) -> Result<InterfaceDecl, Diagnostic> {
        let start = self
            .expect(TokenKind::KwInterface, "'interface'")?
            .span
            .start;
        let (name, name_tok) = self.expect_ident("interface name")?;
        self.expect(TokenKind::LBrace, "'{'")?;
        let mut methods = Vec::new();
        while !self.check(TokenKind::RBrace) && !self.at_eof() {
            let mstart = self.at().span.start;
            let (ret, ret_span) = self.parse_type()?;
            let (mname, mname_tok) = self.expect_ident("method name")?;
            let params = self.parse_param_list()?;
            let semi = self.expect(TokenKind::Semicolon, "';'")?;
            methods.push(InterfaceMethod {
                name: mname,
                name_span: mname_tok.span,
                params,
                ret,
                ret_span,
                span: Span::new(mstart, semi.span.end),
            });
        }
        let end = self.expect(TokenKind::RBrace, "'}'")?.span.end;
        Ok(InterfaceDecl {
            name,
            name_span: name_tok.span,
            methods,
            span: Span::new(start, end),
        })
    }

    fn parse_param_list(&mut self) -> Result<Vec<Param>, Diagnostic> {
        self.expect(TokenKind::LParen, "'('")?;
        let mut params = Vec::new();
        if !self.check(TokenKind::RParen) {
            loop {
                let pstart = self.at().span.start;
                let convention = if self.eat(TokenKind::KwInout) {
                    ParamConvention::Inout
                } else if self.eat(TokenKind::KwTake) {
                    ParamConvention::Take
                } else {
                    ParamConvention::ReadOnly
                };
                let (ty, ty_span) = self.parse_type()?;
                let (pname, ntok) = self.expect_ident("parameter name")?;
                params.push(Param {
                    convention,
                    ty,
                    ty_span,
                    name: pname,
                    name_span: ntok.span,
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
        Ok(params)
    }

    fn parse_function(&mut self) -> Result<Function, Diagnostic> {
        let start = self.at().span.start;
        if !self.is_type_start() {
            return Err(self.here_error("expected function definition"));
        }
        let (ret, ret_span) = self.parse_type()?;
        let name = match self.at().kind.clone() {
            TokenKind::Ident(name) => {
                self.advance();
                name
            }
            _ => return Err(self.here_error("expected function definition")),
        };
        let type_params = self.parse_type_params()?;
        if !self.check(TokenKind::LParen) {
            return Err(self.here_error("expected function definition"));
        }
        self.advance();

        let mut params = Vec::new();
        if !self.check(TokenKind::RParen) {
            loop {
                let pstart = self.at().span.start;
                let convention = if self.eat(TokenKind::KwInout) {
                    ParamConvention::Inout
                } else if self.eat(TokenKind::KwTake) {
                    ParamConvention::Take
                } else {
                    ParamConvention::ReadOnly
                };
                let (ty, ty_span) = self.parse_type()?;
                let (pname, ntok) = self.expect_ident("parameter name")?;
                params.push(Param {
                    convention,
                    ty,
                    ty_span,
                    name: pname,
                    name_span: ntok.span,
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
            type_params,
            params,
            ret,
            ret_span,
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
            let (ty, ty_span) = self.parse_type()?;
            let (name, name_tok) = self.expect_ident("variable name")?;
            self.expect(TokenKind::Eq, "'='")?;
            let init = self.parse_expr()?;
            let semi = self.expect(TokenKind::Semicolon, "';'")?;
            return Ok(Stmt::Let {
                is_const: true,
                ty,
                ty_span,
                name,
                name_span: name_tok.span,
                init,
                span: Span::new(start, semi.span.end),
            });
        }

        if self.is_local_decl_start() {
            let start = self.at().span.start;
            let (ty, ty_span) = self.parse_type()?;
            let (name, name_tok) = self.expect_ident("variable name")?;
            self.expect(TokenKind::Eq, "'='")?;
            let init = self.parse_expr()?;
            let semi = self.expect(TokenKind::Semicolon, "';'")?;
            return Ok(Stmt::Let {
                is_const: false,
                ty,
                ty_span,
                name,
                name_span: name_tok.span,
                init,
                span: Span::new(start, semi.span.end),
            });
        }

        if self.looks_like_assign_target() {
            let target = self.parse_lvalue()?;
            let start = target.span.start;
            self.expect(TokenKind::Eq, "'='")?;
            let value = self.parse_expr()?;
            let semi = self.expect(TokenKind::Semicolon, "';'")?;
            return Ok(Stmt::Assign {
                target,
                value,
                span: Span::new(start, semi.span.end),
            });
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

        if self.check(TokenKind::KwFail) {
            let start = self.advance().span.start;
            let value = self.parse_expr()?;
            let semi = self.expect(TokenKind::Semicolon, "';'")?;
            return Ok(Stmt::Fail {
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

        if self.check(TokenKind::KwSwitch) {
            return self.parse_switch();
        }

        if self.check(TokenKind::LBrace) {
            let block = self.parse_block()?;
            return Ok(Stmt::Block(block));
        }

        let expr = self.parse_expr()?;
        self.expect(TokenKind::Semicolon, "';'")?;
        Ok(Stmt::Expr(expr))
    }

    fn looks_like_assign_target(&self) -> bool {
        if !matches!(self.at().kind, TokenKind::Ident(_)) {
            return false;
        }
        let mut i = self.pos + 1;
        while matches!(self.tokens.get(i).map(|t| &t.kind), Some(TokenKind::Dot)) {
            if !matches!(
                self.tokens.get(i + 1).map(|t| &t.kind),
                Some(TokenKind::Ident(_))
            ) {
                return false;
            }
            i += 2;
        }
        matches!(self.tokens.get(i).map(|t| &t.kind), Some(TokenKind::Eq))
    }

    fn parse_lvalue(&mut self) -> Result<LValue, Diagnostic> {
        let (root, root_tok) = self.expect_ident("variable name")?;
        let start = root_tok.span.start;
        let mut fields = Vec::new();
        while self.eat(TokenKind::Dot) {
            let (name, tok) = self.expect_ident("field name")?;
            fields.push(FieldStep {
                name,
                span: tok.span,
            });
        }
        let end = self.prev_end;
        Ok(LValue {
            root,
            root_span: root_tok.span,
            fields,
            span: Span::new(start, end),
        })
    }

    fn parse_if(&mut self) -> Result<IfStmt, Diagnostic> {
        let start = self.expect(TokenKind::KwIf, "'if'")?.span.start;
        let cond = if self.check(TokenKind::LParen) {
            self.advance();
            let cond = self.parse_expr()?;
            self.expect(TokenKind::RParen, "')'")?;
            IfCond::Expr(cond)
        } else {
            let cond_start = self.at().span;
            let expr = self.parse_expr()?;
            if self.eat(TokenKind::KwIs) {
                let pattern = self.parse_pattern()?;
                let span = Span::new(cond_start.start, pattern.span.end);
                IfCond::Is {
                    expr,
                    pattern,
                    span,
                }
            } else {
                return Err(Diagnostic::new(
                    cond_start,
                    format!("expected '(', found {}", describe(&self.at().kind)),
                ));
            }
        };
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

    fn parse_switch(&mut self) -> Result<Stmt, Diagnostic> {
        let start = self.expect(TokenKind::KwSwitch, "'switch'")?.span.start;
        let previous = self.allow_explicit_struct_literal;
        self.allow_explicit_struct_literal = false;
        let scrutinee = self.parse_expr();
        self.allow_explicit_struct_literal = previous;
        let scrutinee = scrutinee?;
        self.expect(TokenKind::LBrace, "'{'")?;
        let mut arms = Vec::new();
        while !self.check(TokenKind::RBrace) && !self.at_eof() {
            if self.check(TokenKind::KwCase) {
                let arm_start = self.advance().span.start;
                let mut patterns = vec![self.parse_pattern()?];
                while self.eat(TokenKind::Comma) {
                    patterns.push(self.parse_pattern()?);
                }
                self.expect(TokenKind::Colon, "':'")?;
                let mut body = Vec::new();
                while !self.check(TokenKind::KwCase)
                    && !self.check(TokenKind::KwDefault)
                    && !self.check(TokenKind::RBrace)
                    && !self.at_eof()
                {
                    body.push(self.parse_stmt()?);
                }
                arms.push(SwitchArm {
                    patterns,
                    is_default: false,
                    body,
                    span: Span::new(arm_start, self.prev_end),
                });
            } else if self.check(TokenKind::KwDefault) {
                let arm_start = self.advance().span.start;
                self.expect(TokenKind::Colon, "':'")?;
                let mut body = Vec::new();
                while !self.check(TokenKind::KwCase)
                    && !self.check(TokenKind::KwDefault)
                    && !self.check(TokenKind::RBrace)
                    && !self.at_eof()
                {
                    body.push(self.parse_stmt()?);
                }
                arms.push(SwitchArm {
                    patterns: Vec::new(),
                    is_default: true,
                    body,
                    span: Span::new(arm_start, self.prev_end),
                });
            } else {
                return Err(self.here_error("expected 'case' or 'default'"));
            }
        }
        let end = self.expect(TokenKind::RBrace, "'}'")?.span.end;
        Ok(Stmt::Switch {
            scrutinee,
            arms,
            span: Span::new(start, end),
        })
    }

    fn parse_pattern(&mut self) -> Result<Pattern, Diagnostic> {
        let start = self.at().span.start;
        match self.at().kind.clone() {
            TokenKind::Int(n) => {
                let tok = self.advance();
                Ok(Pattern {
                    kind: PatternKind::Literal(Literal::Int(n)),
                    span: tok.span,
                })
            }
            TokenKind::Str(s) => {
                let tok = self.advance();
                Ok(Pattern {
                    kind: PatternKind::Literal(Literal::Str(s)),
                    span: tok.span,
                })
            }
            TokenKind::KwTrue => {
                let tok = self.advance();
                Ok(Pattern {
                    kind: PatternKind::Literal(Literal::Bool(true)),
                    span: tok.span,
                })
            }
            TokenKind::KwFalse => {
                let tok = self.advance();
                Ok(Pattern {
                    kind: PatternKind::Literal(Literal::Bool(false)),
                    span: tok.span,
                })
            }
            TokenKind::Minus => {
                self.advance();
                match self.at().kind.clone() {
                    TokenKind::Int(n) => {
                        let tok = self.advance();
                        let value = n.checked_neg().ok_or_else(|| {
                            Diagnostic::new(
                                Span::new(start, tok.span.end),
                                "integer literal out of range",
                            )
                        })?;
                        Ok(Pattern {
                            kind: PatternKind::Literal(Literal::Int(value)),
                            span: Span::new(start, tok.span.end),
                        })
                    }
                    _ => Err(self.here_error(format!(
                        "expected integer literal, found {}",
                        describe(&self.at().kind)
                    ))),
                }
            }
            TokenKind::Ident(name) => {
                let tok = self.advance();
                if self.eat(TokenKind::Dot) {
                    let (variant, vtok) = self.expect_ident("variant name")?;
                    let bindings = if self.check(TokenKind::LParen) {
                        self.parse_pattern_bindings()?
                    } else {
                        Vec::new()
                    };
                    let end = self.prev_end;
                    Ok(Pattern {
                        kind: PatternKind::Variant {
                            enum_name: Some((name, tok.span)),
                            variant,
                            variant_span: vtok.span,
                            bindings,
                        },
                        span: Span::new(start, end),
                    })
                } else if self.check(TokenKind::LParen) {
                    let bindings = self.parse_pattern_bindings()?;
                    let end = self.prev_end;
                    Ok(Pattern {
                        kind: PatternKind::Variant {
                            enum_name: None,
                            variant: name,
                            variant_span: tok.span,
                            bindings,
                        },
                        span: Span::new(start, end),
                    })
                } else {
                    Ok(Pattern {
                        kind: PatternKind::Name(name),
                        span: tok.span,
                    })
                }
            }
            _ => Err(self.here_error(format!(
                "expected pattern, found {}",
                describe(&self.at().kind)
            ))),
        }
    }

    fn parse_pattern_bindings(&mut self) -> Result<Vec<PatternBinding>, Diagnostic> {
        self.expect(TokenKind::LParen, "'('")?;
        let mut bindings = Vec::new();
        if !self.check(TokenKind::RParen) {
            loop {
                let is_take = self.eat(TokenKind::KwTake);
                let (name, tok) = self.expect_ident("binding name")?;
                bindings.push(PatternBinding {
                    is_take,
                    name,
                    span: tok.span,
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
        Ok(bindings)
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
        if self.check(TokenKind::KwTry) {
            self.advance();
            let expr = self.parse_unary()?;
            let catch = if self.check(TokenKind::KwCatch) {
                let catch_tok = self.advance();
                let (binder, binder_tok) = self.expect_ident("catch binding name")?;
                let body = self.parse_block()?;
                let catch_span = Span::new(catch_tok.span.start, body.span.end);
                Some(CatchClause {
                    binder,
                    binder_span: binder_tok.span,
                    body,
                    span: catch_span,
                })
            } else {
                None
            };
            let span = Span::new(start, self.prev_end);
            return Ok(Expr::Try {
                expr: Box::new(expr),
                catch,
                span,
            });
        }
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
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.at().span.start;
        let mut expr = self.parse_primary()?;
        loop {
            if !self.check(TokenKind::Dot) {
                break;
            }
            self.advance();
            let (field_name, field_tok) = self.expect_ident("field name")?;
            if self.check(TokenKind::LParen) {
                let args = self.parse_arg_list()?;
                let span = Span::new(start, self.prev_end);
                if let Expr::Ident(type_name, type_span) = expr {
                    return Ok(Expr::QualifiedCall {
                        type_name,
                        type_name_span: type_span,
                        variant: field_name,
                        variant_span: field_tok.span,
                        args,
                        span,
                    });
                }
                return Ok(Expr::MethodCall {
                    receiver: Box::new(expr),
                    method: field_name,
                    method_span: field_tok.span,
                    args,
                    span,
                });
            }
            let span = Span::new(start, field_tok.span.end);
            expr = Expr::Field {
                object: Box::new(expr),
                field: field_name,
                field_span: field_tok.span,
                span,
            };
        }
        Ok(expr)
    }

    fn parse_nested_expr(&mut self) -> Result<Expr, Diagnostic> {
        let previous = self.allow_explicit_struct_literal;
        self.allow_explicit_struct_literal = true;
        let result = self.parse_expr();
        self.allow_explicit_struct_literal = previous;
        result
    }

    fn parse_arg_list(&mut self) -> Result<Vec<Expr>, Diagnostic> {
        self.expect(TokenKind::LParen, "'('")?;
        let mut args = Vec::new();
        if !self.check(TokenKind::RParen) {
            loop {
                args.push(self.parse_nested_expr()?);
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
        Ok(args)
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
                if self.allow_explicit_struct_literal && self.check(TokenKind::LBrace) {
                    let fields = self.parse_struct_literal_fields()?;
                    let span = Span::new(start, self.prev_end);
                    Ok(Expr::StructLiteral {
                        type_name: Some((name, name_tok.span)),
                        fields,
                        span,
                    })
                } else if self.check(TokenKind::LParen) {
                    let args = self.parse_arg_list()?;
                    let span = Span::new(start, self.prev_end);
                    Ok(Expr::Call { name, args, span })
                } else {
                    Ok(Expr::Ident(name, name_tok.span))
                }
            }
            TokenKind::LBrace => {
                let fields = self.parse_struct_literal_fields()?;
                let span = Span::new(start, self.prev_end);
                Ok(Expr::StructLiteral {
                    type_name: None,
                    fields,
                    span,
                })
            }
            TokenKind::LParen => {
                self.advance();
                let expr = self.parse_nested_expr()?;
                self.expect(TokenKind::RParen, "')'")?;
                Ok(expr)
            }
            _ => Err(self.here_error(format!(
                "expected expression, found {}",
                describe(&self.at().kind)
            ))),
        }
    }

    fn parse_struct_literal_fields(&mut self) -> Result<StructLiteralFields, Diagnostic> {
        self.expect(TokenKind::LBrace, "'{'")?;
        if self.check(TokenKind::RBrace) {
            self.advance();
            return Ok(StructLiteralFields::Positional(Vec::new()));
        }

        let starts_named = matches!(self.at().kind, TokenKind::Ident(_))
            && matches!(self.peek_next_kind(), Some(TokenKind::Eq));

        if starts_named {
            let mut fields = Vec::new();
            loop {
                let is_named = matches!(self.at().kind, TokenKind::Ident(_))
                    && matches!(self.peek_next_kind(), Some(TokenKind::Eq));
                if !is_named {
                    return Err(self.here_error("cannot mix positional and named fields"));
                }
                let (name, name_tok) = self.expect_ident("field name")?;
                self.expect(TokenKind::Eq, "'='")?;
                let value = self.parse_nested_expr()?;
                fields.push(NamedField {
                    name,
                    name_span: name_tok.span,
                    value,
                });
                if self.eat(TokenKind::Comma) {
                    if self.check(TokenKind::RBrace) {
                        break;
                    }
                    continue;
                }
                break;
            }
            self.expect(TokenKind::RBrace, "'}'")?;
            Ok(StructLiteralFields::Named(fields))
        } else {
            let mut values = Vec::new();
            loop {
                if self.check(TokenKind::RBrace) {
                    break;
                }
                let looks_named = matches!(self.at().kind, TokenKind::Ident(_))
                    && matches!(self.peek_next_kind(), Some(TokenKind::Eq));
                if looks_named {
                    return Err(self.here_error("cannot mix positional and named fields"));
                }
                values.push(self.parse_nested_expr()?);
                if self.eat(TokenKind::Comma) {
                    if self.check(TokenKind::RBrace) {
                        break;
                    }
                    continue;
                }
                break;
            }
            self.expect(TokenKind::RBrace, "'}'")?;
            Ok(StructLiteralFields::Positional(values))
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
        TokenKind::Dot => "'.'",
        TokenKind::Colon => "':'",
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
        TokenKind::KwTry => "'try'",
        TokenKind::KwCatch => "'catch'",
        TokenKind::KwFail => "'fail'",
        TokenKind::KwTrue => "'true'",
        TokenKind::KwFalse => "'false'",
        TokenKind::KwInt => "'int'",
        TokenKind::KwBool => "'bool'",
        TokenKind::KwString => "'string'",
        TokenKind::KwVoid => "'void'",
        TokenKind::KwStruct => "'struct'",
        TokenKind::KwEnum => "'enum'",
        TokenKind::KwInterface => "'interface'",
        TokenKind::KwSwitch => "'switch'",
        TokenKind::KwCase => "'case'",
        TokenKind::KwDefault => "'default'",
        TokenKind::KwIs => "'is'",
        TokenKind::KwInout => "'inout'",
        TokenKind::KwTake => "'take'",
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
                .map(|p| (p.ty.clone(), p.name.as_str()))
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
    fn parses_struct_and_enum_declarations_with_forward_refs() {
        let program = parse_src(
            "struct Outer { Inner inner; } struct Inner { int v; } enum Shape { Circle(int r), Rect(int w, int h,), Empty }",
        )
        .unwrap();
        assert_eq!(program.types.len(), 3);
        match &program.types[0] {
            TypeDecl::Struct(s) => {
                assert_eq!(s.name, "Outer");
                assert_eq!(s.fields.len(), 1);
                assert_eq!(s.fields[0].ty, Type::Named("Inner".into()));
            }
            other => panic!("expected struct, got {:?}", other),
        }
        match &program.types[1] {
            TypeDecl::Struct(s) => {
                assert_eq!(s.name, "Inner");
                assert_eq!(s.fields[0].name, "v");
            }
            other => panic!("expected struct, got {:?}", other),
        }
        match &program.types[2] {
            TypeDecl::Enum(e) => {
                assert_eq!(e.name, "Shape");
                assert_eq!(e.variants.len(), 3);
                assert_eq!(e.variants[0].name, "Circle");
                assert_eq!(e.variants[0].fields.len(), 1);
                assert_eq!(e.variants[1].name, "Rect");
                assert_eq!(e.variants[1].fields.len(), 2);
                assert_eq!(e.variants[2].name, "Empty");
                assert!(e.variants[2].fields.is_empty());
            }
            other => panic!("expected enum, got {:?}", other),
        }

        let program = parse_src("struct Point { int x; int y = 0; }").unwrap();
        match &program.types[0] {
            TypeDecl::Struct(s) => {
                assert_eq!(s.fields[0].name, "x");
                assert!(s.fields[0].default.is_none());
                assert_eq!(s.fields[1].name, "y");
                assert!(matches!(s.fields[1].default, Some(Expr::Int(0, _))));
            }
            other => panic!("expected struct, got {:?}", other),
        }
    }

    #[test]
    fn parses_struct_literal_forms() {
        let program = parse_src(
            "int f() { Point p = { 3, 4 }; Point q = { y = 4, x = 3, }; Point r = Point { 3, 4 }; return { 1, 2 }; }",
        )
        .unwrap();
        let stmts = &program.functions[0].body.stmts;
        match &stmts[0] {
            Stmt::Let { init, .. } => match init {
                Expr::StructLiteral {
                    type_name: None,
                    fields: StructLiteralFields::Positional(values),
                    ..
                } => assert_eq!(values.len(), 2),
                other => panic!("expected bare positional literal, got {:?}", other),
            },
            other => panic!("expected let, got {:?}", other),
        }
        match &stmts[1] {
            Stmt::Let { init, .. } => match init {
                Expr::StructLiteral {
                    type_name: None,
                    fields: StructLiteralFields::Named(fields),
                    ..
                } => {
                    let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
                    assert_eq!(names, vec!["y", "x"]);
                }
                other => panic!("expected bare named literal, got {:?}", other),
            },
            other => panic!("expected let, got {:?}", other),
        }
        match &stmts[2] {
            Stmt::Let { init, .. } => match init {
                Expr::StructLiteral {
                    type_name: Some((name, _)),
                    fields: StructLiteralFields::Positional(values),
                    ..
                } => {
                    assert_eq!(name, "Point");
                    assert_eq!(values.len(), 2);
                }
                other => panic!("expected explicit literal, got {:?}", other),
            },
            other => panic!("expected let, got {:?}", other),
        }
        match &stmts[3] {
            Stmt::Return {
                value: Some(expr), ..
            } => match expr {
                Expr::StructLiteral {
                    type_name: None,
                    fields: StructLiteralFields::Positional(values),
                    ..
                } => assert_eq!(values.len(), 2),
                other => panic!("expected bare return literal, got {:?}", other),
            },
            other => panic!("expected return, got {:?}", other),
        }

        let err = parse_src("void f() { Point p = { 1, y = 2 }; }").unwrap_err();
        assert!(
            err.message
                .contains("cannot mix positional and named fields"),
            "message was {}",
            err.message
        );
        let err = parse_src("void f() { Point p = { y = 2, 1 }; }").unwrap_err();
        assert!(
            err.message
                .contains("cannot mix positional and named fields"),
            "message was {}",
            err.message
        );
    }

    #[test]
    fn parses_field_access_chains_and_qualified_variant_calls() {
        let expr = ret_expr("int f(Point a) { return a.x + a.b.c; }");
        match expr {
            Expr::Binary { left, right, .. } => {
                assert!(matches!(*left, Expr::Field { ref field, .. } if field == "x"));
                match *right {
                    Expr::Field { object, field, .. } => {
                        assert_eq!(field, "c");
                        assert!(matches!(*object, Expr::Field { ref field, .. } if field == "b"));
                    }
                    other => panic!("expected nested field, got {:?}", other),
                }
            }
            other => panic!("expected add, got {:?}", other),
        }

        let program =
            parse_src("int f() { Shape s = Shape.Circle(2); Shape e = Shape.Empty; Shape b = Circle(2); Shape z = Empty; return 0; }")
                .unwrap();
        let stmts = &program.functions[0].body.stmts;
        match &stmts[0] {
            Stmt::Let {
                init:
                    Expr::QualifiedCall {
                        type_name,
                        variant,
                        args,
                        ..
                    },
                ..
            } => {
                assert_eq!(type_name, "Shape");
                assert_eq!(variant, "Circle");
                assert_eq!(args.len(), 1);
            }
            other => panic!("expected qualified call, got {:?}", other),
        }
        match &stmts[1] {
            Stmt::Let {
                init: Expr::Field { object, field, .. },
                ..
            } => {
                assert!(matches!(**object, Expr::Ident(ref name, _) if name == "Shape"));
                assert_eq!(field, "Empty");
            }
            other => panic!("expected field path, got {:?}", other),
        }
        match &stmts[2] {
            Stmt::Let {
                init: Expr::Call { name, args, .. },
                ..
            } => {
                assert_eq!(name, "Circle");
                assert_eq!(args.len(), 1);
            }
            other => panic!("expected bare call, got {:?}", other),
        }
        match &stmts[3] {
            Stmt::Let {
                init: Expr::Ident(name, _),
                ..
            } => assert_eq!(name, "Empty"),
            other => panic!("expected ident, got {:?}", other),
        }
    }

    #[test]
    fn parses_m2_parameter_conventions() {
        let program = parse_src("void scale(inout Point p, take File f, int n) {}").unwrap();
        let f = &program.functions[0];
        let cs: Vec<_> = f.params.iter().map(|p| p.convention).collect();
        assert_eq!(
            cs,
            vec![
                ParamConvention::Inout,
                ParamConvention::Take,
                ParamConvention::ReadOnly
            ]
        );
        assert_eq!(f.params[0].ty, Type::Named("Point".into()));
        assert_eq!(f.params[0].name, "p");
        assert_eq!(f.params[1].ty, Type::Named("File".into()));
        assert_eq!(f.params[2].ty, Type::Int);
    }

    #[test]
    fn parses_m2_take_pattern_bindings() {
        let program = parse_src(
            "enum E { A(File f, int n) } int g(E e) { switch e { case A(take f, n): return n; } if e is A(take f, n) { return 0; } return 1; }",
        )
        .unwrap();
        let stmts = &program.functions[0].body.stmts;
        match &stmts[0] {
            Stmt::Switch { arms, .. } => match &arms[0].patterns[0].kind {
                PatternKind::Variant { bindings, .. } => {
                    assert_eq!(bindings.len(), 2);
                    assert!(bindings[0].is_take);
                    assert_eq!(bindings[0].name, "f");
                    assert!(!bindings[1].is_take);
                    assert_eq!(bindings[1].name, "n");
                }
                other => panic!("expected variant pattern, got {:?}", other),
            },
            other => panic!("expected switch, got {:?}", other),
        }
        match &stmts[1] {
            Stmt::If(ifstmt) => match &ifstmt.cond {
                IfCond::Is { pattern, .. } => match &pattern.kind {
                    PatternKind::Variant { bindings, .. } => {
                        assert_eq!(bindings.len(), 2);
                        assert!(bindings[0].is_take);
                        assert_eq!(bindings[0].name, "f");
                        assert!(!bindings[1].is_take);
                    }
                    other => panic!("expected variant pattern, got {:?}", other),
                },
                other => panic!("expected is condition, got {:?}", other),
            },
            other => panic!("expected if, got {:?}", other),
        }
        let err =
            parse_src("enum E { A(File f) } int g(E e) { switch e { case A(take): return 0; } }")
                .unwrap_err();
        assert!(
            err.message.contains("expected binding name"),
            "{}",
            err.message
        );
    }

    #[test]
    fn parses_m2_dot_call_forms() {
        let program =
            parse_src("void f(Point p) { p.inc(1); a.b.f(2); make().g(); p.x = 1; }").unwrap();
        let stmts = &program.functions[0].body.stmts;
        match &stmts[0] {
            Stmt::Expr(Expr::QualifiedCall {
                type_name,
                variant,
                args,
                ..
            }) => {
                assert_eq!(type_name, "p");
                assert_eq!(variant, "inc");
                assert_eq!(args.len(), 1);
            }
            other => panic!("expected qualified call, got {:?}", other),
        }
        match &stmts[1] {
            Stmt::Expr(Expr::MethodCall {
                receiver,
                method,
                args,
                ..
            }) => {
                assert_eq!(method, "f");
                assert_eq!(args.len(), 1);
                assert!(matches!(**receiver, Expr::Field { .. }));
            }
            other => panic!("expected method call, got {:?}", other),
        }
        match &stmts[2] {
            Stmt::Expr(Expr::MethodCall {
                receiver, method, ..
            }) => {
                assert_eq!(method, "g");
                assert!(matches!(**receiver, Expr::Call { .. }));
            }
            other => panic!("expected method call, got {:?}", other),
        }
        match &stmts[3] {
            Stmt::Assign { target, .. } => {
                assert_eq!(target.root, "p");
                assert_eq!(target.fields.len(), 1);
            }
            other => panic!("expected assignment, got {:?}", other),
        }
    }

    fn first_stmt(src: &str) -> Stmt {
        let program = parse_src(src).unwrap();
        program.functions[0].body.stmts[0].clone()
    }

    #[test]
    fn parses_switch_arms_and_alternative_literals() {
        let stmt = first_stmt(
            "int f(int x) { switch x { case 0, 1, -1: print_int(x); case 2: return 0; default: println(); } return 0; }",
        );
        match stmt {
            Stmt::Switch {
                scrutinee, arms, ..
            } => {
                assert!(matches!(scrutinee, Expr::Ident(ref name, _) if name == "x"));
                assert_eq!(arms.len(), 3);
                let values: Vec<i64> = arms[0]
                    .patterns
                    .iter()
                    .map(|p| match &p.kind {
                        PatternKind::Literal(Literal::Int(n)) => *n,
                        other => panic!("expected int literal, got {:?}", other),
                    })
                    .collect();
                assert_eq!(values, vec![0, 1, -1]);
                assert_eq!(arms[0].body.len(), 1);
                assert_eq!(arms[0].patterns.len(), 3);
                assert_eq!(arms[1].patterns.len(), 1);
                assert!(!arms[1].is_default);
                assert!(arms[2].is_default);
                assert!(arms[2].patterns.is_empty());
                assert_eq!(arms[2].body.len(), 1);
            }
            other => panic!("expected switch, got {:?}", other),
        }
    }

    #[test]
    fn parses_enum_variant_patterns() {
        let stmt = first_stmt(
            "int f(Shape s) { switch s { case Circle(r): return r; case Rect(w, h): return w; case Empty: return 0; case Shape.Empty: return 0; } return 0; }",
        );
        match stmt {
            Stmt::Switch { arms, .. } => {
                assert_eq!(arms.len(), 4);
                match &arms[0].patterns[0].kind {
                    PatternKind::Variant {
                        enum_name,
                        variant,
                        bindings,
                        ..
                    } => {
                        assert!(enum_name.is_none());
                        assert_eq!(variant, "Circle");
                        assert_eq!(bindings.len(), 1);
                        assert_eq!(bindings[0].name, "r");
                    }
                    other => panic!("expected variant pattern, got {:?}", other),
                }
                match &arms[1].patterns[0].kind {
                    PatternKind::Variant {
                        variant, bindings, ..
                    } => {
                        assert_eq!(variant, "Rect");
                        let names: Vec<&str> = bindings.iter().map(|b| b.name.as_str()).collect();
                        assert_eq!(names, vec!["w", "h"]);
                    }
                    other => panic!("expected variant pattern, got {:?}", other),
                }
                assert!(matches!(
                    arms[2].patterns[0].kind,
                    PatternKind::Name(ref name) if name == "Empty"
                ));
                match &arms[3].patterns[0].kind {
                    PatternKind::Variant {
                        enum_name,
                        variant,
                        bindings,
                        ..
                    } => {
                        assert!(matches!(enum_name, Some((name, _)) if name == "Shape"));
                        assert_eq!(variant, "Empty");
                        assert!(bindings.is_empty());
                    }
                    other => panic!("expected qualified variant pattern, got {:?}", other),
                }
            }
            other => panic!("expected switch, got {:?}", other),
        }
    }

    #[test]
    fn parses_if_is_patterns_and_else_if_chain() {
        let stmt = first_stmt(
            "int f(int x) { if x is 5 { return 1; } else if x is 6 { return 2; } else { return 3; } }",
        );
        match stmt {
            Stmt::If(outer) => {
                match &outer.cond {
                    IfCond::Is { pattern, .. } => {
                        assert!(matches!(
                            pattern.kind,
                            PatternKind::Literal(Literal::Int(5))
                        ));
                    }
                    other => panic!("expected is condition, got {:?}", other),
                }
                match outer.else_branch {
                    Some(ElseBranch::ElseIf(inner)) => {
                        match &inner.cond {
                            IfCond::Is { pattern, .. } => {
                                assert!(matches!(
                                    pattern.kind,
                                    PatternKind::Literal(Literal::Int(6))
                                ));
                            }
                            other => panic!("expected inner is, got {:?}", other),
                        }
                        assert!(matches!(inner.else_branch, Some(ElseBranch::Else(_))));
                    }
                    other => panic!("expected else-if, got {:?}", other),
                }
            }
            other => panic!("expected if, got {:?}", other),
        }

        let stmt = first_stmt("void f(Shape s) { if s is Circle(r) { print_int(r); } }");
        match stmt {
            Stmt::If(ifstmt) => match &ifstmt.cond {
                IfCond::Is { pattern, .. } => match &pattern.kind {
                    PatternKind::Variant {
                        variant, bindings, ..
                    } => {
                        assert_eq!(variant, "Circle");
                        assert_eq!(bindings[0].name, "r");
                    }
                    other => panic!("expected variant pattern, got {:?}", other),
                },
                other => panic!("expected is condition, got {:?}", other),
            },
            other => panic!("expected if, got {:?}", other),
        }
    }

    #[test]
    fn reports_pattern_and_switch_syntax_errors_with_spans() {
        let src = "int f(int x) { switch x { case 1: return 0; case: return 1; } return 0; }";
        let err = parse_src(src).unwrap_err();
        let colon = src.rfind("case:").unwrap() + "case".len();
        assert!(
            err.message.contains("expected pattern"),
            "message was {}",
            err.message
        );
        assert_eq!(err.span.start, colon);

        let src = "int f(Shape s) { switch s { case Circle(1): return 0; } return 0; }";
        let err = parse_src(src).unwrap_err();
        assert!(
            err.message.contains("binding name"),
            "message was {}",
            err.message
        );
        assert_eq!(err.span.start, src.find("1): return").unwrap());

        let src = "int f(int x) { if x is 0, 1 { return 0; } return 0; }";
        let err = parse_src(src).unwrap_err();
        assert!(
            err.message.contains("expected '{'"),
            "message was {}",
            err.message
        );
        assert_eq!(err.span.start, src.find(", 1").unwrap());

        let src = "int f(int x) { switch x { case 0 return 0; } return 0; }";
        let err = parse_src(src).unwrap_err();
        assert!(
            err.message.contains("expected ':'"),
            "message was {}",
            err.message
        );
        assert_eq!(err.span.start, src.find("return 0; } return 0").unwrap());

        let src = "int f(int x) { switch x { case 0: return 0;";
        let err = parse_src(src).unwrap_err();
        assert!(
            err.message.contains("expected '}'"),
            "message was {}",
            err.message
        );
        assert_eq!(err.span, Span::new(src.len(), src.len()));
    }

    #[test]
    fn parses_explicit_struct_literals_inside_switch_scrutinees() {
        let stmt = first_stmt(
            "int f(Point p) { switch probe(Point { 1 }) { case 0: return 0; default: return 1; } }",
        );
        match stmt {
            Stmt::Switch { scrutinee, .. } => match scrutinee {
                Expr::Call { name, args, .. } => {
                    assert_eq!(name, "probe");
                    assert_eq!(args.len(), 1);
                    match &args[0] {
                        Expr::StructLiteral {
                            type_name: Some((name, _)),
                            fields: StructLiteralFields::Positional(values),
                            ..
                        } => {
                            assert_eq!(name, "Point");
                            assert_eq!(values.len(), 1);
                        }
                        other => panic!("expected explicit literal argument, got {:?}", other),
                    }
                }
                other => panic!("expected call scrutinee, got {:?}", other),
            },
            other => panic!("expected switch, got {:?}", other),
        }

        let stmt = first_stmt(
            "int f() { switch (Point { 1, 2 }).x { case 0: return 0; default: return 1; } }",
        );
        match stmt {
            Stmt::Switch { scrutinee, .. } => match scrutinee {
                Expr::Field { object, field, .. } => {
                    assert_eq!(field, "x");
                    match *object {
                        Expr::StructLiteral {
                            type_name: Some((name, _)),
                            fields: StructLiteralFields::Positional(values),
                            ..
                        } => {
                            assert_eq!(name, "Point");
                            assert_eq!(values.len(), 2);
                        }
                        other => panic!("expected explicit literal object, got {:?}", other),
                    }
                }
                other => panic!("expected field scrutinee, got {:?}", other),
            },
            other => panic!("expected switch, got {:?}", other),
        }
    }

    #[test]
    fn parses_field_assignment_lvalues() {
        let program = parse_src("void f(Point p) { p.x = 5; a.b.c = 1; }").unwrap();
        let stmts = &program.functions[0].body.stmts;
        match &stmts[0] {
            Stmt::Assign { target, .. } => {
                assert_eq!(target.root, "p");
                let fields: Vec<&str> = target.fields.iter().map(|f| f.name.as_str()).collect();
                assert_eq!(fields, vec!["x"]);
            }
            other => panic!("expected field assign, got {:?}", other),
        }
        match &stmts[1] {
            Stmt::Assign { target, .. } => {
                assert_eq!(target.root, "a");
                let fields: Vec<&str> = target.fields.iter().map(|f| f.name.as_str()).collect();
                assert_eq!(fields, vec!["b", "c"]);
            }
            other => panic!("expected chained field assign, got {:?}", other),
        }
    }

    #[test]
    fn allows_trailing_commas_in_parameter_and_argument_lists() {
        let program = parse_src("int add(int a, int b,) { return a + b; }").unwrap();
        assert_eq!(program.functions[0].params.len(), 2);

        let program = parse_src("int main() { print_int(add(1, 2,),); return 0; }").unwrap();
        assert_eq!(program.functions[0].name, "main");
    }

    #[test]
    fn parses_m3_generic_declarations_and_bounds() {
        let program = parse_src(
            "struct Box<T> { T value; } enum Option<T> { Some(T value), None } struct Pair<A, B,> { A first; B second; } T max<T: Ordered + Copyable,>(T a, T b) { return a; }",
        )
        .unwrap();
        match &program.types[0] {
            TypeDecl::Struct(s) => {
                assert_eq!(s.name, "Box");
                assert_eq!(s.type_params.len(), 1);
                assert_eq!(s.type_params[0].name, "T");
                assert_eq!(s.fields[0].ty, Type::Named("T".into()));
            }
            other => panic!("expected struct, got {:?}", other),
        }
        match &program.types[1] {
            TypeDecl::Enum(e) => {
                assert_eq!(e.name, "Option");
                assert_eq!(e.type_params[0].name, "T");
                assert_eq!(e.variants[0].fields[0].ty, Type::Named("T".into()));
            }
            other => panic!("expected enum, got {:?}", other),
        }
        match &program.types[2] {
            TypeDecl::Struct(s) => {
                let names: Vec<&str> = s.type_params.iter().map(|p| p.name.as_str()).collect();
                assert_eq!(names, vec!["A", "B"]);
            }
            other => panic!("expected struct, got {:?}", other),
        }
        let f = &program.functions[0];
        assert_eq!(f.type_params.len(), 1);
        assert_eq!(f.type_params[0].name, "T");
        let bounds: Vec<&str> = f.type_params[0]
            .bounds
            .iter()
            .map(|b| b.name.as_str())
            .collect();
        assert_eq!(bounds, vec!["Ordered", "Copyable"]);
        assert_eq!(f.ret, Type::Named("T".into()));

        let err = parse_src("struct Box<T:> { T value; }").unwrap_err();
        assert!(
            err.message.contains("expected interface name"),
            "{}",
            err.message
        );
        let err = parse_src("struct Box<,> { }").unwrap_err();
        assert!(
            err.message.contains("expected type parameter name"),
            "{}",
            err.message
        );
    }

    #[test]
    fn parses_m3_generic_type_arguments_and_disambiguates_comparisons() {
        let src = "struct Box<T> { T value; } int f() { Box<Box<int>> b = Box { value = Box { value = 1 } }; bool c = 1 < 2; return 0; }";
        let program = parse_src(src).unwrap();
        let stmts = &program.functions[0].body.stmts;
        match &stmts[0] {
            Stmt::Let { ty, .. } => assert_eq!(
                *ty,
                Type::Generic {
                    name: "Box".into(),
                    args: vec![Type::Generic {
                        name: "Box".into(),
                        args: vec![Type::Int],
                    }],
                }
            ),
            other => panic!("expected let, got {:?}", other),
        }
        match &stmts[1] {
            Stmt::Let { init, .. } => {
                assert!(matches!(
                    init,
                    Expr::Binary {
                        op: BinaryOp::Lt,
                        ..
                    }
                ));
            }
            other => panic!("expected let with comparison, got {:?}", other),
        }
        let err = parse_src(
            "struct Box<T> { T value; } int f() { Box<int,> b = Box { value = 1 }; return 0; }",
        )
        .unwrap_or_else(|_| panic!("trailing comma in type args should parse"));
        assert_eq!(err.types.len(), 1);
        let err = parse_src(
            "struct Box<T> { T value; } int f() { Box<> b = Box { value = 1 }; return 0; }",
        )
        .unwrap_err();
        assert!(err.message.contains("expected type"), "{}", err.message);
    }

    #[test]
    fn parses_m3_interfaces_and_self_type() {
        let program = parse_src(
            "interface Ordered { bool less(Self a, Self b); } interface P { void show(Self s); }",
        )
        .unwrap();
        assert_eq!(program.interfaces.len(), 2);
        let ordered = &program.interfaces[0];
        assert_eq!(ordered.name, "Ordered");
        assert_eq!(ordered.methods.len(), 1);
        let less = &ordered.methods[0];
        assert_eq!(less.name, "less");
        assert_eq!(less.ret, Type::Bool);
        assert_eq!(less.params.len(), 2);
        assert_eq!(less.params[0].ty, Type::SelfType);
        assert_eq!(less.params[1].ty, Type::SelfType);
        let show = &program.interfaces[1].methods[0];
        assert_eq!(show.ret, Type::Void);
        assert_eq!(show.params[0].ty, Type::SelfType);

        let err = parse_src("interface Bad { bool less(Self a, Self b) }").unwrap_err();
        assert!(err.message.contains("expected ';'"), "{}", err.message);
        let err = parse_src("interface Bad { bool less(Self a) { return true; } }").unwrap_err();
        assert!(err.message.contains("expected ';'"), "{}", err.message);
        let program = parse_src("int f(Self x) { return 0; }").unwrap();
        assert_eq!(program.functions[0].params[0].ty, Type::SelfType);
    }

    #[test]
    fn parses_m4_try_catch_fail() {
        let program = parse_src("int f() { int n = try parse_int(text); return n; }").unwrap();
        match &program.functions[0].body.stmts[0] {
            Stmt::Let { init, .. } => match init {
                Expr::Try { expr, catch, span } => {
                    assert!(
                        matches!(expr.as_ref(), Expr::Call { name, .. } if name == "parse_int")
                    );
                    assert!(catch.is_none());
                    let src = "int f() { int n = try parse_int(text); return n; }";
                    assert_eq!(span.start, src.find("try").unwrap());
                }
                other => panic!("expected try init, got {:?}", other),
            },
            other => panic!("expected let, got {:?}", other),
        }

        let src = "int f() { int port = try parse_port(c) catch err { print_string(err); return 8080; }; return port; }";
        let program = parse_src(src).unwrap();
        match &program.functions[0].body.stmts[0] {
            Stmt::Let {
                init:
                    Expr::Try {
                        expr,
                        catch: Some(catch),
                        span,
                    },
                ..
            } => {
                assert!(matches!(expr.as_ref(), Expr::Call { name, .. } if name == "parse_port"));
                assert_eq!(catch.binder, "err");
                let binder_pos = src.find("err {").unwrap();
                assert_eq!(catch.binder_span.start, binder_pos);
                assert_eq!(catch.body.stmts.len(), 2);
                assert!(matches!(catch.body.stmts[0], Stmt::Expr(Expr::Call { .. })));
                assert!(matches!(
                    catch.body.stmts[1],
                    Stmt::Return { value: Some(_), .. }
                ));
                assert_eq!(span.start, src.find("try").unwrap());
                assert_eq!(span.end, src.find("};").unwrap() + 1);
            }
            other => panic!("expected try/catch let, got {:?}", other),
        }

        let src = "Result<int, string> load(string p) { fail \"x\"; }";
        let program = parse_src(src).unwrap();
        match &program.functions[0].body.stmts[0] {
            Stmt::Fail { value, span } => {
                assert!(matches!(value, Expr::Str(s, _) if s == "x"));
                assert_eq!(span.start, src.find("fail").unwrap());
                assert_eq!(span.end, src.find("\"x\";").unwrap() + 4);
            }
            other => panic!("expected fail, got {:?}", other),
        }
    }

    #[test]
    fn parses_m4_try_precedence_and_nesting() {
        fn init_of(src: &str) -> Expr {
            let program = parse_src(src).unwrap();
            match &program.functions[0].body.stmts[0] {
                Stmt::Let { init, .. } => init.clone(),
                other => panic!("expected let, got {:?}", other),
            }
        }
        match init_of("int f() { int x = 1 + try g(); return x; }") {
            Expr::Binary {
                op: BinaryOp::Add,
                right,
                ..
            } => {
                assert!(matches!(right.as_ref(), Expr::Try { .. }));
            }
            other => panic!("expected add, got {:?}", other),
        }
        match init_of("int f() { int x = try g() + 1; return x; }") {
            Expr::Binary {
                op: BinaryOp::Add,
                left,
                ..
            } => {
                assert!(matches!(left.as_ref(), Expr::Try { .. }));
            }
            other => panic!("expected add, got {:?}", other),
        }
        match init_of("int f() { int x = try g() catch e { return 0; } + 2; return x; }") {
            Expr::Binary {
                op: BinaryOp::Add,
                left,
                ..
            } => {
                assert!(matches!(left.as_ref(), Expr::Try { catch: Some(_), .. }));
            }
            other => panic!("expected add, got {:?}", other),
        }
        match init_of("int f() { int x = (try g()).y; return x; }") {
            Expr::Field { object, .. } => {
                assert!(matches!(object.as_ref(), Expr::Try { .. }));
            }
            other => panic!("expected field, got {:?}", other),
        }
        match init_of("int f() { int x = try g().y; return x; }") {
            Expr::Try { expr, .. } => {
                assert!(matches!(expr.as_ref(), Expr::Field { .. }));
            }
            other => panic!("expected try, got {:?}", other),
        }
        match init_of("int f() { int x = try try g(); return x; }") {
            Expr::Try { expr, .. } => {
                assert!(matches!(expr.as_ref(), Expr::Try { .. }));
            }
            other => panic!("expected nested try, got {:?}", other),
        }
        let program = parse_src("int f() { try g(); return 0; }").unwrap();
        assert!(matches!(
            &program.functions[0].body.stmts[0],
            Stmt::Expr(Expr::Try { catch: None, .. })
        ));
    }

    #[test]
    fn reports_m4_syntax_errors() {
        for (src, needle) in [
            ("int f() { try }", "expected expression"),
            (
                "int f() { int x = try g() catch { return 0; }; return x; }",
                "expected catch binding name",
            ),
            (
                "int f() { int x = try g() catch e 1; return x; }",
                "expected '{'",
            ),
            ("int f() { fail; }", "expected expression"),
            ("int f() { fail 1 }", "expected ';'"),
        ] {
            let err = parse_src(src).unwrap_err();
            assert!(
                err.message.contains(needle),
                "src {:?}: {}",
                src,
                err.message
            );
        }
    }

    #[test]
    fn parses_m3_prelude_source() {
        let program = crate::prelude::program();
        let interfaces: Vec<&str> = program.interfaces.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(
            interfaces,
            vec!["Equatable", "Ordered", "Add", "Sub", "Mul", "Div", "Rem"]
        );
        let structs_enums: Vec<String> = program
            .types
            .iter()
            .map(|t| match t {
                TypeDecl::Struct(s) => format!("struct {}", s.name),
                TypeDecl::Enum(e) => {
                    let variants: Vec<String> = e
                        .variants
                        .iter()
                        .map(|v| {
                            let params: Vec<String> = v
                                .fields
                                .iter()
                                .map(|f| format!("{} {}", f.ty, f.name))
                                .collect();
                            if params.is_empty() {
                                v.name.clone()
                            } else {
                                format!("{}({})", v.name, params.join(", "))
                            }
                        })
                        .collect();
                    format!(
                        "enum {}<{}> {{ {} }}",
                        e.name,
                        e.type_params
                            .iter()
                            .map(|p| p.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", "),
                        variants.join(", ")
                    )
                }
            })
            .collect();
        assert_eq!(
            structs_enums,
            vec![
                "enum Option<T> { Some(T value), None }",
                "enum Result<T, E> { Ok(T value), Error(E error) }",
            ]
        );
    }
}
