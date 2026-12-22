from __future__ import annotations

import itertools
import math
import warnings

import pytest

import openflume as of


def test_examples_listed():
    names = of.examples()
    assert len(names) == 31
    assert "Tank blowdown" in names
    assert "Sanity: orifice hand-calc" in names


def test_examples_are_addressable_by_slug():
    assert of.example("tank-blowdown").name == "Tank blowdown"


def test_unknown_example():
    with pytest.raises(of.UnknownExampleError) as info:
        of.example("no such model")
    assert "Tank blowdown" in info.value.available
    assert isinstance(info.value, KeyError)


def test_orifice_matches_hand_calc():
    # Incompressible orifice: mdot = Cd·A·sqrt(2·rho·dP)
    #   = 0.6 · 1e-4 m² · sqrt(2 · 1000 kg/m³ · 1e5 Pa) = 0.8485 kg/s.
    net = of.example("Sanity: orifice hand-calc")
    assert net.validate() == []
    result = net.solve()
    assert isinstance(result, of.SteadyResult)
    assert result.converged
    expected = 0.6 * 1e-4 * math.sqrt(2 * 1000 * 1e5)
    assert result.branch("o")["mdot"] == pytest.approx(expected, rel=1e-6)
    assert result.node("in")["pressure"] == pytest.approx(200_000)


def test_glycol_loop_runs_and_its_coolant_is_assignable():
    net = of.example("glycol-coolant-loop")
    assert net.config["fluid"] == of.Fluid.coolant("MPG", 0.4).spec
    result = net.solve()
    assert result.converged
    # The plate takes 5 kW: Q = mdot * (h_plate - h_discharge), h from the same coolant model.
    pg = of.Fluid.coolant("MPG", 0.4)
    h = {n: pg.enthalpy(result.node(n)["pressure"], result.node(n)["temperature"]) for n in ("discharge", "plate")}
    assert result.branch("pump")["mdot"] * (h["plate"] - h["discharge"]) == pytest.approx(5000.0, rel=1e-5)
    # The solver's own energy closure: within its bound, against a throughput of ~4 x 5 kW.
    closure = result.energy_closure
    assert closure is not None and closure["bound"] == 1e-4
    assert closure["globalRelative"] <= closure["bound"]
    assert closure["worstNodeRelative"] <= closure["bound"]
    assert closure["scaleW"] == pytest.approx(20_000.0, rel=1e-2)
    # Swap in 30 % ethylene glycol by path, and by assigning the spec dict.
    meg = net.assign({"fluid.params.fluidName": "MEG", "fluid.params.concentration": 0.3})
    assert meg.validate() == []
    assert meg.solve().converged
    bad = net.copy()
    bad.config["fluid"] = of.Fluid.coolant("MEG").spec
    assert any("requires params.concentration" in e for e in bad.validate())


def test_steady_result_mapping_and_frames():
    result = of.example("Three-pipe junction").solve()
    assert result.converged and result.iterations > 0
    assert result["nodes"] is result.nodes  # raw mapping access
    assert set(result.branches) == {b["id"] for b in of.example("Three-pipe junction").config["branches"]}
    pd = pytest.importorskip("pandas")
    frame = result.nodes_frame()
    assert isinstance(frame, pd.DataFrame)
    assert "pressure" in frame.columns


def test_transient_blowdown_pressure_decays():
    net = of.example("Tank blowdown")
    net.settings["endTime"] = 1.0
    events = []
    result = net.solve(progress=events.append)
    assert isinstance(result, of.TransientResult)
    assert result.converged
    times = list(result.times)
    assert times[0] == 0.0 and times[-1] == pytest.approx(1.0)
    p = list(result.series("tank", "pressure"))
    assert len(p) == len(times)
    assert p[0] == pytest.approx(500_000)
    assert all(b < a for a, b in itertools.pairwise(p)), "tank pressure must fall monotonically"
    assert events and events[0]["kind"] == "transient"
    pytest.importorskip("pandas")
    frame = result.frame()
    assert frame["tank"]["pressure"].iloc[0] == pytest.approx(500_000)
    assert frame.index.name == "time"


def test_piston_tank_interface_histories():
    result = of.example("piston-tank-blowdown").solve()
    assert result.converged
    x = list(result.series("piston", "position"))
    assert x[0] == 0.0 and x[-1] == pytest.approx(0.39)
    assert result.interfaces["piston"]["bottomedOut"][-1] is True


