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
        drops: HashMap::new(),
        errors: Vec::new(),
        next_var_id: 0,
    };
    checker.check_program(program);
    if checker.errors.is_empty() {
        Ok(())
    } else {
        Err(checker.errors)
    }
}

#[derive(Clone)]
struct ParamSig {
    ty: Type,
    convention: ParamConvention,
}

#[derive(Clone)]
struct FnSig {
    params: Vec<ParamSig>,
    ret: Type,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VarKind {
    Mutable,
    Const,
    ReadOnlyParam,
    InoutParam,
    TakeParam,
    ReadOnlyBinding,
}

#[derive(Clone)]
struct VarInfo {
    ty: Type,
    kind: VarKind,
    id: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct PlaceKey {
    var: usize,
    root: String,
    path: Vec<String>,
}

impl PlaceKey {
    fn display(&self) -> String {
        let mut out = self.root.clone();
        for part in &self.path {
            out.push('.');
            out.push_str(part);
        }
        out
    }
}

#[derive(Clone, Default)]
struct MoveState {
    moved: HashSet<PlaceKey>,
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
    drops: HashMap<String, ()>,
    errors: Vec<Diagnostic>,
    next_var_id: usize,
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

        let mut skip_functions = vec![false; program.functions.len()];
        for (i, f) in program.functions.iter().enumerate() {
            if f.name == "drop" {
                self.validate_drop_decl(f, i, &mut skip_functions);
                continue;
            }
            if self.functions.contains_key(&f.name) {
                self.errors.push(Diagnostic::new(
                    f.span,
                    format!("duplicate function '{}'", f.name),
                ));
                skip_functions[i] = true;
                continue;
            }
            self.functions.insert(
                f.name.clone(),
                FnSig {
                    params: f
                        .params
                        .iter()
                        .map(|p| ParamSig {
                            ty: p.ty.clone(),
                            convention: p.convention,
                        })
                        .collect(),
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
            if skip_functions[i] {
                continue;
            }
            self.check_function(f);
        }
    }

    fn validate_drop_decl(&mut self, f: &Function, i: usize, skip_functions: &mut [bool]) {
        let mut valid = true;
        if f.ret != Type::Void {
            self.push_error(f.ret_span, "drop must return void");
            valid = false;
        }
        if f.params.len() != 1 {
            self.push_error(f.span, "drop must take exactly one parameter");
            return;
        }
        let param = &f.params[0];
        if param.convention != ParamConvention::Inout {
            self.push_error(param.span, "drop parameter must be inout");
            valid = false;
        }
        let type_name = match &param.ty {
            Type::Named(name)
                if self.structs.contains_key(name) || self.enums.contains_key(name) =>
            {
                Some(name.clone())
            }
            Type::Named(name) if !self.type_exists(name) => None,
            _ => {
                self.push_error(
                    param.ty_span,
                    "drop parameter type must be a struct or enum",
                );
                None
            }
        };
        if let Some(name) = type_name {
            if self.drops.contains_key(&name) {
                self.push_error(f.span, format!("duplicate drop for type '{}'", name));
                skip_functions[i] = true;
            } else if valid {
                self.drops.insert(name, ());
            }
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

    fn is_copyable(&self, ty: &Type) -> bool {
        let mut visiting = HashSet::new();
        self.is_copyable_inner(ty, &mut visiting)
    }

    fn is_copyable_inner(&self, ty: &Type, visiting: &mut HashSet<String>) -> bool {
        match ty {
            Type::Int | Type::Bool | Type::String => true,
            Type::Void => false,
            Type::Generic { .. } | Type::SelfType | Type::Infer(_) => false,
            Type::Named(name) => {
                if self.drops.contains_key(name) {
                    return false;
                }
                if let Some(s) = self.structs.get(name) {
                    if !visiting.insert(name.clone()) {
                        return false;
                    }
                    let ok = s
                        .fields
                        .iter()
                        .all(|f| self.is_copyable_inner(&f.ty, visiting));
                    visiting.remove(name);
                    return ok;
                }
                if let Some(e) = self.enums.get(name) {
                    if !visiting.insert(name.clone()) {
                        return false;
                    }
                    let ok = e.variants.iter().all(|v| {
                        v.fields
                            .iter()
                            .all(|f| self.is_copyable_inner(&f.ty, visiting))
                    });
                    visiting.remove(name);
                    return ok;
                }
                false
            }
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
                let kind = match p.convention {
                    ParamConvention::ReadOnly => VarKind::ReadOnlyParam,
                    ParamConvention::Inout => VarKind::InoutParam,
                    ParamConvention::Take => VarKind::TakeParam,
                };
                let id = self.new_var_id();
                scope.insert(
                    p.name.clone(),
                    VarInfo {
                        ty: p.ty.clone(),
                        kind,
                        id,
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
        let mut state = MoveState::default();
        let returns = self.check_stmts(&f.body.stmts, &mut scopes, f, &mut state);
        if f.ret != Type::Void && !returns {
            self.push_error(f.span, format!("missing return in function '{}'", f.name));
        }
    }

    fn new_var_id(&mut self) -> usize {
        let id = self.next_var_id;
        self.next_var_id += 1;
        id
    }

    fn check_stmts(
        &mut self,
        stmts: &[Stmt],
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        f: &Function,
        state: &mut MoveState,
    ) -> bool {
        let mut returns = false;
        for stmt in stmts {
            if self.check_stmt(stmt, scopes, f, state) {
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
        state: &mut MoveState,
    ) -> bool {
        scopes.push(HashMap::new());
        let returns = self.check_stmts(&block.stmts, scopes, f, state);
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
        state: &mut MoveState,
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
                    let init_ty = self.consume_owned(init, Some(ty), scopes, state);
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
                    let id = self.new_var_id();
                    scope.insert(
                        name.clone(),
                        VarInfo {
                            ty: ty.clone(),
                            kind,
                            id,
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
                    None => {
                        self.push_error(*span, format!("undefined variable '{}'", target.root));
                        None
                    }
                };
                let allowed = match &root_info {
                    None => false,
                    Some(info) => match info.kind {
                        VarKind::Const => {
                            self.push_error(
                                *span,
                                format!("cannot assign to const variable '{}'", target.root),
                            );
                            false
                        }
                        VarKind::ReadOnlyParam => {
                            self.push_error(
                                *span,
                                format!("cannot assign to read-only parameter '{}'", target.root),
                            );
                            false
                        }
                        VarKind::ReadOnlyBinding => {
                            self.push_error(
                                *span,
                                format!("cannot assign to read-only binding '{}'", target.root),
                            );
                            false
                        }
                        VarKind::Mutable | VarKind::InoutParam | VarKind::TakeParam => true,
                    },
                };
                let value_ty = self.consume_owned(value, target_ty.as_ref(), scopes, state);
                if let (Some(info), Some(t), Some(expected)) =
                    (&root_info, value_ty, target_ty.as_ref())
                {
                    if allowed && t != *expected {
                        self.push_error(*span, format!("cannot assign {} to {}", t, expected));
                    }
                    let key = PlaceKey {
                        var: info.id,
                        root: target.root.clone(),
                        path: target.fields.iter().map(|f| f.name.clone()).collect(),
                    };
                    let ancestors_ok = if allowed && !target.fields.is_empty() {
                        self.check_assign_ancestors(&key, *span, state)
                    } else {
                        allowed
                    };
                    if ancestors_ok {
                        self.reinit_place(&key, state);
                    }
                }
                false
            }
            Stmt::Return { value, span } => {
                match value {
                    Some(expr) => {
                        if f.ret == Type::Void {
                            if let Some(t) = self.check_expr(expr, None, scopes, state) {
                                self.push_error(
                                    *span,
                                    format!("function '{}' returns void, found {}", f.name, t),
                                );
                            }
                        } else {
                            let expected = f.ret.clone();
                            if let Some(t) =
                                self.consume_owned(expr, Some(&expected), scopes, state)
                            {
                                if t != expected {
                                    self.push_error(
                                        *span,
                                        format!(
                                            "function '{}' returns {}, found {}",
                                            f.name, expected, t
                                        ),
                                    );
                                }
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
            Stmt::If(ifstmt) => self.check_if(ifstmt, scopes, f, state),
            Stmt::While { cond, body, .. } => {
                let mut cond_state = state.clone();
                if let Some(t) = self.check_expr(cond, None, scopes, &mut cond_state) {
                    if t != Type::Bool {
                        self.push_error(
                            expr_span(cond),
                            format!("while condition must be bool, found {}", t),
                        );
                    }
                }
                let mut body_state = cond_state.clone();
                let _ = self.check_block(body, scopes, f, &mut body_state);
                *state = union_states(&cond_state, &body_state);
                false
            }
            Stmt::Switch {
                scrutinee,
                arms,
                span,
            } => self.check_switch(scrutinee, arms, *span, scopes, f, state),
            Stmt::Block(block) => self.check_block(block, scopes, f, state),
            Stmt::Expr(expr) => {
                if !matches!(
                    expr,
                    Expr::Call { .. } | Expr::MethodCall { .. } | Expr::QualifiedCall { .. }
                ) {
                    self.push_error(
                        expr_span(expr),
                        "only function calls can be used as statements",
                    );
                } else {
                    let _ = self.check_expr(expr, None, scopes, state);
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
        state: &mut MoveState,
    ) -> bool {
        match &ifstmt.cond {
            IfCond::Expr(cond) => {
                if let Some(t) = self.check_expr(cond, None, scopes, state) {
                    if t != Type::Bool {
                        self.push_error(
                            expr_span(cond),
                            format!("if condition must be bool, found {}", t),
                        );
                    }
                }
                let pre_state = state.clone();
                let mut then_state = pre_state.clone();
                let then_returns = self.check_block(&ifstmt.then_block, scopes, f, &mut then_state);
                let mut else_state = pre_state.clone();
                let else_returns = self.check_else(&ifstmt.else_branch, scopes, f, &mut else_state);
                self.join_if(
                    state,
                    pre_state,
                    then_state,
                    then_returns,
                    else_state,
                    else_returns,
                )
            }
            IfCond::Is {
                expr,
                pattern,
                span,
            } => {
                let scrutinee_ty = self.check_expr(expr, None, scopes, state);
                let scrutinee_place = self
                    .place_of_expr(expr, None, scopes)
                    .map(|(p, i)| (p, i.kind));
                let pre_state = state.clone();
                scopes.push(HashMap::new());
                let mut then_state = pre_state.clone();
                if matches!(&scrutinee_ty, Some(Type::Void)) {
                    self.push_error(*span, "cannot use pattern on void");
                } else if let Some(ty) = &scrutinee_ty {
                    let _ = self.check_pattern(
                        pattern,
                        ty,
                        scrutinee_place.as_ref(),
                        expr_span(expr),
                        scopes,
                        true,
                        &mut then_state,
                    );
                }
                let then_returns =
                    self.check_stmts(&ifstmt.then_block.stmts, scopes, f, &mut then_state);
                scopes.pop();
                let mut else_state = pre_state.clone();
                let else_returns = self.check_else(&ifstmt.else_branch, scopes, f, &mut else_state);
                self.join_if(
                    state,
                    pre_state,
                    then_state,
                    then_returns,
                    else_state,
                    else_returns,
                )
            }
        }
    }

    fn check_else(
        &mut self,
        else_branch: &Option<ElseBranch>,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        f: &Function,
        state: &mut MoveState,
    ) -> bool {
        match else_branch {
            Some(ElseBranch::Else(block)) => self.check_block(block, scopes, f, state),
            Some(ElseBranch::ElseIf(inner)) => self.check_if(inner, scopes, f, state),
            None => false,
        }
    }

    fn join_if(
        &mut self,
        state: &mut MoveState,
        pre_state: MoveState,
        then_state: MoveState,
        then_returns: bool,
        else_state: MoveState,
        else_returns: bool,
    ) -> bool {
        if then_returns && else_returns {
            *state = pre_state;
            true
        } else if then_returns {
            *state = else_state;
            false
        } else if else_returns {
            *state = then_state;
            false
        } else {
            *state = union_states(&then_state, &else_state);
            false
        }
    }

    fn check_switch(
        &mut self,
        scrutinee: &Expr,
        arms: &[SwitchArm],
        span: Span,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        f: &Function,
        state: &mut MoveState,
    ) -> bool {
        let scrutinee_ty = self.check_expr(scrutinee, None, scopes, state);
        let scrutinee_place = self
            .place_of_expr(scrutinee, None, scopes)
            .map(|(p, i)| (p, i.kind));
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
        let pre_state = state.clone();
        let mut continuing: Vec<MoveState> = Vec::new();

        for arm in arms {
            let mut arm_state = pre_state.clone();
            let arm_returns;
            if arm.is_default {
                if seen_default {
                    self.push_error(arm.span, "duplicate default case");
                }
                seen_default = true;
                scopes.push(HashMap::new());
                arm_returns = self.check_stmts(&arm.body, scopes, f, &mut arm_state);
                scopes.pop();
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
                        if let Some(name) = self.check_pattern(
                            pattern,
                            ty,
                            scrutinee_place.as_ref(),
                            expr_span(scrutinee),
                            scopes,
                            allow_bindings,
                            &mut arm_state,
                        ) {
                            covered.insert(name);
                        }
                    }
                }
                arm_returns = self.check_stmts(&arm.body, scopes, f, &mut arm_state);
                scopes.pop();
            }
            all_arms_return &= arm_returns;
            if !arm_returns {
                continuing.push(arm_state);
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

        if continuing.is_empty() {
            *state = pre_state;
        } else {
            let mut merged = MoveState::default();
            for s in &continuing {
                merged.moved.extend(s.moved.iter().cloned());
            }
            *state = merged;
        }
        exhaustive && all_arms_return
    }

    fn check_pattern(
        &mut self,
        pattern: &Pattern,
        scrutinee_ty: &Type,
        scrutinee_place: Option<&(PlaceKey, VarKind)>,
        scrutinee_span: Span,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        allow_bindings: bool,
        state: &mut MoveState,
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
                let has_take = bindings.iter().any(|b| b.is_take);
                if has_take && allow_bindings {
                    if let Some((place, kind)) = scrutinee_place {
                        let mut ok = true;
                        match kind {
                            VarKind::Const => {
                                self.push_error(
                                    scrutinee_span,
                                    format!("cannot move out of const variable '{}'", place.root),
                                );
                                ok = false;
                            }
                            VarKind::ReadOnlyParam => {
                                self.push_error(
                                    scrutinee_span,
                                    format!(
                                        "cannot move out of read-only parameter '{}'",
                                        place.root
                                    ),
                                );
                                ok = false;
                            }
                            VarKind::InoutParam => {
                                self.push_error(
                                    scrutinee_span,
                                    format!("cannot move out of inout parameter '{}'", place.root),
                                );
                                ok = false;
                            }
                            VarKind::ReadOnlyBinding => {
                                self.push_error(
                                    scrutinee_span,
                                    format!(
                                        "cannot move out of read-only binding '{}'",
                                        place.root
                                    ),
                                );
                                ok = false;
                            }
                            VarKind::Mutable | VarKind::TakeParam => {}
                        }
                        if ok {
                            state.moved.insert(place.clone());
                        }
                    }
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
                            let kind = if binding.is_take || self.is_copyable(&field.ty) {
                                VarKind::Mutable
                            } else {
                                VarKind::ReadOnlyBinding
                            };
                            let id = self.new_var_id();
                            scopes.last_mut().unwrap().insert(
                                binding.name.clone(),
                                VarInfo {
                                    ty: field.ty.clone(),
                                    kind,
                                    id,
                                },
                            );
                        }
                    }
                }
                Some(variant.clone())
            }
        }
    }

    fn struct_field_type(&self, ty: &Type, field: &str) -> Option<Type> {
        match ty {
            Type::Named(name) => self.structs.get(name).and_then(|s| {
                s.fields
                    .iter()
                    .find(|f| f.name == field)
                    .map(|f| f.ty.clone())
            }),
            _ => None,
        }
    }

    fn place_of_expr(
        &self,
        expr: &Expr,
        expected: Option<&Type>,
        scopes: &[HashMap<String, VarInfo>],
    ) -> Option<(PlaceKey, VarInfo)> {
        match expr {
            Expr::Ident(name, _) => {
                if let Some(Type::Named(enum_name)) = expected {
                    if let Some(info) = self.enums.get(enum_name) {
                        if info.variants.iter().any(|v| v.name == *name) {
                            return None;
                        }
                    }
                }
                let info = lookup_var(scopes, name)?;
                Some((
                    PlaceKey {
                        var: info.id,
                        root: name.clone(),
                        path: Vec::new(),
                    },
                    info,
                ))
            }
            Expr::Field { object, field, .. } => {
                if let Expr::Ident(base, _) = object.as_ref() {
                    if self.enums.contains_key(base) {
                        return None;
                    }
                }
                let (base_key, base_info) = self.place_of_expr(object, None, scopes)?;
                let field_ty = self.struct_field_type(&base_info.ty, field)?;
                let mut path = base_key.path.clone();
                path.push(field.clone());
                Some((
                    PlaceKey {
                        var: base_key.var,
                        root: base_key.root,
                        path,
                    },
                    VarInfo {
                        ty: field_ty,
                        kind: base_info.kind,
                        id: base_info.id,
                    },
                ))
            }
            _ => None,
        }
    }

    fn place_unavailable_label(&self, key: &PlaceKey, state: &MoveState) -> Option<String> {
        for len in 0..=key.path.len() {
            let mut prefix = key.clone();
            prefix.path.truncate(len);
            if state.moved.contains(&prefix) {
                return Some(prefix.display());
            }
        }
        let has_descendant = state.moved.iter().any(|m| {
            m.var == key.var
                && m.path.len() > key.path.len()
                && m.path[..key.path.len()] == key.path[..]
        });
        if has_descendant {
            return Some(key.display());
        }
        None
    }

    fn check_place_available(&mut self, key: &PlaceKey, span: Span, state: &MoveState) -> bool {
        if let Some(label) = self.place_unavailable_label(key, state) {
            self.push_error(span, format!("use of moved value '{}'", label));
            false
        } else {
            true
        }
    }

    fn check_assign_ancestors(&mut self, key: &PlaceKey, span: Span, state: &MoveState) -> bool {
        for len in 0..key.path.len() {
            let mut prefix = key.clone();
            prefix.path.truncate(len);
            if state.moved.contains(&prefix) {
                self.push_error(span, format!("use of moved value '{}'", prefix.display()));
                return false;
            }
        }
        true
    }

    fn move_place(
        &mut self,
        place: &PlaceKey,
        kind: VarKind,
        span: Span,
        state: &mut MoveState,
    ) -> bool {
        match kind {
            VarKind::Const => {
                self.push_error(
                    span,
                    format!("cannot move out of const variable '{}'", place.root),
                );
                return false;
            }
            VarKind::ReadOnlyParam => {
                self.push_error(
                    span,
                    format!("cannot move out of read-only parameter '{}'", place.root),
                );
                return false;
            }
            VarKind::InoutParam => {
                self.push_error(
                    span,
                    format!("cannot move out of inout parameter '{}'", place.root),
                );
                return false;
            }
            VarKind::ReadOnlyBinding => {
                self.push_error(
                    span,
                    format!("cannot move out of read-only binding '{}'", place.root),
                );
                return false;
            }
            VarKind::Mutable | VarKind::TakeParam => {}
        }
        state.moved.insert(place.clone());
        true
    }

    fn reinit_place(&self, key: &PlaceKey, state: &mut MoveState) {
        if key.path.is_empty() {
            state.moved.retain(|m| m.var != key.var);
        } else {
            state.moved.retain(|m| {
                !(m.var == key.var
                    && m.path.len() >= key.path.len()
                    && m.path[..key.path.len()] == key.path[..])
            });
        }
    }

    fn consume_owned(
        &mut self,
        expr: &Expr,
        expected: Option<&Type>,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        state: &mut MoveState,
    ) -> Option<Type> {
        let ty = self.check_expr(expr, expected, scopes, state)?;
        if let Some(expected_ty) = expected {
            if !self.is_copyable(expected_ty) {
                if let Some((place, info)) = self.place_of_expr(expr, expected, scopes) {
                    self.move_place(&place, info.kind, expr_span(expr), state);
                }
            }
        }
        Some(ty)
    }

    fn check_expr(
        &mut self,
        expr: &Expr,
        expected: Option<&Type>,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        state: &mut MoveState,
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
                    Some(info) => {
                        let key = PlaceKey {
                            var: info.id,
                            root: name.clone(),
                            path: Vec::new(),
                        };
                        self.check_place_available(&key, *span, state);
                        Some(info.ty)
                    }
                    None => {
                        self.push_error(*span, format!("undefined variable '{}'", name));
                        None
                    }
                }
            }
            Expr::Unary { op, expr, span } => {
                let t = self.check_expr(expr, None, scopes, state)?;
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
                let lt = self.check_expr(left, None, scopes, state);
                let rt = self.check_expr(right, None, scopes, state);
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
                if let Some((key, info)) = self.place_of_expr(expr, None, scopes) {
                    self.check_place_available(&key, expr_span(expr), state);
                    return Some(info.ty);
                }
                let obj_ty = self.check_expr(object, None, scopes, state)?;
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
                            state,
                        );
                    } else {
                        self.push_error(
                            *variant_span,
                            format!("enum '{}' has no variant '{}'", type_name, variant),
                        );
                        for arg in args {
                            let _ = self.check_expr(arg, None, scopes, state);
                        }
                        return None;
                    }
                } else if self.structs.contains_key(type_name) {
                    self.push_error(
                        *type_name_span,
                        format!("type '{}' is not an enum", type_name),
                    );
                    for arg in args {
                        let _ = self.check_expr(arg, None, scopes, state);
                    }
                    return None;
                } else if lookup_var(scopes, type_name).is_some() {
                    let receiver = Expr::Ident(type_name.clone(), *type_name_span);
                    return self.check_method_call(
                        &receiver,
                        variant,
                        *variant_span,
                        args,
                        *span,
                        scopes,
                        state,
                    );
                } else {
                    self.push_error(*type_name_span, format!("unknown type '{}'", type_name));
                    for arg in args {
                        let _ = self.check_expr(arg, None, scopes, state);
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
                                let _ = self.check_expr(value, None, scopes, state);
                            }
                        }
                        StructLiteralFields::Named(named) => {
                            for field in named {
                                let _ = self.check_expr(&field.value, None, scopes, state);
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
                                let actual =
                                    self.consume_owned(value, Some(&field.ty), scopes, state);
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
                                let _ = self.check_expr(value, None, scopes, state);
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
                                    let _ = self.check_expr(&field.value, None, scopes, state);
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
                                        let _ = self.consume_owned(
                                            &field.value,
                                            Some(&decl.ty),
                                            scopes,
                                            state,
                                        );
                                    } else {
                                        let actual = self.consume_owned(
                                            &field.value,
                                            Some(&decl.ty),
                                            scopes,
                                            state,
                                        );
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
            Expr::MethodCall {
                receiver,
                method,
                method_span,
                args,
                span,
            } => self.check_method_call(receiver, method, *method_span, args, *span, scopes, state),
            Expr::Call { name, args, span } => {
                if let Some(Type::Named(enum_name)) = expected {
                    if let Some(info) = self.enums.get(enum_name).cloned() {
                        if let Some(variant) =
                            info.variants.iter().find(|v| v.name == *name).cloned()
                        {
                            return self.check_variant_args(
                                &variant, name, enum_name, args, *span, scopes, state,
                            );
                        }
                    }
                }
                if let Some(sig) = self.functions.get(name).cloned() {
                    let arg_refs: Vec<&Expr> = args.iter().collect();
                    return self.check_user_call(name, &sig, &arg_refs, *span, scopes, state);
                }
                if let Some(b) = builtins::lookup(name) {
                    return self.check_builtin_call(name, &b, args, *span, scopes, state);
                }
                self.push_error(*span, format!("undefined function '{}'", name));
                for arg in args {
                    let _ = self.check_expr(arg, None, scopes, state);
                }
                None
            }
        }
    }

    fn check_method_call(
        &mut self,
        receiver: &Expr,
        method: &str,
        method_span: Span,
        args: &[Expr],
        span: Span,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        state: &mut MoveState,
    ) -> Option<Type> {
        if let Some(sig) = self.functions.get(method).cloned() {
            let mut arg_refs: Vec<&Expr> = Vec::with_capacity(args.len() + 1);
            arg_refs.push(receiver);
            arg_refs.extend(args.iter());
            return self.check_user_call(method, &sig, &arg_refs, span, scopes, state);
        }
        if builtins::lookup(method).is_some() {
            self.push_error(
                method_span,
                format!("builtin '{}' cannot be called with dot syntax", method),
            );
        } else {
            self.push_error(method_span, format!("undefined function '{}'", method));
        }
        let _ = self.check_expr(receiver, None, scopes, state);
        for arg in args {
            let _ = self.check_expr(arg, None, scopes, state);
        }
        None
    }

    fn check_user_call(
        &mut self,
        name: &str,
        sig: &FnSig,
        args: &[&Expr],
        span: Span,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        state: &mut MoveState,
    ) -> Option<Type> {
        if args.len() != sig.params.len() {
            for (i, arg) in args.iter().enumerate() {
                let expected = sig.params.get(i).map(|p| &p.ty);
                let _ = self.check_expr(arg, expected, scopes, state);
            }
            self.push_error(
                span,
                format!(
                    "function '{}' expects {} arguments, got {}",
                    name,
                    sig.params.len(),
                    args.len()
                ),
            );
            return Some(sig.ret.clone());
        }
        let places: Vec<Option<(PlaceKey, VarInfo)>> = args
            .iter()
            .enumerate()
            .map(|(i, arg)| self.place_of_expr(arg, Some(&sig.params[i].ty), scopes))
            .collect();
        let mut conflicted: HashSet<usize> = HashSet::new();
        for i in 0..args.len() {
            let Some((pi, _)) = &places[i] else {
                continue;
            };
            for j in 0..i {
                let Some((pj, _)) = &places[j] else {
                    continue;
                };
                if pi.var == pj.var
                    && (prefix_of(&pj.path, &pi.path) || prefix_of(&pi.path, &pj.path))
                    && (sig.params[i].convention != ParamConvention::ReadOnly
                        || sig.params[j].convention != ParamConvention::ReadOnly)
                {
                    let conflict_place = if sig.params[i].convention != ParamConvention::ReadOnly {
                        pi
                    } else {
                        pj
                    };
                    self.push_error(
                        expr_span(args[i]),
                        format!(
                            "conflicting arguments for place '{}' in call to '{}'",
                            conflict_place.display(),
                            name
                        ),
                    );
                    conflicted.insert(i);
                    conflicted.insert(j);
                    break;
                }
            }
        }
        let mut available_before: Vec<bool> = vec![false; args.len()];
        let mut delayed_take_moves: Vec<usize> = Vec::new();
        for i in 0..args.len() {
            let expected = &sig.params[i].ty;
            let convention = sig.params[i].convention;
            available_before[i] = places[i]
                .as_ref()
                .map(|(place, _)| self.place_unavailable_label(place, state).is_none())
                .unwrap_or(false);
            let actual = self.check_expr(args[i], Some(expected), scopes, state);
            if let Some(actual) = &actual {
                if actual != expected {
                    self.push_error(
                        expr_span(args[i]),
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
            if convention == ParamConvention::Inout {
                match &places[i] {
                    None => {
                        if actual.is_some() {
                            self.push_error(
                                expr_span(args[i]),
                                format!(
                                    "inout argument {} of '{}' must be a mutable place",
                                    i + 1,
                                    name
                                ),
                            );
                        }
                    }
                    Some((place, info)) => match info.kind {
                        VarKind::Const => self.push_error(
                            expr_span(args[i]),
                            format!("cannot pass const variable '{}' as inout", place.root),
                        ),
                        VarKind::ReadOnlyParam => self.push_error(
                            expr_span(args[i]),
                            format!("cannot pass read-only parameter '{}' as inout", place.root),
                        ),
                        VarKind::ReadOnlyBinding => self.push_error(
                            expr_span(args[i]),
                            format!("cannot pass read-only binding '{}' as inout", place.root),
                        ),
                        VarKind::Mutable | VarKind::InoutParam | VarKind::TakeParam => {}
                    },
                }
            }
            if convention == ParamConvention::Take {
                if let Some((place, info)) = &places[i] {
                    let conflicts_later = (i + 1..args.len()).any(|k| {
                        places[k].as_ref().is_some_and(|(pk, _)| {
                            place.var == pk.var
                                && (prefix_of(&place.path, &pk.path)
                                    || prefix_of(&pk.path, &place.path))
                        })
                    });
                    if conflicts_later {
                        delayed_take_moves.push(i);
                    } else {
                        self.move_place(place, info.kind, expr_span(args[i]), state);
                    }
                }
            }
        }
        for i in delayed_take_moves {
            if let Some((place, info)) = &places[i] {
                self.move_place(place, info.kind, expr_span(args[i]), state);
            }
        }
        for i in 0..args.len() {
            if conflicted.contains(&i) || !available_before[i] {
                continue;
            }
            let convention = sig.params[i].convention;
            if matches!(
                convention,
                ParamConvention::ReadOnly | ParamConvention::Inout
            ) {
                if let Some((place, _)) = &places[i] {
                    if let Some(label) = self.place_unavailable_label(place, state) {
                        self.push_error(
                            expr_span(args[i]),
                            format!("use of moved value '{}'", label),
                        );
                    }
                }
            }
        }
        Some(sig.ret.clone())
    }

    fn check_builtin_call(
        &mut self,
        name: &str,
        sig: &builtins::BuiltinSig,
        args: &[Expr],
        span: Span,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        state: &mut MoveState,
    ) -> Option<Type> {
        let mut arg_types = Vec::with_capacity(args.len());
        for (i, arg) in args.iter().enumerate() {
            arg_types.push(self.check_expr(arg, sig.params.get(i), scopes, state));
        }
        if args.len() != sig.params.len() {
            self.push_error(
                span,
                format!(
                    "function '{}' expects {} arguments, got {}",
                    name,
                    sig.params.len(),
                    args.len()
                ),
            );
        } else {
            for (i, (expected, actual)) in sig.params.iter().zip(arg_types.iter()).enumerate() {
                if let Some(actual) = actual {
                    if actual != expected {
                        self.push_error(
                            expr_span(&args[i]),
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
        Some(sig.ret.clone())
    }

    fn check_variant_args(
        &mut self,
        variant: &VariantDecl,
        variant_name: &str,
        enum_name: &str,
        args: &[Expr],
        call_span: Span,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        state: &mut MoveState,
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
                let _ = self.check_expr(arg, None, scopes, state);
            }
        } else {
            for (i, arg) in args.iter().enumerate() {
                let field = &variant.fields[i];
                let actual = self.consume_owned(arg, Some(&field.ty), scopes, state);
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

fn prefix_of(prefix: &[String], path: &[String]) -> bool {
    prefix.len() <= path.len() && path[..prefix.len()] == *prefix
}

fn union_states(a: &MoveState, b: &MoveState) -> MoveState {
    let mut moved = a.moved.clone();
    moved.extend(b.moved.iter().cloned());
    MoveState { moved }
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

    #[test]
    fn validates_drop_declarations() {
        ok("struct A { int x; } void drop(inout A a) { print_int(a.x); } int f() { A a = { 1 }; return a.x; }");
        ok("struct A { int x; } struct B { int y; } void drop(inout A a) { a.x = 1; } void drop(inout B b) { b.y = 2; }");
        assert_eq!(
            errs("struct A { int x; } void drop(A a) {}"),
            vec!["drop parameter must be inout"]
        );
        assert_eq!(
            errs("struct A { int x; } int drop(inout A a) { return 0; }"),
            vec!["drop must return void"]
        );
        assert_eq!(
            errs("struct A { int x; } void drop(inout A a, int b) {}"),
            vec!["drop must take exactly one parameter"]
        );
        assert_eq!(
            errs("void drop(inout int x) {}"),
            vec!["drop parameter type must be a struct or enum"]
        );
        assert_eq!(
            errs("struct A { int x; } void drop(inout A a) {} void drop(inout A b) {}"),
            vec!["duplicate drop for type 'A'"]
        );
        assert_eq!(
            errs("struct A { int x; } void drop(inout A a) {} int f() { A a = { 1 }; drop(a); return 0; }"),
            vec!["undefined function 'drop'"]
        );
        assert_eq!(
            errs("enum E { A } void drop(inout E e) {}"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn checks_parameter_conventions() {
        ok("struct P { int x; } void scale(inout P p, int k) { p.x = p.x * k; } int f() { P p = { 2 }; scale(p, 3); return p.x; }");
        ok("void inc(inout int x) { x = x + 1; } void twice(inout int x) { inc(x); inc(x); }");
        ok("struct P { int x; } void consume(take P p) { p.x = 5; } int f() { consume(P { 1 }); return 0; }");
        ok("struct P { int x; } void read(P p) { int x = p.x; print_int(x); } int f() { P p = { 1 }; read(P { 1 }); read(p); return 0; }");
        ok("struct Point { int x; } struct I { Point p; } void bump(inout int x) { x = x + 1; } int f() { I o = { { 1 } }; bump(o.p.x); return o.p.x; }");
        assert_eq!(
            errs("void g(inout int x) {} int f() { g(1); return 0; }"),
            vec!["inout argument 1 of 'g' must be a mutable place"]
        );
        assert_eq!(
            errs("struct P { int x; } void scale(inout P p, int k) { p.x = p.x * k; } int f() { scale(P { 2 }, 3); return 0; }"),
            vec!["inout argument 1 of 'scale' must be a mutable place"]
        );
        assert_eq!(
            errs("struct P { int x; } void scale(inout P p) { p.x = 2; } int f() { const P p = { 1 }; scale(p); return 0; }"),
            vec!["cannot pass const variable 'p' as inout"]
        );
        assert_eq!(
            errs("struct P { int x; } void scale(inout P p) { p.x = 2; } void read(P p) { scale(p); }"),
            vec!["cannot pass read-only parameter 'p' as inout"]
        );
    }

    #[test]
    fn checks_call_site_aliasing() {
        ok("void r(int a, int b) {} int f() { int x = 1; r(x, x); return 0; }");
        ok("struct P { int x; int y; } void g(inout int a, inout int b, int c) {} int f() { P p = { 1, 2 }; g(p.x, p.y, 3); return 0; }");
        assert_eq!(
            errs("void g(inout int a, inout int b) {} int f() { int x = 1; g(x, x); return 0; }"),
            vec!["conflicting arguments for place 'x' in call to 'g'"]
        );
        assert_eq!(
            errs("void h(inout int a, int b) {} int f() { int x = 1; h(x, x); return 0; }"),
            vec!["conflicting arguments for place 'x' in call to 'h'"]
        );
        assert_eq!(
            errs("void t(take int a, inout int b) {} int f() { int x = 1; t(x, x); return 0; }"),
            vec!["conflicting arguments for place 'x' in call to 't'"]
        );
        assert_eq!(
            errs("struct P { int x; int y; } void g(inout int a, inout int b) {} int f() { P p = { 1, 2 }; g(p.x, p.x); return 0; }"),
            vec!["conflicting arguments for place 'p.x' in call to 'g'"]
        );
        assert_eq!(
            errs("struct P { int x; int y; } void g(inout P p, int x) {} int f() { P p = { 1, 2 }; g(p, p.x); return 0; }"),
            vec!["conflicting arguments for place 'p' in call to 'g'"]
        );
        assert_eq!(
            errs("struct P { int x; } void inc(inout P p, int y) { p.x = y; } int f() { P p = { 1 }; p.inc(p.x); return 0; }"),
            vec!["conflicting arguments for place 'p' in call to 'inc'"]
        );
    }

    #[test]
    fn resolves_dot_calls_and_ufcs_rules() {
        ok("struct P { int x; } int get(P p) { return p.x; } void inc(inout P p) { p.x = p.x + 1; } P make() { return { 4 }; } int f() { P p = { 1 }; p.inc(); print_int(p.get()); print_int(P { 3 }.get()); return make().get(); }");
        ok("struct P { int x; } int get(P p) { return p.x; } void inc(inout P p) { p.x = p.x + 1; } struct I { P p; } int f() { I i = { { 1 } }; i.p.inc(); return i.p.get(); }");
        ok("struct P { int len; } int len(P p) { return p.len; } int f() { P p = { 2 }; return p.len + p.len(); }");
        assert_eq!(
            errs("struct P { int x; } int f() { P p = { 1 }; p.nope(); return 0; }"),
            vec!["undefined function 'nope'"]
        );
        assert_eq!(
            errs("int f() { \"x\".print_string(); return 0; }"),
            vec!["builtin 'print_string' cannot be called with dot syntax"]
        );
        assert_eq!(
            errs("struct P { int x; } int len(P p) { return p.x; } int f() { int n = 1; return n.len(); }"),
            vec!["argument 1 of 'len' expects P, found int"]
        );
        assert_eq!(
            errs("int f() { 1.nope(); return 0; }"),
            vec!["undefined function 'nope'"]
        );
    }

    #[test]
    fn checks_moves_and_use_after_move() {
        ok("struct F { int x; } void drop(inout F f) {} void consume(take F f) {} int g() { F f = { 1 }; consume(f); f = F { 2 }; return f.x; }");
        ok("struct F { int x; } void drop(inout F f) {} void consume(take F f) {} struct B { F f; int tag; } int g() { B b = { { 1 }, 2 }; consume(b.f); print_int(b.tag); return b.tag; }");
        ok("struct F { int x; } void drop(inout F f) {} void consume(take F f) {} struct B { F f; int tag; } int g() { B b = { { 1 }, 2 }; consume(b.f); b.f = F { 3 }; return b.tag; }");
        ok("struct F { int x; } void drop(inout F f) {} void consume(take F f) {} struct B { F f; int tag; } int g() { B b = { { 1 }, 2 }; consume(b.f); b = B { { 4 }, 5 }; return b.tag; }");
        assert_eq!(
            errs("struct F { int x; } void drop(inout F f) {} void consume(take F f) {} int g() { F f = { 1 }; consume(f); return f.x; }"),
            vec!["use of moved value 'f'"]
        );
        assert_eq!(
            errs("struct F { int x; } void drop(inout F f) {} void consume(take F f) {} struct B { F f; int tag; } int g() { B b = { { 1 }, 2 }; consume(b.f); return b.f.x; }"),
            vec!["use of moved value 'b.f'"]
        );
        assert_eq!(
            errs("struct F { int x; } void drop(inout F f) {} void consume(take F f) {} struct B { F f; int tag; } void h(B b) {} int g() { B b = { { 1 }, 2 }; consume(b.f); h(b); return 0; }"),
            vec!["use of moved value 'b'"]
        );
        assert_eq!(
            errs("struct F { int x; } void drop(inout F f) {} void consume(take F f) {} int g() { const F f = { 1 }; consume(f); return 0; }"),
            vec!["cannot move out of const variable 'f'"]
        );
        assert_eq!(
            errs("struct F { int x; } void drop(inout F f) {} void consume(take F f) {} void read(F f) { consume(f); }"),
            vec!["cannot move out of read-only parameter 'f'"]
        );
        assert_eq!(
            errs("struct F { int x; } void drop(inout F f) {} void consume(take F f) {} void mod(inout F f) { consume(f); }"),
            vec!["cannot move out of inout parameter 'f'"]
        );
        ok("struct F { int x; } void drop(inout F f) {} F pass(take F f) { return f; }");
        assert_eq!(
            errs("void take_arg(take int x) {} int g() { int x = 1; take_arg(x); return x; }"),
            vec!["use of moved value 'x'"]
        );
        ok("void take_arg(take int x) {} int g() { int x = 1; take_arg(x); x = 2; return x; }");
    }

    #[test]
    fn checks_copyable_boundaries_and_pattern_moves() {
        ok("struct P { int x; } int g() { P p = { 1 }; P q = p; p.x = 2; return q.x; }");
        ok("struct P { int x; } void read(P p) { P q = p; } int g() { P p = { 1 }; read(p); print_int(p.x); return 0; }");
        ok("enum E { A(int v) } int g(E e) { switch e { case A(v): print_int(v); } return 0; }");
        ok("struct F { int x; } void drop(inout F f) {} enum E { Some(F f), None } int g() { E e = Some(F { 1 }); switch e { case Some(f): print_int(f.x); return 0; case None: return 0; } }");
        assert_eq!(
            errs("struct F { int x; } void drop(inout F f) {} enum E { Some(F f), None } int g() { E e = Some(F { 1 }); switch e { case Some(f): f.x = 2; return 0; case None: return 0; } }"),
            vec!["cannot assign to read-only binding 'f'"]
        );
        assert_eq!(
            errs("struct F { int x; } void drop(inout F f) {} void consume(take F f) {} enum E { Some(F f), None } int g() { E e = Some(F { 1 }); switch e { case Some(f): consume(f); return 0; case None: return 0; } }"),
            vec!["cannot move out of read-only binding 'f'"]
        );
        assert_eq!(
            errs("struct F { int x; } void drop(inout F f) {} void bump(inout F f) {} enum E { Some(F f), None } int g() { E e = Some(F { 1 }); switch e { case Some(f): bump(f); return 0; case None: return 0; } }"),
            vec!["cannot pass read-only binding 'f' as inout"]
        );
        ok("struct F { int x; } void drop(inout F f) {} enum E { Some(F f), None } int g() { E e = Some(F { 1 }); switch e { case Some(take f): print_int(f.x); case None: return 0; } return 0; }");
        assert_eq!(
            errs("struct F { int x; } void drop(inout F f) {} enum E { Some(F f), None } void take_again(take E e) {} int g() { E e = Some(F { 1 }); switch e { case Some(take f): take_again(e); case None: return 0; } return 0; }"),
            vec!["use of moved value 'e'"]
        );
        assert_eq!(
            errs("struct F { int x; } void drop(inout F f) {} enum E { Some(F f), None } int g() { E e = Some(F { 1 }); switch e { case Some(take f): print_int(f.x); case None: return 0; } return 0; }"),
            Vec::<String>::new()
        );
        ok("struct F { int x; } void drop(inout F f) {} enum E { Some(F f), None } int g() { E e = Some(F { 1 }); if e is Some(take f) { print_int(f.x); } else { if e is None { return 1; } return 0; } return 0; }");
        assert_eq!(
            errs("struct F { int x; } void drop(inout F f) {} enum E { Some(F f), None } void use_e(E e) {} int g() { E e = Some(F { 1 }); if e is Some(take f) { print_int(f.x); } else { return 0; } use_e(e); return 0; }"),
            vec!["use of moved value 'e'"]
        );
        ok("struct F { int x; } void drop(inout F f) {} enum E { Some(F f), None } int g(take E e) { if e is Some(take f) { return f.x; } else if e is None { return 0; } return 1; }");
        assert_eq!(
            errs("struct F { int x; } void drop(inout F f) {} enum E { Some(F f), None } void take_arg(take E e) {} int g() { const E e = None; take_arg(e); return 0; }"),
            vec!["cannot move out of const variable 'e'"]
        );
        assert_eq!(
            errs("struct F { int x; } void drop(inout F f) {} enum E { Some(F f), None } int g() { if E.Some(F { 1 }) is Some(take f) { return f.x; } return 0; }"),
            Vec::<String>::new()
        );
        assert_eq!(
            errs("enum E { Some(int v) } int g() { E e = Some(1); if e is Some(take v) { print_int(v); } return 0; }"),
            Vec::<String>::new()
        );
        assert_eq!(
            errs("enum E { Some(int v), None } int g() { E e = Some(1); if e is Some(take v) { print_int(v); } switch e { case Some(v): return 1; case None: return 0; } return 0; }"),
            vec!["use of moved value 'e'"]
        );
        ok("enum E { Some(int v) } int g() { E e = Some(1); if e is Some(take v) { return v; } return 0; }");
    }

    #[test]
    fn checks_maybe_moved_across_control_flow() {
        let pre = "struct F { int x; } void drop(inout F f) {} void consume(take F f) {} ";
        assert_eq!(
            errs(&format!(
                "{}int g(bool c) {{ F f = {{ 1 }}; if (c) {{ consume(f); }} return f.x; }}",
                pre
            )),
            vec!["use of moved value 'f'"]
        );
        assert_eq!(
            errs(&format!("{}int g(bool c) {{ F f = {{ 1 }}; if (c) {{ consume(f); }} else {{ f = F {{ 2 }}; }} return f.x; }}", pre)),
            vec!["use of moved value 'f'"]
        );
        ok(&format!("{}int g(bool c) {{ F f = {{ 1 }}; if (c) {{ consume(f); f = F {{ 2 }}; }} else {{ consume(f); f = F {{ 3 }}; }} return f.x; }}", pre));
        ok(&format!(
            "{}int g(bool c) {{ F f = {{ 1 }}; if (c) {{ consume(f); return 0; }} return f.x; }}",
            pre
        ));
        assert_eq!(
            errs(&format!(
                "{}int g(bool c) {{ F f = {{ 1 }}; while (c) {{ consume(f); }} return f.x; }}",
                pre
            )),
            vec!["use of moved value 'f'"]
        );
        ok(&format!(
            "{}int g(bool c) {{ F f = {{ 1 }}; while (c) {{ f = F {{ 2 }}; }} return f.x; }}",
            pre
        ));
        assert_eq!(
            errs(&format!("{}bool pred(take F f) {{ return true; }} int g() {{ F f = {{ 1 }}; while (pred(f)) {{ return 0; }} return f.x; }}", pre)),
            vec!["use of moved value 'f'"]
        );
    }

    #[test]
    fn m2_diagnostics_report_exact_spans() {
        let src = "// αβγ\r\nstruct F {\r\n    int x;\r\n}\r\nvoid drop(inout F f) {}\r\nvoid consume(take F f) {}\r\nint main() {\r\n    F f = { 1 };\r\n    consume(f);\r\n    return f.x;\r\n}\r\n";
        assert_eq!(
            diag_positions(src),
            vec![(10, 12, "use of moved value 'f'".to_string())]
        );
        let src = "void g(inout int a, inout int b) {}\r\nint main() {\r\n    int x = 1;\r\n    g(x, x);\r\n    return 0;\r\n}\r\n";
        assert_eq!(
            diag_positions(src),
            vec![(
                4,
                10,
                "conflicting arguments for place 'x' in call to 'g'".to_string()
            )]
        );
    }

    #[test]
    fn cyclic_types_do_not_recurse_in_copyability() {
        assert_eq!(
            errs("struct A { A a; } A make() { return A { }; } int main() { return 0; }"),
            vec![
                "type 'A' has infinite size",
                "missing field 'a' in struct 'A'"
            ]
        );
        assert_eq!(
            errs(
                "enum List { Cons(int h, List tail), Nil } int f(List l) { List m = l; return 0; }"
            ),
            vec![
                "type 'List' has infinite size",
                "cannot move out of read-only parameter 'l'"
            ]
        );
    }

    #[test]
    fn rejects_later_argument_moving_an_earlier_borrowed_place() {
        assert_eq!(
            errs("struct F { int id; } void drop(inout F f) {} int release(take F f) { return f.id; } void g(F a, int b) { print_int(a.id); } int main() { F f = { 1 }; g(f, release(f)); return 0; }"),
            vec!["use of moved value 'f'"]
        );
        assert_eq!(
            errs("struct F { int id; } void drop(inout F f) {} int release(take F f) { return f.id; } void g(inout F a, int b) {} int main() { F f = { 1 }; g(f, release(f)); return 0; }"),
            vec!["use of moved value 'f'"]
        );
        ok("struct F { int id; } void drop(inout F f) {} void both(take F a, int b) {} int main() { F f = { 1 }; both(f, 2); return 0; }");
    }

    #[test]
    fn rejects_field_assignment_when_rhs_moves_ancestor() {
        assert_eq!(
            errs("struct A { int x; } void drop(inout A a) {} struct B { A a; int tag; } void drop(inout B b) {} A steal(take B b) { return b.a; } int main() { B b = B { A { 1 }, 2 }; b.a = steal(b); return 0; }"),
            vec!["use of moved value 'b'"]
        );
        ok("struct A { int x; } void drop(inout A a) {} struct B { A a; int tag; } void drop(inout B b) {} A make() { return A { 2 }; } int main() { B b = B { A { 1 }, 2 }; b.a = make(); return 0; }");
    }
}
