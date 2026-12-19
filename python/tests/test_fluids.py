from __future__ import annotations

import pytest

import openflume as of


def test_nitrogen_density_ideal_gas_limit():
    # N2 at 1 atm, 300 K is near-ideal: rho ≈ P·M/(R·T) = 101325·0.0280134/(8.314462618·300)
    # = 1.1380 kg/m³; compressibility Z ≈ 0.9997 at this state.
    rho = of.Fluid.real("Nitrogen").density(101325.0, 300.0)
    assert isinstance(rho, float)
    assert rho == pytest.approx(1.1380, rel=1e-3)


def test_vectorized_properties():
    n2 = of.Fluid.real("Nitrogen")
    values = n2.density([101325.0, 202650.0], 300.0)
    assert len(values) == 2
    assert values[1] == pytest.approx(2 * values[0], rel=2e-3)


def test_numpy_broadcasting():
    np = pytest.importorskip("numpy")
    P = np.array([1e5, 2e5, 3e5])[:, None]
    T = np.array([250.0, 300.0])[None, :]
    rho = of.Fluid.air().density(P, T)
    assert rho.shape == (3, 2)
    assert rho[0, 1] == pytest.approx(1e5 / (287.0 * 300.0), rel=1e-9)


def test_saturation_and_critical_point():
    o2 = of.Fluid.real("Oxygen")
    # Normal boiling point of O2 ≈ 90.19 K; critical point ≈ 154.58 K, 5.043 MPa.
    assert o2.saturation_temperature(101325.0) == pytest.approx(90.19, abs=0.05)
    assert o2.critical_temperature() == pytest.approx(154.58, abs=0.05)
    assert o2.critical_pressure() == pytest.approx(5.043e6, rel=1e-3)


def test_state_ph_returns_dicts():
    water = of.Fluid.real("Water")
    h = water.enthalpy_pq(101325.0, 0.5)
    state = water.state_ph(101325.0, h)
    assert isinstance(state, dict)
    assert 0.49 < state["quality"] < 0.51


def test_incompressible_constants():
    liq = of.Fluid.incompressible(rho=1140.0, mu=1.9e-4, cp=1700.0)
    assert liq.density(1e6, 90.0) == 1140.0
    assert liq.spec == {"model": "incompressible", "params": {"rho": 1140.0, "mu": 1.9e-4, "cp": 1700.0}}


def test_thermally_perfect_air_matches_cea():
    # NASA CEA 3.3.2 Mixture(["Air"]) at 1000 K: cp 1141.018494 J/(kg·K),
    # s(1 bar) 8136.538359 J/(kg·K); h is zero at 298.15 K.
    air = of.Fluid.thermally_perfect()
    assert air.cp(1e5, 1000.0) == pytest.approx(1141.018494, rel=1e-7)
    assert air.entropy(1e5, 1000.0) == pytest.approx(8136.538359, rel=1e-7)
    assert abs(air.enthalpy(1e5, 298.15)) < 1e-6
    assert air.spec == {"model": "thermallyPerfectGas", "params": {"fuelAirRatio": 0.0}}
    assert repr(of.Fluid.thermally_perfect(0.03)) == "Fluid.thermally_perfect(0.03)"


def test_unsupported_property():
    with pytest.raises(of.UnsupportedPropertyError):
        of.Fluid.water().entropy(1e5, 300.0)


def test_incomp_coolant_matches_the_library_and_rejects_frozen_states():
    # openflume_heos::IncompFluid MPG[0.4] at 2 bar, 300 K (CoolProp 7.2 INCOMP::MPG-40%).
    pg = of.Fluid.coolant("MPG", 0.4)
    assert pg.spec == {"model": "incompCoolant", "params": {"fluidName": "MPG", "concentration": 0.4}}
    assert abs(pg.density(2e5, 300.0) - 1028.300024) < 1e-5
    assert abs(pg.cp(2e5, 300.0) - 3728.798505) < 1e-5
    h = pg.enthalpy(2e5, 300.0)
    assert abs(pg.state_ph(2e5, h)["T"] - 300.0) < 1e-9
    assert repr(pg) == "Fluid.coolant('MPG', 0.4)"
    with pytest.raises(of.OpenFLUMEError):
        pg.density(2e5, 240.0)  # below the 252.6 K freezing point
    with pytest.raises(of.OpenFLUMEError):
        of.Fluid.coolant("MPG").density(2e5, 300.0)  # a solution needs a concentration


def test_incomp_catalogue():
    coolants = of.fluids(incomp=True)
    assert len(coolants) == 120
    mpg = next(e for e in coolants if e["name"] == "MPG")
    assert mpg["basis"] == "mass" and mpg["xMax"] == 0.6


def test_unknown_real_fluid():
    with pytest.raises(of.CoreError):
        of.Fluid.real("Unobtainium").density(1e5, 300.0)


def test_fluid_catalogue():
    all_fluids = of.fluids()
    names = {f["name"] for f in all_fluids}
    assert {"Nitrogen", "Oxygen", "Hydrogen", "Methane"} <= names
    curated = of.fluids(curated=True)
    assert 0 < len(curated) < len(all_fluids)


def test_combustion_tables():
    pairs = {p["propellants"]: p["bounds"] for p in of.combustion_propellants()}
    assert "lox-rp1" in pairs
    gas = of.combustion_gas("lox-rp1", 7e6, 2.6)
    # LOX/RP-1 at 7 MPa, O/F 2.6: CEA equilibrium T0 ≈ 3.6–3.7 kK, c* ≈ 1.8 km/s.
    assert 3400 < gas["state"]["T0"] < 3900
    assert 1700 < gas["state"]["cstar"] < 1900
    assert not gas["clampedPc"] and not gas["clampedOf"]


def test_real_fluid_backend_selection():
    # Default is the tabular backend; "heos" evaluates the EOS directly. Away from the
    # critical point the tables reproduce HEOS to ~1e-7 (docs/dev/tabular-backend.md).
    tab = of.Fluid.real("Nitrogen")
    heos = of.Fluid.real("Nitrogen", backend="heos")
    assert heos.params["backend"] == "heos"
    assert repr(heos) == "Fluid.real('Nitrogen', backend='heos')"
    for T in (90.0, 300.0):
        a, b = tab.density(1e6, T), heos.density(1e6, T)
        assert a == pytest.approx(b, rel=1e-6)
    with pytest.raises(of.OpenFLUMEError, match="backend"):
        of.Fluid.real("Nitrogen", backend="bogus").density(1e5, 300.0)
