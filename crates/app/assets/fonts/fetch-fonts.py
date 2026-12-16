# /// script
# requires-python = ">=3.10"
# dependencies = []
# ///
"""Fetch the UI typefaces.

    uv run crates/app/assets/fonts/fetch-fonts.py

* IBM Plex Sans Regular and SemiBold, IBM Plex Mono Regular: the static
  TTFs (`fonts/complete/ttf`) of the official IBM Plex release archives on
  GitHub (github.com/IBM/plex), pinned below by tag and SHA-256.  SIL OFL 1.1
  with the Reserved Font Name "Plex" (`LICENSE-plex.txt`, copied from the
  archive).  The files are bundled unmodified: no subsetting, no feature
  freezing, so the names stay IBM's.  Only the weights the type tokens use are
  bundled (`ui::tokens::font`).
* Plex Sans's default figures are already tabular (every digit advances
  600/1000 em), so aligned numbers need no `tnum` (which egui could not
  select anyway) and no derivative font.
* The fallback for what Plex lacks (ˣ, ⋯ and other math operators, and
  Greek in the Mono face) is `noto-sans-fallback.ttf`, built by
  `subset-fallback.py`; `tests/design_tokens.rs` and
  `tests/glyph_coverage.rs` check the coverage.
"""

import hashlib
import io
import urllib.parse
import urllib.request
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
RELEASES = "https://github.com/IBM/plex/releases/download"

# (release tag, archive, member in the archive, bundled name, SHA-256)
FILES = [
    (
        "@ibm/plex-sans@1.3.6",
        "ibm-plex-sans.zip",
        "ibm-plex-sans/fonts/complete/ttf/IBMPlexSans-Regular.ttf",
        "IBMPlexSans-Regular.ttf",
        "b47ebd72b5ce53b60f909033ff84d6fc12358cc147e2981f8c321ad3f36246b6",
    ),
    (
        "@ibm/plex-sans@1.3.6",
        "ibm-plex-sans.zip",
        "ibm-plex-sans/fonts/complete/ttf/IBMPlexSans-SemiBold.ttf",
        "IBMPlexSans-SemiBold.ttf",
        "c51119b25f4a296da2b66edf3201b9aa1735091ed7efc1fca0313346f3851a4d",
    ),
    (
        "@ibm/plex-sans@1.3.6",
        "ibm-plex-sans.zip",
        "ibm-plex-sans/LICENSE.txt",
        "LICENSE-plex.txt",
        None,
    ),
    (
        "@ibm/plex-mono@2.5.0",
        "ibm-plex-mono.zip",
        "ibm-plex-mono/fonts/complete/ttf/IBMPlexMono-Regular.ttf",
        "IBMPlexMono-Regular.ttf",
        "7c6fbddca4b700be918f5f6183d9bd4464fa427fe435f0b480d77fe2bb8c5a43",
    ),
]


def fetch(tag: str, archive: str) -> zipfile.ZipFile:
    url = f"{RELEASES}/{urllib.parse.quote(tag, safe='')}/{archive}"
    return zipfile.ZipFile(io.BytesIO(urllib.request.urlopen(url, timeout=300).read()))


def main() -> None:
    archives: dict[tuple[str, str], zipfile.ZipFile] = {}
    for tag, archive, member, name, sha in FILES:
        z = archives.get((tag, archive))
        if z is None:
            z = archives[(tag, archive)] = fetch(tag, archive)
        data = z.read(member)
        if sha is not None and hashlib.sha256(data).hexdigest() != sha:
            raise SystemExit(f"{name}: SHA-256 differs from the pinned release")
        if sha is None:
            # the licence text ships with CRLF line ends; the repository's are LF
            data = data.replace(b"\r\n", b"\n")
        (HERE / name).write_bytes(data)
        print(name, len(data), "bytes")


if __name__ == "__main__":
    main()
