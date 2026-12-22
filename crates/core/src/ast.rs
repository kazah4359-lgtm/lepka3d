//! What a scene file says, before anything is computed.

use crate::diag::Span;

#[derive(Clone, Debug)]
pub enum Expr {
    Num(f64, Span),
    Color([u8; 3], Span),
    Str(String, Span),
    Var(String, Span),
    /// `(x, y)` or `(x, y, z)`
    Vec(Vec<Expr>, Span),
    List(Vec<Expr>, Span),
    Neg(Box<Expr>, Span),
    Bin(&'static str, Box<Expr>, Box<Expr>, Span),
    Call(String, Vec<Arg>, Span),
    /// `.x`, `.y`, `.z`
    Part(Box<Expr>, u8, Span),
}

impl Expr {
    pub fn span(&self) -> Span {
        match self {
            Expr::Num(_, s)
            | Expr::Color(_, s)
            | Expr::Str(_, s)
            | Expr::Var(_, s)
            | Expr::Vec(_, s)
            | Expr::List(_, s)
            | Expr::Neg(_, s)
            | Expr::Bin(_, _, _, s)
            | Expr::Call(_, _, s)
            | Expr::Part(_, _, s) => *s,
        }
    }

    /// The value, when it is a plain number in the text.
    pub fn literal(&self) -> Option<f64> {
        match self {
            Expr::Num(v, _) => Some(*v),
            Expr::Neg(e, _) => e.literal().map(|v| -v),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Arg {
    pub name: Option<(String, Span)>,
    pub value: Expr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// Stick on (the default).
    Add,
    /// Cut away from what is already there.
    Cut,
    /// Keep only what is inside.
    Keep,
    /// Recolour the surface where the shape touches it.
    Paint,
}

#[derive(Clone, Debug)]
pub struct Prop {
    pub name: String,
    pub value: Expr,
    /// From the property's name to the end of its value.
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub op: Op,
    pub label: Option<String>,
    pub kind: String,
    pub kind_span: Span,
    pub args: Vec<Arg>,
    pub props: Vec<Prop>,
    pub body: Option<Vec<Stmt>>,
    /// The whole statement, body included.
    pub span: Span,
    /// Where a new property would be written: after the call or the last property.
    pub props_end: u32,
}

#[derive(Clone, Debug)]
pub enum Stmt {
    Let { name: String, params: Option<Vec<String>>, value: Expr },
    Knob { name: String, value: Expr, min: Expr, max: Expr, title: Option<String>, span: Span },
    Shape { name: String, params: Vec<(String, Option<Expr>)>, body: Vec<Stmt>, span: Span },
    For { var: String, from: Expr, to: Expr, body: Vec<Stmt>, span: Span },
    If { cond: Expr, yes: Vec<Stmt>, no: Vec<Stmt> },
    Setting { name: String, args: Vec<Arg>, span: Span },
    Node(Node),
}
