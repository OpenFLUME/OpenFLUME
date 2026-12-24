//! `--check` mode: compare a regenerated report with the committed one.
//!
//! A report is a document of prose, tables and pass/fail marks.  Everything
//! that is not a number (prose, verdict words, marks, table structure) must
//! be identical — a flipped gate is a text difference.  Numbers are compared
//! pairwise within a tolerance that follows the printed precision:
//!
//! * `|a − b| ≤ max(rel·max(|a|,|b|), 1 unit of the last printed digit)`, and
//! * numbers printed in scientific notation whose magnitudes are both below
//!   `sci_noise_below` (solver-tolerance-level residuals such as
//!   `3.2e-09 %`) agree when their decades differ by at most one: their last
//!   digits are rounding noise of an iterative solve, not a result.
//!
//! `rel` defaults to 1e-6, far inside every tolerance the reports state.
//!
//! A report whose rows include numerically chaotic solves (the chilldown
//! report's subcooled-LN₂ rows) uses [`compare_markdown_excluding`]: those
//! units are removed from the digit-by-digit comparison and checked against a
//! documented ensemble band instead (`chilldown_check`).
//!
//! The provenance line ([`PROVENANCE_PREFIX`], the real-fluid backend the
//! report was generated with) is taken out of the comparison and reported
//! instead ([`Comparison::provenance_old`] / [`Comparison::provenance_new`]):
//! a check may compare a regenerated report on one backend with committed
//! evidence of the other (the numbers are then held to the same tolerances,
//! which is the cross-backend agreement claim), and reports committed before
//! the line existed have none.  Between two reports of the same backend the
//! line must be identical.

use openflume_core::math::DetMath;

/// Start of a report's provenance line (`reports::provenance_line`).
pub const PROVENANCE_PREFIX: &str = "Real-fluid properties:";

#[derive(Clone, Debug)]
pub struct Tolerances {
    pub rel: f64,
    pub sci_noise_below: f64,
    /// Lines containing one of these phrases state a wall-clock time; their
    /// numbers are not compared (the text around them still is).
    pub volatile: Vec<String>,
}

impl Default for Tolerances {
    fn default() -> Self {
        Tolerances {
            rel: 1e-6,
            sci_noise_below: 1e-6,
            volatile: vec![
                "takes about".into(),
                "wall time of".into(),
                "of solver time".into(),
            ],
        }
    }
}

impl Tolerances {
    /// Tolerances of the cross-backend check (`openflume-report check
    /// --backend heos --against-default`): a report regenerated on HEOS
    /// against the committed default-backend (tabular) evidence.  Text —
    /// every gate, verdict, pass/fail mark and flag — must still be
    /// identical; numbers agree within one unit of the last printed digit or
    /// `rel = 1e-5`.  Basis: the tabular backend's interpolation error is
    /// ≤ 1e-6 relative in T, ρ, cp and ≤ 1e-5 in transport properties
    /// (`docs/dev/tabular-backend.md`), and the measured difference between
    /// the two backends over all thirteen reports, outside the chilldown
    /// report's chaotic units, is at most one unit of the last printed digit
    /// (the largest, MRS 144.43 → 144.44 F, 6.9e-5 of the printed value;
    /// `docs/dev/verification-record.md`).  The same-backend
    /// check keeps [`Tolerances::default`].
    ///
    /// The cross-backend check of the chilldown report also leaves out the
    /// solves that did not converge: the table rows marked `*` and the items
    /// of the list of solves that did not converge
    /// (`chilldown_check::compare_cross_backend`).  A result that never
    /// converged has no backend-independent value.  Its dome-edge steps have
    /// no fixed point within the tolerance, so where the solve stops depends
    /// on the iteration path, which the last digits of the properties
    /// change: subcooled LH₂ 86.73 psia at N = 30 ends at 50.8 s on the
    /// tabular backend and 50.3 s on HEOS, and the K = 5 solve of subcooled
    /// LH₂ 136.72 psia converges on tabular and not on HEOS.  The
    /// same-backend check keeps comparing them digit by digit.
    pub fn cross_backend() -> Self {
        Tolerances {
            rel: 1e-5,
            ..Tolerances::default()
        }
    }
}

#[derive(Clone, Debug)]
pub struct NumberDeviation {
    pub line: usize,
    pub old: String,
    pub new: String,
    /// `|a − b| / max(|a|, |b|)`.
    pub rel: f64,
    pub within: bool,
}

