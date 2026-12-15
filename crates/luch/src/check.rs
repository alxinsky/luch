use std::collections::HashMap;

use crate::ast::*;
use crate::builtins;
use crate::diag::Diagnostic;
use crate::span::Span;

pub fn check(program: &Program) -> Result<(), Vec<Diagnostic>> {
    let mut checker = Checker {
        functions: HashMap::new(),
        errors: Vec::new(),
    };
    checker.check_program(program);
    if checker.errors.is_empty() {
        Ok(())
    } else {
        Err(checker.errors)
    }
}

#[derive(Clone)]
struct FnSig {
    params: Vec<Type>,
    ret: Type,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VarKind {
    Mutable,
    Const,
    Param,
}

#[derive(Clone)]
struct VarInfo {
    ty: Type,
    kind: VarKind,
}

struct Checker {
    functions: HashMap<String, FnSig>,
    errors: Vec<Diagnostic>,
}

impl Checker {
    fn check_program(&mut self, program: &Program) {
        let mut duplicate = vec![false; program.functions.len()];
        for (i, f) in program.functions.iter().enumerate() {
            if self.functions.contains_key(&f.name) {
                self.errors.push(Diagnostic::new(
                    f.span,
                    format!("duplicate function '{}'", f.name),
                ));
                duplicate[i] = true;
                continue;
            }
            self.functions.insert(
                f.name.clone(),
                FnSig {
                    params: f.params.iter().map(|p| p.ty.clone()).collect(),
                    ret: f.ret.clone(),
                },
            );
        }
        for (i, f) in program.functions.iter().enumerate() {
            if duplicate[i] {
                continue;
            }
            self.check_function(f);
        }
    }

    fn check_function(&mut self, f: &Function) {
        let mut scopes: Vec<HashMap<String, VarInfo>> = vec![HashMap::new()];
        for p in &f.params {
            if p.ty == Type::Void {
                self.push_error(p.span, "type 'void' is only allowed as a return type");
            }
            let scope = scopes.last_mut().unwrap();
            if scope.contains_key(&p.name) {
                self.push_error(p.span, format!("duplicate parameter '{}'", p.name));
            } else {
                scope.insert(
                    p.name.clone(),
                    VarInfo {
                        ty: p.ty.clone(),
                        kind: VarKind::Param,
                    },
                );
            }
        }
        self.check_block_body(&f.body, &mut scopes, f);
        if f.ret != Type::Void && !block_returns(&f.body) {
            self.push_error(f.span, format!("missing return in function '{}'", f.name));
        }
    }

    fn check_block(
        &mut self,
        block: &Block,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        f: &Function,
    ) {
        scopes.push(HashMap::new());
        self.check_block_body(block, scopes, f);
        scopes.pop();
    }

    fn check_block_body(
        &mut self,
        block: &Block,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        f: &Function,
    ) {
        for stmt in &block.stmts {
            self.check_stmt(stmt, scopes, f);
        }
    }

    fn push_error(&mut self, span: Span, message: impl Into<String>) {
        self.errors.push(Diagnostic::new(span, message));
    }

