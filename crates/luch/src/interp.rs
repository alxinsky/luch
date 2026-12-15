use std::collections::HashMap;

use crate::ast::*;
use crate::builtins::{self, Builtin};
use crate::check::{CheckInfo, ReturnMode};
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
        type_name: String,
        type_args: Vec<Type>,
        fields: Vec<(String, Option<Value>)>,
    },
    Enum {
        type_name: String,
        type_args: Vec<Type>,
        variant: String,
        payload: Vec<Option<Value>>,
    },
    Moved {
        name: String,
    },
    Unit,
}

#[derive(Clone, Debug)]
enum PlaceStep {
    Field(usize),
    Payload(usize),
}

#[derive(Clone, Debug)]
struct PlaceRef {
    slot: usize,
    path: Vec<PlaceStep>,
}

#[derive(Clone, Debug)]
enum BindingRef {
    Owned(usize),
    ReadOnly(usize),
    Borrowed { place: PlaceRef, mutable: bool },
}

#[derive(Clone, Debug)]
struct VarBinding {
    binding: BindingRef,
    ty: Type,
}

#[derive(Debug)]
struct Scope {
    vars: HashMap<String, VarBinding>,
    owned: Vec<usize>,
    read_only: Vec<usize>,
}

impl Scope {
    fn new() -> Self {
        Scope {
            vars: HashMap::new(),
            owned: Vec::new(),
            read_only: Vec::new(),
        }
    }
}

enum CallArg {
    Owned(Value),
    BorrowRead(PlaceRef),
    BorrowMut(PlaceRef),
}

enum BindingMode {
    Owned,
    ReadOnly,
}

struct MatchBinding {
    name: String,
    value: Value,
    ty: Type,
    mode: BindingMode,
}

enum Trap {
    Runtime(Diagnostic),
    Return(Value),
    Fail(Value),
    CatchReturn(Value),
}

impl From<Diagnostic> for Trap {
    fn from(diag: Diagnostic) -> Self {
        Trap::Runtime(diag)
    }
}

#[derive(Clone)]
struct CatchRuntime {
    fallback_ty: Option<Type>,
}

enum ResultPayload {
    Ok(Value),
    Error(Value),
}

#[derive(Clone)]
struct Frame {
    type_args: HashMap<String, Type>,
    witnesses: HashMap<(Type, String), WitnessTable>,
}

#[derive(Clone)]
struct WitnessTable {
    methods: HashMap<String, WitnessTarget>,
}

#[derive(Clone)]
enum WitnessTarget {
    Builtin(WitnessBuiltin),
    Function {
        name: String,
        type_args: HashMap<String, Type>,
    },
}

#[derive(Clone, Copy)]
enum WitnessBuiltin {
    Equal,
    Less,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

pub fn run(program: &Program) -> Result<RunResult, Diagnostic> {
    run_with_info(program, &CheckInfo::default())
}

pub fn run_with_info(program: &Program, info: &CheckInfo) -> Result<RunResult, Diagnostic> {
    let program = program.clone();
    let info = info.clone();
    let handle = std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || run_inner(&program, &info))
        .map_err(|_| runtime_error(Span::new(0, 0), "cannot start interpreter"))?;
    handle
        .join()
        .map_err(|_| runtime_error(Span::new(0, 0), "interpreter panicked"))?
}

fn run_inner(program: &Program, info: &CheckInfo) -> Result<RunResult, Diagnostic> {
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

    let mut functions: HashMap<&str, &Function> = HashMap::new();
    let mut drops: HashMap<&str, &Function> = HashMap::new();
    for f in &program.functions {
        if f.name == "drop" {
            if let Some(p) = f.params.first() {
                if let Type::Named(name) = &p.ty {
                    drops.insert(name.as_str(), f);
                }
            }
            continue;
        }
        functions.insert(f.name.as_str(), f);
    }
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
    let mut interfaces: HashMap<&str, &InterfaceDecl> = HashMap::new();
    for decl in &program.interfaces {
        interfaces.insert(decl.name.as_str(), decl);
    }
    let mut interp = Interpreter {
        functions,
        drops,
        structs,
        enums,
        interfaces,
        info,
        output: String::new(),
        depth: 0,
        current_ret: None,
        slots: Vec::new(),
        temps: Vec::new(),
        frames: Vec::new(),
        catch_stack: Vec::new(),
        next_infer: 0,
        infer_subst: HashMap::new(),
    };
    let value = interp
        .call_function(main_fn, Vec::new(), Span::new(0, 0))
        .map_err(trap_to_diagnostic)?;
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
    drops: HashMap<&'a str, &'a Function>,
    structs: HashMap<&'a str, &'a StructDecl>,
    enums: HashMap<&'a str, &'a EnumDecl>,
    interfaces: HashMap<&'a str, &'a InterfaceDecl>,
    info: &'a CheckInfo,
    output: String,
    depth: usize,
    current_ret: Option<Type>,
    slots: Vec<Option<Value>>,
    temps: Vec<usize>,
    frames: Vec<Frame>,
    catch_stack: Vec<CatchRuntime>,
    next_infer: u32,
    infer_subst: HashMap<u32, Type>,
}

impl<'a> Interpreter<'a> {
    fn is_copyable(&self, ty: &Type) -> bool {
        let mut visiting = std::collections::HashSet::new();
        self.is_copyable_inner(ty, &mut visiting)
    }

    fn is_copyable_inner(
        &self,
        ty: &Type,
        visiting: &mut std::collections::HashSet<String>,
    ) -> bool {
        match ty {
            Type::Int | Type::Bool | Type::String => true,
            Type::Void | Type::SelfType | Type::Infer(_) => false,
            Type::Generic { name, args } => self.is_copyable_named(name, args, visiting),
            Type::Named(name) => self.is_copyable_named(name, &[], visiting),
        }
    }

