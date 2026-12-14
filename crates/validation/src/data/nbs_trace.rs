//! The NBS-9264 wall-temperature trace data (port of
//! `scripts/build-nbs-trace-corpus.ts` → `generated/nbsTraceCorpusData.ts`).
//!
//! Reads the 11 digitized figure CSVs plus the run-metadata CSV and fails
//! loudly on any integrity violation, exactly as the generator did before
//! writing its module.  `NBS9264_FIGURE_FILES` is the allowlist of figure
//! CSVs admitted to the corpus: any other CSV in the directory — e.g.
//! `brennan1966_nbs9264_inlet_restriction_results.csv`, a scalar inlet-
//! restriction table whose header carries the KNOWN-WRONG station list
//! "~20, 60, 100, 140 ft" (audit finding; correct: 20/80/141/198 ft) — must
//! never silently enter the trace corpus.  The validator in
//! `nbs_trace_corpus` repeats this guard.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use super::{digitized, js_number, source_hash};
use crate::error::{Error, Result};

/// Corpus schema/semver version — bump when the curated structure changes.
pub const NBS9264_TRACE_DATASET_VERSION: &str = "nbs9264-trace-corpus@1.1.0";

const METADATA_FILE: &str = "nbs9264_runs_metadata.csv";

/// Rounded station positions (m) as printed in the CSVs (report-rounded
/// values of the exact 20/80/141/198 ft geometry).
const CANONICAL_STATION_SOURCE_M: [f64; 4] = [6.1, 24.4, 43.0, 60.4];

/// (file, embedded text) of the 11 figure CSVs, in corpus order.
const FIGURES: [(&str, &str); 11] = [
    (
        "nbs9264_fig02_lh2_5p1atm.csv",
        digitized!("chilldown/nbs9264_fig02_lh2_5p1atm.csv"),
    ),
    (
        "nbs9264_fig03_lh2_2p5atm.csv",
        digitized!("chilldown/nbs9264_fig03_lh2_2p5atm.csv"),
    ),
    (
        "nbs9264_fig04_lh2_4p2atm.csv",
        digitized!("chilldown/nbs9264_fig04_lh2_4p2atm.csv"),
    ),
    (
        "nbs9264_fig05_lh2_5p9atm.csv",
        digitized!("chilldown/nbs9264_fig05_lh2_5p9atm.csv"),
    ),
    (
        "nbs9264_fig06_lh2_7p6atm.csv",
        digitized!("chilldown/nbs9264_fig06_lh2_7p6atm.csv"),
    ),
    (
        "nbs9264_fig07_lh2_11p0atm.csv",
        digitized!("chilldown/nbs9264_fig07_lh2_11p0atm.csv"),
    ),
    (
        "nbs9264_fig10_ln2_2p5atm.csv",
        digitized!("chilldown/nbs9264_fig10_ln2_2p5atm.csv"),
    ),
    (
        "nbs9264_fig11_ln2_3p4atm.csv",
        digitized!("chilldown/nbs9264_fig11_ln2_3p4atm.csv"),
    ),
    (
        "nbs9264_fig12_ln2_5p9atm.csv",
        digitized!("chilldown/nbs9264_fig12_ln2_5p9atm.csv"),
    ),
    (
        "nbs9264_fig13_ln2_4p2atm.csv",
        digitized!("chilldown/nbs9264_fig13_ln2_4p2atm.csv"),
    ),
    (
        "nbs9264_fig14_ln2_5p9atm.csv",
        digitized!("chilldown/nbs9264_fig14_ln2_5p9atm.csv"),
    ),
];

const METADATA_TEXT: &str = digitized!("chilldown/nbs9264_runs_metadata.csv");

/// One station trace of one run, as parsed from the figure CSV.
#[derive(Debug, Clone, PartialEq)]
pub struct RawTraceStationData {
    /// Rounded station position (m) exactly as printed in the CSV
    /// (6.1/24.4/43.0/60.4).
    pub source_m: f64,
    pub times_s: Vec<f64>,
    pub wall_temps_k: Vec<f64>,
}

/// Cryogen of a trace run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RunFluid {
    #[serde(rename = "LH2")]
    Lh2,
    #[serde(rename = "LN2")]
    Ln2,
}

