use crate::{KeyMode, Pitch, Span, Unit};

#[derive(Debug, Clone, PartialEq)]
pub struct Program<'a> {
    pub statements: Vec<Statement<'a>>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Statement<'a> {
    pub kind: StatementKind<'a>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StatementKind<'a> {
    Let {
        name: &'a str,
        value: Expr<'a>,
    },
    Assign {
        target: Expr<'a>,
        op: AssignOp,
        value: Expr<'a>,
    },
    Expr(Expr<'a>),
    Notes {
        pattern: Expr<'a>,
        operation: &'a str,
        args: Vec<Argument<'a>>,
    },
    Quick {
        command: &'a str,
        receiver: Option<&'a str>,
        argument: Expr<'a>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignOp {
    Set,
    Add,
    Subtract,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Expr<'a> {
    pub kind: ExprKind<'a>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind<'a> {
    Identifier(&'a str),
    Literal(Literal),
    Group(Box<Expr<'a>>),
    List(Vec<Expr<'a>>),
    Unary {
        op: UnaryOp,
        value: Box<Expr<'a>>,
    },
    Binary {
        left: Box<Expr<'a>>,
        op: BinaryOp,
        right: Box<Expr<'a>>,
    },
    Member {
        object: Box<Expr<'a>>,
        name: &'a str,
    },
    Index {
        object: Box<Expr<'a>>,
        index: Box<Expr<'a>>,
    },
    Call {
        callee: Box<Expr<'a>>,
        args: Vec<Argument<'a>>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Argument<'a> {
    pub name: Option<&'a str>,
    pub value: Expr<'a>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Literal {
    String(String),
    Bool(bool),
    Number(f64),
    UnitNumber(f64, Unit),
    Ratio { numerator: f64, denominator: f64 },
    Duration { numerator: u32, denominator: u32 },
    Note { pitch: Pitch, octave: i16 },
    Key { pitch: Pitch, mode: KeyMode },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Negate,
    Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Or,
    And,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
}
