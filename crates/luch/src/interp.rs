use std::collections::HashMap;

use crate::ast::*;
use crate::builtins::{self, Builtin};
use crate::diag::Diagnostic;
use crate::span::Span;

const MAX_CALL_DEPTH: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunResult {
    pub output: String,
    pub exit_code: i32,
}

#[derive(Clone, Debug)]
enum Value {
    Int(i64),
    Bool(bool),
    Str(String),
    Unit,
}

enum Flow {
    Normal,
    Return(Value),
}

pub fn run(program: &Program) -> Result<RunResult, Diagnostic> {
    let main_fn = match program.functions.iter().find(|f| f.name == "main") {
        Some(f) => f,
        None => return Err(Diagnostic::new(Span::new(0, 0), "missing main function")),
    };
    if !main_fn.params.is_empty() {
        return Err(Diagnostic::new(
            Span::new(0, 0),
            "main must take no parameters",
        ));
    }
    if main_fn.ret != Type::Int {
        return Err(Diagnostic::new(Span::new(0, 0), "main must return int"));
    }

    let functions: HashMap<&str, &Function> = program
        .functions
        .iter()
        .map(|f| (f.name.as_str(), f))
        .collect();
    let mut interp = Interpreter {
        functions,
        output: String::new(),
        depth: 0,
    };
    let value = interp.call_function(main_fn, Vec::new())?;
    let exit_code = match value {
        Value::Int(n) => n as i32,
        _ => return Err(runtime_error(Span::new(0, 0), "main did not return int")),
    };
    Ok(RunResult {
        output: interp.output,
        exit_code,
    })
}

struct Interpreter<'a> {
    functions: HashMap<&'a str, &'a Function>,
    output: String,
    depth: usize,
}

impl<'a> Interpreter<'a> {
    fn call_function(&mut self, func: &Function, args: Vec<Value>) -> Result<Value, Diagnostic> {
        if self.depth >= MAX_CALL_DEPTH {
            return Err(runtime_error(func.span, "stack overflow"));
        }
        if func.params.len() != args.len() {
            return Err(runtime_error(func.span, "wrong number of arguments"));
        }
        self.depth += 1;
        let mut scopes: Vec<HashMap<String, Value>> = vec![HashMap::new()];
        for (param, value) in func.params.iter().zip(args.into_iter()) {
            scopes[0].insert(param.name.clone(), value);
        }
        let result = match self.exec_block(&func.body, &mut scopes) {
            Ok(Flow::Return(value)) => Ok(value),
            Ok(Flow::Normal) => Ok(Value::Unit),
            Err(err) => Err(err),
        };
        self.depth -= 1;
        result
    }

    fn call_builtin(
        &mut self,
        builtin: Builtin,
        args: Vec<Value>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let mut args = args.into_iter();
        match builtin {
            Builtin::PrintInt => match args.next() {
                Some(Value::Int(n)) => {
                    self.output.push_str(&n.to_string());
                    Ok(Value::Unit)
                }
                _ => Err(internal_error(span)),
            },
            Builtin::PrintString => match args.next() {
                Some(Value::Str(s)) => {
                    self.output.push_str(&s);
                    Ok(Value::Unit)
                }
                _ => Err(internal_error(span)),
            },
            Builtin::PrintBool => match args.next() {
                Some(Value::Bool(b)) => {
                    self.output.push_str(if b { "true" } else { "false" });
                    Ok(Value::Unit)
                }
                _ => Err(internal_error(span)),
            },
            Builtin::Println => {
                self.output.push('\n');
                Ok(Value::Unit)
            }
        }
    }

    fn exec_block(
        &mut self,
        block: &Block,
        scopes: &mut Vec<HashMap<String, Value>>,
    ) -> Result<Flow, Diagnostic> {
        scopes.push(HashMap::new());
        let mut result = Ok(Flow::Normal);
        for stmt in &block.stmts {
            match self.exec_stmt(stmt, scopes) {
                Ok(Flow::Return(value)) => {
                    result = Ok(Flow::Return(value));
                    break;
                }
                Ok(Flow::Normal) => {}
                Err(err) => {
                    result = Err(err);
                    break;
                }
            }
        }
        scopes.pop();
        result
    }