def test_liquid_draw_feeds_saturated_liquid():
    net = of.example("n2o-self-pressurizing-feed")
    assert net.branch("feedLine")["draw"] == {"from": "liquid"}
    result = net.solve()
    assert result.converged
    quality = list(result.series("feedLine", "drawnQuality"))
    assert len(quality) == len(result.times)
    assert all(x == 0.0 for x in quality)
    enthalpy = list(result.series("feedLine", "drawnEnthalpy"))
    assert enthalpy[-1] < enthalpy[0]  # h_f falls with the tank pressure

    config = net.to_dict()
    for branch in config["branches"]:
        branch.pop("draw", None)
    mixed = of.Network.from_dict(config).solve()
    assert "drawnQuality" not in mixed.branches["feedLine"]
    assert mixed.series("injector", "mdot")[-1] < result.series("injector", "mdot")[-1]


def test_shaft_results_and_histories():
    steady = of.example("single-spool-gas-turbine-nasa-t-mats-maps").solve()
    assert steady.converged
    spool = steady.shafts["spool"]
    assert set(spool["memberTorques"]) == {"hpc", "hpt"}
    # Steady speed balance: net torque is small against either member torque.
    assert abs(spool["netTorque"]) < 1e-3 * abs(spool["memberTorques"]["hpt"])
    assert steady.newton_iterations > spool["iterations"]

    transient = of.example("cold-gas-turbopump-startup").solve()
    assert transient.converged
    (shaft_id,) = transient.shafts
    speed = list(transient.series(shaft_id, "speed"))
    assert len(speed) == len(transient.times)
    assert speed[-1] > speed[0]
    assert list(transient.series(shaft_id, "speed", kind="shafts")) == speed


def test_mode_override():
    net = of.example("Tank blowdown")
    steady = net.solve("steady")
    assert isinstance(steady, of.SteadyResult)
    assert net.mode == "transient"  # caller's config untouched


def test_mode_override_warns_what_it_leaves_out():
    net = of.example("electric-pump-feed-speed-ramp")
    expected = "solving this transient model in steady mode ignores its controllers"
    with pytest.warns(UserWarning, match=f"^{expected}$") as record:
        net.solve("steady")
    assert len(record) == 1
    assert record[0].filename == __file__  # attributed to the caller
    with pytest.warns(UserWarning, match=f"^{expected}$"):
        net.solve_steady()
    with pytest.warns(UserWarning, match=f"^{expected}$"):
        net.sweep({"settings.maxIterations": [1]}, mode="steady")
    with (
        pytest.warns(UserWarning, match="skips the transient-only checks of: internal node volumes"),
        pytest.raises(of.CoreError, match="endTime"),
    ):
        of.example("three-pipe-junction").solve("transient")
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        of.example("Tank blowdown").solve("steady")  # none of the transient-only features
        of.example("three-pipe-junction").solve()


def test_text_and_json_round_trip(tmp_path):
    net = of.example("Three-pipe junction")
    fn = net.save(tmp_path / "model.fn")
    assert fn.read_text(encoding="utf-8").startswith("// Fluid Network config v2")
    js = net.save(tmp_path / "model.json")
    a = of.load(fn).solve()
    b = of.load(js).solve()
    c = net.solve()
    for res in (a, b):
        for bid, flow in c.branches.items():
            assert res.branch(bid)["mdot"] == pytest.approx(flow["mdot"], rel=1e-12)


def test_parse_error_reports_lines():
    with pytest.raises(of.ParseError) as info:
        of.Network.from_text('// Fluid Network config v2\nnetwork "x" {\nbogus line\n}\n')
    assert info.value.errors
    assert any(e.get("line") is not None for e in info.value.errors)


def test_decode_error_has_code_and_path():
    cfg = of.example("Three-pipe junction").to_dict()
    cfg["meta"]["version"] = 99
    with pytest.raises(of.ConfigDecodeError) as info:
        of.validate(cfg)
    assert info.value.code == "unsupported-version"
    assert info.value.path == "meta.version"


def test_validation_error_on_solve():
    net = of.example("Three-pipe junction")
    net.config["branches"][0]["to"] = "missing-node"
    errors = net.validate()
    assert errors
    assert not net.is_valid
    with pytest.raises(of.ValidationError) as info:
        net.solve()
    assert info.value.errors == errors


def test_editing_live_config_changes_result():
    net = of.example("Sanity: orifice hand-calc")
    base = net.solve().branch("o")["mdot"]
    net.branch("o")["component"]["area"] *= 2
    assert net.solve().branch("o")["mdot"] == pytest.approx(2 * base, rel=1e-6)