/// A value of a numerically chaotic row checked against the envelope of a
/// documented perturbation ensemble instead of the committed digits.
#[derive(Clone, Debug)]
pub struct BandCheck {
    pub label: String,
    /// The value in the committed report (`None`: row not found).
    pub old: Option<f64>,
    /// The value in the regenerated report (`None`: row not found).
    pub new: Option<f64>,
    pub lo: f64,
    pub hi: f64,
}

impl BandCheck {
    pub fn passed(&self) -> bool {
        let inside = |v: Option<f64>| v.is_some_and(|x| x >= self.lo && x <= self.hi);
        inside(self.old) && inside(self.new)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Comparison {
    pub lines_old: usize,
    pub lines_new: usize,
    /// Lines whose non-numeric skeleton differs: (1-based line of the new
    /// report, old text, new text).
    pub text_diffs: Vec<(usize, String, String)>,
    pub numbers_compared: usize,
    pub deviations: Vec<NumberDeviation>,
    pub max_rel: f64,
    /// Units (table rows, paragraphs, list items) of the regenerated report
    /// that depend on a numerically chaotic solve and are therefore not
    /// compared digit by digit (see `chilldown_check`).
    pub chaotic_units_skipped: usize,
    pub band_checks: Vec<BandCheck>,
    /// Provenance line of the committed report (`None`: generated before the
    /// line existed).
    pub provenance_old: Option<String>,
    /// Provenance line of the regenerated report.
    pub provenance_new: Option<String>,
}

impl Comparison {
    /// Numbers outside tolerance.
    pub fn violations(&self) -> impl Iterator<Item = &NumberDeviation> {
        self.deviations.iter().filter(|d| !d.within)
    }
    pub fn band_failures(&self) -> impl Iterator<Item = &BandCheck> {
        self.band_checks.iter().filter(|b| !b.passed())
    }
    pub fn passed(&self) -> bool {
        self.lines_old == self.lines_new
            && self.text_diffs.is_empty()
            && self.violations().next().is_none()
            && self.band_failures().next().is_none()
    }
    pub fn summary(&self) -> String {
        let mut s = format!(
            "{} numbers compared, max relative deviation {:.2e}, {} outside tolerance, {} text differences, lines {}→{}",
            self.numbers_compared,
            self.max_rel,
            self.violations().count(),
            self.text_diffs.len(),
            self.lines_old,
            self.lines_new
        );
        if self.provenance_old != self.provenance_new {
            s.push_str(&format!(
                "; real-fluid backend: committed {}, regenerated {}",
                provenance_backend(self.provenance_old.as_deref()),
                provenance_backend(self.provenance_new.as_deref())
            ));
        }
        if self.chaotic_units_skipped > 0 || !self.band_checks.is_empty() {
            s.push_str(&format!(
                "; {} chaotic units not compared digit by digit, {} of {} ensemble band checks failed",
                self.chaotic_units_skipped,
                self.band_failures().count(),
                self.band_checks.len()
            ));
        }
        s
    }
}

#[derive(Debug, PartialEq)]
struct Num {
    text: String,
    value: f64,
    /// Unit of the last printed digit.
    ulp: f64,
    sci: bool,
}

/// Split a line into its non-numeric skeleton and the numbers in it.
fn tokenize(line: &str) -> (String, Vec<Num>) {
    let chars: Vec<char> = line.chars().collect();
    let mut skel = String::new();
    let mut nums = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let prev_alpha = i > 0 && (chars[i - 1].is_alphabetic() || chars[i - 1] == '_');
        let start_sign = (c == '-' || c == '−' || c == '+')
            && i + 1 < chars.len()
            && chars[i + 1].is_ascii_digit()
            && !prev_alpha
            && !(i > 0 && chars[i - 1].is_ascii_digit());
        if (c.is_ascii_digit() && !prev_alpha) || start_sign {
            let mut j = i;
            let mut text = String::new();
            if start_sign {
                text.push(if c == '−' { '-' } else { c });
                j += 1;
            }
            let ds = j;
            while j < chars.len() && chars[j].is_ascii_digit() {
                text.push(chars[j]);
                j += 1;
            }
            let mut decimals = 0usize;
            if j + 1 < chars.len() && chars[j] == '.' && chars[j + 1].is_ascii_digit() {
                text.push('.');
                j += 1;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    text.push(chars[j]);
                    decimals += 1;
                    j += 1;
                }
            }
            let mut sci = false;
            let mut exp = 0i32;
            if j < chars.len() && (chars[j] == 'e' || chars[j] == 'E') {
                let mut k = j + 1;
                let mut e = String::new();
                if k < chars.len() && (chars[k] == '+' || chars[k] == '-' || chars[k] == '−') {
                    e.push(if chars[k] == '−' { '-' } else { chars[k] });
                    k += 1;
                }
                if k < chars.len() && chars[k].is_ascii_digit() {
                    while k < chars.len() && chars[k].is_ascii_digit() {
                        e.push(chars[k]);
                        k += 1;
                    }
                    exp = e.parse().unwrap_or(0);
                    text.push('e');
                    text.push_str(&e);
                    sci = true;
                    j = k;
                }
            }
            // A digit run glued to letters on the right (`2D`, `3rd`) is a
            // label, not a quantity.
            let glued = j < chars.len() && chars[j].is_alphabetic() && !sci && decimals == 0;
            if j == ds || glued {
                skel.extend(&chars[i..j]);
                i = j.max(i + 1);
                continue;
            }
            let value: f64 = text.parse().unwrap_or(f64::NAN);
            let ulp = 10f64.dpowi(exp - decimals as i32);
            nums.push(Num {
                text,
                value,
                ulp,
                sci,
            });
            skel.push('#');
            i = j;
        } else {
            skel.push(c);
            i += 1;
        }
    }
    (skel, nums)
}