    fn check_stmt(
        &mut self,
        stmt: &Stmt,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        f: &Function,
    ) {
        match stmt {
            Stmt::Let {
                is_const,
                ty,
                name,
                init,
                span,
                ..
            } => {
                let init_ty = self.check_expr(init, scopes, f);
                if *ty == Type::Void {
                    self.push_error(*span, "type 'void' is only allowed as a return type");
                } else if let Some(t) = init_ty {
                    if t != *ty {
                        self.push_error(
                            *span,
                            format!("cannot initialize {} with {}", type_name(ty), type_name(&t)),
                        );
                    }
                }
                let scope = scopes.last_mut().unwrap();
                if scope.contains_key(name) {
                    self.push_error(*span, format!("duplicate variable '{}'", name));
                } else {
                    let kind = if *is_const {
                        VarKind::Const
                    } else {
                        VarKind::Mutable
                    };
                    scope.insert(
                        name.clone(),
                        VarInfo {
                            ty: ty.clone(),
                            kind,
                        },
                    );
                }
            }
            Stmt::Assign {
                target,
                value,
                span,
            } => {
                if !target.fields.is_empty() {
                    self.push_error(*span, "field assignment is not implemented yet");
                    return;
                }
                let name = &target.root;
                let value_ty = self.check_expr(value, scopes, f);
                match lookup_var(scopes, name) {
                    None => {
                        self.push_error(*span, format!("undefined variable '{}'", name));
                    }
                    Some(info) => match info.kind {
                        VarKind::Const => self.push_error(
                            *span,
                            format!("cannot assign to const variable '{}'", name),
                        ),
                        VarKind::Param => self.push_error(
                            *span,
                            format!("cannot assign to read-only parameter '{}'", name),
                        ),
                        VarKind::Mutable => {
                            if let Some(t) = value_ty {
                                if t != info.ty {
                                    self.push_error(
                                        *span,
                                        format!(
                                            "cannot assign {} to {}",
                                            type_name(&t),
                                            type_name(&info.ty)
                                        ),
                                    );
                                }
                            }
                        }
                    },
                }
            }
            Stmt::Return { value, span } => match value {
                Some(expr) => {
                    let ty = self.check_expr(expr, scopes, f);
                    if let Some(t) = ty {
                        if f.ret == Type::Void {
                            self.push_error(
                                *span,
                                format!(
                                    "function '{}' returns void, found {}",
                                    f.name,
                                    type_name(&t)
                                ),
                            );
                        } else if t != f.ret {
                            self.push_error(
                                *span,
                                format!(
                                    "function '{}' returns {}, found {}",
                                    f.name,
                                    type_name(&f.ret),
                                    type_name(&t)
                                ),
                            );
                        }
                    }
                }
                None => {
                    if f.ret != Type::Void {
                        self.push_error(
                            *span,
                            format!("missing value in return of function '{}'", f.name),
                        );
                    }
                }
            },
            Stmt::If(ifstmt) => self.check_if(ifstmt, scopes, f),
            Stmt::While { cond, body, .. } => {
                let ty = self.check_expr(cond, scopes, f);
                if let Some(t) = ty {
                    if t != Type::Bool {
                        self.push_error(
                            expr_span(cond),
                            format!("while condition must be bool, found {}", type_name(&t)),
                        );
                    }
                }
                self.check_block(body, scopes, f);
            }
            Stmt::Switch { span, .. } => {
                self.push_error(*span, "switch is not implemented yet");
            }
            Stmt::Block(block) => self.check_block(block, scopes, f),
            Stmt::Expr(expr) => {
                if !matches!(expr, Expr::Call { .. }) {
                    self.push_error(
                        expr_span(expr),
                        "only function calls can be used as statements",
                    );
                } else {
                    let _ = self.check_expr(expr, scopes, f);
                }
            }
        }
    }

    fn check_if(
        &mut self,
        ifstmt: &IfStmt,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        f: &Function,
    ) {
        match &ifstmt.cond {
            IfCond::Expr(cond) => {
                let ty = self.check_expr(cond, scopes, f);
                if let Some(t) = ty {
                    if t != Type::Bool {
                        self.push_error(
                            expr_span(cond),
                            format!("if condition must be bool, found {}", type_name(&t)),
                        );
                    }
                }
            }
            IfCond::Is { span, .. } => {
                self.push_error(*span, "if-is is not implemented yet");
            }
        }
        self.check_block(&ifstmt.then_block, scopes, f);
        match &ifstmt.else_branch {
            Some(ElseBranch::Else(block)) => self.check_block(block, scopes, f),
            Some(ElseBranch::ElseIf(inner)) => self.check_if(inner, scopes, f),
            None => {}
        }
    }