@pytest.mark.parametrize("bad", [float("nan"), float("inf"), float("-inf")])
def test_nonfinite_numbers_are_rejected_not_silently_nulled(bad):
    # A non-finite float in the config is a decode error that names its path
    # and value; it must not become null or 0.
    net = of.example("Sanity: orifice hand-calc")
    net.branch("o")["component"]["area"] = bad
    with pytest.raises(of.ConfigDecodeError) as info:
        net.validate()
    assert info.value.path == "branches[0].component.area"
    assert info.value.code == "invalid-type"
    assert "finite" in str(info.value)


def test_transient_solver_settings_pass_through():
    # settings.closureFluidState / maxOuterIterations reach the core as-is:
    # valid values solve (and the outer-iteration diagnostics come back),
    # invalid ones are rejected by the core validator.
    net = of.example("Tank blowdown")
    net.settings["endTime"] = 0.2
    net.settings["closureFluidState"] = "lagged"
    net.settings["maxOuterIterations"] = 50
    result = net.solve()
    assert result.converged
    outers = result["stepOuterIterations"]
    assert len(outers) == len(result.times) - 1
    assert all(1 <= n <= 50 for n in outers)
    assert result["outerCapSteps"] == 0
    assert result.step_converged == [True] * (len(result.times) - 1)

    # An out-of-range number is a validation error ...
    net.settings["maxOuterIterations"] = 0
    errors = net.validate()
    assert any("settings.maxOuterIterations" in e for e in errors)
    # ... and an unknown enum value is rejected by the typed decoder, with its path.
    net.settings["maxOuterIterations"] = 50
    net.settings["closureFluidState"] = "sometimes"
    with pytest.raises(of.ConfigDecodeError) as info:
        net.validate()
    assert info.value.path == "settings.closureFluidState"


def test_backend_passthrough_in_config_and_solve():
    # params.backend in the config dict reaches the core unchanged, and solve(backend=...)
    # overrides it for every real fluid without editing the config.
    base = of.example("extension-cryo-tank-vent-control-transient")
    base.config["settings"]["endTime"] = 2
    pinned = of.Network(base.to_dict())
    pinned.config["fluid"]["params"]["backend"] = "heos"
    assert pinned.validate() == []
    r_tab = base.solve()
    r_heos = pinned.solve()
    r_override = base.solve(backend="heos")
    assert "backend" not in base.config["fluid"]["params"]
    p = lambda r: r.node("tank")["pressure"][-1]  # noqa: E731
    assert p(r_override) == p(r_heos)
    assert p(r_tab) == pytest.approx(p(r_heos), rel=1e-5)
    bad = of.Network(base.to_dict())
    bad.config["fluid"]["params"]["backend"] = "bogus"
    assert any("params.backend" in e for e in bad.validate())
    with pytest.raises(ValueError, match="backend"):
        base.solve(backend="bogus")


def test_a_mixture_node_reports_its_composition():
    # Helium into a closed tank of nitrogen: the tank's mole fractions follow
    # x_k = (Y_k/M_k)/Σ(Y_j/M_j) (HEOS molar masses, 1e-12 relative).
    he = of.Fluid.real("Helium", backend="heos")
    n2 = of.Fluid.real("Nitrogen", backend="heos")
    gas = of.Fluid.mixture("he", "n2")
    assert repr(gas) == "Fluid.mixture('he', 'n2')"
    net = of.Network.from_dict(
        {
            "meta": {"name": "He into N2", "version": 2},
            "settings": {"mode": "transient", "dt": 0.01, "endTime": 0.1, "tolerance": 1e-10, "maxIterations": 200},
            "fluid": n2.spec,
            "fluids": {"he": he.spec, "n2": n2.spec, "gas": gas.spec},
            "nodes": [
                {
                    "id": "supply",
                    "type": "boundary",
                    "x": 0,
                    "y": 0,
                    "pressure": 3e5,
                    "temperature": 300,
                    "fluid": "he",
                },
                {
                    "id": "tank",
                    "type": "internal",
                    "x": 0,
                    "y": 0,
                    "pressure": 1e5,
                    "temperature": 300,
                    "volume": 0.01,
                    "fluid": "gas",
                    "massFractions": {"n2": 1},
                },
            ],
            "branches": [
                {"id": "o", "from": "supply", "to": "tank", "component": {"type": "orifice", "area": 1e-6, "cd": 0.6}}
            ],
        }
    )
    assert net.validate() == []
    result = net.solve()
    assert result.converged
    tank = result.raw["nodes"]["tank"]
    y_he = tank["massFractions"]["he"][-1]
    y_n2 = tank["massFractions"]["n2"][-1]
    assert y_he > 0
    x_he = (y_he / 4.002602e-3) / (y_he / 4.002602e-3 + y_n2 / 28.01348e-3)
    assert tank["moleFractions"]["he"][-1] == pytest.approx(x_he, rel=1e-12)
    assert set(tank["partialPressures"]) == {"he", "n2"}


