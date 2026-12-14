"""Command line: ``openflume info | validate MODEL | solve MODEL [-o OUT]``.

Also runnable as ``python -m openflume``. This is the small command line the
Python package installs; the full ``openflume`` binary (convert, sweep, fluids,
serve, ...) is built from the ``openflume-cli`` crate and documented in
docs/cli.md. Results are written as JSON (the core's raw result object;
non-finite numbers become ``null``, as in the binary). Exit status is 0 on
success, 1 for a non-converged solve, 2 for invalid input or I/O errors.
"""

from __future__ import annotations

import argparse
import json
import math
import sys
from pathlib import Path
from typing import Any

from . import __version__, _openflume
from .errors import OpenFLUMEError
from .network import Network


def _json_safe(value: Any) -> Any:
    """JSON has no NaN/inf: write them as null."""
    if isinstance(value, float):
        return value if math.isfinite(value) else None
    if isinstance(value, dict):
        return {k: _json_safe(v) for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        return [_json_safe(v) for v in value]
    return value


def _cmd_info(_: argparse.Namespace) -> int:
    print(f"openflume {__version__}")
    print(f"core      {_openflume.version()} (config schema v{_openflume.config_version()}, native extension)")
    return 0


def _cmd_validate(args: argparse.Namespace) -> int:
    errors = Network.load(args.model).validate()
    for e in errors:
        print(e)
    if not errors:
        print("valid")
    return 2 if errors else 0


def _cmd_solve(args: argparse.Namespace) -> int:
    net = Network.load(args.model)

    def progress(p: dict) -> None:
        if p.get("kind") == "transient":
            print(f"\r  t = {p['time']:.6g} / {p['endTime']:.6g} s", end="", file=sys.stderr)
        else:
            print(f"\r  iter {p['iteration']}  residual {p['residual']:.3e}", end="", file=sys.stderr)

    result = net.solve(args.mode, progress=None if args.quiet else progress)
    if not args.quiet:
        print(file=sys.stderr)
        print(repr(result), file=sys.stderr)
    text = json.dumps(_json_safe(result.raw), indent=None if args.compact else 2)
    if args.output:
        Path(args.output).write_text(text + "\n", encoding="utf-8")
    else:
        print(text)
    return 0 if result.converged else 1


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="openflume", description="OpenFLUME thermal-fluid network solver")
    parser.add_argument("--version", action="version", version=f"openflume {__version__}")
    sub = parser.add_subparsers(dest="command", required=True)

    sub.add_parser("info", help="show package and core versions").set_defaults(fn=_cmd_info)

    p_val = sub.add_parser("validate", help="validate a .fn/.json model")
    p_val.add_argument("model")
    p_val.set_defaults(fn=_cmd_validate)

    p_solve = sub.add_parser("solve", help="solve a .fn/.json model and print the JSON result")
    p_solve.add_argument("model")
    p_solve.add_argument("-o", "--output", help="write the JSON result here instead of stdout")
    p_solve.add_argument("--mode", choices=["steady", "transient"], help="override settings.mode")
    p_solve.add_argument("-q", "--quiet", action="store_true", help="no progress on stderr")
    p_solve.add_argument("--compact", action="store_true", help="single-line JSON")
    p_solve.set_defaults(fn=_cmd_solve)

    args = parser.parse_args(argv)
    try:
        return int(args.fn(args))
    except OpenFLUMEError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2
    except OSError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