impl RunFluid {
    pub fn as_str(self) -> &'static str {
        match self {
            RunFluid::Lh2 => "LH2",
            RunFluid::Ln2 => "LN2",
        }
    }
}

/// Inlet liquid state of a trace run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LiquidState {
    Saturated,
    Subcooled,
}

impl LiquidState {
    pub fn as_str(self) -> &'static str {
        match self {
            LiquidState::Saturated => "saturated",
            LiquidState::Subcooled => "subcooled",
        }
    }
}

/// One physical experimental run (one NBS-9264 figure) = 4 station traces.
#[derive(Debug, Clone, PartialEq)]
pub struct RawTraceRunData {
    /// `nbs9264-figNN`.
    pub run_id: String,
    pub figure: String,
    pub pdf_page: u32,
    pub source_file: String,
    pub fluid: RunFluid,
    pub liquid_state: LiquidState,
    pub p_drive_atm: f64,
    pub p_drive_pa: f64,
    /// Inlet liquid temperature (K) from the run-metadata CSV (Tsat(P_drive)
    /// for saturated runs).
    pub t_inlet_k: f64,
    /// Max time_s in the figure (s), cross-checked against the metadata CSV.
    pub time_span_s: f64,
    /// Uniform resample step used by the digitizer (s).
    pub resample_dt_s: f64,
    /// Digitizer uncertainty: upper bound of marker-localization band.
    pub unc_temp_k: f64,
    pub unc_time_s: f64,
    /// Verbatim "Figure flags:" text from the CSV header (digitizer QC notes).
    pub figure_flags_text: String,
    /// Original-marker counts per station.
    pub markers_per_station: [u32; 4],
    pub stations: [RawTraceStationData; 4],
}

fn fail<T>(msg: String) -> Result<T> {
    Err(Error::Data(format!("build-nbs-trace-corpus: {msg}")))
}

/// Minimal pattern scanner for the header regexes of the generator.
struct Scan<'a> {
    s: &'a str,
    i: usize,
}

impl<'a> Scan<'a> {
    fn lit(&mut self, l: &str) -> bool {
        if self.s[self.i..].starts_with(l) {
            self.i += l.len();
            true
        } else {
            false
        }
    }
    /// `[\d.]+` (greedy).
    fn num_dots(&mut self) -> Option<&'a str> {
        let st = self.i;
        while self.i < self.s.len() && matches!(self.s.as_bytes()[self.i], b'0'..=b'9' | b'.') {
            self.i += 1;
        }
        (self.i > st).then(|| &self.s[st..self.i])
    }
    /// `\d+` (greedy).
    fn digits(&mut self) -> Option<&'a str> {
        let st = self.i;
        while self.i < self.s.len() && self.s.as_bytes()[self.i].is_ascii_digit() {
            self.i += 1;
        }
        (self.i > st).then(|| &self.s[st..self.i])
    }
}

/// Run `f` at every occurrence of `anchor` in `line` (an unanchored regex
/// search whose pattern starts with the literal `anchor`).
fn search<'a, T>(
    line: &'a str,
    anchor: &str,
    mut f: impl FnMut(&mut Scan<'a>) -> Option<T>,
) -> Option<T> {
    let mut from = 0;
    while let Some(off) = line[from..].find(anchor) {
        let at = from + off;
        let mut sc = Scan {
            s: line,
            i: at + anchor.len(),
        };
        if let Some(v) = f(&mut sc) {
            return Some(v);
        }
        from = at + 1;
        while !line.is_char_boundary(from) {
            from += 1;
        }
    }
    None
}

struct FigureCsv {
    file: &'static str,
    figure: String,
    pdf_page: u32,
    fluid: RunFluid,
    liquid_state: LiquidState,
    p_drive_atm: f64,
    p_drive_pa: f64,
    resample_dt_s: f64,
    unc_temp_k: f64,
    unc_time_s: f64,
    figure_flags_text: String,
    markers_per_station: [u32; 4],
    stations: [RawTraceStationData; 4],
}

