use crate::ast::{BinaryOp, Expr, Type, UnaryOp};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConstValue {
    Int(i64),
    Bool(bool),
    Str(String),
}

impl ConstValue {
    pub fn ty(&self) -> Type {
        match self {
            ConstValue::Int(_) => Type::Int,
            ConstValue::Bool(_) => Type::Bool,
            ConstValue::Str(_) => Type::String,
        }
    }
}

pub fn eval(expr: &Expr) -> Result<ConstValue, String> {
    match expr {
        Expr::Int(n, _) => Ok(ConstValue::Int(*n)),
        Expr::Bool(b, _) => Ok(ConstValue::Bool(*b)),
        Expr::Str(s, _) => Ok(ConstValue::Str(s.clone())),
        Expr::Unary { op, expr, .. } => {
            let value = eval(expr)?;
            match op {
                UnaryOp::Neg => match value {
                    ConstValue::Int(n) => n
                        .checked_neg()
                        .map(ConstValue::Int)
                        .ok_or_else(|| "integer overflow in constant expression".to_string()),
                    other => Err(format!("operator '-' expects int, found {}", other.ty())),
                },
                UnaryOp::Not => match value {
                    ConstValue::Bool(b) => Ok(ConstValue::Bool(!b)),
                    other => Err(format!("operator '!' expects bool, found {}", other.ty())),
                },
            }
        }
        Expr::Binary {
            op, left, right, ..
        } => {
            let left_value = eval(left)?;
            let right_value = eval(right)?;
            match op {
                BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => {
                    let (a, b) = match (&left_value, &right_value) {
                        (ConstValue::Int(a), ConstValue::Int(b)) => (*a, *b),
                        _ => {
                            return Err(format!(
                                "cannot apply '{}' to {} and {}",
                                binary_symbol(*op),
                                left_value.ty(),
                                right_value.ty()
                            ))
                        }
                    };
                    let result = match op {
                        BinaryOp::Add => a.checked_add(b),
                        BinaryOp::Sub => a.checked_sub(b),
                        BinaryOp::Mul => a.checked_mul(b),
                        BinaryOp::Div => {
                            if b == 0 {
                                return Err("division by zero in constant expression".to_string());
                            }
                            a.checked_div(b)
                        }
                        BinaryOp::Rem => {
                            if b == 0 {
                                return Err("remainder by zero in constant expression".to_string());
                            }
                            a.checked_rem(b)
                        }
                        _ => unreachable!(),
                    };
                    result
                        .map(ConstValue::Int)
                        .ok_or_else(|| "integer overflow in constant expression".to_string())
                }
                BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                    let (a, b) = match (&left_value, &right_value) {
                        (ConstValue::Int(a), ConstValue::Int(b)) => (*a, *b),
                        _ => {
                            return Err(format!(
                                "cannot apply '{}' to {} and {}",
                                binary_symbol(*op),
                                left_value.ty(),
                                right_value.ty()
                            ))
                        }
                    };
                    let result = match op {
                        BinaryOp::Lt => a < b,
                        BinaryOp::Le => a <= b,
                        BinaryOp::Gt => a > b,
                        BinaryOp::Ge => a >= b,
                        _ => unreachable!(),
                    };
                    Ok(ConstValue::Bool(result))
                }
                BinaryOp::Eq | BinaryOp::Ne => {
                    let same_primitive = left_value.ty() == right_value.ty()
                        && matches!(
                            left_value,
                            ConstValue::Int(_) | ConstValue::Bool(_) | ConstValue::Str(_)
                        );
                    if !same_primitive {
                        return Err(format!(
                            "cannot apply '{}' to {} and {}",
                            binary_symbol(*op),
                            left_value.ty(),
                            right_value.ty()
                        ));
                    }
                    let equal = left_value == right_value;
                    Ok(ConstValue::Bool(match op {
                        BinaryOp::Eq => equal,
                        BinaryOp::Ne => !equal,
                        _ => unreachable!(),
                    }))
                }
                BinaryOp::And | BinaryOp::Or => {
                    let (a, b) = match (&left_value, &right_value) {
                        (ConstValue::Bool(a), ConstValue::Bool(b)) => (*a, *b),
                        _ => {
                            return Err(format!(
                                "cannot apply '{}' to {} and {}",
                                binary_symbol(*op),
                                left_value.ty(),
                                right_value.ty()
                            ))
                        }
                    };
                    Ok(ConstValue::Bool(match op {
                        BinaryOp::And => a && b,
                        BinaryOp::Or => a || b,
                        _ => unreachable!(),
                    }))
                }
            }
        }
        _ => Err("constant expression expected".to_string()),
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
    use crate::ast::{BinaryOp, Expr, UnaryOp};
    use crate::span::Span;

    fn span() -> Span {
        Span::new(0, 0)
    }

    fn bin(op: BinaryOp, left: Expr, right: Expr) -> Expr {
        Expr::Binary {
            op,
            left: Box::new(left),
            right: Box::new(right),
            span: span(),
        }
    }

    #[test]
    fn evaluates_constant_literals_and_checked_operators() {
        assert_eq!(eval(&Expr::Int(7, span())), Ok(ConstValue::Int(7)));
        assert_eq!(eval(&Expr::Bool(true, span())), Ok(ConstValue::Bool(true)));
        assert_eq!(
            eval(&Expr::Str("hi".into(), span())),
            Ok(ConstValue::Str("hi".into()))
        );
        let expr = bin(
            BinaryOp::Add,
            Expr::Int(1, span()),
            bin(BinaryOp::Mul, Expr::Int(2, span()), Expr::Int(3, span())),
        );
        assert_eq!(eval(&expr), Ok(ConstValue::Int(7)));
        let expr = Expr::Unary {
            op: UnaryOp::Neg,
            expr: Box::new(Expr::Int(5, span())),
            span: span(),
        };
        assert_eq!(eval(&expr), Ok(ConstValue::Int(-5)));
    }

    #[test]
    fn reports_constant_expression_errors() {
        assert_eq!(
            eval(&Expr::Ident("x".into(), span())),
            Err("constant expression expected".to_string())
        );
        assert_eq!(
            eval(&bin(
                BinaryOp::Div,
                Expr::Int(1, span()),
                Expr::Int(0, span())
            )),
            Err("division by zero in constant expression".to_string())
        );
        assert_eq!(
            eval(&bin(
                BinaryOp::Rem,
                Expr::Int(1, span()),
                Expr::Int(0, span())
            )),
            Err("remainder by zero in constant expression".to_string())
        );
        assert_eq!(
            eval(&bin(
                BinaryOp::Add,
                Expr::Int(i64::MAX, span()),
                Expr::Int(1, span())
            )),
            Err("integer overflow in constant expression".to_string())
        );
        assert_eq!(
            eval(&bin(
                BinaryOp::Add,
                Expr::Bool(true, span()),
                Expr::Int(1, span())
            )),
            Err("cannot apply '+' to bool and int".to_string())
        );
        assert_eq!(
            eval(&Expr::Unary {
                op: UnaryOp::Neg,
                expr: Box::new(Expr::Bool(true, span())),
                span: span(),
            }),
            Err("operator '-' expects int, found bool".to_string())
        );
    }
}
