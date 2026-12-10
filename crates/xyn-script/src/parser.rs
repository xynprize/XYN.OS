use crate::{
    Argument, AssignOp, BinaryOp, Expr, ExprKind, Keyword, LexError, Literal, Program,
    Punctuation as P, Span, Statement, StatementKind, Token, TokenKind as T, UnaryOp, lex,
};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_SOURCE_BYTES: usize = 64 * 1024;
pub(crate) const MAX_TOKENS: usize = 1024;
const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub span: Span,
    pub message: &'static str,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} at bytes {}–{}",
            self.message, self.span.start, self.span.end
        )
    }
}
impl std::error::Error for ParseError {}
impl From<LexError> for ParseError {
    fn from(error: LexError) -> Self {
        Self {
            span: error.span,
            message: error.message,
        }
    }
}

/// Parse a bounded script in O(source bytes + tokens log tokens) time and O(tokens + source bytes)
/// space. Compact fractions are durations in named `duration` or `length` arguments and division
/// elsewhere. Slash punctuation always divides.
pub fn parse(source: &str) -> Result<Program<'_>, ParseError> {
    let mut tokens = Vec::new();
    let mut fractions = BTreeMap::new();
    for token in lex(source)? {
        match token.kind {
            T::Comment(_) => {}
            T::Duration {
                numerator,
                denominator,
            } => {
                let Span { start, end } = token.span;
                let slash = start
                    + source[start..end]
                        .find('/')
                        .expect("compact fraction contains slash");
                fractions.insert(tokens.len(), (numerator, denominator, token.span));
                tokens.extend([
                    Token {
                        kind: T::Number(numerator.into()),
                        span: Span { start, end: slash },
                    },
                    Token {
                        kind: T::Punctuation(P::Slash),
                        span: Span {
                            start: slash,
                            end: slash + 1,
                        },
                    },
                    Token {
                        kind: T::Number(denominator.into()),
                        span: Span {
                            start: slash + 1,
                            end,
                        },
                    },
                ]);
            }
            _ => tokens.push(token),
        }
    }
    if tokens.len() > MAX_TOKENS {
        return Err(ParseError {
            span: tokens[MAX_TOKENS].span,
            message: "script exceeds token limit",
        });
    }
    Parser {
        source,
        tokens,
        fractions,
        cursor: 0,
    }
    .program()
}

struct Parser<'a> {
    source: &'a str,
    tokens: Vec<Token<'a>>,
    fractions: BTreeMap<usize, (u32, u32, Span)>,
    cursor: usize,
}

