use crate::ast::{Expr, Program, Resolved, Stmt};
use crate::environment::Environment;
use crate::token::{Token, TokenType};
use crate::value::Value;

pub struct RuntimeError {
    pub line: usize,
    pub message: String,
}

/// Why a statement stopped early. An error unwinds to `main`; a `return` unwinds only as
/// far as the call that started the function, which is why both travel the same way. Rust
/// gives `?` for free on a `Result`, and a `return` is exactly a non-local exit.
enum Flow {
    Error(RuntimeError),
    Return(Value),
}

type Exec<T> = Result<T, Flow>;

/// Kobo's call stack is the Rust call stack: `call` calls `execute` calls `evaluate`
/// calls `call`. Running off the end of it aborts the process with no diagnostic, so the
/// depth is capped instead. Measured on this toolchain, the real limit is near 1,500
/// frames; 500 leaves room for a deeply nested expression inside every one of them.
pub const MAX_FRAMES: usize = 500;

pub fn interpret(program: &Program) -> Result<(), RuntimeError> {
    let mut env = Environment::new();
    for stmt in &program.stmts {
        match execute(stmt, &mut env, program) {
            Ok(()) => {}
            // `return` outside any function ends the program (spec section 3.1).
            Err(Flow::Return(_)) => return Ok(()),
            Err(Flow::Error(e)) => return Err(e),
        }
    }
    Ok(())
}

fn execute(stmt: &Stmt, env: &mut Environment, program: &Program) -> Exec<()> {
    match stmt {
        Stmt::Expression(expr) => {
            evaluate(expr, env, program)?;
        }
        Stmt::Print(expr) => println!("{}", evaluate(expr, env, program)?),
        Stmt::Var {
            name, initialiser, ..
        } => {
            let value = match initialiser {
                Some(expr) => evaluate(expr, env, program)?,
                None => Value::Nil,
            };
            env.declare(&name.lexeme, value);
        }
        Stmt::Block { body, .. } => {
            env.push_scope();
            let result = body.iter().try_for_each(|stmt| execute(stmt, env, program));
            env.pop_scope();
            result?;
        }
        Stmt::If {
            condition,
            then_branch,
            else_branch,
        } => {
            if evaluate(condition, env, program)?.is_truthy() {
                execute(then_branch, env, program)?;
            } else if let Some(branch) = else_branch {
                execute(branch, env, program)?;
            }
        }
        Stmt::While { condition, body } => {
            while evaluate(condition, env, program)?.is_truthy() {
                execute(body, env, program)?;
            }
        }
        Stmt::Function { index, name, .. } => {
            let value = Value::Function {
                index: *index,
                name: name.clone(),
            };
            env.declare(name, value);
        }
        Stmt::Return(value) => {
            let value = match value {
                Some(expr) => evaluate(expr, env, program)?,
                None => Value::Nil,
            };
            return Err(Flow::Return(value));
        }
        Stmt::Assert { condition, line } => {
            if !evaluate(condition, env, program)?.is_truthy() {
                return Err(err(*line, "Assertion failed."));
            }
        }
    }
    Ok(())
}