fn parse_figure_csv(file: &'static str, text: &str) -> Result<FigureCsv> {
    let lines: Vec<&str> = text.split('\n').collect();
    let comments: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| l.starts_with('#'))
        .collect();
    let get = |prefix: &str| -> Result<&str> {
        comments
            .iter()
            .copied()
            .find(|l| l.starts_with(prefix))
            .map_or_else(
                || fail(format!("{file}: missing header line \"{prefix}\"")),
                Ok,
            )
    };

    let Some((figure, pdf_page)) = search(get("# SOURCE:")?, "Fig. ", |sc| {
        let f = sc.digits()?;
        sc.lit(", PDF page ").then_some(())?;
        let p = sc.digits()?;
        Some((f.to_string(), p.parse::<u32>().ok()?))
    }) else {
        return fail(format!("{file}: cannot parse SOURCE line"));
    };

    let Some((fluid, liquid_state, p_drive_atm, p_drive_pa)) =
        search(get("# RUN CONDITIONS:")?, "fluid=", |sc| {
            let fluid = if sc.lit("LH2") {
                RunFluid::Lh2
            } else if sc.lit("LN2") {
                RunFluid::Ln2
            } else {
                return None;
            };
            sc.lit("; state=").then_some(())?;
            let state = if sc.lit("saturated") {
                LiquidState::Saturated
            } else if sc.lit("subcooled") {
                LiquidState::Subcooled
            } else {
                return None;
            };
            sc.lit("; P_drive=").then_some(())?;
            let atm = sc.num_dots()?;
            sc.lit(" atm (").then_some(())?;
            let pa = sc.digits()?;
            sc.lit(" Pa)").then_some(())?;
            Some((fluid, state, js_number(atm), js_number(pa)))
        })
    else {
        return fail(format!("{file}: cannot parse RUN CONDITIONS line"));
    };

    let Some(resample_dt_s) = search(
        get("# DIGITIZATION METHOD:")?,
        "uniform resample dt=",
        |sc| {
            let dt = sc.num_dots()?;
            sc.lit(" s").then_some(())?;
            Some(js_number(dt))
        },
    ) else {
        return fail(format!(
            "{file}: cannot parse resample dt from DIGITIZATION METHOD"
        ));
    };

    let un_line = get("# UNCERTAINTY:")?;
    let Some((_, unc_temp_k, unc_time_s)) = search(un_line, "+/-", |sc| {
        let a = sc.num_dots()?;
        sc.lit("-").then_some(())?;
        let b = sc.num_dots()?;
        sc.lit(" K, +/-").then_some(())?;
        let t = sc.num_dots()?;
        sc.lit(" s").then_some(())?;
        Some((js_number(a), js_number(b), js_number(t)))
    }) else {
        return fail(format!("{file}: cannot parse UNCERTAINTY line"));
    };
    // Carry the CONSERVATIVE (upper) end of the marker-localization band.
    let flags_split: Vec<&str> = un_line.split("Figure flags:").collect();
    let figure_flags_text = if flags_split.len() > 1 {
        super::js_trim(flags_split[1]).to_string()
    } else {
        String::new()
    };

    let Some(markers_per_station) = search(get("# MARKERS DIGITIZED")?, "{1: ", |sc| {
        let a = sc.digits()?;
        sc.lit(", 2: ").then_some(())?;
        let b = sc.digits()?;
        sc.lit(", 3: ").then_some(())?;
        let c = sc.digits()?;
        sc.lit(", 4: ").then_some(())?;
        let d = sc.digits()?;
        sc.lit("}").then_some(())?;
        Some([a, b, c, d].map(|x| x.parse::<u32>().unwrap_or(0)))
    }) else {
        return fail(format!("{file}: cannot parse MARKERS DIGITIZED line"));
    };

    // ---- data rows ----
    let mut by_station: BTreeMap<usize, RawTraceStationData> = BTreeMap::new();
    let mut saw_column_header = false;
    for line in &lines {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with("time_s,") {
            saw_column_header = true;
            continue;
        }
        let parts: Vec<&str> = line.split(',').collect();
        if parts.len() != 3 {
            return fail(format!("{file}: malformed data row: \"{line}\""));
        }
        let (t, s, temp) = (
            js_number(parts[0]),
            js_number(parts[1]),
            js_number(parts[2]),
        );
        if !t.is_finite() || !s.is_finite() || !temp.is_finite() {
            return fail(format!("{file}: non-finite data row: \"{line}\""));
        }
        // Map the rounded CSV station position onto the canonical set.
        let Some(k) = CANONICAL_STATION_SOURCE_M
            .iter()
            .position(|c| (c - s).abs() < 0.05)
        else {
            return fail(format!(
                "{file}: station_m={} is not one of the canonical rounded NBS positions {} m \
                 (20/80/141/198 ft).  REFUSING to import — check for the known-bad \
                 \"~20/60/100/140 ft\" station list.",
                openflume_core::js_compat::js_number_to_string(s),
                CANONICAL_STATION_SOURCE_M
                    .iter()
                    .map(|v| openflume_core::js_compat::js_number_to_string(*v))
                    .collect::<Vec<_>>()
                    .join("/")
            ));
        };
        let st = by_station.entry(k).or_insert_with(|| RawTraceStationData {
            source_m: CANONICAL_STATION_SOURCE_M[k],
            times_s: Vec::new(),
            wall_temps_k: Vec::new(),
        });
        st.times_s.push(t);
        st.wall_temps_k.push(temp);
    }
    if !saw_column_header {
        return fail(format!(
            "{file}: missing \"time_s,station_m,T_wall_K\" column header"
        ));
    }
    let mut stations = Vec::with_capacity(4);
    for (k, m) in CANONICAL_STATION_SOURCE_M.iter().enumerate() {
        match by_station.remove(&k) {
            Some(st) => stations.push(st),
            None => return fail(format!("{file}: no rows for station at {m} m")),
        }
    }

    // ---- integrity ----
    for st in &stations {
        let n = st.times_s.len();
        if n < 4 {
            return fail(format!(
                "{file}: station {} m has only {n} samples",
                st.source_m
            ));
        }
        for i in 1..n {
            if !(st.times_s[i] > st.times_s[i - 1]) {
                return fail(format!(
                    "{file}: station {} m times not strictly ascending at index {i}",
                    st.source_m
                ));
            }
        }
        for i in 0..n {
            let t_wall = st.wall_temps_k[i];
            // Loose sanity band only — NOT a physical-validity assertion.
            if !(t_wall > 1.0 && t_wall < 400.0) {
                return fail(format!(
                    "{file}: station {} m T={t_wall} K outside [1,400] sanity band",
                    st.source_m
                ));
            }
            let t = st.times_s[i];
            if !(0.0..=1000.0).contains(&t) {
                return fail(format!(
                    "{file}: station {} m t={t} s outside [0,1000] sanity band",
                    st.source_m
                ));
            }
        }
    }
    // NOTE: marker counts are carried as provenance only (hand-clicked marker
    // counts; no ordering against the sample count is enforced).

    let stations: [RawTraceStationData; 4] = stations
        .try_into()
        .map_err(|_| Error::Data("build-nbs-trace-corpus: station count".into()))?;
    Ok(FigureCsv {
        file,
        figure,
        pdf_page,
        fluid,
        liquid_state,
        p_drive_atm,
        p_drive_pa,
        resample_dt_s,
        unc_temp_k,
        unc_time_s,
        figure_flags_text,
        markers_per_station,
        stations,
    })
}

