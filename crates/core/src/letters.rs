//! Our own letters: every one is a few strokes on a grid 1 unit tall, so that
//! they can be modelled out of clay and also drawn flat on contact sheets.

/// Strokes of a glyph and its width. A stroke is a run of points `xy` on a grid
/// where a digit is 1/6 of the height: `00` is the bottom left, `46` the top
/// right of an ordinary letter. `~` before a stroke bends it into a smooth line,
/// `@` is an oval.
fn glyph(c: char) -> Option<(&'static str, f32)> {
    Some(match c {
        ' ' => ("", 2.6),
        'А' | 'A' => ("00 26 40|12 32", 4.0),
        'Б' => ("46 06 00 20~30 41 42 33 23|23 03", 4.0),
        'В' | 'B' => ("00 06 26~36 45 44 33 23|03 23~33 42 41 30 20|20 00", 4.0),
        'Г' => ("00 06 46", 3.6),
        'Д' => ("0- 00 50 5-|10 16 46 40", 5.0),
        'Е' | 'E' => ("46 06 00 40|03 33", 3.8),
        'Ё' => ("46 06 00 40|03 33|17 17|37 37", 3.8),
        'Ж' => ("30 36|06 33 00|66 33 60", 6.0),
        'З' => ("~05 16 36 45 44 33|33 23|~33 42 41 30 10 01", 4.0),
        '3' => ("~05 16 36 45 44 33|33 23|~33 42 41 30 10 01", 4.0),
        'И' => ("06 00 46 40", 4.0),
        'Й' => ("06 00 46 40|18 27 38", 4.0),
        'К' | 'K' => ("00 06|46 03 40", 4.0),
        'Л' => ("00 26 40", 4.0),
        'М' | 'M' => ("00 06 22 46 40", 4.6),
        'Н' | 'H' => ("00 06|46 40|03 43", 4.0),
        'О' | 'O' => ("@", 4.4),
        '0' => ("@", 4.0),
        'П' => ("00 06 46 40", 4.0),
        'Р' | 'P' => ("00 06 26~36 45 44 33 23|23 03", 4.0),
        'С' | 'C' => ("~45 36 16 05 01 10 30 41", 4.0),
        'Т' | 'T' => ("06 46|26 20", 4.0),
        'У' => ("06 23|46 10", 4.0),
        'Ф' => ("20 26|@0145", 4.0),
        'Х' | 'X' => ("06 40|00 46", 4.0),
        'Ц' => ("06 00 50 5-|46 40", 4.8),
        'Ч' => ("06 04 13 43|46 40", 4.0),
        'Ш' => ("06 00 60 66|36 30", 6.0),
        'Щ' => ("06 00 70 7-|36 30|66 60", 6.8),
        'Ъ' => ("06 16 10 30~40 51 52 43 33|33 13", 5.0),
        'Ы' => ("06 00 20~30 41 42 33 23|23 03|66 60", 6.0),
        'Ь' => ("06 00 20~30 41 42 33 23|23 03", 4.0),
        'Э' => ("~05 16 36 45 41 30 10 01|43 13", 4.0),
        'Ю' => ("00 06|03 23|@2066", 6.0),
        'Я' => ("40 46 26~16 05 04 13 23|23 43|23 00", 4.0),
        'D' => ("00 06 16~36 45 41 30 10|10 00", 4.0),
        'F' => ("00 06 46|03 33", 3.8),
        'G' => ("~45 36 16 05 01 10 30 41|41 43 23", 4.2),
        'I' => ("00 06", 0.6),
        'J' => ("46 42~41 30 10 01", 4.0),
        'L' => ("06 00 40", 3.8),
        'N' => ("00 06 40 46", 4.0),
        'Q' => ("@|22 40", 4.4),
        'R' => ("00 06 26~36 45 44 33 23|23 03|23 40", 4.0),
        'S' => ("~45 36 16 05 04 13 33 42 41 30 10 01", 4.0),
        'U' => ("06 02~01 10 30 41 42|42 46", 4.0),
        'V' => ("06 20 46", 4.0),
        'W' => ("06 10 34 50 66", 6.0),
        'Y' => ("06 23 46|23 20", 4.0),
        'Z' => ("06 46 00 40", 4.0),
        '1' => ("04 26 20", 2.4),
        '2' => ("~05 16 36 45 44 33|33 00 40", 4.0),
        '4' => ("30 36 02 42", 4.0),
        '5' => ("46 06 03 23~33 42 41 30 10 01", 4.0),
        '6' => ("~45 36 16 05 02 10 30 41 42 33 13 02", 4.0),
        '7' => ("06 46 10", 4.0),
        '8' => ("~23 13 04 05 16 36 45 44 33 23 13 02 01 10 30 41 42 33 23", 4.0),
        '9' => ("~01 10 30 41 44 36 16 05 04 13 33 44", 4.0),
        '.' => ("00 00", 0.6),
        ',' => ("10 0-", 1.0),
        '!' => ("06 02|00 00", 0.6),
        '?' => ("~05 16 36 45 44 33 22|20 20", 4.0),
        '-' => ("03 23", 2.4),
        '−' | '–' => ("03 33", 3.4),
        '—' => ("03 53", 5.0),
        '×' => ("01 45|05 41", 4.0),
        '₽' => ("10 16 36~46 55 54 43 33|33 03|01 31", 5.0),
        '€' => ("~55 46 26 14 12 20 40 51|04 34|02 32", 5.0),
        '$' => ("~45 35 15 04 13 33 42 31 11 02|27 2-", 4.0),
        '№' => ("00 06 40 46|@6386|60 80", 8.0),
        '°' => ("@0426", 2.0),
        '«' => ("24 03 22|54 33 52", 5.0),
        '»' => ("04 23 02|34 53 32", 5.0),
        '₸' => ("06 46|04 44|24 20", 4.0),
        '…' => ("00 00|30 30|60 60", 6.0),
        ';' => ("14 14|11 0-", 1.0),
        '•' => ("@0224|03 23|12 14", 2.0),
        '·' => ("03 03", 0.6),
        '²' => ("~06 17 27 36 25|25 03 33", 3.0),
        '³' => ("~06 17 27 36 25|25 15|~25 34 23 13 04", 3.0),
        '@' => ("~7- 3- 01 05 37 57 85 83 62 64|@3264", 8.0),
        '\'' | '’' => ("06 05", 0.6),
        '“' | '”' | '„' => ("06 05|16 15", 1.4),
        '+' => ("03 43|25 21", 4.0),
        ':' => ("04 04|01 01", 0.6),
        '/' => ("0- 37", 3.0),
        '(' => ("~17 05 01 1-", 1.4),
        ')' => ("~07 15 11 0-", 1.4),
        '=' => ("04 34|02 32", 3.4),
        '*' => ("16 13|05 24|25 04", 2.4),
        '%' => ("00 46|15 15|31 31", 4.0),
        '#' => ("10 16|30 36|04 44|02 42", 4.0),
        '&' => ("40 05~16 26 35 24 02 01 10 20 42", 4.2),
        '"' => ("06 05|16 15", 1.4),
        '_' => ("00 30", 3.4),
        _ => return None,
    })
}

