//! Immutable fluid definitions (CoolProp `CoolPropFluid`, parsed from the
//! embedded fluid library as `JSONFluidLibrary::add_one` does) and the fluid
//! catalogue.

use crate::ancillary::{MeltingLine, SaturationAncillary, SurfaceTension};
use crate::data::{self, Node};
use crate::error::{HeosError, Result};
use crate::helmholtz::{IdealHelmholtz, ResidualHelmholtz};
use crate::numerics::HUGE;
use crate::superancillary::SuperAncillary;
use crate::transport::TransportData;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

/// A thermodynamic state point stored with a fluid (critical point, triple
/// point, reducing state, …); molar units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SimpleState {
    /// Temperature \[K\].
    pub t: f64,
    /// Pressure \[Pa\].
    pub p: f64,
    /// Molar density [mol/m³].
    pub rhomolar: f64,
    /// Molar enthalpy [J/mol].
    pub hmolar: f64,
    /// Molar entropy [J/mol/K].
    pub smolar: f64,
}

impl Default for SimpleState {
    fn default() -> Self {
        SimpleState {
            t: HUGE,
            p: HUGE,
            rhomolar: HUGE,
            hmolar: HUGE,
            smolar: HUGE,
        }
    }
}

fn parse_state(n: Node<'_>) -> Result<SimpleState> {
    Ok(SimpleState {
        t: n.f64("T")?,
        p: n.f64("p")?,
        rhomolar: n.f64("rhomolar")?,
        hmolar: n.f64_or("hmolar", HUGE),
        smolar: n.f64_or("smolar", HUGE),
    })
}

#[derive(Debug)]
pub(crate) struct Eos {
    pub r_u: f64,
    pub molar_mass: f64,
    pub acentric: f64,
    pub pseudo_pure: bool,
    pub tmin: f64,
    pub tmax: f64,
    pub pmax: f64,
    pub ttriple: f64,
    pub ptriple: f64,
    pub reduce: SimpleState,
    pub sat_min_liquid: SimpleState,
    pub sat_min_vapor: SimpleState,
    pub hs_anchor: SimpleState,
    pub max_sat_t: SimpleState,
    pub max_sat_p: SimpleState,
    pub alphar: ResidualHelmholtz,
    pub alpha0: IdealHelmholtz,
}

#[derive(Debug, Default)]
pub(crate) struct Ancillaries {
    pub p_l: SaturationAncillary,
    pub p_v: SaturationAncillary,
    pub rho_l: SaturationAncillary,
    pub rho_v: SaturationAncillary,
    pub h_l: SaturationAncillary,
    pub h_lv: SaturationAncillary,
    pub s_l: SaturationAncillary,
    pub s_lv: SaturationAncillary,
    pub melting_line: Option<MeltingLine>,
    pub surface_tension: Option<SurfaceTension>,
}

/// One pure or pseudo-pure fluid: equation of state, ancillaries,
/// superancillaries and transport models.  Immutable and shared between
/// states through `Arc`; `Send + Sync`.
#[derive(Debug)]
pub struct Fluid {
    pub(crate) name: String,
    pub(crate) cas: String,
    pub(crate) aliases: Vec<String>,
    pub(crate) eos: Eos,
    pub(crate) crit: SimpleState,
    pub(crate) triple_liquid: SimpleState,
    pub(crate) triple_vapor: SimpleState,
    pub(crate) anc: Ancillaries,
    pub(crate) transport: TransportData,
    pub(crate) superanc: Option<SuperAncillary>,
}

