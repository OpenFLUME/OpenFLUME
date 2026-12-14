#!/usr/bin/env python3
"""Redirect stubs for the documentation's old address.

The docs used to be served under the app at
https://openflume.github.io/OpenFLUME/docs/. They now live at
https://openflume.github.io/ (built by the OpenFLUME/openflume.github.io
repository from this repository's site/). This writes one small HTML page per
docs page into <out>/, each redirecting to the same page on the new site, so
links already shared keep working. deploy.yml publishes <out> with the app.

    python3 tools/build-docs-redirects.py [OUT_DIR]   # default crates/app/dist/docs
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DOCS = ROOT / "docs"
NEW_SITE = "https://openflume.github.io/"
SKIPPED_DIRS = {"public", "figures"}


def markdown_files(directory: Path) -> list[Path]:
    found: list[Path] = []
    for entry in sorted(directory.iterdir()):
        if entry.is_dir():
            if entry.name not in SKIPPED_DIRS:
                found.extend(markdown_files(entry))
        elif entry.name.endswith(".md"):
            found.append(entry)
    return found


def page_path(relative_md: str) -> str:
    """docs/a/b.md -> "a/b.html"; docs/a/index.md -> "a/"."""
    if relative_md == "index.md":
        return ""
    if relative_md.endswith("/index.md"):
        return relative_md[: -len("index.md")]
    return relative_md[: -len(".md")] + ".html"


def stub(target: str) -> str:
    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Moved to {target}</title>
<link rel="canonical" href="{target}">
<meta name="robots" content="noindex">
<meta http-equiv="refresh" content="0; url={target}">
<script>location.replace({json.dumps(target)} + location.hash);</script>
</head>
<body>The OpenFLUME documentation has moved to <a href="{target}">{target}</a>.</body>
</html>
"""


def main() -> None:
    out = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "crates" / "app" / "dist" / "docs"
    count = 0
    for file in markdown_files(DOCS):
        page = page_path(file.relative_to(DOCS).as_posix())
        out_file = out / (page + "index.html" if page == "" or page.endswith("/") else page)
        out_file.parent.mkdir(parents=True, exist_ok=True)
        out_file.write_text(stub(NEW_SITE + page), encoding="utf-8")
        count += 1
    print(f"wrote {count} redirect stubs to {out}/")


if __name__ == "__main__":
    main()
