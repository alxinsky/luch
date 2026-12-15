use std::fmt;

use crate::span::Span;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Type {
    Int,
    Bool,
    String,
    Void,
    Named(String),
    Generic { name: String, args: Vec<Type> },
    SelfType,
    Infer(u32),
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Int => write!(f, "int"),
            Type::Bool => write!(f, "bool"),
            Type::String => write!(f, "string"),
            Type::Void => write!(f, "void"),
            Type::Named(name) => write!(f, "{}", name),
            Type::Generic { name, args } => {
                write!(f, "{}<", name)?;
                for (i, arg) in args.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}", arg)?;
                }
                write!(f, ">")
            }
            Type::SelfType => write!(f, "Self"),
            Type::Infer(n) => write!(f, "_{}", n),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub types: Vec<TypeDecl>,
    pub functions: Vec<Function>,
    pub interfaces: Vec<InterfaceDecl>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypeParamDecl {
    pub name: String,
    pub name_span: Span,
    pub bounds: Vec<TypeParamBound>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypeParamBound {
    pub name: String,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InterfaceDecl {
    pub name: String,
    pub name_span: Span,
    pub methods: Vec<InterfaceMethod>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InterfaceMethod {
    pub name: String,
    pub name_span: Span,
    pub params: Vec<Param>,
    pub ret: Type,
    pub ret_span: Span,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TypeDecl {
    Struct(StructDecl),
    Enum(EnumDecl),
}

#[derive(Clone, Debug, PartialEq)]
pub struct StructDecl {
    pub name: String,
    pub name_span: Span,
    pub type_params: Vec<TypeParamDecl>,
    pub fields: Vec<FieldDecl>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EnumDecl {
    pub name: String,
    pub name_span: Span,
    pub type_params: Vec<TypeParamDecl>,
    pub variants: Vec<VariantDecl>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldDecl {
    pub ty: Type,
    pub ty_span: Span,
    pub name: String,
    pub name_span: Span,
    pub default: Option<Expr>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VariantDecl {
    pub name: String,
    pub name_span: Span,
    pub fields: Vec<FieldDecl>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    pub name: String,
    pub type_params: Vec<TypeParamDecl>,
    pub params: Vec<Param>,
    pub ret: Type,
    pub ret_span: Span,
    pub body: Block,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamConvention {
    ReadOnly,
    Inout,
    Take,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub convention: ParamConvention,
    pub ty: Type,
    pub ty_span: Span,
    pub name: String,
    pub name_span: Span,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IfStmt {
    pub cond: IfCond,
    pub then_block: Block,
    pub else_branch: Option<ElseBranch>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum IfCond {
    Expr(Expr),
    Is {
        expr: Expr,
        pattern: Pattern,
        span: Span,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum ElseBranch {
    Else(Block),
    ElseIf(Box<IfStmt>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct LValue {
    pub root: String,
    pub root_span: Span,
    pub fields: Vec<FieldStep>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldStep {
    pub name: String,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SwitchArm {
    pub patterns: Vec<Pattern>,
    pub is_default: bool,
    pub body: Vec<Stmt>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    pub kind: PatternKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PatternKind {
    Variant {
        enum_name: Option<(String, Span)>,
        variant: String,
        variant_span: Span,
        bindings: Vec<PatternBinding>,
    },
    Literal(Literal),
    Name(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct CatchClause {
    pub binder: String,
    pub binder_span: Span,
    pub body: Block,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PatternBinding {
    pub is_take: bool,
    pub name: String,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Literal {
    Int(i64),
    Bool(bool),
    Str(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stmt {
    Let {
        is_const: bool,
        ty: Type,
        ty_span: Span,
        name: String,
        name_span: Span,
        init: Expr,
        span: Span,
    },
    Assign {
        target: LValue,
        value: Expr,
        span: Span,
    },
    Return {
        value: Option<Expr>,
        span: Span,
    },
    Fail {
        value: Expr,
        span: Span,
    },
    If(IfStmt),
    While {
        cond: Expr,
        body: Block,
        span: Span,
    },
    Switch {
        scrutinee: Expr,
        arms: Vec<SwitchArm>,
        span: Span,
    },
    Block(Block),
    Expr(Expr),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StructLiteralFields {
    Positional(Vec<Expr>),
    Named(Vec<NamedField>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct NamedField {
    pub name: String,
    pub name_span: Span,
    pub value: Expr,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Int(i64, Span),
    Bool(bool, Span),
    Str(String, Span),
    Ident(String, Span),
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
        span: Span,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
        span: Span,
    },
    Call {
        name: String,
        args: Vec<Expr>,
        span: Span,
    },
    Field {
        object: Box<Expr>,
        field: String,
        field_span: Span,
        span: Span,
    },
    QualifiedCall {
        type_name: String,
        type_name_span: Span,
        variant: String,
        variant_span: Span,
        args: Vec<Expr>,
        span: Span,
    },
    StructLiteral {
        type_name: Option<(String, Span)>,
        fields: StructLiteralFields,
        span: Span,
    },
    MethodCall {
        receiver: Box<Expr>,
        method: String,
        method_span: Span,
        args: Vec<Expr>,
        span: Span,
    },
    Try {
        expr: Box<Expr>,
        catch: Option<CatchClause>,
        span: Span,
    },
}