impl<'a> Parser<'a> {
    fn current(&self) -> &Token<'a> {
        &self.tokens[self.cursor]
    }

    fn bump(&mut self) -> Token<'a> {
        let token = self.current().clone();
        if !matches!(token.kind, T::End) {
            self.cursor += 1;
        }
        token
    }

    fn error(&self, message: &'static str) -> ParseError {
        ParseError {
            span: self.current().span,
            message,
        }
    }

    fn eat(&mut self, punct: P) -> bool {
        if self.current().kind == T::Punctuation(punct) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, punct: P, message: &'static str) -> Result<Span, ParseError> {
        if self.current().kind != T::Punctuation(punct) {
            return Err(self.error(message));
        }
        Ok(self.bump().span)
    }

    fn newlines(&mut self) {
        while self.current().kind == T::Newline {
            self.bump();
        }
    }

    fn separators(&mut self) {
        while matches!(
            self.current().kind,
            T::Newline | T::Punctuation(P::Semicolon)
        ) {
            self.bump();
        }
    }

    fn identifier(&mut self) -> Result<&'a str, ParseError> {
        if let T::Identifier(name) = self.current().kind {
            self.bump();
            Ok(name)
        } else {
            Err(self.error("expected an identifier"))
        }
    }

    fn program(&mut self) -> Result<Program<'a>, ParseError> {
        let mut statements = Vec::new();
        self.separators();
        while self.current().kind != T::End {
            statements.push(self.statement()?);
            if !matches!(
                self.current().kind,
                T::Newline | T::Punctuation(P::Semicolon) | T::End
            ) {
                return Err(self.error("expected a newline or semicolon after statement"));
            }
            self.separators();
        }
        Ok(Program {
            statements,
            span: Span {
                start: 0,
                end: self.source.len(),
            },
        })
    }

    fn statement(&mut self) -> Result<Statement<'a>, ParseError> {
        let start = self.current().span.start;
        if self.current().kind == T::Identifier("notes")
            && matches!(
                self.tokens[self.cursor + 1].kind,
                T::Identifier(_) | T::String(_)
            )
        {
            self.bump();
            let pattern = self.expr(0, 0, false, false)?;
            let operation = self.identifier()?;
            self.expect(P::LeftParen, "expected '(' after note operation")?;
            let args = self.arguments(P::RightParen, 0, false, false)?;
            let end = self
                .expect(P::RightParen, "expected ')' after note arguments")?
                .end;
            return Ok(Statement {
                kind: StatementKind::Notes {
                    pattern,
                    operation,
                    args,
                },
                span: Span { start, end },
            });
        }
        if let Some((command, receiver)) = self.quick_head() {
            self.bump();
            if receiver.is_some() {
                self.bump();
            }
            let argument = self.expr(0, 0, false, command == "recall")?;
            let end = argument.span.end;
            return Ok(Statement {
                kind: StatementKind::Quick {
                    command,
                    receiver,
                    argument,
                },
                span: Span { start, end },
            });
        }
        let (kind, end) = if self.current().kind == T::Keyword(Keyword::Let) {
            self.bump();
            let name = self.identifier()?;
            self.expect(P::Assign, "expected '=' after binding")?;
            self.newlines();
            let value = self.expr(0, 0, false, false)?;
            let end = value.span.end;
            (StatementKind::Let { name, value }, end)
        } else {
            let target = self.expr(0, 0, false, false)?;
            let op = match self.current().kind {
                T::Punctuation(P::Assign) => Some(AssignOp::Set),
                T::Punctuation(P::AddAssign) => Some(AssignOp::Add),
                T::Punctuation(P::SubtractAssign) => Some(AssignOp::Subtract),
                _ => None,
            };
            if let Some(op) = op {
                if !matches!(
                    target.kind,
                    ExprKind::Identifier(_) | ExprKind::Member { .. } | ExprKind::Index { .. }
                ) {
                    return Err(ParseError {
                        span: target.span,
                        message: "invalid assignment target",
                    });
                }
                self.bump();
                self.newlines();
                let value = self.expr(0, 0, false, false)?;
                let end = value.span.end;
                (StatementKind::Assign { target, op, value }, end)
            } else {
                let end = target.span.end;
                (StatementKind::Expr(target), end)
            }
        };
        Ok(Statement {
            kind,
            span: Span { start, end },
        })
    }

    fn quick_head(&self) -> Option<(&'a str, Option<&'a str>)> {
        let T::Identifier(first) = self.current().kind else {
            return None;
        };
        let next = &self.tokens[self.cursor + 1].kind;
        if let T::Identifier(command @ ("vol" | "add" | "rm" | "send")) = next
            && first.strip_prefix("ch").is_some_and(|digits| {
                !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit())
            })
        {
            return Some((command, Some(first)));
        }
        match (first, next) {
            ("bus", T::String(_))
            | ("bpm", T::Number(_))
            | ("recall", T::UnitNumber(_, _) | T::Number(_))
            | ("help", T::Identifier(_)) => Some((first, None)),
            _ => None,
        }
    }

    fn expr(
        &mut self,
        min: u8,
        depth: usize,
        multiline: bool,
        duration: bool,
    ) -> Result<Expr<'a>, ParseError> {
        if depth >= MAX_DEPTH {
            return Err(self.error("expression nesting exceeds limit"));
        }
        if multiline {
            self.newlines();
        }
        let mut left = self.prefix(depth, multiline, duration)?;
        loop {
            if multiline {
                self.newlines();
            } else if self.current().kind == T::Newline {
                let next = self.tokens[self.cursor..]
                    .iter()
                    .find(|token| token.kind != T::Newline);
                if next.is_some_and(|token| token.kind == T::Punctuation(P::Dot)) {
                    self.newlines();
                }
            }
            if min <= 15
                && matches!(
                    self.current().kind,
                    T::Punctuation(P::Dot | P::LeftBracket | P::LeftParen)
                )
            {
                left = self.postfix(left, depth)?;
                continue;
            }
            let Some((op, power)) = binary(&self.current().kind) else {
                break;
            };
            if power < min {
                break;
            }
            self.bump();
            self.newlines();
            let right = self.expr(power + 1, depth + 1, multiline, duration)?;
            let span = Span {
                start: left.span.start,
                end: right.span.end,
            };
            left = Expr {
                kind: ExprKind::Binary {
                    left: Box::new(left),
                    op,
                    right: Box::new(right),
                },
                span,
            };
        }
        Ok(left)
    }

    fn prefix(
        &mut self,
        depth: usize,
        multiline: bool,
        duration: bool,
    ) -> Result<Expr<'a>, ParseError> {
        if duration && let Some(&(numerator, denominator, span)) = self.fractions.get(&self.cursor)
        {
            self.cursor += 3;
            return Ok(Expr {
                kind: ExprKind::Literal(Literal::Duration {
                    numerator,
                    denominator,
                }),
                span,
            });
        }
        let token = self.bump();
        let start = token.span.start;
        let literal = match token.kind {
            T::Identifier(name) => {
                return Ok(Expr {
                    kind: ExprKind::Identifier(name),
                    span: token.span,
                });
            }
            T::Keyword(Keyword::For | Keyword::If | Keyword::Fn) => {
                return Err(ParseError {
                    span: token.span,
                    message: "for, if and functions are not supported in v1",
                });
            }
            T::Punctuation(punct @ (P::Minus | P::Bang)) => {
                self.newlines();
                let value = self.expr(14, depth + 1, multiline, duration)?;
                let end = value.span.end;
                return Ok(Expr {
                    span: Span { start, end },
                    kind: ExprKind::Unary {
                        op: if punct == P::Minus {
                            UnaryOp::Negate
                        } else {
                            UnaryOp::Not
                        },
                        value: Box::new(value),
                    },
                });
            }
            T::Punctuation(P::LeftParen) => {
                let value = self.expr(0, depth + 1, true, duration)?;
                let end = self.expect(P::RightParen, "expected ')'")?.end;
                return Ok(Expr {
                    span: Span { start, end },
                    kind: ExprKind::Group(Box::new(value)),
                });
            }
            T::Punctuation(P::LeftBracket) => {
                let args = self.arguments(P::RightBracket, depth, false, duration)?;
                let end = self.expect(P::RightBracket, "expected ']'")?.end;
                return Ok(Expr {
                    span: Span { start, end },
                    kind: ExprKind::List(args.into_iter().map(|arg| arg.value).collect()),
                });
            }
            T::String(s) => Literal::String(s),
            T::Bool(b) => Literal::Bool(b),
            T::Number(n) => Literal::Number(n),
            T::UnitNumber(n, unit) => Literal::UnitNumber(n, unit),
            T::Note { pitch, octave } => Literal::Note { pitch, octave },
            T::Key { pitch, mode } => Literal::Key { pitch, mode },
            T::Ratio {
                numerator,
                denominator,
            } => Literal::Ratio {
                numerator,
                denominator,
            },
            _ => {
                return Err(ParseError {
                    span: token.span,
                    message: "expected an expression",
                });
            }
        };
        Ok(Expr {
            span: token.span,
            kind: ExprKind::Literal(literal),
        })
    }

    fn postfix(&mut self, left: Expr<'a>, depth: usize) -> Result<Expr<'a>, ParseError> {
        let start = left.span.start;
        let (kind, end) = match self.bump().kind {
            T::Punctuation(P::Dot) => {
                self.newlines();
                let name = self.identifier()?;
                (
                    ExprKind::Member {
                        object: Box::new(left),
                        name,
                    },
                    self.tokens[self.cursor - 1].span.end,
                )
            }
            T::Punctuation(P::LeftBracket) => {
                let index = self.expr(0, depth + 1, true, false)?;
                let end = self
                    .expect(P::RightBracket, "expected ']' after index")?
                    .end;
                (
                    ExprKind::Index {
                        object: Box::new(left),
                        index: Box::new(index),
                    },
                    end,
                )
            }
            _ => {
                let args = self.arguments(P::RightParen, depth, true, false)?;
                let end = self
                    .expect(P::RightParen, "expected ')' after arguments")?
                    .end;
                (
                    ExprKind::Call {
                        callee: Box::new(left),
                        args,
                    },
                    end,
                )
            }
        };
        Ok(Expr {
            span: Span { start, end },
            kind,
        })
    }

    fn arguments(
        &mut self,
        close: P,
        depth: usize,
        named: bool,
        duration: bool,
    ) -> Result<Vec<Argument<'a>>, ParseError> {
        let mut args = Vec::new();
        let mut names = BTreeSet::new();
        self.newlines();
        while self.current().kind != T::Punctuation(close) {
            let start = self.current().span.start;
            let name = if named
                && matches!(self.current().kind, T::Identifier(_))
                && self.tokens[self.cursor + 1].kind == T::Punctuation(P::Assign)
            {
                let name = self.identifier()?;
                self.bump();
                if !names.insert(name) {
                    return Err(ParseError {
                        span: Span {
                            start,
                            end: self.tokens[self.cursor - 2].span.end,
                        },
                        message: "duplicate named argument",
                    });
                }
                Some(name)
            } else {
                if !names.is_empty() {
                    return Err(self.error("positional argument after a named argument"));
                }
                None
            };
            let duration = duration || matches!(name, Some("duration" | "length"));
            let value = self.expr(0, depth + 1, true, duration)?;
            args.push(Argument {
                span: Span {
                    start,
                    end: value.span.end,
                },
                name,
                value,
            });
            if !self.eat(P::Comma) {
                break;
            }
            self.newlines();
        }
        Ok(args)
    }
}

fn binary(kind: &T<'_>) -> Option<(BinaryOp, u8)> {
    use BinaryOp::*;
    Some(match kind {
        T::Punctuation(P::Or) => (Or, 1),
        T::Punctuation(P::And) => (And, 3),
        T::Punctuation(P::Equal) => (Equal, 5),
        T::Punctuation(P::NotEqual) => (NotEqual, 5),
        T::Punctuation(P::Less) => (Less, 7),
        T::Punctuation(P::LessEqual) => (LessEqual, 7),
        T::Punctuation(P::Greater) => (Greater, 7),
        T::Punctuation(P::GreaterEqual) => (GreaterEqual, 7),
        T::Punctuation(P::Plus) => (Add, 9),
        T::Punctuation(P::Minus) => (Subtract, 9),
        T::Punctuation(P::Star) => (Multiply, 11),
        T::Punctuation(P::Slash) => (Divide, 11),
        T::Punctuation(P::Percent) => (Remainder, 11),
        _ => return None,
    })
}