fn within(a: &Num, b: &Num, tol: &Tolerances) -> bool {
    if a.value == b.value {
        return true;
    }
    let (x, y) = (a.value.abs(), b.value.abs());
    if a.sci && b.sci && x < tol.sci_noise_below && y < tol.sci_noise_below {
        let (lx, ly) = (x.max(1e-300).dlog10(), y.max(1e-300).dlog10());
        return (lx - ly).abs() <= 1.0;
    }
    let d = (a.value - b.value).abs();
    d <= tol.rel * x.max(y) || d <= a.ulp.max(b.ulp) * 1.0000001
}

/// Blank the cells of table columns whose header names a wall-clock time
/// (`Solve time [s]`), so they take no part in the comparison.
fn mask_time_columns(text: &str) -> String {
    let mut cols: Vec<usize> = Vec::new();
    let mut out = Vec::new();
    for line in text.lines() {
        if !line.starts_with('|') {
            cols.clear();
            out.push(line.to_string());
            continue;
        }
        let cells: Vec<&str> = line.split('|').collect();
        if cells.iter().any(|c| c.contains("Solve time")) {
            cols = cells
                .iter()
                .enumerate()
                .filter(|(_, c)| c.contains("Solve time"))
                .map(|(i, _)| i)
                .collect();
            out.push(line.to_string());
            continue;
        }
        let masked: Vec<String> = cells
            .iter()
            .enumerate()
            .map(|(i, c)| {
                if cols.contains(&i) {
                    " ~ ".to_string()
                } else {
                    (*c).to_string()
                }
            })
            .collect();
        out.push(masked.join("|"));
    }
    out.join("\n")
}

/// Short name of the backend a provenance line states.
pub fn provenance_backend(line: Option<&str>) -> &'static str {
    match line {
        None => "unrecorded",
        Some(l) if l.contains("tabular backend") => "tabular",
        Some(l) if l.contains("HEOS") => "heos",
        Some(l) if l.contains(" none ") => "none",
        Some(_) => "unknown",
    }
}

/// `text` without its provenance line, and that line.
fn split_provenance(text: &str) -> (String, Option<String>) {
    let mut line = None;
    let mut out = String::with_capacity(text.len());
    for l in text.split_inclusive('\n') {
        if line.is_none() && l.starts_with(PROVENANCE_PREFIX) {
            line = Some(l.trim_end().to_string());
        } else {
            out.push_str(l);
        }
    }
    (out, line)
}

/// Record the provenance lines; the same backend must state them identically.
fn note_provenance(cmp: &mut Comparison, old: Option<String>, new: Option<String>) {
    if let (Some(a), Some(b)) = (&old, &new) {
        if a != b && provenance_backend(Some(a)) == provenance_backend(Some(b)) {
            cmp.text_diffs.push((0, a.clone(), b.clone()));
        }
    }
    cmp.provenance_old = old;
    cmp.provenance_new = new;
}

