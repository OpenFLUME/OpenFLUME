"""Network models: load, validate, edit, save, solve, sweep."""

from __future__ import annotations

import copy
import json
import os
from collections.abc import Callable, Mapping, Sequence
from pathlib import Path
from typing import Any, Literal

from . import _openflume as _native
from ._compat import UNSET, ignore_session
from .errors import ParseError
from .results import SteadyResult, TransientResult, make_result
from .sweep import SweepResult, make_sweep_result

PathLike = str | os.PathLike[str]
SolveMode = Literal["steady", "transient"]
ProgressCallback = Callable[[dict[str, Any]], None]


class Network:
    """An OpenFLUME network model.

    ``config`` is the plain-dict ``NetworkConfig`` (schema v2, SI units): the
    same structure the app autosaves and ``docs/user-manual.md`` §3 documents.
    Edit it freely between solves; it is decoded again on every call.

    Construct with :func:`openflume.load`, :meth:`from_dict`, :meth:`from_text`,
    :meth:`from_json` or :func:`openflume.example`.
    """

    def __init__(self, config: dict[str, Any], *, session: Any = UNSET) -> None:
        ignore_session(session, "Network")
        if not isinstance(config, dict):
            raise TypeError(f"config must be a dict, got {type(config).__name__}")
        self.config = config

    # construction -----------------------------------------------------------
    @classmethod
    def from_dict(cls, config: dict[str, Any], *, session: Any = UNSET) -> Network:
        """Wrap a deep copy of ``config``."""
        ignore_session(session, "Network.from_dict")
        return cls(copy.deepcopy(config))

    @classmethod
    def from_json(cls, text: str, *, session: Any = UNSET) -> Network:
        ignore_session(session, "Network.from_json")
        return cls(json.loads(text))

    @classmethod
    def from_text(cls, text: str, *, source: str | None = None, session: Any = UNSET) -> Network:
        """Parse the ``.fn`` text format (what the app's Save writes)."""
        ignore_session(session, "Network.from_text")
        res = _native.parse_text(text)
        if res["config"] is None or res["errors"]:
            raise ParseError(res["errors"], source)
        return cls(res["config"])

    @classmethod
    def load(cls, path: PathLike, *, session: Any = UNSET) -> Network:
        """Load a ``.fn`` text model or a ``.json`` config from disk."""
        ignore_session(session, "Network.load")
        p = Path(path)
        text = p.read_text(encoding="utf-8")
        if p.suffix.lower() == ".json" or (p.suffix.lower() != ".fn" and text.lstrip().startswith("{")):
            return cls.from_json(text)
        return cls.from_text(text, source=str(p))

    # serialization ----------------------------------------------------------
    def to_dict(self) -> dict[str, Any]:
        """A deep copy of the config dict."""
        return copy.deepcopy(self.config)

    def to_json(self, *, indent: int | None = 2) -> str:
        return json.dumps(self.config, indent=indent)

    def to_text(self) -> str:
        """Serialize to the ``.fn`` text format (loadable by the app)."""
        return _native.serialize_text(self.config)

    def save(self, path: PathLike) -> Path:
        """Write ``.fn`` text, or JSON when the suffix is ``.json``."""
        p = Path(path)
        data = self.to_json() + "\n" if p.suffix.lower() == ".json" else self.to_text()
        p.write_text(data, encoding="utf-8")
        return p

    def copy(self) -> Network:
        return Network(copy.deepcopy(self.config))

    # inspection -------------------------------------------------------------
    @property
    def name(self) -> str:
        return str(self.config.get("meta", {}).get("name", ""))

    @property
    def mode(self) -> str:
        """``settings.mode``: ``"steady"`` or ``"transient"``."""
        return str(self.config.get("settings", {}).get("mode", "steady"))

    @property
    def settings(self) -> dict[str, Any]:
        return self.config.setdefault("settings", {})

    def _find(self, key: str, entity_id: str) -> dict[str, Any]:
        for item in self.config.get(key, []):
            if item.get("id") == entity_id:
                return item
        raise KeyError(f"no {key} entry with id {entity_id!r}")

    def node(self, node_id: str) -> dict[str, Any]:
        """The node dict with this id (live: edits change the model)."""
        return self._find("nodes", node_id)

    def branch(self, branch_id: str) -> dict[str, Any]:
        """The branch dict with this id (live: edits change the model)."""
        return self._find("branches", branch_id)

    def decoded(self) -> Network:
        """A copy normalized by the core decoder (legacy fields migrated)."""
        return Network(_native.decode_config(self.config))

    def assign(self, assignments: Mapping[str, Any]) -> Network:
        """A copy with ``{path: value}`` applied: the ``--set`` of the command line.

        Paths address the config, e.g. ``"branches[o].component.cd"`` or
        ``"settings.endTime"``; a path segment on a list is an index or an element ``id``.
        The result is decoded, so a mistyped field raises
        :class:`~openflume.ConfigDecodeError` with its path.
        """
        return Network(_native.assign(self.config, dict(assignments)))

    def validate(self) -> list[str]:
        """Semantic validation errors; an empty list means the model is runnable.

        Raises :class:`~openflume.ConfigDecodeError` if the model is structurally malformed.
        """
        return list(_native.validate(self.config))

    @property
    def is_valid(self) -> bool:
        try:
            return not self.validate()
        except ValueError:
            return False

    def readiness(self) -> list[dict[str, Any]]:
        """Pre-run readiness checks from the model advisor."""
        return _native.readiness(self.config)

    # solving ----------------------------------------------------------------
    def solve(
        self,
        mode: SolveMode | None = None,
        *,
        progress: ProgressCallback | None = None,
        backend: Literal["tabular", "heos"] | None = None,
    ) -> SteadyResult | TransientResult:
        """Validate and solve. ``mode`` defaults to ``settings.mode``.

        ``backend`` (``"tabular"`` or ``"heos"``) evaluates every real fluid of this solve with that
        property backend, overriding ``fluid.params.backend`` (default ``"tabular"``; user manual
        §4.2). The config itself is not changed; to persist a choice, set
        ``config["fluid"]["params"]["backend"]``.

        ``progress`` (optional) is called at most ~10 times a second, on the calling thread, with a dict:
        ``{"kind": "steady", "iteration", "residual"}`` or
        ``{"kind": "transient", "step", "time", "endTime", "dt", "totalSteps"}``.
        An exception raised by the callback cancels the solve and propagates.

        The GIL is released while the solver runs, and Ctrl-C cancels the solve
        (raising ``KeyboardInterrupt``) within about 50 ms.

        Raises :class:`~openflume.ValidationError` if the model fails validation.
        """
        solved_mode, raw = _native.solve(self.config, mode, progress, backend)
        return make_result(solved_mode, raw, self)

    def solve_steady(self, *, progress: ProgressCallback | None = None) -> SteadyResult:
        result = self.solve("steady", progress=progress)
        assert isinstance(result, SteadyResult)
        return result

    def solve_transient(self, *, progress: ProgressCallback | None = None) -> TransientResult:
        result = self.solve("transient", progress=progress)
        assert isinstance(result, TransientResult)
        return result

    def sweep(
        self,
        parameters: Mapping[str, Any] | Sequence[tuple[str, Any]],
        *,
        combine: Literal["product", "zip"] = "product",
        mode: SolveMode | None = None,
        outputs: Sequence[str] | None = None,
        threads: int | None = None,
        keep_results: bool = False,
        progress: Callable[[int, int], None] | None = None,
    ) -> SweepResult:
        """Solve this model over parameter values, in parallel. See :func:`openflume.sweep`."""
        spec: dict[str, Any] = {
            "parameters": _sweep_parameters(parameters),
            "combine": combine,
            "outputs": list(outputs or []),
        }
        if mode is not None:
            spec["mode"] = mode
        table = _native.sweep(self.config, spec, threads, keep_results, progress)
        return make_sweep_result(table, self, keep_results)

    # internals --------------------------------------------------------------
    def __repr__(self) -> str:
        return (
            f"<Network {self.name!r} mode={self.mode} nodes={len(self.config.get('nodes', []))} "
            f"branches={len(self.config.get('branches', []))}>"
        )