struct MetadataRow {
    fluid: String,
    liquid_state: String,
    p_drive_atm: f64,
    p_drive_pa: f64,
    t_inlet_k: f64,
    time_span_s: f64,
    pdf_page: f64,
}

fn parse_metadata() -> Result<BTreeMap<String, MetadataRow>> {
    let mut rows = BTreeMap::new();
    for line in METADATA_TEXT.split('\n') {
        if line.is_empty() || line.starts_with('#') || line.starts_with("figure,") {
            continue;
        }
        let c: Vec<&str> = line.split(',').collect();
        if c.len() != 12 {
            return fail(format!("{METADATA_FILE}: malformed row: \"{line}\""));
        }
        rows.insert(
            c[0].to_string(),
            MetadataRow {
                fluid: c[1].to_string(),
                liquid_state: c[2].to_string(),
                p_drive_atm: js_number(c[3]),
                p_drive_pa: js_number(c[4]),
                t_inlet_k: js_number(c[5]),
                time_span_s: js_number(c[10]),
                pdf_page: js_number(c[11]),
            },
        );
    }
    Ok(rows)
}

/// Parse and cross-check the whole corpus (the generator's `main`).
pub fn parse_nbs_trace_run_data() -> Result<Vec<RawTraceRunData>> {
    let metadata = parse_metadata()?;
    let figures: Vec<FigureCsv> = FIGURES
        .iter()
        .map(|(f, t)| parse_figure_csv(f, t))
        .collect::<Result<_>>()?;

    // Cross-check each figure CSV against the run-metadata CSV.
    let mut out = Vec::with_capacity(figures.len());
    for fig in figures {
        let Some(meta) = metadata.get(&fig.figure) else {
            return fail(format!("fig {}: no row in {METADATA_FILE}", fig.figure));
        };
        if meta.fluid != fig.fluid.as_str() {
            return fail(format!("fig {}: fluid mismatch vs metadata", fig.figure));
        }
        if meta.liquid_state != fig.liquid_state.as_str() {
            return fail(format!(
                "fig {}: liquid_state mismatch vs metadata",
                fig.figure
            ));
        }
        if (meta.p_drive_atm - fig.p_drive_atm).abs() > 1e-9 {
            return fail(format!(
                "fig {}: P_drive_atm mismatch vs metadata",
                fig.figure
            ));
        }
        if (meta.p_drive_pa - fig.p_drive_pa).abs() > 2.0 {
            return fail(format!(
                "fig {}: P_drive_Pa mismatch vs metadata",
                fig.figure
            ));
        }
        if meta.pdf_page != f64::from(fig.pdf_page) {
            return fail(format!("fig {}: pdf_page mismatch vs metadata", fig.figure));
        }
        let max_t = fig
            .stations
            .iter()
            .map(|s| s.times_s[s.times_s.len() - 1])
            .fold(f64::NEG_INFINITY, f64::max);
        if (meta.time_span_s - max_t).abs() > 0.01 {
            return fail(format!(
                "fig {}: metadata time_span_s={} vs data max {}",
                fig.figure,
                openflume_core::js_compat::js_number_to_string(meta.time_span_s),
                openflume_core::js_compat::js_number_to_string(max_t)
            ));
        }
        out.push(RawTraceRunData {
            run_id: format!("nbs9264-fig{:0>2}", fig.figure),
            figure: format!("Fig. {}", fig.figure),
            pdf_page: fig.pdf_page,
            source_file: fig.file.to_string(),
            fluid: fig.fluid,
            liquid_state: fig.liquid_state,
            p_drive_atm: fig.p_drive_atm,
            p_drive_pa: fig.p_drive_pa,
            t_inlet_k: meta.t_inlet_k,
            time_span_s: meta.time_span_s,
            resample_dt_s: fig.resample_dt_s,
            unc_temp_k: fig.unc_temp_k,
            unc_time_s: fig.unc_time_s,
            figure_flags_text: fig.figure_flags_text,
            markers_per_station: fig.markers_per_station,
            stations: fig.stations,
        });
    }
    Ok(out)
}

