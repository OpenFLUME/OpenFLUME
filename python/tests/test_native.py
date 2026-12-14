"""The native extension: versions, non-finite floats, Rhai components, threading and interrupts."""

from __future__ import annotations

import _thread
import json
import math
import re
import threading
import time
from importlib.metadata import version as dist_version
from pathlib import Path

import pytest

import openflume as of
from openflume import _openflume
from openflume.__main__ import main

PYTHON_ROOT = Path(__file__).resolve().parents[1]
REPO_ROOT = PYTHON_ROOT.parent


def test_extension_reports_versions():
    assert of.__version__ == _openflume.version()
    assert _openflume.config_version() == 2
    assert dist_version("openflume") == of.__version__


def test_version_is_the_cargo_workspace_version():
    cargo = REPO_ROOT / "Cargo.toml"
    if not cargo.is_file():
        pytest.skip("not running from a source checkout")
    match = re.search(r'^version = "([^"]+)"', cargo.read_text(encoding="utf-8"), re.M)
    assert match
    assert of.__version__ == match.group(1)


def test_license_copy_matches_the_repository_license():
    root_license = REPO_ROOT / "LICENSE"
    if not root_license.is_file():
        pytest.skip("not running from a source checkout")
    assert (PYTHON_ROOT / "LICENSE").read_text(encoding="utf-8") == root_license.read_text(encoding="utf-8")


def test_no_node_runtime_is_involved():
    # `Session` survives only as a deprecated no-op (test_compat.py).
    assert "Session" not in of.__all__
    assert not (Path(of.__file__).parent / "_js").exists()


def test_nonfinite_floats_cross_natively_in_both_directions():
    air = of.Fluid.air()
    assert math.isnan(air.density(float("nan"), 300.0))
    assert math.isinf(air.density(float("inf"), 300.0))
    values = air.density([1e5, float("nan"), 2e5], 300.0)
    assert math.isnan(values[1]) and values[2] == pytest.approx(2 * values[0])


def test_numpy_scalars_and_arrays_are_accepted_in_a_model():
    np = pytest.importorskip("numpy")
    net = of.example("Sanity: orifice hand-calc")
    base = net.solve().branch("o")["mdot"]
    net.branch("o")["component"]["area"] = np.float64(2e-4)
    net.settings["maxIterations"] = np.int64(500)
    net.config["nodes"][0]["position"] = {"x": 0.0, "y": 0.0, "z": np.array(0.0)}
    assert net.solve().branch("o")["mdot"] == pytest.approx(2 * base, rel=1e-6)


def test_inline_rhai_user_component():
    # dP = 0.5·1e4·mdot·|mdot| = 1e5 Pa  →  mdot = sqrt(20).
    net = of.example("Sanity: orifice hand-calc")
    net.config["componentLibrary"] = {"quad": {"format": "inline", "code": "0.5 * 1e4 * args.mdot * abs(args.mdot)"}}
    net.branch("o")["component"] = {"type": "userComponent", "component": "quad", "params": {}}
    result = net.solve()
    assert result.converged
    assert result.branch("o")["mdot"] == pytest.approx(math.sqrt(20.0), rel=1e-6)


def test_user_component_cannot_reach_the_file_system():
    net = of.example("Sanity: orifice hand-calc")
    net.config["componentLibrary"] = {"bad": {"format": "inline", "code": 'open("/etc/passwd")'}}
    net.branch("o")["component"] = {"type": "userComponent", "component": "bad", "params": {}}
    with pytest.raises((of.ValidationError, of.CoreError)):
        net.solve()


def test_assign_applies_paths_by_id_and_index():
    net = of.example("Sanity: orifice hand-calc")
    edited = net.assign({"branches[o].component.area": 2e-4, "settings.maxIterations": 250})
    assert edited.branch("o")["component"]["area"] == 2e-4
    assert edited.settings["maxIterations"] == 250
    assert net.branch("o")["component"]["area"] == 1e-4  # the original is untouched
    with pytest.raises(of.ConfigDecodeError) as info:
        net.assign({"settings.bogus": 1})
    assert info.value.path == "settings.bogus"
    with pytest.raises(of.InvalidRequestError):
        net.assign({"branches[nope].x": 1})