def _sweep_parameters(parameters: Mapping[str, Any] | Sequence[tuple[str, Any]]) -> list[dict[str, Any]]:
    """``{path: values}`` (or ``[(path, values), ...]``) to the sweep spec's parameter list.

    ``values`` is a list/tuple/array/range of values, or a dict
    ``{"start", "stop", "num", "scale": "linear" | "log"}``.
    """
    items = parameters.items() if isinstance(parameters, Mapping) else parameters
    out: list[dict[str, Any]] = []
    for path, values in items:
        if isinstance(values, Mapping):
            out.append({"path": path, "range": dict(values)})
        else:
            tolist = getattr(values, "tolist", None)
            out.append({"path": path, "values": tolist() if callable(tolist) else list(values)})
    return out


def load(path: PathLike, *, session: Any = UNSET) -> Network:
    """Load a ``.fn`` or ``.json`` model file."""
    ignore_session(session, "load")
    return Network.load(path)


def examples(*, session: Any = UNSET) -> list[str]:
    """Names of the example models bundled with the package."""
    ignore_session(session, "examples")
    return [e["name"] for e in _native.examples()]


def example(name: str, *, session: Any = UNSET) -> Network:
    """One of the bundled example models, by name (``"Tank blowdown"``) or slug (``"tank-blowdown"``)."""
    ignore_session(session, "example")
    return Network(_native.example(name))


