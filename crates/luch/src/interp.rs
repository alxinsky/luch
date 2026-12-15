use std::collections::HashMap;

use crate::ast::*;
use crate::builtins::{self, Builtin};
use crate::const_eval::{self, ConstValue};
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
    Struct {
        fields: Vec<(String, Value)>,
    },
    Enum {
        type_name: String,
        variant: String,
        payload: Vec<Value>,
    },
    Unit,
}

#[derive(Clone, Debug)]
struct Binding {
    value: Value,
    ty: Type,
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
    let mut structs: HashMap<&str, &StructDecl> = HashMap::new();
    let mut enums: HashMap<&str, &EnumDecl> = HashMap::new();
    for decl in &program.types {
        match decl {
            TypeDecl::Struct(s) => {
                structs.insert(s.name.as_str(), s);
            }
            TypeDecl::Enum(e) => {
                enums.insert(e.name.as_str(), e);
            }
        }
    }
    let mut interp = Interpreter {
        functions,
        structs,
        enums,
        output: String::new(),
        depth: 0,
        current_ret: None,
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
    structs: HashMap<&'a str, &'a StructDecl>,
    enums: HashMap<&'a str, &'a EnumDecl>,
    output: String,
    depth: usize,
    current_ret: Option<Type>,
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
        let previous_ret = self.current_ret.replace(func.ret.clone());
        let mut scopes: Vec<HashMap<String, Binding>> = vec![HashMap::new()];
        for (param, value) in func.params.iter().zip(args.into_iter()) {
            scopes[0].insert(
                param.name.clone(),
                Binding {
                    value,
                    ty: param.ty.clone(),
                },
            );
        }
        let result = match self.exec_block(&func.body, &mut scopes) {
            Ok(Flow::Return(value)) => Ok(value),
            Ok(Flow::Normal) => Ok(Value::Unit),
            Err(err) => Err(err),
        };
        self.current_ret = previous_ret;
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
        scopes: &mut Vec<HashMap<String, Binding>>,
    ) -> Result<Flow, Diagnostic> {
        self.exec_stmts_with_bindings(&block.stmts, scopes, Vec::new())
    }

    fn exec_stmts_with_bindings(
        &mut self,
        stmts: &[Stmt],
        scopes: &mut Vec<HashMap<String, Binding>>,
        bindings: Vec<(String, Binding)>,
    ) -> Result<Flow, Diagnostic> {
        scopes.push(HashMap::new());
        {
            let scope = scopes.last_mut().unwrap();
            for (name, binding) in bindings {
                scope.insert(name, binding);
            }
        }
        let mut result = Ok(Flow::Normal);
        for stmt in stmts {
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
        scopes: &mut Vec<HashMap<String, Binding>>,
    ) -> Result<Flow, Diagnostic> {
        match stmt {
            Stmt::Let {
                ty,
                name,
                init,
                span,
                ..
            } => self.exec_let(ty, name, init, *span, scopes),
            Stmt::Assign {
                target,
                value,
                span,
            } => self.exec_assign(target, value, *span, scopes),
            Stmt::Return { value, .. } => self.exec_return(value, scopes),
            Stmt::If(ifstmt) => self.exec_if(ifstmt, scopes),
            Stmt::While { cond, body, span } => self.exec_while(cond, body, *span, scopes),
            Stmt::Switch {
                scrutinee, arms, ..
            } => self.exec_switch(scrutinee, arms, scopes),
            Stmt::Block(block) => self.exec_block(block, scopes),
            Stmt::Expr(expr) => {
                self.eval_expr(expr, None, scopes)?;
                Ok(Flow::Normal)
            }
        }
    }

    fn exec_let(
        &mut self,
        ty: &Type,
        name: &str,
        init: &Expr,
        span: Span,
        scopes: &mut Vec<HashMap<String, Binding>>,
    ) -> Result<Flow, Diagnostic> {
        let value = self.eval_expr(init, Some(ty), scopes)?;
        match scopes.last_mut() {
            Some(scope) => {
                scope.insert(
                    name.to_string(),
                    Binding {
                        value,
                        ty: ty.clone(),
                    },
                );
            }
            None => return Err(internal_error(span)),
        }
        Ok(Flow::Normal)
    }

    fn exec_assign(
        &mut self,
        target: &LValue,
        value: &Expr,
        span: Span,
        scopes: &mut Vec<HashMap<String, Binding>>,
    ) -> Result<Flow, Diagnostic> {
        let root_binding = scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(&target.root).cloned());
        let Some(root_binding) = root_binding else {
            return Err(runtime_error(
                span,
                &format!("undefined variable '{}'", target.root),
            ));
        };
        let target_ty = if target.fields.is_empty() {
            root_binding.ty.clone()
        } else {
            self.field_path_type(&root_binding.ty, &target.fields, span)?
        };
        let new_value = self.eval_expr(value, Some(&target_ty), scopes)?;
        let scope_idx = scopes
            .iter()
            .rposition(|scope| scope.contains_key(&target.root))
            .ok_or_else(|| internal_error(span))?;
        if target.fields.is_empty() {
            scopes[scope_idx].insert(
                target.root.clone(),
                Binding {
                    value: new_value,
                    ty: target_ty,
                },
            );
        } else {
            let binding = scopes[scope_idx].get_mut(&target.root).unwrap();
            set_field_path(&mut binding.value, &target.fields, new_value, span)?;
        }
        Ok(Flow::Normal)
    }

