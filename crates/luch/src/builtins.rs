use crate::ast::Type;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    PrintInt,
    PrintString,
    PrintBool,
    Println,
}

#[derive(Clone, Copy, Debug)]
pub struct BuiltinSig {
    pub builtin: Builtin,
    pub params: &'static [Type],
    pub ret: Type,
}

const INT: &[Type] = &[Type::Int];
const STRING: &[Type] = &[Type::String];
const BOOL: &[Type] = &[Type::Bool];
const NONE: &[Type] = &[];

pub fn lookup(name: &str) -> Option<BuiltinSig> {
    match name {
        "print_int" => Some(BuiltinSig {
            builtin: Builtin::PrintInt,
            params: INT,
            ret: Type::Void,
        }),
        "print_string" => Some(BuiltinSig {
            builtin: Builtin::PrintString,
            params: STRING,
            ret: Type::Void,
        }),
        "print_bool" => Some(BuiltinSig {
            builtin: Builtin::PrintBool,
            params: BOOL,
            ret: Type::Void,
        }),
        "println" => Some(BuiltinSig {
            builtin: Builtin::Println,
            params: NONE,
            ret: Type::Void,
        }),
        _ => None,
    }
}
