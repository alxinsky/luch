use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::builtins;
use crate::const_eval;
use crate::diag::Diagnostic;
use crate::span::Span;

pub fn check(program: &Program) -> Result<(), Vec<Diagnostic>> {
    check_with_info(program).map(|_| ())
}

pub fn check_with_info(program: &Program) -> Result<CheckInfo, Vec<Diagnostic>> {
    let mut checker = Checker {
        structs: HashMap::new(),
        enums: HashMap::new(),
        interfaces: HashMap::new(),
        type_order: Vec::new(),
        functions: HashMap::new(),
        drops: HashMap::new(),
        errors: Vec::new(),
        next_var_id: 0,
        next_infer: 0,
        type_env: TypeEnv::default(),
        infer_subst: HashMap::new(),
        fn_ctx: None,
        catch_stack: Vec::new(),
        info: CheckInfo::default(),
    };
    checker.check_program(program);
    if checker.errors.is_empty() {
        Ok(checker.info)
    } else {
        Err(checker.errors)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReturnMode {
    Plain,
    ResultSuccess,
    ResultError,
}

#[derive(Clone, Debug)]
pub struct TryInfo {
    pub operand_ty: Type,
    pub success_ty: Type,
    pub error_ty: Type,
    pub used: bool,
}

#[derive(Clone, Default)]
pub struct CheckInfo {
    pub return_modes: HashMap<(usize, usize), ReturnMode>,
    pub try_infos: HashMap<(usize, usize), TryInfo>,
}

fn span_key(span: Span) -> (usize, usize) {
    (span.start, span.end)
}

#[derive(Clone)]
struct ParamSig {
    ty: Type,
    convention: ParamConvention,
}

#[derive(Clone)]
struct FnSig {
    type_params: Vec<TypeParamDecl>,
    params: Vec<ParamSig>,
    ret: Type,
}

#[derive(Clone)]
struct TypeParamInfo {
    bounds: Vec<String>,
}

#[derive(Clone, Default)]
struct TypeEnv {
    params: HashMap<String, TypeParamInfo>,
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
    type_params: Vec<TypeParamDecl>,
    fields: Vec<FieldDecl>,
}

#[derive(Clone)]
struct EnumInfo {
    name_span: Span,
    type_params: Vec<TypeParamDecl>,
    variants: Vec<VariantDecl>,
}

#[derive(Clone)]
struct InterfaceInfo {
    methods: Vec<InterfaceMethod>,
}

#[derive(Clone, Debug)]
enum SatisfyFailure {
    MissingFunction(String),
    WrongSignature(String),
}

#[derive(Clone)]
struct FnContext {
    name: String,
    ret: Type,
    function: Function,
}

#[derive(Clone)]
struct CatchFrame {
    fallback: Option<Type>,
}

#[derive(Clone)]
struct StmtResult {
    continues: bool,
    catch_states: Vec<MoveState>,
}

impl StmtResult {
    fn continues() -> Self {
        StmtResult {
            continues: true,
            catch_states: Vec::new(),
        }
    }

    fn exits() -> Self {
        StmtResult {
            continues: false,
            catch_states: Vec::new(),
        }
    }
}

#[derive(Clone)]
struct Checker {
    structs: HashMap<String, StructInfo>,
    enums: HashMap<String, EnumInfo>,
    interfaces: HashMap<String, InterfaceInfo>,
    type_order: Vec<String>,
    functions: HashMap<String, FnSig>,
    drops: HashMap<String, ()>,
    errors: Vec<Diagnostic>,
    next_var_id: usize,
    next_infer: u32,
    type_env: TypeEnv,
    infer_subst: HashMap<u32, Type>,
    fn_ctx: Option<FnContext>,
    catch_stack: Vec<CatchFrame>,
    info: CheckInfo,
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
                            type_params: s.type_params.clone(),
                            fields: s.fields.clone(),
                        },
                    );
                }
                TypeDecl::Enum(e) => {
                    self.enums.insert(
                        name.clone(),
                        EnumInfo {
                            name_span,
                            type_params: e.type_params.clone(),
                            variants: e.variants.clone(),
                        },
                    );
                }
            }
        }

        let mut duplicate_interfaces = vec![false; program.interfaces.len()];
        for (i, decl) in program.interfaces.iter().enumerate() {
            if decl.name == "Copyable" {
                self.errors.push(Diagnostic::new(
                    decl.name_span,
                    "interface 'Copyable' is a built-in marker and cannot be declared",
                ));
                duplicate_interfaces[i] = true;
                continue;
            }
            if self.interfaces.contains_key(&decl.name) {
                self.errors.push(Diagnostic::new(
                    decl.name_span,
                    format!("duplicate interface '{}'", decl.name),
                ));
                duplicate_interfaces[i] = true;
                continue;
            }
            self.interfaces.insert(
                decl.name.clone(),
                InterfaceInfo {
                    methods: decl.methods.clone(),
                },
            );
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
                    type_params: f.type_params.clone(),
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
                TypeDecl::Struct(s) => {
                    let saved = std::mem::take(&mut self.type_env);
                    self.type_env = self.build_type_env(&s.type_params);
                    self.validate_struct(s);
                    self.type_env = saved;
                }
                TypeDecl::Enum(e) => {
                    let saved = std::mem::take(&mut self.type_env);
                    self.type_env = self.build_type_env(&e.type_params);
                    self.validate_enum(e);
                    self.type_env = saved;
                }
            }
        }
        for (i, decl) in program.interfaces.iter().enumerate() {
            if duplicate_interfaces[i] {
                continue;
            }
            let saved = std::mem::take(&mut self.type_env);
            self.validate_interface(decl);
            self.type_env = saved;
        }
        self.check_type_cycles();

        for (i, f) in program.functions.iter().enumerate() {
            if skip_functions[i] {
                continue;
            }
            self.check_function(f);
        }
    }

    fn build_type_env(&mut self, params: &[TypeParamDecl]) -> TypeEnv {
        let mut env = TypeEnv::default();
        let mut seen_names = HashSet::new();
        for p in params {
            if !seen_names.insert(p.name.clone()) {
                self.push_error(
                    p.name_span,
                    format!("duplicate type parameter '{}'", p.name),
                );
            }
            let mut bounds = Vec::new();
            let mut seen_bounds = HashSet::new();
            for b in &p.bounds {
                if b.name == "Copyable" {
                    if !seen_bounds.insert(b.name.clone()) {
                        self.push_error(
                            b.span,
                            format!(
                                "duplicate constraint '{}' on type parameter '{}'",
                                b.name, p.name
                            ),
                        );
                    }
                    bounds.push(b.name.clone());
                    continue;
                }
                if !self.interfaces.contains_key(&b.name) {
                    self.push_error(b.span, format!("unknown interface '{}'", b.name));
                    continue;
                }
                if !seen_bounds.insert(b.name.clone()) {
                    self.push_error(
                        b.span,
                        format!(
                            "duplicate constraint '{}' on type parameter '{}'",
                            b.name, p.name
                        ),
                    );
                    continue;
                }
                bounds.push(b.name.clone());
            }
            env.params
                .entry(p.name.clone())
                .or_insert(TypeParamInfo { bounds });
        }
        env
    }

    fn validate_interface(&mut self, decl: &InterfaceDecl) {
        let mut seen_methods = HashSet::new();
        for method in &decl.methods {
            if !seen_methods.insert(method.name.clone()) {
                self.push_error(
                    method.name_span,
                    format!(
                        "duplicate method '{}' in interface '{}'",
                        method.name, decl.name
                    ),
                );
            }
            let mut seen_params = HashSet::new();
            for param in &method.params {
                if !seen_params.insert(param.name.clone()) {
                    self.push_error(
                        param.name_span,
                        format!("duplicate parameter '{}'", param.name),
                    );
                }
                self.check_type_ref_full(&param.ty, param.ty_span, false, true, false);
            }
            self.check_type_ref_full(&method.ret, method.ret_span, true, true, false);
        }
    }

    fn validate_drop_decl(&mut self, f: &Function, i: usize, skip_functions: &mut [bool]) {
        if !f.type_params.is_empty() {
            self.push_error(f.span, "drop cannot be generic");
            skip_functions[i] = true;
            return;
        }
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
            Type::Generic { .. } => {
                self.push_error(
                    param.ty_span,
                    "drop parameter type must be a non-generic struct or enum",
                );
                skip_functions[i] = true;
                None
            }
            _ => {
                self.push_error(
                    param.ty_span,
                    "drop parameter type must be a struct or enum",
                );
                None
            }
        };
        if let Some(name) = type_name {
            let is_generic = self
                .structs
                .get(&name)
                .map(|s| !s.type_params.is_empty())
                .or_else(|| self.enums.get(&name).map(|e| !e.type_params.is_empty()))
                .unwrap_or(false);
            if is_generic {
                self.push_error(
                    param.ty_span,
                    "drop parameter type must be a non-generic struct or enum",
                );
                skip_functions[i] = true;
            } else if self.drops.contains_key(&name) {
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

    fn type_arity(&self, name: &str) -> Option<usize> {
        self.structs
            .get(name)
            .map(|s| s.type_params.len())
            .or_else(|| self.enums.get(name).map(|e| e.type_params.len()))
    }

    fn is_known_type(&self, ty: &Type) -> bool {
        match ty {
            Type::Named(name) => self.type_exists(name) || self.type_env.params.contains_key(name),
            Type::Generic { name, .. } => self.type_exists(name),
            Type::Void => false,
            _ => true,
        }
    }

    fn check_type_ref(&mut self, ty: &Type, span: Span, allow_void: bool) -> bool {
        self.check_type_ref_full(ty, span, allow_void, false, false)
    }

    fn check_type_ref_full(
        &mut self,
        ty: &Type,
        span: Span,
        allow_void: bool,
        allow_self: bool,
        allow_inferred_generic: bool,
    ) -> bool {
        match ty {
            Type::Void => {
                if allow_void {
                    true
                } else {
                    self.push_error(span, "type 'void' is only allowed as a return type");
                    false
                }
            }
            Type::SelfType => {
                if allow_self {
                    true
                } else {
                    self.push_error(span, "'Self' is only allowed inside an interface");
                    false
                }
            }
            Type::Infer(_) => true,
            Type::Named(name) => {
                if self.type_env.params.contains_key(name) {
                    return true;
                }
                if let Some(arity) = self.type_arity(name) {
                    if arity > 0 && !allow_inferred_generic {
                        self.push_error(
                            span,
                            format!(
                                "type '{}' expects {} type argument{}, got 0",
                                name,
                                arity,
                                plural_arguments(arity)
                            ),
                        );
                        false
                    } else {
                        true
                    }
                } else {
                    self.push_error(span, format!("unknown type '{}'", name));
                    false
                }
            }
            Type::Generic { name, args } => {
                if self.type_env.params.contains_key(name) {
                    self.push_error(
                        span,
                        format!("type parameter '{}' cannot take type arguments", name),
                    );
                    return false;
                }
                let Some(arity) = self.type_arity(name) else {
                    self.push_error(span, format!("unknown type '{}'", name));
                    for arg in args {
                        self.check_type_ref_full(arg, span, false, allow_self, false);
                    }
                    return false;
                };
                let mut valid = true;
                if arity == 0 {
                    self.push_error(span, format!("type '{}' takes no type arguments", name));
                    valid = false;
                } else if args.len() != arity {
                    self.push_error(
                        span,
                        format!(
                            "type '{}' expects {} type argument{}, got {}",
                            name,
                            arity,
                            plural_arguments(arity),
                            args.len()
                        ),
                    );
                    valid = false;
                }
                for arg in args {
                    if !self.check_type_ref_full(arg, span, false, allow_self, false) {
                        valid = false;
                    }
                }
                if valid && args.len() == arity && !allow_self {
                    self.validate_type_arg_bounds(name, args, span);
                }
                valid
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
            Type::Void | Type::SelfType | Type::Infer(_) => false,
            Type::Generic { name, args } => self.is_copyable_named(name, args, visiting),
            Type::Named(name) => {
                if let Some(info) = self.type_env.params.get(name) {
                    return info.bounds.iter().any(|b| b == "Copyable");
                }
                self.is_copyable_named(name, &[], visiting)
            }
        }
    }

    fn is_copyable_named(&self, name: &str, args: &[Type], visiting: &mut HashSet<String>) -> bool {
        if self.drops.contains_key(name) {
            return false;
        }
        let key = if args.is_empty() {
            name.to_string()
        } else {
            format!(
                "{}",
                Type::Generic {
                    name: name.to_string(),
                    args: args.to_vec(),
                }
            )
        };
        if !visiting.insert(key.clone()) {
            return false;
        }
        let result = if let Some(s) = self.structs.get(name) {
            if s.type_params.len() != args.len() {
                false
            } else {
                let map: HashMap<String, Type> = s
                    .type_params
                    .iter()
                    .zip(args.iter())
                    .map(|(p, a)| (p.name.clone(), a.clone()))
                    .collect();
                s.fields
                    .iter()
                    .all(|f| self.is_copyable_inner(&subst_type(&f.ty, &map), visiting))
            }
        } else if let Some(e) = self.enums.get(name) {
            if e.type_params.len() != args.len() {
                false
            } else {
                let map: HashMap<String, Type> = e
                    .type_params
                    .iter()
                    .zip(args.iter())
                    .map(|(p, a)| (p.name.clone(), a.clone()))
                    .collect();
                e.variants.iter().all(|v| {
                    v.fields
                        .iter()
                        .all(|f| self.is_copyable_inner(&subst_type(&f.ty, &map), visiting))
                })
            }
        } else {
            false
        };
        visiting.remove(&key);
        result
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

    fn layout_relevant_params(&self) -> HashMap<String, HashSet<String>> {
        let mut relevant: HashMap<String, HashSet<String>> = HashMap::new();
        for name in &self.type_order {
            relevant.insert(name.clone(), HashSet::new());
        }
        loop {
            let mut changed = false;
            for name in self.type_order.clone() {
                let params: HashSet<String> = if let Some(s) = self.structs.get(&name) {
                    s.type_params.iter().map(|p| p.name.clone()).collect()
                } else if let Some(e) = self.enums.get(&name) {
                    e.type_params.iter().map(|p| p.name.clone()).collect()
                } else {
                    continue;
                };
                if params.is_empty() {
                    continue;
                }
                let mut used = HashSet::new();
                if let Some(s) = self.structs.get(&name) {
                    for field in &s.fields {
                        self.collect_param_usage(&field.ty, &params, &relevant, &mut used);
                    }
                } else if let Some(e) = self.enums.get(&name) {
                    for variant in &e.variants {
                        for field in &variant.fields {
                            self.collect_param_usage(&field.ty, &params, &relevant, &mut used);
                        }
                    }
                }
                let set = relevant.get_mut(&name).unwrap();
                for p in used {
                    if set.insert(p) {
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        relevant
    }

    fn collect_param_usage(
        &self,
        ty: &Type,
        current_params: &HashSet<String>,
        relevant: &HashMap<String, HashSet<String>>,
        out: &mut HashSet<String>,
    ) {
        match ty {
            Type::Named(name) => {
                if current_params.contains(name) {
                    out.insert(name.clone());
                }
            }
            Type::Generic { name, args } => {
                let target_params = self
                    .structs
                    .get(name)
                    .map(|s| s.type_params.clone())
                    .or_else(|| self.enums.get(name).map(|e| e.type_params.clone()));
                if let Some(target_params) = target_params {
                    let target_relevant = relevant.get(name);
                    for (p, arg) in target_params.iter().zip(args.iter()) {
                        if target_relevant.is_some_and(|set| set.contains(&p.name)) {
                            self.collect_param_usage(arg, current_params, relevant, out);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn direct_deps(&self, name: &str) -> Vec<String> {
        let mut deps = Vec::new();
        let mut skip = HashSet::new();
        let relevant = self.layout_relevant_params();
        if let Some(s) = self.structs.get(name) {
            for p in &s.type_params {
                skip.insert(p.name.clone());
            }
            for field in &s.fields {
                self.collect_type_deps(&field.ty, &skip, &relevant, &mut deps);
            }
        } else if let Some(e) = self.enums.get(name) {
            for p in &e.type_params {
                skip.insert(p.name.clone());
            }
            for variant in &e.variants {
                for field in &variant.fields {
                    self.collect_type_deps(&field.ty, &skip, &relevant, &mut deps);
                }
            }
        }
        deps
    }

    fn collect_type_deps(
        &self,
        ty: &Type,
        skip: &HashSet<String>,
        relevant: &HashMap<String, HashSet<String>>,
        deps: &mut Vec<String>,
    ) {
        match ty {
            Type::Named(target) => {
                if !skip.contains(target) && self.type_exists(target) {
                    deps.push(target.clone());
                }
            }
            Type::Generic { name, args } => {
                if !skip.contains(name) && self.type_exists(name) {
                    deps.push(name.clone());
                }
                let target_params = self
                    .structs
                    .get(name)
                    .map(|s| s.type_params.clone())
                    .or_else(|| self.enums.get(name).map(|e| e.type_params.clone()));
                if let Some(target_params) = target_params {
                    let target_relevant = relevant.get(name);
                    for (p, arg) in target_params.iter().zip(args.iter()) {
                        if target_relevant.is_some_and(|set| set.contains(&p.name)) {
                            self.collect_type_deps(arg, skip, relevant, deps);
                        }
                    }
                }
            }
            _ => {}
        }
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
        let saved_env = std::mem::take(&mut self.type_env);
        let saved_infer = std::mem::take(&mut self.infer_subst);
        let saved_fn = self.fn_ctx.replace(FnContext {
            name: f.name.clone(),
            ret: f.ret.clone(),
            function: f.clone(),
        });
        let saved_catch = std::mem::take(&mut self.catch_stack);
        self.type_env = self.build_type_env(&f.type_params);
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
        if types_valid {
            let mut state = MoveState::default();
            let flow = self.check_stmts(&f.body.stmts, &mut scopes, f, &mut state);
            if f.ret != Type::Void && flow.continues {
                self.push_error(f.span, format!("missing return in function '{}'", f.name));
            }
        }
        self.fn_ctx = saved_fn;
        self.catch_stack = saved_catch;
        self.type_env = saved_env;
        self.infer_subst = saved_infer;
    }

    fn new_var_id(&mut self) -> usize {
        let id = self.next_var_id;
        self.next_var_id += 1;
        id
    }

    fn fresh_infer(&mut self) -> Type {
        let id = self.next_infer;
        self.next_infer += 1;
        Type::Infer(id)
    }

    fn resolve_infer(&self, ty: &Type) -> Type {
        resolve_infer_with(ty, &self.infer_subst)
    }

    fn has_infer(&self, ty: &Type) -> bool {
        has_infer_type(ty)
    }

    fn unify_types(&mut self, template: &Type, actual: &Type) -> bool {
        unify_types_with(template, actual, &mut self.infer_subst)
    }

    fn satisfies_interface_silent(
        &mut self,
        ty: &Type,
        interface: &str,
        depth: usize,
    ) -> Result<(), SatisfyFailure> {
        let Some(info) = self.interfaces.get(interface).cloned() else {
            return Err(SatisfyFailure::MissingFunction(interface.to_string()));
        };
        let first_method = info
            .methods
            .first()
            .map(|m| m.name.clone())
            .unwrap_or_else(|| interface.to_string());
        if depth > 32 {
            return Err(SatisfyFailure::WrongSignature(first_method));
        }
        if let Type::Named(name) = ty {
            if let Some(param) = self.type_env.params.get(name) {
                if param.bounds.iter().any(|b| b == interface) {
                    return Ok(());
                }
                return Err(SatisfyFailure::MissingFunction(first_method));
            }
        }
        let builtin_ok = match (ty, interface) {
            (Type::Int | Type::Bool | Type::String, "Equatable") => true,
            (Type::Int, "Ordered") => true,
            (Type::Int, "Add" | "Sub" | "Mul" | "Div" | "Rem") => true,
            _ => false,
        };
        if builtin_ok {
            return Ok(());
        }
        if matches!(ty, Type::Int | Type::Bool | Type::String) {
            return Err(SatisfyFailure::MissingFunction(first_method));
        }
        for method in &info.methods {
            let Some(cand) = self.functions.get(&method.name).cloned() else {
                return Err(SatisfyFailure::MissingFunction(method.name.clone()));
            };
            if cand.params.len() != method.params.len() {
                return Err(SatisfyFailure::WrongSignature(method.name.clone()));
            }
            let conventions_match = cand
                .params
                .iter()
                .zip(method.params.iter())
                .all(|(c, m)| c.convention == m.convention);
            if !conventions_match {
                return Err(SatisfyFailure::WrongSignature(method.name.clone()));
            }
            let expected_params: Vec<Type> = method
                .params
                .iter()
                .map(|p| subst_self(&p.ty, ty))
                .collect();
            let expected_ret = subst_self(&method.ret, ty);
            if cand.type_params.is_empty() {
                let params_match = cand
                    .params
                    .iter()
                    .zip(expected_params.iter())
                    .all(|(p, e)| p.ty == *e);
                if !params_match || cand.ret != expected_ret {
                    return Err(SatisfyFailure::WrongSignature(method.name.clone()));
                }
            } else {
                let mut subst = HashMap::new();
                let mut map = HashMap::new();
                for p in &cand.type_params {
                    let inf = self.fresh_infer();
                    if let Type::Infer(id) = inf {
                        subst.insert(id, inf.clone());
                    }
                    map.insert(p.name.clone(), inf);
                }
                let inst_params: Vec<Type> = cand
                    .params
                    .iter()
                    .map(|p| subst_type(&p.ty, &map))
                    .collect();
                let inst_ret = subst_type(&cand.ret, &map);
                let mut matched = inst_params.len() == expected_params.len();
                if matched {
                    for (p, e) in inst_params.iter().zip(expected_params.iter()) {
                        if !unify_types_with(p, e, &mut subst) {
                            matched = false;
                            break;
                        }
                    }
                }
                if matched && !unify_types_with(&inst_ret, &expected_ret, &mut subst) {
                    matched = false;
                }
                if !matched {
                    return Err(SatisfyFailure::WrongSignature(method.name.clone()));
                }
                let resolved_args: Vec<Type> = cand
                    .type_params
                    .iter()
                    .map(|p| {
                        let tmpl = map.get(&p.name).cloned().unwrap_or(Type::Void);
                        resolve_infer_with(&tmpl, &subst)
                    })
                    .collect();
                if resolved_args.iter().any(has_infer_type) {
                    return Err(SatisfyFailure::WrongSignature(method.name.clone()));
                }
                if !self.satisfies_bounds_silent(&cand.type_params, &resolved_args, depth + 1) {
                    return Err(SatisfyFailure::WrongSignature(method.name.clone()));
                }
            }
        }
        Ok(())
    }

    fn satisfies_bounds_silent(
        &mut self,
        params: &[TypeParamDecl],
        args: &[Type],
        depth: usize,
    ) -> bool {
        if params.len() != args.len() {
            return false;
        }
        for (p, arg) in params.iter().zip(args.iter()) {
            for bound in &p.bounds {
                if bound.name == "Copyable" {
                    if !self.is_copyable(arg) {
                        return false;
                    }
                } else if self
                    .satisfies_interface_silent(arg, &bound.name, depth + 1)
                    .is_err()
                {
                    return false;
                }
            }
        }
        true
    }

    fn satisfy_failure_message(
        &self,
        ty: &Type,
        interface: &str,
        failure: &SatisfyFailure,
    ) -> String {
        match failure {
            SatisfyFailure::MissingFunction(method) => format!(
                "type '{}' does not satisfy interface '{}': no matching function '{}'",
                ty, interface, method
            ),
            SatisfyFailure::WrongSignature(method) => format!(
                "type '{}' does not satisfy interface '{}': function '{}' has the wrong signature",
                ty, interface, method
            ),
        }
    }

    fn check_operator_interface(&mut self, op: BinaryOp, lt: &Type, rt: &Type, span: Span) -> bool {
        let Some((interface, _method)) = operator_interface(op) else {
            return false;
        };
        if let Type::Named(name) = lt {
            if let Some(info) = self.type_env.params.get(name) {
                if info.bounds.iter().any(|b| b == interface) {
                    return true;
                }
                self.push_error(
                    span,
                    format!(
                        "operator '{}' on {} requires '{}: {}'",
                        binary_symbol(op),
                        lt,
                        lt,
                        interface
                    ),
                );
                return false;
            }
        }
        match self.satisfies_interface_silent(lt, interface, 0) {
            Ok(()) => true,
            Err(SatisfyFailure::MissingFunction(_)) => {
                self.push_error(
                    span,
                    format!("cannot apply '{}' to {} and {}", binary_symbol(op), lt, rt),
                );
                false
            }
            Err(failure @ SatisfyFailure::WrongSignature(_)) => {
                let message = self.satisfy_failure_message(lt, interface, &failure);
                self.push_error(
                    span,
                    format!(
                        "cannot apply '{}' to {} and {}: {}",
                        binary_symbol(op),
                        lt,
                        rt,
                        message
                    ),
                );
                false
            }
        }
    }

    fn validate_nested_type_bounds(&mut self, ty: &Type, span: Span) {
        if let Type::Generic { name, args } = ty {
            if !args.iter().any(|a| self.has_infer(a)) {
                for arg in args {
                    self.validate_nested_type_bounds(arg, span);
                }
                self.validate_type_arg_bounds(name, args, span);
            }
        }
    }

    fn validate_type_arg_bounds(&mut self, decl_name: &str, args: &[Type], span: Span) {
        let params = self
            .structs
            .get(decl_name)
            .map(|s| s.type_params.clone())
            .or_else(|| self.enums.get(decl_name).map(|e| e.type_params.clone()));
        let Some(params) = params else {
            return;
        };
        if params.len() != args.len() {
            return;
        }
        for (p, arg) in params.iter().zip(args.iter()) {
            for bound in &p.bounds {
                if bound.name == "Copyable" {
                    if !self.is_copyable(arg) {
                        self.push_error(
                            span,
                            format!("type '{}' does not satisfy constraint 'Copyable'", arg),
                        );
                    }
                } else if let Err(failure) = self.satisfies_interface_silent(arg, &bound.name, 0) {
                    let message = self.satisfy_failure_message(arg, &bound.name, &failure);
                    self.push_error(span, message);
                }
            }
        }
    }

    fn constrained_method_sig(
        &mut self,
        receiver_ty: &Type,
        method: &str,
        span: Span,
    ) -> Option<FnSig> {
        let Type::Named(param_name) = receiver_ty else {
            return None;
        };
        let info = self.type_env.params.get(param_name)?.clone();
        let self_ty = Type::Named(param_name.clone());
        let mut found = Vec::new();
        for bound in &info.bounds {
            if bound == "Copyable" {
                continue;
            }
            if let Some(interface) = self.interfaces.get(bound) {
                if let Some(m) = interface.methods.iter().find(|m| m.name == method) {
                    let params: Vec<ParamSig> = m
                        .params
                        .iter()
                        .map(|p| ParamSig {
                            ty: subst_self(&p.ty, &self_ty),
                            convention: p.convention,
                        })
                        .collect();
                    let ret = subst_self(&m.ret, &self_ty);
                    found.push((
                        bound.clone(),
                        FnSig {
                            type_params: Vec::new(),
                            params,
                            ret,
                        },
                    ));
                }
            }
        }
        if found.is_empty() {
            return None;
        }
        let first = &found[0].1;
        for (_, other) in found.iter().skip(1) {
            let same = other.ret == first.ret
                && other.params.len() == first.params.len()
                && other
                    .params
                    .iter()
                    .zip(first.params.iter())
                    .all(|(a, b)| a.ty == b.ty && a.convention == b.convention);
            if !same {
                self.push_error(
                    span,
                    format!(
                        "ambiguous interface method '{}' on type parameter '{}'",
                        method, param_name
                    ),
                );
                break;
            }
        }
        Some(first.clone())
    }

    fn subst_map_for(&self, params: &[TypeParamDecl], args: &[Type]) -> HashMap<String, Type> {
        params
            .iter()
            .zip(args.iter())
            .map(|(p, a)| (p.name.clone(), a.clone()))
            .collect()
    }

    fn struct_parts(&self, ty: &Type) -> Option<(String, Vec<Type>, StructInfo)> {
        match ty {
            Type::Named(name) => self
                .structs
                .get(name)
                .map(|s| (name.clone(), Vec::new(), s.clone())),
            Type::Generic { name, args } => self
                .structs
                .get(name)
                .map(|s| (name.clone(), args.clone(), s.clone())),
            _ => None,
        }
    }

    fn enum_parts(&self, ty: &Type) -> Option<(String, Vec<Type>, EnumInfo)> {
        match ty {
            Type::Named(name) => self
                .enums
                .get(name)
                .map(|e| (name.clone(), Vec::new(), e.clone())),
            Type::Generic { name, args } => self
                .enums
                .get(name)
                .map(|e| (name.clone(), args.clone(), e.clone())),
            _ => None,
        }
    }

    fn substituted_fields(&self, info: &StructInfo, args: &[Type]) -> Option<Vec<FieldDecl>> {
        if info.type_params.len() != args.len() {
            return None;
        }
        let map = self.subst_map_for(&info.type_params, args);
        Some(
            info.fields
                .iter()
                .map(|f| {
                    let mut nf = f.clone();
                    nf.ty = subst_type(&f.ty, &map);
                    nf
                })
                .collect(),
        )
    }

    fn check_stmts(
        &mut self,
        stmts: &[Stmt],
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        f: &Function,
        state: &mut MoveState,
    ) -> StmtResult {
        let mut result = StmtResult::continues();
        for stmt in stmts {
            if result.continues {
                let next = self.check_stmt(stmt, scopes, f, state);
                result.catch_states.extend(next.catch_states);
                result.continues = next.continues;
            } else {
                let mut dummy = state.clone();
                let _ = self.check_stmt(stmt, scopes, f, &mut dummy);
            }
        }
        result
    }

    fn check_block(
        &mut self,
        block: &Block,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        f: &Function,
        state: &mut MoveState,
    ) -> StmtResult {
        scopes.push(HashMap::new());
        let result = self.check_stmts(&block.stmts, scopes, f, state);
        scopes.pop();
        result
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
    ) -> StmtResult {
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
                let mut inferred_type = ty.clone();
                let mut placeholder: Option<(String, Vec<TypeParamDecl>, Vec<Type>)> = None;
                let mut valid = true;
                if let Type::Named(generic_name) = ty {
                    if let Some(arity) = self.type_arity(generic_name) {
                        if arity > 0 {
                            let params = self
                                .structs
                                .get(generic_name)
                                .map(|s| s.type_params.clone())
                                .or_else(|| {
                                    self.enums.get(generic_name).map(|e| e.type_params.clone())
                                })
                                .unwrap_or_default();
                            let args: Vec<Type> =
                                params.iter().map(|_| self.fresh_infer()).collect();
                            inferred_type = Type::Generic {
                                name: generic_name.clone(),
                                args: args.clone(),
                            };
                            placeholder = Some((generic_name.clone(), params, args));
                        } else {
                            valid = self.check_type_ref(ty, *ty_span, false);
                        }
                    } else {
                        valid = self.check_type_ref(ty, *ty_span, false);
                    }
                } else {
                    valid = self.check_type_ref(ty, *ty_span, false);
                }
                if valid {
                    let init_ty = if let Some((name, params, args)) = &placeholder {
                        let template = inferred_type.clone();
                        let actual = self.consume_owned_template(init, &template, scopes, state);
                        let resolved_args: Vec<Type> =
                            args.iter().map(|a| self.resolve_infer(a)).collect();
                        let unresolved = resolved_args.iter().any(|a| self.has_infer(a));
                        if unresolved {
                            if let Some(param) = self.unresolved_param_name(params, &resolved_args)
                            {
                                self.push_error(
                                    *ty_span,
                                    format!(
                                        "cannot infer type parameter '{}' for type '{}'",
                                        param, name
                                    ),
                                );
                            }
                        }
                        inferred_type = make_type(name, resolved_args);
                        if !unresolved {
                            self.validate_nested_type_bounds(&inferred_type, *ty_span);
                        }
                        actual
                    } else {
                        self.consume_owned(init, Some(ty), scopes, state)
                    };
                    if let Some(t) = init_ty {
                        if t != inferred_type {
                            self.push_error(
                                *span,
                                format!("cannot initialize {} with {}", inferred_type, t),
                            );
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
                            ty: inferred_type,
                            kind,
                            id,
                        },
                    );
                }
                StmtResult::continues()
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
                StmtResult::continues()
            }
            Stmt::Fail { span, value } => {
                let Some(ctx) = self.fn_ctx.clone() else {
                    let _ = self.check_expr(value, None, scopes, state);
                    return StmtResult::exits();
                };
                let Some((_success, error_ty)) = result_parts(&ctx.ret) else {
                    let _ = self.check_expr(value, None, scopes, state);
                    self.push_error(*span, "fail is only allowed in a function returning Result");
                    return StmtResult::exits();
                };
                let error_ty = self.resolve_infer(&error_ty);
                if let Some(t) = self.consume_owned(value, Some(&error_ty), scopes, state) {
                    if t != error_ty {
                        self.push_error(
                            *span,
                            format!(
                                "fail expression must have error type {}, found {}",
                                error_ty, t
                            ),
                        );
                    }
                }
                StmtResult::exits()
            }
            Stmt::Return { value, span } => {
                if let Some(frame) = self.catch_stack.last().cloned() {
                    match value {
                        Some(expr) => match frame.fallback {
                            Some(fallback) => {
                                let expected = self.resolve_infer(&fallback);
                                let actual = if self.has_infer(&expected) {
                                    self.consume_owned_template(expr, &expected, scopes, state)
                                } else {
                                    self.consume_owned(expr, Some(&expected), scopes, state)
                                };
                                let expected_now = self.resolve_infer(&expected);
                                if let Some(t) = actual {
                                    if t != expected_now {
                                        self.push_error(
                                            *span,
                                            format!(
                                                "catch fallback must return {}, found {}",
                                                expected_now, t
                                            ),
                                        );
                                    }
                                }
                            }
                            None => {
                                let _ = self.check_expr(expr, None, scopes, state);
                                self.push_error(
                                    *span,
                                    "catch fallback cannot return a value when try/catch result is unused",
                                );
                            }
                        },
                        None => {
                            if let Some(fallback) = frame.fallback {
                                let expected = self.resolve_infer(&fallback);
                                self.push_error(
                                    *span,
                                    format!(
                                        "catch fallback must return a value of type {}",
                                        expected
                                    ),
                                );
                            }
                        }
                    }
                    let catches = vec![state.clone()];
                    return StmtResult {
                        continues: false,
                        catch_states: catches,
                    };
                }
                match value {
                    Some(expr) => {
                        if f.ret == Type::Void {
                            if let Some(t) = self.check_expr(expr, None, scopes, state) {
                                self.push_error(
                                    *span,
                                    format!("function '{}' returns void, found {}", f.name, t),
                                );
                            }
                        } else if let Some((t, e)) = result_parts(&f.ret) {
                            self.check_bare_result_return(
                                expr, *span, &f.ret, &t, &e, scopes, state,
                            );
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
                StmtResult::exits()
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
                let body_result = self.check_block(body, scopes, f, &mut body_state);
                let continuing_body = if body_result.continues {
                    Some(&body_state)
                } else {
                    None
                };
                *state = if let Some(body_state) = continuing_body {
                    union_states(&cond_state, body_state)
                } else {
                    cond_state
                };
                StmtResult {
                    continues: true,
                    catch_states: body_result.catch_states,
                }
            }
            Stmt::Switch {
                scrutinee,
                arms,
                span,
            } => self.check_switch(scrutinee, arms, *span, scopes, f, state),
            Stmt::Block(block) => self.check_block(block, scopes, f, state),
            Stmt::Expr(expr) => {
                if matches!(expr, Expr::Try { .. }) {
                    let _ = self.check_try_expr(expr, None, false, scopes, state);
                } else if !matches!(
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
                StmtResult::continues()
            }
        }
    }

    fn resolve_field_path(&mut self, root_ty: &Type, fields: &[FieldStep]) -> Option<Type> {
        let mut current = root_ty.clone();
        for step in fields {
            if let Some((name, args, info)) = self.struct_parts(&current) {
                let next = self.substituted_fields(&info, &args).and_then(|fields| {
                    fields
                        .iter()
                        .find(|f| f.name == step.name)
                        .map(|f| f.ty.clone())
                });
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
            } else {
                self.push_error(
                    step.span,
                    format!("cannot access field '{}' on {}", step.name, current),
                );
                return None;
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
    ) -> StmtResult {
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
                let then_result = self.check_block(&ifstmt.then_block, scopes, f, &mut then_state);
                let mut else_state = pre_state.clone();
                let else_result = self.check_else(&ifstmt.else_branch, scopes, f, &mut else_state);
                self.join_if(
                    state,
                    pre_state,
                    then_state,
                    then_result,
                    else_state,
                    else_result,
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
                let then_result =
                    self.check_stmts(&ifstmt.then_block.stmts, scopes, f, &mut then_state);
                scopes.pop();
                let mut else_state = pre_state.clone();
                let else_result = self.check_else(&ifstmt.else_branch, scopes, f, &mut else_state);
                self.join_if(
                    state,
                    pre_state,
                    then_state,
                    then_result,
                    else_state,
                    else_result,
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
    ) -> StmtResult {
        match else_branch {
            Some(ElseBranch::Else(block)) => self.check_block(block, scopes, f, state),
            Some(ElseBranch::ElseIf(inner)) => self.check_if(inner, scopes, f, state),
            None => StmtResult::continues(),
        }
    }

    fn join_if(
        &mut self,
        state: &mut MoveState,
        pre_state: MoveState,
        then_state: MoveState,
        then_result: StmtResult,
        else_state: MoveState,
        else_result: StmtResult,
    ) -> StmtResult {
        let continues = then_result.continues || else_result.continues;
        *state = match (then_result.continues, else_result.continues) {
            (true, true) => union_states(&then_state, &else_state),
            (true, false) => then_state,
            (false, true) => else_state,
            (false, false) => pre_state,
        };
        let mut catch_states = then_result.catch_states;
        catch_states.extend(else_result.catch_states);
        StmtResult {
            continues,
            catch_states,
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
    ) -> StmtResult {
        let scrutinee_ty = self.check_expr(scrutinee, None, scopes, state);
        let scrutinee_place = self
            .place_of_expr(scrutinee, None, scopes)
            .map(|(p, i)| (p, i.kind));
        let is_void = matches!(scrutinee_ty, Some(Type::Void));
        if is_void {
            self.push_error(span, "cannot switch on void");
        }
        let enum_scrutinee = scrutinee_ty
            .as_ref()
            .and_then(|ty| self.enum_parts(ty))
            .map(|(name, args, _)| (name, args));
        let enum_info = enum_scrutinee
            .as_ref()
            .and_then(|(name, _)| self.enums.get(name).cloned());
        let mut seen_default = false;
        let mut covered: HashSet<String> = HashSet::new();
        let mut all_arms_exit = true;
        let pre_state = state.clone();
        let mut continuing: Vec<MoveState> = Vec::new();
        let mut catch_states: Vec<MoveState> = Vec::new();

        for arm in arms {
            let mut arm_state = pre_state.clone();
            let arm_result;
            if arm.is_default {
                if seen_default {
                    self.push_error(arm.span, "duplicate default case");
                }
                seen_default = true;
                scopes.push(HashMap::new());
                arm_result = self.check_stmts(&arm.body, scopes, f, &mut arm_state);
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
                arm_result = self.check_stmts(&arm.body, scopes, f, &mut arm_state);
                scopes.pop();
            }
            all_arms_exit &= !arm_result.continues;
            catch_states.extend(arm_result.catch_states);
            if arm_result.continues {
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

        if exhaustive && all_arms_exit {
            *state = pre_state;
            return StmtResult {
                continues: false,
                catch_states,
            };
        }
        if continuing.is_empty() {
            *state = pre_state;
        } else {
            let mut merged = MoveState::default();
            for s in &continuing {
                merged.moved.extend(s.moved.iter().cloned());
            }
            *state = merged;
        }
        StmtResult {
            continues: true,
            catch_states,
        }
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
        let enum_scrutinee = if let Some((name, args, info)) = self.enum_parts(scrutinee_ty) {
            Some((name, args, info))
        } else {
            None
        };
        match &pattern.kind {
            PatternKind::Literal(literal) => {
                let lit_ty = match literal {
                    Literal::Int(_) => Type::Int,
                    Literal::Bool(_) => Type::Bool,
                    Literal::Str(_) => Type::String,
                };
                if let Some((enum_name, _, _)) = &enum_scrutinee {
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
                if let Some((enum_name, _, info)) = &enum_scrutinee {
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
                let Some((scrutinee_enum, scrutinee_args, info)) = enum_scrutinee else {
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
                let map = self.subst_map_for(&info.type_params, &scrutinee_args);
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
                            let field_ty = subst_type(&field.ty, &map);
                            let kind = if binding.is_take || self.is_copyable(&field_ty) {
                                VarKind::Mutable
                            } else {
                                VarKind::ReadOnlyBinding
                            };
                            let id = self.new_var_id();
                            scopes.last_mut().unwrap().insert(
                                binding.name.clone(),
                                VarInfo {
                                    ty: field_ty,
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
        let (_, args, info) = self.struct_parts(ty)?;
        let fields = self.substituted_fields(&info, &args)?;
        fields.into_iter().find(|f| f.name == field).map(|f| f.ty)
    }

    fn place_of_expr(
        &self,
        expr: &Expr,
        expected: Option<&Type>,
        scopes: &[HashMap<String, VarInfo>],
    ) -> Option<(PlaceKey, VarInfo)> {
        match expr {
            Expr::Ident(name, _) => {
                if let Some(exp) = expected {
                    if let Some((_, _, info)) = self.enum_parts(exp) {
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

    fn has_unconstrained_param(&self, ty: &Type) -> bool {
        match ty {
            Type::Named(name) => self
                .type_env
                .params
                .get(name)
                .is_some_and(|info| !info.bounds.iter().any(|b| b == "Copyable")),
            Type::Generic { name, args } => {
                if let Some(info) = self.type_env.params.get(name) {
                    if !info.bounds.iter().any(|b| b == "Copyable") {
                        return true;
                    }
                }
                args.iter().any(|a| self.has_unconstrained_param(a))
            }
            _ => false,
        }
    }

    fn consume_place_if_needed(
        &mut self,
        expr: &Expr,
        expected: &Type,
        scopes: &[HashMap<String, VarInfo>],
        state: &mut MoveState,
    ) {
        if self.is_copyable(expected) {
            return;
        }
        if let Some((place, info)) = self.place_of_expr(expr, Some(expected), scopes) {
            let movable = matches!(info.kind, VarKind::Mutable | VarKind::TakeParam);
            if !movable && self.has_unconstrained_param(expected) {
                self.push_error(
                    expr_span(expr),
                    format!(
                        "cannot copy value of type '{}' without 'Copyable' constraint",
                        expected
                    ),
                );
            } else {
                self.move_place(&place, info.kind, expr_span(expr), state);
            }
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
            self.consume_place_if_needed(expr, expected_ty, scopes, state);
        }
        Some(ty)
    }

    fn consume_owned_template(
        &mut self,
        expr: &Expr,
        expected: &Type,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        state: &mut MoveState,
    ) -> Option<Type> {
        let resolved = self.resolve_infer(expected);
        let ty = self.check_expr(expr, Some(&resolved), scopes, state)?;
        if self.has_infer(&resolved) {
            let _ = self.unify_types(&resolved, &ty);
            let actual_expected = self.resolve_infer(&resolved);
            self.consume_place_if_needed(expr, &actual_expected, scopes, state);
        } else {
            self.consume_place_if_needed(expr, &resolved, scopes, state);
        }
        Some(ty)
    }

    fn unresolved_param_name(&self, params: &[TypeParamDecl], args: &[Type]) -> Option<String> {
        params
            .iter()
            .zip(args.iter())
            .find(|(_, arg)| self.has_infer(&self.resolve_infer(arg)))
            .map(|(p, _)| p.name.clone())
    }

    fn probe_return_candidate(
        &mut self,
        expr: &Expr,
        expected: &Type,
        scopes: &[HashMap<String, VarInfo>],
        state: &MoveState,
    ) -> Option<Type> {
        let mut probe = self.clone();
        let mut probe_scopes = scopes.to_vec();
        let mut probe_state = state.clone();
        let baseline = probe.errors.len();
        let typed = probe.check_expr(expr, Some(expected), &mut probe_scopes, &mut probe_state);
        if probe.errors.len() != baseline {
            return None;
        }
        let actual = typed.map(|t| probe.resolve_infer(&t))?;
        let expected_resolved = probe.resolve_infer(expected);
        if actual == expected_resolved {
            Some(actual)
        } else {
            None
        }
    }

    fn fallback_return_expected(
        &self,
        expr: &Expr,
        success_ty: &Type,
        error_ty: &Type,
        result_ty: &Type,
    ) -> Option<Type> {
        if is_result_constructor_expr(expr) {
            return Some(result_ty.clone());
        }
        if let Some(name) = expr_variant_head(expr) {
            for candidate in [success_ty, error_ty, result_ty] {
                if let Some((_, _, info)) = self.enum_parts(candidate) {
                    if info.variants.iter().any(|v| v.name == name) {
                        return Some(candidate.clone());
                    }
                }
            }
        }
        if let Expr::StructLiteral {
            type_name: None, ..
        } = expr
        {
            for candidate in [success_ty, error_ty, result_ty] {
                if self.struct_parts(candidate).is_some() {
                    return Some(candidate.clone());
                }
            }
        }
        None
    }

    fn check_bare_result_return(
        &mut self,
        expr: &Expr,
        span: Span,
        ret: &Type,
        success_ty: &Type,
        error_ty: &Type,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        state: &mut MoveState,
    ) {
        let key = span_key(span);
        let result_ty = self.resolve_infer(ret);
        let success_ty = self.resolve_infer(success_ty);
        let error_ty = self.resolve_infer(error_ty);
        if is_result_constructor_expr(expr) {
            let baseline = self.errors.len();
            let actual = self.consume_owned(expr, Some(&result_ty), scopes, state);
            if self.errors.len() == baseline {
                if let Some(actual) = actual {
                    if actual != result_ty {
                        let fname = self
                            .fn_ctx
                            .as_ref()
                            .map(|c| c.name.clone())
                            .unwrap_or_default();
                        self.push_error(
                            span,
                            format!(
                                "function '{}' returns {}, found {}",
                                fname, result_ty, actual
                            ),
                        );
                    }
                }
            }
            self.info.return_modes.insert(key, ReturnMode::Plain);
            return;
        }
        if self
            .probe_return_candidate(expr, &result_ty, scopes, state)
            .is_some()
        {
            let _ = self.consume_owned(expr, Some(&result_ty), scopes, state);
            self.info.return_modes.insert(key, ReturnMode::Plain);
            return;
        }
        let success_match = self.probe_return_candidate(expr, &success_ty, scopes, state);
        let error_match = self.probe_return_candidate(expr, &error_ty, scopes, state);
        if success_match.is_some() && error_match.is_some() {
            let _ = self.consume_owned(expr, Some(&success_ty), scopes, state);
            self.push_error(
                span,
                format!(
                    "ambiguous return value: expression could be success type '{}' or error type '{}'; use 'Ok(...)' or 'Error(...)'",
                    success_ty, error_ty
                ),
            );
            self.info.return_modes.insert(key, ReturnMode::Plain);
        } else if success_match.is_some() {
            let _ = self.consume_owned(expr, Some(&success_ty), scopes, state);
            self.info
                .return_modes
                .insert(key, ReturnMode::ResultSuccess);
        } else if error_match.is_some() {
            let _ = self.consume_owned(expr, Some(&error_ty), scopes, state);
            self.info.return_modes.insert(key, ReturnMode::ResultError);
        } else {
            let baseline = self.errors.len();
            let expected = self.fallback_return_expected(expr, &success_ty, &error_ty, &result_ty);
            let actual = match &expected {
                Some(expected) => self.consume_owned(expr, Some(expected), scopes, state),
                None => self.check_expr(expr, None, scopes, state),
            };
            if self.errors.len() == baseline {
                if let Some(actual) = actual {
                    self.push_error(
                        span,
                        format!(
                            "return expression must have success type '{}' or error type '{}', found '{}'",
                            success_ty, error_ty, actual
                        ),
                    );
                }
            }
            self.info.return_modes.insert(key, ReturnMode::Plain);
        }
    }

    fn check_try_expr(
        &mut self,
        expr: &Expr,
        expected: Option<&Type>,
        used: bool,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        state: &mut MoveState,
    ) -> Option<Type> {
        let Expr::Try {
            expr: operand,
            catch,
            span,
        } = expr
        else {
            return None;
        };
        let t_hint = if used {
            expected
                .map(|t| self.resolve_infer(t))
                .unwrap_or_else(|| self.fresh_infer())
        } else {
            self.fresh_infer()
        };
        let e_hint = self.fresh_infer();
        let operand_expected = Type::Generic {
            name: "Result".into(),
            args: vec![t_hint, e_hint],
        };
        let actual = self.check_expr(operand, Some(&operand_expected), scopes, state)?;
        let actual_ty = self.resolve_infer(&actual);
        let Some((success_ty, error_ty)) = result_parts(&actual_ty) else {
            self.push_error(
                *span,
                format!("try operand must have type Result, found {}", actual_ty),
            );
            return None;
        };
        let success_ty = self.resolve_infer(&success_ty);
        let error_ty = self.resolve_infer(&error_ty);
        let result_ty = make_type("Result", vec![success_ty.clone(), error_ty.clone()]);
        self.consume_place_if_needed(operand, &result_ty, scopes, state);
        let Some(catch_clause) = catch else {
            let fn_error = match self.fn_ctx.as_ref().and_then(|ctx| result_parts(&ctx.ret)) {
                Some((_, err)) => self.resolve_infer(&err),
                None => {
                    self.push_error(
                        *span,
                        "try without catch requires a function returning Result",
                    );
                    let operand_ty =
                        make_type("Result", vec![success_ty.clone(), error_ty.clone()]);
                    self.info.try_infos.insert(
                        span_key(*span),
                        TryInfo {
                            operand_ty,
                            success_ty: success_ty.clone(),
                            error_ty,
                            used,
                        },
                    );
                    return Some(success_ty);
                }
            };
            let mut error_ty = error_ty;
            if self.has_infer(&error_ty) && !self.has_infer(&fn_error) {
                let _ = self.unify_types(&error_ty, &fn_error);
                error_ty = self.resolve_infer(&error_ty);
            }
            if self.has_infer(&error_ty) {
                self.push_error(*span, "cannot infer try error type");
            } else if error_ty != fn_error {
                let fname = self
                    .fn_ctx
                    .as_ref()
                    .map(|c| c.name.clone())
                    .unwrap_or_default();
                self.push_error(
                    *span,
                    format!(
                        "try error type {} does not match function '{}' error type {}",
                        error_ty, fname, fn_error
                    ),
                );
            }
            let success_ty = self.resolve_infer(&success_ty);
            if used && self.has_infer(&success_ty) {
                self.push_error(*span, "cannot infer try success type");
            }
            let operand_ty = make_type("Result", vec![success_ty.clone(), error_ty.clone()]);
            self.info.try_infos.insert(
                span_key(*span),
                TryInfo {
                    operand_ty,
                    success_ty: success_ty.clone(),
                    error_ty,
                    used,
                },
            );
            return Some(success_ty);
        };
        let f = self
            .fn_ctx
            .as_ref()
            .map(|c| c.function.clone())
            .unwrap_or_else(|| Function {
                name: String::new(),
                type_params: Vec::new(),
                params: Vec::new(),
                ret: Type::Void,
                ret_span: *span,
                body: Block {
                    stmts: Vec::new(),
                    span: *span,
                },
                span: *span,
            });
        scopes.push(HashMap::new());
        let id = self.new_var_id();
        scopes.last_mut().unwrap().insert(
            catch_clause.binder.clone(),
            VarInfo {
                ty: error_ty.clone(),
                kind: VarKind::Mutable,
                id,
            },
        );
        self.catch_stack.push(CatchFrame {
            fallback: if used { Some(success_ty.clone()) } else { None },
        });
        let mut catch_state = state.clone();
        let catch_result = self.check_stmts(&catch_clause.body.stmts, scopes, &f, &mut catch_state);
        self.catch_stack.pop();
        scopes.pop();
        if used && catch_result.continues {
            self.push_error(
                catch_clause.body.span,
                "catch block must return a fallback value or diverge",
            );
        }
        let success_ty = self.resolve_infer(&success_ty);
        let error_ty = self.resolve_infer(&error_ty);
        if used && self.has_infer(&success_ty) {
            self.push_error(*span, "cannot infer try success type");
        }
        if self.has_infer(&error_ty) {
            self.push_error(*span, "cannot infer try error type");
        }
        let mut merged = state.clone();
        for s in &catch_result.catch_states {
            merged = union_states(&merged, s);
        }
        if catch_result.continues {
            merged = union_states(&merged, &catch_state);
        }
        *state = merged;
        let operand_ty = make_type("Result", vec![success_ty.clone(), error_ty.clone()]);
        self.info.try_infos.insert(
            span_key(*span),
            TryInfo {
                operand_ty,
                success_ty: success_ty.clone(),
                error_ty,
                used,
            },
        );
        Some(success_ty)
    }

    fn check_expr(
        &mut self,
        expr: &Expr,
        expected: Option<&Type>,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        state: &mut MoveState,
    ) -> Option<Type> {
        let resolved = expected.map(|t| self.resolve_infer(t));
        if let Some(exp) = &resolved {
            if self.has_infer(exp) {
                return self.check_expr_with_infer(expr, exp.clone(), scopes, state);
            }
        }
        self.check_expr_base(expr, resolved.as_ref(), scopes, state)
    }

    fn check_expr_with_infer(
        &mut self,
        expr: &Expr,
        exp: Type,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        state: &mut MoveState,
    ) -> Option<Type> {
        match expr {
            Expr::Try { .. } => {
                let actual = self.check_try_expr(expr, Some(&exp), true, scopes, state)?;
                let _ = self.unify_types(&exp, &actual);
                Some(self.resolve_infer(&actual))
            }
            Expr::StructLiteral {
                type_name,
                fields,
                span,
            } => {
                let actual = self.check_struct_literal_expr(
                    type_name,
                    fields,
                    *span,
                    Some(&exp),
                    scopes,
                    state,
                )?;
                let _ = self.unify_types(&exp, &actual);
                Some(self.resolve_infer(&actual))
            }
            Expr::Call { name, args, span } => {
                if let Some((base, _, info)) = self.enum_parts(&exp) {
                    if info.variants.iter().any(|v| v.name == *name) {
                        let actual = self.check_enum_variant(
                            &base,
                            name,
                            *span,
                            args,
                            *span,
                            Some(&exp),
                            scopes,
                            state,
                        )?;
                        let _ = self.unify_types(&exp, &actual);
                        return Some(self.resolve_infer(&actual));
                    }
                }
                let actual = self.check_expr_base(expr, None, scopes, state)?;
                let _ = self.unify_types(&exp, &actual);
                Some(actual)
            }
            Expr::Ident(name, span) => {
                if let Some((base, _, info)) = self.enum_parts(&exp) {
                    if let Some(variant) = info.variants.iter().find(|v| v.name == *name) {
                        if !variant.fields.is_empty() {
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
                        let actual = self.check_enum_variant(
                            &base,
                            name,
                            *span,
                            &[],
                            *span,
                            Some(&exp),
                            scopes,
                            state,
                        )?;
                        let _ = self.unify_types(&exp, &actual);
                        return Some(self.resolve_infer(&actual));
                    }
                }
                let actual = self.check_expr_base(expr, None, scopes, state)?;
                let _ = self.unify_types(&exp, &actual);
                Some(actual)
            }
            Expr::Field {
                object,
                field,
                field_span,
                ..
            } => {
                if let Expr::Ident(base_name, base_span) = object.as_ref() {
                    if let Some((base, _, info)) = self.enum_parts(&exp) {
                        if base == *base_name && info.variants.iter().any(|v| v.name == *field) {
                            let actual = self.check_enum_variant(
                                base_name,
                                field,
                                *field_span,
                                &[],
                                Span::new(base_span.start, field_span.end),
                                Some(&exp),
                                scopes,
                                state,
                            )?;
                            let _ = self.unify_types(&exp, &actual);
                            return Some(self.resolve_infer(&actual));
                        }
                    }
                }
                let actual = self.check_expr_base(expr, None, scopes, state)?;
                let _ = self.unify_types(&exp, &actual);
                Some(actual)
            }
            Expr::QualifiedCall {
                type_name,
                variant,
                variant_span,
                args,
                span,
                ..
            } => {
                if let Some((base, _, info)) = self.enum_parts(&exp) {
                    if base == *type_name && info.variants.iter().any(|v| v.name == *variant) {
                        let actual = self.check_enum_variant(
                            type_name,
                            variant,
                            *variant_span,
                            args,
                            *span,
                            Some(&exp),
                            scopes,
                            state,
                        )?;
                        let _ = self.unify_types(&exp, &actual);
                        return Some(self.resolve_infer(&actual));
                    }
                }
                let actual = self.check_expr_base(expr, None, scopes, state)?;
                let _ = self.unify_types(&exp, &actual);
                Some(actual)
            }
            _ => {
                let actual = self.check_expr_base(expr, None, scopes, state)?;
                let _ = self.unify_types(&exp, &actual);
                Some(actual)
            }
        }
    }

    fn check_expr_base(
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
                if let Some(exp) = expected {
                    if let Some((enum_name, _, info)) = self.enum_parts(exp) {
                        if let Some(variant) =
                            info.variants.iter().find(|v| v.name == *name).cloned()
                        {
                            if variant.fields.is_empty() {
                                return self.check_enum_variant(
                                    &enum_name,
                                    name,
                                    *span,
                                    &[],
                                    *span,
                                    Some(exp),
                                    scopes,
                                    state,
                                );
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
                let any_primitive = matches!(&lt, Type::Int | Type::Bool | Type::String)
                    || matches!(&rt, Type::Int | Type::Bool | Type::String);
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
                        } else if any_primitive || lt != rt {
                            bad(self)
                        } else if self.check_operator_interface(*op, &lt, &rt, *span) {
                            Some(lt)
                        } else {
                            None
                        }
                    }
                    BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                        if is_int {
                            Some(Type::Bool)
                        } else if any_primitive || lt != rt {
                            bad(self)
                        } else if self.check_operator_interface(*op, &lt, &rt, *span) {
                            Some(Type::Bool)
                        } else {
                            None
                        }
                    }
                    BinaryOp::Eq | BinaryOp::Ne => {
                        if lt == rt && matches!(&lt, Type::Int | Type::Bool | Type::String) {
                            Some(Type::Bool)
                        } else if lt != rt || any_primitive {
                            bad(self)
                        } else if self.check_operator_interface(*op, &lt, &rt, *span) {
                            Some(Type::Bool)
                        } else {
                            None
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
                if let Expr::Ident(base_name, base_span) = object.as_ref() {
                    if self.enums.contains_key(base_name) {
                        let info = self.enums.get(base_name).unwrap().clone();
                        if info.variants.iter().any(|v| v.name == *field) {
                            return self.check_enum_variant(
                                base_name,
                                field,
                                *field_span,
                                &[],
                                Span::new(base_span.start, field_span.end),
                                expected,
                                scopes,
                                state,
                            );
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
                if let Some((name, _, info)) = self.struct_parts(&obj_ty) {
                    let field_ty = self
                        .substituted_fields(
                            &info,
                            &match &obj_ty {
                                Type::Named(_) => Vec::new(),
                                Type::Generic { args, .. } => args.clone(),
                                _ => Vec::new(),
                            },
                        )
                        .and_then(|fields| {
                            fields.into_iter().find(|f| f.name == *field).map(|f| f.ty)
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
                } else {
                    self.push_error(
                        *field_span,
                        format!("cannot access field '{}' on {}", field, obj_ty),
                    );
                    None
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
                if self.enums.contains_key(type_name) {
                    return self.check_enum_variant(
                        type_name,
                        variant,
                        *variant_span,
                        args,
                        *span,
                        expected,
                        scopes,
                        state,
                    );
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
                        expected,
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
            } => self.check_struct_literal_expr(type_name, fields, *span, expected, scopes, state),
            Expr::MethodCall {
                receiver,
                method,
                method_span,
                args,
                span,
            } => self.check_method_call(
                receiver,
                method,
                *method_span,
                args,
                *span,
                expected,
                scopes,
                state,
            ),
            Expr::Try { .. } => self.check_try_expr(expr, expected, true, scopes, state),
            Expr::Call { name, args, span } => {
                if let Some(exp) = expected {
                    if let Some((enum_name, _, info)) = self.enum_parts(exp) {
                        if info.variants.iter().any(|v| v.name == *name) {
                            return self.check_enum_variant(
                                &enum_name,
                                name,
                                *span,
                                args,
                                *span,
                                Some(exp),
                                scopes,
                                state,
                            );
                        }
                    }
                }
                let mut prechecked_first: Option<Type> = None;
                let first_arg_ty = if let Some(first_arg) = args.first() {
                    if let Some((_, first_info)) = self.place_of_expr(first_arg, None, scopes) {
                        Some(first_info.ty)
                    } else if !self.type_env.params.is_empty()
                        && self.name_is_bound_interface_method(name)
                    {
                        let ty = self.check_expr(first_arg, None, scopes, state);
                        prechecked_first = ty.clone();
                        ty
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(first_ty) = &first_arg_ty {
                    if let Some(sig) = self.constrained_method_sig(first_ty, name, *span) {
                        let arg_refs: Vec<&Expr> = args.iter().collect();
                        return self.check_user_call(
                            name,
                            &sig,
                            &arg_refs,
                            *span,
                            expected,
                            scopes,
                            state,
                            prechecked_first.as_ref(),
                        );
                    }
                }
                if let Some(sig) = self.functions.get(name).cloned() {
                    let arg_refs: Vec<&Expr> = args.iter().collect();
                    return self.check_user_call(
                        name,
                        &sig,
                        &arg_refs,
                        *span,
                        expected,
                        scopes,
                        state,
                        prechecked_first.as_ref(),
                    );
                }
                if let Some(b) = builtins::lookup(name) {
                    return self.check_builtin_call(
                        name,
                        &b,
                        args,
                        *span,
                        scopes,
                        state,
                        prechecked_first.as_ref(),
                    );
                }
                self.push_error(*span, format!("undefined function '{}'", name));
                for (i, arg) in args.iter().enumerate() {
                    if i == 0 && prechecked_first.is_some() {
                        continue;
                    }
                    let _ = self.check_expr(arg, None, scopes, state);
                }
                None
            }
        }
    }

    fn check_struct_literal_expr(
        &mut self,
        type_name: &Option<(String, Span)>,
        fields: &StructLiteralFields,
        span: Span,
        expected: Option<&Type>,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        state: &mut MoveState,
    ) -> Option<Type> {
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
                Some(Type::Named(name)) if self.structs.contains_key(name) => Some(name.clone()),
                Some(Type::Generic { name, .. }) if self.structs.contains_key(name) => {
                    Some(name.clone())
                }
                _ => {
                    self.push_error(span, "struct literal needs an expected struct type");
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
        let info = self.structs.get(&struct_name).cloned()?;
        let inferred_here = !matches!(
            expected,
            Some(Type::Generic { name, args })
                if *name == struct_name && args.len() == info.type_params.len()
        );
        let mut type_args = Vec::new();
        let mut template_from_expected = false;
        if !info.type_params.is_empty() {
            if let Some(Type::Generic { name, args }) = expected {
                if *name == struct_name && args.len() == info.type_params.len() {
                    type_args = args.clone();
                    template_from_expected = args.iter().any(|a| self.has_infer(a));
                }
            }
            if type_args.is_empty() {
                type_args = info
                    .type_params
                    .iter()
                    .map(|_| self.fresh_infer())
                    .collect();
            }
        }
        let map = self.subst_map_for(&info.type_params, &type_args);
        let decl_fields: Vec<FieldDecl> = info
            .fields
            .iter()
            .map(|f| {
                let mut nf = f.clone();
                nf.ty = subst_type(&f.ty, &map);
                nf
            })
            .collect();
        match fields {
            StructLiteralFields::Positional(values) => {
                let count = decl_fields.len();
                if values.len() > count {
                    self.push_error(
                        span,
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
                        let actual = self.consume_owned_template(value, &field.ty, scopes, state);
                        let expected_ty = self.resolve_infer(&field.ty);
                        if let Some(actual) = actual {
                            if !self.has_infer(&expected_ty)
                                && self.is_known_type(&expected_ty)
                                && actual != expected_ty
                            {
                                self.push_error(
                                    expr_span(value),
                                    format!(
                                        "field '{}' of struct '{}' expects {}, found {}",
                                        field.name, struct_name, expected_ty, actual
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
                            span,
                            format!("missing field '{}' in struct '{}'", field.name, struct_name),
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
                                format!("struct '{}' has no field '{}'", struct_name, field.name),
                            );
                            let _ = self.check_expr(&field.value, None, scopes, state);
                        }
                        Some(decl) => {
                            if !seen.insert(decl.name.clone()) {
                                self.push_error(
                                    field.name_span,
                                    format!("duplicate field '{}' in struct literal", field.name),
                                );
                                let _ = self.consume_owned_template(
                                    &field.value,
                                    &decl.ty,
                                    scopes,
                                    state,
                                );
                            } else {
                                let actual = self.consume_owned_template(
                                    &field.value,
                                    &decl.ty,
                                    scopes,
                                    state,
                                );
                                let expected_ty = self.resolve_infer(&decl.ty);
                                if let Some(actual) = actual {
                                    if !self.has_infer(&expected_ty)
                                        && self.is_known_type(&expected_ty)
                                        && actual != expected_ty
                                    {
                                        self.push_error(
                                            expr_span(&field.value),
                                            format!(
                                                "field '{}' of struct '{}' expects {}, found {}",
                                                decl.name, struct_name, expected_ty, actual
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
                            span,
                            format!("missing field '{}' in struct '{}'", decl.name, struct_name),
                        );
                    }
                }
            }
        }
        let resolved_args: Vec<Type> = type_args.iter().map(|a| self.resolve_infer(a)).collect();
        if !info.type_params.is_empty()
            && resolved_args.iter().any(|a| self.has_infer(a))
            && !template_from_expected
        {
            if let Some(param) = self.unresolved_param_name(&info.type_params, &resolved_args) {
                self.push_error(
                    span,
                    format!(
                        "cannot infer type parameter '{}' for type '{}'",
                        param, struct_name
                    ),
                );
            }
            return None;
        }
        if inferred_here && !resolved_args.iter().any(|a| self.has_infer(a)) {
            self.validate_type_arg_bounds(&struct_name, &resolved_args, span);
        }
        Some(make_type(&struct_name, resolved_args))
    }

    fn check_enum_variant(
        &mut self,
        enum_name: &str,
        variant_name: &str,
        variant_span: Span,
        args: &[Expr],
        call_span: Span,
        expected: Option<&Type>,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        state: &mut MoveState,
    ) -> Option<Type> {
        let info = self.enums.get(enum_name).cloned()?;
        let Some(variant_decl) = info
            .variants
            .iter()
            .find(|v| v.name == variant_name)
            .cloned()
        else {
            self.push_error(
                variant_span,
                format!("enum '{}' has no variant '{}'", enum_name, variant_name),
            );
            for arg in args {
                let _ = self.check_expr(arg, None, scopes, state);
            }
            return None;
        };
        let inferred_here = !matches!(
            expected,
            Some(Type::Generic { name, args })
                if *name == enum_name && args.len() == info.type_params.len()
        );
        let mut type_args = Vec::new();
        let mut template_from_expected = false;
        if !info.type_params.is_empty() {
            if let Some(Type::Generic {
                name,
                args: exp_args,
            }) = expected
            {
                if *name == enum_name && exp_args.len() == info.type_params.len() {
                    type_args = exp_args.clone();
                    template_from_expected = exp_args.iter().any(|a| self.has_infer(a));
                }
            }
            if type_args.is_empty() {
                type_args = info
                    .type_params
                    .iter()
                    .map(|_| self.fresh_infer())
                    .collect();
            }
        }
        let map = self.subst_map_for(&info.type_params, &type_args);
        let variant_fields: Vec<FieldDecl> = variant_decl
            .fields
            .iter()
            .map(|f| {
                let mut nf = f.clone();
                nf.ty = subst_type(&f.ty, &map);
                nf
            })
            .collect();
        if args.len() != variant_fields.len() {
            self.push_error(
                call_span,
                format!(
                    "variant '{}' expects {} argument{}, got {}",
                    variant_name,
                    variant_fields.len(),
                    plural_arguments(variant_fields.len()),
                    args.len()
                ),
            );
            for arg in args {
                let _ = self.check_expr(arg, None, scopes, state);
            }
        } else {
            for (i, arg) in args.iter().enumerate() {
                let field = &variant_fields[i];
                let actual = self.consume_owned_template(arg, &field.ty, scopes, state);
                let expected_ty = self.resolve_infer(&field.ty);
                if let Some(actual) = actual {
                    if !self.has_infer(&expected_ty)
                        && self.is_known_type(&expected_ty)
                        && actual != expected_ty
                    {
                        self.push_error(
                            expr_span(arg),
                            format!(
                                "argument {} of variant '{}' expects {}, found {}",
                                i + 1,
                                variant_name,
                                expected_ty,
                                actual
                            ),
                        );
                    }
                }
            }
        }
        let resolved_args: Vec<Type> = type_args.iter().map(|a| self.resolve_infer(a)).collect();
        if !info.type_params.is_empty()
            && resolved_args.iter().any(|a| self.has_infer(a))
            && !template_from_expected
        {
            if let Some(param) = self.unresolved_param_name(&info.type_params, &resolved_args) {
                self.push_error(
                    call_span,
                    format!(
                        "cannot infer type parameter '{}' for type '{}'",
                        param, enum_name
                    ),
                );
            }
            return None;
        }
        if inferred_here && !resolved_args.iter().any(|a| self.has_infer(a)) {
            self.validate_type_arg_bounds(enum_name, &resolved_args, call_span);
        }
        Some(make_type(enum_name, resolved_args))
    }

    fn name_is_bound_interface_method(&self, name: &str) -> bool {
        for info in self.type_env.params.values() {
            for bound in &info.bounds {
                if bound == "Copyable" {
                    continue;
                }
                if let Some(interface) = self.interfaces.get(bound) {
                    if interface.methods.iter().any(|m| m.name == name) {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn check_method_call(
        &mut self,
        receiver: &Expr,
        method: &str,
        method_span: Span,
        args: &[Expr],
        span: Span,
        expected: Option<&Type>,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        state: &mut MoveState,
    ) -> Option<Type> {
        let mut prechecked_receiver: Option<Type> = None;
        let recv_ty = if let Some((_, recv_info)) = self.place_of_expr(receiver, None, scopes) {
            Some(recv_info.ty)
        } else if !self.type_env.params.is_empty() {
            let ty = self.check_expr(receiver, None, scopes, state);
            prechecked_receiver = ty.clone();
            ty
        } else {
            None
        };
        if let Some(ty) = &recv_ty {
            if let Some(sig) = self.constrained_method_sig(ty, method, method_span) {
                let mut arg_refs: Vec<&Expr> = Vec::with_capacity(args.len() + 1);
                arg_refs.push(receiver);
                arg_refs.extend(args.iter());
                return self.check_user_call(
                    method,
                    &sig,
                    &arg_refs,
                    span,
                    expected,
                    scopes,
                    state,
                    prechecked_receiver.as_ref(),
                );
            }
        }
        if let Some(sig) = self.functions.get(method).cloned() {
            let mut arg_refs: Vec<&Expr> = Vec::with_capacity(args.len() + 1);
            arg_refs.push(receiver);
            arg_refs.extend(args.iter());
            return self.check_user_call(
                method,
                &sig,
                &arg_refs,
                span,
                expected,
                scopes,
                state,
                prechecked_receiver.as_ref(),
            );
        }
        if builtins::lookup(method).is_some() {
            self.push_error(
                method_span,
                format!("builtin '{}' cannot be called with dot syntax", method),
            );
        } else {
            self.push_error(method_span, format!("undefined function '{}'", method));
        }
        if prechecked_receiver.is_none() {
            let _ = self.check_expr(receiver, None, scopes, state);
        }
        for arg in args {
            let _ = self.check_expr(arg, None, scopes, state);
        }
        None
    }

    fn check_call_conventions_no_types(
        &mut self,
        name: &str,
        params: &[ParamSig],
        args: &[&Expr],
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        state: &mut MoveState,
    ) {
        let places: Vec<Option<(PlaceKey, VarInfo)>> = args
            .iter()
            .enumerate()
            .map(|(i, arg)| self.place_of_expr(arg, Some(&params[i].ty), scopes))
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
                    && (params[i].convention != ParamConvention::ReadOnly
                        || params[j].convention != ParamConvention::ReadOnly)
                {
                    let conflict_place = if params[i].convention != ParamConvention::ReadOnly {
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
            let convention = params[i].convention;
            available_before[i] = places[i]
                .as_ref()
                .map(|(place, _)| self.place_unavailable_label(place, state).is_none())
                .unwrap_or(false);
            if convention == ParamConvention::Inout {
                match &places[i] {
                    None => self.push_error(
                        expr_span(args[i]),
                        format!(
                            "inout argument {} of '{}' must be a mutable place",
                            i + 1,
                            name
                        ),
                    ),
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
            let convention = params[i].convention;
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
    }

    fn validate_call_bounds(&mut self, params: &[TypeParamDecl], args: &[Type], span: Span) {
        for (p, arg) in params.iter().zip(args.iter()) {
            for bound in &p.bounds {
                if bound.name == "Copyable" {
                    if !self.is_copyable(arg) {
                        self.push_error(
                            span,
                            format!("type '{}' does not satisfy constraint 'Copyable'", arg),
                        );
                    }
                } else if let Err(failure) = self.satisfies_interface_silent(arg, &bound.name, 0) {
                    let message = self.satisfy_failure_message(arg, &bound.name, &failure);
                    self.push_error(span, message);
                }
            }
        }
    }

    fn check_generic_user_call(
        &mut self,
        name: &str,
        sig: &FnSig,
        args: &[&Expr],
        span: Span,
        expected: Option<&Type>,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        state: &mut MoveState,
        prechecked_first: Option<&Type>,
    ) -> Option<Type> {
        if args.len() != sig.params.len() {
            for (i, arg) in args.iter().enumerate() {
                if i == 0 && prechecked_first.is_some() {
                    continue;
                }
                let _ = self.check_expr(arg, None, scopes, state);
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
            return None;
        }
        let saved_subst = std::mem::take(&mut self.infer_subst);
        let infer_args: Vec<Type> = sig.type_params.iter().map(|_| self.fresh_infer()).collect();
        let map = self.subst_map_for(&sig.type_params, &infer_args);
        let inst_params: Vec<ParamSig> = sig
            .params
            .iter()
            .map(|p| ParamSig {
                ty: subst_type(&p.ty, &map),
                convention: p.convention,
            })
            .collect();
        let inst_ret = subst_type(&sig.ret, &map);
        if let Some(exp) = expected {
            let _ = self.unify_types(&inst_ret, exp);
        }
        for (i, arg) in args.iter().enumerate() {
            let expected_param = self.resolve_infer(&inst_params[i].ty);
            let actual = if i == 0 && prechecked_first.is_some() {
                Some(prechecked_first.unwrap().clone())
            } else {
                self.check_expr(arg, Some(&expected_param), scopes, state)
            };
            if let Some(a) = &actual {
                if self.has_infer(&expected_param) && !self.unify_types(&expected_param, a) {
                    self.push_error(
                        expr_span(arg),
                        format!(
                            "argument {} of '{}' expects {}, found {}",
                            i + 1,
                            name,
                            sig.params[i].ty,
                            a
                        ),
                    );
                }
                let expected_now = self.resolve_infer(&inst_params[i].ty);
                if !self.has_infer(&expected_now)
                    && self.is_known_type(&expected_now)
                    && *a != expected_now
                {
                    self.push_error(
                        expr_span(arg),
                        format!(
                            "argument {} of '{}' expects {}, found {}",
                            i + 1,
                            name,
                            expected_now,
                            a
                        ),
                    );
                }
            }
        }
        let resolved_args: Vec<Type> = infer_args.iter().map(|a| self.resolve_infer(a)).collect();
        let mut unresolved = false;
        for (p, arg) in sig.type_params.iter().zip(resolved_args.iter()) {
            if self.has_infer(arg) {
                self.push_error(
                    span,
                    format!(
                        "cannot infer type parameter '{}' in call to '{}'",
                        p.name, name
                    ),
                );
                unresolved = true;
            }
        }
        if unresolved {
            self.infer_subst = saved_subst;
            return None;
        }
        self.validate_call_bounds(&sig.type_params, &resolved_args, span);
        let final_params: Vec<ParamSig> = inst_params
            .iter()
            .map(|p| ParamSig {
                ty: self.resolve_infer(&p.ty),
                convention: p.convention,
            })
            .collect();
        let final_ret = self.resolve_infer(&inst_ret);
        self.check_call_conventions_no_types(name, &final_params, args, scopes, state);
        self.infer_subst = saved_subst;
        Some(final_ret)
    }

    fn check_user_call(
        &mut self,
        name: &str,
        sig: &FnSig,
        args: &[&Expr],
        span: Span,
        expected: Option<&Type>,
        scopes: &mut Vec<HashMap<String, VarInfo>>,
        state: &mut MoveState,
        prechecked_first: Option<&Type>,
    ) -> Option<Type> {
        if !sig.type_params.is_empty() {
            return self.check_generic_user_call(
                name,
                sig,
                args,
                span,
                expected,
                scopes,
                state,
                prechecked_first,
            );
        }
        if args.len() != sig.params.len() {
            for (i, arg) in args.iter().enumerate() {
                let expected = sig.params.get(i).map(|p| &p.ty);
                if i == 0 && prechecked_first.is_some() {
                    continue;
                }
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
            let actual = if i == 0 && prechecked_first.is_some() {
                Some(prechecked_first.unwrap().clone())
            } else {
                self.check_expr(args[i], Some(expected), scopes, state)
            };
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
        prechecked_first: Option<&Type>,
    ) -> Option<Type> {
        let mut arg_types = Vec::with_capacity(args.len());
        for (i, arg) in args.iter().enumerate() {
            if i == 0 && prechecked_first.is_some() {
                arg_types.push(Some(prechecked_first.unwrap().clone()));
            } else {
                arg_types.push(self.check_expr(arg, sig.params.get(i), scopes, state));
            }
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
}

fn resolve_infer_with(ty: &Type, subst: &HashMap<u32, Type>) -> Type {
    resolve_infer_depth(ty, subst, 0)
}

fn resolve_infer_depth(ty: &Type, subst: &HashMap<u32, Type>, depth: usize) -> Type {
    if depth > 64 {
        return ty.clone();
    }
    match ty {
        Type::Infer(id) => {
            if let Some(bound) = subst.get(id) {
                resolve_infer_depth(bound, subst, depth + 1)
            } else {
                ty.clone()
            }
        }
        Type::Generic { name, args } => Type::Generic {
            name: name.clone(),
            args: args
                .iter()
                .map(|a| resolve_infer_depth(a, subst, depth + 1))
                .collect(),
        },
        _ => ty.clone(),
    }
}

fn has_infer_type(ty: &Type) -> bool {
    match ty {
        Type::Infer(_) => true,
        Type::Generic { args, .. } => args.iter().any(has_infer_type),
        _ => false,
    }
}

fn unify_types_with(template: &Type, actual: &Type, subst: &mut HashMap<u32, Type>) -> bool {
    let t = resolve_infer_with(template, subst);
    let a = resolve_infer_with(actual, subst);
    match (&t, &a) {
        (Type::Infer(id), Type::Infer(j)) if id == j => true,
        (Type::Infer(id), Type::Infer(j)) => {
            subst.insert(*id, Type::Infer(*j));
            true
        }
        (Type::Infer(id), _) => {
            subst.insert(*id, a);
            true
        }
        (_, Type::Infer(id)) => {
            subst.insert(*id, t);
            true
        }
        (Type::Generic { name: n1, args: a1 }, Type::Generic { name: n2, args: a2 })
            if n1 == n2 && a1.len() == a2.len() =>
        {
            a1.iter()
                .zip(a2.iter())
                .all(|(x, y)| unify_types_with(x, y, subst))
        }
        (Type::Named(n1), Type::Named(n2)) => n1 == n2,
        (Type::Int, Type::Int)
        | (Type::Bool, Type::Bool)
        | (Type::String, Type::String)
        | (Type::Void, Type::Void)
        | (Type::SelfType, Type::SelfType) => true,
        _ => false,
    }
}

fn is_result_constructor_expr(expr: &Expr) -> bool {
    match expr {
        Expr::Call { name, .. } | Expr::Ident(name, _) => name == "Ok" || name == "Error",
        Expr::QualifiedCall {
            type_name, variant, ..
        } => type_name == "Result" && (variant == "Ok" || variant == "Error"),
        Expr::Field { object, field, .. } => {
            matches!(object.as_ref(), Expr::Ident(name, _) if name == "Result")
                && (field == "Ok" || field == "Error")
        }
        _ => false,
    }
}

fn expr_variant_head(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Call { name, .. } | Expr::Ident(name, _) => Some(name.as_str()),
        _ => None,
    }
}

fn result_parts(ty: &Type) -> Option<(Type, Type)> {
    match ty {
        Type::Generic { name, args } if name == "Result" && args.len() == 2 => {
            Some((args[0].clone(), args[1].clone()))
        }
        _ => None,
    }
}

fn subst_type(ty: &Type, map: &HashMap<String, Type>) -> Type {
    match ty {
        Type::Named(name) => map.get(name).cloned().unwrap_or_else(|| ty.clone()),
        Type::Generic { name, args } => Type::Generic {
            name: name.clone(),
            args: args.iter().map(|a| subst_type(a, map)).collect(),
        },
        _ => ty.clone(),
    }
}

fn subst_self(ty: &Type, self_ty: &Type) -> Type {
    match ty {
        Type::SelfType => self_ty.clone(),
        Type::Generic { name, args } => Type::Generic {
            name: name.clone(),
            args: args.iter().map(|a| subst_self(a, self_ty)).collect(),
        },
        _ => ty.clone(),
    }
}

fn make_type(name: &str, args: Vec<Type>) -> Type {
    if args.is_empty() {
        Type::Named(name.to_string())
    } else {
        Type::Generic {
            name: name.to_string(),
            args,
        }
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
        | Expr::MethodCall { span, .. }
        | Expr::Try { span, .. } => *span,
    }
}

fn operator_interface(op: BinaryOp) -> Option<(&'static str, &'static str)> {
    match op {
        BinaryOp::Add => Some(("Add", "add")),
        BinaryOp::Sub => Some(("Sub", "sub")),
        BinaryOp::Mul => Some(("Mul", "mul")),
        BinaryOp::Div => Some(("Div", "div")),
        BinaryOp::Rem => Some(("Rem", "rem")),
        BinaryOp::Eq | BinaryOp::Ne => Some(("Equatable", "equal")),
        BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => Some(("Ordered", "less")),
        BinaryOp::And | BinaryOp::Or => None,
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
        let program = crate::prelude::merge(program);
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
        let program = crate::prelude::merge(program);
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

    #[test]
    fn checks_m3_generic_declarations_and_prelude() {
        ok("struct Box<T> { T value; } enum Maybe<T> { Just(T value), Nothing } struct Pair<A, B> { A first; B second; } int f() { Box<int> b = Box { value = 1 }; Maybe<bool> m = Nothing; Pair<int, string> p = { 1, \"x\" }; return b.value; }");
        ok("struct Box<T> { T value; } int f() { Box b = { value = 1 }; return b.value; }");
        ok("struct Box<T> { T value; } int f() { Box<int> b = Box { value = 7 }; Box<Box<int>> n = Box { value = b }; return n.value.value; }");
        assert_eq!(
            errs("struct Box<T> { T value; } struct Box<U> {}"),
            vec!["duplicate type 'Box'"]
        );
        assert_eq!(
            errs("struct Box<T, T> { T value; }"),
            vec!["duplicate type parameter 'T'"]
        );
        assert_eq!(
            errs("struct Box<T: Nope> { T value; }"),
            vec!["unknown interface 'Nope'"]
        );
        assert_eq!(
            errs("struct Box<T: Ordered + Ordered> { T value; }"),
            vec!["duplicate constraint 'Ordered' on type parameter 'T'"]
        );
        assert_eq!(
            errs("struct Box<T> { T value; } int f() { Box<int, bool> b = Box { value = 1 }; return 0; }"),
            vec!["type 'Box' expects 1 type argument, got 2"]
        );
        assert_eq!(
            errs("struct Point { int x; } int f() { Point<int> p = Point { 1 }; return 0; }"),
            vec!["type 'Point' takes no type arguments"]
        );
        assert_eq!(
            errs("struct Box<T> { T value; } int f(Box<int, bool> b) { return 0; }"),
            vec!["type 'Box' expects 1 type argument, got 2"]
        );
        assert_eq!(
            errs("struct Box<T> { T value; } int f() { Box<int> b = Box { value = true }; return 0; }"),
            vec!["field 'value' of struct 'Box' expects int, found bool"]
        );
        assert_eq!(
            errs("struct Box<T> { T value; } int f() { Box b = { value = 1 }; return b.value; }"),
            Vec::<String>::new()
        );
        assert_eq!(
            errs("struct Option { int x; }"),
            vec!["duplicate type 'Option'"]
        );
        ok("int f() { Option<int> x = None; Option<int> y = Some(3); Result<int, string> r = Ok(1); Result<int, string> e = Error(\"e\"); return 0; }");
        assert_eq!(
            errs("int f() { Option<int> x = Some(true); return 0; }"),
            vec!["argument 1 of variant 'Some' expects int, found bool"]
        );
    }

    #[test]
    fn validates_m3_interfaces_and_self() {
        ok("interface MyLess { bool less(Self a, Self b); } struct Point { int x; } bool less(Point a, Point b) { return a.x < b.x; }");
        ok("interface Nested { Option<Self> wrap(Self x); }");
        assert_eq!(
            errs("interface Ordered { bool less(Self a, Self b); }"),
            vec!["duplicate interface 'Ordered'"]
        );
        assert_eq!(
            errs("interface Copyable { bool equal(Self a, Self b); }"),
            vec!["interface 'Copyable' is a built-in marker and cannot be declared"]
        );
        assert_eq!(
            errs("interface I { int m(Self a); int m(Self b); }"),
            vec!["duplicate method 'm' in interface 'I'"]
        );
        assert_eq!(
            errs("interface I { int m(Self a, Self a); }"),
            vec!["duplicate parameter 'a'"]
        );
        assert_eq!(
            errs("interface I { Nope m(Self a); }"),
            vec!["unknown type 'Nope'"]
        );
        assert_eq!(
            errs("interface I { void m(void a); }"),
            vec!["type 'void' is only allowed as a return type"]
        );
        assert_eq!(
            errs("struct S { Self x; }"),
            vec!["'Self' is only allowed inside an interface"]
        );
        assert_eq!(
            errs("int f(Self x) { return 0; }"),
            vec!["'Self' is only allowed inside an interface"]
        );
    }

    #[test]
    fn checks_m3_copyability_and_moves_through_type_params() {
        ok("struct Box<T> { T value; } struct P { int x; } int f() { Box<int> b = Box { value = 1 }; Box<int> c = b; return c.value + b.value; }");
        ok("struct Box<T> { T value; } struct F { int x; } void drop(inout F f) {} int f() { Box<F> b = Box { value = F { 1 } }; return 0; }");
        assert_eq!(
            errs("struct Box<T> { T value; } void copy_box<T>(Box<T> b) { Box<T> c = b; }"),
            vec!["cannot copy value of type 'Box<T>' without 'Copyable' constraint"]
        );
        ok("struct Box<T> { T value; } void copy_box<T: Copyable>(Box<T> b) { Box<T> c = b; }");
        assert_eq!(
            errs("struct F { int x; } void drop(inout F f) {} struct Box<T> { T value; } int f(Box<F> b) { Box<F> c = b; return 0; }"),
            vec!["cannot move out of read-only parameter 'b'"]
        );
        ok("T id<T: Copyable>(T a) { return a; }");
        assert_eq!(
            errs("T bad<T>(T a) { return a; }"),
            vec!["cannot copy value of type 'T' without 'Copyable' constraint"]
        );
        ok("T ok<T>(take T a) { return a; }");
        ok("void consume<T>(take T x) {} void modify<T>(inout T x) {}");
        ok("enum Maybe<T> { Just(T value), Nothing } int f<T>(take Maybe<T> x) { switch x { case Just(take v): return 0; case Nothing: return 1; } }");
        assert_eq!(
            errs("enum Maybe<T> { Just(T value), Nothing } int f<T>(Maybe<T> x) { switch x { case Just(v): v = v; return 0; case Nothing: return 1; } }"),
            vec![
                "cannot assign to read-only binding 'v'",
                "cannot copy value of type 'T' without 'Copyable' constraint"
            ]
        );
        ok("enum Maybe<T> { Just(T value), Nothing } int f<T: Copyable>(Maybe<T> x) { switch x { case Just(v): v = v; return 0; case Nothing: return 1; } }");
        assert_eq!(
            errs("enum Maybe<T> { Just(T value), Nothing } int f<T>(take Maybe<T> x) { switch x { case Just(take v): return 0; case Nothing: return 1; } }"),
            Vec::<String>::new()
        );
        assert_eq!(
            errs("enum Maybe<T> { Just(T value), Nothing } int f() { Maybe<int> m = Nothing; Maybe<int> n = m; return 0; }"),
            Vec::<String>::new()
        );
        assert_eq!(
            errs("struct F { int x; } void drop(inout F f) {} enum Maybe<T> { Just(T value), Nothing } int f() { Maybe<F> m = Nothing; Maybe<F> n = m; return 0; }"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn rejects_m3_generic_cycles_and_drop_declarations() {
        assert_eq!(
            errs("struct Loop<T> { Loop<T> inner; }"),
            vec!["type 'Loop' has infinite size"]
        );
        assert_eq!(
            errs("struct Box<T> { T value; } struct A<T> { B<Box<T>> b; } struct B<T> { A<T> a; }"),
            vec!["type 'A' has infinite size", "type 'B' has infinite size"]
        );
        assert_eq!(
            errs("struct Box<T> { T value; } void drop<T>(inout Box<T> b) {}"),
            vec!["drop cannot be generic"]
        );
        assert_eq!(
            errs("struct Box<T> { T value; } void drop(inout Box<T> b) {}"),
            vec!["drop parameter type must be a non-generic struct or enum"]
        );
        assert_eq!(
            errs("struct Box<T> { T value; } void drop(inout Box<int> b) {}"),
            vec!["drop parameter type must be a non-generic struct or enum"]
        );
    }

    #[test]
    fn checks_m3_prelude_patterns_and_exhaustiveness() {
        ok("int f(Option<int> x) { switch x { case Some(v): return v; case None: return 0; } }");
        assert_eq!(
            errs("void f(Option<int> x) { switch x { case Some(v): print_int(v); } }"),
            vec!["non-exhaustive switch: missing variant 'None'"]
        );
        ok("int f(Result<int, string> r) { switch r { case Ok(v): return v; case Error(e): return 0; } }");
        ok("string f(Option<int> x) { if x is Some(v) { print_int(v); } else { println(); } return \"\"; }");
        assert_eq!(
            errs("int f<T>(take Option<T> x) { switch x { case Some(take v): return 0; case None: return 1; } }"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn m3_generic_diagnostics_report_exact_spans() {
        let src = "// αβγ\r\nstruct Box<T> {\r\n    T value;\r\n}\r\nint main() {\r\n    Box<int, bool> b = Box { value = 1 };\r\n    return 0;\r\n}\r\n";
        assert_eq!(
            diag_positions(src),
            vec![(
                6,
                5,
                "type 'Box' expects 1 type argument, got 2".to_string()
            )]
        );
        let src = "// αβγ\r\nT bad<T>(T a) {\r\n    return a;\r\n}\r\n";
        assert_eq!(
            diag_positions(src),
            vec![(
                3,
                12,
                "cannot copy value of type 'T' without 'Copyable' constraint".to_string()
            )]
        );
    }

    #[test]
    fn checks_m3_generic_calls_and_inference() {
        ok("struct Point { int x; int y; } bool less(Point a, Point b) { if (a.x != b.x) { return a.x < b.x; } return a.y < b.y; } T max<T: Ordered + Copyable>(T a, T b) { if (a < b) { return b; } return a; } int f() { print_int(max(3, 7)); Point p = { 1, 2 }; Point q = { 1, 3 }; Point m = max(p, q); int x = max(3, 7); return m.x + x; }");
        ok("struct Box<T> { T value; } int f() { Box<int> b = Box { value = 1 }; Box c = { value = 2 }; Box d = Box { value = 3 }; Box<Box<int>> n = Box { value = b }; return b.value + c.value + d.value + n.value.value; }");
        ok("int f() { Option<int> x = Some(3); Option<int> n = None; Option<int> q = Option.Some(4); Result<int, string> r = Ok(1); Result<int, string> e = Error(\"e\"); Result<int, string> qr = Result.Ok(5); return 0; }");
        ok("T id<T>(take T x) { return x; } int f() { int x = id(3); return x; }");
        ok("Option<T> none<T: Copyable>() { return None; } int f() { Option<int> x = none(); return 0; }");
        ok("Option<int> some() { return Option.Some(3); }");
        assert_eq!(
            errs("void f<T: Copyable>() {} int main() { f(); return 0; }"),
            vec!["cannot infer type parameter 'T' in call to 'f'"]
        );
        assert_eq!(
            errs("struct Point { int x; } bool less(Point a, Point b) { return a.x < b.x; } T max<T: Ordered + Copyable>(T a, T b) { if (a < b) { return b; } return a; } int main() { print_int(max(1, true)); return 0; }"),
            vec!["argument 2 of 'max' expects int, found bool"]
        );
        assert_eq!(
            errs("T max<T: Ordered + Copyable>(T a, T b) { if (a < b) { return b; } return a; } int main() { int x = max(1); return 0; }"),
            vec!["function 'max' expects 2 arguments, got 1"]
        );
        assert_eq!(
            errs("int f() { return Option.None; }"),
            vec!["cannot infer type parameter 'T' for type 'Option'"]
        );
    }

    #[test]
    fn checks_m3_constraints_and_structural_witnesses() {
        let base = "struct Point { int x; } bool less(Point a, Point b) { return a.x < b.x; } T max<T: Ordered + Copyable>(T a, T b) { if (a < b) { return b; } return a; } ";
        ok(&format!(
            "{}Point f() {{ Point p = {{ 1 }}; Point q = {{ 2 }}; return max(p, q); }}",
            base
        ));
        assert_eq!(
            errs("struct Point { int x; } T max<T: Ordered + Copyable>(T a, T b) { if (a < b) { return b; } return a; } int f() { Point p = { 1 }; Point q = { 2 }; Point m = max(p, q); return m.x; }"),
            vec!["type 'Point' does not satisfy interface 'Ordered': no matching function 'less'"]
        );
        assert_eq!(
            errs("struct Point { int x; } int less(Point a, Point b) { return 0; } T max<T: Ordered + Copyable>(T a, T b) { if (a < b) { return b; } return a; } int f() { Point p = { 1 }; Point q = { 2 }; Point m = max(p, q); return m.x; }"),
            vec!["type 'Point' does not satisfy interface 'Ordered': function 'less' has the wrong signature"]
        );
        assert_eq!(
            errs("struct F { int x; } void drop(inout F f) {} T max<T: Ordered + Copyable>(T a, T b) { if (a < b) { return b; } return a; } int f() { F a = { 1 }; F b = { 2 }; F m = max(a, b); return m.x; }"),
            vec![
                "type 'F' does not satisfy interface 'Ordered': no matching function 'less'",
                "type 'F' does not satisfy constraint 'Copyable'"
            ]
        );
        ok("struct Point { int x; } bool less(Point a, Point b) { return a.x < b.x; } bool check<T: Ordered>(T a, T b) { return a.less(b); } bool check2<T: Ordered>(T a, T b) { return less(a, b); }");
        ok("struct Point { int x; } bool equal(Point a, Point b) { return a.x == b.x; } bool same<T: Equatable>(T a, T b) { return a == b; } bool same2<T: Equatable>(T a, T b) { return a.equal(b); }");
        ok("struct Point { int x; } Point add(Point a, Point b) { return Point { a.x + b.x }; } T sum<T: Add + Copyable>(T a, T b) { return a + b; }");
        assert_eq!(
            errs("void bad<T>(T a, T b) { if (a < b) { } }"),
            vec!["operator '<' on T requires 'T: Ordered'"]
        );
        assert_eq!(
            errs("void bad<T>(T a, T b) { if (a == b) { } }"),
            vec!["operator '==' on T requires 'T: Equatable'"]
        );
        assert_eq!(
            errs("void bad<T>(T a, T b) { T c = a + b; }"),
            vec!["operator '+' on T requires 'T: Add'"]
        );
        ok("struct Box<T> { T value; } bool less<T: Ordered>(Box<T> a, Box<T> b) { return a.value < b.value; } T max<T: Ordered + Copyable>(T a, T b) { if (a < b) { return b; } return a; } int f() { Box<int> a = Box { value = 1 }; Box<int> b = Box { value = 2 }; Box<int> m = max(a, b); return m.value; }");
        ok("T max<T: Ordered + Copyable>(T a, T b) { if (a < b) { return b; } return a; } T max2<T: Ordered + Copyable>(T a, T b) { return max(a, b); }");
        assert_eq!(
            errs("T max<T: Ordered + Copyable>(T a, T b) { if (a < b) { return b; } return a; } T max2<T: Ordered>(T a, T b) { return max(a, b); }"),
            vec!["type 'T' does not satisfy constraint 'Copyable'"]
        );
        ok("struct Sorted<T: Ordered> { T value; } struct Point { int x; } bool less(Point a, Point b) { return a.x < b.x; } int f() { Sorted<int> a = Sorted { value = 1 }; Sorted<Point> b = Sorted { value = Point { 2 } }; return a.value; }");
        assert_eq!(
            errs("struct Sorted<T: Ordered> { T value; } struct Point { int x; } int f() { Sorted<Point> b = Sorted { value = Point { 2 } }; return 0; }"),
            vec!["type 'Point' does not satisfy interface 'Ordered': no matching function 'less'"]
        );
        assert_eq!(
            errs("struct Boxed<T: Copyable> { T value; } struct F { int x; } void drop(inout F f) {} int f() { Boxed<F> b = Boxed { value = F { 1 } }; return 0; }"),
            vec!["type 'F' does not satisfy constraint 'Copyable'"]
        );
    }

    #[test]
    fn checks_m3_operator_overloading() {
        let point = "struct Point { int x; int y; } bool equal(Point a, Point b) { return a.x == b.x && a.y == b.y; } bool less(Point a, Point b) { if (a.x != b.x) { return a.x < b.x; } return a.y < b.y; } Point add(Point a, Point b) { return Point { a.x + b.x, a.y + b.y }; } Point sub(Point a, Point b) { return Point { a.x - b.x, a.y - b.y }; } Point mul(Point a, Point b) { return Point { a.x * b.x, a.y * b.y }; } Point div(Point a, Point b) { return Point { a.x / b.x, a.y / b.y }; } Point rem(Point a, Point b) { return Point { a.x % b.x, a.y % b.y }; } ";
        ok(&format!("{}int f(Point p, Point q) {{ bool a = p == q; bool b = p != q; bool c = p < q; bool d = p <= q; bool e = p > q; bool g = p >= q; Point r = p + q; Point s = p - q; Point t = p * q; Point u = p / q; Point v = p % q; return 0; }}", point));
        assert_eq!(
            errs("struct Point { int x; } int f(Point p, Point q) { bool b = p == q; return 0; }"),
            vec!["cannot apply '==' to Point and Point"]
        );
        assert_eq!(
            errs("struct Point { int x; } int f(Point p, Point q) { bool b = p < q; return 0; }"),
            vec!["cannot apply '<' to Point and Point"]
        );
        assert_eq!(
            errs("struct Point { int x; } int f(Point p, Point q) { Point r = p + q; return 0; }"),
            vec!["cannot apply '+' to Point and Point"]
        );
        assert_eq!(
            errs("struct Point { int x; } int equal(Point a, Point b) { return 0; } int f(Point p, Point q) { bool b = p == q; return 0; }"),
            vec!["cannot apply '==' to Point and Point: type 'Point' does not satisfy interface 'Equatable': function 'equal' has the wrong signature"]
        );
        assert_eq!(
            errs("struct Point { int x; } bool equal(Point a, Point b) { return a.x == b.x; } int f(Point p) { bool b = p == 1; return 0; }"),
            vec!["cannot apply '==' to Point and int"]
        );
        assert_eq!(
            errs("int f(string a, string b) { return a < b; }"),
            vec!["cannot apply '<' to string and string"]
        );
    }

    #[test]
    fn rejects_m3_inferred_generic_bound_violations() {
        assert_eq!(
            errs("struct Point { int x; } struct Sorted<T: Ordered> { T value; } int main() { Sorted s = { value = Point { 1 } }; return 0; }"),
            vec!["type 'Point' does not satisfy interface 'Ordered': no matching function 'less'"]
        );
        assert_eq!(
            errs("struct File { int id; } void drop(inout File f) {} struct Box<T: Copyable> { T value; } int main() { Box b = { value = File { 1 } }; return 0; }"),
            vec!["type 'File' does not satisfy constraint 'Copyable'"]
        );
        assert_eq!(
            errs("struct Point { int x; } enum Sorted<T: Ordered> { One(T value), Zero } int main() { Sorted.One(Point { 1 }); return 0; }"),
            vec!["type 'Point' does not satisfy interface 'Ordered': no matching function 'less'"]
        );
        assert_eq!(
            errs("struct Point { int x; } enum Sorted<T: Ordered> { One(T value), Zero } int main() { Sorted s = One(Point { 1 }); return 0; }"),
            vec!["type 'Point' does not satisfy interface 'Ordered': no matching function 'less'"]
        );
    }

    #[test]
    fn handles_m3_phantom_parameters_in_layout_cycles() {
        ok("struct Phantom<T> { int x; } struct Node { Phantom<Node> p; }");
        ok("struct Phantom<T> { int x; } struct A { Phantom<B> p; } struct B { A a; }");
        ok("struct Phantom<T> { int x; } struct Wrap<T> { T value; } struct Node { Wrap<Phantom<Node>> w; }");
        assert_eq!(
            errs("struct Wrap<T> { T value; } struct Node { Wrap<Node> w; }"),
            vec!["type 'Node' has infinite size"]
        );
        assert_eq!(
            errs("struct Wrap<T> { T value; } struct A { Wrap<B> w; } struct B { A a; }"),
            vec!["type 'A' has infinite size", "type 'B' has infinite size"]
        );
    }

    #[test]
    fn checks_m3_constrained_calls_on_temporary_receivers() {
        ok("T pass<T: Ordered>(take T x) { return x; } bool check<T: Ordered>(take T a, take T b) { return pass(a).less(b); }");
        ok("T pass<T: Ordered>(take T x) { return x; } bool check<T: Ordered>(take T a, take T b) { return less(pass(a), b); }");
    }

    #[test]
    fn m3_call_and_operator_diagnostics_report_exact_spans() {
        let src = "// αβγ\r\nvoid f<T: Copyable>() {}\r\nint main() {\r\n    f();\r\n    return 0;\r\n}\r\n";
        assert_eq!(
            diag_positions(src),
            vec![(
                4,
                5,
                "cannot infer type parameter 'T' in call to 'f'".to_string()
            )]
        );
        let src = "// αβγ\r\nstruct Point { int x; }\r\nint main() {\r\n    Point p = { 1 };\r\n    bool b = p < p;\r\n    return 0;\r\n}\r\n";
        assert_eq!(
            diag_positions(src),
            vec![(5, 14, "cannot apply '<' to Point and Point".to_string())]
        );
    }

    fn check_info(src: &str) -> CheckInfo {
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let program = crate::prelude::merge(program);
        check_with_info(&program).unwrap()
    }

    #[test]
    fn checks_m4_try_propagation_and_fail_typing() {
        ok("Result<int, string> parse() { return Error(\"bad\"); } Result<int, string> f() { int n = try parse(); return Ok(n); }");
        assert_eq!(
            errs("int f(Result<int, string> r) { int n = try r; return n; }"),
            vec!["try without catch requires a function returning Result"]
        );
        assert_eq!(
            errs("Result<int, string> f(Result<int, int> r) { int n = try r; return Ok(n); }"),
            vec!["try error type int does not match function 'f' error type string"]
        );
        assert_eq!(
            errs("Result<int, string> f() { int n = try 5; return Ok(n); }"),
            vec!["try operand must have type Result, found int"]
        );
        assert_eq!(
            errs("int f() { try 5; return 0; }"),
            vec!["try operand must have type Result, found int"]
        );
        ok("Result<int, string> f(bool b) { if (b) { fail \"no\"; } return Ok(1); }");
        ok("Result<int, string> f() { fail \"no\"; }");
        assert_eq!(
            errs("int f() { fail \"x\"; }"),
            vec!["fail is only allowed in a function returning Result"]
        );
        assert_eq!(
            errs("Result<int, string> f() { fail 1; }"),
            vec!["fail expression must have error type string, found int"]
        );
        ok("Result<int, string> f(Result<int, string> r) { while (true) { int n = try r; return Ok(n); } return Error(\"e\"); }");
        ok("Result<int, string> f(Result<int, string> r) { int n = try r catch e { fail e; }; return Ok(n); }");
    }

    #[test]
    fn checks_m4_try_catch_binding_and_fallback_rules() {
        ok("void consume(take string s) {} int f(Result<int, string> r) { int n = try r catch err { print_string(err); err = \"other\"; consume(err); return 8080; }; return n; }");
        ok("int f(Result<int, string> r) { int n = try r catch e { return 1; }; return n; }");
        assert_eq!(
            errs("int f(Result<int, string> r) { int n = try r catch e { print_string(e); }; return n; }"),
            vec!["catch block must return a fallback value or diverge"]
        );
        assert_eq!(
            errs("int f(Result<int, string> r) { int n = try r catch e { return; }; return n; }"),
            vec!["catch fallback must return a value of type int"]
        );
        assert_eq!(
            errs("int f(Result<int, string> r) { int n = try r catch e { return \"x\"; }; return n; }"),
            vec!["catch fallback must return int, found string"]
        );
        ok("int f(Result<int, string> r) { try r catch e { print_string(e); }; return 0; }");
        ok("int f(Result<int, string> r) { try r catch e { return; }; return 0; }");
        assert_eq!(
            errs("int f(Result<int, string> r) { try r catch e { return 1; }; return 0; }"),
            vec!["catch fallback cannot return a value when try/catch result is unused"]
        );
        assert_eq!(
            errs("int f(Result<int, string> r) { try r catch e { return; }; }"),
            vec!["missing return in function 'f'"]
        );
        ok("Result<int, string> f(Result<int, string> r) { int n = try r catch e { fail e; }; return Ok(n); }");
        ok("Result<int, string> f(Result<int, string> r, bool c) { int n = try r catch e { if (c) { return 1; } else { fail e; } }; return Ok(n); }");
        assert_eq!(
            errs("int f(Result<int, string> r, bool c) { int n = try r catch e { if (c) { return 1; } }; return n; }"),
            vec!["catch block must return a fallback value or diverge"]
        );
        ok("int f(Result<int, string> r) { int n = try r catch e { { if (true) { while (true) { return 3; } } return 4; } }; return n; }");
        ok("int f(Result<int, string> r) { int n = try r catch e { int x = 1; switch x { case 1: return 3; default: return 4; } }; return n; }");
        assert_eq!(
            errs("int f(Result<int, string> r) { int n = try r catch e { print_string(e); return 0; }; print_string(e); return n; }"),
            vec!["undefined variable 'e'"]
        );
        assert_eq!(
            errs("void consume(take string s) {} int f(Result<int, string> r) { int n = try r catch e { consume(e); print_string(e); return 0; }; return n; }"),
            vec!["use of moved value 'e'"]
        );
        ok("void consume(take string s) {} int f(Result<int, string> r) { int n = try r catch e { consume(e); e = \"x\"; print_string(e); return 0; }; return n; }");
    }

    #[test]
    fn checks_m4_nested_try_catch_and_control_flow() {
        ok("Result<int, string> inner() { return Error(\"x\"); } int f(Result<int, string> r) { int n = try r catch e { int m = try inner() catch e2 { return 2; }; return m; }; return n; }");
        ok("Result<int, string> inner() { return Error(\"x\"); } Result<int, string> f(Result<int, string> r) { int n = try r catch e { int m = try inner() catch e2 { fail e2; }; return m; }; return Ok(n); }");
        ok("Result<int, int> inner_int() { return Error(0); } int f(Result<int, string> r) { int n = try r catch e { return try inner_int() catch e2 { return e2; }; }; return n; }");
        ok("int f(Result<int, string> r) { int n = try r catch e { while (true) { if (true) { return 3; } return 4; } return 5; }; return n; }");
        assert_eq!(
            errs("int f(Result<int, string> r) { int n = try r catch e { int m = try 5 catch e2 { return 0; }; return m; }; return n; }"),
            vec!["try operand must have type Result, found int"]
        );
    }

    #[test]
    fn checks_m4_catch_moves_and_try_operand_consumption() {
        ok("int g(Result<int, string> r) { int a = try r catch e { return 0; }; int b = try r catch e { return 1; }; return a + b; }");
        assert_eq!(
            errs("struct F { int id; } void drop(inout F f) {} void consume(take F f) {} void consume_result(take Result<F, string> r) {} int f(take Result<F, string> r) { F x = try r catch e { return F { 0 }; }; consume(x); consume_result(r); return 0; }"),
            vec!["use of moved value 'r'"]
        );
        assert_eq!(
            errs("struct F { int id; } void drop(inout F f) {} void consume(take F f) {} int f(Result<int, string> r) { F x = F { 1 }; int n = try r catch e { consume(x); return 0; }; return x.id; }"),
            vec!["use of moved value 'x'"]
        );
        ok("struct F { int id; } void drop(inout F f) {} void consume(take F f) {} Result<int, string> f(Result<int, string> r) { F x = F { 1 }; int n = try r catch e { consume(x); fail e; }; return Ok(x.id + n); }");
        ok("Result<T, E> prop<T, E>(take Result<T, E> r) { T v = try r; return Ok(v); }");
        assert_eq!(
            errs("Result<T, E> prop<T, E>(Result<T, E> r) { T v = try r; return Ok(v); }"),
            vec!["cannot copy value of type 'Result<T, E>' without 'Copyable' constraint"]
        );
        ok("Result<T, E> prop<T: Copyable, E: Copyable>(Result<T, E> r) { T v = try r; return Ok(v); }");
    }

    #[test]
    fn checks_m4_generic_result_errors() {
        ok("Result<T, E> id_result<T, E>(take Result<T, E> r) { T v = try r; return Ok(v); }");
        assert_eq!(
            errs("Result<T, E> bad<T, E>(take Result<T, string> r) { T v = try r; return Ok(v); }"),
            vec!["try error type string does not match function 'bad' error type E"]
        );
        ok("Result<T, E> failer<T, E>(take E e) { fail e; }");
        assert_eq!(
            errs("Result<T, E> bad<T, E>(take T x) { fail x; }"),
            vec!["fail expression must have error type E, found T"]
        );
    }

    #[test]
    fn checks_m4_try_info_annotations() {
        let info = check_info(
            "int f(Result<int, string> r) { int n = try r catch e { return 1; }; return n; }",
        );
        assert_eq!(info.try_infos.len(), 1);
        let ti = info.try_infos.values().next().unwrap();
        assert_eq!(
            ti.operand_ty,
            Type::Generic {
                name: "Result".into(),
                args: vec![Type::Int, Type::String]
            }
        );
        assert_eq!(ti.success_ty, Type::Int);
        assert_eq!(ti.error_ty, Type::String);
        assert!(ti.used);
        let info = check_info(
            "int f(Result<int, string> r) { try r catch e { print_string(e); }; return 0; }",
        );
        assert!(!info.try_infos.values().next().unwrap().used);
    }

    fn return_modes(src: &str) -> Vec<ReturnMode> {
        let info = check_info(src);
        let mut entries: Vec<_> = info.return_modes.into_iter().collect();
        entries.sort_by_key(|(k, _)| *k);
        entries.into_iter().map(|(_, m)| m).collect()
    }

    #[test]
    fn checks_m4_bare_return_result_sugar() {
        ok("Result<int, string> f() { return 7; }");
        assert_eq!(
            return_modes("Result<int, string> f() { return 7; }"),
            vec![ReturnMode::ResultSuccess]
        );
        ok("Result<int, string> f() { return \"oops\"; }");
        assert_eq!(
            return_modes("Result<int, string> f() { return \"oops\"; }"),
            vec![ReturnMode::ResultError]
        );
        ok("Result<int, string> f() { return Ok(7); }");
        assert_eq!(
            return_modes("Result<int, string> f() { return Ok(7); }"),
            vec![ReturnMode::Plain]
        );
        ok("Result<int, string> f() { return Result.Ok(7); }");
        ok("Result<int, string> f() { return Error(\"e\"); }");
        ok("Result<int, string> f() { return Result.Error(\"e\"); }");
        ok("Result<int, string> parse() { return Error(\"e\"); } Result<int, string> f() { return parse(); }");
        assert_eq!(
            return_modes("Result<int, string> parse() { return Error(\"e\"); } Result<int, string> f() { return parse(); }"),
            vec![ReturnMode::Plain, ReturnMode::Plain]
        );
        let info = check_info("Result<int, string> f(Result<int, string> r) { return r; }");
        assert_eq!(info.return_modes.values().next(), Some(&ReturnMode::Plain));
    }

    #[test]
    fn checks_m4_bare_return_ambiguity_and_explicit_constructors() {
        assert_eq!(
            errs("Result<int, int> f(int x) { return x; }"),
            vec!["ambiguous return value: expression could be success type 'int' or error type 'int'; use 'Ok(...)' or 'Error(...)'"]
        );
        ok("Result<int, int> f(int x) { return Ok(x); }");
        ok("Result<int, int> f(int x) { return Error(x); }");
        assert_eq!(
            errs("struct P { int x; } Result<P, P> f(P p) { return p; }"),
            vec!["ambiguous return value: expression could be success type 'P' or error type 'P'; use 'Ok(...)' or 'Error(...)'"]
        );
        ok("struct P { int x; } Result<P, P> f(P p) { return Ok(p); }");
        assert_eq!(
            errs("Result<T, T> f<T>(take T x) { return x; }"),
            vec!["ambiguous return value: expression could be success type 'T' or error type 'T'; use 'Ok(...)' or 'Error(...)'"]
        );
        ok("Result<T, T> f<T>(take T x) { return Ok(x); }");
        ok("Result<T, E> f<T, E>(take T x, take E e) { return x; }");
        assert_eq!(
            return_modes("Result<T, E> f<T, E>(take T x, take E e) { return x; }"),
            vec![ReturnMode::ResultSuccess]
        );
        ok("Result<T, E> g<T, E>(take T x, take E e) { return e; }");
        assert_eq!(
            return_modes("Result<T, E> g<T, E>(take T x, take E e) { return e; }"),
            vec![ReturnMode::ResultError]
        );
    }

    #[test]
    fn checks_m4_bare_return_nested_result_and_wrong_types() {
        ok("Result<Result<int, string>, string> f(Result<int, string> inner) { return inner; }");
        assert_eq!(
            return_modes("Result<Result<int, string>, string> f(Result<int, string> inner) { return inner; }"),
            vec![ReturnMode::ResultSuccess]
        );
        ok("Result<Result<int, string>, string> f() { return Ok(Ok(1)); }");
        assert_eq!(
            errs("Result<Result<int, string>, string> f() { return Ok(1); }"),
            vec!["argument 1 of variant 'Ok' expects Result<int, string>, found int"]
        );
        assert_eq!(
            errs("Result<Result<int, string>, Result<int, string>> f(Result<int, string> r) { return r; }"),
            vec!["ambiguous return value: expression could be success type 'Result<int, string>' or error type 'Result<int, string>'; use 'Ok(...)' or 'Error(...)'"]
        );
        ok("Result<Result<int, string>, Result<int, string>> f(Result<int, string> r) { return Ok(r); }");
        ok("Result<Result<int, string>, Result<int, string>> f(Result<int, string> r) { return Error(r); }");
        assert_eq!(
            errs("Result<int, string> f(bool b) { return b; }"),
            vec!["return expression must have success type 'int' or error type 'string', found 'bool'"]
        );
        assert_eq!(
            errs("Result<int, string> f() { return; }"),
            vec!["missing value in return of function 'f'"]
        );
        assert_eq!(
            errs("int f() { return true; }"),
            vec!["function 'f' returns int, found bool"]
        );
        assert_eq!(
            errs("struct F { int id; } void drop(inout F f) {} Result<F, string> f(F x) { return x; }"),
            vec!["cannot move out of read-only parameter 'x'"]
        );
        ok("struct F { int id; } void drop(inout F f) {} Result<F, string> f(take F x) { return x; }");
        ok("Result<int, string> f(Result<int, string> r) { int n = try r catch e { return 3; }; return n; }");
        assert_eq!(
            return_modes("Result<int, string> f(Result<int, string> r) { int n = try r catch e { return 3; }; return n; }"),
            vec![ReturnMode::ResultSuccess]
        );
    }

    #[test]
    fn checks_m4_bare_return_diagnostics_report_exact_spans() {
        let src = "// αβγ\r\nResult<int, string> f() {\r\n    return true;\r\n}\r\n";
        assert_eq!(
            diag_positions(src),
            vec![(
                3,
                5,
                "return expression must have success type 'int' or error type 'string', found 'bool'".to_string()
            )]
        );
        let src = "// αβγ\r\nResult<int, int> f(int x) {\r\n    return x;\r\n}\r\n";
        assert_eq!(
            diag_positions(src),
            vec![(
                3,
                5,
                "ambiguous return value: expression could be success type 'int' or error type 'int'; use 'Ok(...)' or 'Error(...)'".to_string()
            )]
        );
    }

    #[test]
    fn checks_m4_error_diagnostics_report_exact_spans() {
        let src = "// αβγ\r\nResult<int, int> g() { return Ok(1); }\r\nResult<int, string> f() {\r\n    int n = try g();\r\n    return Ok(n);\r\n}\r\n";
        assert_eq!(
            diag_positions(src),
            vec![(
                4,
                13,
                "try error type int does not match function 'f' error type string".to_string()
            )]
        );
        let src = "// αβγ\r\nint main() {\r\n    fail \"x\";\r\n    return 0;\r\n}\r\n";
        assert_eq!(
            diag_positions(src),
            vec![(
                3,
                5,
                "fail is only allowed in a function returning Result".to_string()
            )]
        );
        let src = "// αβγ\r\nResult<int, string> g() { return Error(\"e\"); }\r\nint f(Result<int, string> r) {\r\n    int n = try r catch e {\r\n        return \"x\";\r\n    };\r\n    return n;\r\n}\r\n";
        assert_eq!(
            diag_positions(src),
            vec![(
                5,
                9,
                "catch fallback must return int, found string".to_string()
            )]
        );
    }
}
