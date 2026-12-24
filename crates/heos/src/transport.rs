//! Viscosity and thermal-conductivity models (CoolProp
//! `TransportRoutines.cpp` and the transport parts of
//! `HelmholtzEOSMixtureBackend.cpp` / `FluidLibrary.h`).

use crate::core::{Core, Param, Phase};
use crate::data::Node;
use crate::error::{HeosError, Result, value_err};
use crate::fluid::{Eos, Fluid};
use crate::math::DetMath;
use crate::numerics::{DBL_EPSILON, HUGE, colpiv_qr_solve2, pow_int, pow2, pow3, pow4, valid};
use std::f64::consts::PI;

#[derive(Debug, Clone, Default)]
pub(crate) enum ViscDilute {
    #[default]
    NotSet,
    CollisionIntegral {
        a: Vec<f64>,
        t: Vec<f64>,
        molar_mass: f64,
        c: f64,
    },
    CollisionIntegralPowersOfTstar {
        a: Vec<f64>,
        t: Vec<f64>,
        t_reducing: f64,
        c: f64,
    },
    KineticTheory,
    Ethane,
    Cyclohexane,
    Co2Laesecke,
    PowersOfT {
        a: Vec<f64>,
        t: Vec<f64>,
    },
    PowersOfTr {
        a: Vec<f64>,
        t: Vec<f64>,
        t_reducing: f64,
    },
}