def _two_zone_tank(fill: float) -> dict:
    # 5 L sphere of saturated N2O at 48 bar drained of liquid at 0.3 kg/s.
    volume = 0.005
    side = {"law": "constant", "h": 100.0}
    return {
        "meta": {"name": "two-zone tank", "version": 2},
        "settings": {"mode": "transient", "dt": 0.1, "endTime": 1.0, "tolerance": 1e-9, "maxIterations": 200},
        "fluid": {"model": "realFluid", "params": {"fluidName": "NitrousOxide"}},
        "nodes": [
            {
                "id": "liq",
                "type": "internal",
                "pressure": 4.8e6,
                "quality": 0.0,
                "volume": fill * volume,
                "x": 0,
                "y": 0,
            },
            {
                "id": "ull",
                "type": "internal",
                "pressure": 4.8e6,
                "quality": 1.0,
                "volume": (1 - fill) * volume,
                "x": 0,
                "y": 0,
            },
            {"id": "sink", "type": "boundary", "pressure": 2.0e6, "temperature": 290.0, "x": 0, "y": 0},
        ],
        "tanks": [
            {
                "id": "run",
                "type": "twoZone",
                "liquid": "liq",
                "ullage": "ull",
                "geometry": {"shape": "sphere"},
                "fillLimits": [0.02, 0.98],
                "interface": {"liquidSide": side, "vaporSide": side},
                "acceleration": 9.80665,
            }
        ],
        "branches": [
            {
                "id": "out",
                "from": "liq",
                "to": "sink",
                "initialMdot": 0.3,
                "component": {"type": "flowSource", "massFlow": 0.3},
            }
        ],
    }


def test_two_zone_tank_histories():
    net = of.Network.from_dict(_two_zone_tank(0.8))
    assert net.validate() == []
    assert 'tank "run" twoZone data:' in net.to_text()
    result = net.solve()
    assert result.converged
    fill = list(result.series("run", "fillFraction"))
    assert fill[0] == pytest.approx(0.8)
    assert all(b < a for a, b in itertools.pairwise(fill)), "the drained liquid level must fall"
    assert result.tanks["run"]["liquidDepleted"][-1] is False
    assert min(result.series("run", "separationRate")) >= 0.0


def test_two_zone_tank_example_ingests_gas_at_the_fill_limit():
    result = of.example("n2o-self-pressurizing-feed-two-zone-tank").solve()
    assert result.converged
    tank = result.tanks["runTank"]
    assert tank["liquidDepleted"][-1] is True
    assert max(result.series("runTank", "gasIngestionRate")) > 0.0
    # The ingestion row holds the liquid mass at the limit volume with the
    # previous step's density, so the fill drifts below 0.02 as the liquid
    # flashes on the limit (measured 0.019978).
    assert min(result.series("runTank", "fillFraction")) == pytest.approx(0.02, abs=1e-4)
    assert all(level >= 0.0 for level in result.series("runTank", "level"))
    assert all(head >= 0.0 for head in result.series("runTank", "liquidHead"))
    assert set(result.series("runTank", "acceleration")) == {9.80665}


def test_helium_pressurized_tank_example_reports_the_surface_vapor_pressure():
    result = of.example("n2o-helium-pressurized-feed-two-zone-tank").solve()
    assert result.converged
    p_s = list(result.series("runTank", "surfaceVaporPressure"))
    p_u = list(result.series("runUllage", "pressure"))
    assert len(p_s) == len(p_u)
    # Helium holds the rest of the ullage pressure at the surface.
    assert all(0.0 < s < u for s, u in zip(p_s, p_u, strict=True))
    assert max(result.series("runTank", "rainOutRate")) > 0.0
    assert "surfaceVaporPressure" not in of.example("n2o-self-pressurizing-feed-two-zone-tank").solve().tanks["runTank"]
