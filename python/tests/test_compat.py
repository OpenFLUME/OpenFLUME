"""0.4 compatibility: ``session=`` and the bridge names still work, with a DeprecationWarning, until 0.6.

Also the command line's spellings shared with the ``openflume`` binary (both install a command of that name).
"""

from __future__ import annotations

import json
import warnings

import pytest

import openflume as of
from openflume.__main__ import main


def test_session_keyword_is_accepted_and_ignored_everywhere_0_4_took_it(tmp_path):
    path = of.example("Sanity: orifice hand-calc").save(tmp_path / "m.fn")
    calls = [
        lambda: of.load(path, session=None),
        lambda: of.Network.load(path, session=None),
        lambda: of.Network.from_text(path.read_text(), session=None),
        lambda: of.Network.from_json(of.load(path).to_json(), session=None),
        lambda: of.Network.from_dict(of.load(path).config, session=None),
        lambda: of.Network({"meta": {}}, session=None),
        lambda: of.examples(session=None),
        lambda: of.example("tank-blowdown", session=None),
        lambda: of.validate(path, session=None),
        lambda: of.solve(path, session=None),
        lambda: of.Fluid("incompressible", preset="water", session=None),
        lambda: of.Fluid.real("Nitrogen", session=None),
        lambda: of.Fluid.ideal_gas(session=None),
        lambda: of.Fluid.air(session=None),
        lambda: of.Fluid.incompressible(session=None),
        lambda: of.Fluid.water(session=None),
        lambda: of.fluids(session=None),
        lambda: of.combustion_propellants(session=None),
        lambda: of.combustion_gas("lox-rp1", 7e6, 2.6, session=None),
    ]
    for call in calls:
        with pytest.warns(DeprecationWarning, match=r"session=\.\.\.\) is ignored.*removed in openflume 0\.6"):
            call()


def test_no_warning_without_the_session_keyword(tmp_path):
    with warnings.catch_warnings():
        warnings.simplefilter("error", DeprecationWarning)
        net = of.example("Sanity: orifice hand-calc")
        assert net.validate() == []
        of.Fluid.real("Nitrogen").density(1e5, 300.0)


def test_the_warning_points_at_the_caller():
    with pytest.warns(DeprecationWarning) as record:
        of.examples(session=object())
    assert record[0].filename == __file__


def test_bridge_names_are_deprecated_no_ops():
    with pytest.warns(DeprecationWarning, match="0.4 compatibility name"):
        session_cls = of.Session
    with pytest.warns(DeprecationWarning, match="no solver session"), session_cls() as s:
        assert s.start() is s
        assert not s.running
    with pytest.warns(DeprecationWarning):
        assert isinstance(of.default_session(), session_cls)
    with pytest.warns(DeprecationWarning):
        assert of.shutdown() is None
    with pytest.warns(DeprecationWarning):
        assert issubclass(of.BridgeError, of.OpenFLUMEError)
    with pytest.raises(AttributeError):
        _ = of.no_such_name
    assert "Session" not in of.__all__


def test_core_error_js_type_is_kind():
    err = of.CoreError("boom", kind="FluidError")
    with pytest.warns(DeprecationWarning, match="use CoreError.kind"):
        assert err.js_type == "FluidError"


def test_cli_accepts_the_binary_spellings(tmp_path, capsys):
    out = tmp_path / "r.json"
    assert main(["solve", "example:sanity-orifice-hand-calc", "--json", "--out", str(out), "-q"]) == 0
    assert json.loads(out.read_text())["converged"] is True
    assert main(["validate", "example:sanity-orifice-hand-calc", "--json"]) == 0
    assert json.loads(capsys.readouterr().out) == {"valid": True, "errors": []}


def test_cli_reads_a_model_from_stdin(tmp_path, capsys, monkeypatch):
    import io

    text = of.example("Sanity: orifice hand-calc").to_text()
    monkeypatch.setattr("sys.stdin", io.StringIO(text))
    assert main(["validate", "-"]) == 0
    assert capsys.readouterr().out.strip() == "valid"