    fn is_copyable_named(
        &self,
        name: &str,
        args: &[Type],
        visiting: &mut std::collections::HashSet<String>,
    ) -> bool {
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
                    .all(|f| self.is_copyable_inner(&subst_type_runtime(&f.ty, &map), visiting))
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
                        .all(|f| self.is_copyable_inner(&subst_type_runtime(&f.ty, &map), visiting))
                })
            }
        } else {
            false
        };
        visiting.remove(&key);
        result
    }

    fn fresh_infer(&mut self) -> Type {
        let id = self.next_infer;
        self.next_infer += 1;
        Type::Infer(id)
    }

    fn resolve_infer(&self, ty: &Type) -> Type {
        resolve_infer_with_runtime(ty, &self.infer_subst)
    }

    fn has_infer(&self, ty: &Type) -> bool {
        has_infer_type_runtime(ty)
    }

    fn unify_types(&mut self, template: &Type, actual: &Type) -> bool {
        unify_types_with_runtime(template, actual, &mut self.infer_subst)
    }

    fn resolve_type(&self, ty: &Type) -> Type {
        match self.frames.last() {
            Some(frame) => subst_type_runtime(ty, &frame.type_args),
            None => ty.clone(),
        }
    }

    fn runtime_type_of_value(value: &Value) -> Option<Type> {
        match value {
            Value::Int(_) => Some(Type::Int),
            Value::Bool(_) => Some(Type::Bool),
            Value::Str(_) => Some(Type::String),
            Value::Unit => Some(Type::Void),
            Value::Struct {
                type_name,
                type_args,
                ..
            } => Some(make_type_runtime(type_name, type_args.clone())),
            Value::Enum {
                type_name,
                type_args,
                ..
            } => Some(make_type_runtime(type_name, type_args.clone())),
            Value::Moved { .. } => None,
        }
    }

    fn resolve_value_infer(&self, value: Value) -> Value {
        match value {
            Value::Struct {
                type_name,
                type_args,
                fields,
            } => Value::Struct {
                type_name,
                type_args: type_args.iter().map(|t| self.resolve_infer(t)).collect(),
                fields: fields
                    .into_iter()
                    .map(|(n, v)| (n, v.map(|v| self.resolve_value_infer(v))))
                    .collect(),
            },
            Value::Enum {
                type_name,
                type_args,
                variant,
                payload,
            } => Value::Enum {
                type_name,
                type_args: type_args.iter().map(|t| self.resolve_infer(t)).collect(),
                variant,
                payload: payload
                    .into_iter()
                    .map(|v| v.map(|v| self.resolve_value_infer(v)))
                    .collect(),
            },
            other => other,
        }
    }

    fn is_generic_type_name(&self, name: &str) -> Option<usize> {
        self.structs
            .get(name)
            .map(|s| s.type_params.len())
            .or_else(|| self.enums.get(name).map(|e| e.type_params.len()))
    }

    fn struct_parts(&self, ty: &Type) -> Option<(String, Vec<Type>, &'a StructDecl)> {
        match ty {
            Type::Named(name) => self
                .structs
                .get(name.as_str())
                .map(|s| (name.clone(), Vec::new(), *s)),
            Type::Generic { name, args } => self
                .structs
                .get(name.as_str())
                .map(|s| (name.clone(), args.clone(), *s)),
            _ => None,
        }
    }

    fn enum_parts(&self, ty: &Type) -> Option<(String, Vec<Type>, &'a EnumDecl)> {
        match ty {
            Type::Named(name) => self
                .enums
                .get(name.as_str())
                .map(|e| (name.clone(), Vec::new(), *e)),
            Type::Generic { name, args } => self
                .enums
                .get(name.as_str())
                .map(|e| (name.clone(), args.clone(), *e)),
            _ => None,
        }
    }

    fn subst_map_for(&self, params: &[TypeParamDecl], args: &[Type]) -> HashMap<String, Type> {
        params
            .iter()
            .zip(args.iter())
            .map(|(p, a)| (p.name.clone(), a.clone()))
            .collect()
    }

    fn infer_generic_type_args(
        &mut self,
        func: &'a Function,
        arg_types: &[Type],
        expected_ret: Option<&Type>,
    ) -> Option<HashMap<String, Type>> {
        if func.params.len() != arg_types.len() {
            return None;
        }
        let mut map = HashMap::new();
        for p in &func.type_params {
            map.insert(p.name.clone(), self.fresh_infer());
        }
        let inst_params: Vec<Type> = func
            .params
            .iter()
            .map(|p| subst_type_runtime(&p.ty, &map))
            .collect();
        for (inst, actual) in inst_params.iter().zip(arg_types.iter()) {
            if !self.unify_types(inst, actual) {
                return None;
            }
        }
        if let Some(ret) = expected_ret {
            let inst_ret = subst_type_runtime(&func.ret, &map);
            if !self.unify_types(&inst_ret, ret) {
                return None;
            }
        }
        let mut out = HashMap::new();
        for p in &func.type_params {
            let tmpl = map.get(&p.name).cloned().unwrap_or(Type::Void);
            let resolved = self.resolve_infer(&tmpl);
            if self.has_infer(&resolved) {
                return None;
            }
            out.insert(p.name.clone(), resolved);
        }
        Some(out)
    }

    fn resolve_witness_table(&mut self, ty: &Type, interface: &str) -> Option<WitnessTable> {
        let decl = *self.interfaces.get(interface)?;
        let mut methods = HashMap::new();
        for method in &decl.methods {
            if let Some(builtin) = builtin_witness_target(ty, interface, &method.name) {
                methods.insert(method.name.clone(), WitnessTarget::Builtin(builtin));
                continue;
            }
            let func = *self.functions.get(method.name.as_str())?;
            let expected_params: Vec<Type> = method
                .params
                .iter()
                .map(|p| subst_self_runtime(&p.ty, ty))
                .collect();
            let expected_ret = subst_self_runtime(&method.ret, ty);
            let type_args = if func.type_params.is_empty() {
                let conventions_ok = func
                    .params
                    .iter()
                    .zip(method.params.iter())
                    .all(|(a, b)| a.convention == b.convention);
                if !conventions_ok || func.params.len() != expected_params.len() {
                    return None;
                }
                HashMap::new()
            } else {
                let conventions_ok = func
                    .params
                    .iter()
                    .zip(method.params.iter())
                    .all(|(a, b)| a.convention == b.convention);
                if !conventions_ok {
                    return None;
                }
                self.infer_generic_type_args(func, &expected_params, Some(&expected_ret))?
            };
            methods.insert(
                method.name.clone(),
                WitnessTarget::Function {
                    name: method.name.clone(),
                    type_args,
                },
            );
        }
        Some(WitnessTable { methods })
    }

    fn lookup_witness_method(&self, ty: &Type, method: &str) -> Option<WitnessTarget> {
        let frame = self.frames.last()?;
        for ((key_ty, _), table) in &frame.witnesses {
            if key_ty == ty {
                if let Some(target) = table.methods.get(method) {
                    return Some(target.clone());
                }
            }
        }
        None
    }

    fn frame_has_witness_method(&self, method: &str) -> bool {
        let Some(frame) = self.frames.last() else {
            return false;
        };
        frame
            .witnesses
            .values()
            .any(|table| table.methods.contains_key(method))
    }

    fn prepare_first_arg_for_witness(
        &mut self,
        expr: &Expr,
        method: &str,
        scopes: &mut Vec<Scope>,
    ) -> Result<(Option<PlaceRef>, Option<WitnessTarget>, bool), Trap> {
        if let Some(place) = self.place_of_expr(expr, None, scopes) {
            if let Some(value) = self.get_at(&place) {
                if let Some(ty) = Self::runtime_type_of_value(value) {
                    let target = self.lookup_witness_method(&ty, method);
                    return Ok((Some(place), target, false));
                }
            }
            return Ok((None, None, false));
        }
        if !self.frame_has_witness_method(method) {
            return Ok((None, None, false));
        }
        let value = self.eval_expr(expr, None, scopes)?;
        let temp = self.alloc_temp(value);
        let ty = {
            let value = self
                .get_at(&temp)
                .ok_or_else(|| internal_error(expr_span(expr)))?;
            Self::runtime_type_of_value(value).ok_or_else(|| internal_error(expr_span(expr)))?
        };
        let target = self.lookup_witness_method(&ty, method);
        Ok((Some(temp), target, true))
    }

    fn eval_builtin_witness(
        &mut self,
        op: WitnessBuiltin,
        left: Value,
        right: Value,
        span: Span,
    ) -> Result<Value, Trap> {
        match op {
            WitnessBuiltin::Equal => Ok(Value::Bool(values_equal(&left, &right))),
            WitnessBuiltin::Less => match (&left, &right) {
                (Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a < b)),
                _ => Err(trap_internal(span)),
            },
            WitnessBuiltin::Add
            | WitnessBuiltin::Sub
            | WitnessBuiltin::Mul
            | WitnessBuiltin::Div
            | WitnessBuiltin::Rem => {
                let (a, b) = match (&left, &right) {
                    (Value::Int(a), Value::Int(b)) => (*a, *b),
                    _ => return Err(trap_internal(span)),
                };
                let result = match op {
                    WitnessBuiltin::Add => a.checked_add(b),
                    WitnessBuiltin::Sub => a.checked_sub(b),
                    WitnessBuiltin::Mul => a.checked_mul(b),
                    WitnessBuiltin::Div => {
                        if b == 0 {
                            return Err(trap_runtime(span, "division by zero"));
                        }
                        a.checked_div(b)
                    }
                    WitnessBuiltin::Rem => {
                        if b == 0 {
                            return Err(trap_runtime(span, "remainder by zero"));
                        }
                        a.checked_rem(b)
                    }
                    _ => return Err(trap_internal(span)),
                };
                match result {
                    Some(n) => Ok(Value::Int(n)),
                    None => Err(trap_runtime(span, "integer overflow")),
                }
            }
        }
    }

    fn invoke_witness_target_first_place(
        &mut self,
        target: &WitnessTarget,
        first_place: PlaceRef,
        rest_args: &[&Expr],
        span: Span,
        scopes: &mut Vec<Scope>,
    ) -> Result<Value, Trap> {
        match target {
            WitnessTarget::Builtin(op) => {
                if rest_args.len() != 1 {
                    return Err(trap_internal(span));
                }
                let left = self
                    .get_cloned_at(&first_place)
                    .ok_or_else(|| internal_error(span))?;
                let right = self.eval_expr(rest_args[0], None, scopes)?;
                self.eval_builtin_witness(*op, left, right, span)
            }
            WitnessTarget::Function { name, type_args } => {
                let func = *self
                    .functions
                    .get(name.as_str())
                    .ok_or_else(|| internal_error(span))?;
                let call_args = self.prepare_call_args_with_first_place(
                    func,
                    type_args,
                    first_place,
                    rest_args,
                    span,
                    scopes,
                )?;
                self.call_function_with_type_args(func, call_args, span, type_args.clone())
            }
        }
    }

    fn resolve_operator_target(
        &mut self,
        left_ty: &Type,
        right_ty: &Type,
        method: &str,
        expected_ret: &Type,
    ) -> Option<WitnessTarget> {
        if let Some(target) = self.lookup_witness_method(left_ty, method) {
            return Some(target);
        }
        let func = *self.functions.get(method)?;
        if func.type_params.is_empty() {
            return Some(WitnessTarget::Function {
                name: method.to_string(),
                type_args: HashMap::new(),
            });
        }
        let type_args = self.infer_generic_type_args(
            func,
            &[left_ty.clone(), right_ty.clone()],
            Some(expected_ret),
        )?;
        Some(WitnessTarget::Function {
            name: method.to_string(),
            type_args,
        })
    }

    fn eval_operand_place(
        &mut self,
        expr: &Expr,
        scopes: &mut Vec<Scope>,
    ) -> Result<PlaceRef, Trap> {
        if let Some(place) = self.ensure_place(expr, None, scopes)? {
            if self.get_at(&place).is_some() {
                return Ok(place);
            }
            return Err(trap_internal(expr_span(expr)));
        }
        let value = self.eval_expr(expr, None, scopes)?;
        Ok(self.alloc_temp(value))
    }

    fn alloc_slot(&mut self, value: Option<Value>) -> usize {
        let id = self.slots.len();
        self.slots.push(value);
        id
    }

    fn alloc_temp(&mut self, value: Value) -> PlaceRef {
        let id = self.alloc_slot(Some(value));
        self.temps.push(id);
        PlaceRef {
            slot: id,
            path: Vec::new(),
        }
    }

    fn get_at(&self, place: &PlaceRef) -> Option<&Value> {
        get_at_slots(&self.slots, place.slot, &place.path)
    }

    fn get_cloned_at(&self, place: &PlaceRef) -> Option<Value> {
        self.get_at(place).cloned()
    }

    fn take_at(&mut self, place: &PlaceRef) -> Option<Value> {
        take_at_slots(&mut self.slots, place.slot, &place.path)
    }

    fn put_at(&mut self, place: &PlaceRef, value: Value) -> Result<(), Trap> {
        if place.path.is_empty() {
            if let Some(slot) = self.slots.get_mut(place.slot) {
                *slot = Some(value);
                return Ok(());
            }
            return Err(trap_internal(Span::new(0, 0)));
        }
        let Some(root) = self.slots.get_mut(place.slot) else {
            return Err(trap_internal(Span::new(0, 0)));
        };
        if put_into_option(root, &place.path, value) {
            Ok(())
        } else {
            Err(trap_internal(Span::new(0, 0)))
        }
    }

    fn drop_temps_since(&mut self, checkpoint: usize) -> Result<(), Trap> {
        while self.temps.len() > checkpoint {
            let id = self.temps.pop().unwrap();
            if let Some(value) = self.slots.get_mut(id).and_then(|s| s.take()) {
                self.drop_value(value)?;
            }
        }
        Ok(())
    }

    fn pop_scope(&mut self, scopes: &mut Vec<Scope>) -> Result<(), Trap> {
        let scope = match scopes.pop() {
            Some(s) => s,
            None => return Err(trap_internal(Span::new(0, 0))),
        };
        for id in scope.owned.into_iter().rev() {
            if let Some(value) = self.slots.get_mut(id).and_then(|s| s.take()) {
                self.drop_value(value)?;
            }
        }
        for id in scope.read_only {
            if let Some(slot) = self.slots.get_mut(id) {
                *slot = None;
            }
        }
        Ok(())
    }

    fn discard_scope(&mut self, scopes: &mut Vec<Scope>) {
        if let Some(scope) = scopes.pop() {
            for id in scope.owned.into_iter().chain(scope.read_only) {
                if let Some(slot) = self.slots.get_mut(id) {
                    *slot = None;
                }
            }
        }
    }

    fn drop_value(&mut self, value: Value) -> Result<(), Trap> {
        match value {
            Value::Struct {
                type_name,
                type_args,
                fields,
            } => {
                if let Some(drop_fn) = self.drops.get(type_name.as_str()).copied() {
                    let slot = self.alloc_slot(Some(Value::Struct {
                        type_name: type_name.clone(),
                        type_args,
                        fields,
                    }));
                    let place = PlaceRef {
                        slot,
                        path: Vec::new(),
                    };
                    let result =
                        self.call_function(drop_fn, vec![CallArg::BorrowMut(place)], drop_fn.span);
                    if let Err(err) = result {
                        if let Some(slot) = self.slots.get_mut(slot) {
                            *slot = None;
                        }
                        return Err(err);
                    }
                    let updated = self.slots.get_mut(slot).and_then(|s| s.take());
                    match updated {
                        Some(Value::Struct { fields, .. }) => {
                            for (_, field) in fields.into_iter().rev() {
                                if let Some(value) = field {
                                    self.drop_value(value)?;
                                }
                            }
                            Ok(())
                        }
                        _ => Err(trap_internal(drop_fn.span)),
                    }
                } else {
                    for (_, field) in fields.into_iter().rev() {
                        if let Some(value) = field {
                            self.drop_value(value)?;
                        }
                    }
                    Ok(())
                }
            }
            Value::Enum {
                type_name,
                type_args,
                variant,
                payload,
            } => {
                if let Some(drop_fn) = self.drops.get(type_name.as_str()).copied() {
                    let slot = self.alloc_slot(Some(Value::Enum {
                        type_name: type_name.clone(),
                        type_args,
                        variant: variant.clone(),
                        payload,
                    }));
                    let place = PlaceRef {
                        slot,
                        path: Vec::new(),
                    };
                    let result =
                        self.call_function(drop_fn, vec![CallArg::BorrowMut(place)], drop_fn.span);
                    if let Err(err) = result {
                        if let Some(slot) = self.slots.get_mut(slot) {
                            *slot = None;
                        }
                        return Err(err);
                    }
                    let updated = self.slots.get_mut(slot).and_then(|s| s.take());
                    match updated {
                        Some(Value::Enum { payload, .. }) => {
                            for field in payload.into_iter().rev() {
                                if let Some(value) = field {
                                    self.drop_value(value)?;
                                }
                            }
                            Ok(())
                        }
                        _ => Err(trap_internal(drop_fn.span)),
                    }
                } else {
                    for field in payload.into_iter().rev() {
                        if let Some(value) = field {
                            self.drop_value(value)?;
                        }
                    }
                    Ok(())
                }
            }
            _ => Ok(()),
        }
    }

    fn place_of_binding(binding: &BindingRef) -> PlaceRef {
        match binding {
            BindingRef::Owned(id) | BindingRef::ReadOnly(id) => PlaceRef {
                slot: *id,
                path: Vec::new(),
            },
            BindingRef::Borrowed { place, .. } => place.clone(),
        }
    }

    fn place_of_expr(
        &self,
        expr: &Expr,
        expected: Option<&Type>,
        scopes: &[Scope],
    ) -> Option<PlaceRef> {
        match expr {
            Expr::Ident(name, _) => {
                if let Some(Type::Named(enum_name)) = expected {
                    if let Some(e) = self.enums.get(enum_name.as_str()) {
                        if e.variants.iter().any(|v| v.name == *name) {
                            return None;
                        }
                    }
                }
                let var = lookup_var_binding(scopes, name)?;
                Some(Self::place_of_binding(&var.binding))
            }
            Expr::Field { object, field, .. } => {
                if let Expr::Ident(base, _) = object.as_ref() {
                    if self.enums.contains_key(base.as_str()) {
                        return None;
                    }
                }
                let mut place = self.place_of_expr(object, None, scopes)?;
                let index = match self.get_at(&place)? {
                    Value::Struct { fields, .. } => {
                        fields.iter().position(|(name, _)| name == field)?
                    }
                    _ => return None,
                };
                place.path.push(PlaceStep::Field(index));
                Some(place)
            }
            _ => None,
        }
    }

    fn place_label(&self, place: &PlaceRef) -> String {
        match place.path.last() {
            Some(PlaceStep::Field(index)) => {
                let mut parent = place.clone();
                parent.path.pop();
                if let Some(Value::Struct { fields, .. }) = self.get_at(&parent) {
                    if let Some((name, _)) = fields.get(*index) {
                        return name.clone();
                    }
                }
                "field".to_string()
            }
            Some(PlaceStep::Payload(_)) => "payload".to_string(),
            None => "value".to_string(),
        }
    }

    fn ensure_place(
        &mut self,
        expr: &Expr,
        expected: Option<&Type>,
        scopes: &mut Vec<Scope>,
    ) -> Result<Option<PlaceRef>, Trap> {
        if let Some(place) = self.place_of_expr(expr, expected, scopes) {
            return Ok(Some(place));
        }
        match expr {
            Expr::Field {
                object,
                field,
                field_span,
                ..
            } => Ok(Some(self.ensure_field_place(
                object,
                field,
                *field_span,
                scopes,
            )?)),
            _ => Ok(None),
        }
    }

    fn ensure_field_place(
        &mut self,
        object: &Expr,
        field: &str,
        field_span: Span,
        scopes: &mut Vec<Scope>,
    ) -> Result<PlaceRef, Trap> {
        let mut base = match self.ensure_place(object, None, scopes)? {
            Some(place) => place,
            None => {
                let value = self.eval_expr(object, None, scopes)?;
                self.alloc_temp(value)
            }
        };
        let index = match self.get_at(&base) {
            Some(Value::Struct { fields, .. }) => fields.iter().position(|(name, _)| name == field),
            Some(Value::Moved { name }) => {
                let name = name.clone();
                return Err(trap_runtime(
                    field_span,
                    &format!("use of moved value '{}'", name),
                ));
            }
            None => {
                let label = self.place_label(&base);
                return Err(trap_runtime(
                    field_span,
                    &format!("use of moved value '{}'", label),
                ));
            }
            _ => None,
        }
        .ok_or_else(|| internal_error(field_span))?;
        base.path.push(PlaceStep::Field(index));
        Ok(base)
    }

    fn call_function(
        &mut self,
        func: &'a Function,
        args: Vec<CallArg>,
        call_span: Span,
    ) -> Result<Value, Trap> {
        self.call_function_with_type_args(func, args, call_span, HashMap::new())
    }

    fn call_function_with_type_args(
        &mut self,
        func: &'a Function,
        args: Vec<CallArg>,
        call_span: Span,
        type_args: HashMap<String, Type>,
    ) -> Result<Value, Trap> {
        if self.depth >= MAX_CALL_DEPTH {
            return Err(trap_runtime(func.span, "stack overflow"));
        }
        if func.params.len() != args.len() {
            return Err(trap_runtime(call_span, "wrong number of arguments"));
        }
        let mut witnesses = HashMap::new();
        for p in &func.type_params {
            if let Some(actual_ty) = type_args.get(&p.name).cloned() {
                for bound in &p.bounds {
                    if bound.name == "Copyable" {
                        continue;
                    }
                    if let Some(table) = self.resolve_witness_table(&actual_ty, &bound.name) {
                        witnesses.insert((actual_ty.clone(), bound.name.clone()), table);
                    }
                }
            }
        }
        self.frames.push(Frame {
            type_args,
            witnesses,
        });
        self.depth += 1;
        let resolved_ret = self.resolve_type(&func.ret);
        let previous_ret = self.current_ret.replace(resolved_ret.clone());
        let saved_catches = std::mem::take(&mut self.catch_stack);
        let mut scopes: Vec<Scope> = Vec::new();
        let mut param_scope = Scope::new();
        let mut setup_error: Option<Trap> = None;
        for (param, arg) in func.params.iter().zip(args.into_iter()) {
            let param_ty = self.resolve_type(&param.ty);
            match param.convention {
                ParamConvention::ReadOnly => {
                    let place = match arg {
                        CallArg::BorrowRead(place) => place,
                        _ => {
                            setup_error = Some(trap_internal(call_span));
                            break;
                        }
                    };
                    param_scope.vars.insert(
                        param.name.clone(),
                        VarBinding {
                            binding: BindingRef::Borrowed {
                                place,
                                mutable: false,
                            },
                            ty: param_ty,
                        },
                    );
                }
                ParamConvention::Inout => {
                    let place = match arg {
                        CallArg::BorrowMut(place) => place,
                        _ => {
                            setup_error = Some(trap_internal(call_span));
                            break;
                        }
                    };
                    param_scope.vars.insert(
                        param.name.clone(),
                        VarBinding {
                            binding: BindingRef::Borrowed {
                                place,
                                mutable: true,
                            },
                            ty: param_ty,
                        },
                    );
                }
                ParamConvention::Take => {
                    let value = match arg {
                        CallArg::Owned(value) => value,
                        _ => {
                            setup_error = Some(trap_internal(call_span));
                            break;
                        }
                    };
                    let id = self.alloc_slot(Some(value));
                    param_scope.owned.push(id);
                    param_scope.vars.insert(
                        param.name.clone(),
                        VarBinding {
                            binding: BindingRef::Owned(id),
                            ty: param_ty,
                        },
                    );
                }
            }
        }
        let result = if let Some(err) = setup_error {
            Err(err)
        } else {
            scopes.push(param_scope);
            let body_result = self.exec_block(&func.body, &mut scopes);
            match body_result {
                Ok(()) => match self.pop_scope(&mut scopes) {
                    Ok(()) => Ok(Value::Unit),
                    Err(err) => Err(err),
                },
                Err(Trap::Return(value)) => match self.pop_scope(&mut scopes) {
                    Ok(()) => Ok(value),
                    Err(err) => Err(err),
                },
                Err(Trap::Fail(error_value)) => {
                    let wrapped =
                        self.make_result_value(&resolved_ret, "Error", error_value, func.span);
                    match wrapped {
                        Ok(wrapped) => match self.pop_scope(&mut scopes) {
                            Ok(()) => Ok(wrapped),
                            Err(err) => Err(err),
                        },
                        Err(err) => {
                            self.discard_scope(&mut scopes);
                            Err(err)
                        }
                    }
                }
                Err(Trap::CatchReturn(_)) => {
                    self.discard_scope(&mut scopes);
                    Err(trap_internal(func.span))
                }
                Err(err @ Trap::Runtime(_)) => {
                    self.discard_scope(&mut scopes);
                    Err(err)
                }
            }
        };
        self.catch_stack = saved_catches;
        self.current_ret = previous_ret;
        self.depth -= 1;
        self.frames.pop();
        result
    }

    fn call_builtin(
        &mut self,
        builtin: Builtin,
        args: Vec<Value>,
        span: Span,
    ) -> Result<Value, Trap> {
        let mut args = args.into_iter();
        match builtin {
            Builtin::PrintInt => match args.next() {
                Some(Value::Int(n)) => {
                    self.output.push_str(&n.to_string());
                    Ok(Value::Unit)
                }
                _ => Err(trap_internal(span)),
            },
            Builtin::PrintString => match args.next() {
                Some(Value::Str(s)) => {
                    self.output.push_str(&s);
                    Ok(Value::Unit)
                }
                _ => Err(trap_internal(span)),
            },
            Builtin::PrintBool => match args.next() {
                Some(Value::Bool(b)) => {
                    self.output.push_str(if b { "true" } else { "false" });
                    Ok(Value::Unit)
                }
                _ => Err(trap_internal(span)),
            },
            Builtin::Println => {
                self.output.push('\n');
                Ok(Value::Unit)
            }
        }
    }

    fn exec_block(&mut self, block: &Block, scopes: &mut Vec<Scope>) -> Result<(), Trap> {
        self.exec_stmts_with_bindings(&block.stmts, scopes, Vec::new())
    }

    fn exec_stmts_with_bindings(
        &mut self,
        stmts: &[Stmt],
        scopes: &mut Vec<Scope>,
        bindings: Vec<MatchBinding>,
    ) -> Result<(), Trap> {
        scopes.push(Scope::new());
        for binding in bindings {
            let id = self.alloc_slot(Some(binding.value));
            let scope = scopes.last_mut().unwrap();
            match binding.mode {
                BindingMode::Owned => {
                    scope.owned.push(id);
                    scope.vars.insert(
                        binding.name,
                        VarBinding {
                            binding: BindingRef::Owned(id),
                            ty: binding.ty,
                        },
                    );
                }
                BindingMode::ReadOnly => {
                    scope.read_only.push(id);
                    scope.vars.insert(
                        binding.name,
                        VarBinding {
                            binding: BindingRef::ReadOnly(id),
                            ty: binding.ty,
                        },
                    );
                }
            }
        }
        let mut result: Result<(), Trap> = Ok(());
        for stmt in stmts {
            match self.exec_stmt(stmt, scopes) {
                Ok(()) => {}
                Err(err) => {
                    result = Err(err);
                    break;
                }
            }
        }
        match result {
            Ok(()) => {
                self.pop_scope(scopes)?;
                Ok(())
            }
            Err(err @ Trap::Runtime(_)) => {
                self.discard_scope(scopes);
                Err(err)
            }
            Err(err) => {
                self.pop_scope(scopes)?;
                Err(err)
            }
        }
    }

    fn exec_stmt(&mut self, stmt: &Stmt, scopes: &mut Vec<Scope>) -> Result<(), Trap> {
        let checkpoint = self.temps.len();
        match self.exec_stmt_inner(stmt, scopes) {
            Ok(()) => {
                self.drop_temps_since(checkpoint)?;
                Ok(())
            }
            Err(Trap::Runtime(diag)) => Err(Trap::Runtime(diag)),
            Err(other) => {
                self.drop_temps_since(checkpoint)?;
                Err(other)
            }
        }
    }

    fn exec_stmt_inner(&mut self, stmt: &Stmt, scopes: &mut Vec<Scope>) -> Result<(), Trap> {
        match stmt {
            Stmt::Let {
                ty,
                name,
                init,
                span,
                ..
            } => {
                let resolved = self.resolve_type(ty);
                let (value, var_ty) = if let Type::Named(generic_name) = &resolved {
                    if let Some(arity) = self.is_generic_type_name(generic_name).filter(|n| *n > 0)
                    {
                        let params = self
                            .structs
                            .get(generic_name.as_str())
                            .map(|s| s.type_params.clone())
                            .or_else(|| {
                                self.enums
                                    .get(generic_name.as_str())
                                    .map(|e| e.type_params.clone())
                            })
                            .unwrap_or_default();
                        let args: Vec<Type> = (0..arity).map(|_| self.fresh_infer()).collect();
                        let template = Type::Generic {
                            name: generic_name.clone(),
                            args,
                        };
                        let value = self.eval_owned_for_template(init, &template, scopes)?;
                        let final_ty = self.resolve_infer(&template);
                        if self.has_infer(&final_ty) {
                            return Err(trap_runtime(*span, "cannot infer type arguments"));
                        }
                        if params.len() != arity {
                            return Err(trap_internal(*span));
                        }
                        (value, final_ty)
                    } else {
                        let value = self.eval_owned_expr(init, Some(&resolved), scopes)?;
                        (value, resolved)
                    }
                } else {
                    let value = self.eval_owned_expr(init, Some(&resolved), scopes)?;
                    (value, resolved)
                };
                let id = self.alloc_slot(Some(value));
                let scope = scopes.last_mut().ok_or_else(|| internal_error(*span))?;
                scope.owned.push(id);
                scope.vars.insert(
                    name.clone(),
                    VarBinding {
                        binding: BindingRef::Owned(id),
                        ty: var_ty,
                    },
                );
                Ok(())
            }
            Stmt::Assign {
                target,
                value,
                span,
            } => {
                let (place, target_ty) = self.resolve_lvalue(target, scopes)?;
                let new_value = self.eval_owned_expr(value, Some(&target_ty), scopes)?;
                if let Some(old) = self.take_at(&place) {
                    self.drop_value(old)?;
                }
                self.put_at(&place, new_value)
                    .map_err(|_| internal_error(*span))?;
                Ok(())
            }
            Stmt::Fail { value, span } => {
                let ret = self
                    .current_ret
                    .clone()
                    .ok_or_else(|| trap_internal(*span))?;
                let (_, error_ty) = self
                    .result_parts_runtime(&ret)
                    .ok_or_else(|| trap_internal(*span))?;
                let error_value = self.eval_owned_expr(value, Some(&error_ty), scopes)?;
                Err(Trap::Fail(error_value))
            }
            Stmt::Return { value, span } => {
                if !self.catch_stack.is_empty() {
                    let fallback_ty = self
                        .catch_stack
                        .last()
                        .and_then(|frame| frame.fallback_ty.clone());
                    let returned = match value {
                        Some(expr) => self.eval_owned_expr(expr, fallback_ty.as_ref(), scopes)?,
                        None => Value::Unit,
                    };
                    return Err(Trap::CatchReturn(returned));
                }
                let mode = self
                    .info
                    .return_modes
                    .get(&span_key(*span))
                    .copied()
                    .unwrap_or(ReturnMode::Plain);
                let returned = match value {
                    Some(expr) => match mode {
                        ReturnMode::Plain => {
                            let ret = self.current_ret.clone();
                            let expected = ret.as_ref().filter(|t| **t != Type::Void);
                            self.eval_owned_expr(expr, expected, scopes)?
                        }
                        ReturnMode::ResultSuccess | ReturnMode::ResultError => {
                            let ret = self
                                .current_ret
                                .clone()
                                .ok_or_else(|| trap_internal(*span))?;
                            let (ok_ty, error_ty) = self
                                .result_parts_runtime(&ret)
                                .ok_or_else(|| trap_internal(*span))?;
                            let (variant, payload_ty) = if matches!(mode, ReturnMode::ResultSuccess)
                            {
                                ("Ok", ok_ty)
                            } else {
                                ("Error", error_ty)
                            };
                            let payload = self.eval_owned_expr(expr, Some(&payload_ty), scopes)?;
                            self.make_result_value(&ret, variant, payload, *span)?
                        }
                    },
                    None => Value::Unit,
                };
                Err(Trap::Return(returned))
            }
            Stmt::If(ifstmt) => self.exec_if(ifstmt, scopes),
            Stmt::While { cond, body, span } => {
                loop {
                    let checkpoint = self.temps.len();
                    let cond_value = self.eval_expr(cond, None, scopes)?;
                    let truthy = match cond_value {
                        Value::Bool(b) => b,
                        _ => return Err(trap_internal(*span)),
                    };
                    self.drop_temps_since(checkpoint)?;
                    if !truthy {
                        break;
                    }
                    self.exec_block(body, scopes)?;
                }
                Ok(())
            }
            Stmt::Switch {
                scrutinee, arms, ..
            } => self.exec_switch(scrutinee, arms, scopes),
            Stmt::Block(block) => self.exec_block(block, scopes),
            Stmt::Expr(expr) => {
                let value = self.eval_expr(expr, None, scopes)?;
                self.drop_value(value)?;
                Ok(())
            }
        }
    }

    fn resolve_lvalue(&self, target: &LValue, scopes: &[Scope]) -> Result<(PlaceRef, Type), Trap> {
        let var = lookup_var_binding(scopes, &target.root).ok_or_else(|| {
            runtime_error(
                target.root_span,
                &format!("undefined variable '{}'", target.root),
            )
        })?;
        if matches!(var.binding, BindingRef::Borrowed { mutable: false, .. }) {
            return Err(trap_internal(target.span));
        }
        let mut place = Self::place_of_binding(&var.binding);
        let mut ty = var.ty.clone();
        for step in &target.fields {
            let Some((_, args, decl)) = self.struct_parts(&ty) else {
                return Err(trap_internal(step.span));
            };
            let map = self.subst_map_for(&decl.type_params, &args);
            let Some((index, field)) = decl
                .fields
                .iter()
                .enumerate()
                .find(|(_, f)| f.name == step.name)
            else {
                return Err(trap_internal(step.span));
            };
            place.path.push(PlaceStep::Field(index));
            ty = subst_type_runtime(&field.ty, &map);
        }
        Ok((place, ty))
    }

    fn exec_if(&mut self, ifstmt: &IfStmt, scopes: &mut Vec<Scope>) -> Result<(), Trap> {
        match &ifstmt.cond {
            IfCond::Expr(cond) => {
                let cond_value = self.eval_expr(cond, None, scopes)?;
                let truthy = match cond_value {
                    Value::Bool(b) => b,
                    _ => return Err(trap_internal(ifstmt.span)),
                };
                if truthy {
                    self.exec_block(&ifstmt.then_block, scopes)
                } else {
                    self.exec_else(&ifstmt.else_branch, scopes)
                }
            }
            IfCond::Is { expr, pattern, .. } => {
                let place = self.eval_scrutinee_place(expr, scopes)?;
                let bindings = self.match_pattern(pattern, &place, scopes)?;
                if let Some(bindings) = bindings {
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
        scopes: &mut Vec<Scope>,
    ) -> Result<(), Trap> {
        match else_branch {
            Some(ElseBranch::Else(block)) => self.exec_block(block, scopes),
            Some(ElseBranch::ElseIf(inner)) => self.exec_if(inner, scopes),
            None => Ok(()),
        }
    }

    fn eval_scrutinee_place(
        &mut self,
        expr: &Expr,
        scopes: &mut Vec<Scope>,
    ) -> Result<PlaceRef, Trap> {
        if let Some(place) = self.ensure_place(expr, None, scopes)? {
            if self.get_at(&place).is_none() {
                return Err(trap_internal(expr_span(expr)));
            }
            return Ok(place);
        }
        let value = self.eval_expr(expr, None, scopes)?;
        Ok(self.alloc_temp(value))
    }

    fn exec_switch(
        &mut self,
        scrutinee: &Expr,
        arms: &[SwitchArm],
        scopes: &mut Vec<Scope>,
    ) -> Result<(), Trap> {
        let place = self.eval_scrutinee_place(scrutinee, scopes)?;
        let mut default_arm: Option<&SwitchArm> = None;
        for arm in arms {
            if arm.is_default {
                if default_arm.is_none() {
                    default_arm = Some(arm);
                }
                continue;
            }
            for pattern in &arm.patterns {
                if let Some(bindings) = self.match_pattern(pattern, &place, scopes)? {
                    return self.exec_stmts_with_bindings(&arm.body, scopes, bindings);
                }
            }
        }
        if let Some(arm) = default_arm {
            return self.exec_stmts_with_bindings(&arm.body, scopes, Vec::new());
        }
        Ok(())
    }

    fn match_pattern(
        &mut self,
        pattern: &Pattern,
        place: &PlaceRef,
        scopes: &[Scope],
    ) -> Result<Option<Vec<MatchBinding>>, Trap> {
        let snapshot = self
            .get_at(place)
            .cloned()
            .ok_or_else(|| internal_error(pattern.span))?;
        match &pattern.kind {
            PatternKind::Literal(literal) => {
                let literal_value = match literal {
                    Literal::Int(n) => Value::Int(*n),
                    Literal::Bool(b) => Value::Bool(*b),
                    Literal::Str(s) => Value::Str(s.clone()),
                };
                if values_equal(&literal_value, &snapshot) {
                    Ok(Some(Vec::new()))
                } else {
                    Ok(None)
                }
            }
            PatternKind::Name(name) => match &snapshot {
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
                    let var = lookup_var_binding(scopes, name)
                        .ok_or_else(|| internal_error(pattern.span))?;
                    let place = Self::place_of_binding(&var.binding);
                    let binding_value = self
                        .get_cloned_at(&place)
                        .ok_or_else(|| internal_error(pattern.span))?;
                    if values_equal(&binding_value, &snapshot) {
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
                    type_args,
                    variant: value_variant,
                    payload,
                } = &snapshot
                else {
                    return Err(trap_internal(pattern.span));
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
                    return Err(trap_internal(pattern.span));
                }
                let map = self.subst_map_for(&decl.type_params, type_args);
                let mut out = Vec::with_capacity(bindings.len());
                for (i, binding) in bindings.iter().enumerate() {
                    let field = &variant_decl.fields[i];
                    let field_ty = subst_type_runtime(&field.ty, &map);
                    if binding.is_take {
                        let mut payload_place = place.clone();
                        payload_place.path.push(PlaceStep::Payload(i));
                        let value = self
                            .take_at(&payload_place)
                            .ok_or_else(|| internal_error(pattern.span))?;
                        out.push(MatchBinding {
                            name: binding.name.clone(),
                            value,
                            ty: field_ty,
                            mode: BindingMode::Owned,
                        });
                    } else {
                        let value = match payload[i].clone() {
                            Some(value) => value,
                            None => Value::Moved {
                                name: binding.name.clone(),
                            },
                        };
                        let mode = if self.is_copyable(&field_ty) {
                            BindingMode::Owned
                        } else {
                            BindingMode::ReadOnly
                        };
                        out.push(MatchBinding {
                            name: binding.name.clone(),
                            value,
                            ty: field_ty,
                            mode,
                        });
                    }
                }
                Ok(Some(out))
            }
        }
    }

    fn eval_owned_expr(
        &mut self,
        expr: &Expr,
        expected: Option<&Type>,
        scopes: &mut Vec<Scope>,
    ) -> Result<Value, Trap> {
        let resolved = expected.map(|t| self.resolve_type(t));
        if let Some(ty) = &resolved {
            if !self.is_copyable(ty) {
                return self.eval_move_expr(expr, Some(ty), scopes);
            }
        }
        self.eval_expr(expr, resolved.as_ref(), scopes)
    }

    fn eval_owned_for_template(
        &mut self,
        expr: &Expr,
        template: &Type,
        scopes: &mut Vec<Scope>,
    ) -> Result<Value, Trap> {
        let resolved = self.resolve_infer(template);
        if self.has_infer(&resolved) {
            if let Some(place) = self.ensure_place(expr, None, scopes)? {
                let actual_ty = {
                    let value = self
                        .get_at(&place)
                        .ok_or_else(|| internal_error(expr_span(expr)))?;
                    Self::runtime_type_of_value(value)
                        .ok_or_else(|| internal_error(expr_span(expr)))?
                };
                let _ = self.unify_types(&resolved, &actual_ty);
                let now = self.resolve_infer(&resolved);
                return self.eval_owned_expr(expr, Some(&now), scopes);
            }
            let expected = if matches!(resolved, Type::Infer(_)) {
                None
            } else {
                Some(&resolved)
            };
            let value = self.eval_expr(expr, expected, scopes)?;
            let actual_ty = Self::runtime_type_of_value(&value)
                .ok_or_else(|| internal_error(expr_span(expr)))?;
            let _ = self.unify_types(&resolved, &actual_ty);
            return Ok(value);
        }
        self.eval_owned_expr(expr, Some(&resolved), scopes)
    }

    fn eval_move_expr(
        &mut self,
        expr: &Expr,
        expected: Option<&Type>,
        scopes: &mut Vec<Scope>,
    ) -> Result<Value, Trap> {
        let resolved = expected.map(|t| self.resolve_type(t));
        if let Some(place) = self.ensure_place(expr, resolved.as_ref(), scopes)? {
            return self
                .take_at(&place)
                .ok_or_else(|| trap_internal(expr_span(expr)));
        }
        self.eval_expr(expr, resolved.as_ref(), scopes)
    }

    fn result_parts_runtime(&self, ty: &Type) -> Option<(Type, Type)> {
        let resolved = self.resolve_type(ty);
        match resolved {
            Type::Generic { name, args } if name == "Result" && args.len() == 2 => {
                Some((args[0].clone(), args[1].clone()))
            }
            _ => None,
        }
    }

    fn make_result_value(
        &self,
        ret_ty: &Type,
        variant: &str,
        payload: Value,
        span: Span,
    ) -> Result<Value, Trap> {
        let Some((ok_ty, error_ty)) = self.result_parts_runtime(ret_ty) else {
            return Err(trap_internal(span));
        };
        Ok(Value::Enum {
            type_name: "Result".to_string(),
            type_args: vec![ok_ty, error_ty],
            variant: variant.to_string(),
            payload: vec![Some(payload)],
        })
    }

    fn split_result_value(value: Value, span: Span) -> Result<ResultPayload, Trap> {
        match value {
            Value::Enum {
                type_name,
                variant,
                mut payload,
                ..
            } if type_name == "Result" && payload.len() == 1 => {
                let inner = payload
                    .pop()
                    .and_then(|value| value)
                    .ok_or_else(|| trap_internal(span))?;
                match variant.as_str() {
                    "Ok" => Ok(ResultPayload::Ok(inner)),
                    "Error" => Ok(ResultPayload::Error(inner)),
                    _ => Err(trap_internal(span)),
                }
            }
            _ => Err(trap_internal(span)),
        }
    }

    fn eval_try(
        &mut self,
        expr: &Expr,
        span: Span,
        scopes: &mut Vec<Scope>,
    ) -> Result<Value, Trap> {
        let Expr::Try {
            expr: operand,
            catch,
            ..
        } = expr
        else {
            return Err(trap_internal(span));
        };
        let Some(info) = self.info.try_infos.get(&span_key(span)).cloned() else {
            return Err(trap_internal(span));
        };
        let operand_ty = self.resolve_type(&info.operand_ty);
        let success_ty = self.resolve_type(&info.success_ty);
        let error_ty = self.resolve_type(&info.error_ty);
        let operand_value = self.eval_owned_expr(operand, Some(&operand_ty), scopes)?;
        match Self::split_result_value(operand_value, span)? {
            ResultPayload::Ok(value) => Ok(value),
            ResultPayload::Error(error) => match catch {
                None => Err(Trap::Fail(error)),
                Some(clause) => {
                    let fallback_ty = if info.used { Some(success_ty) } else { None };
                    self.catch_stack.push(CatchRuntime { fallback_ty });
                    let binding = MatchBinding {
                        name: clause.binder.clone(),
                        value: error,
                        ty: error_ty,
                        mode: BindingMode::Owned,
                    };
                    let body_result =
                        self.exec_stmts_with_bindings(&clause.body.stmts, scopes, vec![binding]);
                    self.catch_stack.pop();
                    match body_result {
                        Ok(()) => {
                            if info.used {
                                Err(trap_internal(span))
                            } else {
                                Ok(Value::Unit)
                            }
                        }
                        Err(Trap::CatchReturn(value)) => {
                            if info.used {
                                Ok(value)
                            } else {
                                Ok(Value::Unit)
                            }
                        }
                        Err(other) => Err(other),
                    }
                }
            },
        }
    }

    fn eval_variant(
        &mut self,
        enum_name: &str,
        variant: &VariantDecl,
        args: &[Expr],
        span: Span,
        expected: Option<&Type>,
        scopes: &mut Vec<Scope>,
    ) -> Result<Value, Trap> {
        if args.len() != variant.fields.len() {
            return Err(trap_internal(span));
        }
        let decl = self
            .enums
            .get(enum_name)
            .copied()
            .ok_or_else(|| internal_error(span))?;
        let mut type_args = Vec::new();
        let mut template_from_expected = false;
        if !decl.type_params.is_empty() {
            if let Some(exp) = expected {
                if let Some((base, exp_args, _)) = self.enum_parts(exp) {
                    if base == enum_name && exp_args.len() == decl.type_params.len() {
                        type_args = exp_args;
                        template_from_expected = type_args.iter().any(|t| self.has_infer(t));
                    }
                }
            }
            if type_args.is_empty() {
                type_args = (0..decl.type_params.len())
                    .map(|_| self.fresh_infer())
                    .collect();
            }
        }
        let map = self.subst_map_for(&decl.type_params, &type_args);
        let mut payload_places = Vec::with_capacity(args.len());
        for (i, arg) in args.iter().enumerate() {
            let ty = subst_type_runtime(&variant.fields[i].ty, &map);
            let value = self.eval_owned_for_template(arg, &ty, scopes)?;
            payload_places.push(self.alloc_temp(value));
        }
        let resolved_args: Vec<Type> = type_args.iter().map(|t| self.resolve_infer(t)).collect();
        if !decl.type_params.is_empty()
            && resolved_args.iter().any(|t| self.has_infer(t))
            && !template_from_expected
        {
            return Err(trap_runtime(span, "cannot infer type arguments"));
        }
        let mut payload = Vec::with_capacity(payload_places.len());
        for place in payload_places {
            let value = self.take_at(&place).ok_or_else(|| trap_internal(span))?;
            payload.push(Some(value));
        }
        Ok(Value::Enum {
            type_name: enum_name.to_string(),
            type_args: resolved_args,
            variant: variant.name.clone(),
            payload,
        })
    }

    fn eval_expr(
        &mut self,
        expr: &Expr,
        expected: Option<&Type>,
        scopes: &mut Vec<Scope>,
    ) -> Result<Value, Trap> {
        let resolved = expected.map(|t| self.resolve_type(t));
        let expected = resolved.as_ref();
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
            } => self.eval_field(object, field, *field_span, expected, scopes),
            Expr::QualifiedCall {
                type_name,
                type_name_span,
                variant,
                variant_span,
                args,
                span,
            } => {
                if let Some(decl) = self.enums.get(type_name.as_str()).copied() {
                    let variant_decl = decl
                        .variants
                        .iter()
                        .find(|v| v.name == *variant)
                        .ok_or_else(|| internal_error(*span))?;
                    return self.eval_variant(
                        type_name,
                        variant_decl,
                        args,
                        *span,
                        expected,
                        scopes,
                    );
                }
                if lookup_var_binding(scopes, type_name).is_some() {
                    let receiver = Expr::Ident(type_name.clone(), *type_name_span);
                    return self.eval_method_call(
                        &receiver,
                        variant,
                        *variant_span,
                        args,
                        *span,
                        expected,
                        scopes,
                    );
                }
                Err(trap_internal(*span))
            }
            Expr::StructLiteral {
                type_name,
                fields,
                span,
            } => self.eval_struct_literal(type_name, fields, *span, expected, scopes),
            Expr::MethodCall {
                receiver,
                method,
                method_span,
                args,
                span,
            } => self.eval_method_call(
                receiver,
                method,
                *method_span,
                args,
                *span,
                expected,
                scopes,
            ),
            Expr::Call { name, args, span } => self.eval_call(name, args, *span, expected, scopes),
            Expr::Try { span, .. } => self.eval_try(expr, *span, scopes),
        }
    }

    fn eval_ident(
        &mut self,
        name: &str,
        span: Span,
        expected: Option<&Type>,
        scopes: &[Scope],
    ) -> Result<Value, Trap> {
        if let Some(exp) = expected {
            if let Some((enum_name, exp_args, decl)) = self.enum_parts(exp) {
                if let Some(variant) = decl.variants.iter().find(|v| v.name == name) {
                    if !variant.fields.is_empty() {
                        return Err(trap_internal(span));
                    }
                    let type_args: Vec<Type> =
                        exp_args.iter().map(|t| self.resolve_infer(t)).collect();
                    return Ok(Value::Enum {
                        type_name: enum_name,
                        type_args,
                        variant: name.to_string(),
                        payload: Vec::new(),
                    });
                }
            }
        }
        let var = lookup_var_binding(scopes, name)
            .ok_or_else(|| runtime_error(span, &format!("undefined variable '{}'", name)))?;
        let place = Self::place_of_binding(&var.binding);
        match self.get_cloned_at(&place) {
            Some(Value::Moved { name }) => Err(trap_runtime(
                span,
                &format!("use of moved value '{}'", name),
            )),
            Some(value) => Ok(value),
            None => Err(trap_runtime(
                span,
                &format!("use of moved value '{}'", name),
            )),
        }
    }

    fn eval_unary(
        &mut self,
        op: UnaryOp,
        expr: &Expr,
        span: Span,
        scopes: &mut Vec<Scope>,
    ) -> Result<Value, Trap> {
        let value = self.eval_expr(expr, None, scopes)?;
        match (op, value) {
            (UnaryOp::Neg, Value::Int(n)) => match n.checked_neg() {
                Some(v) => Ok(Value::Int(v)),
                None => Err(trap_runtime(span, "integer overflow")),
            },
            (UnaryOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
            _ => Err(trap_internal(span)),
        }
    }

    fn eval_binary(
        &mut self,
        op: BinaryOp,
        left: &Expr,
        right: &Expr,
        span: Span,
        scopes: &mut Vec<Scope>,
    ) -> Result<Value, Trap> {
        if matches!(op, BinaryOp::And) {
            let left_value = self.eval_expr(left, None, scopes)?;
            let left_bool = match left_value {
                Value::Bool(b) => b,
                _ => return Err(trap_internal(span)),
            };
            if !left_bool {
                return Ok(Value::Bool(false));
            }
            let right_value = self.eval_expr(right, None, scopes)?;
            return match right_value {
                Value::Bool(b) => Ok(Value::Bool(b)),
                _ => Err(trap_internal(span)),
            };
        }
        if matches!(op, BinaryOp::Or) {
            let left_value = self.eval_expr(left, None, scopes)?;
            let left_bool = match left_value {
                Value::Bool(b) => b,
                _ => return Err(trap_internal(span)),
            };
            if left_bool {
                return Ok(Value::Bool(true));
            }
            let right_value = self.eval_expr(right, None, scopes)?;
            return match right_value {
                Value::Bool(b) => Ok(Value::Bool(b)),
                _ => Err(trap_internal(span)),
            };
        }
        let left_place = self.eval_operand_place(left, scopes)?;
        let right_place = self.eval_operand_place(right, scopes)?;
        let left_ty = {
            let value = self
                .get_at(&left_place)
                .ok_or_else(|| internal_error(span))?;
            Self::runtime_type_of_value(value).ok_or_else(|| internal_error(span))?
        };
        let right_ty = {
            let value = self
                .get_at(&right_place)
                .ok_or_else(|| internal_error(span))?;
            Self::runtime_type_of_value(value).ok_or_else(|| internal_error(span))?
        };
        let left_primitive = matches!(left_ty, Type::Int | Type::Bool | Type::String);
        let right_primitive = matches!(right_ty, Type::Int | Type::Bool | Type::String);
        if left_primitive && right_primitive {
            let left_value = self
                .get_cloned_at(&left_place)
                .ok_or_else(|| internal_error(span))?;
            let right_value = self
                .get_cloned_at(&right_place)
                .ok_or_else(|| internal_error(span))?;
            return self.eval_primitive_binary(op, left_value, right_value, span);
        }
        let Some((_, method)) = operator_interface_runtime(op) else {
            return Err(trap_internal(span));
        };
        let expected_ret = match op {
            BinaryOp::Eq
            | BinaryOp::Ne
            | BinaryOp::Lt
            | BinaryOp::Le
            | BinaryOp::Gt
            | BinaryOp::Ge => Type::Bool,
            _ => left_ty.clone(),
        };
        let target = self
            .resolve_operator_target(&left_ty, &right_ty, method, &expected_ret)
            .ok_or_else(|| internal_error(span))?;
        match op {
            BinaryOp::Eq => {
                self.invoke_operator_binary(&target, left_place, right_place, span, scopes)
            }
            BinaryOp::Ne => {
                let value =
                    self.invoke_operator_binary(&target, left_place, right_place, span, scopes)?;
                Ok(Value::Bool(!as_bool(value, span)?))
            }
            BinaryOp::Lt => {
                self.invoke_operator_binary(&target, left_place, right_place, span, scopes)
            }
            BinaryOp::Le => {
                let value =
                    self.invoke_operator_binary(&target, right_place, left_place, span, scopes)?;
                Ok(Value::Bool(!as_bool(value, span)?))
            }
            BinaryOp::Gt => {
                self.invoke_operator_binary(&target, right_place, left_place, span, scopes)
            }
            BinaryOp::Ge => {
                let value =
                    self.invoke_operator_binary(&target, left_place, right_place, span, scopes)?;
                Ok(Value::Bool(!as_bool(value, span)?))
            }
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => {
                self.invoke_operator_binary(&target, left_place, right_place, span, scopes)
            }
            BinaryOp::And | BinaryOp::Or => Err(trap_internal(span)),
        }
    }

    fn eval_primitive_binary(
        &mut self,
        op: BinaryOp,
        left_value: Value,
        right_value: Value,
        span: Span,
    ) -> Result<Value, Trap> {
        match op {
            BinaryOp::Eq => Ok(Value::Bool(values_equal(&left_value, &right_value))),
            BinaryOp::Ne => Ok(Value::Bool(!values_equal(&left_value, &right_value))),
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => {
                let (a, b) = match (&left_value, &right_value) {
                    (Value::Int(a), Value::Int(b)) => (*a, *b),
                    _ => return Err(trap_internal(span)),
                };
                let result = match op {
                    BinaryOp::Add => a.checked_add(b),
                    BinaryOp::Sub => a.checked_sub(b),
                    BinaryOp::Mul => a.checked_mul(b),
                    BinaryOp::Div => {
                        if b == 0 {
                            return Err(trap_runtime(span, "division by zero"));
                        }
                        a.checked_div(b)
                    }
                    BinaryOp::Rem => {
                        if b == 0 {
                            return Err(trap_runtime(span, "remainder by zero"));
                        }
                        a.checked_rem(b)
                    }
                    _ => return Err(trap_internal(span)),
                };
                match result {
                    Some(n) => Ok(Value::Int(n)),
                    None => Err(trap_runtime(span, "integer overflow")),
                }
            }
            BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                let (a, b) = match (&left_value, &right_value) {
                    (Value::Int(a), Value::Int(b)) => (*a, *b),
                    _ => return Err(trap_internal(span)),
                };
                let result = match op {
                    BinaryOp::Lt => a < b,
                    BinaryOp::Le => a <= b,
                    BinaryOp::Gt => a > b,
                    BinaryOp::Ge => a >= b,
                    _ => return Err(trap_internal(span)),
                };
                Ok(Value::Bool(result))
            }
            BinaryOp::And | BinaryOp::Or => Err(trap_internal(span)),
        }
    }

    fn invoke_operator_binary(
        &mut self,
        target: &WitnessTarget,
        left_place: PlaceRef,
        right_place: PlaceRef,
        span: Span,
        scopes: &mut Vec<Scope>,
    ) -> Result<Value, Trap> {
        match target {
            WitnessTarget::Builtin(op) => {
                let left = self
                    .get_cloned_at(&left_place)
                    .ok_or_else(|| internal_error(span))?;
                let right = self
                    .get_cloned_at(&right_place)
                    .ok_or_else(|| internal_error(span))?;
                self.eval_builtin_witness(*op, left, right, span)
            }
            WitnessTarget::Function { name, type_args } => {
                let func = *self
                    .functions
                    .get(name.as_str())
                    .ok_or_else(|| internal_error(span))?;
                if func.params.len() != 2 {
                    return Err(trap_internal(span));
                }
                let mut call_args = Vec::with_capacity(2);
                for (i, param) in func.params.iter().enumerate() {
                    let place = if i == 0 {
                        left_place.clone()
                    } else {
                        right_place.clone()
                    };
                    match param.convention {
                        ParamConvention::ReadOnly => call_args.push(CallArg::BorrowRead(place)),
                        ParamConvention::Inout => call_args.push(CallArg::BorrowMut(place)),
                        ParamConvention::Take => {
                            let value = self.take_at(&place).ok_or_else(|| internal_error(span))?;
                            call_args.push(CallArg::Owned(value));
                        }
                    }
                }
                let _ = scopes;
                self.call_function_with_type_args(func, call_args, span, type_args.clone())
            }
        }
    }

    fn eval_field(
        &mut self,
        object: &Expr,
        field: &str,
        field_span: Span,
        expected: Option<&Type>,
        scopes: &mut Vec<Scope>,
    ) -> Result<Value, Trap> {
        if let Expr::Ident(base_name, _) = object {
            if let Some(decl) = self.enums.get(base_name.as_str()).copied() {
                if let Some(variant) = decl.variants.iter().find(|v| v.name == field) {
                    if !variant.fields.is_empty() {
                        return Err(trap_internal(field_span));
                    }
                    return self.eval_variant(
                        base_name,
                        variant,
                        &[],
                        field_span,
                        expected,
                        scopes,
                    );
                }
                return Err(trap_internal(field_span));
            }
            if self.structs.contains_key(base_name.as_str()) {
                return Err(trap_internal(field_span));
            }
        }
        let place = self.ensure_field_place(object, field, field_span, scopes)?;
        match self.get_cloned_at(&place) {
            Some(Value::Moved { name }) => Err(trap_runtime(
                field_span,
                &format!("use of moved value '{}'", name),
            )),
            Some(value) => Ok(value),
            None => Err(trap_runtime(
                field_span,
                &format!("use of moved value '{}'", field),
            )),
        }
    }

    fn eval_struct_literal(
        &mut self,
        type_name: &Option<(String, Span)>,
        fields: &StructLiteralFields,
        span: Span,
        expected: Option<&Type>,
        scopes: &mut Vec<Scope>,
    ) -> Result<Value, Trap> {
        let struct_name = match type_name {
            Some((name, _)) => name.clone(),
            None => match expected.and_then(|ty| self.struct_parts(ty)) {
                Some((name, _, _)) => name,
                None => return Err(trap_internal(span)),
            },
        };
        let decl = self
            .structs
            .get(struct_name.as_str())
            .copied()
            .ok_or_else(|| internal_error(span))?;
        let mut type_args = Vec::new();
        let mut template_from_expected = false;
        if !decl.type_params.is_empty() {
            if let Some(exp) = expected {
                if let Some((base, exp_args, _)) = self.struct_parts(exp) {
                    if base == struct_name && exp_args.len() == decl.type_params.len() {
                        type_args = exp_args;
                        template_from_expected = type_args.iter().any(|t| self.has_infer(t));
                    }
                }
            }
            if type_args.is_empty() {
                type_args = (0..decl.type_params.len())
                    .map(|_| self.fresh_infer())
                    .collect();
            }
        }
        let map = self.subst_map_for(&decl.type_params, &type_args);
        let mut provided: HashMap<String, PlaceRef> = HashMap::new();
        match fields {
            StructLiteralFields::Positional(values) => {
                for (i, value_expr) in values.iter().enumerate() {
                    let field = decl.fields.get(i).ok_or_else(|| internal_error(span))?;
                    let ty = subst_type_runtime(&field.ty, &map);
                    let name = field.name.clone();
                    let value = self.eval_owned_for_template(value_expr, &ty, scopes)?;
                    let place = self.alloc_temp(value);
                    provided.insert(name, place);
                }
            }
            StructLiteralFields::Named(named) => {
                for named_field in named {
                    let field = decl
                        .fields
                        .iter()
                        .find(|f| f.name == named_field.name)
                        .ok_or_else(|| internal_error(span))?;
                    let ty = subst_type_runtime(&field.ty, &map);
                    let name = field.name.clone();
                    let value = self.eval_owned_for_template(&named_field.value, &ty, scopes)?;
                    let place = self.alloc_temp(value);
                    provided.insert(name, place);
                }
            }
        }
        let mut out_fields = Vec::with_capacity(decl.fields.len());
        for field in &decl.fields {
            let ty = subst_type_runtime(&field.ty, &map);
            let value = match provided.remove(&field.name) {
                Some(place) => self.take_at(&place).ok_or_else(|| trap_internal(span))?,
                None => match &field.default {
                    Some(default_expr) => {
                        let const_value =
                            const_eval::eval(default_expr).map_err(|_| internal_error(span))?;
                        let value = const_value_to_value(const_value);
                        if let Some(actual_ty) = Self::runtime_type_of_value(&value) {
                            let _ = self.unify_types(&ty, &actual_ty);
                        }
                        value
                    }
                    None => return Err(trap_internal(span)),
                },
            };
            out_fields.push((field.name.clone(), Some(value)));
        }
        let resolved_args: Vec<Type> = type_args.iter().map(|t| self.resolve_infer(t)).collect();
        if !decl.type_params.is_empty()
            && resolved_args.iter().any(|t| self.has_infer(t))
            && !template_from_expected
        {
            return Err(trap_runtime(span, "cannot infer type arguments"));
        }
        Ok(Value::Struct {
            type_name: struct_name,
            type_args: resolved_args,
            fields: out_fields,
        })
    }

    fn eval_call(
        &mut self,
        name: &str,
        args: &[Expr],
        span: Span,
        expected: Option<&Type>,
        scopes: &mut Vec<Scope>,
    ) -> Result<Value, Trap> {
        if let Some(exp) = expected {
            if let Some((enum_name, _, decl)) = self.enum_parts(exp) {
                if let Some(variant) = decl.variants.iter().find(|v| v.name == name) {
                    return self.eval_variant(&enum_name, variant, args, span, Some(exp), scopes);
                }
            }
        }
        let mut preevaluated_first: Option<PlaceRef> = None;
        if let Some(first) = args.first() {
            let (place, target, preevaluated) =
                self.prepare_first_arg_for_witness(first, name, scopes)?;
            if let Some(target) = target {
                let rest: Vec<&Expr> = args[1..].iter().collect();
                return self.invoke_witness_target_first_place(
                    &target,
                    place.unwrap(),
                    &rest,
                    span,
                    scopes,
                );
            }
            if preevaluated {
                preevaluated_first = place;
            }
        }
        if let Some(first_place) = preevaluated_first {
            if let Some(func) = self.functions.get(name).copied() {
                if func.type_params.is_empty() {
                    let rest: Vec<&Expr> = args[1..].iter().collect();
                    let call_args = self.prepare_call_args_with_first_place(
                        func,
                        &HashMap::new(),
                        first_place,
                        &rest,
                        span,
                        scopes,
                    )?;
                    return self.call_function(func, call_args, span);
                }
            } else if let Some(sig) = builtins::lookup(name) {
                let rest: Vec<&Expr> = args[1..].iter().collect();
                let first_value = self
                    .get_cloned_at(&first_place)
                    .ok_or_else(|| internal_error(span))?;
                let mut values = vec![first_value];
                for (i, arg) in rest.iter().enumerate() {
                    values.push(self.eval_expr(arg, sig.params.get(i + 1), scopes)?);
                }
                return self.call_builtin(sig.builtin, values, span);
            } else {
                return Err(trap_runtime(
                    span,
                    &format!("undefined function '{}'", name),
                ));
            }
        }
        if let Some(func) = self.functions.get(name).copied() {
            let arg_refs: Vec<&Expr> = args.iter().collect();
            if !func.type_params.is_empty() {
                return self.eval_generic_function_call(func, &arg_refs, span, expected, scopes);
            }
            let call_args = self.prepare_call_args(func, &arg_refs, span, scopes)?;
            return self.call_function(func, call_args, span);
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
        Err(trap_runtime(
            span,
            &format!("undefined function '{}'", name),
        ))
    }

    fn eval_method_call(
        &mut self,
        receiver: &Expr,
        method: &str,
        method_span: Span,
        args: &[Expr],
        span: Span,
        expected: Option<&Type>,
        scopes: &mut Vec<Scope>,
    ) -> Result<Value, Trap> {
        let (first_place, target, preevaluated) =
            self.prepare_first_arg_for_witness(receiver, method, scopes)?;
        if let Some(target) = target {
            let rest: Vec<&Expr> = args.iter().collect();
            return self.invoke_witness_target_first_place(
                &target,
                first_place.unwrap(),
                &rest,
                span,
                scopes,
            );
        }
        let Some(func) = self.functions.get(method).copied() else {
            return Err(trap_runtime(
                method_span,
                &format!("undefined function '{}'", method),
            ));
        };
        if preevaluated {
            if !func.type_params.is_empty() {
                let mut arg_refs: Vec<&Expr> = Vec::with_capacity(args.len() + 1);
                arg_refs.push(receiver);
                arg_refs.extend(args.iter());
                return self.eval_generic_function_call(func, &arg_refs, span, expected, scopes);
            }
            let rest: Vec<&Expr> = args.iter().collect();
            let call_args = self.prepare_call_args_with_first_place(
                func,
                &HashMap::new(),
                first_place.unwrap(),
                &rest,
                span,
                scopes,
            )?;
            return self.call_function(func, call_args, span);
        }
        let mut arg_refs: Vec<&Expr> = Vec::with_capacity(args.len() + 1);
        arg_refs.push(receiver);
        arg_refs.extend(args.iter());
        if !func.type_params.is_empty() {
            return self.eval_generic_function_call(func, &arg_refs, span, expected, scopes);
        }
        let call_args = self.prepare_call_args(func, &arg_refs, span, scopes)?;
        self.call_function(func, call_args, span)
    }

    fn eval_generic_function_call(
        &mut self,
        func: &'a Function,
        args: &[&Expr],
        span: Span,
        expected: Option<&Type>,
        scopes: &mut Vec<Scope>,
    ) -> Result<Value, Trap> {
        if func.params.len() != args.len() {
            return Err(trap_runtime(span, "wrong number of arguments"));
        }
        let mut param_map: HashMap<String, Type> = HashMap::new();
        for p in &func.type_params {
            param_map.insert(p.name.clone(), self.fresh_infer());
        }
        let inst_params: Vec<(Type, ParamConvention)> = func
            .params
            .iter()
            .map(|p| (subst_type_runtime(&p.ty, &param_map), p.convention))
            .collect();
        let inst_ret = subst_type_runtime(&func.ret, &param_map);
        if let Some(exp) = expected {
            let resolved = self.resolve_type(exp);
            if !self.has_infer(&resolved) {
                let _ = self.unify_types(&inst_ret, &resolved);
            }
        }
        let temp_checkpoint = self.temps.len();
        let mut call_args = Vec::with_capacity(args.len());
        let mut owned_temps: Vec<(usize, PlaceRef)> = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            let param_ty = self.resolve_infer(&inst_params[i].0);
            let convention = inst_params[i].1;
            let place_expected = if matches!(param_ty, Type::Infer(_)) {
                None
            } else {
                Some(&param_ty)
            };
            match convention {
                ParamConvention::ReadOnly => {
                    if let Some(place) = self.ensure_place(arg, place_expected, scopes)? {
                        if self.has_infer(&param_ty) {
                            let actual_ty = {
                                let value = self
                                    .get_at(&place)
                                    .ok_or_else(|| internal_error(expr_span(arg)))?;
                                Self::runtime_type_of_value(value)
                                    .ok_or_else(|| internal_error(expr_span(arg)))?
                            };
                            let _ = self.unify_types(&param_ty, &actual_ty);
                        }
                        call_args.push(CallArg::BorrowRead(place));
                    } else {
                        let value = self.eval_expr(arg, place_expected, scopes)?;
                        if self.has_infer(&param_ty) {
                            if let Some(actual_ty) = Self::runtime_type_of_value(&value) {
                                let _ = self.unify_types(&param_ty, &actual_ty);
                            }
                        }
                        let place = self.alloc_temp(value);
                        call_args.push(CallArg::BorrowRead(place));
                    }
                }
                ParamConvention::Inout => {
                    let place = self
                        .ensure_place(arg, place_expected, scopes)?
                        .ok_or_else(|| internal_error(expr_span(arg)))?;
                    if self.has_infer(&param_ty) {
                        let actual_ty = {
                            let value = self
                                .get_at(&place)
                                .ok_or_else(|| internal_error(expr_span(arg)))?;
                            Self::runtime_type_of_value(value)
                                .ok_or_else(|| internal_error(expr_span(arg)))?
                        };
                        let _ = self.unify_types(&param_ty, &actual_ty);
                    }
                    call_args.push(CallArg::BorrowMut(place));
                }
                ParamConvention::Take => {
                    let value =
                        if let Some(place) = self.ensure_place(arg, place_expected, scopes)? {
                            if self.has_infer(&param_ty) {
                                let actual_ty = {
                                    let value = self
                                        .get_at(&place)
                                        .ok_or_else(|| internal_error(expr_span(arg)))?;
                                    Self::runtime_type_of_value(value)
                                        .ok_or_else(|| internal_error(expr_span(arg)))?
                                };
                                let _ = self.unify_types(&param_ty, &actual_ty);
                            }
                            self.take_at(&place)
                                .ok_or_else(|| internal_error(expr_span(arg)))?
                        } else {
                            let value = self.eval_expr(arg, place_expected, scopes)?;
                            if self.has_infer(&param_ty) {
                                if let Some(actual_ty) = Self::runtime_type_of_value(&value) {
                                    let _ = self.unify_types(&param_ty, &actual_ty);
                                }
                            }
                            value
                        };
                    let place = self.alloc_temp(value);
                    let index = call_args.len();
                    call_args.push(CallArg::Owned(Value::Unit));
                    owned_temps.push((index, place));
                }
            }
        }
        let resolved_args: Vec<Type> = func
            .type_params
            .iter()
            .map(|p| {
                let tmpl = param_map.get(&p.name).cloned().unwrap_or(Type::Void);
                self.resolve_infer(&tmpl)
            })
            .collect();
        if resolved_args.iter().any(|t| self.has_infer(t)) {
            return Err(trap_runtime(span, "cannot infer type arguments"));
        }
        let env: HashMap<String, Type> = func
            .type_params
            .iter()
            .zip(resolved_args.into_iter())
            .map(|(p, t)| (p.name.clone(), t))
            .collect();
        for idx in temp_checkpoint..self.temps.len() {
            let id = self.temps[idx];
            let old = self.slots.get_mut(id).and_then(|s| s.take());
            if let Some(old) = old {
                let new = self.resolve_value_infer(old);
                self.slots[id] = Some(new);
            }
        }
        for (index, place) in owned_temps {
            let value = self.take_at(&place).ok_or_else(|| trap_internal(span))?;
            call_args[index] = CallArg::Owned(value);
        }
        self.call_function_with_type_args(func, call_args, span, env)
    }

    fn prepare_call_args(
        &mut self,
        func: &Function,
        args: &[&Expr],
        span: Span,
        scopes: &mut Vec<Scope>,
    ) -> Result<Vec<CallArg>, Trap> {
        self.prepare_call_args_with_types(func, &HashMap::new(), args, span, scopes)
    }

    fn prepare_call_args_with_types(
        &mut self,
        func: &Function,
        type_args: &HashMap<String, Type>,
        args: &[&Expr],
        span: Span,
        scopes: &mut Vec<Scope>,
    ) -> Result<Vec<CallArg>, Trap> {
        if func.params.len() != args.len() {
            return Err(trap_runtime(span, "wrong number of arguments"));
        }
        let param_types: Vec<Type> = func
            .params
            .iter()
            .map(|p| {
                let resolved = subst_type_runtime(&p.ty, type_args);
                self.resolve_type(&resolved)
            })
            .collect();
        let mut out = Vec::with_capacity(args.len());
        let mut owned_temps: Vec<(usize, PlaceRef)> = Vec::new();
        for ((param, arg), param_ty) in func.params.iter().zip(args.iter()).zip(param_types.iter())
        {
            match param.convention {
                ParamConvention::ReadOnly => {
                    if let Some(place) = self.ensure_place(arg, Some(param_ty), scopes)? {
                        out.push(CallArg::BorrowRead(place));
                    } else {
                        let value = self.eval_expr(arg, Some(param_ty), scopes)?;
                        let place = self.alloc_temp(value);
                        out.push(CallArg::BorrowRead(place));
                    }
                }
                ParamConvention::Inout => {
                    let place = self
                        .ensure_place(arg, Some(param_ty), scopes)?
                        .ok_or_else(|| internal_error(expr_span(arg)))?;
                    out.push(CallArg::BorrowMut(place));
                }
                ParamConvention::Take => {
                    let value =
                        if let Some(place) = self.ensure_place(arg, Some(param_ty), scopes)? {
                            self.take_at(&place)
                                .ok_or_else(|| internal_error(expr_span(arg)))?
                        } else {
                            self.eval_expr(arg, Some(param_ty), scopes)?
                        };
                    let place = self.alloc_temp(value);
                    let index = out.len();
                    out.push(CallArg::Owned(Value::Unit));
                    owned_temps.push((index, place));
                }
            }
        }
        for (index, place) in owned_temps {
            let value = self.take_at(&place).ok_or_else(|| trap_internal(span))?;
            out[index] = CallArg::Owned(value);
        }
        Ok(out)
    }

    fn prepare_call_args_with_first_place(
        &mut self,
        func: &Function,
        type_args: &HashMap<String, Type>,
        first_place: PlaceRef,
        rest_args: &[&Expr],
        span: Span,
        scopes: &mut Vec<Scope>,
    ) -> Result<Vec<CallArg>, Trap> {
        if func.params.len() != rest_args.len() + 1 {
            return Err(trap_runtime(span, "wrong number of arguments"));
        }
        let param_types: Vec<Type> = func
            .params
            .iter()
            .map(|p| {
                let resolved = subst_type_runtime(&p.ty, type_args);
                self.resolve_type(&resolved)
            })
            .collect();
        let mut out = Vec::with_capacity(func.params.len());
        let mut owned_temps: Vec<(usize, PlaceRef)> = Vec::new();
        let first_param = &func.params[0];
        match first_param.convention {
            ParamConvention::ReadOnly => out.push(CallArg::BorrowRead(first_place)),
            ParamConvention::Inout => out.push(CallArg::BorrowMut(first_place)),
            ParamConvention::Take => {
                let value = self
                    .take_at(&first_place)
                    .ok_or_else(|| trap_internal(span))?;
                let place = self.alloc_temp(value);
                out.push(CallArg::Owned(Value::Unit));
                owned_temps.push((0, place));
            }
        }
        for ((param, arg), param_ty) in func
            .params
            .iter()
            .skip(1)
            .zip(rest_args.iter())
            .zip(param_types.iter().skip(1))
        {
            match param.convention {
                ParamConvention::ReadOnly => {
                    if let Some(place) = self.ensure_place(arg, Some(param_ty), scopes)? {
                        out.push(CallArg::BorrowRead(place));
                    } else {
                        let value = self.eval_expr(arg, Some(param_ty), scopes)?;
                        let place = self.alloc_temp(value);
                        out.push(CallArg::BorrowRead(place));
                    }
                }
                ParamConvention::Inout => {
                    let place = self
                        .ensure_place(arg, Some(param_ty), scopes)?
                        .ok_or_else(|| trap_internal(expr_span(arg)))?;
                    out.push(CallArg::BorrowMut(place));
                }
                ParamConvention::Take => {
                    let value =
                        if let Some(place) = self.ensure_place(arg, Some(param_ty), scopes)? {
                            self.take_at(&place)
                                .ok_or_else(|| internal_error(expr_span(arg)))?
                        } else {
                            self.eval_expr(arg, Some(param_ty), scopes)?
                        };
                    let place = self.alloc_temp(value);
                    let index = out.len();
                    out.push(CallArg::Owned(Value::Unit));
                    owned_temps.push((index, place));
                }
            }
        }
        for (index, place) in owned_temps {
            let value = self.take_at(&place).ok_or_else(|| trap_internal(span))?;
            out[index] = CallArg::Owned(value);
        }
        Ok(out)
    }
}