/// Compare two reports (see the module docs).
pub fn compare_markdown(old: &str, new: &str, tol: &Tolerances) -> Comparison {
    let ((old, po), (new, pn)) = (split_provenance(old), split_provenance(new));
    let (old, new) = (mask_time_columns(&old), mask_time_columns(&new));
    let lo: Vec<(usize, &str)> = old.lines().enumerate().collect();
    let ln: Vec<(usize, &str)> = new.lines().enumerate().collect();
    let mut cmp = compare_lines(&lo, &ln, tol);
    note_provenance(&mut cmp, po, pn);
    cmp
}

/// Split a markdown document into units: every table row and heading is a
/// unit, every list item (`- `, `1. `) with its continuation lines is one,
/// every other paragraph is one.  Blank lines belong to no unit.  Each unit
/// is a list of (0-based line index, text).
fn units(text: &str) -> Vec<Vec<(usize, &str)>> {
    let mut out: Vec<Vec<(usize, &str)>> = Vec::new();
    let mut open = false;
    for (i, line) in text.lines().enumerate() {
        let t = line.trim_start();
        if line.trim().is_empty() {
            open = false;
            continue;
        }
        let single = line.starts_with('|') || line.starts_with('#');
        let item = t.starts_with("- ")
            || t.split_once(". ")
                .is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
        if single || item || !open {
            out.push(vec![(i, line)]);
            open = !single;
        } else {
            out.last_mut().expect("open unit").push((i, line));
        }
    }
    out
}

/// Like [`compare_markdown`], but units (see `units`) for which `chaotic`
/// returns true are removed from both reports before the line-by-line
/// comparison, and blank lines are ignored (a chaotic list that becomes empty
/// removes its section).  The caller checks the chaotic values another way.
pub fn compare_markdown_excluding(
    old: &str,
    new: &str,
    tol: &Tolerances,
    chaotic: &dyn Fn(&str) -> bool,
) -> Comparison {
    let ((old, po), (new, pn)) = (split_provenance(old), split_provenance(new));
    let (old, new) = (mask_time_columns(&old), mask_time_columns(&new));
    let keep = |text: &'_ str| -> (Vec<(usize, String)>, usize) {
        let mut kept = Vec::new();
        let mut skipped = 0;
        for u in units(text) {
            let joined = u.iter().map(|(_, l)| *l).collect::<Vec<_>>().join("\n");
            if chaotic(&joined) {
                skipped += 1;
            } else {
                kept.extend(u.into_iter().map(|(i, l)| (i, l.to_string())));
            }
        }
        (kept, skipped)
    };
    let (ko, _) = keep(&old);
    let (kn, skipped) = keep(&new);
    let lo: Vec<(usize, &str)> = ko.iter().map(|(i, l)| (*i, l.as_str())).collect();
    let ln: Vec<(usize, &str)> = kn.iter().map(|(i, l)| (*i, l.as_str())).collect();
    let mut cmp = compare_lines(&lo, &ln, tol);
    cmp.chaotic_units_skipped = skipped;
    note_provenance(&mut cmp, po, pn);
    cmp
}