    fn check_expr(
        &mut self,
        expr: &Expr,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        f: &Function,
    ) -> Option<Type> {
        match expr {
            Expr::Int(_, _) => Some(Type::Int),
            Expr::Bool(_, _) => Some(Type::Bool),
            Expr::Str(_, _) => Some(Type::String),
            Expr::Ident(name, span) => match lookup_var(scopes, name) {
                Some(info) => Some(info.ty),
                None => {
                    self.push_error(*span, format!("undefined variable '{}'", name));
                    None
                }
            },
            Expr::Unary { op, expr, span } => {
                let t = self.check_expr(expr, scopes, f)?;
                match op {
                    UnaryOp::Neg => {
                        if t == Type::Int {
                            Some(Type::Int)
                        } else {
                            self.push_error(
                                *span,
                                format!("operator '-' expects int, found {}", type_name(&t)),
                            );
                            None
                        }
                    }
                    UnaryOp::Not => {
                        if t == Type::Bool {
                            Some(Type::Bool)
                        } else {
                            self.push_error(
                                *span,
                                format!("operator '!' expects bool, found {}", type_name(&t)),
                            );
                            None
                        }
                    }
                }
            }
            Expr::Binary {
                op,
                left,
                right,
                span,
            } => {
                let lt = self.check_expr(left, scopes, f);
                let rt = self.check_expr(right, scopes, f);
                let (Some(lt), Some(rt)) = (lt, rt) else {
                    return None;
                };
                let bad = |this: &mut Self| {
                    this.push_error(
                        *span,
                        format!(
                            "cannot apply '{}' to {} and {}",
                            binary_symbol(*op),
                            type_name(&lt),
                            type_name(&rt)
                        ),
                    );
                    None
                };
                match op {
                    BinaryOp::Add
                    | BinaryOp::Sub
                    | BinaryOp::Mul
                    | BinaryOp::Div
                    | BinaryOp::Rem => {
                        if lt == Type::Int && rt == Type::Int {
                            Some(Type::Int)
                        } else {
                            bad(self)
                        }
                    }
                    BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                        if lt == Type::Int && rt == Type::Int {
                            Some(Type::Bool)
                        } else {
                            bad(self)
                        }
                    }
                    BinaryOp::Eq | BinaryOp::Ne => {
                        if lt == rt && lt != Type::Void {
                            Some(Type::Bool)
                        } else {
                            bad(self)
                        }
                    }
                    BinaryOp::And | BinaryOp::Or => {
                        if lt == Type::Bool && rt == Type::Bool {
                            Some(Type::Bool)
                        } else {
                            bad(self)
                        }
                    }
                }
            }
            Expr::Field { span, .. } => {
                self.push_error(*span, "field access is not implemented yet");
                None
            }
            Expr::QualifiedCall { span, args, .. } => {
                self.push_error(*span, "qualified variant call is not implemented yet");
                for arg in args {
                    let _ = self.check_expr(arg, scopes, f);
                }
                None
            }
            Expr::StructLiteral { span, .. } => {
                self.push_error(*span, "struct literal is not implemented yet");
                None
            }
            Expr::Call { name, args, span } => {
                let (expected_params, ret) = if let Some(sig) = self.functions.get(name) {
                    (sig.params.clone(), sig.ret.clone())
                } else if let Some(b) = builtins::lookup(name) {
                    (b.params.to_vec(), b.ret)
                } else {
                    self.push_error(*span, format!("undefined function '{}'", name));
                    for arg in args {
                        let _ = self.check_expr(arg, scopes, f);
                    }
                    return None;
                };
                let mut arg_types = Vec::with_capacity(args.len());
                for arg in args {
                    arg_types.push(self.check_expr(arg, scopes, f));
                }
                if args.len() != expected_params.len() {
                    self.push_error(
                        *span,
                        format!(
                            "function '{}' expects {} arguments, got {}",
                            name,
                            expected_params.len(),
                            args.len()
                        ),
                    );
                } else {
                    for (i, ((expected, actual), arg)) in expected_params
                        .iter()
                        .zip(arg_types.iter())
                        .zip(args.iter())
                        .enumerate()
                    {
                        if let Some(actual) = actual {
                            if actual != expected {
                                self.push_error(
                                    expr_span(arg),
                                    format!(
                                        "argument {} of '{}' expects {}, found {}",
                                        i + 1,
                                        name,
                                        type_name(expected),
                                        type_name(actual)
                                    ),
                                );
                            }
                        }
                    }
                }
                Some(ret)
            }
        }
    }
}

