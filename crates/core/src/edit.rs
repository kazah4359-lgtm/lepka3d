//! Changes made by hand go back into the scene text, into the very number that
//! was moved. The rest of the file, comments included, stays as it was.

use crate::ast::{Expr, Node, Stmt};
use crate::diag::Span;
use crate::world::KnobInfo;
use glam::Vec3;

/// The statement that starts where `span` starts.
pub fn find(stmts: &[Stmt], span: Span) -> Option<&Node> {
    for s in stmts {
        let inner = match s {
            Stmt::Node(n) => {
                if n.span.start == span.start {
                    return Some(n);
                }
                n.body.as_deref().unwrap_or(&[])
            }
            Stmt::Shape { body, .. } | Stmt::For { body, .. } => body,
            Stmt::If { yes, no, .. } => {
                if let Some(n) = find(yes, span) {
                    return Some(n);
                }
                no
            }
            _ => &[],
        };
        if let Some(n) = find(inner, span) {
            return Some(n);
        }
    }
    None
}

/// Three decimals at most, no tail of zeros.
pub fn number(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() { "0".into() } else { s.into() }
}

fn point(v: Vec3) -> String {
    format!("({}, {}, {})", number(v.x as f64), number(v.y as f64), number(v.z as f64))
}

fn splice(src: &str, at: Span, text: &str) -> String {
    format!("{}{}{}", &src[..at.start as usize], text, &src[at.end as usize..])
}

/// Move a shape by `by`, in its parent's space.
pub fn shift(src: &str, stmts: &[Stmt], node: Span, by: Vec3) -> Option<String> {
    nudge(src, stmts, node, "at", by)
}

/// Turn a shape by `by` degrees.
pub fn turn(src: &str, stmts: &[Stmt], node: Span, by: Vec3) -> Option<String> {
    nudge(src, stmts, node, "turn", by)
}

fn nudge(src: &str, stmts: &[Stmt], node: Span, prop: &str, by: Vec3) -> Option<String> {
    let n = find(stmts, node)?;
    let Some(p) = n.props.iter().rev().find(|p| p.name == prop) else {
        return Some(splice(src, Span { start: n.props_end, end: n.props_end }, &format!(" {prop} {}", point(by))));
    };
    Some(splice(src, p.value.span(), &add_point(src, &p.value, by)))
}

fn add_point(src: &str, e: &Expr, by: Vec3) -> String {
    let text = &src[e.span().range()];
    match e {
        Expr::Vec(items, _) if items.len() == 3 => {
            let parts: Vec<String> = items.iter().zip(by.to_array()).map(|(i, d)| add_number(src, i, d as f64)).collect();
            format!("({})", parts.join(", "))
        }
        Expr::Bin("+", a, b, _) if matches!(**b, Expr::Vec(..)) => {
            format!("{} + {}", &src[a.span().range()], add_point(src, b, by))
        }
        _ => format!("{text} + {}", point(by)),
    }
}

fn add_number(src: &str, e: &Expr, d: f64) -> String {
    let text = &src[e.span().range()];
    if d.abs() < 5e-4 {
        return text.into();
    }
    if let Some(v) = e.literal() {
        return number(v + d);
    }
    // `1 + sin(t) * 2 + 0.3`: change the last plain number, not the formula
    if let Expr::Bin(op @ ("+" | "-"), a, b, _) = e {
        let left = &src[a.span().range()];
        if let Some(v) = b.literal() {
            let v = if *op == "+" { v + d } else { d - v };
            return with_sign(left, v);
        }
        if a.literal().is_some() {
            let right = &src[b.span().range()];
            return format!("{} {op} {right}", add_number(src, a, d));
        }
    }
    with_sign(text, d)
}

fn with_sign(left: &str, v: f64) -> String {
    let n = number(v.abs());
    if n == "0" {
        left.into()
    } else if v < 0.0 {
        format!("{left} - {n}")
    } else {
        format!("{left} + {n}")
    }
}

/// Give a property a new value, adding it if the shape has none.
pub fn set(src: &str, stmts: &[Stmt], node: Span, prop: &str, value: &str) -> Option<String> {
    let n = find(stmts, node)?;
    Some(match n.props.iter().rev().find(|p| p.name == prop) {
        Some(p) => splice(src, p.value.span(), value),
        None => splice(src, Span { start: n.props_end, end: n.props_end }, &format!(" {prop} {value}")),
    })
}

/// Write a knob's position into the file.
pub fn knob(src: &str, k: &KnobInfo, value: f64) -> Option<String> {
    Some(splice(src, k.value_span?, &number(value)))
}