fn as_bool(value: Value, span: Span) -> Result<bool, Trap> {
    match value {
        Value::Bool(b) => Ok(b),
        _ => Err(trap_internal(span)),
    }
}

fn subst_self_runtime(ty: &Type, self_ty: &Type) -> Type {
    match ty {
        Type::SelfType => self_ty.clone(),
        Type::Generic { name, args } => Type::Generic {
            name: name.clone(),
            args: args
                .iter()
                .map(|a| subst_self_runtime(a, self_ty))
                .collect(),
        },
        _ => ty.clone(),
    }
}

fn builtin_witness_target(ty: &Type, interface: &str, method: &str) -> Option<WitnessBuiltin> {
    match (ty, interface, method) {
        (Type::Int | Type::Bool | Type::String, "Equatable", "equal") => {
            Some(WitnessBuiltin::Equal)
        }
        (Type::Int, "Ordered", "less") => Some(WitnessBuiltin::Less),
        (Type::Int, "Add", "add") => Some(WitnessBuiltin::Add),
        (Type::Int, "Sub", "sub") => Some(WitnessBuiltin::Sub),
        (Type::Int, "Mul", "mul") => Some(WitnessBuiltin::Mul),
        (Type::Int, "Div", "div") => Some(WitnessBuiltin::Div),
        (Type::Int, "Rem", "rem") => Some(WitnessBuiltin::Rem),
        _ => None,
    }
}

