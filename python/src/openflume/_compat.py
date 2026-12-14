"""Deprecated 0.4 names, kept for one release so 0.4 code keeps running.

0.4 ran the solver in a Node.js subprocess managed by a ``Session``; 0.5 links
the core into the package, so there is no session. The ``session=`` keyword
is still accepted (and ignored) everywhere 0.4 took it, and ``Session``,
``default_session``, ``shutdown`` and ``BridgeError`` still exist. Each use
emits a :class:`DeprecationWarning`. All of this is removed in 0.6.
"""

from __future__ import annotations

import os
import warnings
from typing import Any

from .errors import OpenFLUMEError

REMOVAL = "0.6"


class _Unset:
    """Default of the deprecated ``session=`` keyword (``None`` was a valid 0.4 value)."""

    def __repr__(self) -> str:
        return "<unset>"


UNSET: Any = _Unset()


def _warn(message: str, stacklevel: int) -> None:
    warnings.warn(f"{message}; it will be removed in openflume {REMOVAL}", DeprecationWarning, stacklevel=stacklevel)


def ignore_session(session: object, where: str) -> None:
    """Warn if a caller passed the 0.4 ``session=`` keyword to ``where``."""
    if session is not UNSET:
        # 1 = _warn, 2 = here, 3 = the API function, 4 = its caller.
        _warn(f"{where}(session=...) is ignored: openflume 0.5 has no solver session", stacklevel=4)


class Session:
    """Deprecated no-op stand-in for the 0.4 Node.js bridge session."""

    def __init__(self, node: str | os.PathLike[str] | None = None) -> None:
        # 1 = _warn, 2 = here, 3 = the caller.
        _warn("openflume.Session is a no-op: openflume 0.5 has no solver session", stacklevel=3)

    def start(self) -> Session:
        return self

    def close(self) -> None:
        pass

    @property
    def running(self) -> bool:
        return False

    def __enter__(self) -> Session:
        return self

    def __exit__(self, *exc: object) -> None:
        pass


_DEFAULT: Session | None = None


def default_session() -> Session:
    """Deprecated: returns a no-op :class:`Session`."""
    global _DEFAULT
    if _DEFAULT is None:
        with warnings.catch_warnings():
            warnings.simplefilter("ignore", DeprecationWarning)
            _DEFAULT = Session()
    return _DEFAULT


def shutdown() -> None:
    """Deprecated no-op (there is no Node.js process to stop)."""


class BridgeError(OpenFLUMEError):
    """Deprecated: the 0.4 Node.js bridge failure. Never raised by 0.5."""


#: Names served by ``openflume.__getattr__`` with a warning.
DEPRECATED_NAMES: dict[str, Any] = {
    "Session": Session,
    "default_session": default_session,
    "shutdown": shutdown,
    "BridgeError": BridgeError,
}


def deprecated_attribute(name: str) -> Any:
    if name not in DEPRECATED_NAMES:
        raise AttributeError(f"module 'openflume' has no attribute {name!r}")
    # 1 = _warn, 2 = here, 3 = openflume.__getattr__, 4 = the caller.
    _warn(f"openflume.{name} is a 0.4 compatibility name", stacklevel=4)
    return DEPRECATED_NAMES[name]