impl Fluid {
    fn parse(doc: Node<'_>) -> Result<Fluid> {
        let info = doc.at("INFO")?;
        let name = info.str("NAME")?.to_owned();
        let cas = info.str("CAS")?.to_owned();
        let aliases = info.strings("ALIASES")?;
        let states = doc.at("STATES")?;
        let crit = parse_state(states.at("critical")?)?;
        let triple = |key: &str| -> Result<SimpleState> {
            let s = states.at(key)?;
            if s.is_empty_object() {
                Ok(SimpleState {
                    t: -1.0,
                    p: -1.0,
                    rhomolar: -1.0,
                    hmolar: HUGE,
                    smolar: HUGE,
                })
            } else {
                parse_state(s)
            }
        };
        let triple_liquid = triple("triple_liquid")?;
        let triple_vapor = triple("triple_vapor")?;

        let e = doc
            .at("EOS")?
            .items()
            .into_iter()
            .next()
            .ok_or_else(|| HeosError::Data("no EOS".into()))?;
        let est = e.at("STATES")?;
        let reduce = parse_state(est.at("reducing")?)?;
        let sat_min_liquid = parse_state(est.at("sat_min_liquid")?)?;
        let sat_min_vapor = parse_state(est.at("sat_min_vapor")?)?;
        let hs_anchor = match est.get("hs_anchor") {
            Some(s) => parse_state(s)?,
            None => SimpleState::default(),
        };
        let max_sat_p = match est.get("pressure_max_sat") {
            Some(s) => parse_state(s)?,
            None => SimpleState::default(),
        };
        let max_sat_t = match est.get("temperature_max_sat") {
            Some(s) => parse_state(s)?,
            None => SimpleState::default(),
        };
        let prefactor = e.f64_or("alpha0_prefactor", 1.0);
        let eos = Eos {
            r_u: e.f64("gas_constant")?,
            molar_mass: e.f64("molar_mass")?,
            acentric: e.f64("acentric")?,
            pseudo_pure: e.bool("pseudo_pure")?,
            tmin: sat_min_liquid.t,
            tmax: e.f64("T_max")?,
            pmax: e.f64("p_max")?,
            ttriple: sat_min_liquid.t,
            ptriple: sat_min_liquid.p,
            reduce,
            sat_min_liquid,
            sat_min_vapor,
            hs_anchor,
            max_sat_t,
            max_sat_p,
            alphar: ResidualHelmholtz::parse(e.at("alphar")?)?,
            alpha0: IdealHelmholtz::parse(e.at("alpha0")?, prefactor)?,
        };
        let superanc = match e.get("SUPERANCILLARY") {
            Some(s) => Some(SuperAncillary::parse(s)?),
            None => None,
        };

        let a = doc.at("ANCILLARIES")?;
        let mut anc = Ancillaries {
            rho_l: SaturationAncillary::parse(a.at("rhoL")?)?,
            rho_v: SaturationAncillary::parse(a.at("rhoV")?)?,
            ..Default::default()
        };
        if a.has("pL") && a.has("pV") {
            anc.p_l = SaturationAncillary::parse(a.at("pL")?)?;
            anc.p_v = SaturationAncillary::parse(a.at("pV")?)?;
        } else if a.has("pS") {
            anc.p_l = SaturationAncillary::parse(a.at("pS")?)?;
            anc.p_v = anc.p_l.clone();
        } else {
            return Err(HeosError::Data(
                "Pressure ancillary curves are missing or invalid".into(),
            ));
        }
        for (key, slot) in [
            ("hL", &mut anc.h_l),
            ("hLV", &mut anc.h_lv),
            ("sL", &mut anc.s_l),
            ("sLV", &mut anc.s_lv),
        ] {
            if let Some(n) = a.get(key) {
                *slot = SaturationAncillary::parse(n)?;
            }
        }
        if let Some(n) = a.get("surface_tension") {
            anc.surface_tension = Some(SurfaceTension::parse(n)?);
        }
        if let Some(n) = a.get("melting_line") {
            anc.melting_line = Some(MeltingLine::parse(n)?);
        }
        let transport = TransportData::for_fluid(&name, doc.get("TRANSPORT"), &eos)?;
        Ok(Fluid {
            name,
            cas,
            aliases,
            eos,
            crit,
            triple_liquid,
            triple_vapor,
            anc,
            transport,
            superanc,
        })
    }

    /// Look up a fluid by canonical name or alias.
    ///
    /// Policy (identical to OpenFLUME's `canonicalizeFluidName`): leading and
    /// trailing whitespace is trimmed; an exact match on a canonical name or
    /// a registered alias wins, then a case-insensitive match, but only when
    /// the key is unambiguous across the whole catalogue.
    pub fn by_name(name: &str) -> Result<Arc<Fluid>> {
        let idx = canonical_index(name).ok_or_else(|| HeosError::UnknownFluid(name.to_owned()))?;
        Fluid::by_index(idx)
    }

    pub(crate) fn by_index(idx: usize) -> Result<Arc<Fluid>> {
        let slots = slots();
        let slot = &slots[idx];
        slot.get_or_init(|| {
            let doc = data::fluid_doc(idx);
            Fluid::parse(doc.root()).map(Arc::new)
        })
        .clone()
    }