    fn exec_stmt(
        &mut self,
        stmt: &Stmt,
        scopes: &mut Vec<HashMap<String, Value>>,
    ) -> Result<Flow, Diagnostic> {
        match stmt {
            Stmt::Let {
                name, init, span, ..
            } => {
                let value = self.eval_expr(init, scopes)?;
                match scopes.last_mut() {
                    Some(scope) => {
                        scope.insert(name.clone(), value);
                    }
                    None => return Err(internal_error(*span)),
                }
                Ok(Flow::Normal)
            }
            Stmt::Assign {
                target,
                value,
                span,
            } => {
                if !target.fields.is_empty() {
                    return Err(runtime_error(
                        *span,
                        "field assignment is not implemented yet",
                    ));
                }
                let name = &target.root;
                let new_value = self.eval_expr(value, scopes)?;
                if let Some(scope) = scopes
                    .iter_mut()
                    .rev()
                    .find(|scope| scope.contains_key(name))
                {
                    scope.insert(name.clone(), new_value);
                    Ok(Flow::Normal)
                } else {
                    Err(runtime_error(
                        *span,
                        &format!("undefined variable '{}'", name),
                    ))
                }
            }
            Stmt::Return { value, .. } => match value {
                Some(expr) => Ok(Flow::Return(self.eval_expr(expr, scopes)?)),
                None => Ok(Flow::Return(Value::Unit)),
            },
            Stmt::If(ifstmt) => self.exec_if(ifstmt, scopes),
            Stmt::While { cond, body, span } => {
                loop {
                    let cond_value = self.eval_expr(cond, scopes)?;
                    let truthy = match cond_value {
                        Value::Bool(b) => b,
                        _ => return Err(internal_error(*span)),
                    };
                    if !truthy {
                        break;
                    }
                    match self.exec_block(body, scopes)? {
                        Flow::Return(value) => return Ok(Flow::Return(value)),
                        Flow::Normal => {}
                    }
                }
                Ok(Flow::Normal)
            }
            Stmt::Switch { span, .. } => Err(runtime_error(*span, "switch is not implemented yet")),
            Stmt::Block(block) => self.exec_block(block, scopes),
            Stmt::Expr(expr) => {
                self.eval_expr(expr, scopes)?;
                Ok(Flow::Normal)
            }
        }
    }

    fn exec_if(
        &mut self,
        ifstmt: &IfStmt,
        scopes: &mut Vec<HashMap<String, Value>>,
    ) -> Result<Flow, Diagnostic> {
        let truthy = match &ifstmt.cond {
            IfCond::Expr(cond) => {
                let cond_value = self.eval_expr(cond, scopes)?;
                match cond_value {
                    Value::Bool(b) => b,
                    _ => return Err(internal_error(ifstmt.span)),
                }
            }
            IfCond::Is { span, .. } => {
                return Err(runtime_error(*span, "if-is is not implemented yet"));
            }
        };
        if truthy {
            self.exec_block(&ifstmt.then_block, scopes)
        } else {
            match &ifstmt.else_branch {
                Some(ElseBranch::Else(block)) => self.exec_block(block, scopes),
                Some(ElseBranch::ElseIf(inner)) => self.exec_if(inner, scopes),
                None => Ok(Flow::Normal),
            }
        }
    }

