use crate::ast::{Expr, Function, Program, Resolved, Stmt};
use crate::token::{one_line, Token, TokenType};
use crate::value::Value;

/// Recursive descent. Every rule in the grammar is one function, and the call order of
/// those functions *is* the precedence table.
pub fn parse(tokens: Vec<Token>) -> (Program, Vec<String>) {
    let mut p = Parser {
        tokens,
        current: 0,
        depth: 0,
        program: Program::default(),
        errors: Vec::new(),
    };
    while !p.at_end() {
        match p.declaration() {
            Ok(s) => p.program.stmts.push(s),
            Err(()) => p.synchronise(),
        }
    }
    (p.program, p.errors)
}

struct Parser {
    tokens: Vec<Token>,
    current: usize,
    /// How many grammar rules are currently on the Rust call stack. Recursive descent
    /// borrows the host language's stack, so a deeply nested source file would overflow
    /// it and abort the process. A table-driven parser has no such limit; this is the
    /// price of the technique, and the reason for `MAX_NESTING`.
    depth: usize,
    /// Built as the parse runs: `funDecl` appends to `program.functions` and hands back
    /// the index. Only `stmts` is filled in at the end, by `parse`.
    program: Program,
    errors: Vec<String>,
}

/// Deep enough that no honest program reaches it, shallow enough that the Rust stack
/// does not: measured overflow is past a thousand levels on this toolchain.
const MAX_NESTING: usize = 250;

type Parsed<T> = Result<T, ()>;

impl Parser {
    // --- declarations and statements ------------------------------------------------

    fn declaration(&mut self) -> Parsed<Stmt> {
        if self.matches(&[TokenType::Fun]) {
            return self.fun_declaration();
        }
        if self.matches(&[TokenType::Var]) {
            return self.var_declaration();
        }
        self.statement()
    }

    /// `"fun"` is already consumed. Functions are hoisted into `Program::functions` rather
    /// than kept in the tree: the `Stmt::Function` that stays behind just names an index.
    fn fun_declaration(&mut self) -> Parsed<Stmt> {
        let name_tok = self.consume(TokenType::Identifier, "Expect function name.")?;
        self.consume(TokenType::LParen, "Expect '(' after function name.")?;
        let mut params = Vec::new();
        if !self.check(TokenType::RParen) {
            loop {
                let param = self.consume(TokenType::Identifier, "Expect parameter name.")?;
                params.push(param.lexeme);
                if !self.matches(&[TokenType::Comma]) {
                    break;
                }
            }
        }
        self.consume(TokenType::RParen, "Expect ')' after parameters.")?;
        self.consume(TokenType::LBrace, "Expect '{' before function body.")?;
        let body = self.block()?;
        let index = self.program.functions.len();
        self.program.functions.push(Function {
            name: name_tok.lexeme.clone(),
            params,
            body,
            line: name_tok.line,
        });
        Ok(Stmt::Function {
            index,
            name: name_tok.lexeme,
            slot: None,
        })
    }

    /// `"var"` is already consumed. No initialiser means `nil` (section 3.1).
    fn var_declaration(&mut self) -> Parsed<Stmt> {
        let name = self.consume(TokenType::Identifier, "Expect variable name.")?;
        let initialiser = if self.matches(&[TokenType::Equal]) {
            Some(self.expression()?)
        } else {
            None
        };
        self.consume(
            TokenType::Semicolon,
            "Expect ';' after variable declaration.",
        )?;
        Ok(Stmt::Var {
            name,
            initialiser,
            slot: None,
        })
    }

    fn statement(&mut self) -> Parsed<Stmt> {
        self.depth += 1;
        let result = self.statement_inner();
        self.depth -= 1;
        result
    }