fn lookup_var(scopes: &[HashMap<String, VarInfo>], name: &str) -> Option<VarInfo> {
    scopes
        .iter()
        .rev()
        .find_map(|scope| scope.get(name).cloned())
}

fn expr_span(expr: &Expr) -> Span {
    match expr {
        Expr::Int(_, span)
        | Expr::Bool(_, span)
        | Expr::Str(_, span)
        | Expr::Ident(_, span)
        | Expr::Unary { span, .. }
        | Expr::Binary { span, .. }
        | Expr::Call { span, .. }
        | Expr::Field { span, .. }
        | Expr::QualifiedCall { span, .. }
        | Expr::StructLiteral { span, .. } => *span,
    }
}

fn type_name(ty: &Type) -> String {
    ty.to_string()
}

fn binary_symbol(op: BinaryOp) -> &'static str {
    match op {
        BinaryOp::Add => "+",
        BinaryOp::Sub => "-",
        BinaryOp::Mul => "*",
        BinaryOp::Div => "/",
        BinaryOp::Rem => "%",
        BinaryOp::Eq => "==",
        BinaryOp::Ne => "!=",
        BinaryOp::Lt => "<",
        BinaryOp::Le => "<=",
        BinaryOp::Gt => ">",
        BinaryOp::Ge => ">=",
        BinaryOp::And => "&&",
        BinaryOp::Or => "||",
    }
}

fn block_returns(block: &Block) -> bool {
    block.stmts.iter().any(stmt_returns)
}

fn stmt_returns(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Return { .. } => true,
        Stmt::If(ifstmt) => if_returns(ifstmt),
        Stmt::Block(block) => block_returns(block),
        Stmt::Switch { .. } => false,
        _ => false,
    }
}

