"""Command line: ``openflume info | validate MODEL | solve MODEL [-o OUT]``.

Also runnable as ``python -m openflume``. This is the small command line the
Python package installs; the full ``openflume`` binary (convert, sweep, fluids,
serve, ...) is built from the ``openflume-cli`` crate and documented in
docs/cli.md. Results are written as JSON (the core's raw result object;
non-finite numbers become ``null``, as in the binary). Exit status is 0 on
success, 1 for a non-converged solve, 2 for invalid input or I/O errors.

Both install a command named ``openflume``. The shared subcommands accept the
same spellings, so a script works with whichever comes first on ``PATH``:
``MODEL`` may be a file, ``-`` (stdin) or ``example:SLUG``; ``solve`` takes
``-o/--out``, ``--json``, ``--compact``, ``--mode`` and ``-q``; ``validate``
takes ``--json``. The one difference is ``solve`` without ``--json``: this
command prints JSON, the binary a summary. ``python -m openflume`` always runs
this one.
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
from .network import Network, example


def _json_safe(value: Any) -> Any:
    """JSON has no NaN/inf: write them as null."""
    if isinstance(value, float):
        return value if math.isfinite(value) else None
    if isinstance(value, dict):
        return {k: _json_safe(v) for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        return [_json_safe(v) for v in value]
    return value


def _load(model: str) -> Network:
    """``MODEL`` as the ``openflume`` binary reads it: a path, ``-`` or ``example:SLUG``."""
    if model == "-":
        text = sys.stdin.read()
        return Network.from_json(text) if text.lstrip().startswith("{") else Network.from_text(text, source="<stdin>")
    if model.startswith("example:"):
        return example(model.removeprefix("example:"))
    return Network.load(model)


def _cmd_info(_: argparse.Namespace) -> int:
    print(f"openflume {__version__}")
    print(f"core      {_openflume.version()} (config schema v{_openflume.config_version()}, native extension)")
    return 0


def _cmd_validate(args: argparse.Namespace) -> int:
    errors = _load(args.model).validate()
    if args.json:
        # The binary's `validate --json` shape.
        print(json.dumps({"valid": not errors, "errors": errors}, separators=(",", ":")))
        return 2 if errors else 0
    for e in errors:
        print(e)
    if not errors:
        print("valid")
    return 2 if errors else 0


def _cmd_solve(args: argparse.Namespace) -> int:
    net = _load(args.model)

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
    parser = argparse.ArgumentParser(
        prog="openflume",
        description="OpenFLUME thermal-fluid network solver (the Python package's command line)",
        epilog="The full command line (convert, sweep, fluids, serve, ...) is the openflume binary; see docs/cli.md.",
    )
    parser.add_argument("--version", action="version", version=f"openflume {__version__}")
    sub = parser.add_subparsers(dest="command", required=True)

    sub.add_parser("info", help="show package and core versions").set_defaults(fn=_cmd_info)

    p_val = sub.add_parser("validate", help="validate a .fn/.json model")
    p_val.add_argument("model", help="model file (.fn or .json), - for stdin, or example:SLUG")
    p_val.add_argument("--json", action="store_true", help='print {"valid": bool, "errors": [...]}')
    p_val.set_defaults(fn=_cmd_validate)

    p_solve = sub.add_parser("solve", help="solve a .fn/.json model and print the JSON result")
    p_solve.add_argument("model", help="model file (.fn or .json), - for stdin, or example:SLUG")
    p_solve.add_argument("-o", "--out", "--output", dest="output", help="write the JSON result here instead of stdout")
    p_solve.add_argument(
        "--json",
        action="store_true",
        help="print the result as JSON (the default here; needed by the openflume binary)",
    )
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