fn evaluate(expr: &Expr, env: &mut Environment, program: &Program) -> Exec<Value> {
    match expr {
        Expr::Literal { value, .. } => Ok(value.clone()),
        Expr::Grouping(inner) => evaluate(inner, env, program),
        Expr::Variable { name, at } => match at {
            Resolved::Local { depth, .. } => env
                .get_at(*depth, &name.lexeme)
                .cloned()
                .ok_or_else(|| undefined(name)),
            Resolved::Global => env
                .get_global(&name.lexeme)
                .cloned()
                .ok_or_else(|| undefined(name)),
        },
        Expr::Assign { name, value, at } => {
            let value = evaluate(value, env, program)?;
            let assigned = match at {
                Resolved::Local { depth, .. } => env.assign_at(*depth, &name.lexeme, value.clone()),
                Resolved::Global => env.assign_global(&name.lexeme, value.clone()),
            };
            if assigned {
                Ok(value)
            } else {
                Err(undefined(name))
            }
        }
        Expr::Call {
            callee,
            paren,
            args,
        } => {
            let callee = evaluate(callee, env, program)?;
            let mut values = Vec::with_capacity(args.len());
            for arg in args {
                values.push(evaluate(arg, env, program)?);
            }
            match callee {
                Value::Function { index, .. } => call(index, values, paren.line, env, program),
                _ => Err(err(paren.line, "This value is not a function.")),
            }
        }
        Expr::Unary { op, right } => {
            let value = evaluate(right, env, program)?;
            match op.kind {
                TokenType::Bang => Ok(Value::Bool(!value.is_truthy())),
                TokenType::Minus => match value {
                    Value::Number(number) => Ok(Value::Number(-number)),
                    _ => Err(err(op.line, "Operand must be a number.")),
                },
                _ => unreachable!("parser only constructs valid unary operators"),
            }
        }
        Expr::Binary { left, op, right } => {
            let left = evaluate(left, env, program)?;
            let right = evaluate(right, env, program)?;
            match op.kind {
                TokenType::EqualEqual => Ok(Value::Bool(left == right)),
                TokenType::BangEqual => Ok(Value::Bool(left != right)),
                TokenType::Greater => compare(left, right, op.line, |a, b| a > b),
                TokenType::GreaterEqual => compare(left, right, op.line, |a, b| a >= b),
                TokenType::Less => compare(left, right, op.line, |a, b| a < b),
                TokenType::LessEqual => compare(left, right, op.line, |a, b| a <= b),
                TokenType::Plus => match (left, right) {
                    (Value::Number(a), Value::Number(b)) => Ok(Value::Number(a + b)),
                    (Value::Str(a), Value::Str(b)) => Ok(Value::Str(a + &b)),
                    _ => Err(err(op.line, "Operands must be two numbers or two strings.")),
                },
                TokenType::Minus => arith(left, right, op.line, |a, b| a - b),
                TokenType::Star => arith(left, right, op.line, |a, b| a * b),
                TokenType::Slash => {
                    let (a, b) = numbers(left, right, op.line)?;
                    if b == 0.0 {
                        Err(err(op.line, "Division by zero."))
                    } else {
                        Ok(Value::Number(a / b))
                    }
                }
                _ => unreachable!("parser only constructs valid binary operators"),
            }
        }
        Expr::Logical { left, op, right } => {
            let left = evaluate(left, env, program)?;
            if (op.kind == TokenType::Or && left.is_truthy())
                || (op.kind == TokenType::And && !left.is_truthy())
            {
                Ok(left)
            } else {
                evaluate(right, env, program)
            }
        }
    }
}

/// Run a function body in a fresh frame. Everything about Kobo's scope rules is in these
/// twenty lines: the parameters are declared in the frame's own scope, the body can reach
/// past it only to the globals, and the frame is popped on every path out: normal
/// completion, `return`, or a runtime error.
fn call(
    index: usize,
    args: Vec<Value>,
    line: usize,
    env: &mut Environment,
    program: &Program,
) -> Exec<Value> {
    let function = &program.functions[index];
    if args.len() != function.params.len() {
        return Err(err(
            line,
            &format!(
                "Expected {} arguments but got {}.",
                function.params.len(),
                args.len()
            ),
        ));
    }
    if env.frame_depth() >= MAX_FRAMES {
        return Err(err(line, "Stack overflow."));
    }

    env.push_frame();
    for (param, value) in function.params.iter().zip(args) {
        env.declare(param, value);
    }
    let result = match function
        .body
        .iter()
        .try_for_each(|stmt| execute(stmt, env, program))
    {
        Ok(()) => Ok(Value::Nil),
        Err(Flow::Return(value)) => Ok(value),
        Err(Flow::Error(error)) => Err(Flow::Error(error)),
    };
    env.pop_frame();
    result
}

fn numbers(l: Value, r: Value, line: usize) -> Exec<(f64, f64)> {
    match (l, r) {
        (Value::Number(a), Value::Number(b)) => Ok((a, b)),
        _ => Err(err(line, "Operands must be numbers.")),
    }
}

fn arith(l: Value, r: Value, line: usize, f: fn(f64, f64) -> f64) -> Exec<Value> {
    let (a, b) = numbers(l, r, line)?;
    Ok(Value::Number(f(a, b)))
}

fn compare(l: Value, r: Value, line: usize, f: fn(f64, f64) -> bool) -> Exec<Value> {
    let (a, b) = numbers(l, r, line)?;
    Ok(Value::Bool(f(a, b)))
}

fn undefined(name: &Token) -> Flow {
    err(
        name.line,
        &format!("Variable '{}' is not defined.", name.lexeme),
    )
}

fn err(line: usize, message: &str) -> Flow {
    Flow::Error(RuntimeError {
        line,
        message: message.to_string(),
    })
}
