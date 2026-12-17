"""Parameter-sweep results."""

from __future__ import annotations

from collections.abc import Iterator, Sequence
from typing import TYPE_CHECKING, Any

from .results import SteadyResult, TransientResult, make_result

if TYPE_CHECKING:
    import pandas as pd

    from .network import Network

NAN = float("nan")


class SweepResult(Sequence[dict[str, Any]]):
    """The table of a parameter sweep: one row per case, in case order.

    Each row is a dict with ``index``, ``params`` (``{path: value}``), ``status``
    (``"converged"``, ``"not-converged"``, ``"aborted"``, ``"invalid"`` or ``"failed"``),
    ``outputs`` (``{selector: float | None}``; ``None`` where absent or non-finite),
    ``seconds`` and, where they apply, ``iterations`` (steady: iterations;
    transient: accepted steps), ``residual`` (steady) and ``message`` (why a case
    was ``invalid`` or ``failed``). With ``keep_results=True`` a row also has
    ``result``, a :class:`~openflume.SteadyResult` or :class:`~openflume.TransientResult`.
    """

    def __init__(self, table: dict[str, Any], network: Network | None = None) -> None:
        self.raw = table
        self.network = network

    @property
    def parameters(self) -> list[str]:
        """The swept paths, in order."""
        return list(self.raw["parameters"])

    @property
    def outputs(self) -> list[str]:
        """The output selectors, in column order."""
        return list(self.raw["outputs"])

    @property
    def rows(self) -> list[dict[str, Any]]:
        return self.raw["rows"]

    @property
    def all_converged(self) -> bool:
        return all(r["status"] == "converged" for r in self.rows)

    @property
    def results(self) -> list[SteadyResult | TransientResult | None]:
        """Each case's full result (``None`` for a case that did not run); needs ``keep_results=True``."""
        return [r.get("result") for r in self.rows]

    def failures(self) -> list[dict[str, Any]]:
        """Rows whose case is not ``converged``."""
        return [r for r in self.rows if r["status"] != "converged"]

    def column(self, name: str) -> list[float]:
        """One output column as floats (``nan`` where missing). ``name`` is an output selector."""
        if name not in self.raw["outputs"]:
            raise KeyError(f"no output {name!r}; available: {self.outputs}")
        return [NAN if r["outputs"].get(name) is None else float(r["outputs"][name]) for r in self.rows]

    def to_frame(self) -> pd.DataFrame:
        """One row per case: parameters, ``status``, ``iterations``, ``residual``, ``seconds``, outputs.

        Needs pandas.
        """
        try:
            import pandas as pd
        except ImportError as exc:  # pragma: no cover - depends on environment
            raise ImportError("this method needs pandas: pip install 'openflume[pandas]'") from exc
        records = []
        for r in self.rows:
            rec: dict[str, Any] = dict(r["params"])
            rec["status"] = r["status"]
            rec["iterations"] = r.get("iterations")
            rec["residual"] = r.get("residual", NAN)
            rec["seconds"] = r["seconds"]
            rec.update({k: NAN if v is None else v for k, v in r["outputs"].items()})
            records.append(rec)
        return pd.DataFrame.from_records(records)

    # Sequence protocol -------------------------------------------------------
    def __getitem__(self, index):  # type: ignore[no-untyped-def]
        return self.rows[index]

    def __len__(self) -> int:
        return len(self.rows)

    def __iter__(self) -> Iterator[dict[str, Any]]:
        return iter(self.rows)

    def __repr__(self) -> str:
        n = sum(r["status"] == "converged" for r in self.rows)
        return f"<SweepResult cases={len(self.rows)} converged={n} parameters={self.parameters}>"


def make_sweep_result(table: dict[str, Any], network: Network | None, keep_results: bool) -> SweepResult:
    if keep_results:
        for row in table["rows"]:
            raw = row.get("result")
            if raw is not None:
                row["result"] = make_result("transient" if "times" in raw else "steady", raw, None)
    return SweepResult(table, network)
