use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::builtins;
use crate::const_eval;
use crate::diag::Diagnostic;
use crate::span::Span;

pub fn check(program: &Program) -> Result<(), Vec<Diagnostic>> {
    let mut checker = Checker {
        structs: HashMap::new(),
        enums: HashMap::new(),
        type_order: Vec::new(),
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

#[derive(Clone)]
struct StructInfo {
    name_span: Span,
    fields: Vec<FieldDecl>,
}

#[derive(Clone)]
struct EnumInfo {
    name_span: Span,
    variants: Vec<VariantDecl>,
}

struct Checker {
    structs: HashMap<String, StructInfo>,
    enums: HashMap<String, EnumInfo>,
    type_order: Vec<String>,
    functions: HashMap<String, FnSig>,
    errors: Vec<Diagnostic>,
}

impl Checker {
    fn check_program(&mut self, program: &Program) {
        let mut duplicate_types = vec![false; program.types.len()];
        for (i, decl) in program.types.iter().enumerate() {
            let (name, name_span) = match decl {
                TypeDecl::Struct(s) => (&s.name, s.name_span),
                TypeDecl::Enum(e) => (&e.name, e.name_span),
            };
            if self.type_exists(name) {
                self.errors.push(Diagnostic::new(
                    name_span,
                    format!("duplicate type '{}'", name),
                ));
                duplicate_types[i] = true;
                continue;
            }
            self.type_order.push(name.clone());
            match decl {
                TypeDecl::Struct(s) => {
                    self.structs.insert(
                        name.clone(),
                        StructInfo {
                            name_span,
                            fields: s.fields.clone(),
                        },
                    );
                }
                TypeDecl::Enum(e) => {
                    self.enums.insert(
                        name.clone(),
                        EnumInfo {
                            name_span,
                            variants: e.variants.clone(),
                        },
                    );
                }
            }
        }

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

        for (i, decl) in program.types.iter().enumerate() {
            if duplicate_types[i] {
                continue;
            }
            match decl {
                TypeDecl::Struct(s) => self.validate_struct(s),
                TypeDecl::Enum(e) => self.validate_enum(e),
            }
        }
        self.check_type_cycles();

        for (i, f) in program.functions.iter().enumerate() {
            if duplicate[i] {
                continue;
            }
            self.check_function(f);
        }
    }

    fn type_exists(&self, name: &str) -> bool {
        self.structs.contains_key(name) || self.enums.contains_key(name)
    }

    fn is_known_type(&self, ty: &Type) -> bool {
        match ty {
            Type::Named(name) => self.type_exists(name),
            Type::Void => false,
            _ => true,
        }
    }

    fn check_type_ref(&mut self, ty: &Type, span: Span, allow_void: bool) -> bool {
        match ty {
            Type::Void => {
                if allow_void {
                    true
                } else {
                    self.push_error(span, "type 'void' is only allowed as a return type");
                    false
                }
            }
            Type::Named(name) => {
                if self.type_exists(name) {
                    true
                } else {
                    self.push_error(span, format!("unknown type '{}'", name));
                    false
                }
            }
            _ => true,
        }
    }

    fn validate_struct(&mut self, s: &StructDecl) {
        let mut seen = HashSet::new();
        for field in &s.fields {
            if !seen.insert(field.name.clone()) {
                self.push_error(field.name_span, format!("duplicate field '{}'", field.name));
            }
            let valid = self.check_type_ref(&field.ty, field.ty_span, false);
            if let Some(default) = &field.default {
                match const_eval::eval(default) {
                    Ok(value) => {
                        if valid {
                            let actual = value.ty();
                            if actual != field.ty {
                                self.push_error(
                                    expr_span(default),
                                    format!(
                                        "default for field '{}' has type {}, expected {}",
                                        field.name, actual, field.ty
                                    ),
                                );
                            }
                        }
                    }
                    Err(message) => self.push_error(expr_span(default), message),
                }
            }
        }
    }

    fn validate_enum(&mut self, e: &EnumDecl) {
        let mut seen_variants = HashSet::new();
        for variant in &e.variants {
            if !seen_variants.insert(variant.name.clone()) {
                self.push_error(
                    variant.name_span,
                    format!("duplicate variant '{}'", variant.name),
                );
            }
            let mut seen_fields = HashSet::new();
            for field in &variant.fields {
                if !seen_fields.insert(field.name.clone()) {
                    self.push_error(field.name_span, format!("duplicate field '{}'", field.name));
                }
                self.check_type_ref(&field.ty, field.ty_span, false);
            }
        }
    }

    fn check_type_cycles(&mut self) {
        let names = self.type_order.clone();
        for name in names {
            if self.reaches_self(&name) {
                let span = self
                    .structs
                    .get(&name)
                    .map(|s| s.name_span)
                    .or_else(|| self.enums.get(&name).map(|e| e.name_span))
                    .unwrap_or(Span::new(0, 0));
                self.push_error(span, format!("type '{}' has infinite size", name));
            }
        }
    }

    fn direct_deps(&self, name: &str) -> Vec<String> {
        let mut deps = Vec::new();
        if let Some(s) = self.structs.get(name) {
            for field in &s.fields {
                if let Type::Named(target) = &field.ty {
                    if self.type_exists(target) {
                        deps.push(target.clone());
                    }
                }
            }
        } else if let Some(e) = self.enums.get(name) {
            for variant in &e.variants {
                for field in &variant.fields {
                    if let Type::Named(target) = &field.ty {
                        if self.type_exists(target) {
                            deps.push(target.clone());
                        }
                    }
                }
            }
        }
        deps
    }

    fn reaches_self(&self, name: &str) -> bool {
        let mut stack = self.direct_deps(name);
        let mut visited = HashSet::new();
        while let Some(next) = stack.pop() {
            if next == name {
                return true;
            }
            if !visited.insert(next.clone()) {
                continue;
            }
            stack.extend(self.direct_deps(&next));
        }
        false
    }

    fn check_function(&mut self, f: &Function) {
        let mut scopes: Vec<HashMap<String, VarInfo>> = vec![HashMap::new()];
        let mut types_valid = true;
        for p in &f.params {
            if !self.check_type_ref(&p.ty, p.ty_span, false) {
                types_valid = false;
            }
            let scope = scopes.last_mut().unwrap();
            if scope.contains_key(&p.name) {
                self.push_error(p.name_span, format!("duplicate parameter '{}'", p.name));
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
        if !self.check_type_ref(&f.ret, f.ret_span, true) {
            types_valid = false;
        }
        if !types_valid {
            return;
        }
        let returns = self.check_stmts(&f.body.stmts, &mut scopes, f);
        if f.ret != Type::Void && !returns {
            self.push_error(f.span, format!("missing return in function '{}'", f.name));
        }
    }

    fn check_stmts(
        &mut self,
        stmts: &[Stmt],
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        f: &Function,
    ) -> bool {
        let mut returns = false;
        for stmt in stmts {
            if self.check_stmt(stmt, scopes, f) {
                returns = true;
            }
        }
        returns
    }

    fn check_block(
        &mut self,
        block: &Block,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        f: &Function,
    ) -> bool {
        scopes.push(HashMap::new());
        let returns = self.check_stmts(&block.stmts, scopes, f);
        scopes.pop();
        returns
    }

    fn push_error(&mut self, span: Span, message: impl Into<String>) {
        self.errors.push(Diagnostic::new(span, message));
    }

    fn check_stmt(
        &mut self,
        stmt: &Stmt,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        f: &Function,
    ) -> bool {
        match stmt {
            Stmt::Let {
                is_const,
                ty,
                ty_span,
                name,
                name_span,
                init,
                span,
            } => {
                let valid = self.check_type_ref(ty, *ty_span, false);
                if valid {
                    let init_ty = self.check_expr(init, Some(ty), scopes);
                    if let Some(t) = init_ty {
                        if t != *ty {
                            self.push_error(*span, format!("cannot initialize {} with {}", ty, t));
                        }
                    }
                }
                let scope = scopes.last_mut().unwrap();
                if scope.contains_key(name) {
                    self.push_error(*name_span, format!("duplicate variable '{}'", name));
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
                false
            }
            Stmt::Assign {
                target,
                value,
                span,
            } => {
                let root_info = lookup_var(scopes, &target.root);
                let target_ty = match &root_info {
                    Some(info) if target.fields.is_empty() => Some(info.ty.clone()),
                    Some(info) => self.resolve_field_path(&info.ty, &target.fields),
                    None => None,
                };
                let value_ty = self.check_expr(value, target_ty.as_ref(), scopes);
                match root_info {
                    None => {
                        self.push_error(*span, format!("undefined variable '{}'", target.root));
                    }
                    Some(info) => match info.kind {
                        VarKind::Const => self.push_error(
                            *span,
                            format!("cannot assign to const variable '{}'", target.root),
                        ),
                        VarKind::Param => self.push_error(
                            *span,
                            format!("cannot assign to read-only parameter '{}'", target.root),
                        ),
                        VarKind::Mutable => {
                            if let (Some(t), Some(expected)) = (value_ty, target_ty) {
                                if t != expected {
                                    self.push_error(
                                        *span,
                                        format!("cannot assign {} to {}", t, expected),
                                    );
                                }
                            }
                        }
                    },
                }
                false
            }
            Stmt::Return { value, span } => {
                match value {
                    Some(expr) => {
                        let expected = if f.ret == Type::Void {
                            None
                        } else {
                            Some(&f.ret)
                        };
                        let ty = self.check_expr(expr, expected, scopes);
                        if let Some(t) = ty {
                            if f.ret == Type::Void {
                                self.push_error(
                                    *span,
                                    format!("function '{}' returns void, found {}", f.name, t),
                                );
                            } else if t != f.ret {
                                self.push_error(
                                    *span,
                                    format!("function '{}' returns {}, found {}", f.name, f.ret, t),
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
                }
                true
            }
            Stmt::If(ifstmt) => self.check_if(ifstmt, scopes, f),
            Stmt::While { cond, body, .. } => {
                if let Some(t) = self.check_expr(cond, None, scopes) {
                    if t != Type::Bool {
                        self.push_error(
                            expr_span(cond),
                            format!("while condition must be bool, found {}", t),
                        );
                    }
                }
                let _ = self.check_block(body, scopes, f);
                false
            }
            Stmt::Switch {
                scrutinee,
                arms,
                span,
            } => self.check_switch(scrutinee, arms, *span, scopes, f),
            Stmt::Block(block) => self.check_block(block, scopes, f),
            Stmt::Expr(expr) => {
                if !matches!(expr, Expr::Call { .. }) {
                    self.push_error(
                        expr_span(expr),
                        "only function calls can be used as statements",
                    );
                } else {
                    let _ = self.check_expr(expr, None, scopes);
                }
                false
            }
        }
    }

    fn resolve_field_path(&mut self, root_ty: &Type, fields: &[FieldStep]) -> Option<Type> {
        let mut current = root_ty.clone();
        for step in fields {
            match &current {
                Type::Named(name) if self.structs.contains_key(name) => {
                    let next = self
                        .structs
                        .get(name)
                        .and_then(|info| info.fields.iter().find(|f| f.name == step.name))
                        .map(|f| f.ty.clone());
                    match next {
                        Some(ty) => current = ty,
                        None => {
                            self.push_error(
                                step.span,
                                format!("struct '{}' has no field '{}'", name, step.name),
                            );
                            return None;
                        }
                    }
                }
                other => {
                    self.push_error(
                        step.span,
                        format!("cannot access field '{}' on {}", step.name, other),
                    );
                    return None;
                }
            }
        }
        Some(current)
    }

    fn check_if(
        &mut self,
        ifstmt: &IfStmt,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        f: &Function,
    ) -> bool {
        let then_returns = match &ifstmt.cond {
            IfCond::Expr(cond) => {
                if let Some(t) = self.check_expr(cond, None, scopes) {
                    if t != Type::Bool {
                        self.push_error(
                            expr_span(cond),
                            format!("if condition must be bool, found {}", t),
                        );
                    }
                }
                self.check_block(&ifstmt.then_block, scopes, f)
            }
            IfCond::Is {
                expr,
                pattern,
                span,
            } => {
                let scrutinee_ty = self.check_expr(expr, None, scopes);
                scopes.push(HashMap::new());
                if matches!(&scrutinee_ty, Some(Type::Void)) {
                    self.push_error(*span, "cannot use pattern on void");
                } else if let Some(ty) = &scrutinee_ty {
                    let _ = self.check_pattern(pattern, ty, scopes, true);
                }
                let returns = self.check_stmts(&ifstmt.then_block.stmts, scopes, f);
                scopes.pop();
                returns
            }
        };
        let else_returns = match &ifstmt.else_branch {
            Some(ElseBranch::Else(block)) => self.check_block(block, scopes, f),
            Some(ElseBranch::ElseIf(inner)) => self.check_if(inner, scopes, f),
            None => false,
        };
        then_returns && else_returns
    }

    fn check_switch(
        &mut self,
        scrutinee: &Expr,
        arms: &[SwitchArm],
        span: Span,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        f: &Function,
    ) -> bool {
        let scrutinee_ty = self.check_expr(scrutinee, None, scopes);
        let is_void = matches!(scrutinee_ty, Some(Type::Void));
        if is_void {
            self.push_error(span, "cannot switch on void");
        }
        let enum_scrutinee = match &scrutinee_ty {
            Some(Type::Named(name)) if self.enums.contains_key(name) => Some(name.clone()),
            _ => None,
        };
        let enum_info = enum_scrutinee
            .as_ref()
            .and_then(|name| self.enums.get(name).cloned());
        let mut seen_default = false;
        let mut covered: HashSet<String> = HashSet::new();
        let mut all_arms_return = true;

        for arm in arms {
            if arm.is_default {
                if seen_default {
                    self.push_error(arm.span, "duplicate default case");
                }
                seen_default = true;
                scopes.push(HashMap::new());
                let arm_returns = self.check_stmts(&arm.body, scopes, f);
                scopes.pop();
                all_arms_return &= arm_returns;
            } else {
                scopes.push(HashMap::new());
                let alt_has_bindings =
                    arm.patterns.len() > 1 && arm.patterns.iter().any(pattern_has_bindings);
                if alt_has_bindings {
                    if let Some(pattern) = arm.patterns.iter().find(|p| pattern_has_bindings(p)) {
                        self.push_error(
                            pattern.span,
                            "bindings are not allowed in comma-separated patterns",
                        );
                    }
                }
                let allow_bindings = arm.patterns.len() == 1;
                for pattern in &arm.patterns {
                    if let Some(ty) = &scrutinee_ty {
                        if matches!(ty, Type::Void) {
                            continue;
                        }
                        if let Some(name) = self.check_pattern(pattern, ty, scopes, allow_bindings)
                        {
                            covered.insert(name);
                        }
                    }
                }
                let arm_returns = self.check_stmts(&arm.body, scopes, f);
                scopes.pop();
                all_arms_return &= arm_returns;
            }
        }

        let exhaustive = if is_void || scrutinee_ty.is_none() {
            seen_default
        } else if let Some(info) = enum_info {
            if seen_default {
                true
            } else {
                let mut seen_names = HashSet::new();
                let mut all = true;
                for variant in &info.variants {
                    if !seen_names.insert(variant.name.clone()) {
                        continue;
                    }
                    if !covered.contains(&variant.name) {
                        all = false;
                        self.push_error(
                            span,
                            format!("non-exhaustive switch: missing variant '{}'", variant.name),
                        );
                    }
                }
                all
            }
        } else {
            if !seen_default {
                let ty = scrutinee_ty.as_ref().unwrap();
                self.push_error(span, format!("switch on {} must have a default case", ty));
            }
            seen_default
        };

        let _ = enum_scrutinee;
        exhaustive && all_arms_return
    }

    fn check_pattern(
        &mut self,
        pattern: &Pattern,
        scrutinee_ty: &Type,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        allow_bindings: bool,
    ) -> Option<String> {
        let enum_scrutinee = match scrutinee_ty {
            Type::Named(name) => self
                .enums
                .get(name)
                .cloned()
                .map(|info| (name.clone(), info)),
            _ => None,
        };
        match &pattern.kind {
            PatternKind::Literal(literal) => {
                let lit_ty = match literal {
                    Literal::Int(_) => Type::Int,
                    Literal::Bool(_) => Type::Bool,
                    Literal::Str(_) => Type::String,
                };
                if let Some((enum_name, _)) = &enum_scrutinee {
                    self.push_error(
                        pattern.span,
                        format!(
                            "literal pattern of type {} cannot match enum '{}'",
                            lit_ty, enum_name
                        ),
                    );
                } else if lit_ty != *scrutinee_ty {
                    self.push_error(
                        pattern.span,
                        format!("pattern of type {} cannot match {}", lit_ty, scrutinee_ty),
                    );
                }
                None
            }
            PatternKind::Name(name) => {
                if let Some((enum_name, info)) = &enum_scrutinee {
                    if let Some(variant) = info.variants.iter().find(|v| v.name == *name) {
                        if !variant.fields.is_empty() {
                            self.push_error(
                                pattern.span,
                                format!(
                                    "variant '{}' expects {} binding{}, got 0",
                                    name,
                                    variant.fields.len(),
                                    plural_bindings(variant.fields.len())
                                ),
                            );
                        }
                        Some(name.clone())
                    } else {
                        self.push_error(
                            pattern.span,
                            format!("enum '{}' has no variant '{}'", enum_name, name),
                        );
                        None
                    }
                } else {
                    match lookup_var(scopes, name) {
                        None => {
                            self.push_error(pattern.span, format!("unknown constant '{}'", name));
                            None
                        }
                        Some(info) => {
                            if info.kind != VarKind::Const {
                                self.push_error(
                                    pattern.span,
                                    format!("pattern '{}' must refer to a const variable", name),
                                );
                            } else if info.ty != *scrutinee_ty {
                                self.push_error(
                                    pattern.span,
                                    format!(
                                        "pattern of type {} cannot match {}",
                                        info.ty, scrutinee_ty
                                    ),
                                );
                            } else if !matches!(&info.ty, Type::Int | Type::Bool | Type::String) {
                                self.push_error(
                                    pattern.span,
                                    format!(
                                        "constant pattern must be a primitive type, found {}",
                                        info.ty
                                    ),
                                );
                            }
                            None
                        }
                    }
                }
            }
            PatternKind::Variant {
                enum_name,
                variant,
                variant_span,
                bindings,
            } => {
                let Some((scrutinee_enum, info)) = enum_scrutinee else {
                    self.push_error(
                        pattern.span,
                        format!("variant pattern cannot match {}", scrutinee_ty),
                    );
                    return None;
                };
                if let Some((qualified_name, qualified_span)) = enum_name {
                    if self.enums.contains_key(qualified_name) {
                        if qualified_name != &scrutinee_enum {
                            self.push_error(
                                *variant_span,
                                format!(
                                    "variant '{}' of enum '{}' cannot match enum '{}'",
                                    variant, qualified_name, scrutinee_enum
                                ),
                            );
                            return None;
                        }
                    } else if self.structs.contains_key(qualified_name) {
                        self.push_error(
                            *qualified_span,
                            format!("type '{}' is not an enum", qualified_name),
                        );
                        return None;
                    } else {
                        self.push_error(
                            *qualified_span,
                            format!("unknown type '{}'", qualified_name),
                        );
                        return None;
                    }
                }
                let variant_decl = match info.variants.iter().find(|v| v.name == *variant).cloned()
                {
                    Some(variant_decl) => variant_decl,
                    None => {
                        self.push_error(
                            *variant_span,
                            format!("enum '{}' has no variant '{}'", scrutinee_enum, variant),
                        );
                        return None;
                    }
                };
                if bindings.len() != variant_decl.fields.len() {
                    self.push_error(
                        pattern.span,
                        format!(
                            "variant '{}' expects {} binding{}, got {}",
                            variant,
                            variant_decl.fields.len(),
                            plural_bindings(variant_decl.fields.len()),
                            bindings.len()
                        ),
                    );
                }
                let mut seen = HashSet::new();
                for (i, binding) in bindings.iter().enumerate() {
                    if !seen.insert(binding.name.clone()) {
                        self.push_error(
                            binding.span,
                            format!("duplicate binding '{}'", binding.name),
                        );
                        continue;
                    }
                    if allow_bindings {
                        if let Some(field) = variant_decl.fields.get(i) {
                            scopes.last_mut().unwrap().insert(
                                binding.name.clone(),
                                VarInfo {
                                    ty: field.ty.clone(),
                                    kind: VarKind::Mutable,
                                },
                            );
                        }
                    }
                }
                Some(variant.clone())
            }
        }
    }

    fn check_expr(
        &mut self,
        expr: &Expr,
        expected: Option<&Type>,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
    ) -> Option<Type> {
        match expr {
            Expr::Int(_, _) => Some(Type::Int),
            Expr::Bool(_, _) => Some(Type::Bool),
            Expr::Str(_, _) => Some(Type::String),
            Expr::Ident(name, span) => {
                if let Some(Type::Named(enum_name)) = expected {
                    if let Some(info) = self.enums.get(enum_name).cloned() {
                        if let Some(variant) =
                            info.variants.iter().find(|v| v.name == *name).cloned()
                        {
                            if variant.fields.is_empty() {
                                return Some(Type::Named(enum_name.clone()));
                            } else {
                                self.push_error(
                                    *span,
                                    format!(
                                        "variant '{}' expects {} argument{}, got 0",
                                        name,
                                        variant.fields.len(),
                                        plural_arguments(variant.fields.len())
                                    ),
                                );
                                return None;
                            }
                        }
                    }
                }
                match lookup_var(scopes, name) {
                    Some(info) => Some(info.ty),
                    None => {
                        self.push_error(*span, format!("undefined variable '{}'", name));
                        None
                    }
                }
            }
            Expr::Unary { op, expr, span } => {
                let t = self.check_expr(expr, None, scopes)?;
                match op {
                    UnaryOp::Neg => {
                        if t == Type::Int {
                            Some(Type::Int)
                        } else {
                            self.push_error(
                                *span,
                                format!("operator '-' expects int, found {}", t),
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
                                format!("operator '!' expects bool, found {}", t),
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
                let lt = self.check_expr(left, None, scopes);
                let rt = self.check_expr(right, None, scopes);
                let (Some(lt), Some(rt)) = (lt, rt) else {
                    return None;
                };
                let is_int = lt == Type::Int && rt == Type::Int;
                let bad = |this: &mut Self| {
                    this.push_error(
                        *span,
                        format!("cannot apply '{}' to {} and {}", binary_symbol(*op), lt, rt),
                    );
                    None
                };
                match op {
                    BinaryOp::Add
                    | BinaryOp::Sub
                    | BinaryOp::Mul
                    | BinaryOp::Div
                    | BinaryOp::Rem => {
                        if is_int {
                            Some(Type::Int)
                        } else {
                            bad(self)
                        }
                    }
                    BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                        if is_int {
                            Some(Type::Bool)
                        } else {
                            bad(self)
                        }
                    }
                    BinaryOp::Eq | BinaryOp::Ne => {
                        if lt == rt && matches!(&lt, Type::Int | Type::Bool | Type::String) {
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
            Expr::Field {
                object,
                field,
                field_span,
                ..
            } => {
                if let Expr::Ident(base_name, _) = object.as_ref() {
                    if self.enums.contains_key(base_name) {
                        let info = self.enums.get(base_name).unwrap().clone();
                        if let Some(variant) =
                            info.variants.iter().find(|v| v.name == *field).cloned()
                        {
                            if !variant.fields.is_empty() {
                                self.push_error(
                                    *field_span,
                                    format!(
                                        "variant '{}' expects {} argument{}, got 0",
                                        field,
                                        variant.fields.len(),
                                        plural_arguments(variant.fields.len())
                                    ),
                                );
                                return None;
                            }
                            return Some(Type::Named(base_name.clone()));
                        } else {
                            self.push_error(
                                *field_span,
                                format!("enum '{}' has no variant '{}'", base_name, field),
                            );
                            return None;
                        }
                    } else if self.structs.contains_key(base_name) {
                        self.push_error(
                            *field_span,
                            format!("cannot access field '{}' on type '{}'", field, base_name),
                        );
                        return None;
                    }
                }
                let obj_ty = self.check_expr(object, None, scopes)?;
                match &obj_ty {
                    Type::Named(name) if self.structs.contains_key(name) => {
                        let field_ty = self.structs.get(name).and_then(|info| {
                            info.fields
                                .iter()
                                .find(|f| f.name == *field)
                                .map(|f| f.ty.clone())
                        });
                        match field_ty {
                            Some(ty) => Some(ty),
                            None => {
                                self.push_error(
                                    *field_span,
                                    format!("struct '{}' has no field '{}'", name, field),
                                );
                                None
                            }
                        }
                    }
                    other => {
                        self.push_error(
                            *field_span,
                            format!("cannot access field '{}' on {}", field, other),
                        );
                        None
                    }
                }
            }
            Expr::QualifiedCall {
                type_name,
                type_name_span,
                variant,
                variant_span,
                args,
                span,
            } => {
                if let Some(info) = self.enums.get(type_name).cloned() {
                    if let Some(variant_decl) =
                        info.variants.iter().find(|v| v.name == *variant).cloned()
                    {
                        return self.check_variant_args(
                            &variant_decl,
                            variant,
                            type_name,
                            args,
                            *span,
                            scopes,
                        );
                    } else {
                        self.push_error(
                            *variant_span,
                            format!("enum '{}' has no variant '{}'", type_name, variant),
                        );
                        for arg in args {
                            let _ = self.check_expr(arg, None, scopes);
                        }
                        return None;
                    }
                } else if self.structs.contains_key(type_name) {
                    self.push_error(
                        *type_name_span,
                        format!("type '{}' is not an enum", type_name),
                    );
                    for arg in args {
                        let _ = self.check_expr(arg, None, scopes);
                    }
                    return None;
                } else {
                    self.push_error(*type_name_span, format!("unknown type '{}'", type_name));
                    for arg in args {
                        let _ = self.check_expr(arg, None, scopes);
                    }
                    return None;
                }
            }
            Expr::StructLiteral {
                type_name,
                fields,
                span,
            } => {
                let target_name = match type_name {
                    Some((name, name_span)) => {
                        if self.structs.contains_key(name) {
                            Some(name.clone())
                        } else if self.enums.contains_key(name) {
                            self.push_error(*name_span, format!("type '{}' is not a struct", name));
                            None
                        } else {
                            self.push_error(*name_span, format!("unknown type '{}'", name));
                            None
                        }
                    }
                    None => match expected {
                        Some(Type::Named(name)) if self.structs.contains_key(name) => {
                            Some(name.clone())
                        }
                        _ => {
                            self.push_error(*span, "struct literal needs an expected struct type");
                            None
                        }
                    },
                };
                let Some(struct_name) = target_name else {
                    match fields {
                        StructLiteralFields::Positional(values) => {
                            for value in values {
                                let _ = self.check_expr(value, None, scopes);
                            }
                        }
                        StructLiteralFields::Named(named) => {
                            for field in named {
                                let _ = self.check_expr(&field.value, None, scopes);
                            }
                        }
                    }
                    return None;
                };
                let decl_fields = self
                    .structs
                    .get(&struct_name)
                    .map(|info| info.fields.clone())
                    .unwrap_or_default();
                match fields {
                    StructLiteralFields::Positional(values) => {
                        let count = decl_fields.len();
                        if values.len() > count {
                            self.push_error(
                                *span,
                                format!(
                                    "too many fields for struct '{}': expected {}, got {}",
                                    struct_name,
                                    count,
                                    values.len()
                                ),
                            );
                        }
                        for (i, value) in values.iter().enumerate() {
                            if let Some(field) = decl_fields.get(i) {
                                let actual = self.check_expr(value, Some(&field.ty), scopes);
                                if let Some(actual) = actual {
                                    if self.is_known_type(&field.ty) && actual != field.ty {
                                        self.push_error(
                                            expr_span(value),
                                            format!(
                                                "field '{}' of struct '{}' expects {}, found {}",
                                                field.name, struct_name, field.ty, actual
                                            ),
                                        );
                                    }
                                }
                            } else {
                                let _ = self.check_expr(value, None, scopes);
                            }
                        }
                        for field in decl_fields.iter().skip(values.len()) {
                            if field.default.is_none() {
                                self.push_error(
                                    *span,
                                    format!(
                                        "missing field '{}' in struct '{}'",
                                        field.name, struct_name
                                    ),
                                );
                            }
                        }
                    }
                    StructLiteralFields::Named(named) => {
                        let mut seen = HashSet::new();
                        for field in named {
                            let decl = decl_fields.iter().find(|d| d.name == field.name).cloned();
                            match decl {
                                None => {
                                    self.push_error(
                                        field.name_span,
                                        format!(
                                            "struct '{}' has no field '{}'",
                                            struct_name, field.name
                                        ),
                                    );
                                    let _ = self.check_expr(&field.value, None, scopes);
                                }
                                Some(decl) => {
                                    if !seen.insert(decl.name.clone()) {
                                        self.push_error(
                                            field.name_span,
                                            format!(
                                                "duplicate field '{}' in struct literal",
                                                field.name
                                            ),
                                        );
                                        let _ =
                                            self.check_expr(&field.value, Some(&decl.ty), scopes);
                                    } else {
                                        let actual =
                                            self.check_expr(&field.value, Some(&decl.ty), scopes);
                                        if let Some(actual) = actual {
                                            if self.is_known_type(&decl.ty) && actual != decl.ty {
                                                self.push_error(
                                                    expr_span(&field.value),
                                                    format!(
                                                        "field '{}' of struct '{}' expects {}, found {}",
                                                        decl.name,
                                                        struct_name,
                                                        decl.ty,
                                                        actual
                                                    ),
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        for decl in &decl_fields {
                            if !seen.contains(&decl.name) && decl.default.is_none() {
                                self.push_error(
                                    *span,
                                    format!(
                                        "missing field '{}' in struct '{}'",
                                        decl.name, struct_name
                                    ),
                                );
                            }
                        }
                    }
                }
                Some(Type::Named(struct_name))
            }
            Expr::MethodCall { span, .. } => {
                self.push_error(*span, "undefined function");
                None
            }
            Expr::Call { name, args, span } => {
                if let Some(Type::Named(enum_name)) = expected {
                    if let Some(info) = self.enums.get(enum_name).cloned() {
                        if let Some(variant) =
                            info.variants.iter().find(|v| v.name == *name).cloned()
                        {
                            return self.check_variant_args(
                                &variant, name, enum_name, args, *span, scopes,
                            );
                        }
                    }
                }
                let (expected_params, ret) = if let Some(sig) = self.functions.get(name).cloned() {
                    (sig.params, sig.ret)
                } else if let Some(b) = builtins::lookup(name) {
                    (b.params.to_vec(), b.ret)
                } else {
                    self.push_error(*span, format!("undefined function '{}'", name));
                    for arg in args {
                        let _ = self.check_expr(arg, None, scopes);
                    }
                    return None;
                };
                let mut arg_types = Vec::with_capacity(args.len());
                for (i, arg) in args.iter().enumerate() {
                    arg_types.push(self.check_expr(arg, expected_params.get(i), scopes));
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
                                        expected,
                                        actual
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

    fn check_variant_args(
        &mut self,
        variant: &VariantDecl,
        variant_name: &str,
        enum_name: &str,
        args: &[Expr],
        call_span: Span,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
    ) -> Option<Type> {
        let expected_count = variant.fields.len();
        if args.len() != expected_count {
            self.push_error(
                call_span,
                format!(
                    "variant '{}' expects {} argument{}, got {}",
                    variant_name,
                    expected_count,
                    plural_arguments(expected_count),
                    args.len()
                ),
            );
            for arg in args {
                let _ = self.check_expr(arg, None, scopes);
            }
        } else {
            for (i, arg) in args.iter().enumerate() {
                let field = &variant.fields[i];
                let actual = self.check_expr(arg, Some(&field.ty), scopes);
                if let Some(actual) = actual {
                    if self.is_known_type(&field.ty) && actual != field.ty {
                        self.push_error(
                            expr_span(arg),
                            format!(
                                "argument {} of variant '{}' expects {}, found {}",
                                i + 1,
                                variant_name,
                                field.ty,
                                actual
                            ),
                        );
                    }
                }
            }
        }
        Some(Type::Named(enum_name.to_string()))
    }
}

fn lookup_var(scopes: &[HashMap<String, VarInfo>], name: &str) -> Option<VarInfo> {
    scopes
        .iter()
        .rev()
        .find_map(|scope| scope.get(name).cloned())
}

fn pattern_has_bindings(pattern: &Pattern) -> bool {
    matches!(
        &pattern.kind,
        PatternKind::Variant { bindings, .. } if !bindings.is_empty()
    )
}

fn plural_arguments(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

fn plural_bindings(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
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
        | Expr::StructLiteral { span, .. }
        | Expr::MethodCall { span, .. } => *span,
    }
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
        assert_eq!(errs(src), Vec::<String>::new(), "source was: {}", src);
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

    #[test]
    fn accepts_m1_struct_and_enum_programs() {
        ok("struct Point { int x; int y = 0; } int f() { Point p = { 1 }; Point q = { y = 4, x = 3 }; Point r = Point { 5, 6 }; print_int(p.x + q.y + r.x); return 0; }");
        ok("struct Inner { int v; } struct Outer { Inner inner; } int f(Outer o) { return o.inner.v; }");
        ok("struct Point { int x; int y; } int f() { const Point p = { 1, 2 }; print_int(p.x); return 0; }");
        ok("struct Config { int port = 1 + 2 * 3; bool enabled = !false; string host = \"h\"; } int f() { Config c = { host = \"x\" }; return c.port; }");
        ok("struct P { int x; } struct Q { P p; } P make() { return { 7 }; } int f() { Q q = { { 5 } }; P p = make(); p = { 9 }; print_int(q.p.x + p.x); return 0; }");
        ok("struct Point { int x; } int Point() { return 1; } int f() { Point p = { 2 }; return Point() + p.x; }");
        ok("struct Point { int x; } enum E { V(Point p) } int f() { E e = V({ 2 }); Point p = { 3 }; return 0; }");
        ok("enum Shape { Circle(int r), Rect(int w, int h), Empty } Shape make() { return Circle(2); } int area(Shape s) { switch s { case Circle(r): return r * r; case Rect(w, h): return w * h; case Empty: return 0; } } int f() { Shape a = Shape.Circle(2); Shape b = make(); Shape c = Empty; Shape d = Shape.Empty; if a is Circle(r) { print_int(r); } if b is Empty { print_int(0); } else if c is Rect(w, h) { return w; } return 0; }");
        ok("enum E { A, B(int x) } int A() { return 1; } int f() { E e = A; E b = B(2); return A(); }");
        ok("enum E { A, B, C } int f(E e) { switch e { case A, B: return 1; default: return 0; } }");
        ok("int f(int x) { switch x { case 0, 1, -1: return 1; default: return 0; } }");
        ok("int f(int x) { const int K = 1; switch x { case K: return 1; default: return 0; } }");
        ok("enum E { A(int v) } int f(E e) { int v = 1; if e is A(v) { print_int(v); } else { print_int(v); } return v; }");
        ok("bool f(bool a, bool b, string s, string t) { return a == b && s != t; }");
    }

    #[test]
    fn rejects_duplicate_unknown_and_void_type_declarations() {
        assert_eq!(
            errs("struct A { int x; } enum A { B }"),
            vec!["duplicate type 'A'"]
        );
        assert_eq!(
            errs("struct P { int x; bool x; }"),
            vec!["duplicate field 'x'"]
        );
        assert_eq!(errs("enum E { A, A }"), vec!["duplicate variant 'A'"]);
        assert_eq!(
            errs("enum E { V(int x, bool x) }"),
            vec!["duplicate field 'x'"]
        );
        assert_eq!(errs("struct P { Nope x; }"), vec!["unknown type 'Nope'"]);
        assert_eq!(
            errs("int f(Nope p) { return 0; }"),
            vec!["unknown type 'Nope'"]
        );
        assert_eq!(errs("Nope f() { return 0; }"), vec!["unknown type 'Nope'"]);
        assert_eq!(
            errs("int f() { Nope x = 1; return 0; }"),
            vec!["unknown type 'Nope'"]
        );
        assert_eq!(
            errs("struct P { void x; }"),
            vec!["type 'void' is only allowed as a return type"]
        );
        assert_eq!(
            errs("enum E { V(void x) }"),
            vec!["type 'void' is only allowed as a return type"]
        );
        assert_eq!(
            errs("int f(void p) { return 0; }"),
            vec!["type 'void' is only allowed as a return type"]
        );
        assert_eq!(
            errs("int f() { void x = 1; return 0; }"),
            vec!["type 'void' is only allowed as a return type"]
        );
    }

    #[test]
    fn rejects_infinite_size_type_cycles() {
        assert_eq!(
            errs("struct Node { Node next; }"),
            vec!["type 'Node' has infinite size"]
        );
        assert_eq!(
            errs("struct A { B b; } struct B { A a; }"),
            vec!["type 'A' has infinite size", "type 'B' has infinite size"]
        );
        assert_eq!(
            errs("enum List { Cons(int h, List tail), Nil }"),
            vec!["type 'List' has infinite size"]
        );
        ok("struct Outer { Inner inner; } struct Inner { int v; }");
    }

    #[test]
    fn validates_field_defaults_as_constant_expressions() {
        assert_eq!(
            errs("struct P { int x = y; }"),
            vec!["constant expression expected"]
        );
        assert_eq!(
            errs("int f() { return 0; } struct P { int x = f(); }"),
            vec!["constant expression expected"]
        );
        assert_eq!(
            errs("struct P { bool b = 1; }"),
            vec!["default for field 'b' has type int, expected bool"]
        );
        assert_eq!(
            errs("struct P { int x = 1 / 0; }"),
            vec!["division by zero in constant expression"]
        );
        assert_eq!(
            errs("struct P { int x = 1 % 0; }"),
            vec!["remainder by zero in constant expression"]
        );
        assert_eq!(
            errs("struct P { int x = 9223372036854775807 + 1; }"),
            vec!["integer overflow in constant expression"]
        );
        assert_eq!(
            errs("struct P { bool x = 1 + true; }"),
            vec!["cannot apply '+' to int and bool"]
        );
        assert_eq!(
            errs("struct P { int x = -true; }"),
            vec!["operator '-' expects int, found bool"]
        );
    }

    #[test]
    fn checks_struct_literals_fields_and_defaults() {
        assert_eq!(
            errs("struct P { int x; int y; } int f() { P p = { x = 1 }; return p.x; }"),
            vec!["missing field 'y' in struct 'P'"]
        );
        assert_eq!(
            errs("struct P { int x; int y; } int f() { P p = {}; return p.x; }"),
            vec![
                "missing field 'x' in struct 'P'",
                "missing field 'y' in struct 'P'"
            ]
        );
        ok("struct P { int x; int y = 0; } int f() { P p = { 1 }; return p.x; }");
        assert_eq!(
            errs("struct P { int x; int y = 0; } int f() { P p = {}; return p.x; }"),
            vec!["missing field 'x' in struct 'P'"]
        );
        assert_eq!(
            errs(
                "struct P { int x; int y; } int f() { P p = { x = 1, x = 2, y = 3 }; return p.x; }"
            ),
            vec!["duplicate field 'x' in struct literal"]
        );
        assert_eq!(
            errs("struct P { int x; int y; } int f() { P p = { x = 1, z = 2 }; return p.x; }"),
            vec![
                "struct 'P' has no field 'z'",
                "missing field 'y' in struct 'P'"
            ]
        );
        assert_eq!(
            errs("struct P { int x; int y; } int f() { P p = { 1, 2, 3 }; return p.x; }"),
            vec!["too many fields for struct 'P': expected 2, got 3"]
        );
        assert_eq!(
            errs("struct P { int x; int y; } int f() { P p = { x = true, y = 2 }; return p.x; }"),
            vec!["field 'x' of struct 'P' expects int, found bool"]
        );
        assert_eq!(
            errs("struct P { int x; int y; } int f() { P p = { true, 2 }; return p.x; }"),
            vec!["field 'x' of struct 'P' expects int, found bool"]
        );
        assert_eq!(
            errs("int f() { return Nope { 1 }; }"),
            vec!["unknown type 'Nope'"]
        );
        assert_eq!(
            errs("enum E { A } int f() { E e = E { 1 }; return 0; }"),
            vec!["type 'E' is not a struct"]
        );
        assert_eq!(
            errs("int f() { int x = { 1 }; return x; }"),
            vec!["struct literal needs an expected struct type"]
        );
        assert_eq!(
            errs("struct P { int x; } struct Q { int x; } int f() { P p = Q { 1 }; return 0; }"),
            vec!["cannot initialize P with Q"]
        );
    }

    #[test]
    fn checks_field_access_and_assignment() {
        ok("struct P { int x; } int f(P p) { P q = p; q.x = 1; return q.x + p.x; }");
        ok("struct I { int v; } struct O { I i; } int f() { O o = { { 1 } }; o.i.v = 2; return o.i.v; }");
        assert_eq!(
            errs("struct P { int x; } int f(P p) { return p.z; }"),
            vec!["struct 'P' has no field 'z'"]
        );
        assert_eq!(
            errs("int f(int x) { return x.y; }"),
            vec!["cannot access field 'y' on int"]
        );
        assert_eq!(
            errs("struct P { int x; } int f() { return P.x; }"),
            vec!["cannot access field 'x' on type 'P'"]
        );
        assert_eq!(
            errs("struct P { int x; } int f() { const P p = { 1 }; p.x = 2; return p.x; }"),
            vec!["cannot assign to const variable 'p'"]
        );
        assert_eq!(
            errs("struct P { int x; } int f(P p) { p.x = 2; return p.x; }"),
            vec!["cannot assign to read-only parameter 'p'"]
        );
        assert_eq!(
            errs("struct P { int x; } int f() { q.x = 2; return 0; }"),
            vec!["undefined variable 'q'"]
        );
        assert_eq!(
            errs("struct P { int x; } int f() { P p = { 1 }; p.x = true; return p.x; }"),
            vec!["cannot assign bool to int"]
        );
        assert_eq!(
            errs("struct P { int x; } int f() { P p = { 1 }; p.z = 2; return 0; }"),
            vec!["struct 'P' has no field 'z'"]
        );
    }

    #[test]
    fn checks_enum_construction_and_primitive_operators() {
        assert_eq!(
            errs("enum E { V(int x) } int f() { E e = E.V; return 0; }"),
            vec!["variant 'V' expects 1 argument, got 0"]
        );
        assert_eq!(
            errs("enum E { V(int x) } int f() { E e = V; return 0; }"),
            vec!["variant 'V' expects 1 argument, got 0"]
        );
        assert_eq!(
            errs("enum E { V(int x) } int f() { E e = V(true); return 0; }"),
            vec!["argument 1 of variant 'V' expects int, found bool"]
        );
        assert_eq!(
            errs("enum E { V(int x) } int f() { E e = V(1, 2); return 0; }"),
            vec!["variant 'V' expects 1 argument, got 2"]
        );
        assert_eq!(
            errs("enum E { V(int x) } int f() { E e = E.V(true); return 0; }"),
            vec!["argument 1 of variant 'V' expects int, found bool"]
        );
        assert_eq!(
            errs("enum E { V(int x) } int f() { E e = E.Nope(1); return 0; }"),
            vec!["enum 'E' has no variant 'Nope'"]
        );
        assert_eq!(
            errs("enum E { V } int f() { int x = Unknown.V(1); return x; }"),
            vec!["unknown type 'Unknown'"]
        );
        assert_eq!(
            errs("struct P { int x; } int f() { int x = P.V(1); return x; }"),
            vec!["type 'P' is not an enum"]
        );
        assert_eq!(
            errs("enum E { V } int f() { int x = Unknown.V; return x; }"),
            vec!["undefined variable 'Unknown'"]
        );
        assert_eq!(
            errs("enum E { V(int x) } int f() { return V(1); }"),
            vec!["undefined function 'V'"]
        );
        assert_eq!(
            errs("struct Point { int x; } bool f(Point a, Point b) { return a == b; }"),
            vec!["cannot apply '==' to Point and Point"]
        );
        assert_eq!(
            errs("struct Point { int x; } bool f(Point a, Point b) { return a < b; }"),
            vec!["cannot apply '<' to Point and Point"]
        );
        assert_eq!(
            errs("enum E { A } bool f(E a, E b) { return a == b; }"),
            vec!["cannot apply '==' to E and E"]
        );
    }

    #[test]
    fn checks_switch_exhaustiveness_and_defaults() {
        ok("enum S { A, B } int f(S s) { switch s { case A: return 1; case B: return 2; } }");
        ok("enum S { A, B } int f(S s) { switch s { case A: return 1; default: return 2; } }");
        ok("int f(int x) { switch x { case 0: return 1; default: return 2; } }");
        assert_eq!(
            errs("enum S { A, B } int f(S s) { switch s { case A: return 1; } return 0; }"),
            vec!["non-exhaustive switch: missing variant 'B'"]
        );
        assert_eq!(
            errs("enum S { A, B, C } int f(S s) { switch s { case A: return 1; } return 0; }"),
            vec![
                "non-exhaustive switch: missing variant 'B'",
                "non-exhaustive switch: missing variant 'C'"
            ]
        );
        assert_eq!(
            errs("int f(int x) { switch x { case 0: return 1; } return 0; }"),
            vec!["switch on int must have a default case"]
        );
        assert_eq!(
            errs("int f(bool x) { switch x { case true: return 1; } return 0; }"),
            vec!["switch on bool must have a default case"]
        );
        assert_eq!(
            errs("int f(string x) { switch x { case \"a\": return 1; } return 0; }"),
            vec!["switch on string must have a default case"]
        );
        assert_eq!(
            errs("struct P { int x; } int f(P p) { switch p { } return 0; }"),
            vec!["switch on P must have a default case"]
        );
        assert_eq!(
            errs("int f(int x) { switch x { default: return 1; default: return 2; } }"),
            vec!["duplicate default case"]
        );
        assert_eq!(
            errs("void g() { } int f() { switch g() { default: return 0; } }"),
            vec!["cannot switch on void"]
        );
    }

    #[test]
    fn checks_patterns_and_binding_scopes() {
        ok("enum Shape { Circle(int r), Empty } int f(Shape s) { switch s { case Shape.Circle(r): return r; case Shape.Empty: return 0; } }");
        ok("enum S { A, B, C } int f(S s) { switch s { case A, B: return 1; case C: return 2; } }");
        ok("enum S { A, B } int f(S s) { if s is A { return 1; } return 2; }");
        ok("int f(int x) { const int K = 3; if x is K { return 1; } else { return 0; } }");
        ok("enum S { A(int v), B } int f(S s) { if s is A(v) { return v; } else { return 0; } }");
        assert_eq!(
            errs("enum S { Circle(int r), Empty } int f(S s) { switch s { case Circle: return 1; case Empty: return 0; } }"),
            vec!["variant 'Circle' expects 1 binding, got 0"]
        );
        assert_eq!(
            errs("enum S { Circle(int r), Empty } int f(S s) { switch s { case Circle(r): return r; case Empty(x): return 0; } }"),
            vec!["variant 'Empty' expects 0 bindings, got 1"]
        );
        assert_eq!(
            errs(
                "enum S { Pair(int a, int b) } int f(S s) { switch s { case Pair(x): return x; } }"
            ),
            vec!["variant 'Pair' expects 2 bindings, got 1"]
        );
        assert_eq!(
            errs(
                "enum S { A } int f(S s) { switch s { case Nope: return 1; default: return 0; } }"
            ),
            vec!["enum 'S' has no variant 'Nope'"]
        );
        assert_eq!(
            errs("enum A { X } enum B { Y } int f(B b) { switch b { case A.X: return 1; default: return 0; } }"),
            vec!["variant 'X' of enum 'A' cannot match enum 'B'"]
        );
        assert_eq!(
            errs("enum B { Y } int f(B b) { switch b { case Nope.X: return 1; default: return 0; } }"),
            vec!["unknown type 'Nope'"]
        );
        assert_eq!(
            errs("enum S { A } int f(S s) { switch s { case 1: return 1; default: return 0; } }"),
            vec!["literal pattern of type int cannot match enum 'S'"]
        );
        assert_eq!(
            errs("int f(int x) { switch x { case Circle(r): return 1; default: return 0; } }"),
            vec!["variant pattern cannot match int"]
        );
        assert_eq!(
            errs("int f(int x) { switch x { case true: return 1; default: return 0; } }"),
            vec!["pattern of type bool cannot match int"]
        );
        assert_eq!(
            errs("int f(int x) { switch x { case K: return 1; default: return 0; } }"),
            vec!["unknown constant 'K'"]
        );
        assert_eq!(
            errs("int f(int x) { int k = 1; switch x { case k: return 1; default: return 0; } }"),
            vec!["pattern 'k' must refer to a const variable"]
        );
        assert_eq!(
            errs("int f(int x) { const bool k = true; switch x { case k: return 1; default: return 0; } }"),
            vec!["pattern of type bool cannot match int"]
        );
        assert_eq!(
            errs("enum S { Pair(int a, int b) } int f(S s) { switch s { case Pair(x, x): return 1; } }"),
            vec!["duplicate binding 'x'"]
        );
        assert_eq!(
            errs("enum S { A, B(int v) } int f(S s) { switch s { case A, B(v): return 1; default: return 0; } }"),
            vec!["bindings are not allowed in comma-separated patterns"]
        );
        assert_eq!(
            errs("int f(int x) { switch x { case 0, \"a\": return 1; default: return 0; } }"),
            vec!["pattern of type string cannot match int"]
        );
        assert_eq!(
            errs("enum S { A(int v) } int f(S s) { if s is A(v) { print_int(v); } print_int(v); return 0; }"),
            vec!["undefined variable 'v'"]
        );
        assert_eq!(
            errs("enum S { A(int v) } int f(S s) { if s is A(v) { print_int(v); } else { print_int(v); } return 0; }"),
            vec!["undefined variable 'v'"]
        );
        assert_eq!(
            errs("enum S { A(int v) } int f(S s) { if s is A(v) { int v = 1; } return 0; }"),
            vec!["duplicate variable 'v'"]
        );
        assert_eq!(
            errs("enum S { A(int v), B } int f(S s) { if s is A(v) { return v; } }"),
            vec!["missing return in function 'f'"]
        );
    }

    #[test]
    fn rejects_if_is_on_void_and_composite_constant_patterns() {
        assert_eq!(
            errs("void g() { } int f() { if g() is 5 { return 1; } else { return 0; } }"),
            vec!["cannot use pattern on void"]
        );
        assert_eq!(
            errs("void g() { } int f() { const int K = 5; if g() is K { return 1; } else { return 0; } }"),
            vec!["cannot use pattern on void"]
        );
        assert_eq!(
            errs("enum E { A } void g() { } int f() { if g() is A { return 1; } else { return 0; } }"),
            vec!["cannot use pattern on void"]
        );
        assert_eq!(
            errs("struct Point { int x; int y; } int f(Point q) { const Point p = { 1, 2 }; switch q { case p: return 1; default: return 0; } }"),
            vec!["constant pattern must be a primitive type, found Point"]
        );
        assert_eq!(
            errs("struct Point { int x; int y; } int f() { const Point p = { 1, 2 }; Point q = { 1, 2 }; if q is p { return 1; } else { return 0; } }"),
            vec!["constant pattern must be a primitive type, found Point"]
        );
    }

    #[test]
    fn m1_diagnostics_report_exact_multiline_utf8_and_crlf_positions() {
        let src = "// αβγ\r\nstruct P {\r\n    int x;\r\n    int x;\r\n}\r\n";
        assert_eq!(
            diag_positions(src),
            vec![(4, 9, "duplicate field 'x'".to_string())]
        );

        let src = "// αβγ\r\nstruct P { int x; }\r\nint f(P p) {\r\n    return p.z;\r\n}\r\n";
        assert_eq!(
            diag_positions(src),
            vec![(4, 14, "struct 'P' has no field 'z'".to_string())]
        );

        let src = "// αβγ\r\nstruct Point {\r\n    int x;\r\n    int y;\r\n}\r\n\r\nint main() {\r\n    Point p = { x = 1 };\r\n    return p.x;\r\n}\r\n";
        assert_eq!(
            diag_positions(src),
            vec![(8, 15, "missing field 'y' in struct 'Point'".to_string())]
        );

        let src = "enum Color {\r\n    Red,\r\n    Green,\r\n    Blue\r\n}\r\nint main() {\r\n    Color c = Red;\r\n    switch c {\r\n    case Red:\r\n        return 1;\r\n    }\r\n    return 0;\r\n}\r\n";
        assert_eq!(
            diag_positions(src),
            vec![
                (
                    8,
                    5,
                    "non-exhaustive switch: missing variant 'Green'".to_string()
                ),
                (
                    8,
                    5,
                    "non-exhaustive switch: missing variant 'Blue'".to_string()
                )
            ]
        );

        let src = "enum E { A }\r\nint f(E e) {\r\n    switch e {\r\n    case Nope:\r\n        return 0;\r\n    default:\r\n        return 1;\r\n    }\r\n}\r\n";
        assert_eq!(
            diag_positions(src),
            vec![(4, 10, "enum 'E' has no variant 'Nope'".to_string())]
        );

        let src = "struct P {\r\n    bool flag = 1;\r\n}\r\n";
        assert_eq!(
            diag_positions(src),
            vec![(
                2,
                17,
                "default for field 'flag' has type int, expected bool".to_string()
            )]
        );

        let src = "int f() { print_string(\"αβ\"); return 1 + true; }\n";
        assert_eq!(
            diag_positions(src),
            vec![(1, 38, "cannot apply '+' to int and bool".to_string())]
        );
    }
}