fn operator_interface_runtime(op: BinaryOp) -> Option<(&'static str, &'static str)> {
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

fn subst_type_runtime(ty: &Type, map: &HashMap<String, Type>) -> Type {
    match ty {
        Type::Named(name) => map.get(name).cloned().unwrap_or_else(|| ty.clone()),
        Type::Generic { name, args } => Type::Generic {
            name: name.clone(),
            args: args.iter().map(|a| subst_type_runtime(a, map)).collect(),
        },
        _ => ty.clone(),
    }
}

fn make_type_runtime(name: &str, args: Vec<Type>) -> Type {
    if args.is_empty() {
        Type::Named(name.to_string())
    } else {
        Type::Generic {
            name: name.to_string(),
            args,
        }
    }
}

fn resolve_infer_with_runtime(ty: &Type, subst: &HashMap<u32, Type>) -> Type {
    resolve_infer_depth_runtime(ty, subst, 0)
}

fn resolve_infer_depth_runtime(ty: &Type, subst: &HashMap<u32, Type>, depth: usize) -> Type {
    if depth > 64 {
        return ty.clone();
    }
    match ty {
        Type::Infer(id) => {
            if let Some(bound) = subst.get(id) {
                resolve_infer_depth_runtime(bound, subst, depth + 1)
            } else {
                ty.clone()
            }
        }
        Type::Generic { name, args } => Type::Generic {
            name: name.clone(),
            args: args
                .iter()
                .map(|a| resolve_infer_depth_runtime(a, subst, depth + 1))
                .collect(),
        },
        _ => ty.clone(),
    }
}

fn has_infer_type_runtime(ty: &Type) -> bool {
    match ty {
        Type::Infer(_) => true,
        Type::Generic { args, .. } => args.iter().any(has_infer_type_runtime),
        _ => false,
    }
}

fn unify_types_with_runtime(
    template: &Type,
    actual: &Type,
    subst: &mut HashMap<u32, Type>,
) -> bool {
    let t = resolve_infer_with_runtime(template, subst);
    let a = resolve_infer_with_runtime(actual, subst);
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
                .all(|(x, y)| unify_types_with_runtime(x, y, subst))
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

fn get_at_slots<'a>(
    slots: &'a [Option<Value>],
    slot: usize,
    path: &[PlaceStep],
) -> Option<&'a Value> {
    let mut current = slots.get(slot)?.as_ref()?;
    for step in path {
        current = match (step, current) {
            (PlaceStep::Field(i), Value::Struct { fields, .. }) => fields.get(*i)?.1.as_ref()?,
            (PlaceStep::Payload(i), Value::Enum { payload, .. }) => payload.get(*i)?.as_ref()?,
            _ => return None,
        };
    }
    Some(current)
}

