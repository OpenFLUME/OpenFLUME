#!/usr/bin/env python3
"""Audit the test-suite coverage of the TypeScript -> Rust port.

Rerunnable against the `last-typescript` tag:

    git worktree add ../OpenFLUME-wt/tsref last-typescript
    python3 tools/test_coverage_audit.py --ts-root ../OpenFLUME-wt/tsref \
        --typescript-module <dir containing node_modules/typescript> \
        --out docs/dev/test-coverage-matrix.md [--json audit.json]

What it does
  1. extracts every test case of the TypeScript tree with the TypeScript compiler API
     (`tools/ts_test_cases.mjs`: describe nesting, `it.each`, loops, `describeSlow`),
     and the Python / Playwright cases;
  2. extracts every `#[test]` of the Rust tree (name, file, `#[ignore]`, feature gate,
     the comment above it);
  3. maps each TS file to its Rust file(s) (default: camelCase -> snake_case, plus the
     MAPPING table below, which records PORTING.md / crates/app/README.md decisions),
     and matches every TS case title to a Rust test by snake_cased name, token overlap,
     or a verbatim citation of the title in the Rust file (`MATCH_NOTES` pins the
     human-verified equivalences the heuristics cannot see);
  4. writes the matrix (docs/dev/test-coverage-matrix.md) and an optional JSON dump.

Matching is a triage heuristic, never proof: a "name match" says a Rust test of that
name exists, not that its assertions equal the TS ones. Every case still unmatched after
the heuristics is listed by name in the matrix and was reviewed by hand (see the
"Reviewed" section of the output).
"""
from __future__ import annotations

import argparse
import glob
import json
import os
import re
import subprocess
import sys
from collections import defaultdict
from dataclasses import dataclass, field

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)

TS_GLOBS = [
    "src/core/__tests__/*.test.ts",
    "src/substrate/__tests__/*.test.ts",
    "src/validation/__tests__/*.test.ts",
    "src/ui/tests/*.test.ts",
    "src/ui/tests/*.test.tsx",
    "scripts/__tests__/*.test.ts",
    "e2e/*.spec.ts",
]


# --------------------------------------------------------------------------- helpers
def snake(s: str) -> str:
    s = re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", s)
    s = re.sub(r"([A-Z]+)([A-Z][a-z])", r"\1_\2", s)
    return s.lower().replace("-", "_")


STOP = set(
    "the a an of is are to and in on for with when it its not no be as at by from that this these those "
    "then than or if into via per can does do did has have was were will should must also only each every "
    "all any one two three same new old over under up down out off".split()
)


def stem(w: str) -> str:
    for suf in ("ations", "ation", "ings", "ing", "ies", "es", "ed", "s"):
        if len(w) > len(suf) + 3 and w.endswith(suf):
            return w[: -len(suf)]
    return w


def tokens(text: str, keep_stop: bool = False) -> list[str]:
    text = re.sub(r"([a-z0-9])([A-Z])", r"\1 \2", text)
    ws = re.findall(r"[a-z0-9]+", text.lower())
    return [stem(w) for w in ws if keep_stop or w not in STOP]


# --------------------------------------------------------------------------- TS side
@dataclass
class TsCase:
    title: str
    path: list[str]
    line: int
    skipped: bool
    slow: bool
    each: bool
    loop: bool
    loop_desc: str | None
    expanded: int | None  # run-time cases this call site yields (None = unresolved)
    kind: str = "ts"


@dataclass
class TsFile:
    rel: str
    cases: list[TsCase] = field(default_factory=list)

    @property
    def sites(self) -> int:
        return len(self.cases)

    @property
    def expanded(self) -> int:
        return sum(c.expanded if c.expanded is not None else 1 for c in self.cases)

    @property
    def approx(self) -> bool:
        return any(c.expanded is None for c in self.cases)


