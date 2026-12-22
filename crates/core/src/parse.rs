//! Tokens to statements. Line breaks mean nothing: a statement ends where the
//! next one begins.

use crate::ast::*;
use crate::diag::{Diag, Res, Span, closest};
use crate::lex::{Tok, Token, lex};
use crate::tr;

pub const SETTINGS: &[&str] = &[
    "camera", "sky", "sun", "lamp", "ground", "length", "fps", "screen", "shake", "shock", "ripple", "halo", "shutter",
];

pub const PROPS: &[&str] = &[
    "at", "turn", "pivot", "size", "soft", "color", "rough", "metal", "glow", "clear", "round", "shell",
    "bump", "twist", "bend", "mirror", "show", "opacity", "shadow", "shine", "bright", "blur", "layer",
];

pub const KINDS: &[&str] = &[
    "ball", "egg", "box", "tube", "cone", "ring", "limb", "rope", "arm", "slab", "lathe", "word",
    "group", "clay", "picture", "card", "puff", "steam", "pool", "light", "spark", "hoop",
];

/// Flat things among `KINDS`.
pub const FLAT: &[&str] = &["picture", "card", "puff", "steam", "pool", "light", "spark", "hoop"];

const WORDS: &[&str] = &["let", "knob", "shape", "for", "if", "cut", "keep", "paint"];

struct Parser<'a> {
    toks: Vec<Token>,
    i: usize,
    src: &'a str,
    depth: u32,
}

pub fn parse(src: &str) -> Res<Vec<Stmt>> {
    let mut p = Parser { toks: lex(src)?, i: 0, src, depth: 0 };
    let mut out = Vec::new();
    while p.peek() != &Tok::Eof {
        out.push(p.stmt()?);
    }
    Ok(out)
}