    fn eval_expr(
        &mut self,
        expr: &Expr,
        scopes: &mut Vec<HashMap<String, Value>>,
    ) -> Result<Value, Diagnostic> {
        match expr {
            Expr::Int(n, _) => Ok(Value::Int(*n)),
            Expr::Bool(b, _) => Ok(Value::Bool(*b)),
            Expr::Str(s, _) => Ok(Value::Str(s.clone())),
            Expr::Ident(name, span) => scopes
                .iter()
                .rev()
                .find_map(|scope| scope.get(name).cloned())
                .ok_or_else(|| runtime_error(*span, &format!("undefined variable '{}'", name))),
            Expr::Unary { op, expr, span } => {
                let value = self.eval_expr(expr, scopes)?;
                match (op, value) {
                    (UnaryOp::Neg, Value::Int(n)) => match n.checked_neg() {
                        Some(v) => Ok(Value::Int(v)),
                        None => Err(runtime_error(*span, "integer overflow")),
                    },
                    (UnaryOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
                    _ => Err(internal_error(*span)),
                }
            }
            Expr::Binary {
                op,
                left,
                right,
                span,
            } => {
                if matches!(op, BinaryOp::And) {
                    let left_value = self.eval_expr(left, scopes)?;
                    let left_bool = match left_value {
                        Value::Bool(b) => b,
                        _ => return Err(internal_error(*span)),
                    };
                    if !left_bool {
                        return Ok(Value::Bool(false));
                    }
                    let right_value = self.eval_expr(right, scopes)?;
                    return match right_value {
                        Value::Bool(b) => Ok(Value::Bool(b)),
                        _ => Err(internal_error(*span)),
                    };
                }
                if matches!(op, BinaryOp::Or) {
                    let left_value = self.eval_expr(left, scopes)?;
                    let left_bool = match left_value {
                        Value::Bool(b) => b,
                        _ => return Err(internal_error(*span)),
                    };
                    if left_bool {
                        return Ok(Value::Bool(true));
                    }
                    let right_value = self.eval_expr(right, scopes)?;
                    return match right_value {
                        Value::Bool(b) => Ok(Value::Bool(b)),
                        _ => Err(internal_error(*span)),
                    };
                }

                let left_value = self.eval_expr(left, scopes)?;
                let right_value = self.eval_expr(right, scopes)?;
                match op {
                    BinaryOp::Eq => Ok(Value::Bool(values_equal(&left_value, &right_value))),
                    BinaryOp::Ne => Ok(Value::Bool(!values_equal(&left_value, &right_value))),
                    BinaryOp::Add
                    | BinaryOp::Sub
                    | BinaryOp::Mul
                    | BinaryOp::Div
                    | BinaryOp::Rem => {
                        let (a, b) = match (&left_value, &right_value) {
                            (Value::Int(a), Value::Int(b)) => (*a, *b),
                            _ => return Err(internal_error(*span)),
                        };
                        let result = match op {
                            BinaryOp::Add => a.checked_add(b),
                            BinaryOp::Sub => a.checked_sub(b),
                            BinaryOp::Mul => a.checked_mul(b),
                            BinaryOp::Div => {
                                if b == 0 {
                                    return Err(runtime_error(*span, "division by zero"));
                                }
                                a.checked_div(b)
                            }
                            BinaryOp::Rem => {
                                if b == 0 {
                                    return Err(runtime_error(*span, "remainder by zero"));
                                }
                                a.checked_rem(b)
                            }
                            _ => return Err(internal_error(*span)),
                        };
                        match result {
                            Some(n) => Ok(Value::Int(n)),
                            None => Err(runtime_error(*span, "integer overflow")),
                        }
                    }
                    BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                        let (a, b) = match (&left_value, &right_value) {
                            (Value::Int(a), Value::Int(b)) => (*a, *b),
                            _ => return Err(internal_error(*span)),
                        };
                        let result = match op {
                            BinaryOp::Lt => a < b,
                            BinaryOp::Le => a <= b,
                            BinaryOp::Gt => a > b,
                            BinaryOp::Ge => a >= b,
                            _ => return Err(internal_error(*span)),
                        };
                        Ok(Value::Bool(result))
                    }
                    BinaryOp::And | BinaryOp::Or => Err(internal_error(*span)),
                }
            }
            Expr::Field { span, .. }
            | Expr::QualifiedCall { span, .. }
            | Expr::StructLiteral { span, .. } => Err(runtime_error(*span, "not implemented yet")),
            Expr::Call { name, args, span } => {
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.eval_expr(arg, scopes)?);
                }
                if let Some(func) = self.functions.get(name.as_str()).copied() {
                    return self.call_function(func, values);
                }
                if let Some(sig) = builtins::lookup(name) {
                    return self.call_builtin(sig.builtin, values, *span);
                }
                Err(runtime_error(
                    *span,
                    &format!("undefined function '{}'", name),
                ))
            }
        }
    }
}

fn values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Str(x), Value::Str(y)) => x == y,
        (Value::Unit, Value::Unit) => true,
        _ => false,
    }
}

