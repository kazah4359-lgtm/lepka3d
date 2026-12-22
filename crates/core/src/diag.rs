//! Messages for the person and for the agent. Every message exists in Russian
//! and in English; the language is chosen once at start.

use std::sync::atomic::{AtomicBool, Ordering};

static RUSSIAN: AtomicBool = AtomicBool::new(false);

pub fn set_russian(on: bool) {
    RUSSIAN.store(on, Ordering::Relaxed);
}

pub fn russian() -> bool {
    RUSSIAN.load(Ordering::Relaxed)
}

/// `tr!("русский {}", "english {}", args...)`
#[macro_export]
macro_rules! tr {
    ($ru:literal, $en:literal $(, $a:expr)* $(,)?) => {
        if $crate::diag::russian() { format!($ru $(, $a)*) } else { format!($en $(, $a)*) }
    };
}

/// A byte range in the scene text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Span { start: start as u32, end: end as u32 }
    }
    pub fn to(self, other: Span) -> Span {
        Span { start: self.start.min(other.start), end: self.end.max(other.end) }
    }
    pub fn range(self) -> std::ops::Range<usize> {
        self.start as usize..self.end as usize
    }
}

#[derive(Clone, Debug)]
pub struct Diag {
    pub span: Span,
    pub msg: String,
    pub help: Option<String>,
}

pub type Res<T> = Result<T, Box<Diag>>;

impl Diag {
    pub fn new(span: Span, msg: String) -> Box<Diag> {
        Box::new(Diag { span, msg, help: None })
    }
    pub fn help(span: Span, msg: String, help: String) -> Box<Diag> {
        Box::new(Diag { span, msg, help: Some(help) })
    }

    /// The message with the line it is about, the way a compiler prints it.
    pub fn show(&self, file: &str, src: &str) -> String {
        let (line, col) = line_col(src, self.span.start as usize);
        let text = src.lines().nth(line - 1).unwrap_or("");
        let len = src
            .get(self.span.range())
            .map(|s| s.lines().next().unwrap_or("").chars().count())
            .unwrap_or(1)
            .max(1);
        let pad = format!("{line}").len();
        let mut out = format!("{file}:{line}:{col}: {}\n", self.msg);
        out += &format!("{:pad$} |\n{line} | {text}\n", "");
        out += &format!("{:pad$} | {}{}\n", "", " ".repeat(col - 1), "^".repeat(len));
        if let Some(h) = &self.help {
            out += &format!("{:pad$} = {h}\n", "");
        }
        out
    }
}

/// 1-based line and column (in characters).
pub fn line_col(src: &str, at: usize) -> (usize, usize) {
    let mut at = at.min(src.len());
    while !src.is_char_boundary(at) {
        at -= 1;
    }
    let before = &src[..at];
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    (line, col)
}

/// The closest known word, for "did you mean".
pub fn closest<'a>(word: &str, known: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let limit = (word.chars().count() / 3).max(1);
    known
        .into_iter()
        .map(|k| (distance(word, k), k))
        .filter(|(d, _)| *d <= limit)
        .min_by_key(|(d, _)| *d)
        .map(|(_, k)| k)
}

fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut diag = row[0];
        row[0] = i;
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { diag } else { diag + 1 };
            diag = row[j];
            row[j] = cost.min(row[j] + 1).min(row[j - 1] + 1);
        }
    }
    row[b.len()]
}