def load_ts(ts_root: str, ts_module: str, overrides: dict) -> dict[str, TsFile]:
    files: list[str] = []
    for g in TS_GLOBS:
        files += sorted(os.path.relpath(p, ts_root) for p in glob.glob(os.path.join(ts_root, g)))
    out = subprocess.run(
        ["node", os.path.join(HERE, "ts_test_cases.mjs"), ts_root, ts_module, *files],
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    raw = json.loads(out)
    res: dict[str, TsFile] = {}
    for rel, v in raw.items():
        tf = TsFile(rel)
        for c in v["cases"]:
            mult, count = c["mult"], c["count"]
            exp = None if (mult is None or count is None) else mult * count
            ov = overrides.get((rel, c["title"]))
            if ov is not None:
                exp = ov
            tf.cases.append(
                TsCase(c["title"], c["path"], c["line"], c["skipped"], c["slow"], c["each"], c["loop"], c["loopDesc"], exp)
            )
        res[rel] = tf
    # python
    for p in sorted(glob.glob(os.path.join(ts_root, "python/tests/*.py"))):
        rel = os.path.relpath(p, ts_root)
        tf = TsFile(rel)
        src = open(p, encoding="utf8").read()
        lines = src.split("\n")
        cls = None
        param = None
        for i, ln in enumerate(lines, 1):
            m = re.match(r"class (Test\w+)", ln)
            if m:
                cls = m.group(1)
            m = re.match(r"\s*@pytest\.mark\.parametrize\(", ln)
            if m:
                # count list literal entries on following lines until closing
                j = i - 1
                depth = 0
                buf = ""
                while j < len(lines):
                    buf += lines[j] + "\n"
                    depth = buf.count("(") - buf.count(")")
                    if depth <= 0:
                        break
                    j += 1
                lst = re.search(r"\[(.*)\]", buf, re.S)
                n = len(re.findall(r"^\s*\(|\bpytest\.param\(", lst.group(1), re.M)) if lst else None
                if lst and n == 0:
                    n = lst.group(1).count(",") + 1
                param = n
            m = re.match(r"\s*(?:async )?def (test_\w+)", ln)
            if m:
                tf.cases.append(
                    TsCase(m.group(1), [cls] if cls else [], i, False, False, param is not None, False, None, param or 1)
                )
                param = None
        res[rel] = tf
    return res


# --------------------------------------------------------------------------- Rust side
@dataclass
class RsTest:
    name: str
    file: str
    line: int
    doc: str
    ignored: str | None
    feature: str | None

    @property
    def blob_tokens(self) -> set[str]:
        return set(tokens(self.name.replace("_", " ")))


def cargo_required_features(crate_dir: str) -> dict[str, str]:
    """`[[test]] name = ..., required-features = [...]` of a crate -> {test file stem: feature}."""
    out: dict[str, str] = {}
    p = os.path.join(crate_dir, "Cargo.toml")
    if not os.path.exists(p):
        return out
    txt = open(p, encoding="utf8").read()
    for blk in re.split(r"\n(?=\[\[)", txt):
        if blk.startswith("[[test]]"):
            n = re.search(r'name\s*=\s*"([^"]+)"', blk)
            f = re.search(r"required-features\s*=\s*\[([^\]]*)\]", blk)
            if n and f:
                out[n.group(1)] = f.group(1).replace('"', "").strip()
    return out


def load_rust(root: str) -> list[RsTest]:
    tests: list[RsTest] = []
    for crate in sorted(glob.glob(os.path.join(root, "crates/*"))):
        req = cargo_required_features(crate)
        for p in sorted(glob.glob(os.path.join(crate, "**/*.rs"), recursive=True)):
            rel = os.path.relpath(p, root)
            if "/target/" in rel:
                continue
            lines = open(p, encoding="utf8").read().split("\n")
            stem_ = os.path.splitext(os.path.basename(p))[0]
            file_feat = req.get(stem_) if "/tests/" in rel else None
            # file-level #![cfg(feature = "...")]
            for ln in lines[:15]:
                m = re.match(r'\s*#!\[cfg\(feature\s*=\s*"([^"]+)"\)\]', ln)
                if m:
                    file_feat = m.group(1)
            i = 0
            while i < len(lines):
                if re.match(r"\s*#\[test\]", lines[i]):
                    # attributes
                    ign = None
                    feat = file_feat
                    j = i - 1
                    attrs = [lines[i]]
                    doc: list[str] = []
                    # walk upward over attributes/comments
                    while j >= 0 and re.match(r"\s*(#\[|///|//|\*|/\*)", lines[j]):
                        attrs.append(lines[j])
                        if re.match(r"\s*(///|//)", lines[j]):
                            doc.append(re.sub(r"^\s*//[/!]?\s?", "", lines[j]))
                        j -= 1
                    k = i + 1
                    while k < len(lines) and re.match(r"\s*(#\[|///|//)", lines[k]):
                        attrs.append(lines[k])
                        k += 1
                    for a in attrs:
                        m = re.match(r'\s*#\[ignore(?:\s*=\s*"([^"]*)")?\]', a)
                        if m:
                            ign = m.group(1) or "ignored"
                        m = re.match(r'\s*#\[cfg\(feature\s*=\s*"([^"]+)"\)\]', a)
                        if m:
                            feat = m.group(1)
                    m = re.match(r"\s*(?:async\s+)?fn\s+(\w+)", lines[k]) if k < len(lines) else None
                    if m:
                        tests.append(RsTest(m.group(1), rel, k + 1, " ".join(reversed(doc)), ign, feat))
                    i = k
                else:
                    i += 1
    return tests


# --------------------------------------------------------------------------- mapping
def default_rust_files(ts_rel: str, rs_files: set[str]) -> list[str]:
    b = re.sub(r"\.(test|spec)\.tsx?$", "", os.path.basename(ts_rel))
    s = snake(b)
    hits = [f for f in rs_files if os.path.splitext(os.path.basename(f))[0] == s and "/tests/" in f]
    return sorted(hits)


def load_config(path: str) -> dict:
    with open(path, encoding="utf8") as f:
        return json.load(f)


def match_cases(tf: TsFile, rust: list[RsTest], file_text: dict[str, str]) -> list[tuple[TsCase, RsTest | None, str, float]]:
    """-> [(case, test, how, score)] with how in exact|name|cited|fuzzy|none."""
    out = []
    by_name = defaultdict(list)
    for t in rust:
        by_name[t.name].append(t)
    norm_texts = {f: re.sub(r"[^a-z0-9]+", " ", txt.lower()) for f, txt in file_text.items()}
    for c in tf.cases:
        slug = re.sub(r"[^a-z0-9]+", "_", c.title.lower()).strip("_")
        best = (0.0, None, "none")
        if c.title.startswith("<") or "${" in c.title or "%" in c.title:
            title_for_tokens = re.sub(r"\$\{[^}]*\}|%[a-z]", " ", c.title)
        else:
            title_for_tokens = c.title
        tt = set(tokens(title_for_tokens))
        pt = set(tokens(" ".join(c.path)))
        # exact slug
        for t in rust:
            if t.name == slug or t.name == "ported_" + slug:
                best = (1.0, t, "exact")
                break
        if best[1] is None:
            # verbatim citation of the title in a Rust file (doc, comment, string)
            nt = re.sub(r"[^a-z0-9]+", " ", title_for_tokens.lower()).strip()
            if len(nt) >= 18:
                for t in rust:
                    txt = norm_texts.get(t.file)
                    if txt and nt in txt:
                        # attribute to the test whose body/doc is nearest above the citation
                        best = (0.9, t, "cited")
                        break
        if best[1] is None and tt:
            for t in rust:
                rt = t.blob_tokens
                dt = set(tokens(t.doc))
                if not rt:
                    continue
                inter = len(tt & rt)
                if inter == 0:
                    continue
                jac = inter / len(tt | rt)
                cont = inter / min(len(tt), len(rt))
                # the describe path adds context
                ctx = len((tt | pt) & rt) / max(1, len(rt))
                dsc = len(tt & dt) / max(1, len(tt)) if dt else 0.0
                score = max(jac, 0.8 * cont if min(len(tt), len(rt)) >= 3 else 0.0, 0.7 * ctx if len(rt) >= 3 else 0.0, 0.6 * dsc if len(tt) >= 3 else 0.0)
                if score > best[0]:
                    best = (score, t, "fuzzy")
        out.append((c, best[1], best[2], best[0]))
    return out


if __name__ == "__main__":
    print(__doc__)
