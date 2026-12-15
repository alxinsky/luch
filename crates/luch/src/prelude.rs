use crate::ast::Program;
use crate::lexer;
use crate::parser;

pub const SOURCE: &str = r#"
interface Equatable {
    bool equal(Self a, Self b);
}

interface Ordered {
    bool less(Self a, Self b);
}

interface Add {
    Self add(Self a, Self b);
}

interface Sub {
    Self sub(Self a, Self b);
}

interface Mul {
    Self mul(Self a, Self b);
}

interface Div {
    Self div(Self a, Self b);
}

interface Rem {
    Self rem(Self a, Self b);
}

enum Option<T> {
    Some(T value),
    None,
}

enum Result<T, E> {
    Ok(T value),
    Error(E error),
}
"#;

pub fn program() -> Program {
    let tokens = lexer::lex(SOURCE).expect("prelude lexing failed");
    parser::parse(&tokens).expect("prelude parsing failed")
}

pub fn merge(user: Program) -> Program {
    let mut prelude = program();
    prelude.types.extend(user.types);
    prelude.functions.extend(user.functions);
    prelude.interfaces.extend(user.interfaces);
    prelude
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prelude_is_valid_source() {
        let program = program();
        assert_eq!(program.interfaces.len(), 7);
        assert_eq!(program.types.len(), 2);
    }
}