    fn exec_return(
        &mut self,
        value: &Option<Expr>,
        scopes: &mut Vec<HashMap<String, Binding>>,
    ) -> Result<Flow, Diagnostic> {
        match value {
            Some(expr) => {
                let ret = self.current_ret.clone();
                let expected = ret.as_ref().filter(|t| **t != Type::Void);
                Ok(Flow::Return(self.eval_expr(expr, expected, scopes)?))
            }
            None => Ok(Flow::Return(Value::Unit)),
        }
    }

    fn exec_while(
        &mut self,
        cond: &Expr,
        body: &Block,
        span: Span,
        scopes: &mut Vec<HashMap<String, Binding>>,
    ) -> Result<Flow, Diagnostic> {
        loop {
            let cond_value = self.eval_expr(cond, None, scopes)?;
            let truthy = match cond_value {
                Value::Bool(b) => b,
                _ => return Err(internal_error(span)),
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

    fn exec_if(
        &mut self,
        ifstmt: &IfStmt,
        scopes: &mut Vec<HashMap<String, Binding>>,
    ) -> Result<Flow, Diagnostic> {
        match &ifstmt.cond {
            IfCond::Expr(cond) => {
                let cond_value = self.eval_expr(cond, None, scopes)?;
                let truthy = match cond_value {
                    Value::Bool(b) => b,
                    _ => return Err(internal_error(ifstmt.span)),
                };
                if truthy {
                    self.exec_block(&ifstmt.then_block, scopes)
                } else {
                    self.exec_else(&ifstmt.else_branch, scopes)
                }
            }
            IfCond::Is { expr, pattern, .. } => {
                let scrutinee = self.eval_expr(expr, None, scopes)?;
                if let Some(bindings) = self.match_pattern(pattern, &scrutinee, scopes)? {
                    self.exec_stmts_with_bindings(&ifstmt.then_block.stmts, scopes, bindings)
                } else {
                    self.exec_else(&ifstmt.else_branch, scopes)
                }
            }
        }
    }

    fn exec_else(
        &mut self,
        else_branch: &Option<ElseBranch>,
        scopes: &mut Vec<HashMap<String, Binding>>,
    ) -> Result<Flow, Diagnostic> {
        match else_branch {
            Some(ElseBranch::Else(block)) => self.exec_block(block, scopes),
            Some(ElseBranch::ElseIf(inner)) => self.exec_if(inner, scopes),
            None => Ok(Flow::Normal),
        }
    }

    fn exec_switch(
        &mut self,
        scrutinee: &Expr,
        arms: &[SwitchArm],
        scopes: &mut Vec<HashMap<String, Binding>>,
    ) -> Result<Flow, Diagnostic> {
        let value = self.eval_expr(scrutinee, None, scopes)?;
        let mut default_arm: Option<&SwitchArm> = None;
        for arm in arms {
            if arm.is_default {
                if default_arm.is_none() {
                    default_arm = Some(arm);
                }
                continue;
            }
            for pattern in &arm.patterns {
                if let Some(bindings) = self.match_pattern(pattern, &value, scopes)? {
                    return self.exec_stmts_with_bindings(&arm.body, scopes, bindings);
                }
            }
        }
        if let Some(arm) = default_arm {
            return self.exec_stmts_with_bindings(&arm.body, scopes, Vec::new());
        }
        Ok(Flow::Normal)
    }

    fn match_pattern(
        &self,
        pattern: &Pattern,
        value: &Value,
        scopes: &[HashMap<String, Binding>],
    ) -> Result<Option<Vec<(String, Binding)>>, Diagnostic> {
        match &pattern.kind {
            PatternKind::Literal(literal) => {
                let literal_value = match literal {
                    Literal::Int(n) => Value::Int(*n),
                    Literal::Bool(b) => Value::Bool(*b),
                    Literal::Str(s) => Value::Str(s.clone()),
                };
                if values_equal(&literal_value, value) {
                    Ok(Some(Vec::new()))
                } else {
                    Ok(None)
                }
            }
            PatternKind::Name(name) => match value {
                Value::Enum {
                    variant, payload, ..
                } => {
                    if variant == name && payload.is_empty() {
                        Ok(Some(Vec::new()))
                    } else {
                        Ok(None)
                    }
                }
                _ => {
                    let binding = scopes
                        .iter()
                        .rev()
                        .find_map(|scope| scope.get(name))
                        .ok_or_else(|| internal_error(pattern.span))?;
                    if values_equal(&binding.value, value) {
                        Ok(Some(Vec::new()))
                    } else {
                        Ok(None)
                    }
                }
            },
            PatternKind::Variant {
                enum_name,
                variant,
                bindings,
                ..
            } => {
                let Value::Enum {
                    type_name,
                    variant: value_variant,
                    payload,
                } = value
                else {
                    return Err(internal_error(pattern.span));
                };
                if let Some((qualified, _)) = enum_name {
                    if qualified != type_name {
                        return Ok(None);
                    }
                }
                if value_variant != variant {
                    return Ok(None);
                }
                let decl = self
                    .enums
                    .get(type_name.as_str())
                    .copied()
                    .ok_or_else(|| internal_error(pattern.span))?;
                let variant_decl = decl
                    .variants
                    .iter()
                    .find(|v| v.name == *variant)
                    .ok_or_else(|| internal_error(pattern.span))?;
                if payload.len() != bindings.len() || bindings.len() != variant_decl.fields.len() {
                    return Err(internal_error(pattern.span));
                }
                let mut out = Vec::with_capacity(bindings.len());
                for (i, binding) in bindings.iter().enumerate() {
                    out.push((
                        binding.name.clone(),
                        Binding {
                            value: payload[i].clone(),
                            ty: variant_decl.fields[i].ty.clone(),
                        },
                    ));
                }
                Ok(Some(out))
            }
        }
    }

    fn field_path_type(
        &self,
        root_ty: &Type,
        fields: &[FieldStep],
        span: Span,
    ) -> Result<Type, Diagnostic> {
        let mut current = root_ty.clone();
        for step in fields {
            let Type::Named(name) = &current else {
                return Err(internal_error(step.span));
            };
            let decl = self
                .structs
                .get(name.as_str())
                .copied()
                .ok_or_else(|| internal_error(span))?;
            let field = decl
                .fields
                .iter()
                .find(|f| f.name == step.name)
                .ok_or_else(|| internal_error(step.span))?;
            current = field.ty.clone();
        }
        Ok(current)
    }

    fn eval_variant(
        &mut self,
        enum_name: &str,
        variant: &VariantDecl,
        args: &[Expr],
        span: Span,
        scopes: &mut Vec<HashMap<String, Binding>>,
    ) -> Result<Value, Diagnostic> {
        if args.len() != variant.fields.len() {
            return Err(internal_error(span));
        }
        let mut payload = Vec::with_capacity(args.len());
        for (i, arg) in args.iter().enumerate() {
            let ty = variant.fields[i].ty.clone();
            payload.push(self.eval_expr(arg, Some(&ty), scopes)?);
        }
        Ok(Value::Enum {
            type_name: enum_name.to_string(),
            variant: variant.name.clone(),
            payload,
        })
    }

    fn eval_expr(
        &mut self,
        expr: &Expr,
        expected: Option<&Type>,
        scopes: &mut Vec<HashMap<String, Binding>>,
    ) -> Result<Value, Diagnostic> {
        match expr {
            Expr::Int(n, _) => Ok(Value::Int(*n)),
            Expr::Bool(b, _) => Ok(Value::Bool(*b)),
            Expr::Str(s, _) => Ok(Value::Str(s.clone())),
            Expr::Ident(name, span) => self.eval_ident(name, *span, expected, scopes),
            Expr::Unary { op, expr, span } => self.eval_unary(*op, expr, *span, scopes),
            Expr::Binary {
                op,
                left,
                right,
                span,
            } => self.eval_binary(*op, left, right, *span, scopes),
            Expr::Field {
                object,
                field,
                field_span,
                ..
            } => self.eval_field(object, field, *field_span, scopes),
            Expr::QualifiedCall {
                type_name,
                variant,
                args,
                span,
                ..
            } => self.eval_qualified_call(type_name, variant, args, *span, scopes),
            Expr::StructLiteral {
                type_name,
                fields,
                span,
            } => self.eval_struct_literal(type_name, fields, *span, expected, scopes),
            Expr::MethodCall { span, .. } => Err(internal_error(*span)),
            Expr::Call { name, args, span } => self.eval_call(name, args, *span, expected, scopes),
        }
    }

    fn eval_ident(
        &mut self,
        name: &str,
        span: Span,
        expected: Option<&Type>,
        scopes: &mut Vec<HashMap<String, Binding>>,
    ) -> Result<Value, Diagnostic> {
        if let Some(Type::Named(enum_name)) = expected {
            if let Some(decl) = self.enums.get(enum_name.as_str()).copied() {
                if let Some(variant) = decl.variants.iter().find(|v| v.name == name) {
                    if !variant.fields.is_empty() {
                        return Err(internal_error(span));
                    }
                    return Ok(Value::Enum {
                        type_name: enum_name.clone(),
                        variant: name.to_string(),
                        payload: Vec::new(),
                    });
                }
            }
        }
        scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).map(|b| b.value.clone()))
            .ok_or_else(|| runtime_error(span, &format!("undefined variable '{}'", name)))
    }

    fn eval_unary(
        &mut self,
        op: UnaryOp,
        expr: &Expr,
        span: Span,
        scopes: &mut Vec<HashMap<String, Binding>>,
    ) -> Result<Value, Diagnostic> {
        let value = self.eval_expr(expr, None, scopes)?;
        match (op, value) {
            (UnaryOp::Neg, Value::Int(n)) => match n.checked_neg() {
                Some(v) => Ok(Value::Int(v)),
                None => Err(runtime_error(span, "integer overflow")),
            },
            (UnaryOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
            _ => Err(internal_error(span)),
        }
    }

    fn eval_binary(
        &mut self,
        op: BinaryOp,
        left: &Expr,
        right: &Expr,
        span: Span,
        scopes: &mut Vec<HashMap<String, Binding>>,
    ) -> Result<Value, Diagnostic> {
        if matches!(op, BinaryOp::And) {
            let left_value = self.eval_expr(left, None, scopes)?;
            let left_bool = match left_value {
                Value::Bool(b) => b,
                _ => return Err(internal_error(span)),
            };
            if !left_bool {
                return Ok(Value::Bool(false));
            }
            let right_value = self.eval_expr(right, None, scopes)?;
            return match right_value {
                Value::Bool(b) => Ok(Value::Bool(b)),
                _ => Err(internal_error(span)),
            };
        }
        if matches!(op, BinaryOp::Or) {
            let left_value = self.eval_expr(left, None, scopes)?;
            let left_bool = match left_value {
                Value::Bool(b) => b,
                _ => return Err(internal_error(span)),
            };
            if left_bool {
                return Ok(Value::Bool(true));
            }
            let right_value = self.eval_expr(right, None, scopes)?;
            return match right_value {
                Value::Bool(b) => Ok(Value::Bool(b)),
                _ => Err(internal_error(span)),
            };
        }
        let left_value = self.eval_expr(left, None, scopes)?;
        let right_value = self.eval_expr(right, None, scopes)?;
        match op {
            BinaryOp::Eq => Ok(Value::Bool(values_equal(&left_value, &right_value))),
            BinaryOp::Ne => Ok(Value::Bool(!values_equal(&left_value, &right_value))),
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => {
                let (a, b) = match (&left_value, &right_value) {
                    (Value::Int(a), Value::Int(b)) => (*a, *b),
                    _ => return Err(internal_error(span)),
                };
                let result = match op {
                    BinaryOp::Add => a.checked_add(b),
                    BinaryOp::Sub => a.checked_sub(b),
                    BinaryOp::Mul => a.checked_mul(b),
                    BinaryOp::Div => {
                        if b == 0 {
                            return Err(runtime_error(span, "division by zero"));
                        }
                        a.checked_div(b)
                    }
                    BinaryOp::Rem => {
                        if b == 0 {
                            return Err(runtime_error(span, "remainder by zero"));
                        }
                        a.checked_rem(b)
                    }
                    _ => return Err(internal_error(span)),
                };
                match result {
                    Some(n) => Ok(Value::Int(n)),
                    None => Err(runtime_error(span, "integer overflow")),
                }
            }
            BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                let (a, b) = match (&left_value, &right_value) {
                    (Value::Int(a), Value::Int(b)) => (*a, *b),
                    _ => return Err(internal_error(span)),
                };
                let result = match op {
                    BinaryOp::Lt => a < b,
                    BinaryOp::Le => a <= b,
                    BinaryOp::Gt => a > b,
                    BinaryOp::Ge => a >= b,
                    _ => return Err(internal_error(span)),
                };
                Ok(Value::Bool(result))
            }
            BinaryOp::And | BinaryOp::Or => Err(internal_error(span)),
        }
    }

    fn eval_field(
        &mut self,
        object: &Expr,
        field: &str,
        field_span: Span,
        scopes: &mut Vec<HashMap<String, Binding>>,
    ) -> Result<Value, Diagnostic> {
        if let Expr::Ident(base_name, _) = object {
            if let Some(decl) = self.enums.get(base_name.as_str()).copied() {
                if let Some(variant) = decl.variants.iter().find(|v| v.name == field) {
                    if !variant.fields.is_empty() {
                        return Err(internal_error(field_span));
                    }
                    return Ok(Value::Enum {
                        type_name: base_name.clone(),
                        variant: field.to_string(),
                        payload: Vec::new(),
                    });
                }
                return Err(internal_error(field_span));
            }
            if self.structs.contains_key(base_name.as_str()) {
                return Err(internal_error(field_span));
            }
        }
        let object_value = self.eval_expr(object, None, scopes)?;
        match object_value {
            Value::Struct { fields } => fields
                .into_iter()
                .find(|(name, _)| name == field)
                .map(|(_, value)| value)
                .ok_or_else(|| internal_error(field_span)),
            _ => Err(internal_error(field_span)),
        }
    }

    fn eval_qualified_call(
        &mut self,
        type_name: &str,
        variant: &str,
        args: &[Expr],
        span: Span,
        scopes: &mut Vec<HashMap<String, Binding>>,
    ) -> Result<Value, Diagnostic> {
        let decl = self
            .enums
            .get(type_name)
            .copied()
            .ok_or_else(|| internal_error(span))?;
        let variant_decl = decl
            .variants
            .iter()
            .find(|v| v.name == variant)
            .ok_or_else(|| internal_error(span))?;
        self.eval_variant(type_name, variant_decl, args, span, scopes)
    }

    fn eval_struct_literal(
        &mut self,
        type_name: &Option<(String, Span)>,
        fields: &StructLiteralFields,
        span: Span,
        expected: Option<&Type>,
        scopes: &mut Vec<HashMap<String, Binding>>,
    ) -> Result<Value, Diagnostic> {
        let struct_name = match type_name {
            Some((name, _)) => name.clone(),
            None => match expected {
                Some(Type::Named(name)) => name.clone(),
                _ => return Err(internal_error(span)),
            },
        };
        let decl = self
            .structs
            .get(struct_name.as_str())
            .copied()
            .ok_or_else(|| internal_error(span))?;
        let mut provided: HashMap<String, Value> = HashMap::new();
        match fields {
            StructLiteralFields::Positional(values) => {
                for (i, value_expr) in values.iter().enumerate() {
                    let field = decl.fields.get(i).ok_or_else(|| internal_error(span))?;
                    let ty = field.ty.clone();
                    let name = field.name.clone();
                    let value = self.eval_expr(value_expr, Some(&ty), scopes)?;
                    provided.insert(name, value);
                }
            }
            StructLiteralFields::Named(named) => {
                for named_field in named {
                    let field = decl
                        .fields
                        .iter()
                        .find(|f| f.name == named_field.name)
                        .ok_or_else(|| internal_error(span))?;
                    let ty = field.ty.clone();
                    let name = field.name.clone();
                    let value = self.eval_expr(&named_field.value, Some(&ty), scopes)?;
                    provided.insert(name, value);
                }
            }
        }
        let mut out_fields = Vec::with_capacity(decl.fields.len());
        for field in &decl.fields {
            let value = match provided.remove(&field.name) {
                Some(value) => value,
                None => match &field.default {
                    Some(default_expr) => {
                        let const_value =
                            const_eval::eval(default_expr).map_err(|_| internal_error(span))?;
                        const_value_to_value(const_value)
                    }
                    None => return Err(internal_error(span)),
                },
            };
            out_fields.push((field.name.clone(), value));
        }
        Ok(Value::Struct { fields: out_fields })
    }

    fn eval_call(
        &mut self,
        name: &str,
        args: &[Expr],
        span: Span,
        expected: Option<&Type>,
        scopes: &mut Vec<HashMap<String, Binding>>,
    ) -> Result<Value, Diagnostic> {
        if let Some(Type::Named(enum_name)) = expected {
            if let Some(decl) = self.enums.get(enum_name.as_str()).copied() {
                if let Some(variant) = decl.variants.iter().find(|v| v.name == name) {
                    return self.eval_variant(enum_name, variant, args, span, scopes);
                }
            }
        }
        if let Some(func) = self.functions.get(name).copied() {
            let mut values = Vec::with_capacity(args.len());
            for (i, arg) in args.iter().enumerate() {
                let expected = func.params.get(i).map(|p| &p.ty);
                values.push(self.eval_expr(arg, expected, scopes)?);
            }
            return self.call_function(func, values);
        }
        if let Some(sig) = builtins::lookup(name) {
            let params = sig.params;
            let builtin = sig.builtin;
            let mut values = Vec::with_capacity(args.len());
            for (i, arg) in args.iter().enumerate() {
                values.push(self.eval_expr(arg, params.get(i), scopes)?);
            }
            return self.call_builtin(builtin, values, span);
        }
        Err(runtime_error(
            span,
            &format!("undefined function '{}'", name),
        ))
    }
}

fn const_value_to_value(value: ConstValue) -> Value {
    match value {
        ConstValue::Int(n) => Value::Int(n),
        ConstValue::Bool(b) => Value::Bool(b),
        ConstValue::Str(s) => Value::Str(s),
    }
}

fn set_field_path(
    value: &mut Value,
    fields: &[FieldStep],
    new_value: Value,
    span: Span,
) -> Result<(), Diagnostic> {
    let Some((first, rest)) = fields.split_first() else {
        *value = new_value;
        return Ok(());
    };
    match value {
        Value::Struct { fields: entries } => {
            let entry = entries
                .iter_mut()
                .find(|(name, _)| *name == first.name)
                .ok_or_else(|| internal_error(first.span))?;
            if rest.is_empty() {
                entry.1 = new_value;
                Ok(())
            } else {
                set_field_path(&mut entry.1, rest, new_value, span)
            }
        }
        _ => Err(internal_error(span)),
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

    #[test]
    fn struct_literals_defaults_and_field_access() {
        let result = run_src(
            "struct Point { int x; int y = 0; } struct Line { Point a; Point b; } int main() { Point p = { 3 }; Point q = { y = 4, x = 3 }; Point r = Point { 1, 2 }; Line l = { { 10, 20 }, r }; print_int(p.x); print_int(p.y); print_int(q.x); print_int(q.y); print_int(r.x); print_int(r.y); print_int(l.a.x); print_int(l.b.y); return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "303412102");

        let result = run_src(
            "struct Config { int port = 1 + 2 * 3; string host = \"ho\"; bool ok = !false; } int main() { Config c = {}; print_int(c.port); print_string(c.host); print_bool(c.ok); return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "7hotrue");
    }

    #[test]
    fn composite_values_copy_on_assignment_return_and_pattern_binding() {
        let result = run_src(
            "struct Point { int x; int y; } struct Box { Point corner; int tag; } int main() { Point p = { 1, 2 }; Point q = p; q.x = 9; Box b = { p, 3 }; Box c = b; c.corner.y = 8; c.tag = 4; print_int(p.x); print_int(q.x); print_int(b.corner.y); print_int(c.corner.y); print_int(b.tag); print_int(c.tag); return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "192834");

        let result = run_src(
            "struct P { int x; } P make(P p) { P q = p; q.x = 5; return q; } int main() { P a = { 1 }; P b = make(a); a.x = 7; print_int(b.x); print_int(a.x); return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "57");

        let result = run_src(
            "struct P { int x; int y; } int main() { P p = { 1, 2 }; P q = { p.x, 0 }; p.x = 6; print_int(q.x); return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "1");

        let result = run_src(
            "struct Point { int x; } enum Wrap { Wrap(Point p) } int main() { Wrap w = Wrap(Point { 1 }); switch w { case Wrap(pt): pt.x = 9; } switch w { case Wrap(pt): print_int(pt.x); } return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "1");
    }

    #[test]
    fn enum_construction_switch_and_if_is() {
        let result = run_src(
            "enum Shape { Circle(int r), Rect(int w, int h), Empty } int area(Shape s) { switch s { case Circle(r): return 3 * r * r; case Rect(w, h): return w * h; case Empty: return 0; } } int main() { Shape a = Circle(2); Shape b = Shape.Rect(3, 4); Shape c = Empty; Shape d = Shape.Empty; print_int(area(a)); print_int(area(b)); print_int(area(c)); print_int(area(d)); if a is Circle(r) { print_int(r); } else { print_int(0); } if b is Empty { print_int(1); } else { print_int(2); } return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "12120022");

        let result = run_src(
            "enum E { A(int x), B, C } int f(E e) { if e is A(x) { return x; } else if e is B { return 10; } else { return 20; } } int main() { E a = A(3); E b = B; E c = C; print_int(f(a)); print_int(f(b)); print_int(f(c)); return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "31020");

        let result = run_src(
            "int main() { int total = 0; int x = -1; switch x { case 0, 1: total = 1; case -1: total = 2; default: total = 3; } print_int(total); const int K = 7; switch 7 { case K: print_string(\"yes\"); default: print_string(\"no\"); } if 404 is 404 { print_string(\"found\"); } return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "2yesfound");

        let result = run_src(
            "enum E { A(int v) } int main() { int v = 1; E e = A(2); if e is A(v) { print_int(v); } print_int(v); return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "21");

        let result = run_src(
            "enum E { A } int main() { int A = 7; E e = A; if e is A { print_string(\"variant\"); } print_int(A); return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "variant7");

        let result = run_src(
            "struct P { int x; } enum E { V } int main() { P p = { 4 }; E e = E.V; print_int(p.x); if e is E.V { print_string(\"ok\"); } return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "4ok");
    }

    #[test]
    fn default_switch_arm_runs_only_when_no_case_matches() {
        let result = run_src(
            "int main() { int r = 0; int x = 2; switch x { default: r = 0; case 2: r = 2; } print_int(r); switch x { default: r = 9; case 1: r = 1; } print_int(r); switch 1 { default: r = 7; case 2: r = 3; } print_int(r); return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "297");
    }

    #[test]
    fn void_if_is_and_composite_constant_patterns_are_rejected() {
        assert_eq!(
            run_src("void g() { } int main() { if g() is 5 { return 1; } else { return 0; } }")
                .unwrap_err(),
            "cannot use pattern on void"
        );
        assert_eq!(
            run_src("void g() { } int main() { const int K = 5; if g() is K { return 1; } else { return 0; } }")
                .unwrap_err(),
            "cannot use pattern on void"
        );
        assert_eq!(
            run_src("enum E { A } void g() { } int main() { if g() is A { return 1; } else { return 0; } }")
                .unwrap_err(),
            "cannot use pattern on void"
        );
        assert_eq!(
            run_src("struct Point { int x; int y; } int main() { const Point p = { 1, 2 }; Point q = { 1, 2 }; switch q { case p: return 1; default: return 0; } }")
                .unwrap_err(),
            "constant pattern must be a primitive type, found Point"
        );
    }

    #[test]
    fn switch_and_is_propagate_control_flow_and_runtime_errors() {
        let result = run_src(
            "enum E { A(int n), B } int sum(int limit) { int total = 0; int i = 0; while (i < limit) { E e = A(i); switch e { case A(n): total = total + n; case B: return -1; } i = i + 1; } return total; } int main() { print_int(sum(4)); return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "6");

        let result = run_src(
            "int f(int x) { switch x { default: return 9; } } int main() { print_int(f(1)); return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "9");

        assert_eq!(
            run_src("enum E { A } int main() { E e = A; switch e { case A: return 1 / 0; } }",)
                .unwrap_err(),
            "runtime error: division by zero"
        );
    }
}