    fn statement_inner(&mut self) -> Parsed<Stmt> {
        if self.matches(&[TokenType::If]) {
            return self.if_statement();
        }
        if self.matches(&[TokenType::While]) {
            return self.while_statement();
        }
        if self.matches(&[TokenType::Return]) {
            return self.return_statement();
        }
        if self.matches(&[TokenType::Assert]) {
            let line = self.previous().line;
            self.consume(TokenType::LParen, "Expect '(' after 'assert'.")?;
            let condition = self.expression()?;
            self.consume(TokenType::RParen, "Expect ')' after assertion.")?;
            self.consume(TokenType::Semicolon, "Expect ';' after assertion.")?;
            return Ok(Stmt::Assert { condition, line });
        }
        if self.matches(&[TokenType::LBrace]) {
            let body = self.block()?;
            return Ok(Stmt::Block { body, locals: 0 });
        }
        if self.matches(&[TokenType::Print]) {
            let value = self.expression()?;
            self.consume(TokenType::Semicolon, "Expect ';' after value.")?;
            Ok(Stmt::Print(value))
        } else {
            let expr = self.expression()?;
            self.consume(TokenType::Semicolon, "Expect ';' after expression.")?;
            Ok(Stmt::Expression(expr))
        }
    }

    /// `"return"` is already consumed. No expression means `nil` (section 3.1); a `return`
    /// outside any function is still legal here — nothing in the parser's own state tracks
    /// whether it is inside one, and section 3.1 says that is fine.
    fn return_statement(&mut self) -> Parsed<Stmt> {
        let value = if self.check(TokenType::Semicolon) {
            None
        } else {
            Some(self.expression()?)
        };
        self.consume(TokenType::Semicolon, "Expect ';' after return value.")?;
        Ok(Stmt::Return(value))
    }

    /// `"if"` is already consumed. The dangling `else` binds to the nearest unmatched
    /// `if` because this function, like every other rule, is a single call that either
    /// sees an `else` right here and consumes it, or doesn't — there is no notion of
    /// "give this else back to an outer if" anywhere in recursive descent.
    fn if_statement(&mut self) -> Parsed<Stmt> {
        self.consume(TokenType::LParen, "Expect '(' after 'if'.")?;
        let condition = self.expression()?;
        self.consume(TokenType::RParen, "Expect ')' after if condition.")?;
        let then_branch = Box::new(self.statement()?);
        let else_branch = if self.matches(&[TokenType::Else]) {
            Some(Box::new(self.statement()?))
        } else {
            None
        };
        Ok(Stmt::If {
            condition,
            then_branch,
            else_branch,
        })
    }

    /// `"while"` is already consumed.
    fn while_statement(&mut self) -> Parsed<Stmt> {
        self.consume(TokenType::LParen, "Expect '(' after 'while'.")?;
        let condition = self.expression()?;
        self.consume(TokenType::RParen, "Expect ')' after while condition.")?;
        let body = Box::new(self.statement()?);
        Ok(Stmt::While { condition, body })
    }

    /// The `{` is already consumed. Declarations, not statements: a block is where a
    /// `var` most often appears, and the whole point of one is that the name dies at `}`.
    fn block(&mut self) -> Parsed<Vec<Stmt>> {
        let mut stmts = Vec::new();
        while !self.check(TokenType::RBrace) && !self.at_end() {
            stmts.push(self.declaration()?);
        }
        self.consume(TokenType::RBrace, "Expect '}' after block.")?;
        Ok(stmts)
    }

    // --- expressions, lowest precedence first --------------------------------------

    fn expression(&mut self) -> Parsed<Expr> {
        self.depth += 1;
        let result = if self.depth > MAX_NESTING {
            self.error("Too deeply nested.");
            Err(())
        } else {
            self.assignment()
        };
        self.depth -= 1;
        result
    }

    /// Assignment is right-associative and its left side must be a bare name, but that is
    /// not knowable until the `=` is reached: `a` and `a.b` and `f()` all start the same
    /// way. So the left side is parsed as an ordinary expression and *then* checked, which
    /// is the standard answer to a rule that is not LL(1).
    fn assignment(&mut self) -> Parsed<Expr> {
        // The left side cannot be told apart from an ordinary expression until the `=` is
        // reached (section 3.2), so it is parsed as one, then inspected.
        let expr = self.or()?;
        if self.matches(&[TokenType::Equal]) {
            let equals = self.previous();
            // Right-associative: `a = b = 0` binds as `a = (b = 0)`, so the right side is
            // another `assignment()`, not an `or()`.
            let value = self.assignment()?;
            return match expr {
                Expr::Variable { name, at } => Ok(Expr::Assign {
                    name,
                    value: Box::new(value),
                    at,
                }),
                _ => {
                    self.error_at(&equals, "Cannot assign to this expression.");
                    Err(())
                }
            };
        }
        Ok(expr)
    }

