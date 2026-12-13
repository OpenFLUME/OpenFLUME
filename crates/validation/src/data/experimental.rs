//! Experimental tables behind the choked-flow, cavitating-venturi and tank
//! self-pressurization validations (port of
//! `scripts/build-experimental-data.ts` → `generated/experimentalData.ts`).
//!
//! The parser transcribes; it does not filter.  Every data row is kept with
//! its values as printed (numbers, or [`Cell::Null`] for blank cells) and its
//! digitizer flags, and every `# ` header line is kept verbatim as the
//! provenance record.  Quality control (which rows are usable) lives in the
//! consuming modules (`choked_flow`, `cavitation_hord`,
//! `tank_self_pressurization`) where it is reviewable and tested.

use std::sync::OnceLock;

use super::{digitized, js_number, js_trim, source_hash};
use crate::error::{Error, Result};
use openflume_core::js_compat::js_number_to_string;

pub const EXPERIMENTAL_DATASET_VERSION: &str = "openflume-experimental-data@1.0.0";

/// One CSV cell: a number, a string (digitizer flags, subtable letters), or
/// blank.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Num(f64),
    Str(String),
    Null,
}

impl Cell {
    /// The number, when the cell is numeric and finite (`typeof c === "number"`
    /// plus the `Number.isFinite` the consumers apply).
    pub fn num(&self) -> Option<f64> {
        match self {
            Cell::Num(v) if v.is_finite() => Some(*v),
            _ => None,
        }
    }

    /// `Number(cell)`: blank reads 0, strings as JS parses them.
    pub fn js_number(&self) -> f64 {
        match self {
            Cell::Num(v) => *v,
            Cell::Str(s) => js_number(s),
            Cell::Null => 0.0,
        }
    }

    /// `String(cell)`: numbers print as JS prints them, blank is `"null"`.
    pub fn js_string(&self) -> String {
        match self {
            Cell::Num(v) => js_number_to_string(*v),
            Cell::Str(s) => s.clone(),
            Cell::Null => "null".to_string(),
        }
    }

    /// `String(cell ?? "")`: blank is the empty string.
    pub fn js_string_or_empty(&self) -> String {
        match self {
            Cell::Null => String::new(),
            other => other.js_string(),
        }
    }
}

/// A transcribed CSV (`ExperimentalTable`).
#[derive(Debug, Clone, PartialEq)]
pub struct ExperimentalTable {
    /// CSV path relative to `validation/data/digitized`.
    pub file: &'static str,
    /// The CSV's `#` header lines, verbatim (comment marker and one optional
    /// following whitespace character removed).
    pub provenance: Vec<String>,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
}

impl ExperimentalTable {
    /// Index of a column; the TypeScript `col` helpers throw on a miss.
    pub fn column_index(&self, name: &str) -> Result<usize> {
        self.columns
            .iter()
            .position(|c| c == name)
            .ok_or_else(|| Error::Invalid(format!("{}: no column {name}", self.file)))
    }

    /// The cell of `row` in column `name`.
    pub fn cell<'a>(&self, row: &'a [Cell], name: &str) -> Result<&'a Cell> {
        let i = self.column_index(name)?;
        row.get(i).ok_or_else(|| {
            Error::Invalid(format!("{}: row too short for column {name}", self.file))
        })
    }
}

struct Source {
    name: &'static str,
    file: &'static str,
    text: &'static str,
}