fn runtime_error(span: Span, message: &str) -> Diagnostic {
    Diagnostic::new(span, format!("runtime error: {}", message))
}

fn internal_error(span: Span) -> Diagnostic {
    runtime_error(span, "internal type mismatch")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::check;
    use crate::lexer::lex;
    use crate::parser::parse;

    fn run_src(src: &str) -> Result<RunResult, String> {
        let tokens = lex(src).map_err(|d| d.message)?;
        let program = parse(&tokens).map_err(|d| d.message)?;
        check(&program).map_err(|diags| {
            diags
                .into_iter()
                .map(|d| d.message)
                .collect::<Vec<_>>()
                .join("; ")
        })?;
        run(&program).map_err(|d| d.message)
    }

    #[test]
    fn recursion_and_arithmetic() {
        let result = run_src(
            "int fact(int n) { if (n <= 1) { return 1; } return n * fact(n - 1); } int main() { print_int(fact(10)); return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "3628800");
        assert_eq!(result.exit_code, 0);
    }

    #[test]
    fn loops_assignments_and_builtins() {
        let result = run_src(
            "int main() { int i = 0; int sum = 0; while (i < 10) { sum = sum + i; i = i + 1; } print_string(\"sum=\"); print_int(sum); print_bool(true); println(); return 7; }",
        )
        .unwrap();
        assert_eq!(result.output, "sum=45true\n");
        assert_eq!(result.exit_code, 7);
    }

    #[test]
    fn logical_operators_short_circuit() {
        let result = run_src(
            "bool noisy() { print_string(\"called\"); return true; } int main() { bool a = false && noisy(); bool b = true || noisy(); bool c = true && noisy(); return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "called");
    }

    #[test]
    fn precedence_matches_parser() {
        let result = run_src(
            "int main() { print_int(1 + 2 * 3); print_int((1 + 2) * 3); print_bool(!(1 < 2) == false); return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "79true");
    }

    #[test]
    fn block_scope_shadowing_restores_outer() {
        let result = run_src(
            "int main() { int x = 1; { int x = 2; print_int(x); } print_int(x); return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "21");
    }

    #[test]
    fn strings_comparisons_and_negative_numbers() {
        let result = run_src(
            "int main() { print_bool(\"a\" == \"a\"); print_bool(\"a\" != \"b\"); print_bool(2 >= 2); print_int(-5 + 8); return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "truetruetrue3");
    }

    #[test]
    fn division_and_remainder_by_zero_are_runtime_errors() {
        assert_eq!(
            run_src("int main() { return 1 / 0; }").unwrap_err(),
            "runtime error: division by zero"
        );
        assert_eq!(
            run_src("int main() { return 1 % 0; }").unwrap_err(),
            "runtime error: remainder by zero"
        );
    }

    #[test]
    fn i64_min_edge_cases_are_runtime_errors() {
        let min = "int x = -9223372036854775807 - 1; ";
        assert_eq!(
            run_src(&format!("int main() {{ {} return x / -1; }}", min)).unwrap_err(),
            "runtime error: integer overflow"
        );
        assert_eq!(
            run_src(&format!("int main() {{ {} return x % -1; }}", min)).unwrap_err(),
            "runtime error: integer overflow"
        );
        assert_eq!(
            run_src(&format!("int main() {{ {} return -x; }}", min)).unwrap_err(),
            "runtime error: integer overflow"
        );
        assert_eq!(
            run_src("int main() { int x = 9223372036854775807; return x + 1; }").unwrap_err(),
            "runtime error: integer overflow"
        );
    }

    #[test]
    fn unbounded_recursion_reports_stack_overflow() {
        assert_eq!(
            run_src("int loop(int n) { return loop(n + 1); } int main() { return loop(0); }")
                .unwrap_err(),
            "runtime error: stack overflow"
        );
    }

    #[test]
    fn validates_main() {
        assert_eq!(run_src("void f() {}").unwrap_err(), "missing main function");
        assert_eq!(
            run_src("int main(int x) { return x; }").unwrap_err(),
            "main must take no parameters"
        );
        assert_eq!(
            run_src("void main() {}").unwrap_err(),
            "main must return int"
        );
    }
}