    /// Canonical CoolProp name.
    pub fn name(&self) -> &str {
        &self.name
    }
    /// CAS registry number (or a pseudo-pure identifier such as "R404A.PPF").
    pub fn cas(&self) -> &str {
        &self.cas
    }
    /// Registered aliases (the canonical name is not repeated).
    pub fn aliases(&self) -> &[String] {
        &self.aliases
    }
    /// True for pure fluids, false for pseudo-pure mixtures (Air, R404A, …).
    pub fn is_pure(&self) -> bool {
        !self.eos.pseudo_pure
    }
    /// The superancillary equations, when the saturation solvers use them:
    /// pure fluids only (CoolProp's default; pseudo-pure mixtures go through
    /// the saturation solvers of `vle`).
    pub(crate) fn superancillary(&self) -> Option<&SuperAncillary> {
        if self.is_pure() {
            self.superanc.as_ref()
        } else {
            None
        }
    }
    /// Molar mass [kg/mol].
    pub fn molar_mass(&self) -> f64 {
        self.eos.molar_mass
    }
    /// Molar gas constant used by this EOS [J/mol/K].
    pub fn gas_constant(&self) -> f64 {
        self.eos.r_u
    }
    /// Acentric factor [-].
    pub fn acentric_factor(&self) -> f64 {
        self.eos.acentric
    }
    /// Critical temperature \[K\] (numerical critical point of the
    /// superancillary for pure fluids, as CoolProp reports it).
    pub fn t_critical(&self) -> f64 {
        match &self.superanc {
            Some(sa) if self.is_pure() => sa.tcrit_num,
            _ => self.crit.t,
        }
    }
    /// Critical pressure \[Pa\].
    pub fn p_critical(&self) -> f64 {
        match &self.superanc {
            Some(sa) if self.is_pure() => sa.pmax,
            _ => self.crit.p,
        }
    }
    /// Critical molar density [mol/m³].
    pub fn rhomolar_critical(&self) -> f64 {
        match &self.superanc {
            Some(sa) if self.is_pure() => sa.rhocrit_num,
            _ => self.crit.rhomolar,
        }
    }
    /// Critical mass density [kg/m³].
    pub fn rhomass_critical(&self) -> f64 {
        self.rhomolar_critical() * self.eos.molar_mass
    }
    /// Reducing temperature of the EOS \[K\].
    pub fn t_reducing(&self) -> f64 {
        self.eos.reduce.t
    }
    /// Reducing molar density of the EOS [mol/m³].
    pub fn rhomolar_reducing(&self) -> f64 {
        self.eos.reduce.rhomolar
    }
    /// Minimum temperature of the EOS \[K\].
    pub fn t_min(&self) -> f64 {
        self.eos.tmin
    }
    /// Maximum temperature of the EOS \[K\].
    pub fn t_max(&self) -> f64 {
        self.eos.tmax
    }
    /// Maximum pressure of the EOS \[Pa\].
    pub fn p_max(&self) -> f64 {
        self.eos.pmax
    }
    /// Triple-point temperature \[K\] (CoolProp: minimum saturation
    /// temperature of the EOS).
    pub fn t_triple(&self) -> f64 {
        self.eos.ttriple
    }
    /// Triple-point pressure \[Pa\].
    pub fn p_triple(&self) -> f64 {
        self.eos.ptriple
    }
    /// Maximum saturation pressure \[Pa\] (critical pressure for pure fluids).
    pub fn p_max_sat(&self) -> f64 {
        if self.eos.pseudo_pure {
            self.eos.max_sat_p.p
        } else {
            self.p_critical()
        }
    }
    /// Maximum saturation temperature \[K\].
    pub fn t_max_sat(&self) -> f64 {
        if self.eos.pseudo_pure {
            let t = self.eos.max_sat_t.t;
            if crate::numerics::valid(t) {
                t
            } else {
                self.t_critical()
            }
        } else {
            self.t_critical()
        }
    }
    /// The melting line, if the fluid has one.
    pub fn melting_line(&self) -> Option<&MeltingLine> {
        self.anc.melting_line.as_ref()
    }
    /// Whether a viscosity model is available.
    pub fn has_viscosity_model(&self) -> bool {
        self.transport.viscosity_model_provided
    }
    /// Whether a thermal-conductivity model is available.
    pub fn has_conductivity_model(&self) -> bool {
        self.transport.conductivity_model_provided
    }
    /// Kind of viscosity model ("ECS", "rhosr-CS", "Chung", "hardcoded",
    /// "dilute+residual", or "none"), for diagnostics.
    pub fn viscosity_model(&self) -> &'static str {
        self.transport.viscosity_kind()
    }
    /// Kind of thermal-conductivity model ("ECS", "hardcoded",
    /// "dilute+residual+critical", or "none"), for diagnostics.
    pub fn conductivity_model(&self) -> &'static str {
        self.transport.conductivity_kind()
    }
    /// Whether a surface-tension correlation is available.
    pub fn has_surface_tension_model(&self) -> bool {
        self.anc.surface_tension.is_some()
    }
    /// Saturated-liquid surface tension at temperature `t` [N/m].
    pub fn surface_tension_at(&self, t: f64) -> Result<f64> {
        match &self.anc.surface_tension {
            Some(s) => s.evaluate(t),
            None => Err(HeosError::NoModel(
                "surface tension curve not provided".into(),
            )),
        }
    }
}

// ---------------------------------------------------------------------------
// Catalogue
// ---------------------------------------------------------------------------

