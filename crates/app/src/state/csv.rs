//! RFC-4180 encoding with spreadsheet-formula protection (port of `csv.ts`),
//! shared by every CSV export.

fn is_numeric_text(s: &str) -> bool {
    // ^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?$ (case-insensitive)
    let b = s.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let int_start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let int_digits = i - int_start;
    let mut frac_digits = 0;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let f = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        frac_digits = i - f;
    }
    if int_digits == 0 && frac_digits == 0 {
        return false;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let e = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == e {
            return false;
        }
    }
    i == b.len()
}

/// A cell value: text or a number (non-finite numbers are empty cells).
#[derive(Debug, Clone, PartialEq)]
pub enum CsvValue<'a> {
    Text(&'a str),
    Number(f64),
    Empty,
}

impl<'a> From<&'a str> for CsvValue<'a> {
    fn from(s: &'a str) -> Self {
        CsvValue::Text(s)
    }
}
impl<'a> From<&'a String> for CsvValue<'a> {
    fn from(s: &'a String) -> Self {
        CsvValue::Text(s)
    }
}
impl From<f64> for CsvValue<'_> {
    fn from(v: f64) -> Self {
        CsvValue::Number(v)
    }
}

/// Free text: formula leaders (`= + - @ TAB CR`) get a leading `'` unless the
/// text is a plain number; quote when it holds a comma, quote, newline or
/// outer whitespace.
pub fn csv_text_cell(text: &str) -> String {
    let mut text = text.to_string();
    let leader = text
        .chars()
        .next()
        .is_some_and(|c| matches!(c, '=' | '+' | '@' | '\t' | '\r' | '-'));
    if leader && !is_numeric_text(text.trim()) {
        text = format!("'{text}");
    }
    if text.contains(['"', ',', '\r', '\n']) || text != text.trim() {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text
    }
}

pub fn csv_cell(value: &CsvValue<'_>) -> String {
    match value {
        CsvValue::Empty => String::new(),
        CsvValue::Number(v) if v.is_finite() => openflume_core::js_compat::js_number_to_string(*v),
        CsvValue::Number(_) => String::new(),
        CsvValue::Text(t) => csv_text_cell(t),
    }
}

pub fn csv_row(values: &[CsvValue<'_>]) -> String {
    values.iter().map(csv_cell).collect::<Vec<_>>().join(",")
}

/// Comment values must stay on one line.
pub fn csv_comment_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut in_break = false;
    for c in value.chars() {
        if c == '\r' || c == '\n' {
            if !in_break {
                out.push(' ');
            }
            in_break = true;
        } else {
            in_break = false;
            out.push(c);
        }
    }
    out
}