/// Pairwise comparison of two line sequences; line numbers reported are the
/// 1-based lines of the new report.
fn compare_lines(lo: &[(usize, &str)], ln: &[(usize, &str)], tol: &Tolerances) -> Comparison {
    let mut cmp = Comparison {
        lines_old: lo.len(),
        lines_new: ln.len(),
        ..Default::default()
    };
    for (&(_, a), &(idx, b)) in lo.iter().zip(ln.iter()) {
        if a == b {
            // Identical lines still count their numbers.
            cmp.numbers_compared += tokenize(a).1.len();
            continue;
        }
        let (sa, na) = tokenize(a);
        let (sb, nb) = tokenize(b);
        if sa != sb || na.len() != nb.len() {
            cmp.text_diffs.push((idx + 1, a.to_string(), b.to_string()));
            continue;
        }
        if tol
            .volatile
            .iter()
            .any(|v| a.contains(v.as_str()) || b.contains(v.as_str()))
        {
            continue;
        }
        for (x, y) in na.iter().zip(nb.iter()) {
            cmp.numbers_compared += 1;
            if x.text == y.text {
                continue;
            }
            let rel = (x.value - y.value).abs() / x.value.abs().max(y.value.abs());
            let rel = if rel.is_nan() { f64::INFINITY } else { rel };
            let ok = within(x, y, tol);
            if ok || rel.is_finite() {
                cmp.max_rel = cmp.max_rel.max(rel);
            }
            cmp.deviations.push(NumberDeviation {
                line: idx + 1,
                old: x.text.clone(),
                new: y.text.clone(),
                rel,
                within: ok,
            });
        }
    }
    cmp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_reports_pass() {
        let r = "| a | 1.234 | 5.6e-9 % |\nPASS\n";
        let c = compare_markdown(r, r, &Tolerances::default());
        assert!(c.passed(), "{}", c.summary());
        assert_eq!(c.numbers_compared, 2);
    }

    #[test]
    fn last_digit_and_noise_are_tolerated() {
        let a = "| x | 1.234 | 5.6e-9 % |";
        let b = "| x | 1.235 | 1.1e-8 % |";
        let c = compare_markdown(a, b, &Tolerances::default());
        assert!(c.passed(), "{:?}", c.deviations);
        assert_eq!(c.deviations.len(), 2);
    }

    #[test]
    fn real_deviation_and_gate_flip_fail() {
        let c = compare_markdown("| x | 1.234 |", "| x | 1.300 |", &Tolerances::default());
        assert!(!c.passed());
        assert_eq!(c.violations().count(), 1);
        let c = compare_markdown("gate: PASS 1.0", "gate: FAIL 1.0", &Tolerances::default());
        assert!(!c.passed());
        assert_eq!(c.text_diffs.len(), 1);
    }

    #[test]
    fn cross_backend_tolerances_widen_only_the_relative_bound() {
        // 2.4e-6 relative, three units of the last printed digit.
        let (a, b) = ("| x | 1234.567 |", "| x | 1234.570 |");
        assert!(!compare_markdown(a, b, &Tolerances::default()).passed());
        assert!(compare_markdown(a, b, &Tolerances::cross_backend()).passed());
        // 2.4e-5: outside both.
        let c = "| x | 1234.597 |";
        assert!(!compare_markdown(a, c, &Tolerances::cross_backend()).passed());
        // A gate is text: a flip fails whatever the tolerances.
        let c = compare_markdown("gate: PASS", "gate: FAIL", &Tolerances::cross_backend());
        assert_eq!(c.text_diffs.len(), 1);
    }

    #[test]
    fn the_provenance_line_is_reported_not_compared() {
        let heos =
            "Real-fluid properties: HEOS (openflume-heos, CoolProp a3c74302 port) for Nitrogen.";
        let tab = "Real-fluid properties: tabular backend (bicubic in P, h) over HEOS (openflume-heos, CoolProp a3c74302 port) for Nitrogen.";
        let doc = |p: &str| format!("Generated by x.\n{p}\n\n| x | 1.234 |\n");
        // Committed before the line existed.
        let c = compare_markdown(
            "Generated by x.\n\n| x | 1.234 |\n",
            &doc(tab),
            &Tolerances::default(),
        );
        assert!(c.passed(), "{}", c.summary());
        assert!(
            c.summary()
                .contains("committed unrecorded, regenerated tabular")
        );
        // Across backends: numbers still held to the tolerance.
        let c = compare_markdown(&doc(heos), &doc(tab), &Tolerances::default());
        assert!(c.passed(), "{}", c.summary());
        let moved = doc(tab).replace("1.234", "1.300");
        assert!(!compare_markdown(&doc(heos), &moved, &Tolerances::default()).passed());
        // Same backend, different wording: a text difference.
        let c = compare_markdown(
            &doc(heos),
            &doc(&heos.replace("Nitrogen", "Methane")),
            &Tolerances::default(),
        );
        assert_eq!(c.text_diffs.len(), 1);
    }

    #[test]
    fn labels_with_digits_are_not_numbers() {
        let (s, n) = tokenize("Table 6, N2 at 3D, x = −1.5e+3 K");
        assert_eq!(
            n.iter().map(|x| x.value).collect::<Vec<_>>(),
            [6.0, -1500.0]
        );
        assert!(s.contains("N2") && s.contains("3D"));
    }
}