/// The embedded, parsed run data (`NBS9264_TRACE_RUN_DATA`).
pub fn nbs9264_trace_run_data() -> &'static [RawTraceRunData] {
    static D: OnceLock<Vec<RawTraceRunData>> = OnceLock::new();
    D.get_or_init(|| parse_nbs_trace_run_data().expect("embedded NBS-9264 CSVs are well-formed"))
}

/// The 11 figure CSV names plus the metadata CSV, sorted
/// (`NBS9264_SOURCE_FILES`).
pub fn nbs9264_source_files() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = FIGURES.iter().map(|(f, _)| *f).collect();
    v.push(METADATA_FILE);
    v.sort_unstable();
    v
}

/// SHA-256 over the embedded source CSVs (`NBS9264_SOURCE_HASH_SHA256`).
pub fn nbs9264_source_hash_sha256() -> String {
    let mut files: Vec<(&str, &str)> = FIGURES.to_vec();
    files.push((METADATA_FILE, METADATA_TEXT));
    source_hash(&files)
}

/// Total samples over every station trace (`NBS9264_TOTAL_SAMPLES`).
pub fn nbs9264_total_samples() -> usize {
    nbs9264_trace_run_data()
        .iter()
        .flat_map(|r| r.stations.iter())
        .map(|s| s.times_s.len())
        .sum()
}

/// The embedded text of a figure CSV or of the metadata CSV, by file name
/// (tests compare it with the file on disk).
pub fn nbs9264_source_text(file: &str) -> Option<&'static str> {
    if file == METADATA_FILE {
        return Some(METADATA_TEXT);
    }
    FIGURES.iter().find(|(f, _)| *f == file).map(|(_, t)| *t)
}
