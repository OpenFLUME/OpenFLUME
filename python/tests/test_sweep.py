from __future__ import annotations

import math

import pytest

import openflume as of

CD = "branches[o].component.cd"
P_IN = "nodes[in].pressure"


def expected_mdot(cd: float, p_in: float = 2e5) -> float:
    # mdot = Cd·A·sqrt(2·rho·dP), A = 1e-4 m², rho = 1000 kg/m³, outlet at 100 kPa.
    return cd * 1e-4 * math.sqrt(2 * 1000 * (p_in - 1e5))


def test_product_sweep_matches_the_hand_calculation_in_case_order():
    base = of.example("Sanity: orifice hand-calc")
    sweep = base.sweep({CD: [0.5, 0.6], P_IN: [1.5e5, 2e5, 3e5]}, outputs=["branches.o.mdot"])
    assert isinstance(sweep, of.SweepResult)
    assert len(sweep) == 6 and sweep.all_converged
    assert sweep.parameters == [CD, P_IN]
    assert sweep.outputs == ["branches.o.mdot"]
    # The first parameter varies slowest.
    assert [r["params"][CD] for r in sweep] == [0.5, 0.5, 0.5, 0.6, 0.6, 0.6]
    for row in sweep:
        want = expected_mdot(row["params"][CD], row["params"][P_IN])
        assert row["outputs"]["branches.o.mdot"] == pytest.approx(want, rel=1e-6)
        assert row["status"] == "converged" and row["iterations"] > 0
    assert sweep.column("branches.o.mdot")[0] == pytest.approx(expected_mdot(0.5, 1.5e5), rel=1e-6)
    # The base model is untouched.
    assert base.branch("o")["component"]["cd"] == 0.6


def test_zip_ranges_and_numpy_values():
    np = pytest.importorskip("numpy")
    sweep = of.sweep(
        of.example("Sanity: orifice hand-calc"),
        {CD: np.linspace(0.5, 0.8, 4), P_IN: {"start": 1.5e5, "stop": 4e5, "num": 4, "scale": "log"}},
        combine="zip",
        outputs=["branches.o.mdot"],
    )
    assert len(sweep) == 4
    p = [r["params"][P_IN] for r in sweep]
    assert p[0] == pytest.approx(1.5e5) and p[-1] == 4e5
    assert p[1] / p[0] == pytest.approx(p[2] / p[1])  # geometric
    for r in sweep:
        assert r["outputs"]["branches.o.mdot"] == pytest.approx(
            expected_mdot(r["params"][CD], r["params"][P_IN]), rel=1e-6
        )
    with pytest.raises(of.InvalidRequestError, match="same number of values"):
        of.sweep(of.example("Sanity: orifice hand-calc"), {CD: [0.5, 0.6], P_IN: [1e5]}, combine="zip")


def test_threads_do_not_change_the_numbers():
    net = of.example("Sanity: orifice hand-calc")
    params = {CD: [0.5, 0.55, 0.6, 0.65, 0.7, 0.75], P_IN: [1.5e5, 2.5e5]}
    one = net.sweep(params, threads=1, outputs=["branches.o.mdot"])
    many = net.sweep(params, threads=4, outputs=["branches.o.mdot"])
    assert one.column("branches.o.mdot") == many.column("branches.o.mdot")  # bitwise: each case is independent


def test_invalid_cases_are_reported_not_raised():
    net = of.example("Sanity: orifice hand-calc")
    sweep = net.sweep({"branches[o].component.area": [1e-4, -1.0, 2e-4]}, outputs=["branches.o.mdot"])
    assert [r["status"] for r in sweep] == ["converged", "invalid", "converged"]
    bad = sweep[1]
    assert "area" in bad["message"] and bad["outputs"]["branches.o.mdot"] is None
    assert math.isnan(sweep.column("branches.o.mdot")[1])
    assert not sweep.all_converged and sweep.failures() == [bad]


def test_a_typo_in_a_path_is_a_per_case_decode_error():
    sweep = of.example("Sanity: orifice hand-calc").sweep({"settings.bogus": [1, 2]}, outputs=["branches.o.mdot"])
    assert [r["status"] for r in sweep] == ["invalid", "invalid"]
    assert "settings.bogus" in sweep[0]["message"]


