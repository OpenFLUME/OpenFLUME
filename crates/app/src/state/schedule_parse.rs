//! Clipboard → schedule rows (port of `src/ui/scheduleParse.ts`).
//!
//! Analysts copy two-column data out of Excel / Sheets (tab-separated) or a CSV
//! file (comma-separated) and paste it into a schedule / curve grid.  Pasted
//! numbers are interpreted in the grid's CURRENT DISPLAY units and converted to
//! SI here, so a paste matches what the analyst sees.

use super::units::{QuantityKind, convert_to_si};

/// Split clipboard text into a cell matrix.  Tabs win over commas per line.
pub fn parse_delimited(text: &str) -> Vec<Vec<String>> {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|line| {
            let sep = if line.contains('\t') { '\t' } else { ',' };
            line.split(sep).map(|c| c.trim().to_string()).collect()
        })
        .collect()
}

/// Strict full-string numeric parse: "10 ft" or "1.5e3Pa" is rejected rather
/// than silently truncated.
fn parse_strict_number(cell: &str) -> Option<f64> {
    let t = cell.trim();
    if t.is_empty() {
        return None;
    }
    t.parse::<f64>().ok().filter(|v| !v.is_nan())
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScheduleParseResult {
    /// Parsed rows in SI.
    pub rows: Vec<[f64; 2]>,
    /// Lines skipped because either cell was empty / non-numeric.
    pub skipped: usize,
}

/// Convert a cell matrix to SI schedule rows.  Extra columns are ignored;
/// header-looking lines (non-numeric first cell) are skipped and counted.
pub fn cells_to_schedule(
    cells: &[Vec<String>],
    x_kind: QuantityKind,
    y_kind: QuantityKind,
    x_unit: &str,
    y_unit: &str,
) -> ScheduleParseResult {
    let mut rows = Vec::new();
    let mut skipped = 0;
    for line in cells {
        let parsed = (line.len() >= 2)
            .then(|| (parse_strict_number(&line[0]), parse_strict_number(&line[1])));
        match parsed {
            Some((Some(x), Some(y))) => {
                rows.push([
                    convert_to_si(x_kind, x, x_unit),
                    convert_to_si(y_kind, y, y_unit),
                ]);
            }
            _ => skipped += 1,
        }
    }
    ScheduleParseResult { rows, skipped }
}

/// One-call convenience: clipboard text → SI schedule rows.
pub fn parse_schedule_text(
    text: &str,
    x_kind: QuantityKind,
    y_kind: QuantityKind,
    x_unit: &str,
    y_unit: &str,
) -> ScheduleParseResult {
    cells_to_schedule(&parse_delimited(text), x_kind, y_kind, x_unit, y_unit)
}

/// Index of the first row whose x decreases (schedules must be non-decreasing).
pub fn first_monotonic_violation(rows: &[[f64; 2]]) -> Option<usize> {
    rows.windows(2)
        .position(|w| w[1][0] < w[0][0])
        .map(|i| i + 1)
}

/// True when any two rows share an identical x value.
pub fn has_duplicate_x(rows: &[[f64; 2]]) -> bool {
    rows.iter()
        .enumerate()
        .any(|(i, r)| rows[..i].iter().any(|p| p[0] == r[0]))
}