fn if_returns(ifstmt: &IfStmt) -> bool {
    if !block_returns(&ifstmt.then_block) {
        return false;
    }
    match &ifstmt.else_branch {
        Some(ElseBranch::Else(block)) => block_returns(block),
        Some(ElseBranch::ElseIf(inner)) => if_returns(inner),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::lex;
    use crate::parser::parse;

    fn errs(src: &str) -> Vec<String> {
        let tokens = match lex(src) {
            Ok(tokens) => tokens,
            Err(d) => return vec![d.message],
        };
        let program = match parse(&tokens) {
            Ok(program) => program,
            Err(d) => return vec![d.message],
        };
        match check(&program) {
            Ok(()) => Vec::new(),
            Err(diags) => diags.into_iter().map(|d| d.message).collect(),
        }
    }

    fn ok(src: &str) {
        assert_eq!(errs(src), Vec::<String>::new());
    }

    #[test]
    fn accepts_well_typed_program() {
        ok("int add(int a, int b) { return a + b; } void p() { print_int(add(1, 2)); println(); }");
    }

    #[test]
    fn shadowing_in_nested_block_is_allowed() {
        ok("int f(int x) { { int x = 2; print_int(x); } return x; }");
        assert_eq!(
            errs("int f() { int x = 1; int x = 2; return x; }"),
            vec!["duplicate variable 'x'"]
        );
        assert_eq!(
            errs("int f() { print_int(y); return 0; }"),
            vec!["undefined variable 'y'"]
        );
    }

    #[test]
    fn consts_and_parameters_cannot_be_assigned() {
        assert_eq!(
            errs("int f() { const int x = 1; x = 2; return x; }"),
            vec!["cannot assign to const variable 'x'"]
        );
        assert_eq!(
            errs("int f(int p) { p = 1; return p; }"),
            vec!["cannot assign to read-only parameter 'p'"]
        );
    }

    #[test]
    fn conditions_and_operators_are_strictly_typed() {
        assert_eq!(
            errs("int f() { if (1) { return 0; } return 1; }"),
            vec!["if condition must be bool, found int"]
        );
        assert_eq!(
            errs("int f() { return 1 + true; }"),
            vec!["cannot apply '+' to int and bool"]
        );
        assert_eq!(
            errs("int f() { return !1; }"),
            vec!["operator '!' expects bool, found int"]
        );
        assert_eq!(
            errs("int f() { return 1 < \"a\"; }"),
            vec!["cannot apply '<' to int and string"]
        );
        assert_eq!(
            errs("int f() { return 1 == \"a\"; }"),
            vec!["cannot apply '==' to int and string"]
        );
        assert_eq!(
            errs("int f() { while (1) { return 0; } return 1; }"),
            vec!["while condition must be bool, found int"]
        );
    }

    #[test]
    fn checks_calls_and_returns() {
        assert_eq!(
            errs("int f(int a) { return a; } int g() { return f(); }"),
            vec!["function 'f' expects 1 arguments, got 0"]
        );
        assert_eq!(
            errs("int f(int a) { return a; } int g() { return f(true); }"),
            vec!["argument 1 of 'f' expects int, found bool"]
        );
        assert_eq!(
            errs("int f(bool b) { if (b) { return 1; } }"),
            vec!["missing return in function 'f'"]
        );
        assert_eq!(
            errs("int f() { return true; }"),
            vec!["function 'f' returns int, found bool"]
        );
        assert_eq!(
            errs("int f() { return; }"),
            vec!["missing value in return of function 'f'"]
        );
        assert_eq!(
            errs("void f() { return 1; }"),
            vec!["function 'f' returns void, found int"]
        );
        ok("int f(bool b) { if (b) { return 1; } else { return 2; } }");
        assert_eq!(
            errs("int f(bool b) { while (b) { return 1; } }"),
            vec!["missing return in function 'f'"]
        );
    }

    #[test]
    fn rejects_non_call_expression_statements() {
        assert_eq!(
            errs("int f() { 1 + 2; return 0; }"),
            vec!["only function calls can be used as statements"]
        );
    }

    #[test]
    fn rejects_duplicates_void_and_bad_initializers() {
        assert_eq!(
            errs("int f() { return 0; } int f() { return 1; }"),
            vec!["duplicate function 'f'"]
        );
        assert_eq!(
            errs("int f(int x, int x) { return x; }"),
            vec!["duplicate parameter 'x'"]
        );
        assert_eq!(
            errs("void f() { void x = print_int(1); }"),
            vec!["type 'void' is only allowed as a return type"]
        );
        assert_eq!(
            errs("int f() { int x = true; return x; }"),
            vec!["cannot initialize int with bool"]
        );
        assert_eq!(
            errs("int f() { int x = 1; x = true; return x; }"),
            vec!["cannot assign bool to int"]
        );
        assert_eq!(
            errs("int f() { return g(); }"),
            vec!["undefined function 'g'"]
        );
        assert_eq!(
            errs("int f() { print_string(1); return 0; }"),
            vec!["argument 1 of 'print_string' expects string, found int"]
        );
    }

    fn diag_positions(src: &str) -> Vec<(usize, usize, String)> {
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        match check(&program) {
            Ok(()) => Vec::new(),
            Err(diags) => diags
                .into_iter()
                .map(|d| {
                    let (line, col) = crate::span::line_col(src, d.span.start);
                    (line, col, d.message)
                })
                .collect(),
        }
    }

    #[test]
    fn diagnostics_report_exact_multiline_utf8_and_crlf_positions() {
        let src = "// αβγ\r\nint f() {\r\n    if (1) {\r\n        return 0;\r\n    }\r\n    return 1;\r\n}\r\n";
        assert_eq!(
            diag_positions(src),
            vec![(3, 9, "if condition must be bool, found int".to_string())]
        );

        let src = "// αβγ\r\nint f() {\r\n    1;\r\n    return 0;\r\n}\r\n";
        assert_eq!(
            diag_positions(src),
            vec![(
                3,
                5,
                "only function calls can be used as statements".to_string()
            )]
        );

        let src = "// αβγ\r\nint f() {\r\n    return missing;\r\n}\r\n";
        assert_eq!(
            diag_positions(src),
            vec![(3, 12, "undefined variable 'missing'".to_string())]
        );
    }
}