def test_bad_specs_raise():
    net = of.example("Sanity: orifice hand-calc")
    with pytest.raises(of.InvalidRequestError):
        net.sweep({})
    with pytest.raises(of.InvalidRequestError, match="output"):
        net.sweep({CD: [0.5]}, outputs=["nonsense"])
    with pytest.raises(of.InvalidRequestError, match="mode"):
        net.sweep({CD: [0.5]}, mode="sideways")  # type: ignore[arg-type]


def test_transient_outputs_reduce_histories():
    net = of.example("Tank blowdown")
    net.settings["endTime"] = 0.5
    sweep = net.sweep(
        {"branches[orifice].component.cd": [0.6, 0.8]},
        outputs=[
            "nodes.tank.pressure",
            "nodes.tank.pressure:min",
            "nodes.tank.pressure:max",
            "nodes.tank.pressure:first",
        ],
    )
    assert sweep.all_converged
    for r in sweep:
        o = r["outputs"]
        assert o["nodes.tank.pressure:max"] == pytest.approx(500_000) == o["nodes.tank.pressure:first"]
        assert o["nodes.tank.pressure"] == o["nodes.tank.pressure:min"] < 500_000
    assert sweep[1]["outputs"]["nodes.tank.pressure"] < sweep[0]["outputs"]["nodes.tank.pressure"]


def test_keep_results_returns_result_objects():
    net = of.example("Sanity: orifice hand-calc")
    sweep = net.sweep({CD: [0.5, 0.6]}, keep_results=True)
    assert all(isinstance(r, of.SteadyResult) for r in sweep.results)
    assert sweep.results[0].branch("o")["mdot"] == pytest.approx(expected_mdot(0.5), rel=1e-6)
    assert all(r is None for r in net.sweep({CD: [0.5]}).results)


def test_default_outputs_and_dataframe():
    pd = pytest.importorskip("pandas")
    sweep = of.example("Three-pipe junction").sweep({"nodes[in].pressure": [2.5e5, 3e5, 3.5e5]})
    assert "branches.b1.mdot" in sweep.outputs and "nodes.in.pressure" in sweep.outputs
    frame = sweep.to_frame()
    assert isinstance(frame, pd.DataFrame) and len(frame) == 3
    assert list(frame["nodes[in].pressure"]) == [2.5e5, 3e5, 3.5e5]
    assert (frame["status"] == "converged").all()
    assert frame["branches.b1.mdot"].is_monotonic_increasing


def test_progress_counts_cases():
    seen = []
    of.example("Sanity: orifice hand-calc").sweep(
        {CD: [0.5, 0.55, 0.6, 0.65]}, progress=lambda done, total: seen.append((done, total))
    )
    assert seen and seen[-1] == (4, 4)


def test_sweep_over_a_non_converging_model_reports_status():
    net = of.example("Water distribution network")
    net.settings["maxIterations"] = 1
    sweep = net.sweep({"settings.tolerance": [1e-9, 1e-8]})
    assert [r["status"] for r in sweep] == ["not-converged", "not-converged"]


def test_module_level_sweep_accepts_a_path(tmp_path):
    model = of.example("Sanity: orifice hand-calc").save(tmp_path / "m.fn")
    sweep = of.sweep(model, [(CD, [0.5, 0.6])], outputs=["branches.o.mdot"])
    assert sweep.all_converged and len(sweep) == 2


def test_ctrl_c_cancels_a_running_sweep():
    import _thread
    import threading
    import time

    net = of.example("lox-rp-1-thruster-transient-startup")
    net.settings["endTime"] = 0.2  # ~1 s per case
    timer = threading.Timer(0.3, _thread.interrupt_main)
    started = time.perf_counter()
    timer.start()
    try:
        with pytest.raises(KeyboardInterrupt):
            net.sweep({"settings.tolerance": [1e-9] * 16}, threads=2)
    finally:
        timer.cancel()
    assert time.perf_counter() - started < 5.0
    assert of.example("Sanity: orifice hand-calc").solve().converged