/// Everything that can be written besides letters and digits.
pub fn signs() -> String {
    let all = ('!'..='\u{2bff}').filter(|c| !c.is_alphabetic() && !c.is_ascii_digit() && glyph(*c).is_some());
    all.map(String::from).collect::<Vec<_>>().join(" ")
}

type Stroke = Vec<[f32; 2]>;

/// Strokes of a line of text, 1 unit tall, centred on x = 0, standing on y = 0.
/// `gap` is the space between letters, measured between the middles of strokes.
/// The second value is a character we have no shape for.
pub fn strokes(text: &str, gap: f32) -> (Vec<Stroke>, Option<char>) {
    let mut out: Vec<Stroke> = Vec::new();
    let mut x = 0.0f32;
    let mut width = 0.0f32;
    let mut unknown = None;
    for c in text.chars() {
        let up = c.to_uppercase().next().unwrap_or(c);
        let Some((path, w)) = glyph(up) else {
            unknown = unknown.or(Some(c));
            continue;
        };
        for part in path.split('|').filter(|p| !p.is_empty()) {
            if let Some(size) = part.strip_prefix('@') {
                // `@` is as big as the letter, `@0145` goes from 01 to 45
                let (lo, hi) = if size.is_empty() { ([x, 0.0], [x + w / 6.0, 1.0]) } else { (point(&size[..2], x), point(&size[2..], x)) };
                out.push(oval(lo, hi));
                continue;
            }
            // `a b~c d` is straight up to b and smooth from b on
            let mut line: Stroke = Vec::new();
            for (i, piece) in part.split('~').enumerate() {
                let pts: Stroke = piece.split_whitespace().map(|p| point(p, x)).collect();
                if i == 0 {
                    line = pts;
                } else {
                    let mut from: Stroke = line.last().copied().into_iter().collect();
                    from.extend(pts);
                    let smooth = crate::eval::smooth_line(
                        &from.iter().map(|p| glam::Vec3::new(p[0], p[1], 0.0)).collect::<Vec<_>>(),
                        false,
                        7,
                    );
                    line.pop();
                    line.extend(smooth.iter().map(|p| [p.x, p.y]));
                }
            }
            out.push(line);
        }
        x += w / 6.0 + gap;
        width = x - gap;
    }
    for s in &mut out {
        for p in s {
            p[0] -= width * 0.5;
        }
    }
    (out, unknown)
}

/// How wide `strokes(text, gap)` is.
pub fn width(text: &str, gap: f32) -> f32 {
    let w: f32 = text
        .chars()
        .filter_map(|c| glyph(c.to_uppercase().next().unwrap_or(c)))
        .map(|g| g.1 / 6.0 + gap)
        .sum();
    (w - gap).max(0.0)
}

fn point(p: &str, x: f32) -> [f32; 2] {
    let v = |b: u8| if b == b'-' { -1.2 } else { (b - b'0') as f32 };
    let b = p.as_bytes();
    [x + v(b[0]) / 6.0, v(b[1]) / 6.0]
}

fn oval(lo: [f32; 2], hi: [f32; 2]) -> Stroke {
    (0..=40)
        .map(|i| {
            let a = std::f32::consts::TAU * i as f32 / 40.0;
            // a little squarer than an ellipse
            let f = |v: f32| 0.5 + 0.5 * v.signum() * v.abs().powf(0.85);
            [lo[0] + (hi[0] - lo[0]) * f(a.sin()), lo[1] + (hi[1] - lo[1]) * f(a.cos())]
        })
        .collect()
}