    fn or(&mut self) -> Parsed<Expr> {
        let mut expr = self.and()?;
        while self.matches(&[TokenType::Or]) {
            let op = self.previous();
            let right = self.and()?;
            expr = Expr::Logical {
                left: Box::new(expr),
                op,
                right: Box::new(right),
            };
        }
        Ok(expr)
    }

    fn and(&mut self) -> Parsed<Expr> {
        let mut expr = self.equality()?;
        while self.matches(&[TokenType::And]) {
            let op = self.previous();
            let right = self.equality()?;
            expr = Expr::Logical {
                left: Box::new(expr),
                op,
                right: Box::new(right),
            };
        }
        Ok(expr)
    }

    fn equality(&mut self) -> Parsed<Expr> {
        let mut expr = self.comparison()?;
        while self.matches(&[TokenType::BangEqual, TokenType::EqualEqual]) {
            let op = self.previous();
            let right = self.comparison()?;
            expr = Expr::Binary {
                left: Box::new(expr),
                op,
                right: Box::new(right),
            };
        }
        Ok(expr)
    }

    fn comparison(&mut self) -> Parsed<Expr> {
        let mut expr = self.term()?;
        while self.matches(&[
            TokenType::Greater,
            TokenType::GreaterEqual,
            TokenType::Less,
            TokenType::LessEqual,
        ]) {
            let op = self.previous();
            let right = self.term()?;
            expr = Expr::Binary {
                left: Box::new(expr),
                op,
                right: Box::new(right),
            };
        }
        Ok(expr)
    }

    /// `term → factor ( ( "-" | "+" ) factor )*`. Left-associative: each pass through the
    /// loop makes the expression built so far the *left* child of the next binary node,
    /// so `1 - 2 - 3` nests as `(- (- 1 2) 3)` and not the other way round.
    fn term(&mut self) -> Parsed<Expr> {
        let mut expr = self.factor()?;
        while self.matches(&[TokenType::Minus, TokenType::Plus]) {
            let op = self.previous();
            let right = self.factor()?;
            expr = Expr::Binary {
                left: Box::new(expr),
                op,
                right: Box::new(right),
            };
        }
        Ok(expr)
    }

    /// `factor → unary ( ( "/" | "*" ) unary )*`. Same shape as `term`, one rung higher.
    fn factor(&mut self) -> Parsed<Expr> {
        let mut expr = self.unary()?;
        while self.matches(&[TokenType::Slash, TokenType::Star]) {
            let op = self.previous();
            let right = self.unary()?;
            expr = Expr::Binary {
                left: Box::new(expr),
                op,
                right: Box::new(right),
            };
        }
        Ok(expr)
    }

    /// `unary → ( "!" | "-" ) unary | call`. Right-associative, so `!!x` recurses into
    /// itself rather than looping: the inner `unary()` call, not a `while`, is what makes
    /// `- - 1` parse as `(- (- 1))`.
    fn unary(&mut self) -> Parsed<Expr> {
        if self.matches(&[TokenType::Bang, TokenType::Minus]) {
            let op = self.previous();
            let right = self.unary()?;
            return Ok(Expr::Unary {
                op,
                right: Box::new(right),
            });
        }
        self.call()
    }

    /// A loop, not recursion: `f(1)(2)` is one callee called twice, and the grammar says
    /// `call → primary ( "(" arguments? ")" )*` for exactly that reason.
    fn call(&mut self) -> Parsed<Expr> {
        let mut expr = self.primary()?;
        while self.matches(&[TokenType::LParen]) {
            expr = self.finish_call(expr)?;
        }
        Ok(expr)
    }

    /// The `(` is already consumed; `expr` is the callee. `arguments → expression ( ","
    /// expression )*`, and an empty argument list is legal (`f()`), which is why this
    /// checks for `)` before trying to parse a first argument.
    fn finish_call(&mut self, callee: Expr) -> Parsed<Expr> {
        let mut args = Vec::new();
        if !self.check(TokenType::RParen) {
            loop {
                args.push(self.expression()?);
                if !self.matches(&[TokenType::Comma]) {
                    break;
                }
            }
        }
        let paren = self.consume(TokenType::RParen, "Expect ')' after arguments.")?;
        Ok(Expr::Call {
            callee: Box::new(callee),
            paren,
            args,
        })
    }