def test_cli(tmp_path, capsys):
    model = of.example("Sanity: orifice hand-calc").save(tmp_path / "orifice.fn")
    assert main(["validate", str(model)]) == 0
    out = tmp_path / "result.json"
    assert main(["solve", str(model), "-o", str(out), "-q"]) == 0
    data = json.loads(out.read_text(encoding="utf-8"))
    assert data["converged"] is True
    assert main(["info"]) == 0
    assert "openflume" in capsys.readouterr().out


def test_cli_exit_codes(tmp_path):
    assert main(["validate", str(tmp_path / "missing.fn")]) == 2
    bad = of.example("Three-pipe junction")
    bad.config["branches"][0]["to"] = "nowhere"
    path = bad.save(tmp_path / "bad.json")
    assert main(["validate", str(path)]) == 2
    slow = of.example("Water distribution network")
    slow.settings["maxIterations"] = 1
    assert main(["solve", str(slow.save(tmp_path / "slow.fn")), "-q", "-o", str(tmp_path / "o.json")]) == 1


# ── threading, progress and interrupts ───────────────────────────────────────


def _long_transient() -> of.Network:
    return of.example("lox-rp-1-thruster-transient-startup")


def test_progress_reports_are_steady_or_transient_dicts():
    events = []
    of.example("Three-pipe junction").solve(progress=events.append)
    assert all(e["kind"] == "steady" and {"iteration", "residual"} <= set(e) for e in events)
    events.clear()
    net = of.example("Tank blowdown")
    net.settings["endTime"] = 0.5
    net.solve(progress=events.append)
    assert events
    assert all(e["kind"] == "transient" and {"step", "time", "endTime"} <= set(e) for e in events)
    assert events[-1]["time"] <= events[-1]["endTime"]


def test_a_progress_callback_that_raises_cancels_the_solve_and_propagates():
    class Boom(RuntimeError):
        pass

    calls = []

    def callback(p):
        calls.append(p)
        raise Boom("stop")

    started = time.perf_counter()
    with pytest.raises(Boom):
        _long_transient().solve(progress=callback)
    assert len(calls) == 1
    assert time.perf_counter() - started < 5.0, "the solve was cancelled, not run to the end"


def test_the_gil_is_released_while_a_solve_runs():
    net = _long_transient()
    done = threading.Event()
    box: dict[str, object] = {}

    def work() -> None:
        try:
            box["result"] = net.solve()
        finally:
            done.set()

    # ~1 s of solver time in a release build (a single fixed step).
    net.settings["endTime"] = 0.2
    thread = threading.Thread(target=work)
    started = time.perf_counter()
    thread.start()
    ticks = 0
    while not done.is_set() and time.perf_counter() - started < 10:
        time.sleep(0.005)
        ticks += 1
    thread.join()
    elapsed = time.perf_counter() - started
    assert box["result"].converged  # type: ignore[union-attr]
    if elapsed < 0.3:
        pytest.skip(f"the solve took only {elapsed:.2f} s; too short to observe the GIL")
    # With the GIL held for the whole solve the main thread would get no turns
    # (it sleeps 5 ms per tick, so it should tick at least every ~25 ms).
    assert ticks >= elapsed / 0.025, (ticks, elapsed)


def test_ctrl_c_cancels_a_running_solve_and_the_package_stays_usable():
    net = _long_transient()
    timer = threading.Timer(0.3, _thread.interrupt_main)
    started = time.perf_counter()
    timer.start()
    try:
        with pytest.raises(KeyboardInterrupt):
            net.solve()
    finally:
        timer.cancel()
    assert time.perf_counter() - started < 5.0
    # Nothing is left in a bad state.
    assert of.example("Sanity: orifice hand-calc").solve().converged


def test_concurrent_solves_from_threads_agree():
    results: list[float] = []
    lock = threading.Lock()

    def work() -> None:
        r = of.example("Water distribution network").solve()
        with lock:
            results.append(r.branches[next(iter(r.branches))]["mdot"])

    threads = [threading.Thread(target=work) for _ in range(4)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    assert len(results) == 4
    assert max(results) == min(results)
