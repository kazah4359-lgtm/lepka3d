//! Text to tokens.

use crate::diag::{Diag, Res, Span};
use crate::tr;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Ident(String),
    Num(f64),
    /// sRGB, 0..=255
    Color([u8; 3]),
    Str(String),
    /// Punctuation, one or two characters.
    P(&'static str),
    Eof,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    pub span: Span,
}

const PUNCT: [&str; 27] = [
    "..", "&&", "||", "<=", ">=", "==", "!=", "(", ")", "{", "}", "[", "]", ",", ":", "=", "+", "-", "*", "/",
    "%", "^", "<", ">", ".", "!", ";",
];

pub fn lex(src: &str) -> Res<Vec<Token>> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = src[i..].chars().next().unwrap();
        if c.is_whitespace() || c == '\u{feff}' {
            i += c.len_utf8();
            continue;
        }
        let rest = &src[i..];
        let line_end = rest.find('\n').map_or(src.len(), |n| i + n);
        // `// ...` is a comment; `# ...` too, as long as it can't be a colour.
        if rest.starts_with("//") || (c == '#' && rest[1..].starts_with([' ', '\t', '\n', '\r', '#', '!'])) {
            i = line_end;
            continue;
        }
        let start = i;
        if c == '#' {
            let len = rest[1..].bytes().take_while(|c| c.is_ascii_alphanumeric()).count();
            let hex = &rest[1..1 + len];
            i += 1 + len;
            let span = Span::new(start, i);
            let rgb = parse_hex(hex).ok_or_else(|| {
                Diag::help(
                    span,
                    tr!("«#{}» не похоже на цвет", "`#{}` is not a colour", hex),
                    tr!(
                        "цвет пишется как #f80 или #ff8800, комментарий начинается с //",
                        "write a colour as #f80 or #ff8800; a comment starts with //"
                    ),
                )
            })?;
            out.push(Token { tok: Tok::Color(rgb), span });
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            // `0..5` is a range, not `0.` and `.5`
            if i < b.len() && b[i] == b'.' && b.get(i + 1) != Some(&b'.') {
                i += 1;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if i < b.len() && (b[i] | 32) == b'e' {
                let sign = usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
                if b.get(i + 1 + sign).is_some_and(u8::is_ascii_digit) {
                    i += 1 + sign;
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            let span = Span::new(start, i);
            let v = src[start..i].parse::<f64>().map_err(|_| {
                Diag::new(span, tr!("не могу прочитать число", "cannot read this number"))
            })?;
            out.push(Token { tok: Tok::Num(v), span });
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let len: usize = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .map(char::len_utf8)
                .sum();
            i += len;
            out.push(Token { tok: Tok::Ident(src[start..i].into()), span: Span::new(start, i) });
            continue;
        }
        if c == '"' {
            let Some(len) = src[i + 1..line_end].find('"') else {
                return Err(Diag::new(
                    Span::new(start, line_end),
                    tr!("кавычка не закрыта", "this quote is never closed"),
                ));
            };
            i += len + 2;
            out.push(Token {
                tok: Tok::Str(src[start + 1..i - 1].into()),
                span: Span::new(start, i),
            });
            continue;
        }
        if let Some(p) = PUNCT.iter().find(|p| rest.starts_with(**p)) {
            i += p.len();
            // `;` is allowed between statements and means nothing
            if *p != ";" {
                out.push(Token { tok: Tok::P(p), span: Span::new(start, i) });
            }
            continue;
        }
        return Err(Diag::new(
            Span::new(start, start + c.len_utf8()),
            tr!("лишний символ «{}»", "unexpected character `{}`", c),
        ));
    }
    out.push(Token { tok: Tok::Eof, span: Span::new(src.len(), src.len()) });
    Ok(out)
}

fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let d: Option<Vec<u8>> = s.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect();
    match d?.as_slice() {
        [r, g, b] => Some([r * 17, g * 17, b * 17]),
        [a, b, c, d, e, f] => Some([a * 16 + b, c * 16 + d, e * 16 + f]),
        _ => None,
    }
}