#[derive(Debug, Clone, Default)]
pub(crate) enum ViscInitial {
    #[default]
    NotSet,
    RainwaterFriend {
        b: Vec<f64>,
        t: Vec<f64>,
    },
    Empirical {
        n: Vec<f64>,
        d: Vec<f64>,
        t: Vec<f64>,
        t_reducing: f64,
        rhomolar_reducing: f64,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct BatschinskiHildebrand {
    a: Vec<f64>,
    d1: Vec<f64>,
    d2: Vec<f64>,
    t1: Vec<f64>,
    t2: Vec<f64>,
    f: Vec<f64>,
    g: Vec<f64>,
    h: Vec<f64>,
    p: Vec<f64>,
    q: Vec<f64>,
    gamma: Vec<f64>,
    l: Vec<f64>,
    t_reduce: f64,
    rhomolar_reduce: f64,
}

#[derive(Debug, Clone)]
pub(crate) struct FrictionTheory {
    aa: Vec<f64>,
    aaa: Vec<f64>,
    aaaa: Vec<f64>,
    ar: Vec<f64>,
    arr: Vec<f64>,
    adrdr: Vec<f64>,
    arrr: Vec<f64>,
    ai: Vec<f64>,
    aii: Vec<f64>,
    na: f64,
    naa: f64,
    naaa: f64,
    nr: f64,
    nrr: f64,
    nrrr: f64,
    nii: f64,
    c1: f64,
    c2: f64,
    t_reduce: f64,
}

#[derive(Debug, Clone, Default)]
pub(crate) enum ViscHigher {
    #[default]
    NotSet,
    BatschinskiHildebrand(Box<BatschinskiHildebrand>),
    FrictionTheory(Box<FrictionTheory>),
    Hydrogen,
    Hexane,
    Heptane,
    Ethane,
    Benzene,
    Toluene,
    Co2Laesecke,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ViscHardcoded {
    Water,
    HeavyWater,
    Helium,
    R23,
    Methanol,
    MXylene,
    OXylene,
    PXylene,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum CondHardcoded {
    Water,
    HeavyWater,
    R23,
    Helium,
    Methane,
}

#[derive(Debug, Clone, Default)]
pub(crate) enum CondDilute {
    #[default]
    NotSet,
    RatioPolynomials {
        a: Vec<f64>,
        b: Vec<f64>,
        n: Vec<f64>,
        m: Vec<f64>,
        t_reducing: f64,
    },
    Eta0AndPoly {
        a: Vec<f64>,
        t: Vec<f64>,
    },
    Co2,
    Co2Huber,
    Ethane,
    None,
}

#[derive(Debug, Clone, Default)]
pub(crate) enum CondResidual {
    #[default]
    NotSet,
    Polynomial {
        b: Vec<f64>,
        t: Vec<f64>,
        d: Vec<f64>,
        t_reducing: f64,
        rhomass_reducing: f64,
    },
    PolynomialExponential {
        a: Vec<f64>,
        t: Vec<f64>,
        d: Vec<f64>,
        gamma: Vec<f64>,
        l: Vec<f64>,
    },
    Co2,
}

#[derive(Debug, Clone)]
pub(crate) struct OlchowySengers {
    k: f64,
    r0: f64,
    gamma: f64,
    nu: f64,
    big_gamma: f64,
    zeta0: f64,
    qd: f64,
    t_ref: f64,
}

impl Default for OlchowySengers {
    fn default() -> Self {
        OlchowySengers {
            k: 1.3806488e-23,
            r0: 1.03,
            gamma: 1.239,
            nu: 0.63,
            big_gamma: 0.0496,
            zeta0: 1.94e-10,
            qd: 2e9,
            t_ref: HUGE,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) enum CondCritical {
    #[default]
    NotSet,
    OlchowySengers,
    R123,
    Ammonia,
    None,
    Co2Scalabrin,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Ecs {
    reference_fluid: String,
    psi_a: Vec<f64>,
    psi_t: Vec<f64>,
    psi_rhomolar_reducing: f64,
    f_int_a: Vec<f64>,
    f_int_t: Vec<f64>,
    f_int_t_reducing: f64,
    /// The REFPROP treatment of the conformal state, see
    /// [`Core::ecs_conformal_state`]; `None` is CoolProp's.
    refprop: Option<RefpropEcs>,
}

/// NIST REFPROP 10's implementation of the published ECS model, which the
/// NISTIR 8209 coefficients were fitted with. The critical-ratio guess uses
/// the critical parameters of NISTIR 8209 Table 1, which can differ from the
/// critical point of the EOS; the exact shape factors are replaced by
/// θ = φ = 1 in the vapor-like region ([`Core::ecs_conformal_state`]); and
/// the critical enhancement of thermal conductivity is limited to the
/// background conductivity. Neither rule is stated in NISTIR 8209 or in the
/// REFPROP 8 transport documentation (Chichester and Huber, NISTIR 6650,
/// 2008, doi:10.6028/NIST.IR.6650). Bell and Laesecke (2016, Purdue
/// Refrigeration Conference paper 2287, §1.1) write that "the algorithm
/// required to obtain the conformal state is not adequately described in
/// the existing literature on corresponding states". Both rules reproduce
/// REFPROP 10 output in the NIST Chemistry WebBook (SRD 69) for nitrous
/// oxide, and `tests/n2o_transport.rs` checks the result against those
/// values.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RefpropEcs {
    /// Critical temperature [K].
    t_c: f64,
    /// Critical molar density [mol/m³].
    rhomolar_c: f64,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct RhoSr {
    c_liq: Vec<f64>,
    c_vap: Vec<f64>,
    c: f64,
    rhosr_critical: f64,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Chung {
    rhomolar_critical: f64,
    acentric: f64,
    t_critical: f64,
    molar_mass: f64,
    dipole_moment_d: f64,
}

/// Transport-property model data of one fluid (`TransportPropertyData`).
#[derive(Debug, Clone, Default)]
pub(crate) struct TransportData {
    visc_dilute: ViscDilute,
    visc_initial: ViscInitial,
    visc_higher: ViscHigher,
    visc_ecs: Option<Ecs>,
    visc_rhosr: Option<RhoSr>,
    visc_chung: Option<Chung>,
    visc_hardcoded: Option<ViscHardcoded>,
    cond_dilute: CondDilute,
    cond_residual: CondResidual,
    cond_critical: CondCritical,
    olchowy_sengers: OlchowySengers,
    cond_ecs: Option<Ecs>,
    cond_hardcoded: Option<CondHardcoded>,
    pub viscosity_model_provided: bool,
    pub conductivity_model_provided: bool,
    sigma_eta: f64,
    epsilon_over_k: f64,
}

fn data_err(m: String) -> HeosError {
    HeosError::Data(m)
}

impl TransportData {
    pub fn parse(tr: Option<Node<'_>>, eos: &Eos) -> Result<Self> {
        let mut td = TransportData {
            sigma_eta: HUGE,
            epsilon_over_k: HUGE,
            ..Default::default()
        };
        let Some(tr) = tr else {
            td.default_transport(eos);
            return Ok(td);
        };
        if let Some(v) = tr.get("viscosity") {
            td.parse_viscosity(v, eos)?;
            td.viscosity_model_provided = true;
        }
        if let Some(c) = tr.get("conductivity") {
            td.parse_conductivity(c)?;
            td.conductivity_model_provided = true;
        }
        Ok(td)
    }

    /// The transport models of `name`: CoolProp's `TRANSPORT` block when the
    /// fluid file has one, else a model this crate adds to the CoolProp data
    /// ([`Self::nitrous_oxide`]), else none.
    pub fn for_fluid(name: &str, tr: Option<Node<'_>>, eos: &Eos) -> Result<Self> {
        match tr {
            None if Self::is_supplemented(name) => Ok(Self::nitrous_oxide()),
            tr => Self::parse(tr, eos),
        }
    }

    /// True for the fluids whose transport models this crate adds to a
    /// CoolProp file without a `TRANSPORT` block.
    pub(crate) fn is_supplemented(name: &str) -> bool {
        name == "NitrousOxide"
    }

    /// Nitrous oxide viscosity and thermal conductivity: the extended
    /// corresponding-states model of REFPROP 10, M. L. Huber, "Models for
    /// the Viscosity, Thermal Conductivity, and Surface Tension of Selected
    /// Pure Fluids as Implemented in REFPROP v10.0", NISTIR 8209 (NIST,
    /// 2018), doi:10.6028/NIST.IR.8209, §6.11.2 and Appendix Tables 1–4.
    ///
    /// CoolProp's `NitrousOxide.json` has no `TRANSPORT` block, so these
    /// numbers are added here and `fluids.bin` stays CoolProp's file. The
    /// structure is CoolProp's ECS (`viscosity_ecs`, `conductivity_ecs`),
    /// which is the method of NISTIR 8209 §§2–3: Chapman–Enskog dilute gas
    /// with the Neufeld Ω(2,2) and Lennard-Jones σ, ε/k (Eqs. 6–7; Fc = 1
    /// in Table 2, so Eq. 8 reduces to Eq. 6), the residual of the
    /// reference fluid nitrogen (CoolProp's `Nitrogen` EOS and transport
    /// models, the REFPROP 10 defaults NISTIR 8209 §6 names) at the
    /// conformal state of REFPROP 10 ([`RefpropEcs`]), a density correction
    /// ψ(ρr) = c0 + c1 ρr for viscosity and χ(ρr) = b0 + b1 ρr for
    /// conductivity (Eqs. 10, 11, 20, 21, ρr = ρ/ρc with ρc = 10.27 mol/dm³
    /// of Table 1), the Eucken internal term with f_int = a0 + a1 T + a2 T²
    /// (Eqs. 15, 16) and the simplified Olchowy–Sengers critical enhancement
    /// of §3 with the Γ, ξ0 and qD⁻¹ of Table 4.
    ///
    /// Stated expanded uncertainty (k = 2, §6.11.2): viscosity 5 % in the
    /// gas and 10 % for the saturated liquid, higher elsewhere (the liquid
    /// fit rests on one subcritical isotherm, 298 K, of Takahashi et al.
    /// 1996 and on values estimated by Horvath 1975); thermal conductivity
    /// 5 % in the gas and 5 % in the liquid above 277 K below 35 MPa,
    /// higher elsewhere. NISTIR 8209 gives no separate range; the EOS
    /// covers 182.33–525 K at pressures to 50 MPa. `tests/n2o_transport.rs`
    /// checks the Table 7 and Table 8 values and REFPROP 10 output.
    fn nitrous_oxide() -> Self {
        // ρc of NISTIR 8209 Table 1 [mol/m³], the Lemmon–Span (2006)
        // reducing density of the EOS.
        const RHO_C: f64 = 10270.0;
        // Table 1: Tc = 309.52 K, ρc = 10.27 mol/dm³.
        const REFPROP: RefpropEcs = RefpropEcs {
            t_c: 309.52,
            rhomolar_c: RHO_C,
        };
        TransportData {
            visc_ecs: Some(Ecs {
                reference_fluid: "Nitrogen".to_owned(),
                psi_a: vec![0.88769, 0.0214265],
                psi_t: vec![0.0, 1.0],
                psi_rhomolar_reducing: RHO_C,
                refprop: Some(REFPROP),
                ..Default::default()
            }),
            cond_ecs: Some(Ecs {
                reference_fluid: "Nitrogen".to_owned(),
                psi_a: vec![0.923824, 0.03315898],
                psi_t: vec![0.0, 1.0],
                psi_rhomolar_reducing: RHO_C,
                f_int_a: vec![5.15648e-4, 2.85508e-6, -2.46391e-9],
                f_int_t: vec![0.0, 1.0, 2.0],
                f_int_t_reducing: 1.0,
                refprop: Some(REFPROP),
            }),
            olchowy_sengers: OlchowySengers {
                big_gamma: 0.057,
                zeta0: 0.159e-9,
                qd: 1.0 / 0.446e-9,
                // NISTIR 8209 does not print R_D. 1.02 reproduces the
                // Table 8 total, 100.6284 mW/(m·K); CoolProp's default 1.03
                // gives 100.6404. T_ref stays CoolProp's 1.5 Tc.
                r0: 1.02,
                ..Default::default()
            },
            viscosity_model_provided: true,
            conductivity_model_provided: true,
            // Table 1: σ = 0.3828 nm, ε/kB = 232.4 K.
            sigma_eta: 0.3828e-9,
            epsilon_over_k: 232.4,
            ..Default::default()
        }
    }

    pub fn viscosity_kind(&self) -> &'static str {
        if !self.viscosity_model_provided {
            "none"
        } else if self.visc_ecs.is_some() {
            "ECS"
        } else if self.visc_rhosr.is_some() {
            "rhosr-CS"
        } else if self.visc_chung.is_some() {
            "Chung"
        } else if self.visc_hardcoded.is_some() {
            "hardcoded"
        } else {
            "dilute+residual"
        }
    }

    pub fn conductivity_kind(&self) -> &'static str {
        if !self.conductivity_model_provided {
            "none"
        } else if self.cond_ecs.is_some() {
            "ECS"
        } else if self.cond_hardcoded.is_some() {
            "hardcoded"
        } else {
            "dilute+residual+critical"
        }
    }

    fn default_transport(&mut self, eos: &Eos) {
        let rho_crit_molar = eos.reduce.rhomolar / 1000.0;
        let tc = eos.reduce.t;
        self.sigma_eta = 0.809 / rho_crit_molar.dpowf(1.0 / 3.0) / 1e9;
        self.epsilon_over_k = tc / 1.2593;
    }

    fn parse_ecs(n: Node<'_>, conductivity: bool) -> Result<Ecs> {
        let psi = n.at("psi")?;
        let mut e = Ecs {
            reference_fluid: n.str("reference_fluid")?.to_owned(),
            psi_a: psi.vec("a")?,
            psi_t: psi.vec("t")?,
            psi_rhomolar_reducing: psi.f64("rhomolar_reducing")?,
            ..Default::default()
        };
        if conductivity {
            let f = n.at("f_int")?;
            e.f_int_a = f.vec("a")?;
            e.f_int_t = f.vec("t")?;
            e.f_int_t_reducing = f.f64("T_reducing")?;
        }
        Ok(e)
    }

    fn parse_viscosity(&mut self, v: Node<'_>, eos: &Eos) -> Result<()> {
        if v.is_array() {
            let first = v
                .items()
                .into_iter()
                .next()
                .ok_or_else(|| data_err("empty viscosity list".into()))?;
            return self.parse_viscosity(first, eos);
        }
        if !v.has("sigma_eta") || !v.has("epsilon_over_k") {
            self.default_transport(eos);
        } else {
            self.sigma_eta = v.f64("sigma_eta")?;
            self.epsilon_over_k = v.f64("epsilon_over_k")?;
        }
        let ty = v.str("type").ok();
        match ty {
            Some("ECS") => {
                self.visc_ecs = Some(Self::parse_ecs(v, false)?);
                return Ok(());
            }
            Some("rhosr-CS") => {
                self.visc_rhosr = Some(RhoSr {
                    c: v.f64("C")?,
                    c_liq: v.vec("c_liq")?,
                    c_vap: v.vec("c_vap")?,
                    rhosr_critical: v.f64("rhosr_critical")?,
                });
                return Ok(());
            }
            Some("Chung") => {
                self.visc_chung = Some(Chung {
                    rhomolar_critical: v.f64("rhomolar_critical")?,
                    t_critical: v.f64("T_critical")?,
                    molar_mass: v.f64("molar_mass")?,
                    dipole_moment_d: v.f64("dipole_moment_D")?,
                    acentric: v.f64("acentric")?,
                });
                return Ok(());
            }
            _ => {}
        }
        if let Ok(target) = v.str("hardcoded") {
            self.visc_hardcoded = Some(match target {
                "Water" => ViscHardcoded::Water,
                "HeavyWater" => ViscHardcoded::HeavyWater,
                "Helium" => ViscHardcoded::Helium,
                "R23" => ViscHardcoded::R23,
                "Methanol" => ViscHardcoded::Methanol,
                "m-Xylene" => ViscHardcoded::MXylene,
                "o-Xylene" => ViscHardcoded::OXylene,
                "p-Xylene" => ViscHardcoded::PXylene,
                _ => {
                    return Err(data_err(format!(
                        "hardcoded viscosity [{target}] is not understood"
                    )));
                }
            });
            return Ok(());
        }
        if let Some(d) = v.get("dilute") {
            self.visc_dilute = if let Ok(target) = d.str("hardcoded") {
                match target {
                    "Ethane" => ViscDilute::Ethane,
                    "Cyclohexane" => ViscDilute::Cyclohexane,
                    "CarbonDioxideLaeseckeJPCRD2017" => ViscDilute::Co2Laesecke,
                    _ => {
                        return Err(data_err(format!(
                            "hardcoded dilute viscosity [{target}] is not understood"
                        )));
                    }
                }
            } else {
                match d.str("type")? {
                    "collision_integral" => ViscDilute::CollisionIntegral {
                        a: d.vec("a")?,
                        t: d.vec("t")?,
                        molar_mass: d.f64("molar_mass")?,
                        c: d.f64("C")?,
                    },
                    "kinetic_theory" => ViscDilute::KineticTheory,
                    "powers_of_T" => ViscDilute::PowersOfT {
                        a: d.vec("a")?,
                        t: d.vec("t")?,
                    },
                    "powers_of_Tr" => ViscDilute::PowersOfTr {
                        a: d.vec("a")?,
                        t: d.vec("t")?,
                        t_reducing: d.f64("T_reducing")?,
                    },
                    "collision_integral_powers_of_Tstar" => {
                        ViscDilute::CollisionIntegralPowersOfTstar {
                            a: d.vec("a")?,
                            t: d.vec("t")?,
                            t_reducing: d.f64("T_reducing")?,
                            c: d.f64("C")?,
                        }
                    }
                    other => return Err(data_err(format!("type [{other}] is not understood"))),
                }
            };
        }
        if let Some(d) = v.get("initial_density") {
            self.visc_initial = match d.str("type")? {
                "Rainwater-Friend" => ViscInitial::RainwaterFriend {
                    b: d.vec("b")?,
                    t: d.vec("t")?,
                },
                "empirical" => ViscInitial::Empirical {
                    n: d.vec("n")?,
                    d: d.vec("d")?,
                    t: d.vec("t")?,
                    t_reducing: d.f64("T_reducing")?,
                    rhomolar_reducing: d.f64("rhomolar_reducing")?,
                },
                other => return Err(data_err(format!("type [{other}] is not understood"))),
            };
        }
        if let Some(h) = v.get("higher_order") {
            self.visc_higher = if let Ok(target) = h.str("hardcoded") {
                match target {
                    "Hydrogen" => ViscHigher::Hydrogen,
                    "n-Hexane" => ViscHigher::Hexane,
                    "n-Heptane" => ViscHigher::Heptane,
                    "Toluene" => ViscHigher::Toluene,
                    "Ethane" => ViscHigher::Ethane,
                    "Benzene" => ViscHigher::Benzene,
                    "CarbonDioxideLaeseckeJPCRD2017" => ViscHigher::Co2Laesecke,
                    _ => {
                        return Err(data_err(format!(
                            "hardcoded higher order viscosity term [{target}] is not understood"
                        )));
                    }
                }
            } else {
                match h.str("type")? {
                    "modified_Batschinski_Hildebrand" => {
                        ViscHigher::BatschinskiHildebrand(Box::new(BatschinskiHildebrand {
                            t_reduce: h.f64("T_reduce")?,
                            rhomolar_reduce: h.f64("rhomolar_reduce")?,
                            a: h.vec("a")?,
                            t1: h.vec("t1")?,
                            d1: h.vec("d1")?,
                            gamma: h.vec("gamma")?,
                            l: h.vec("l")?,
                            f: h.vec("f")?,
                            t2: h.vec("t2")?,
                            d2: h.vec("d2")?,
                            g: h.vec("g")?,
                            h: h.vec("h")?,
                            p: h.vec("p")?,
                            q: h.vec("q")?,
                        }))
                    }
                    "friction_theory" => {
                        let has_arr = h.has("Arr");
                        let has_adrdr = h.has("Adrdr");
                        if has_arr == has_adrdr {
                            return Err(data_err("can only provide one of Arr or Adrdr".into()));
                        }
                        let (aii, nii) = if h.has("Aii") {
                            (h.vec("Aii")?, h.f64("Nii")?)
                        } else {
                            (vec![], 0.0)
                        };
                        let (aaaa, arrr, naaa, nrrr) = if h.has("Aaaa") && h.has("Arrr") {
                            (
                                h.vec("Aaaa")?,
                                h.vec("Arrr")?,
                                h.f64("Naaa")?,
                                h.f64("Nrrr")?,
                            )
                        } else {
                            (vec![], vec![], 0.0, 0.0)
                        };
                        ViscHigher::FrictionTheory(Box::new(FrictionTheory {
                            ai: h.vec("Ai")?,
                            aa: h.vec("Aa")?,
                            aaa: h.vec("Aaa")?,
                            ar: h.vec("Ar")?,
                            na: h.f64("Na")?.trunc(),
                            naa: h.f64("Naa")?.trunc(),
                            nr: h.f64("Nr")?.trunc(),
                            nrr: h.f64("Nrr")?.trunc(),
                            c1: h.f64("c1")?,
                            c2: h.f64("c2")?,
                            t_reduce: h.f64("T_reduce")?,
                            arr: if has_arr { h.vec("Arr")? } else { vec![] },
                            adrdr: if has_adrdr { h.vec("Adrdr")? } else { vec![] },
                            aii,
                            nii: nii.trunc(),
                            aaaa,
                            arrr,
                            naaa: naaa.trunc(),
                            nrrr: nrrr.trunc(),
                        }))
                    }
                    other => return Err(data_err(format!("type [{other}] is not understood"))),
                }
            };
        }
        Ok(())
    }

    fn parse_conductivity(&mut self, c: Node<'_>) -> Result<()> {
        if c.str("type").ok() == Some("ECS") {
            self.cond_ecs = Some(Self::parse_ecs(c, true)?);
            return Ok(());
        }
        if let Ok(target) = c.str("hardcoded") {
            self.cond_hardcoded = Some(match target {
                "Water" => CondHardcoded::Water,
                "HeavyWater" => CondHardcoded::HeavyWater,
                "Methane" => CondHardcoded::Methane,
                "R23" => CondHardcoded::R23,
                "Helium" => CondHardcoded::Helium,
                _ => {
                    return Err(data_err(format!(
                        "hardcoded conductivity [{target}] is not understood"
                    )));
                }
            });
            return Ok(());
        }
        if let Some(d) = c.get("dilute") {
            self.cond_dilute = if let Ok(target) = d.str("hardcoded") {
                match target {
                    "CO2" => CondDilute::Co2,
                    "CarbonDioxideHuberJPCRD2016" => CondDilute::Co2Huber,
                    "Ethane" => CondDilute::Ethane,
                    "none" => CondDilute::None,
                    _ => {
                        return Err(data_err(format!(
                            "hardcoded dilute conductivity term [{target}] is not understood"
                        )));
                    }
                }
            } else {
                match d.str("type")? {
                    "ratio_of_polynomials" => CondDilute::RatioPolynomials {
                        a: d.vec("A")?,
                        b: d.vec("B")?,
                        n: d.vec("n")?,
                        m: d.vec("m")?,
                        t_reducing: d.f64("T_reducing")?,
                    },
                    "eta0_and_poly" => CondDilute::Eta0AndPoly {
                        a: d.vec("A")?,
                        t: d.vec("t")?,
                    },
                    other => return Err(data_err(format!("type [{other}] is not understood"))),
                }
            };
        }
        if let Some(d) = c.get("residual") {
            self.cond_residual = if let Ok(target) = d.str("hardcoded") {
                match target {
                    "CO2" => CondResidual::Co2,
                    _ => {
                        return Err(data_err(format!(
                            "hardcoded residual conductivity term [{target}] is not understood"
                        )));
                    }
                }
            } else {
                match d.str("type")? {
                    "polynomial" => CondResidual::Polynomial {
                        b: d.vec("B")?,
                        d: d.vec("d")?,
                        t: d.vec("t")?,
                        t_reducing: d.f64("T_reducing")?,
                        rhomass_reducing: d.f64("rhomass_reducing")?,
                    },
                    "polynomial_and_exponential" => CondResidual::PolynomialExponential {
                        a: d.vec("A")?,
                        d: d.vec("d")?,
                        t: d.vec("t")?,
                        gamma: d.vec("gamma")?,
                        l: d.vec("l")?,
                    },
                    other => return Err(data_err(format!("type [{other}] is not understood"))),
                }
            };
        }
        if let Some(d) = c.get("critical") {
            self.cond_critical = if let Ok(target) = d.str("hardcoded") {
                match target {
                    "R123" => CondCritical::R123,
                    "Ammonia" => CondCritical::Ammonia,
                    "CarbonDioxideScalabrinJPCRD2006" => CondCritical::Co2Scalabrin,
                    "None" => CondCritical::None,
                    _ => {
                        return Err(data_err(format!(
                            "critical conductivity term [{target}] is not understood"
                        )));
                    }
                }
            } else {
                match d.str("type")? {
                    "simplified_Olchowy_Sengers" => {
                        let os = &mut self.olchowy_sengers;
                        os.qd = d.f64_or("qD", os.qd);
                        os.zeta0 = d.f64_or("zeta0", os.zeta0);
                        os.big_gamma = d.f64_or("GAMMA", os.big_gamma);
                        os.gamma = d.f64_or("gamma", os.gamma);
                        os.r0 = d.f64_or("R0", os.r0);
                        os.t_ref = d.f64_or("T_ref", os.t_ref);
                        CondCritical::OlchowySengers
                    }
                    other => return Err(data_err(format!("type [{other}] is not understood"))),
                }
            };
        }
        Ok(())
    }
}

fn pw(x: f64, y: f64) -> f64 {
    x.dpowf(y)
}

impl Core {
    fn td(&self) -> &TransportData {
        &self.fluid.transport
    }

    pub(crate) fn calc_viscosity(&mut self) -> Result<f64> {
        let (d, i, r, c) = self.viscosity_contributions()?;
        Ok(d + i + r + c)
    }

    fn viscosity_contributions(&mut self) -> Result<(f64, f64, f64, f64)> {
        let fluid = self.fluid.clone();
        let td = &fluid.transport;
        if !td.viscosity_model_provided {
            return Err(HeosError::NoModel(
                "Viscosity model is not available for this fluid".into(),
            ));
        }
        if let Some(ecs) = &td.visc_ecs {
            let reff = Fluid::by_name(&ecs.reference_fluid)?;
            let mut rc = Core::new(reff);
            return Ok((0.0, 0.0, 0.0, self.viscosity_ecs(&mut rc)?));
        }
        if td.visc_chung.is_some() {
            return Ok((0.0, 0.0, 0.0, self.viscosity_chung()?));
        }
        if td.visc_rhosr.is_some() {
            return Ok((0.0, 0.0, 0.0, self.viscosity_rhosr()?));
        }
        if let Some(h) = td.visc_hardcoded {
            let v = match h {
                ViscHardcoded::Water => self.viscosity_water()?,
                ViscHardcoded::HeavyWater => self.viscosity_heavywater(),
                ViscHardcoded::Helium => self.viscosity_helium(),
                ViscHardcoded::R23 => self.viscosity_r23(),
                ViscHardcoded::Methanol => self.viscosity_methanol(),
                ViscHardcoded::MXylene => self.viscosity_xylene(
                    -0.268950,
                    -0.0290018,
                    14.7728,
                    17.1128,
                    6.8,
                    22.0,
                    0.6,
                    0.320971,
                    1.72866e-10,
                    -18.9852,
                    0.3,
                    3.2,
                    616.89,
                    2.665,
                    0.22115,
                ),
                ViscHardcoded::OXylene => self.viscosity_xylene(
                    -2.05581e-3,
                    2.38762,
                    10.4497,
                    15.9587,
                    10.3,
                    25.0,
                    0.7,
                    2.65651e-3,
                    1.77616e-12,
                    -18.2446,
                    0.8,
                    4.4,
                    630.259,
                    2.6845,
                    0.22225,
                ),
                ViscHardcoded::PXylene => self.viscosity_p_xylene(),
            };
            return Ok((0.0, 0.0, 0.0, v));
        }
        let dilute = self.viscosity_dilute()?;
        let (initial, residual) = self.viscosity_background(dilute)?;
        Ok((dilute, initial, residual, 0.0))
    }

    pub(crate) fn viscosity_dilute(&mut self) -> Result<f64> {
        let fluid = self.fluid.clone();
        let td = &fluid.transport;
        let t = self.t;
        Ok(match &td.visc_dilute {
            ViscDilute::KineticTheory => self.viscosity_dilute_kinetic_theory(),
            ViscDilute::CollisionIntegral {
                a,
                t: tt,
                molar_mass,
                c,
            } => {
                let tstar = t / td.epsilon_over_k;
                let sigma_nm = td.sigma_eta * 1e9;
                let mm_kmol = molar_mass * 1000.0;
                let mut summer = 0.0;
                let ln_tstar = tstar.dln();
                for i in 0..a.len() {
                    summer += a[i] * pw(ln_tstar, tt[i]);
                }
                let s = summer.dexp();
                c * (mm_kmol * t).sqrt() / (pw(sigma_nm, 2.0) * s)
            }
            ViscDilute::PowersOfT { a, t: tt } => {
                let mut s = 0.0;
                for i in 0..a.len() {
                    s += a[i] * pw(t, tt[i]);
                }
                s
            }
            ViscDilute::PowersOfTr {
                a,
                t: tt,
                t_reducing,
            } => {
                let tr = t / t_reducing;
                let mut s = 0.0;
                for i in 0..a.len() {
                    s += a[i] * pw(tr, tt[i]);
                }
                s
            }
            ViscDilute::CollisionIntegralPowersOfTstar {
                a,
                t: tt,
                t_reducing,
                c,
            } => {
                let tstar = t / t_reducing;
                let mut s = 0.0;
                for i in 0..a.len() {
                    s += a[i] * pw(tstar, tt[i]);
                }
                c * t.sqrt() / s
            }
            ViscDilute::Ethane => {
                let cc = [
                    0.0,
                    -3.0328138281,
                    16.918880086,
                    -37.189364917,
                    41.288861858,
                    -24.615921140,
                    8.9488430959,
                    -1.8739245042,
                    0.20966101390,
                    -9.6570437074e-3,
                ];
                let tstar = t / 245.0;
                let mut om = 0.0;
                for (i, ci) in cc.iter().enumerate().skip(1) {
                    om += ci * pw(tstar, (i as f64 - 1.0) / 3.0 - 1.0);
                }
                12.0085 * tstar.sqrt() * om / 1e6
            }
            ViscDilute::Cyclohexane => {
                let s_eta = (-1.5093 + 364.87 / t - 39537.0 / pw(t, 2.0)).dexp();
                0.19592 * t.sqrt() / s_eta / 1e6
            }
            ViscDilute::Co2Laesecke => {
                let a = [
                    1749.354893188350,
                    -369.069300007128,
                    5423856.34887691,
                    -2.21283852168356,
                    -269503.247933569,
                    73145.021531826,
                    5.34368649509278,
                ];
                let den = a[0]
                    + a[1] * pw(t, 1.0 / 6.0)
                    + a[2] * (a[3] * pw(t, 1.0 / 3.0)).dexp()
                    + (a[4] + a[5] * pw(t, 1.0 / 3.0)) / pw(t, 1.0 / 3.0).dexp()
                    + a[6] * t.sqrt();
                0.0010055 * t.sqrt() / den
            }
            ViscDilute::NotSet => {
                return Err(value_err!(
                    "dilute viscosity type [8] is invalid for fluid {}",
                    fluid.name
                ));
            }
        })
    }

    fn viscosity_dilute_kinetic_theory(&self) -> f64 {
        let td = self.td();
        let tstar = self.t / td.epsilon_over_k;
        let sigma_nm = td.sigma_eta * 1e9;
        let mm_kmol = self.mm() * 1000.0;
        let omega22 = 1.16145 * pw(tstar, -0.14874)
            + 0.52487 * (-0.77320 * tstar).dexp()
            + 2.16178 * (-2.43787 * tstar).dexp();
        26.692e-9 * (mm_kmol * self.t).sqrt() / (pw(sigma_nm, 2.0) * omega22)
    }

    /// Returns (initial_density, residual).
    fn viscosity_background(&mut self, eta_dilute: f64) -> Result<(f64, f64)> {
        let fluid = self.fluid.clone();
        let td = &fluid.transport;
        let t = self.t;
        let initial = match &td.visc_initial {
            ViscInitial::RainwaterFriend { b, t: tt } => {
                let tstar = t / td.epsilon_over_k;
                let mut s = 0.0;
                for i in 0..b.len() {
                    s += b[i] * pw(tstar, tt[i]);
                }
                let b_eta = 6.02214129e23 * pw(td.sigma_eta, 3.0) * s;
                eta_dilute * b_eta * self.rhomolar
            }
            ViscInitial::Empirical {
                n,
                d,
                t: tt,
                t_reducing,
                rhomolar_reducing,
            } => {
                let tau = t_reducing / t;
                let delta = self.rhomolar / rhomolar_reducing;
                let mut s = 0.0;
                for i in 0..n.len() {
                    s += n[i] * pw(delta, d[i]) * pw(tau, tt[i]);
                }
                s
            }
            ViscInitial::NotSet => 0.0,
        };
        let residual = match &td.visc_higher {
            ViscHigher::BatschinskiHildebrand(ho) => {
                let delta = self.rhomolar / ho.rhomolar_reduce;
                let tau = ho.t_reduce / t;
                let mut s = 0.0;
                for i in 0..ho.a.len() {
                    s += ho.a[i]
                        * pw(delta, ho.d1[i])
                        * pw(tau, ho.t1[i])
                        * (ho.gamma[i] * pw(delta, ho.l[i])).dexp();
                }
                let mut f = 0.0;
                for i in 0..ho.f.len() {
                    f += ho.f[i] * pw(delta, ho.d2[i]) * pw(tau, ho.t2[i]);
                }
                let mut num = 0.0;
                for i in 0..ho.g.len() {
                    num += ho.g[i] * pw(tau, ho.h[i]);
                }
                let mut den = 0.0;
                for i in 0..ho.p.len() {
                    den += ho.p[i] * pw(tau, ho.q[i]);
                }
                let delta0 = num / den;
                s + f * (1.0 / (delta0 - delta) - 1.0 / delta0)
            }
            ViscHigher::FrictionTheory(ft) => self.viscosity_friction_theory(ft)?,
            ViscHigher::Hydrogen => {
                let tr = t / 33.145;
                let rhor = self.rhomolar * self.mm() * 0.011;
                let c = [
                    0.0,
                    6.43449673e-6,
                    4.56334068e-2,
                    2.32797868e-1,
                    9.58326120e-1,
                    1.27941189e-1,
                    3.63576595e-1,
                ];
                c[1] * pw(rhor, 2.0)
                    * (c[2] * tr
                        + c[3] / tr
                        + c[4] * pw(rhor, 2.0) / (c[5] + tr)
                        + c[6] * pw(rhor, 6.0))
                    .dexp()
            }
            ViscHigher::Toluene => {
                let tr = t / 591.75;
                let rhor = self.rhomolar * self.mm() / 291.987;
                let c = [
                    19.919216,
                    -2.6557905,
                    -135.904211,
                    -7.9962719,
                    -11.014795,
                    -10.113817,
                ];
                1e-6 * pw(rhor, 2.0 / 3.0)
                    * tr.sqrt()
                    * ((c[0] * rhor + c[1] * pw(rhor, 4.0)) / tr
                        + c[2] * rhor * rhor * rhor / (rhor * rhor + c[3] + c[4] * tr)
                        + c[5] * rhor)
            }
            ViscHigher::Hexane => {
                let tr = t / 507.82;
                let rhor = self.rhomolar * self.mm() / 233.182;
                let c = [
                    2.53402335 / 1e6,
                    -9.724061002 / 1e6,
                    0.469437316,
                    158.5571631,
                    72.42916856 / 1e6,
                    10.60751253,
                    8.628373915,
                    -6.61346441,
                    -2.212724566,
                ];
                pw(rhor, 2.0 / 3.0)
                    * tr.sqrt()
                    * (c[0] / tr
                        + c[1] / (c[2] + tr + c[3] * rhor * rhor)
                        + c[4] * (1.0 + rhor)
                            / (c[5] + c[6] * tr + c[7] * rhor + rhor * rhor + c[8] * rhor * tr))
            }
            ViscHigher::Heptane => {
                let tr = t / 540.13;
                let rhor = self.rhomolar * self.mm() / 232.0;
                let c = [
                    0.0,
                    22.15000 / 1e6,
                    -15.00870 / 1e6,
                    3.71791 / 1e6,
                    77.72818 / 1e6,
                    9.73449,
                    9.51900,
                    -6.34076,
                    -2.51909,
                ];
                pw(rhor, 2.0 / 3.0)
                    * tr.sqrt()
                    * (c[1] * rhor
                        + c[2] * pw(rhor, 2.0)
                        + c[3] * pw(rhor, 3.0)
                        + c[4] * rhor
                            / (c[5] + c[6] * tr + c[7] * rhor + rhor * rhor + c[8] * rhor * tr))
            }
            ViscHigher::Ethane => {
                let r = [0.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 1.0, 1.0];
                let s = [0.0, 0.0, 1.0, 0.0, 1.0, 1.5, 0.0, 2.0, 0.0, 1.0, 0.0, 1.0];
                let g = [
                    0.0,
                    0.47177003,
                    -0.23950311,
                    0.39808301,
                    -0.27343335,
                    0.35192260,
                    -0.21101308,
                    -0.00478579,
                    0.07378129,
                    -0.030435255,
                    -0.30435286,
                    0.001215675,
                ];
                let tau = 305.33 / t;
                let delta = self.rhomolar / 6870.0;
                let (mut s1, mut s2) = (0.0, 0.0);
                for i in 1..=9 {
                    s1 += g[i] * pw(delta, r[i]) * pw(tau, s[i]);
                }
                for i in 10..=11 {
                    s2 += g[i] * pw(delta, r[i]) * pw(tau, s[i]);
                }
                15.977 * s1 / (1.0 + s2) / 1e6
            }
            ViscHigher::Benzene => {
                let tr = t / 562.02;
                let rhor = self.rhomolar * self.mm() / 304.792;
                let c = [
                    -9.98945, 86.06260, 2.74872, 1.11130, -1.0, -134.1330, -352.473, 6.60989,
                    88.4174,
                ];
                1e-6 * pw(rhor, 2.0 / 3.0)
                    * tr.sqrt()
                    * (c[0] * pw(rhor, 2.0)
                        + c[1] * rhor / (c[2] + c[3] * tr + c[4] * rhor)
                        + (c[5] * rhor + c[6] * pw(rhor, 2.0)) / (c[7] + c[8] * pw(rhor, 2.0)))
            }
            ViscHigher::Co2Laesecke => {
                let (c1, c2, gamma) = (0.360603235428487, 0.121550806591497, 8.06282737481277);
                let tt = fluid.eos.ttriple;
                let rho_tl = 1178.53;
                let tr = t / tt;
                let rhor = self.rhomolar * self.mm() / rho_tl;
                let eta_tl = pw(rho_tl, 2.0 / 3.0) * (self.r() * tt).sqrt()
                    / (pw(self.mm(), 1.0 / 6.0) * 84446887.43579945);
                eta_tl * (c1 * tr * pw(rhor, 3.0) + (pw(rhor, 2.0) + pw(rhor, gamma)) / (tr - c2))
            }
            ViscHigher::NotSet => {
                return Err(value_err!(
                    "higher order viscosity type is invalid for fluid {}",
                    fluid.name
                ));
            }
        };
        Ok((initial, residual))
    }

    fn viscosity_friction_theory(&mut self, f: &FrictionTheory) -> Result<f64> {
        let tau = f.t_reduce / self.t;
        let (mut kii, mut krrr, mut kaaa) = (0.0, 0.0, 0.0);
        let psi1 = tau.dexp() - f.c1;
        let psi2 = pw(tau, 2.0).dexp() - f.c2;
        let ki = (f.ai[0] + f.ai[1] * psi1 + f.ai[2] * psi2) * tau;
        let ka = (f.aa[0] + f.aa[1] * psi1 + f.aa[2] * psi2) * pw(tau, f.na);
        let kr = (f.ar[0] + f.ar[1] * psi1 + f.ar[2] * psi2) * pw(tau, f.nr);
        let kaa = (f.aaa[0] + f.aaa[1] * psi1 + f.aaa[2] * psi2) * pw(tau, f.naa);
        let (krr, kdrdr) = if f.arr.is_empty() {
            (
                0.0,
                (f.adrdr[0] + f.adrdr[1] * psi1 + f.adrdr[2] * psi2) * pw(tau, f.nrr),
            )
        } else {
            (
                (f.arr[0] + f.arr[1] * psi1 + f.arr[2] * psi2) * pw(tau, f.nrr),
                0.0,
            )
        };
        if !f.aii.is_empty() {
            kii = (f.aii[0] + f.aii[1] * psi1 + f.aii[2] * psi2) * pw(tau, f.nii);
        }
        if !f.arrr.is_empty() && !f.aaaa.is_empty() {
            krrr = (f.arrr[0] + f.arrr[1] * psi1 + f.arrr[2] * psi2) * pw(tau, f.nrrr);
            kaaa = (f.aaaa[0] + f.aaaa[1] * psi1 + f.aaaa[2] * psi2) * pw(tau, f.naaa);
        }
        let p = self.p / 1e5;
        let pr = self.t * self.first_partial_deriv(Param::P, Param::T, Param::Dmolar)? / 1e5;
        let pa = p - pr;
        let pid = self.rhomolar * self.r() * self.t / 1e5;
        let deltapr = pr - pid;
        Ok(ka * pa
            + kr * deltapr
            + ki * pid
            + kaa * pa * pa
            + kdrdr * deltapr * deltapr
            + krr * pr * pr
            + kii * pid * pid
            + krrr * pr * pr * pr
            + kaaa * pa * pa * pa)
    }

    fn visc_helper(tbar: f64, rhobar: f64) -> (f64, f64) {
        let mu0 = 100.0 * tbar.sqrt()
            / (1.67752 + 2.20462 / tbar + 0.6366564 / pow_int(tbar, 2)
                - 0.241605 / pow_int(tbar, 3));
        let mut h = [[0.0f64; 7]; 6];
        h[0][0] = 5.20094e-1;
        h[1][0] = 8.50895e-2;
        h[2][0] = -1.08374;
        h[3][0] = -2.89555e-1;
        h[0][1] = 2.22531e-1;
        h[1][1] = 9.99115e-1;
        h[2][1] = 1.88797;
        h[3][1] = 1.26613;
        h[5][1] = 1.20573e-1;
        h[0][2] = -2.81378e-1;
        h[1][2] = -9.06851e-1;
        h[2][2] = -7.72479e-1;
        h[3][2] = -4.89837e-1;
        h[4][2] = -2.57040e-1;
        h[0][3] = 1.61913e-1;
        h[1][3] = 2.57399e-1;
        h[0][4] = -3.25372e-2;
        h[3][4] = 6.98452e-2;
        h[4][5] = 8.72102e-3;
        h[3][6] = -4.35673e-3;
        h[5][6] = -5.93264e-4;
        let mut sum = 0.0;
        for (i, row) in h.iter().enumerate() {
            for (j, hij) in row.iter().enumerate() {
                sum +=
                    pow_int(1.0 / tbar - 1.0, i as i32) * (hij * pow_int(rhobar - 1.0, j as i32));
            }
        }
        (mu0, (rhobar * sum).dexp())
    }

    fn viscosity_water(&mut self) -> Result<f64> {
        let (x_mu, qc, qd, nu, gamma, zeta_0, lambda_0, tbar_r) =
            (0.068, 1.0 / 1.9, 1.0 / 1.1, 0.630, 1.239, 0.13, 0.06, 1.5);
        let (pstar, tstar, rhostar) = (22.064e6, 647.096, 322.0);
        let tbar = self.t / tstar;
        let rhobar = self.rhomolar * self.mm() / rhostar;
        let r_water = self.r() / self.mm();
        let (mubar_0, mubar_1) = Self::visc_helper(tbar, rhobar);
        let delta = rhobar;
        let ar = *self.ar();
        let drhodp = 1.0
            / (r_water
                * self.t
                * (1.0 + 2.0 * delta * ar.dalphar_ddelta + delta * delta * ar.d2alphar_ddelta2));
        let drhobar_dpbar = pstar / rhostar * drhodp;
        let tau = 1.0 / tbar_r;
        let arr = self.alphar_nocache(tau, delta);
        let drhodp_r = 1.0
            / (r_water
                * tbar_r
                * tstar
                * (1.0 + 2.0 * rhobar * arr.dalphar_ddelta + delta * delta * arr.d2alphar_ddelta2));
        let drhobar_dpbar_r = pstar / rhostar * drhodp_r;
        let mut dchi = rhobar * (drhobar_dpbar - drhobar_dpbar_r * tbar_r / tbar);
        if dchi < 0.0 {
            dchi = 0.0;
        }
        let zeta = zeta_0 * pw(dchi / lambda_0, nu / gamma);
        let y = if zeta < 0.3817016416 {
            1.0 / 5.0
                * qc
                * zeta
                * pow_int(qd * zeta, 5)
                * (1.0 - qc * zeta + pow_int(qc * zeta, 2) - 765.0 / 504.0 * pow_int(qd * zeta, 2))
        } else {
            let psi_d = pw(1.0 + pow_int(qd * zeta, 2), -1.0 / 2.0).dacos();
            let w = ((qc * zeta - 1.0) / (qc * zeta + 1.0)).abs().sqrt() * (psi_d / 2.0).dtan();
            let l = if qc * zeta > 1.0 {
                ((1.0 + w) / (1.0 - w)).dln()
            } else {
                2.0 * w.abs().datan()
            };
            1.0 / 12.0 * (3.0 * psi_d).dsin() - 1.0 / (4.0 * qc * zeta) * (2.0 * psi_d).dsin()
                + 1.0 / pow_int(qc * zeta, 2)
                    * (1.0 - 5.0 / 4.0 * pow_int(qc * zeta, 2))
                    * psi_d.dsin()
                - 1.0 / pow_int(qc * zeta, 3)
                    * ((1.0 - 3.0 / 2.0 * pow_int(qc * zeta, 2)) * psi_d
                        - pw((pow_int(qc * zeta, 2) - 1.0).abs(), 3.0 / 2.0) * l)
        };
        let mubar_2 = (x_mu * y).dexp();
        Ok((mubar_0 * mubar_1 * mubar_2) / 1e6)
    }

    fn viscosity_heavywater(&self) -> f64 {
        let tbar = self.t / 643.847;
        let rhobar = self.rhomolar * self.mm() / 358.0;
        let a = [1.000000, 0.940695, 0.578377, -0.202044];
        let ii = [
            0, 1, 2, 3, 4, 5, 0, 1, 2, 3, 0, 1, 2, 5, 0, 1, 2, 3, 0, 1, 3, 5, 0, 1, 5, 3,
        ];
        let jj = [
            0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 6,
        ];
        let bij = [
            0.4864192,
            -0.2448372,
            -0.8702035,
            0.8716056,
            -1.051126,
            0.3458395,
            0.3509007,
            1.315436,
            1.297752,
            1.353448,
            -0.2847572,
            -1.037026,
            -1.287846,
            -0.02148229,
            0.07013759,
            0.4660127,
            0.2292075,
            -0.4857462,
            0.01641220,
            -0.02884911,
            0.1607171,
            -0.009603846,
            -0.01163815,
            -0.008239587,
            0.004559914,
            -0.003886659,
        ];
        let mu0 = tbar.sqrt() / (a[0] + a[1] / tbar + a[2] / pow2(tbar) + a[3] / pow3(tbar));
        let mut s = 0.0;
        for i in 0..26 {
            s += bij[i] * pw(1.0 / tbar - 1.0, ii[i] as f64) * pw(rhobar - 1.0, jj[i] as f64);
        }
        let mu1 = (rhobar * s).dexp();
        55.2651e-6 * mu0 * mu1
    }

    fn viscosity_helium(&self) -> f64 {
        let rho = self.rhomolar * self.mm() / 1000.0;
        let t = self.t;
        let x = if t <= 300.0 { t.dln() } else { 300.0f64.dln() };
        let b = -47.5295259 / x + 87.6799309 - 42.0741589 * x + 8.33128289 * x * x
            - 0.589252385 * x * x * x;
        let c = 547.309267 / x - 904.870586 + 431.404928 * x - 81.4504854 * x * x
            + 5.37008433 * x * x * x;
        let d = -1684.39324 / x + 3331.08630 - 1632.19172 * x + 308.804413 * x * x
            - 20.2936367 * x * x * x;
        let eta_0_slash = -0.135311743 / x + 1.00347841 + 1.20654649 * x - 0.149564551 * x * x
            + 0.012520841 * x * x * x;
        let eta_e_slash = rho * b + rho * rho * c + rho * rho * rho * d;
        let ln_eta = eta_0_slash + eta_e_slash;
        if t <= 100.0 {
            ln_eta.dexp() / 10.0 / 1e6
        } else {
            let eta_0 = 196.0 * pw(t, 0.71938) * (12.451 / t - 295.67 / t / t - 4.1249).dexp();
            (ln_eta.dexp() + eta_0 - eta_0_slash.dexp()) / 10.0 / 1e6
        }
    }

    fn viscosity_methanol(&self) -> f64 {
        let (epsilon_over_k, sigma0, delta, n_a, m) =
            (577.87, 0.3408e-9, 0.4575, 6.02214129e23, 32.04216);
        let t = self.t;
        let rhomolar = self.rhomolar;
        let tstar = t / epsilon_over_k;
        let rhor = self.rhomolar * self.mm() / 273.0;
        let tr = t / 512.6;
        let b = [
            -19.572881,
            219.73999,
            -1015.3226,
            2471.01251,
            -3375.1717,
            2491.6597,
            -787.26086,
            14.085455,
            -0.34664158,
        ];
        let tt = [0.0, -0.25, -0.5, -0.75, -1.0, -1.25, -1.5, -2.5, -5.5];
        let mut s = 0.0;
        for i in 0..9 {
            s += b[i] * pw(tstar, tt[i]);
        }
        let b_eta = n_a * pw(sigma0, 3.0) * s;
        let c = [1.86222085e-3, 9.990338];
        let c_eta_star = c[0] * pw(tstar, 3.0) * (c[1] * pw(tstar, -0.5)).dexp();
        let c_eta = pw(n_a * pw(sigma0, 3.0), 2.0) * c_eta_star;
        let eta_g = 1.0 + b_eta * rhomolar + c_eta * rhomolar * rhomolar;
        let a = [
            1.16145, -0.14874, 0.52487, -0.77320, 2.16178, -2.43787, 0.95976e-3, 0.10225, -0.97346,
            0.10657, -0.34528, -0.44557, -2.58055,
        ];
        let d = [
            -1.181909,
            0.5031030,
            -0.6268461,
            0.5169312,
            -0.2351349,
            5.3980235e-2,
            -4.9069617e-3,
        ];
        let e = [
            0.0,
            4.018368,
            -4.239180,
            2.245110,
            -0.5750698,
            2.3021026e-2,
            2.5696775e-2,
            -6.8372749e-3,
            7.2707189e-4,
            -2.9255711e-5,
        ];
        let om_lj =
            a[0] * pw(tstar, a[1]) + a[2] * (a[3] * tstar).dexp() + a[4] * (a[5] * tstar).dexp();
        let om_d =
            a[7] * pw(tstar, a[8]) + a[9] * (a[10] * tstar).dexp() + a[11] * (a[12] * tstar).dexp();
        let om_sm = om_lj * (1.0 + pw(delta, 2.0) / (1.0 + a[6] * pw(delta, 6.0)) * om_d);
        let eta_0 = 2.66957e-26 * (m * t).sqrt() / (pw(sigma0, 2.0) * om_sm);
        let mut sd = 0.0;
        for (i, di) in d.iter().enumerate() {
            sd += di / pw(tr, i as f64);
        }
        for (j, ej) in e.iter().enumerate().skip(1) {
            sd += ej * pw(rhor, j as f64);
        }
        let sigmac = 0.7193422e-9;
        let sigma_hs = sd * sigmac;
        let bb = 2.0 * PI * n_a * pw(sigma_hs, 3.0) / 3.0;
        let zeta = bb * rhomolar / 4.0;
        let g = (1.0 - 0.5 * zeta) / pw(1.0 - zeta, 3.0);
        let eta_e = 1.0 / g + 0.8 * bb * rhomolar + 0.761 * g * pw(bb * rhomolar, 2.0);
        let f = 1.0 / (1.0 + (5.0 * (rhor - 1.0)).dexp());
        eta_0 * (f * eta_g + (1.0 - f) * eta_e)
    }

    fn viscosity_r23(&self) -> f64 {
        let (c1, c2, dgstar, rho_l, rhocbar, tc, delta_max, ru, molar_mass) = (
            1.3163, 0.1832, 771.23, 32.174, 7.5114, 299.2793, 3.967, 8.31451, 70.014,
        );
        let a = [0.4425728, -0.5138403, 0.1547566, -0.02821844, 0.001578286];
        let (e_k, sigma) = (243.91, 0.4278);
        let t = self.t;
        let tstar = t / e_k;
        let lt = tstar.dln();
        let omega =
            (a[0] + a[1] * lt + a[2] * pw(lt, 2.0) + a[3] * pw(lt, 3.0) + a[4] * pw(lt, 4.0))
                .dexp();
        let eta_dg = 1.25 * 0.021357 * (molar_mass * t).sqrt() / (sigma * sigma * omega);
        let rhobar = self.rhomolar / 1000.0;
        let eta_l = c2 * (rho_l * rho_l) / (rho_l - rhobar)
            * t.sqrt()
            * (rhobar / (rho_l - rhobar) * dgstar / (ru * t)).dexp();
        let chi = rhobar - rhocbar;
        let tau = t - tc;
        let dec = 4.0 * delta_max / ((chi.dexp() + (-chi).dexp()) * (tau.dexp() + (-tau).dexp()));
        (pw((rho_l - rhobar) / rho_l, c1) * eta_dg + pw(rhobar / rho_l, c1) * eta_l + dec) / 1e6
    }

    #[allow(clippy::too_many_arguments)]
    fn viscosity_xylene(
        &self,
        d0: f64,
        d1: f64,
        d3: f64,
        d4: f64,
        n0: f64,
        n2: f64,
        n3: f64,
        e0: f64,
        e2: f64,
        e3: f64,
        k0: f64,
        k2: f64,
        tc: f64,
        rhoc: f64,
        c0: f64,
    ) -> f64 {
        let d = [d0, d1, 0.0, d3, d4];
        let n = [n0, 3.3, n2, n3, 0.4];
        let e = [e0, 0.0, e2, e3, 0.0];
        let k = [k0, 0.0, k2];
        let t = self.t;
        let tr = t / tc;
        let rhor = self.rhomolar / 1000.0 / rhoc;
        let (a0, b0, cc0) = (-1.4933, 473.2, -57033.0);
        let ln_seta = a0 + b0 / t + cc0 / (t * t);
        let eta0 = c0 * t.sqrt() / ln_seta.dexp();
        let (a1, b1, c1) = (13.2814, -10862.4, 1664060.0);
        let rho_mol_l = self.rhomolar / 1000.0;
        let eta1 = (a1 + b1 / t + c1 / (t * t)) * rho_mol_l;
        let f = (d[0] + e[0] * pw(tr, -k[0])) * pw(rhor, n[0])
            + d[1] * pw(rhor, n[1])
            + e[2] * pw(rhor, n[2]) / pw(tr, k[2])
            + (d[3] * rhor + e[3] * tr) * pw(rhor, n[3])
            + d[4] * pw(rhor, n[4]);
        let deta = pw(rhor, 2.0 / 3.0) * tr.sqrt() * f;
        (eta0 + eta1 + deta) / 1e6
    }

    fn viscosity_p_xylene(&self) -> f64 {
        let t = self.t;
        let tr = t / 616.168;
        let rhor = self.rhomolar / 1000.0 / 2.69392;
        let (a0, b0, c0) = (-1.4933, 473.2, -57033.0);
        let ln_seta = a0 + b0 / t + c0 / (t * t);
        let eta0 = 0.22005 * t.sqrt() / ln_seta.dexp();
        let (a1, b1, c1) = (13.2814, -10862.4, 1664060.0);
        let rho_mol_l = self.rhomolar / 1000.0;
        let eta1 = (a1 + b1 / t + c1 / (t * t)) * rho_mol_l;
        let sum1 = 122.919 * pw(rhor, 1.5) - 282.329 * pw(rhor, 2.0) + 279.348 * pw(rhor, 3.0)
            - 146.776 * pw(rhor, 4.0)
            + 28.361 * pw(rhor, 5.0)
            - 0.004585 * pw(rhor, 11.0);
        let sum2 =
            15.337 * pw(rhor, 1.5) - 0.0004382 * pw(rhor, 11.0) + 0.00002307 * pw(rhor, 15.0);
        let deta = pw(rhor, 2.0 / 3.0) * (sum1 + 1.0 / tr.sqrt() * sum2);
        (eta0 + eta1 + deta) / 1e6
    }

    fn viscosity_chung(&self) -> Result<f64> {
        let data = self.td().visc_chung.as_ref().unwrap();
        let a0 = [
            0.0, 6.32402, 0.12102e-2, 5.28346, 6.62263, 19.74540, -1.89992, 24.27450, 0.79716,
            -0.23816, 0.68629e-1,
        ];
        let a1 = [
            0.0,
            50.41190,
            -0.11536e-2,
            254.20900,
            38.09570,
            7.63034,
            -12.53670,
            3.44945,
            1.11764,
            0.67695e-1,
            0.34793,
        ];
        let a2 = [
            0.0,
            -51.68010,
            -0.62571e-2,
            -168.48100,
            -8.46414,
            -14.35440,
            4.98529,
            -11.29130,
            0.12348e-1,
            -0.81630,
            0.59256,
        ];
        let a3 = [
            0.0, 1189.02000, 0.37283e-1, 3898.27000, 31.41780, 31.52670, -18.15070, 69.34660,
            -4.11661, 4.02528, -0.72663,
        ];
        let vc = 1.0 / (data.rhomolar_critical / 1e6);
        let acentric = data.acentric;
        let m_gmol = data.molar_mass * 1000.0;
        let tc = data.t_critical;
        let mu_d = data.dipole_moment_d;
        let kappa = 0.0;
        let mu_r = 131.3 * mu_d / (vc * tc).sqrt();
        let mut a = [0.0; 11];
        for i in 1..=10 {
            a[i] = a0[i] + a1[i] * acentric + a2[i] * pw(mu_r, 4.0) + a3[i] * kappa;
        }
        let f_c = 1.0 - 0.2756 * acentric + 0.059035 * pw(mu_r, 4.0) + kappa;
        let eps_k = tc / 1.2593;
        let rho_molcm3 = self.rhomolar / 1e6;
        let t = self.t;
        let tstar = t / eps_k;
        let om = 1.16145 * pw(tstar, -0.14874)
            + 0.52487 * (-0.77320 * tstar).dexp()
            + 2.16178 * (-2.43787 * tstar).dexp()
            - 6.435e-4 * pw(tstar, 0.14874) * (18.0323 * pw(tstar, -0.76830) - 7.27371).dsin();
        let eta0_p = 4.0785e-5 * (m_gmol * t).sqrt() / (pw(vc, 2.0 / 3.0) * om) * f_c;
        let y = rho_molcm3 * vc / 6.0;
        let g1 = (1.0 - 0.5 * y) / pw(1.0 - y, 3.0);
        let g2 =
            (a[1] * (1.0 - (-a[4] * y).dexp()) / y + a[2] * g1 * (a[5] * y).dexp() + a[3] * g1)
                / (a[1] * a[4] + a[2] + a[3]);
        let eta_k = eta0_p * (1.0 / g2 + a[6] * y);
        let eta_p = (36.344e-6 * (m_gmol * tc).sqrt() / pw(vc, 2.0 / 3.0))
            * a[7]
            * pw(y, 2.0)
            * g2
            * (a[8] + a[9] / tstar + a[10] / pw(tstar, 2.0)).dexp();
        Ok((eta_k + eta_p) / 10.0)
    }

    fn viscosity_rhosr(&mut self) -> Result<f64> {
        let fluid = self.fluid.clone();
        let data = fluid.transport.visc_rhosr.as_ref().unwrap();
        let eta_dilute = self.viscosity_dilute_kinetic_theory();
        let ar = *self.ar();
        let x = self.rhomolar * self.r() * (self.tau * ar.dalphar_dtau - ar.alphar)
            / data.rhosr_critical;
        let psi_liq = 1.0 / (1.0 + (-100.0 * (x - 2.0)).dexp());
        let cl = &data.c_liq;
        let cv = &data.c_vap;
        let f_liq = cl[0] + x * (cl[1] + x * (cl[2] + x * (cl[3])));
        let f_vap = cv[0] + x * (cv[1] + x * (cv[2] + x * (cv[3])));
        let etastar_ref = (psi_liq * f_liq + (1.0 - psi_liq) * f_vap).dexp();
        let etastar_fluid = 1.0 + data.c * (etastar_ref - 1.0);
        Ok(etastar_fluid * eta_dilute)
    }

    /// The conformal state (T0, ρ0) of the reference fluid, from the
    /// critical-ratio guess T0 = T Tc0/Tc, ρ0 = ρ ρc0/ρc in `t0`, `rho0`.
    ///
    /// With `ecs.refprop` set, the guess is kept (θ = φ = 1) where ρ < ρc
    /// and the corresponding-states pressure of the reference fluid,
    /// p ρc0 Tc0/(ρc Tc), is below 1.1 pc0. NISTIR 8209 does not state this
    /// rule. It reproduces REFPROP 10's output for nitrous oxide: the NIST
    /// Chemistry WebBook (SRD 69, the REFPROP 10 models) agrees with the exact
    /// conformal state to 1e-7 on the liquid side and with θ = φ = 1 to 1e-7
    /// on the vapor side, and the switch lies at ρ = ρc within 0.1 % and at
    /// 8.4130–8.4135 MPa on the 318–500 K isotherms (1.1 pc0 ρc Tc/(ρc0 Tc0)
    /// = 8.4132 MPa). The exact solver also fails in the dilute gas, where
    /// both conditions of the residual nearly vanish. The switch makes μ and
    /// k discontinuous above Tc: across ρc by up to 5.3 % and 4.3 %, across
    /// 8.41 MPa by up to 4.9 % and 1.4 % (`tests/n2o_transport.rs`).
    fn ecs_conformal_state(
        &mut self,
        ecs: &Ecs,
        rf: &mut Core,
        t0: &mut f64,
        rho0: &mut f64,
    ) -> Result<()> {
        if let Some(c) = ecs.refprop {
            let (tc0, rhoc0) = (rf.fluid.t_critical(), rf.fluid.rhomolar_critical());
            let p = self.calc_pressure_nocache(self.t, self.rhomolar);
            let p0 = p * (rhoc0 / c.rhomolar_c) * (tc0 / c.t_c);
            if self.rhomolar < c.rhomolar_c && p0 < 1.1 * rf.fluid.p_critical() {
                rf.specify_phase(Phase::Gas);
                return Ok(());
            }
        }
        self.conformal_state_solver(rf, t0, rho0)
    }

    fn conformal_state_solver(
        &mut self,
        rf: &mut Core,
        t0: &mut f64,
        rho0: &mut f64,
    ) -> Result<()> {
        let mut iter = 0;
        let mut resid;
        let alphar = self.ar().alphar;
        let z = 1.0 + self.delta * self.ar().dalphar_ddelta;
        rf.specify_phase(Phase::Gas);
        rf.update_dmolar_t_direct(*rho0, *t0)?;
        loop {
            let dtau_dt = -rf.fluid.t_critical() / (*t0 * *t0);
            let ddelta_drho = 1.0 / rf.fluid.rhomolar_critical();
            let a = *rf.ar();
            let r = [a.alphar - alphar, (1.0 + rf.delta * a.dalphar_ddelta) - z];
            let j = [
                [a.dalphar_dtau * dtau_dt, a.dalphar_ddelta * ddelta_drho],
                [
                    rf.delta * a.d2alphar_ddelta_dtau * dtau_dt,
                    (rf.delta * a.d2alphar_ddelta2 + a.dalphar_ddelta) * ddelta_drho,
                ],
            ];
            let v = colpiv_qr_solve2(j, [-r[0], -r[1]]);
            let mut good = false;
            let (t_init, rho_init) = (rf.t, rf.rhomolar);
            let resid_old = (pow2(r[0]) + pow2(r[1])).sqrt();
            resid = HUGE;
            let mut frac = 1.0;
            while frac > 0.001 {
                let t_new = t_init + frac * v[0];
                let rho_new = rho_init + frac * v[1];
                if rf.update_dmolar_t_direct(rho_new, t_new).is_ok() {
                    let a2 = *rf.ar();
                    resid = (pow2(a2.alphar - alphar)
                        + pow2((1.0 + rf.delta * a2.dalphar_ddelta) - z))
                    .sqrt();
                    if resid <= resid_old {
                        good = true;
                        *t0 = t_new;
                        *rho0 = rho_new;
                        break;
                    }
                }
                frac /= 2.0;
            }
            if !good {
                return Err(value_err!("Not able to get a solution"));
            }
            iter += 1;
            if iter > 50 {
                return Err(value_err!(
                    "conformal_state_solver took too many iterations; residual is {resid}; prior was {resid_old}"
                ));
            }
            if resid.abs() <= 1e-9 {
                break;
            }
        }
        Ok(())
    }

    fn viscosity_ecs(&mut self, rf: &mut Core) -> Result<f64> {
        let fluid = self.fluid.clone();
        let ecs = fluid.transport.visc_ecs.as_ref().unwrap();
        let (m, m0) = (self.mm(), rf.mm());
        let (tc, rhoc) = match ecs.refprop {
            Some(c) => (c.t_c, c.rhomolar_c),
            None => (fluid.t_critical(), fluid.rhomolar_critical()),
        };
        let tc0 = rf.fluid.t_critical();
        let rhoc0 = rf.fluid.rhomolar_critical();
        let mut psi = 0.0;
        for i in 0..ecs.psi_a.len() {
            psi += ecs.psi_a[i] * pw(self.rhomolar / ecs.psi_rhomolar_reducing, ecs.psi_t[i]);
        }
        let eta_dilute = self.viscosity_dilute_kinetic_theory();
        let f = tc / tc0 * 1.0;
        let h = rhoc0 / rhoc * 1.0;
        let mut t0 = self.t / f;
        let mut rho0 = self.rhomolar * h;
        rf.specify_phase(Phase::Gas);
        self.ecs_conformal_state(ecs, rf, &mut t0, &mut rho0)?;
        rf.update_dmolar_t_direct(rho0 * psi, t0)?;
        let f = self.t / t0;
        let h = rho0 / self.rhomolar;
        let dil = rf.viscosity_dilute()?;
        let (i, r) = rf.viscosity_background(dil)?;
        let eta_resid = i + r;
        let f_eta = f.sqrt() * pw(h, -(2.0 / 3.0)) * (m / m0).sqrt();
        Ok(eta_dilute + eta_resid * f_eta)
    }

    // ------------------------------------------------------------------
    // Thermal conductivity
    // ------------------------------------------------------------------

    pub(crate) fn calc_conductivity(&mut self) -> Result<f64> {
        let fluid = self.fluid.clone();
        let td = &fluid.transport;
        if !td.conductivity_model_provided {
            return Err(HeosError::NoModel(
                "Thermal conductivity model is not available for this fluid".into(),
            ));
        }
        if let Some(ecs) = &td.cond_ecs {
            let reff = Fluid::by_name(&ecs.reference_fluid)?;
            let mut rc = Core::new(reff);
            return self.conductivity_ecs(&mut rc);
        }
        if let Some(h) = td.cond_hardcoded {
            return match h {
                CondHardcoded::Water => self.conductivity_water(),
                CondHardcoded::HeavyWater => Ok(self.conductivity_heavywater()),
                CondHardcoded::R23 => Ok(self.conductivity_r23()),
                CondHardcoded::Helium => self.conductivity_helium(),
                CondHardcoded::Methane => self.conductivity_methane(),
            };
        }
        let t = self.t;
        let dilute = match &td.cond_dilute {
            CondDilute::RatioPolynomials {
                a,
                b,
                n,
                m,
                t_reducing,
            } => {
                let tr = t / t_reducing;
                let (mut s1, mut s2) = (0.0, 0.0);
                for i in 0..a.len() {
                    s1 += a[i] * pw(tr, n[i]);
                }
                for i in 0..b.len() {
                    s2 += b[i] * pw(tr, m[i]);
                }
                s1 / s2
            }
            CondDilute::Eta0AndPoly { a, t: tt } => {
                let eta0 = self.viscosity_dilute()? * 1e6;
                let mut s = a[0] * eta0;
                for i in 1..a.len() {
                    s += a[i] * pw(self.tau, tt[i]);
                }
                s
            }
            CondDilute::Co2 => {
                let e_k = 251.196;
                let b = [
                    0.4226159, 0.6280115, -0.5387661, 0.6735941, 0.0, 0.0, -0.4362677, 0.2255388,
                ];
                let c = [0.0, 2.387869e-2, 4.350794, -10.33404, 7.981590, -1.940558];
                let mut s = 0.0;
                for (i, ci) in c.iter().enumerate().skip(1) {
                    s += ci * pw(t / 100.0, 2.0 - i as f64);
                }
                let cint_k = 1.0 + (-183.5 / t).dexp() * s;
                let r = (2.0 / 5.0 * cint_k).sqrt();
                let tstar = t / e_k;
                let mut s = 0.0;
                for (i, bi) in b.iter().enumerate() {
                    s += bi / pw(tstar, i as f64);
                }
                0.475598e-3 * t.sqrt() * (1.0 + r * r) / s
            }
            CondDilute::Co2Huber => {
                let tau = self.tau;
                let l = [0.0151874307, 0.0280674040, 0.0228564190, -0.00741624210];
                pw(tau, -0.5)
                    / (l[0] + l[1] * tau + l[2] * pw(tau, 2.0) + l[3] * pw(tau, 3.0))
                    / 1000.0
            }
            CondDilute::Ethane => {
                let tau = 305.33 / t;
                let tstar = t / 245.0;
                let fint = 1.7104147 - 0.6936482 / tstar;
                let d2a0 = self.a0(2, 0)?;
                0.276505e-3
                    * (self.viscosity_dilute()? * 1e6)
                    * (3.75 - fint * (tau * tau * d2a0 + 1.5))
            }
            CondDilute::None => 0.0,
            CondDilute::NotSet => {
                return Err(value_err!(
                    "dilute conductivity type [6] is invalid for fluid {}",
                    fluid.name
                ));
            }
        };
        let residual = self.conductivity_background()?;
        let critical = match &td.cond_critical {
            CondCritical::OlchowySengers => self.conductivity_critical_os()?,
            CondCritical::R123 => {
                let (a13, a14, a15) = (0.486742e-2, -100.0, -7.08535);
                a13 * (a14 * pw(self.tau - 1.0, 4.0) + a15 * pw(self.delta - 1.0, 2.0)).dexp()
            }
            CondCritical::Ammonia => self.conductivity_critical_ammonia(),
            CondCritical::None => 0.0,
            CondCritical::Co2Scalabrin => self.conductivity_critical_co2(),
            CondCritical::NotSet => {
                return Err(value_err!(
                    "critical conductivity type is invalid for fluid {}",
                    fluid.name
                ));
            }
        };
        Ok(dilute + 0.0 + residual + critical)
    }

    fn conductivity_background(&mut self) -> Result<f64> {
        let fluid = self.fluid.clone();
        Ok(match &fluid.transport.cond_residual {
            CondResidual::Polynomial {
                b,
                t,
                d,
                t_reducing,
                rhomass_reducing,
            } => {
                let tau = t_reducing / self.t;
                let delta = self.rhomolar * self.mm() / rhomass_reducing;
                let mut s = 0.0;
                for i in 0..b.len() {
                    s += b[i] * pw(tau, t[i]) * pw(delta, d[i]);
                }
                s
            }
            CondResidual::PolynomialExponential { a, t, d, gamma, l } => {
                let (tau, delta) = (self.tau, self.delta);
                let mut s = 0.0;
                for i in 0..a.len() {
                    s += a[i]
                        * pw(tau, t[i])
                        * pw(delta, d[i])
                        * (-gamma[i] * pw(delta, l[i])).dexp();
                }
                s
            }
            _ => {
                return Err(value_err!(
                    "residual conductivity type is invalid for fluid {}",
                    fluid.name
                ));
            }
        })
    }

    fn conductivity_critical_os(&mut self) -> Result<f64> {
        let fluid = self.fluid.clone();
        let d = &fluid.transport.olchowy_sengers;
        let red = fluid.eos.reduce;
        let (tc, rhoc, pcrit) = (red.t, red.rhomolar, red.p);
        let tref = if valid(d.t_ref) { d.t_ref } else { 1.5 * tc };
        let delta = self.delta;
        let ar = *self.ar();
        let dp_drho = self.r()
            * self.t
            * (1.0 + 2.0 * delta * ar.dalphar_ddelta + delta * delta * ar.d2alphar_ddelta2);
        let x = pcrit / pw(rhoc, 2.0) * self.rhomolar / dp_drho;
        let tau_ref = tc / tref;
        let arr = self.alphar_nocache(tau_ref, delta);
        let dp_drho_ref = self.r()
            * tref
            * (1.0 + 2.0 * delta * arr.dalphar_ddelta + delta * delta * arr.d2alphar_ddelta2);
        let xref = pcrit / pw(rhoc, 2.0) * self.rhomolar / dp_drho_ref * tref / self.t;
        let num = x - xref;
        if num < DBL_EPSILON * 10.0 {
            return Ok(0.0);
        }
        let zeta = d.zeta0 * pw(num / d.big_gamma, d.nu / d.gamma);
        let cp = self.cpmolar()?;
        let cv = self.cvmolar()?;
        let mu = match self.c.viscosity {
            Some(v) => v,
            None => {
                let v = self.calc_viscosity()?;
                self.c.viscosity = Some(v);
                v
            }
        };
        let qd = d.qd;
        let om = 2.0 / PI * ((cp - cv) / cp * (zeta * qd).datan() + cv / cp * (zeta * qd));
        let om0 = 2.0 / PI
            * (1.0
                - (-1.0
                    / (1.0 / (qd * zeta) + 1.0 / 3.0 * (zeta * qd) * (zeta * qd) / delta / delta))
                    .dexp());
        Ok(self.rhomolar * cp * d.r0 * d.k * self.t / (6.0 * PI * mu * zeta) * (om - om0))
    }

    fn conductivity_critical_co2(&self) -> f64 {
        let nc = 0.775547504e-3 * 4.81384;
        let tr = self.t / 304.1282;
        let rhor = self.rhomolar * self.mm() / 467.6;
        let a = [
            0.0, 3.0, 6.70697, 0.94604, 0.30, 0.30, 0.39751, 0.33791, 0.77963, 0.79857, 0.90, 0.02,
            0.20,
        ];
        let alpha = 1.0 - a[10] * (1.0 + a[11] * pw(pw(1.0 - tr, 2.0), a[12])).dacosh();
        let numer = rhor
            * (-pw(rhor, a[1]) / a[1] - pw(a[2] * (tr - 1.0), 2.0) - pw(a[3] * (rhor - 1.0), 2.0))
                .dexp();
        let braced = (1.0 - 1.0 / tr) + a[4] * pw(pw(rhor - 1.0, 2.0), 0.5 / a[5]);
        let denom = pw(
            pw(pw(braced, 2.0), a[6]) + pw(pw(a[7] * (rhor - alpha), 2.0), a[8]),
            a[9],
        );
        nc * numer / denom
    }

    // CoolProp writes π as the literal 3.141592654 here; kept for parity.
    #[allow(clippy::approx_constant)]
    fn conductivity_critical_ammonia(&self) -> f64 {
        let t = self.t;
        let (tc, rhoc) = (405.4, 235.0);
        let (lambda, nu, gamma, delta, zeta_0_plus, a_zeta, gamma_0_plus) =
            (1.2, 0.63, 1.24, 0.50, 1.34e-10, 1.0, 0.423e-8);
        let (pi, k_b) = (3.141592654, 1.3806504e-23);
        let rho = self.rhomolar * self.mm();
        let tt = ((t - tc) / tc).abs();
        let a_chi = a_zeta / 0.7;
        let eta_b = (2.60 + 1.6 * tt) * 1e-5;
        let dpdt = (2.18 - 0.12 / (17.8 * tt).dexp()) * 1e5;
        let x_t = 0.61 * rhoc + 16.5 * tt.dln();
        let dli = lambda * (k_b * t * t)
            / (6.0 * pi * eta_b * (zeta_0_plus * pw(tt, -nu) * (1.0 + a_zeta * pw(tt, delta))))
            * dpdt
            * dpdt
            * gamma_0_plus
            * pw(tt, -gamma)
            * (1.0 + a_chi * pw(tt, delta));
        let dlid = dli * (-36.0 * tt * tt).dexp();
        if rho < 0.6 * rhoc {
            dlid * (x_t * x_t) / (x_t * x_t + pow_int(0.6 * rhoc - 0.96 * rhoc, 2))
                * pow_int(rho, 2)
                / pow_int(0.6 * rhoc, 2)
        } else {
            dlid * (x_t * x_t) / (x_t * x_t + pow_int(rho - 0.96 * rhoc, 2))
        }
    }

    // CoolProp writes π as the literal 3.141592654 here; kept for parity.
    #[allow(clippy::approx_constant)]
    fn conductivity_water(&mut self) -> Result<f64> {
        let l = [
            [
                1.60397357,
                -0.646013523,
                0.111443906,
                0.102997357,
                -0.0504123634,
                0.00609859258,
            ],
            [
                2.33771842,
                -2.78843778,
                1.53616167,
                -0.463045512,
                0.0832827019,
                -0.00719201245,
            ],
            [
                2.19650529,
                -4.54580785,
                3.55777244,
                -1.40944978,
                0.275418278,
                -0.0205938816,
            ],
            [
                -1.21051378,
                1.60812989,
                -0.621178141,
                0.0716373224,
                0.0,
                0.0,
            ],
            [
                -2.7203370,
                4.57586331,
                -3.18369245,
                1.1168348,
                -0.19268305,
                0.012913842,
            ],
        ];
        let (tstar, rhostar, pstar, lambdastar, mustar) = (647.096, 322.0, 22064000.0, 1e-3, 1e-6);
        let r = 461.51805;
        let tbar = self.t / tstar;
        let rhobar = self.rhomolar * self.mm() / rhostar;
        let l0 = tbar.sqrt()
            / (2.443221e-3 + 1.323095e-2 / tbar + 6.770357e-3 / pw(tbar, 2.0)
                - 3.454586e-3 / pw(tbar, 3.0)
                + 4.096266e-4 / pw(tbar, 4.0));
        let mut sum = 0.0;
        for (i, row) in l.iter().enumerate() {
            for (j, lij) in row.iter().enumerate() {
                sum += lij * pow_int(1.0 / tbar - 1.0, i as i32) * pow_int(rhobar - 1.0, j as i32);
            }
        }
        let l1 = (rhobar * sum).dexp();
        let (nu, big_gamma, gamma, xi_0, lambda_0, tr_bar, qd_bar, pi) = (
            0.630,
            177.8514,
            1.239,
            0.13,
            0.06,
            1.5,
            1.0 / 0.4,
            3.141592654,
        );
        let delta = self.delta;
        let ar = *self.ar();
        let drhodp = 1.0
            / (r * self.t
                * (1.0 + 2.0 * rhobar * ar.dalphar_ddelta + rhobar * rhobar * ar.d2alphar_ddelta2));
        let drhobar_dpbar = pstar / rhostar * drhodp;
        let arr = self.alphar_nocache(1.0 / tr_bar, delta);
        let drhodp_tr = 1.0
            / (r * tr_bar
                * tstar
                * (1.0 + 2.0 * rhobar * arr.dalphar_ddelta + delta * delta * arr.d2alphar_ddelta2));
        let drhobar_dpbar_tr = pstar / rhostar * drhodp_tr;
        let cp = self.cpmolar()? / self.mm();
        let cv = self.cvmolar()? / self.mm();
        let cpbar = cp / r;
        let mu = match self.c.viscosity {
            Some(v) => v,
            None => {
                let v = self.calc_viscosity()?;
                self.c.viscosity = Some(v);
                v
            }
        };
        let mubar = mu / mustar;
        let dchi = rhobar * (drhobar_dpbar - drhobar_dpbar_tr * tr_bar / tbar);
        let xi = if dchi < 0.0 {
            0.0
        } else {
            xi_0 * pw(dchi / lambda_0, nu / gamma)
        };
        let y = qd_bar * xi;
        let kappa = cp / cv;
        let z = if y < 1.2e-7 {
            0.0
        } else {
            2.0 / (pi * y)
                * (((1.0 - 1.0 / kappa) * y.datan() + y / kappa)
                    - (1.0 - (-1.0 / (1.0 / y + y * y / 3.0 / rhobar / rhobar)).dexp()))
        };
        let l2 = big_gamma * rhobar * cpbar * tbar / mubar * z;
        Ok((l0 * l1 + l2) * lambdastar)
    }

    fn conductivity_heavywater(&self) -> f64 {
        let tbar = self.t / 643.847;
        let rhobar = self.rhomolar * self.mm() / 358.0;
        let a = [1.00000, 37.3223, 22.5485, 13.0465, 0.0, -2.60735];
        let lambda0 = a[0]
            + a[1] * tbar
            + a[2] * pow2(tbar)
            + a[3] * pow3(tbar)
            + a[4] * pow4(tbar)
            + a[5] * (tbar * tbar * tbar * tbar * tbar);
        let be = -2.506;
        let b = [-167.310, 483.656, -191.039, 73.0358, -7.57467];
        let dl = b[0] * (1.0 - (be * rhobar).dexp())
            + b[1] * rhobar
            + b[2] * pow2(rhobar)
            + b[3] * pow3(rhobar)
            + b[4] * pow4(rhobar);
        let f1 = (0.144847 * tbar + -5.64493 * pow2(tbar)).dexp();
        let f2 = (-2.80000 * pow2(rhobar - 1.0)).dexp()
            - 0.080738543 * (-17.9430 * pow2(rhobar - 0.125698)).dexp();
        let tau = tbar / ((tbar - 1.1).abs() + 1.1);
        let f3 = 1.0 + (60.0 * (tau - 1.0) + 20.0).dexp();
        let f4 = 1.0 + (100.0 * (tau - 1.0) + 15.0).dexp();
        let dlc = 35429.6 * f1 * f2 * (1.0 + pow2(f2) * (5000.0e6 * pow4(f1) / f3 + 3.5 * f2 / f4));
        let dll = -741.112 * pw(f1, 1.2) * (1.0 - (-pw(rhobar / 2.5, 10.0)).dexp());
        (lambda0 + dl + dlc + dll) * 0.742128e-3
    }

    fn conductivity_r23(&self) -> f64 {
        let (b1, b2, c1, c2, dgstar, rho_l, rhocbar, dmax, ru, tc) = (
            -2.5370, 0.05366, 0.94215, 0.14914, 2508.58, 68.345, 7.5114, 25.0, 8.31451, 299.2793,
        );
        let t = self.t;
        let l_dg = b1 + b2 * t;
        let rhobar = self.rhomolar / 1000.0;
        let l_l = c2 * (rho_l * rho_l) / (rho_l - rhobar)
            * t.sqrt()
            * (rhobar / (rho_l - rhobar) * dgstar / (ru * t)).dexp();
        let chi = rhobar - rhocbar;
        let tau = t - tc;
        let dlc = 4.0 * dmax / ((chi.dexp() + (-chi).dexp()) * (tau.dexp() + (-tau).dexp()));
        (pw((rho_l - rhobar) / rho_l, c1) * l_dg + pw(rhobar / rho_l, c1) * l_l + dlc) / 1e3
    }

    fn conductivity_helium(&mut self) -> Result<f64> {
        let rhoc = 68.0;
        let t = self.t;
        let rho = self.rhomolar * self.mm();
        let summer = 3.739232544 / t - 2.620316969e1 / t / t + 5.982252246e1 / t / t / t
            - 4.926397634e1 / t / t / t / t;
        let lambda_0 = 2.7870034e-3 * pw(t, 7.034007057e-1) * summer.dexp();
        let c = [
            1.862970530e-4,
            -7.275964435e-7,
            -1.427549651e-4,
            3.290833592e-5,
            -5.213335363e-8,
            4.492659933e-8,
            -5.924416513e-9,
            7.087321137e-6,
            -6.013335678e-6,
            8.067145814e-7,
            3.995125013e-7,
        ];
        let lambda_e = (c[0] + c[1] * t + c[2] * pw(t, 1.0 / 3.0) + c[3] * pw(t, 2.0 / 3.0)) * rho
            + (c[4] + c[5] * pw(t, 1.0 / 3.0) + c[6] * pw(t, 2.0 / 3.0)) * rho * rho * rho
            + (c[7] + c[8] * pw(t, 1.0 / 3.0) + c[9] * pw(t, 2.0 / 3.0) + c[10] / t)
                * rho
                * rho
                * (rho / rhoc).dln();
        let mut lambda_c = 0.0;
        if 3.5 < t && t < 12.0 {
            let (x0, e1, e2, beta, gamma, delta, rhoc_crit, tc, pc) = (
                0.392, 2.8461, 0.27156, 0.3554, 1.1743, 4.304, 69.158, 5.18992, 2.2746e5,
            );
            let dt = (1.0 - t / tc).abs();
            let drho = (1.0 - rho / rhoc_crit).abs();
            let eta = match self.c.viscosity {
                Some(v) => v,
                None => {
                    let v = self.calc_viscosity()?;
                    self.c.viscosity = Some(v);
                    v
                }
            };
            let k_t = 1.0 / self.rhomolar
                * self.first_partial_deriv(Param::Dmolar, Param::P, Param::T)?;
            let dpdt = self.first_partial_deriv(Param::P, Param::T, Param::Dmolar)?;
            let w = pw(dt / 0.2, 2.0) + pw(drho / 0.25, 2.0);
            let k_tbar = if w > 1.0 {
                k_t
            } else {
                let x = pw(dt / drho, 1.0 / beta);
                let h = e1
                    * (1.0 + x / x0)
                    * pw(
                        1.0 + e2 * pw(1.0 + x / x0, 2.0 / beta),
                        (gamma - 1.0) / (2.0 * beta),
                    );
                let dhdx = e1
                    * (e2
                        * pw((x + x0) / x0, 2.0 / beta)
                        * (gamma - 1.0)
                        * pw(
                            e2 * pw((x + x0) / x0, 2.0 / beta) + 1.0,
                            (1.0 / 2.0) * (gamma - 1.0) / beta,
                        )
                        + pw(beta, 2.0)
                            * pw(
                                e2 * pw((x + x0) / x0, 2.0 / beta) + 1.0,
                                (1.0 / 2.0) * (2.0 * beta + gamma - 1.0) / beta,
                            ))
                    / (pw(beta, 2.0) * x0 * (e2 * pw((x + x0) / x0, 2.0 / beta) + 1.0));
                let rhs = pw(drho, delta - 1.0) * (delta * h - x / beta * dhdx);
                let k_tprime = 1.0 / (rhs * pw(rho / rhoc_crit, 2.0) * pc);
                w * k_t + (1.0 - w) * k_tprime
            };
            lambda_c = 3.4685233e-17 * 3.726229668 * k_tbar.sqrt() * pw(t, 2.0) / rho / eta
                * pw(dpdt, 2.0)
                * (-18.66 * pw(dt, 2.0) - 4.25 * pw(drho, 4.0)).dexp();
        }
        Ok(lambda_0 + lambda_e + lambda_c)
    }

    fn conductivity_methane(&mut self) -> Result<f64> {
        let delta = self.rhomolar / 10139.0;
        let tau = 190.55 / self.t;
        let c = [
            0.0,
            -3.0328138281,
            16.918880086,
            -37.189364917,
            41.288861858,
            -24.615921140,
            8.9488430959,
            -1.8739245042,
            0.20966101390,
            -9.6570437074e-3,
        ];
        let mut om = 0.0;
        let t = self.t / 174.0;
        for (i, ci) in c.iter().enumerate().skip(1) {
            om += ci * pw(t, (i as f64 - 1.0) / 3.0 - 1.0);
        }
        let eta_dilute = 10.50 * t.sqrt() * om;
        let re = [0.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 1.0, 1.0];
        let se = [0.0, 0.0, 1.0, 0.0, 1.0, 1.5, 0.0, 2.0, 0.0, 1.0, 0.0, 1.0];
        let ge = [
            0.0,
            0.41250137,
            -0.14390912,
            0.10366993,
            0.40287464,
            -0.24903524,
            -0.12953131,
            0.06575776,
            0.02566628,
            -0.03716526,
            -0.38798341,
            0.03533815,
        ];
        let (mut s1, mut s2) = (0.0, 0.0);
        for i in 1..=9 {
            s1 += ge[i] * pw(delta, re[i]) * pw(tau, se[i]);
        }
        for i in 10..=11 {
            s2 += ge[i] * pw(delta, re[i]) * pw(tau, se[i]);
        }
        let eta_residual = 12.149 * s1 / (1.0 + s2);
        let eta = eta_residual + eta_dilute;
        let f_int = 1.458850 - 0.4377162 / t;
        let d2a0 = self.a0(2, 0)?;
        let lambda_dilute = 0.51828 * eta_dilute * (3.75 - f_int * (pow2(self.tau) * d2a0 + 1.5));
        let rl = [0.0, 1.0, 3.0, 4.0, 4.0, 5.0, 5.0, 2.0];
        let sl = [0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0];
        let jl = [
            0.0,
            2.4149207,
            0.55166331,
            -0.52837734,
            0.073809553,
            0.24465507,
            -0.047613626,
            1.5554612,
        ];
        let mut s = 0.0;
        for i in 1..=6 {
            s += jl[i] * pw(delta, rl[i]) * pw(tau, sl[i]);
        }
        let mut delta_sigma_star = 1.0;
        if self.t < self.fluid.t_critical() && self.rhomolar < self.fluid.rhomolar_critical() {
            delta_sigma_star =
                self.fluid.anc.rho_v.evaluate(self.t)? / self.fluid.rhomolar_critical();
        }
        let lambda_residual = 6.29638 * (s + jl[7] * pow2(delta) / delta_sigma_star);
        let tstar = 1.0 - 1.0 / tau;
        let rhostar = 1.0 - delta;
        let (f_t, f_rho, f_a) = (2.646, 2.678, -0.637);
        let f = (-f_t * tstar.abs().sqrt() - f_rho * pow2(rhostar) - f_a * rhostar).dexp();
        let ar = *self.ar();
        let chi = if tstar.abs() < 0.03 {
            if rhostar.abs() < 1e-16 {
                let (lam, gamma) = (0.0801, 1.190);
                lam * pw(tstar.abs(), -gamma)
            } else if rhostar.abs() < 0.03 {
                let (beta, w, s, e, a, b, r, q) =
                    (0.355, -1.401, -6.098, 0.287, 3.352, 0.732, 0.535, 0.1133);
                let om = w * tstar * pw(rhostar.abs(), -1.0 / beta);
                let mut theta = 1.0;
                if tstar < -pw(rhostar.abs(), -1.0 / beta) / s {
                    theta =
                        1.0 + e * pw(1.0 + s * tstar * pw(rhostar.abs(), -1.0 / beta), 2.0 * beta);
                }
                q * pw(rhostar.abs(), -a) * pw(theta, b) / (theta + om * (theta + r))
            } else {
                0.28631 * delta * tau
                    / (1.0 + 2.0 * delta * ar.dalphar_ddelta + pow2(delta) * ar.d2alphar_ddelta2)
            }
        } else {
            0.28631 * delta * tau
                / (1.0 + 2.0 * delta * ar.dalphar_ddelta + pow2(delta) * ar.d2alphar_ddelta2)
        };
        let lambda_critical = 91.855 / (eta * pow2(tau))
            * pow2(1.0 + delta * ar.dalphar_ddelta - delta * tau * ar.d2alphar_ddelta_dtau)
            * pw(chi, 0.4681)
            * f;
        Ok((lambda_dilute + lambda_residual + lambda_critical) * 0.001)
    }

    fn conductivity_ecs(&mut self, rf: &mut Core) -> Result<f64> {
        let fluid = self.fluid.clone();
        let ecs = fluid.transport.cond_ecs.as_ref().unwrap();
        let m = self.mm();
        let m_kmol = m * 1000.0;
        let m0 = rf.mm();
        let (tc, rhoc) = match ecs.refprop {
            Some(c) => (c.t_c, c.rhomolar_c),
            None => (fluid.t_critical(), fluid.rhomolar_critical()),
        };
        let tc0 = rf.fluid.t_critical();
        let rhoc0 = rf.fluid.rhomolar_critical();
        let r_u = self.r();
        let r = self.r() / self.mm();
        let r_kjkgk = r_u / m_kmol;
        let mut psi = 0.0;
        for i in 0..ecs.psi_a.len() {
            psi += ecs.psi_a[i] * pw(self.rhomolar / ecs.psi_rhomolar_reducing, ecs.psi_t[i]);
        }
        let mut fint = 0.0;
        for i in 0..ecs.f_int_a.len() {
            fint += ecs.f_int_a[i] * pw(self.t / ecs.f_int_t_reducing, ecs.f_int_t[i]);
        }
        let eta_dilute = self.viscosity_dilute_kinetic_theory() * 1e6;
        let cp0 = self.cp0molar()? / self.mm();
        let lambda_int = fint * eta_dilute * (cp0 - 2.5 * r) / 1e3;
        let lambda_dilute = 15.0e-3 / 4.0 * r_kjkgk * eta_dilute;
        let f = tc / tc0 * 1.0;
        let h = rhoc0 / rhoc * 1.0;
        let mut t0 = self.t / f;
        let mut rho0 = self.rhomolar * h;
        self.ecs_conformal_state(ecs, rf, &mut t0, &mut rho0)
            .map_err(|e| value_err!("Conformal state solver failed; error was {e}"))?;
        rf.update_dmolar_t_imposed(rho0 * psi, t0)?;
        let f = self.t / t0;
        let h = rho0 / self.rhomolar;
        let lambda_resid = rf.conductivity_background()?;
        let f_lambda = f.sqrt() * pw(h, -2.0 / 3.0) * (m0 / m).sqrt();
        let lambda_background = lambda_int + lambda_dilute + lambda_resid * f_lambda;
        let mut lambda_critical = self.conductivity_critical_os()?;
        // REFPROP 10's cap: the WebBook's near-critical nitrous oxide
        // conductivities equal twice the background to within 7e-4.
        if ecs.refprop.is_some() {
            lambda_critical = lambda_critical.min(lambda_background);
        }
        Ok(lambda_background + lambda_critical)
    }
}