fn take_at_slots(slots: &mut [Option<Value>], slot: usize, path: &[PlaceStep]) -> Option<Value> {
    if path.is_empty() {
        return slots.get_mut(slot)?.take();
    }
    let first = &path[0];
    let rest = &path[1..];
    let root = slots.get_mut(slot)?.as_mut()?;
    match (first, root) {
        (PlaceStep::Field(i), Value::Struct { fields, .. }) => {
            let slot = &mut fields.get_mut(*i)?.1;
            take_from_step(slot, rest)
        }
        (PlaceStep::Payload(i), Value::Enum { payload, .. }) => {
            let slot = payload.get_mut(*i)?;
            take_from_step(slot, rest)
        }
        _ => None,
    }
}

fn take_from_step(slot: &mut Option<Value>, path: &[PlaceStep]) -> Option<Value> {
    if path.is_empty() {
        return slot.take();
    }
    let value = slot.as_mut()?;
    let first = &path[0];
    let rest = &path[1..];
    match (first, value) {
        (PlaceStep::Field(i), Value::Struct { fields, .. }) => {
            let slot = &mut fields.get_mut(*i)?.1;
            take_from_step(slot, rest)
        }
        (PlaceStep::Payload(i), Value::Enum { payload, .. }) => {
            let slot = payload.get_mut(*i)?;
            take_from_step(slot, rest)
        }
        _ => None,
    }
}

