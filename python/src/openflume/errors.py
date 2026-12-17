"""Exception hierarchy. Every error raised by openflume derives from OpenFLUMEError."""

from __future__ import annotations

from typing import Any


class OpenFLUMEError(Exception):
    """Base class for all openflume errors."""


class ConfigDecodeError(OpenFLUMEError, ValueError):
    """The model is structurally malformed (missing/wrongly-typed field, bad schema version).

    Attributes:
        code: Machine-readable category, e.g. ``"missing-field"``, ``"invalid-type"``,
            ``"unsupported-version"``.
        path: Dotted path to the offending value, e.g. ``"nodes[2].pressure"``.
    """

    def __init__(self, message: str, *, code: str = "", path: str = "") -> None:
        super().__init__(message)
        self.code = code
        self.path = path


class ValidationError(OpenFLUMEError, ValueError):
    """The model decoded but failed semantic validation; ``errors`` lists every problem."""

    def __init__(self, message: str, errors: list[str]) -> None:
        super().__init__(message + "".join(f"\n  - {e}" for e in errors))
        self.errors = list(errors)


class ParseError(OpenFLUMEError, ValueError):
    """A ``.fn`` text model could not be parsed.

    ``errors`` holds dicts with ``message``, ``stage`` and (when known) 1-based ``line``.
    """

    def __init__(self, errors: list[dict[str, Any]], source: str | None = None) -> None:
        self.errors = list(errors)
        self.source = source
        where = f" in {source}" if source else ""
        lines = []
        for e in self.errors:
            loc = f"line {e['line']}: " if e.get("line") is not None else ""
            lines.append(f"\n  - {loc}{e.get('message', '')}")
        super().__init__(f"could not parse model{where}" + "".join(lines))


class CoreError(OpenFLUMEError):
    """An error raised inside the solver core (a failed property evaluation, a solver failure, ...).

    Attributes:
        kind: The core's error category, e.g. ``"FluidError"``, ``"SolverError"``, ``"ComponentError"``.
    """

    def __init__(self, message: str, *, kind: str = "Error") -> None:
        super().__init__(message)
        self.kind = kind

    @property
    def js_type(self) -> str:
        """Deprecated 0.4 name of :attr:`kind`; removed in 0.6."""
        import warnings

        warnings.warn(
            "CoreError.js_type is deprecated, use CoreError.kind; it will be removed in openflume 0.6",
            DeprecationWarning,
            stacklevel=2,
        )
        return self.kind


class UnknownExampleError(OpenFLUMEError, KeyError):
    """No bundled example has the requested name."""

    def __init__(self, message: str, available: list[str]) -> None:
        super().__init__(message)
        self.available = list(available)

    def __str__(self) -> str:  # KeyError would repr() the message
        return str(self.args[0])


class InvalidRequestError(OpenFLUMEError, ValueError):
    """An argument was rejected (unknown solve mode, unsupported property name, ...)."""


class UnsupportedPropertyError(OpenFLUMEError, NotImplementedError):
    """The selected fluid model does not provide the requested property."""


def from_payload(payload: dict[str, Any]) -> OpenFLUMEError:
    """Map an error payload from the native extension to the matching Python exception."""
    kind = payload.get("type", "Error")
    message = payload.get("message", "unknown error")
    if kind == "ConfigDecodeError":
        return ConfigDecodeError(message, code=payload.get("code", ""), path=payload.get("path", ""))
    if kind == "ValidationError":
        return ValidationError(message, payload.get("errors", []))
    if kind == "KeyError":
        return UnknownExampleError(message, payload.get("available", []))
    if kind == "ValueError":
        return InvalidRequestError(message)
    if kind == "NotImplementedError":
        return UnsupportedPropertyError(message)
    return CoreError(message, kind=kind)