def _as_network(model: Network | dict[str, Any] | PathLike) -> Network:
    if isinstance(model, Network):
        return model
    if isinstance(model, dict):
        return Network(model)
    return Network.load(model)


def solve(
    model: Network | dict[str, Any] | PathLike,
    mode: SolveMode | None = None,
    *,
    progress: ProgressCallback | None = None,
    backend: Literal["tabular", "heos"] | None = None,
    session: Any = UNSET,
) -> SteadyResult | TransientResult:
    """Solve a :class:`Network`, a config dict, or a model file path (``backend``: see :meth:`Network.solve`)."""
    ignore_session(session, "solve")
    return _as_network(model).solve(mode, progress=progress, backend=backend)


def validate(model: Network | dict[str, Any] | PathLike, *, session: Any = UNSET) -> list[str]:
    """Validation errors for a :class:`Network`, config dict, or model file path."""
    ignore_session(session, "validate")
    return _as_network(model).validate()


def sweep(
    model: Network | dict[str, Any] | PathLike,
    parameters: Mapping[str, Any] | Sequence[tuple[str, Any]],
    *,
    combine: Literal["product", "zip"] = "product",
    mode: SolveMode | None = None,
    outputs: Sequence[str] | None = None,
    threads: int | None = None,
    keep_results: bool = False,
    progress: Callable[[int, int], None] | None = None,
) -> SweepResult:
    """Solve a model over parameter values, in parallel on native threads.

    ``parameters`` maps config paths (see :meth:`Network.assign`) to the values
    they take: ``{"branches[o].component.cd": [0.55, 0.6, 0.65]}``. A value spec
    may also be ``{"start": 1e5, "stop": 4e5, "num": 4, "scale": "log"}``.
    ``combine="product"`` runs every combination (the first parameter varies
    slowest); ``"zip"`` pairs the i-th values (equal lengths).

    ``outputs`` are selectors ``"table.id.quantity[:reduce]"`` such as
    ``"branches.o.mdot"`` or ``"nodes.tank.pressure:min"`` (transient histories
    reduce with ``final`` (default), ``first``, ``min``, ``max`` or ``mean``).
    The default is every node pressure and branch mass flow.

    ``threads`` defaults to the number of cores. Cases that fail validation
    or do not converge are reported in their row (``status``), never raised.
    ``keep_results=True`` retains each case's full result. ``progress(done, total)``
    is called from this thread at most ~10 times a second.
    """
    return _as_network(model).sweep(
        parameters,
        combine=combine,
        mode=mode,
        outputs=outputs,
        threads=threads,
        keep_results=keep_results,
        progress=progress,
    )


__all__ = ["Network", "example", "examples", "load", "solve", "sweep", "validate"]