    fn primary(&mut self) -> Parsed<Expr> {
        if self.matches(&[TokenType::Number]) {
            let n = self.previous().lexeme.parse::<f64>().unwrap();
            return Ok(self.literal(Value::Number(n)));
        }
        if self.matches(&[TokenType::Str]) {
            // The lexeme carries its surrounding quotes (token.rs), the Value must not.
            let lexeme = self.previous().lexeme;
            let text = lexeme[1..lexeme.len() - 1].to_string();
            return Ok(self.literal(Value::Str(text)));
        }
        if self.matches(&[TokenType::True]) {
            return Ok(self.literal(Value::Bool(true)));
        }
        if self.matches(&[TokenType::False]) {
            return Ok(self.literal(Value::Bool(false)));
        }
        if self.matches(&[TokenType::Nil]) {
            return Ok(self.literal(Value::Nil));
        }
        if self.matches(&[TokenType::Identifier]) {
            return Ok(Expr::Variable {
                name: self.previous(),
                at: Resolved::default(),
            });
        }
        if self.matches(&[TokenType::LParen]) {
            let inner = self.expression()?;
            self.consume(TokenType::RParen, "Expect ')' after expression.")?;
            return Ok(Expr::Grouping(Box::new(inner)));
        }
        self.error("Expect expression.");
        Err(())
    }

    // --- error recovery ---------------------------------------------------------------

    /// Discard tokens until the parser is plausibly at the start of a statement again:
    /// just past a `;`, or sitting on a keyword that can only begin a declaration or
    /// statement. This is why one missing semicolon costs one error and not forty
    /// (spec section 5.2).
    ///
    /// It always steps over at least one token before it looks, which is what guarantees
    /// the parse makes progress; a recovery that could stand still would hang the
    /// compiler on the file that triggered it.
    fn synchronise(&mut self) {
        self.depth = 0;
        // Always step over at least one token first: the token the error happened on is
        // never itself a safe place to resume, even when it happens to be one of the
        // keywords below (e.g. `if (;) ...`, where the `;` is the token that failed).
        // Guarded by `at_end()`: an error reported on EOF itself (`print 1 +`) must not
        // walk `current` past the token array.
        if !self.at_end() {
            self.current += 1;
        }
        while !self.at_end() {
            if self.previous().kind == TokenType::Semicolon {
                return;
            }
            match self.peek().kind {
                TokenType::Fun
                | TokenType::Var
                | TokenType::If
                | TokenType::While
                | TokenType::Print
                | TokenType::Return
                | TokenType::Assert => return,
                _ => {}
            }
            self.current += 1;
        }
    }

    /// Wraps a value as a literal node carrying the line of the token just consumed.
    fn literal(&self, value: Value) -> Expr {
        Expr::Literal {
            value,
            line: self.previous().line,
        }
    }

    // --- primitives ---------------------------------------------------------------

    fn matches(&mut self, kinds: &[TokenType]) -> bool {
        for k in kinds {
            if self.check(*k) {
                self.current += 1;
                return true;
            }
        }
        false
    }

    fn check(&self, kind: TokenType) -> bool {
        !self.at_end() && self.peek().kind == kind
    }

    fn at_end(&self) -> bool {
        self.peek().kind == TokenType::Eof
    }

    fn peek(&self) -> &Token {
        &self.tokens[self.current]
    }

    fn previous(&self) -> Token {
        self.tokens[self.current - 1].clone()
    }

    fn consume(&mut self, kind: TokenType, message: &str) -> Parsed<Token> {
        if self.check(kind) {
            self.current += 1;
            return Ok(self.previous());
        }
        self.error(message);
        Err(())
    }

    fn error(&mut self, message: &str) {
        let t = self.peek().clone();
        self.error_at(&t, message);
    }

    fn error_at(&mut self, t: &Token, message: &str) {
        let at = if t.kind == TokenType::Eof {
            "end".to_string()
        } else {
            format!("'{}'", one_line(&t.lexeme))
        };
        self.errors
            .push(format!("[line {}] Error at {}: {}", t.line, at, message));
    }
}