impl Parser<'_> {
    fn peek(&self) -> &Tok {
        &self.toks[self.i].tok
    }
    fn peek2(&self) -> &Tok {
        &self.toks[(self.i + 1).min(self.toks.len() - 1)].tok
    }
    fn span(&self) -> Span {
        self.toks[self.i].span
    }
    fn prev_span(&self) -> Span {
        self.toks[self.i.saturating_sub(1)].span
    }
    fn next(&mut self) -> Token {
        let t = self.toks[self.i].clone();
        if self.i + 1 < self.toks.len() {
            self.i += 1;
        }
        t
    }
    fn is(&self, p: &str) -> bool {
        matches!(self.peek(), Tok::P(q) if *q == p)
    }
    fn eat(&mut self, p: &str) -> bool {
        let yes = self.is(p);
        if yes {
            self.next();
        }
        yes
    }
    fn found(&self) -> String {
        match self.peek() {
            Tok::Eof => tr!("конец файла", "the end of the file"),
            _ => format!("`{}`", &self.src[self.span().range()]),
        }
    }
    fn want(&mut self, p: &str, after: &str) -> Res<Span> {
        if self.is(p) {
            return Ok(self.next().span);
        }
        Err(Diag::new(
            self.span(),
            tr!("здесь нужно `{}` {}, а стоит {}", "expected `{}` {}, found {}", p, after, self.found()),
        ))
    }
    fn word(&self, w: &str) -> bool {
        matches!(self.peek(), Tok::Ident(s) if s == w)
    }
    fn ident(&mut self, what: &str) -> Res<(String, Span)> {
        if let Tok::Ident(s) = self.peek() {
            let s = s.clone();
            return Ok((s, self.next().span));
        }
        Err(Diag::new(self.span(), tr!("здесь нужно {}, а стоит {}", "expected {}, found {}", what, self.found())))
    }

    fn block(&mut self) -> Res<Vec<Stmt>> {
        let open = self.want("{", &tr!("в начале блока", "to open the block"))?;
        self.depth += 1;
        if self.depth > 40 {
            return Err(Diag::new(open, tr!("слишком много вложенных блоков", "too many nested blocks")));
        }
        let mut out = Vec::new();
        while !self.is("}") {
            if self.peek() == &Tok::Eof {
                return Err(Diag::new(open, tr!("эта скобка `{{` не закрыта", "this `{{` is never closed")));
            }
            out.push(self.stmt()?);
        }
        self.next();
        self.depth -= 1;
        Ok(out)
    }

    fn stmt(&mut self) -> Res<Stmt> {
        let start = self.span();
        let Tok::Ident(w) = self.peek().clone() else {
            return Err(Diag::help(
                start,
                tr!("здесь не может стоять {}", "a statement cannot start with {}", self.found()),
                tr!(
                    "дальше ждём фигуру (ball, limb, clay...), let, knob, for или настройку (camera, sky...)",
                    "write a shape (ball, limb, clay...), let, knob, for, or a setting (camera, sky...)"
                ),
            ));
        };
        let labelled = matches!(self.peek2(), Tok::P(":"));
        if !labelled {
            match w.as_str() {
                "let" => return self.let_stmt(),
                "knob" => return self.knob(start),
                "shape" => return self.shape(start),
                "for" => return self.for_stmt(start),
                "if" => return self.if_stmt(),
                s if SETTINGS.contains(&s) => {
                    self.next();
                    let args = self.args()?;
                    return Ok(Stmt::Setting { name: w, args, span: start.to(self.prev_span()) });
                }
                s if PROPS.contains(&s) => {
                    return Err(Diag::help(
                        start,
                        tr!("свойство `{}` стоит отдельно от фигуры", "property `{}` is not attached to a shape", s),
                        tr!(
                            "свойства пишутся после фигуры и до её блока: ball(1) {} ...",
                            "properties go after the shape and before its block: ball(1) {} ...",
                            s
                        ),
                    ));
                }
                _ => {}
            }
        }
        self.node().map(Stmt::Node)
    }

    fn let_stmt(&mut self) -> Res<Stmt> {
        self.next();
        let (name, _) = self.ident(&tr!("имя", "a name"))?;
        let mut params = None;
        if self.eat("(") {
            let mut ps = Vec::new();
            while !self.eat(")") {
                ps.push(self.ident(&tr!("имя параметра", "a parameter name"))?.0);
                if !self.is(")") {
                    self.want(",", &tr!("между параметрами", "between parameters"))?;
                }
            }
            params = Some(ps);
        }
        self.want("=", &tr!("после имени", "after the name"))?;
        Ok(Stmt::Let { name, params, value: self.expr()? })
    }

    fn knob(&mut self, start: Span) -> Res<Stmt> {
        self.next();
        let (name, _) = self.ident(&tr!("имя ручки", "the knob's name"))?;
        self.want("=", &tr!("после имени", "after the name"))?;
        let value = self.expr()?;
        let usage = || {
            tr!(
                "ручка пишется так: knob size = 1 from 0.5 to 2 \"Размер\"",
                "a knob looks like this: knob size = 1 from 0.5 to 2 \"Size\""
            )
        };
        if !self.word("from") {
            return Err(Diag::help(self.span(), tr!("у ручки нет пределов", "the knob has no limits"), usage()));
        }
        self.next();
        let min = self.expr()?;
        if !self.word("to") {
            return Err(Diag::help(self.span(), tr!("у ручки нет верхнего предела", "the knob has no upper limit"), usage()));
        }
        self.next();
        let max = self.expr()?;
        let mut title = None;
        if let Tok::Str(s) = self.peek().clone() {
            self.next();
            title = Some(s);
        }
        Ok(Stmt::Knob { name, value, min, max, title, span: start.to(self.prev_span()) })
    }

    fn shape(&mut self, start: Span) -> Res<Stmt> {
        self.next();
        let (name, name_span) = self.ident(&tr!("имя новой фигуры", "the new shape's name"))?;
        if KINDS.contains(&name.as_str()) || SETTINGS.contains(&name.as_str()) || WORDS.contains(&name.as_str()) {
            return Err(Diag::new(name_span, tr!("имя `{}` уже занято", "the name `{}` is taken", name)));
        }
        let mut params = Vec::new();
        if self.eat("(") {
            while !self.eat(")") {
                let (p, _) = self.ident(&tr!("имя параметра", "a parameter name"))?;
                let default = if self.eat("=") { Some(self.expr()?) } else { None };
                params.push((p, default));
                if !self.is(")") {
                    self.want(",", &tr!("между параметрами", "between parameters"))?;
                }
            }
        }
        let body = self.block()?;
        Ok(Stmt::Shape { name, params, body, span: start.to(name_span) })
    }

    fn for_stmt(&mut self, start: Span) -> Res<Stmt> {
        self.next();
        let (var, _) = self.ident(&tr!("имя счётчика", "the counter's name"))?;
        if !self.word("in") {
            return Err(Diag::help(
                self.span(),
                tr!("здесь нужно `in`", "expected `in`"),
                tr!("цикл пишется так: for i in 0..12 {{ ... }}", "a loop looks like this: for i in 0..12 {{ ... }}"),
            ));
        }
        self.next();
        let from = self.expr()?;
        self.want("..", &tr!("между началом и концом", "between the start and the end"))?;
        let to = self.expr()?;
        let span = start.to(self.prev_span());
        Ok(Stmt::For { var, from, to, body: self.block()?, span })
    }

    fn if_stmt(&mut self) -> Res<Stmt> {
        self.next();
        let cond = self.expr()?;
        let yes = self.block()?;
        let mut no = Vec::new();
        if self.word("else") {
            self.next();
            no = if self.word("if") { vec![self.if_stmt()?] } else { self.block()? };
        }
        Ok(Stmt::If { cond, yes, no })
    }

    fn node(&mut self) -> Res<Node> {
        let start = self.span();
        let mut label = None;
        let mut op = Op::Add;
        // `cut label: ball(1)` and `label: cut ball(1)` both read well
        for _ in 0..2 {
            if matches!(self.peek2(), Tok::P(":")) {
                label = Some(self.ident(&tr!("имя", "a name"))?.0);
                self.next();
            }
            let word = match self.peek() {
                Tok::Ident(s) => s.as_str(),
                _ => "",
            };
            op = match word {
                "cut" => Op::Cut,
                "keep" => Op::Keep,
                "paint" => Op::Paint,
                _ => break,
            };
            self.next();
        }
        let (kind, kind_span) = self.ident(&tr!("название фигуры", "a shape"))?;
        let args = if self.is("(") { self.args()? } else { Vec::new() };
        let mut props = Vec::new();
        self.props(&mut props)?;
        let props_end = self.prev_span().end;
        let body = if self.is("{") { Some(self.block()?) } else { None };
        if body.is_some() {
            // `group { ... } at (1, 0, 0)` reads just as well
            self.props(&mut props)?;
        }
        if let Tok::Ident(w) = self.peek().clone() {
            // A word straight after a shape on the same line is most likely a misspelt property.
            let same_line = !self.src[self.prev_span().end as usize..self.span().start as usize].contains('\n');
            let next_ok = matches!(self.peek2(), Tok::P("(" | ":" | "{")) || WORDS.contains(&w.as_str());
            if same_line && !next_ok {
                let help = match closest(&w, PROPS.iter().copied()) {
                    _ if ["alpha", "transparent", "transparency", "glass"].contains(&w.as_str()) => {
                        tr!("прозрачность тел: clear 0.9, плоских вещей: opacity 0.5", "solids: clear 0.9, flat things: opacity 0.5")
                    }
                    Some(p) => tr!("может быть, `{}`?", "did you mean `{}`?", p),
                    None => tr!("свойства: {}", "properties: {}", PROPS.join(", ")),
                };
                return Err(Diag::help(self.span(), tr!("нет такого свойства: `{}`", "no such property: `{}`", w), help));
            }
        }
        let span = start.to(self.prev_span());
        Ok(Node { op, label, kind, kind_span, args, props, body, span, props_end })
    }

    fn props(&mut self, out: &mut Vec<Prop>) -> Res<()> {
        while let Tok::Ident(w) = self.peek().clone() {
            // `at: ball(1)` is a part called "at", not a property
            if !PROPS.contains(&w.as_str()) || matches!(self.peek2(), Tok::P(":")) {
                break;
            }
            let start = self.next().span;
            let value = self.expr()?;
            out.push(Prop { name: w, value, span: start.to(self.prev_span()) });
        }
        Ok(())
    }

    fn args(&mut self) -> Res<Vec<Arg>> {
        let open = self.want("(", &tr!("после названия", "after the name"))?;
        let mut out = Vec::new();
        while !self.eat(")") {
            if self.peek() == &Tok::Eof {
                return Err(Diag::new(open, tr!("эта скобка `(` не закрыта", "this `(` is never closed")));
            }
            let mut name = None;
            if let (Tok::Ident(s), Tok::P("=" | ":")) = (self.peek().clone(), self.peek2()) {
                name = Some((s, self.next().span));
                self.next();
            }
            out.push(Arg { name, value: self.expr()? });
            if !self.is(")") {
                self.want(",", &tr!("или `)`", "or `)`"))?;
            }
        }
        Ok(out)
    }

    pub fn expr(&mut self) -> Res<Expr> {
        self.depth += 1;
        if self.depth > 80 {
            return Err(Diag::new(self.span(), tr!("слишком сложное выражение", "the expression is nested too deeply")));
        }
        let e = self.binary(0)?;
        self.depth -= 1;
        Ok(e)
    }

    fn binary(&mut self, min: u8) -> Res<Expr> {
        let mut left = self.unary()?;
        while let Tok::P(op) = *self.peek() {
            let (power, right_power) = match op {
                "||" => (1, 2),
                "&&" => (3, 4),
                "==" | "!=" | "<" | ">" | "<=" | ">=" => (5, 6),
                "+" | "-" => (7, 8),
                "*" | "/" | "%" => (9, 10),
                "^" => (13, 12),
                _ => break,
            };
            if power < min {
                break;
            }
            // `ball(1)` on one line and `-2` on the next can't happen in this
            // grammar, so an operator always continues the expression.
            self.next();
            let right = self.binary(right_power)?;
            let span = left.span().to(right.span());
            left = Expr::Bin(op, Box::new(left), Box::new(right), span);
        }
        Ok(left)
    }

    fn unary(&mut self) -> Res<Expr> {
        let start = self.span();
        if self.eat("-") {
            let e = self.binary(11)?;
            let span = start.to(e.span());
            return Ok(Expr::Neg(Box::new(e), span));
        }
        if self.eat("+") {
            return self.unary();
        }
        let mut e = self.atom()?;
        while self.is(".") {
            self.next();
            let (n, s) = self.ident("x, y, z")?;
            let k = match n.as_str() {
                "x" => 0,
                "y" => 1,
                "z" => 2,
                _ => {
                    return Err(Diag::new(s, tr!("у точки есть только .x, .y и .z", "a point only has .x, .y and .z")));
                }
            };
            let span = e.span().to(s);
            e = Expr::Part(Box::new(e), k, span);
        }
        Ok(e)
    }

    fn atom(&mut self) -> Res<Expr> {
        let t = self.next();
        Ok(match t.tok {
            Tok::Num(v) => Expr::Num(v, t.span),
            Tok::Color(c) => Expr::Color(c, t.span),
            Tok::Str(s) => Expr::Str(s, t.span),
            Tok::Ident(s) => {
                if self.is("(") {
                    let args = self.args()?;
                    Expr::Call(s, args, t.span.to(self.prev_span()))
                } else {
                    Expr::Var(s, t.span)
                }
            }
            Tok::P("(") => {
                let mut items = vec![self.expr()?];
                while self.eat(",") {
                    items.push(self.expr()?);
                }
                let end = self.want(")", &tr!("в конце", "at the end"))?;
                let span = t.span.to(end);
                match items.len() {
                    1 => items.pop().unwrap(),
                    2 | 3 => Expr::Vec(items, span),
                    n => {
                        return Err(Diag::help(
                            span,
                            tr!("в точке {} чисел, а нужно 2 или 3", "a point has 2 or 3 numbers, not {}", n),
                            tr!("список пишется в [ ]", "write a list in [ ]"),
                        ));
                    }
                }
            }
            Tok::P("[") => {
                let mut items = Vec::new();
                while !self.is("]") {
                    if self.peek() == &Tok::Eof {
                        return Err(Diag::new(t.span, tr!("эта скобка `[` не закрыта", "this `[` is never closed")));
                    }
                    items.push(self.expr()?);
                    if !self.is("]") {
                        self.want(",", &tr!("или `]`", "or `]`"))?;
                    }
                }
                let end = self.next().span;
                Expr::List(items, t.span.to(end))
            }
            _ => {
                self.i = self.i.saturating_sub(usize::from(t.tok != Tok::Eof));
                return Err(Diag::new(
                    t.span,
                    tr!("здесь нужно число, точка или выражение, а стоит {}", "expected a value, found {}", self.found()),
                ));
            }
        })
    }
}