fn put_into_option(slot: &mut Option<Value>, path: &[PlaceStep], value: Value) -> bool {
    if path.is_empty() {
        *slot = Some(value);
        return true;
    }
    let Some(current) = slot.as_mut() else {
        return false;
    };
    let first = &path[0];
    let rest = &path[1..];
    match (first, current) {
        (PlaceStep::Field(i), Value::Struct { fields, .. }) => match fields.get_mut(*i) {
            Some((_, slot)) => put_into_option(slot, rest, value),
            None => false,
        },
        (PlaceStep::Payload(i), Value::Enum { payload, .. }) => match payload.get_mut(*i) {
            Some(slot) => put_into_option(slot, rest, value),
            None => false,
        },
        _ => false,
    }
}

fn lookup_var_binding<'a>(scopes: &'a [Scope], name: &str) -> Option<&'a VarBinding> {
    scopes.iter().rev().find_map(|scope| scope.vars.get(name))
}

fn const_value_to_value(value: ConstValue) -> Value {
    match value {
        ConstValue::Int(n) => Value::Int(n),
        ConstValue::Bool(b) => Value::Bool(b),
        ConstValue::Str(s) => Value::Str(s),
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

fn span_key(span: Span) -> (usize, usize) {
    (span.start, span.end)
}

fn runtime_error(span: Span, message: &str) -> Diagnostic {
    Diagnostic::new(span, format!("runtime error: {}", message))
}

fn trap_runtime(span: Span, message: &str) -> Trap {
    Trap::Runtime(runtime_error(span, message))
}

fn internal_error(span: Span) -> Diagnostic {
    runtime_error(span, "internal type mismatch")
}

fn trap_internal(span: Span) -> Trap {
    Trap::Runtime(internal_error(span))
}

fn trap_to_diagnostic(trap: Trap) -> Diagnostic {
    match trap {
        Trap::Runtime(diag) => diag,
        _ => internal_error(Span::new(0, 0)),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn run_src(src: &str) -> Result<RunResult, String> {
        crate::run_source(src).map_err(|diags| {
            diags
                .into_iter()
                .map(|d| d.message)
                .collect::<Vec<_>>()
                .join("; ")
        })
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

    fn output(src: &str) -> String {
        run_src(src).unwrap().output
    }

    #[test]
    fn inout_mutates_caller_places_and_forwards() {
        let out = output(
            "struct Point { int x; int y; } void scale(inout Point p, int k) { p.x = p.x * k; p.y = p.y * k; } void bump(inout int x) { x = x + 1; } void twice(inout int x) { bump(x); bump(x); } int main() { Point p = { 2, 3 }; scale(p, 4); bump(p.x); twice(p.y); print_int(p.x); print_int(p.y); return 0; }",
        );
        assert_eq!(out, "914");
        let out = output(
            "struct Point { int x; } struct I { Point p; } void inc(inout int x) { x = x + 1; } int main() { I o = { { 1 } }; inc(o.p.x); print_int(o.p.x); return 0; }",
        );
        assert_eq!(out, "2");
    }

    #[test]
    fn plain_borrow_and_take_ownership() {
        let out = output(
            "struct F { int id; } void drop(inout F f) { print_string(\"drop\"); print_int(f.id); } void read(F f) { print_int(f.id); } void consume(take F f) { print_int(f.id); } int main() { F a = { 1 }; read(a); consume(a); F b = { 2 }; consume(b); b = F { 3 }; print_int(b.id); return 0; }",
        );
        assert_eq!(out, "11drop12drop23drop3");
        assert_eq!(
            output(
                "struct F { int id; } void drop(inout F f) { print_string(\"drop\"); print_int(f.id); } void read(F f) { print_int(f.id); } int main() { read(F { 7 }); return 0; }"
            ),
            "7drop7"
        );
    }

    #[test]
    fn drop_order_locals_fields_params_and_returns() {
        let out = output(
            "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } int main() { A a = { 1 }; A b = { 2 }; return 0; }",
        );
        assert_eq!(out, "dropA2dropA1");
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } int main() { A a = { 1 }; { A b = { 2 }; } A c = { 3 }; return 0; }"
            ),
            "dropA2dropA3dropA1"
        );
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } struct B { int id; } void drop(inout B b) { print_string(\"dropB\"); print_int(b.id); } struct Pair { A first; B second; } int main() { Pair p = { A { 1 }, B { 2 } }; return 0; }"
            ),
            "dropB2dropA1"
        );
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } struct B { int id; } void drop(inout B b) { print_string(\"dropB\"); print_int(b.id); } struct Pair { A first; B second; } void drop(inout Pair p) { print_string(\"dropPair\"); } int main() { Pair p = { A { 1 }, B { 2 } }; return 0; }"
            ),
            "dropPairdropB2dropA1"
        );
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } void f(take A a) { A local = { 9 }; } int main() { f(A { 1 }); return 0; }"
            ),
            "dropA9dropA1"
        );
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } struct B { int id; } void drop(inout B b) { print_string(\"dropB\"); print_int(b.id); } void g(take A first, take B second) {} int main() { g(A { 1 }, B { 2 }); return 0; }"
            ),
            "dropB2dropA1"
        );
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } void read(A a) {} void mod(inout A a) {} int main() { A a = { 1 }; read(a); mod(a); return 0; }"
            ),
            "dropA1"
        );
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } void early(bool c) { A a = { 1 }; if (c) { A b = { 2 }; return; } A d = { 3 }; } int main() { early(true); early(false); return 0; }"
            ),
            "dropA2dropA1dropA3dropA1"
        );
    }

    #[test]
    fn overwrite_return_and_moved_fields_drop_once() {
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } int main() { A a = { 1 }; a = A { 2 }; print_int(a.id); return 0; }"
            ),
            "dropA12dropA2"
        );
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } A next() { print_string(\"next\"); return A { 3 }; } int main() { A a = { 1 }; a = next(); print_int(a.id); return 0; }"
            ),
            "nextdropA13dropA3"
        );
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } A make() { A f = { 1 }; return f; } int main() { A a = make(); print_int(a.id); return 0; }"
            ),
            "1dropA1"
        );
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } A make() { A other = { 2 }; A f = { 1 }; return f; } int main() { A a = make(); print_int(a.id); return 0; }"
            ),
            "dropA21dropA1"
        );
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } void consume(take A a) {} int main() { A a = { 1 }; consume(a); a = A { 2 }; return 0; }"
            ),
            "dropA1dropA2"
        );
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } struct Box { A f; int tag; } void consume(take A a) {} int main() { Box b = { A { 1 }, 2 }; consume(b.f); return 0; }"
            ),
            "dropA1"
        );
    }

    #[test]
    fn dot_call_conventions_and_chains() {
        assert_eq!(
            output(
                "struct P { int x; } void inc(inout P p) { p.x = p.x + 1; } int get(P p) { return p.x; } P make(int x) { return { x }; } int main() { P p = { 1 }; p.inc(); p.inc(); print_int(p.get()); print_int(make(4).get()); return 0; }"
            ),
            "34"
        );
        assert_eq!(
            output(
                "struct P { int x; } int get(P p) { return p.x; } void inc(inout P p) { p.x = p.x + 1; } struct I { P p; } int main() { I i = { { 1 } }; i.p.inc(); print_int(i.p.get()); return 0; }"
            ),
            "2"
        );
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } void consume(take A a) { print_int(a.id); } int main() { A a = { 1 }; a.consume(); return 0; }"
            ),
            "1dropA1"
        );
    }

    #[test]
    fn take_patterns_partial_moves_and_drop_order() {
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } enum E { Pair(A f, int tag), Empty } int main() { E e = Pair(A { 1 }, 7); switch e { case Pair(take f, tag): print_int(tag); print_int(f.id); case Empty: println(); } print_string(\"after\"); return 0; }"
            ),
            "71dropA1after"
        );
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } enum E { Pair(A f, int tag), Empty } int main() { E e = Pair(A { 1 }, 7); switch e { case Pair(take f, tag): A local = A { 9 }; print_int(tag); case Empty: println(); } print_string(\"after\"); return 0; }"
            ),
            "7dropA9dropA1after"
        );
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } enum E { Pair(A first, A second), Empty } int main() { E e = Pair(A { 1 }, A { 2 }); switch e { case Pair(take f, g): print_int(f.id); print_int(g.id); case Empty: return 0; } print_string(\"after\"); return 0; }"
            ),
            "12dropA1afterdropA2"
        );
        assert_eq!(
            output(
                "enum E { Some(int v), None } int main() { E e = Some(1); switch e { case Some(take v): print_int(v); case None: return 0; } return 0; }"
            ),
            "1"
        );
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } enum E { Hold(A f), Other(A g) } int main() { E e = Other(A { 2 }); if e is Hold(take f) { print_int(f.id); } return 0; }"
            ),
            "dropA2"
        );
    }

    #[test]
    fn temporary_fields_drop_remainder_and_custom_drop() {
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } struct P { A a; int tag; } P make() { return P { A { 1 }, 2 }; } int main() { print_int(make().tag); return 0; }"
            ),
            "2dropA1"
        );
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } struct P { A a; int tag; } void drop(inout P p) { print_string(\"dropP\"); } P make() { return P { A { 1 }, 2 }; } int main() { print_int(make().tag); return 0; }"
            ),
            "2dropPdropA1"
        );
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } struct P { A first; A second; int tag; } P make() { return P { A { 1 }, A { 2 }, 3 }; } int main() { A x = make().first; print_int(x.id); return 0; }"
            ),
            "dropA21dropA1"
        );
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } struct P { A first; A second; int tag; } P make() { return P { A { 1 }, A { 2 }, 3 }; } void read(A a) { print_int(a.id); } int main() { read(make().first); return 0; }"
            ),
            "1dropA2dropA1"
        );
    }

    #[test]
    fn interprets_m3_generic_structs_and_inference() {
        let result = run_src(
            "struct Box<T> { T value; } int main() { Box<int> b = Box { value = 7 }; Box b2 = { value = 8 }; Box<Box<int>> nested = Box { value = Box { value = 9 } }; print_int(b.value + b2.value + nested.value.value); return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "24");

        let result = run_src(
            "struct Box<T> { T value; } int main() { Box<int> b = Box { value = 1 }; Box<int> c = b; c.value = 2; print_int(b.value); print_int(c.value); return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "12");
    }

    #[test]
    fn interprets_m3_generic_functions_and_drops() {
        let result = run_src(
            "struct F { int id; } void drop(inout F f) { print_string(\"drop\"); print_int(f.id); } struct Box<T> { T value; } T max<T: Ordered + Copyable>(T a, T b) { if (a < b) { return b; } return a; } T id<T>(take T x) { return x; } void consume<T>(take T x) { } int main() { print_int(max(3, 7)); Box<F> b = Box { value = F { 1 } }; consume(b); F f2 = id(F { 2 }); print_int(f2.id); return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "7drop12drop2");
    }

    #[test]
    fn interprets_m3_prelude_option_and_result() {
        let result = run_src(
            "int main() { Option<int> x = Some(3); Option<int> n = None; Option<int> q = Option.Some(4); Option<int> qn = Option.None; switch x { case Some(v): print_int(v); case None: println(); } if n is None { print_string(\"none\"); } Result<int, string> r = Ok(5); Result<int, string> e = Error(\"bad\"); switch e { case Ok(v): print_int(v); case Error(msg): print_string(msg); } return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "3nonebad");
        assert_eq!(result.exit_code, 0);
    }

    #[test]
    fn interprets_m3_generic_enum_take_patterns_and_drops() {
        let result = run_src(
            "struct F { int id; } void drop(inout F f) { print_string(\"drop\"); print_int(f.id); } Option<T> wrap<T>(take T value) { return Some(value); } int main() { Option<F> o = wrap(F { 1 }); if o is Some(take f) { print_int(f.id); } return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "1drop1");

        let result = run_src(
            "struct F { int id; } void drop(inout F f) { print_string(\"drop\"); print_int(f.id); } int main() { Option<F> o = Some(F { 2 }); if o is Some(v) { print_int(v.id); } print_string(\"after\"); return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "2afterdrop2");

        let result = run_src(
            "enum Either<A, B> { Left(A left), Right(B right) } int main() { Either<int, string> e = Right(\"ok\"); switch e { case Left(v): print_int(v); case Right(s): print_string(s); } return 0; }",
        )
        .unwrap();
        assert_eq!(result.output, "ok");
    }

    #[test]
    fn interprets_m3_overloaded_operators() {
        let src = "struct Point { int x; int y; } bool equal(Point a, Point b) { return a.x == b.x && a.y == b.y; } bool less(Point a, Point b) { if (a.x != b.x) { return a.x < b.x; } return a.y < b.y; } Point add(Point a, Point b) { return Point { a.x + b.x, a.y + b.y }; } Point sub(Point a, Point b) { return Point { a.x - b.x, a.y - b.y }; } Point mul(Point a, Point b) { return Point { a.x * b.x, a.y * b.y }; } Point div(Point a, Point b) { return Point { a.x / b.x, a.y / b.y }; } Point rem(Point a, Point b) { return Point { a.x % b.x, a.y % b.y }; } int main() { Point p = { 1, 2 }; Point q = { 1, 3 }; Point r = { 2, 1 }; print_bool(p == q); print_bool(p != q); print_bool(p < q); print_bool(p <= q); print_bool(p > q); print_bool(r > p); print_bool(p >= q); print_bool(p >= p); Point s = p + q; print_int(s.x); print_int(s.y); print_int((r - p).x); print_int((r * p).y); print_int((r / p).y); print_int((r % p).y); return 0; }";
        let result = run_src(src).unwrap();
        assert_eq!(result.output, "falsetruetruetruefalsetruefalsetrue251201");
    }

    #[test]
    fn interprets_m3_generic_constraints_and_interface_methods() {
        let src = "struct Point { int x; int y; } bool equal(Point a, Point b) { return a.x == b.x && a.y == b.y; } bool less(Point a, Point b) { return a.x < b.x || (a.x == b.x && a.y < b.y); } Point add(Point a, Point b) { return Point { a.x + b.x, a.y + b.y }; } T max<T: Ordered + Copyable>(T a, T b) { if (a < b) { return b; } return a; } bool same<T: Equatable>(T a, T b) { return a == b; } T add2<T: Add + Copyable>(T a, T b) { return a + b; } bool eq_method<T: Equatable>(T a, T b) { return a.equal(b); } bool less_method<T: Ordered>(T a, T b) { return a.less(b); } bool less_plain<T: Ordered>(T a, T b) { return less(a, b); } int main() { Point p = { 1, 2 }; Point q = { 3, 4 }; print_int(max(3, 7)); Point m = max(p, q); print_int(m.x); print_bool(same(4, 4)); print_bool(same(true, false)); print_bool(same(\"a\", \"a\")); print_bool(same(p, p)); print_int(add2(2, 5)); Point s = add2(p, q); print_int(s.x); print_bool(eq_method(p, q)); print_bool(less_method(p, q)); print_bool(less_plain(1, 2)); return 0; }";
        let result = run_src(src).unwrap();
        assert_eq!(result.output, "73truefalsetruetrue74falsetruetrue");
    }

    #[test]
    fn interprets_m3_generic_witnesses_and_drop_constraints() {
        let src = "struct Box<T> { T value; } bool less<T: Ordered>(Box<T> a, Box<T> b) { return a.value < b.value; } T max<T: Ordered + Copyable>(T a, T b) { if (a < b) { return b; } return a; } int main() { Box<int> a = Box { value = 1 }; Box<int> b = Box { value = 2 }; Box<int> m = max(a, b); print_int(m.value); return 0; }";
        let result = run_src(src).unwrap();
        assert_eq!(result.output, "2");

        let src = "struct F { int id; } void drop(inout F f) { print_string(\"drop\"); print_int(f.id); } bool less(F a, F b) { return a.id < b.id; } T max_take<T: Ordered>(take T a, take T b) { if (a < b) { return b; } return a; } int main() { F a = F { 1 }; F b = F { 2 }; F m = max_take(a, b); print_string(\"m\"); print_int(m.id); return 0; }";
        let result = run_src(src).unwrap();
        assert_eq!(result.output, "drop1m2drop2");

        let src = "T div2<T: Div + Copyable>(T a, T b) { return a / b; } int main() { print_int(div2(5, 0)); return 0; }";
        let err = run_src(src).unwrap_err();
        assert_eq!(err, "runtime error: division by zero");
    }

    #[test]
    fn interprets_m3_constrained_calls_on_temporary_receivers() {
        let src = "T pass<T: Ordered>(take T x) { return x; } bool check<T: Ordered>(take T a, take T b) { return pass(a).less(b); } bool check2<T: Ordered>(take T a, take T b) { return less(pass(a), b); } int main() { print_bool(check(1, 2)); print_bool(check(3, 2)); print_bool(check2(1, 2)); return 0; }";
        let result = run_src(src).unwrap();
        assert_eq!(result.output, "truefalsetrue");

        let src = "struct Point { int x; } bool less(Point a, Point b) { return a.x < b.x; } T pass<T: Ordered>(take T x) { return x; } bool check<T: Ordered>(take T a, take T b) { return less(pass(a), b); } int main() { Point p = { 1 }; Point q = { 2 }; print_bool(check(p, q)); return 0; }";
        let result = run_src(src).unwrap();
        assert_eq!(result.output, "true");
    }

    #[test]
    fn interprets_m3_custom_interface_witnesses() {
        let src = "interface Printable { string to_string(Self self); } struct Point { int x; } string to_string(Point p) { return \"pt\"; } string render<T: Printable>(T x) { return x.to_string(); } string render2<T: Printable>(T x) { return to_string(x); } int main() { Point p = { 1 }; print_string(render(p)); print_string(render2(p)); return 0; }";
        let result = run_src(src).unwrap();
        assert_eq!(result.output, "ptpt");
    }

    #[test]
    fn interprets_m4_try_fail_and_bare_returns() {
        let src = "Result<int, string> parse(int x) { if (x == 0) { return Error(\"zero\"); } return 7; } Result<int, string> use(int x) { int n = try parse(x); return n; } int main() { int a = try use(1) catch e { return 1; }; int b = try use(0) catch e { print_string(e); return 8080; }; print_int(a + b); return 0; }";
        let result = run_src(src).unwrap();
        assert_eq!(result.output, "zero8087");
        assert_eq!(result.exit_code, 0);

        let src = "Result<T, E> id_ok<T, E>(take T x) { return x; } Result<T, E> id_err<T, E>(take E e) { return e; } int main() { Result<int, string> a = id_ok(5); Result<int, string> b = id_err(\"bad\"); int x = try a catch e { print_string(e); return 1; }; int y = try b catch e { print_string(e); return 2; }; print_int(x + y); return 0; }";
        assert_eq!(output(src), "bad7");

        let src = "Result<Result<int, string>, string> inner() { return Ok(Ok(3)); } Result<Result<int, string>, string> outer() { return inner(); } int main() { Result<Result<int, string>, string> r = outer(); Result<int, string> inner_r = try r catch e { return Ok(1); }; int v = try inner_r catch e { return 2; }; print_int(v); return 0; }";
        assert_eq!(output(src), "3");
        let src = "Result<Result<int, string>, string> outer() { return Ok(Ok(4)); } int main() { Result<Result<int, string>, string> r = outer(); Result<int, string> inner_r = try r catch e { return Ok(1); }; int v = try inner_r catch e { return 2; }; print_int(v); return 0; }";
        assert_eq!(output(src), "4");
    }

    #[test]
    fn interprets_m4_statement_catch_and_catch_returns() {
        let src = "int main() { Result<int, string> r = Error(\"e\"); try r catch e { print_string(e); }; Result<int, string> r2 = Error(\"x\"); try r2 catch e { print_string(\"caught\"); return; print_string(\"never\"); }; print_string(\"done\"); Result<int, string> ok = Ok(5); try ok catch e { print_string(\"bad\"); }; print_string(\"end\"); return 0; }";
        assert_eq!(output(src), "ecaughtdoneend");

        let src = "int f(Result<int, string> r) { int n = try r catch e { int i = 0; while (i < 3) { if (i == 1) { return 42; } print_int(i); i = i + 1; } return 99; }; return n; } int main() { Result<int, string> bad = Error(\"e\"); print_int(f(bad)); Result<int, string> good = Ok(5); print_int(f(good)); return 0; }";
        assert_eq!(output(src), "0425");

        let src = "int main() { Result<int, string> bad = Error(\"e\"); try bad catch e { while (true) { print_string(\"in\"); return; } }; print_string(\"after\"); return 0; }";
        assert_eq!(output(src), "inafter");
    }

    #[test]
    fn interprets_m4_nested_try_catch_and_fail_bypass() {
        let src = "int main() { Result<int, string> r = Error(\"a\"); int n = try r catch e0 { Result<int, string> r2 = Error(\"b\"); int m = try r2 catch e0 { print_string(e0); return 2; }; print_string(e0); return m; }; print_int(n); return 0; }";
        assert_eq!(output(src), "ba2");

        let src = "Result<int, string> f(Result<int, string> r) { int n = try r catch e { int m = try Error(\"inner\") catch e2 { print_string(e2); return 5; }; print_string(\"outer\"); return m; }; return n; } int main() { int x = try f(Error(\"outererr\")) catch e { return 9; }; print_int(x); return 0; }";
        assert_eq!(output(src), "innerouter5");

        let src = "Result<int, string> f(Result<int, string> r) { int n = try r catch e { print_string(\"H\"); fail e; }; return n; } int main() { int x = try f(Error(\"E\")) catch e { print_string(\"C\"); print_string(e); return 0; }; return 0; }";
        assert_eq!(output(src), "HCE");
    }

    #[test]
    fn interprets_m4_drops_on_fail_catch_and_error_paths() {
        let src = "struct F { int id; } void drop(inout F f) { print_string(\"d\"); print_int(f.id); } Result<int, string> boom() { F a = F { 1 }; F b = F { 2 }; fail \"bad\"; } Result<int, string> wrap() { F c = F { 3 }; int x = try boom() catch e { F h = F { 4 }; print_string(\"h\"); fail e; }; return x; } int main() { Result<int, string> r = Error(\"start\"); F m = F { 5 }; int v = try wrap() catch e { print_string(e); return 7; }; return 0; }";
        assert_eq!(output(src), "d2d1hd4d3badd5");

        let src = "struct F { int id; } void drop(inout F f) { print_string(\"d\"); print_int(f.id); } Result<F, string> get(int x) { if (x == 0) { return Error(\"e\"); } return F { 1 }; } int main() { F out = try get(0) catch e { F c = F { 2 }; return F { 3 }; }; print_string(\"out\"); print_int(out.id); return 0; }";
        assert_eq!(output(src), "d2out3d3");

        let src = "struct F { int id; } void drop(inout F f) { print_string(\"d\"); print_int(f.id); } int main() { Result<F, string> r = Ok(F { 1 }); F x = try r catch e { return F { 2 }; }; print_int(x.id); return 0; }";
        assert_eq!(output(src), "1d1");

        let src = "struct F { int id; } void drop(inout F f) { print_string(\"d\"); print_int(f.id); } int main() { Result<int, F> r = Error(F { 6 }); int n = try r catch e { print_string(\"id\"); print_int(e.id); return 0; }; return n; }";
        assert_eq!(output(src), "id6d6");
    }

    #[test]
    fn interprets_m4_runtime_errors_are_not_caught() {
        let src = "Result<int, string> div(int x) { print_int(10 / x); return 0; } int main() { int n = try div(0) catch e { print_string(\"caught\"); return 1; }; return n; }";
        assert_eq!(run_src(src).unwrap_err(), "runtime error: division by zero");
        let src = "Result<int, string> overflow() { int x = 9223372036854775807; return x + 1; } int main() { int n = try overflow() catch e { print_string(\"caught\"); return 1; }; return n; }";
        assert_eq!(run_src(src).unwrap_err(), "runtime error: integer overflow");
    }

    #[test]
    fn interprets_m4_drops_owned_values_before_try_failure_in_expressions() {
        let base = "struct F { int id; } void drop(inout F f) { print_string(\"d\"); print_int(f.id); } Result<int, string> bad_i() { fail \"no\"; } ";
        let tail = " int main() { int n = try caller() catch e { print_string(\"caught\"); return 0; }; return n; }";

        let src = format!(
            "{}void consume2(take F f, int x) {{ print_int(x); }} Result<int, string> caller() {{ F x = F {{ 1 }}; consume2(x, try bad_i()); return 0; }}{}",
            base, tail
        );
        assert_eq!(output(&src), "d1caught");

        let src = format!(
            "{}void consume_generic<T>(take T a, int x) {{ print_int(x); }} Result<int, string> caller() {{ F x = F {{ 4 }}; consume_generic(x, try bad_i()); return 0; }}{}",
            base, tail
        );
        assert_eq!(output(&src), "d4caught");

        let src = format!(
            "{}void consume_method(take F self, int x) {{ print_int(x); }} Result<int, string> caller() {{ F x = F {{ 5 }}; x.consume_method(try bad_i()); return 0; }}{}",
            base, tail
        );
        assert_eq!(output(&src), "d5caught");

        let src = format!(
            "{}struct S {{ F a; int b; }} Result<int, string> caller() {{ F x = F {{ 2 }}; S s = S {{ a = x, b = try bad_i() }}; return s.b; }}{}",
            base, tail
        );
        assert_eq!(output(&src), "d2caught");

        let src = format!(
            "{}enum Pair {{ P(F f, int n) }} Result<int, string> caller() {{ F x = F {{ 3 }}; Pair p = P(x, try bad_i()); return 0; }}{}",
            base, tail
        );
        assert_eq!(output(&src), "d3caught");
    }

    #[test]
    fn custom_drop_sees_partially_moved_values_without_internal_error() {
        assert_eq!(
            output(
                "struct A { int id; } void drop(inout A a) { print_string(\"dropA\"); print_int(a.id); } enum E { Pair(A a, int tag), Empty } void drop(inout E e) { print_string(\"dropE\"); switch e { case Pair(a, tag): print_int(tag); case Empty: println(); } } int main() { E e = E.Pair(A { 1 }, 7); switch e { case Pair(take a, tag): print_int(tag); case Empty: return 0; } return 0; }"
            ),
            "7dropA1dropE7"
        );
        assert_eq!(
            run_src(
                "struct A { int id; } void drop(inout A a) {} struct Box { A f; int tag; } void drop(inout Box b) { print_int(b.f.id); } void consume(take A a) {} int main() { Box b = Box { A { 1 }, 2 }; consume(b.f); return 0; }"
            )
            .unwrap_err(),
            "runtime error: use of moved value 'f'"
        );
    }
}
