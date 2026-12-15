pub mod ast;
pub mod builtins;
pub mod check;
pub mod const_eval;
pub mod diag;
pub mod interp;
pub mod lexer;
pub mod parser;
pub mod prelude;
pub mod span;

use ast::Program;
use diag::Diagnostic;

pub use interp::RunResult;

pub fn parse_source(src: &str) -> Result<Program, Diagnostic> {
    let tokens = lexer::lex(src)?;
    parser::parse(&tokens)
}

pub fn check_source(src: &str) -> Result<Program, Vec<Diagnostic>> {
    let program = parse_source(src).map_err(|d| vec![d])?;
    let program = prelude::merge(program);
    check::check(&program)?;
    Ok(program)
}

pub fn run_source(src: &str) -> Result<RunResult, Vec<Diagnostic>> {
    let program = check_source(src)?;
    interp::run(&program).map_err(|d| vec![d])
}