/// Exported constant name → CSV (declaration order = table order).
const SOURCES: [Source; 9] = [
    Source {
        name: "SIMONEAU1975_N2_ORIFICE",
        file: "choked_flow_cavitation/simoneau1975_tmx71760_n2_orifice.csv",
        text: digitized!("choked_flow_cavitation/simoneau1975_tmx71760_n2_orifice.csv"),
    },
    Source {
        name: "SIMONEAU1979_N2_7DEG_CONICAL",
        file: "choked_flow_cavitation/simoneau1979_tp1484_n2_7deg_conical.csv",
        text: digitized!("choked_flow_cavitation/simoneau1979_tp1484_n2_7deg_conical.csv"),
    },
    Source {
        name: "SIMONEAU1979_N2_3P5DEG_CONICAL",
        file: "choked_flow_cavitation/simoneau1979_tp1484_n2_3p5deg_conical.csv",
        text: digitized!("choked_flow_cavitation/simoneau1979_tp1484_n2_3p5deg_conical.csv"),
    },
    Source {
        name: "SIMONEAU1979_N2_ELLIPTICAL",
        file: "choked_flow_cavitation/simoneau1979_tp1484_n2_elliptical.csv",
        text: digitized!("choked_flow_cavitation/simoneau1979_tp1484_n2_elliptical.csv"),
    },
    Source {
        name: "SIMONEAU1979_N2_2D",
        file: "choked_flow_cavitation/simoneau1979_tp1484_n2_2d.csv",
        text: digitized!("choked_flow_cavitation/simoneau1979_tp1484_n2_2d.csv"),
    },
    Source {
        name: "SIMONEAU1979_CH4_ELLIPTICAL",
        file: "choked_flow_cavitation/simoneau1979_tp1484_ch4_elliptical.csv",
        text: digitized!("choked_flow_cavitation/simoneau1979_tp1484_ch4_elliptical.csv"),
    },
    Source {
        name: "SIMONEAU1979_H2_ELLIPTICAL",
        file: "choked_flow_cavitation/simoneau1979_tp1484_h2_elliptical.csv",
        text: digitized!("choked_flow_cavitation/simoneau1979_tp1484_h2_elliptical.csv"),
    },
    Source {
        name: "HORD1972_LH2_VENTURI",
        file: "choked_flow_cavitation/hord1972_cr2054_lh2_venturi_SI.csv",
        text: digitized!("choked_flow_cavitation/hord1972_cr2054_lh2_venturi_SI.csv"),
    },
    Source {
        name: "HASAN1991_PRESSURE_RISE",
        file: "tank_pressurization/hasan1991_tm103804_pressure_rise_rates.csv",
        text: digitized!("tank_pressurization/hasan1991_tm103804_pressure_rise_rates.csv"),
    },
];

/// Digitizer cell → [`Cell`]: blank → null; a decimal literal (digits and
/// dots, optional exponent, the generator's `/^[-+]?[\d.]+(e[-+]?\d+)?$/i`)
/// that JS reads as a finite number → number; anything else stays a string.
fn parse_cell(raw: &str) -> Cell {
    let t = js_trim(raw);
    if t.is_empty() {
        return Cell::Null;
    }
    if looks_numeric(t) {
        let n = js_number(t);
        if n.is_finite() {
            return Cell::Num(n);
        }
    }
    Cell::Str(t.to_string())
}

fn looks_numeric(t: &str) -> bool {
    let b = t.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
        i += 1;
    }
    let start = i;
    while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
        i += 1;
    }
    if i == start {
        return false;
    }
    if i == b.len() {
        return true;
    }
    if b[i] != b'e' && b[i] != b'E' {
        return false;
    }
    i += 1;
    if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
        i += 1;
    }
    let ds = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    i > ds && i == b.len()
}