/// Transport-model availability flag in the catalogue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportFlag {
    /// A model exists.
    Yes,
    /// No model.
    No,
}

/// One catalogue entry (the Rust counterpart of OpenFLUME's generated
/// `FLUID_CATALOGUE`).
#[derive(Debug, Clone)]
pub struct CatalogueEntry {
    /// Canonical CoolProp name.
    pub name: String,
    /// CAS number, or a pseudo-pure identifier such as "R404A.PPF".
    pub cas: String,
    /// True for pure fluids, false for pseudo-pure mixtures.
    pub pure: bool,
    /// Registered aliases (canonical name not repeated).
    pub aliases: Vec<String>,
    /// Viscosity model availability.
    pub viscosity: TransportFlag,
    /// Thermal-conductivity model availability.
    pub conductivity: TransportFlag,
}

fn slots() -> &'static Vec<OnceLock<Result<Arc<Fluid>>>> {
    static SLOTS: OnceLock<Vec<OnceLock<Result<Arc<Fluid>>>>> = OnceLock::new();
    SLOTS.get_or_init(|| (0..data::fluid_count()).map(|_| OnceLock::new()).collect())
}

/// The catalogue of every embedded fluid, sorted by canonical name
/// (code-point order).
pub fn catalogue() -> &'static [CatalogueEntry] {
    static CAT: OnceLock<Vec<CatalogueEntry>> = OnceLock::new();
    CAT.get_or_init(|| {
        (0..data::fluid_count())
            .map(|i| {
                let doc = data::fluid_doc(i);
                let root = doc.root();
                let info = root.at("INFO").expect("INFO");
                let pure = !root
                    .at("EOS")
                    .ok()
                    .and_then(|e| e.items().into_iter().next())
                    .and_then(|e| e.bool("pseudo_pure").ok())
                    .unwrap_or(false);
                let name = info.str("NAME").expect("NAME");
                let tr = root.get("TRANSPORT");
                let flag = |k: &str| {
                    let model = match tr {
                        Some(t) => t.has(k),
                        None => TransportData::is_supplemented(name),
                    };
                    if model {
                        TransportFlag::Yes
                    } else {
                        TransportFlag::No
                    }
                };
                CatalogueEntry {
                    name: name.to_owned(),
                    cas: info.str("CAS").expect("CAS").to_owned(),
                    pure,
                    aliases: info.strings("ALIASES").unwrap_or_default(),
                    viscosity: flag("viscosity"),
                    conductivity: flag("conductivity"),
                }
            })
            .collect()
    })
}

struct NameIndex {
    exact: HashMap<String, usize>,
    lower: HashMap<String, usize>,
}

fn name_index() -> &'static NameIndex {
    static IDX: OnceLock<NameIndex> = OnceLock::new();
    IDX.get_or_init(|| {
        let mut exact: HashMap<String, usize> = HashMap::new();
        let mut ambiguous = std::collections::HashSet::new();
        for (i, e) in catalogue().iter().enumerate() {
            for key in std::iter::once(&e.name).chain(e.aliases.iter()) {
                if ambiguous.contains(key) {
                    continue;
                }
                match exact.get(key) {
                    None => {
                        exact.insert(key.clone(), i);
                    }
                    Some(&j) if j != i => {
                        exact.remove(key);
                        ambiguous.insert(key.clone());
                    }
                    _ => {}
                }
            }
        }
        // Lower-cased index over the exact index, iterated in catalogue
        // order so collisions resolve deterministically (dropped).
        let mut entries: Vec<(&String, &usize)> = exact.iter().collect();
        entries.sort_by(|a, b| a.1.cmp(b.1).then(a.0.cmp(b.0)));
        let mut lower: HashMap<String, usize> = HashMap::new();
        let mut amb_lower = std::collections::HashSet::new();
        for (k, &i) in entries {
            let l = k.to_lowercase();
            if amb_lower.contains(&l) {
                continue;
            }
            match lower.get(&l) {
                None => {
                    lower.insert(l, i);
                }
                Some(&j) if j != i => {
                    lower.remove(&l);
                    amb_lower.insert(l);
                }
                _ => {}
            }
        }
        NameIndex { exact, lower }
    })
}

/// Resolve a user-supplied name to its canonical catalogue name.
#[must_use]
pub fn canonical_name(input: &str) -> Option<&'static str> {
    canonical_index(input).map(|i| catalogue()[i].name.as_str())
}

fn canonical_index(input: &str) -> Option<usize> {
    let name = input.trim();
    if name.is_empty() {
        return None;
    }
    let idx = name_index();
    if let Some(&i) = idx.exact.get(name) {
        return Some(i);
    }
    idx.lower.get(&name.to_lowercase()).copied()
}
