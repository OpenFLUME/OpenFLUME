"""OpenFLUME: thermal-fluid network solver, from Python.

Quick start::

    import openflume as of

    net = of.load("feed_system.fn")        # or of.example("Tank blowdown")
    errors = net.validate()                # [] means runnable
    result = net.solve()                   # steady or transient per settings.mode
    print(result.converged, result.node("tank")["pressure"])

    n2 = of.Fluid.real("Nitrogen")
    n2.density(101325, 300.0)              # kg/m³

    of.sweep(net, {"branches[o].component.cd": [0.55, 0.6, 0.65]})   # parallel

Everything is SI (Pa, K, kg/s, m, J/kg). The solver is the OpenFLUME core
(Rust), linked into the package as the native extension module
``openflume._openflume``: no other runtime is needed. Solves release the GIL
and Ctrl-C cancels a running solve. Models can embed user components, which
are Rhai scripts that run in the core's sandbox (no file or network access).
"""

from __future__ import annotations

from typing import Any

from . import _compat, _openflume
from .errors import (
    ConfigDecodeError,
    CoreError,
    InvalidRequestError,
    OpenFLUMEError,
    ParseError,
    UnknownExampleError,
    UnsupportedPropertyError,
    ValidationError,
)
from .fluids import Fluid, combustion_gas, combustion_propellants, fluids
from .network import Network, example, examples, load, solve, sweep, validate
from .results import SteadyResult, TransientResult
from .sweep import SweepResult

__version__: str = _openflume.version()


def __getattr__(name: str) -> Any:
    # 0.4's Session / default_session / shutdown / BridgeError, with a
    # DeprecationWarning, until 0.6 (see openflume._compat).
    return _compat.deprecated_attribute(name)


__all__ = [
    "__version__",
    # models
    "Network",
    "load",
    "example",
    "examples",
    "solve",
    "sweep",
    "validate",
    # results
    "SteadyResult",
    "TransientResult",
    "SweepResult",
    # fluids
    "Fluid",
    "fluids",
    "combustion_gas",
    "combustion_propellants",
    # errors
    "OpenFLUMEError",
    "ConfigDecodeError",
    "ValidationError",
    "ParseError",
    "CoreError",
    "UnknownExampleError",
    "InvalidRequestError",
    "UnsupportedPropertyError",
]