fn parse_csv(src: &Source) -> Result<ExperimentalTable> {
    let fail = |msg: String| Error::Data(format!("build-experimental-data: {}: {msg}", src.file));
    let mut provenance = Vec::new();
    let mut body: Vec<&str> = Vec::new();
    for raw in src
        .text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
    {
        if let Some(rest) = raw.strip_prefix('#') {
            // `raw.replace(/^#\s?/, "")`: one optional whitespace character.
            let mut chars = rest.chars();
            let line = match chars.clone().next() {
                Some(c) if c.is_whitespace() => {
                    chars.next();
                    chars.as_str()
                }
                _ => rest,
            };
            provenance.push(line.to_string());
            continue;
        }
        if js_trim(raw).is_empty() {
            continue;
        }
        body.push(raw);
    }
    if body.len() < 2 {
        return Err(fail("no data rows".into()));
    }
    let columns: Vec<String> = body[0].split(',').map(|h| js_trim(h).to_string()).collect();
    let mut rows = Vec::with_capacity(body.len() - 1);
    for (k, line) in body[1..].iter().enumerate() {
        // The CSVs contain no quoted fields; a quote would mean a format change.
        if line.contains('"') {
            return Err(fail(format!("quoted field in row {}", k + 1)));
        }
        let cells: Vec<&str> = line.split(',').collect();
        if cells.len() != columns.len() {
            return Err(fail(format!(
                "row {} has {} cells, header has {}",
                k + 1,
                cells.len(),
                columns.len()
            )));
        }
        rows.push(cells.into_iter().map(parse_cell).collect());
    }
    Ok(ExperimentalTable {
        file: src.file,
        provenance,
        columns,
        rows,
    })
}

/// Parse every embedded table (declaration order).  Fails with the
/// generator's messages if an embedded CSV breaks its format.
pub fn parse_experimental_tables() -> Result<Vec<ExperimentalTable>> {
    SOURCES.iter().map(parse_csv).collect()
}

fn tables() -> &'static [ExperimentalTable] {
    static T: OnceLock<Vec<ExperimentalTable>> = OnceLock::new();
    T.get_or_init(|| {
        parse_experimental_tables().expect("embedded experimental CSVs are well-formed")
    })
}

/// The CSV paths (relative to `validation/data/digitized`), sorted: the
/// `EXPERIMENTAL_SOURCE_FILES` of the TypeScript module.
pub fn experimental_source_files() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = SOURCES.iter().map(|s| s.file).collect();
    v.sort_unstable();
    v
}

/// SHA-256 over the embedded source CSVs (`EXPERIMENTAL_SOURCE_HASH_SHA256`).
pub fn experimental_source_hash_sha256() -> String {
    let files: Vec<(&str, &str)> = SOURCES.iter().map(|s| (s.file, s.text)).collect();
    source_hash(&files)
}

/// Every table with the exported constant name it has in TypeScript.
pub fn experimental_tables() -> Vec<(&'static str, &'static ExperimentalTable)> {
    SOURCES
        .iter()
        .zip(tables())
        .map(|(s, t)| (s.name, t))
        .collect()
}

/// The embedded CSV text by relative path (tests compare it with the file on
/// disk).
pub fn experimental_source_text(file: &str) -> Option<&'static str> {
    SOURCES.iter().find(|s| s.file == file).map(|s| s.text)
}

macro_rules! accessor {
    ($fn_name:ident, $idx:expr, $doc:literal) => {
        #[doc = $doc]
        pub fn $fn_name() -> &'static ExperimentalTable {
            &tables()[$idx]
        }
    };
}

accessor!(
    simoneau1975_n2_orifice,
    0,
    "TM X-71760, Table I: nitrogen through a 0.318 cm sharp-edged orifice."
);
accessor!(simoneau1979_n2_7deg_conical, 1, "TP-1484 Table VI.");
accessor!(simoneau1979_n2_3p5deg_conical, 2, "TP-1484 Table VII.");
accessor!(simoneau1979_n2_elliptical, 3, "TP-1484 Table IX.");
accessor!(simoneau1979_n2_2d, 4, "TP-1484 Table VIII.");
accessor!(simoneau1979_ch4_elliptical, 5, "TP-1484 Table X.");
accessor!(
    simoneau1979_h2_elliptical,
    6,
    "TP-1484, hydrogen through the elliptical nozzle."
);
accessor!(
    hord1972_lh2_venturi,
    7,
    "CR-2054 Table A-1b: developed cavitation of LH2 in a venturi (SI)."
);
accessor!(
    hasan1991_pressure_rise,
    8,
    "TM-103804 Table 1: LH2 tank self-pressurization rates."
);
