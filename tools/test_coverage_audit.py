#!/usr/bin/env python3
"""Audit the test-suite coverage of the TypeScript -> Rust port.

Rerunnable against the `last-typescript` tag::

    git worktree add ../OpenFLUME-wt/tsref last-typescript
    python3 tools/test_coverage_audit.py --ts-root ../OpenFLUME-wt/tsref \\
        --typescript-module <dir of an installed `typescript` package> \\
        --out docs/dev/test-coverage-matrix.md [--json audit.json]

What it does
  1. extracts every test case of the TypeScript tree with the TypeScript compiler API
     (`tools/ts_test_cases.mjs`: titles, `describe` nesting, `it.each`, loops,
     `describeSlow`), plus the Python (`python/tests`) cases by regex;
  2. extracts every `#[test]` of the Rust tree (name, file, `#[ignore]`, feature gate,
     the comment above it);
  3. maps each TS file to its Rust pool (POOLS below: the default is camelCase ->
     snake_case, the table records docs/dev/porting-record.md / crates/app/README.md decisions) and
     matches each TS case title to a Rust test: exact snake_cased name, verbatim title
     citation, or token overlap of the title (+ describe path) with the test name and
     the comment above it;
  4. applies the recorded dispositions (INTENTIONAL: reasons from docs/dev/porting-record.md and
     crates/app/README.md; E2E: the Playwright -> egui_kittest/state-test mapping) to
     the cases that stay unmatched, and writes the matrix.

Matching is a triage heuristic, not proof: a name match says a Rust test of that name
exists, not that its assertions equal the TS ones.  The numerical files (core,
validation, substrate, scripts) were additionally reviewed by hand for every case
whose match score was below 0.8; the matrix lists the cases that stay unmatched by
name.  The UI-logic files are matched by name only.
"""
from __future__ import annotations

import argparse
import glob
import json
import os
import re
import subprocess
import sys
from collections import Counter, defaultdict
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


def tokens(text: str) -> list[str]:
    text = re.sub(r"([a-z0-9])([A-Z])", r"\1 \2", text)
    return [stem(w) for w in re.findall(r"[a-z0-9]+", text.lower()) if w not in STOP]


def base(rel: str) -> str:
    return re.sub(r"\.(test|spec)\.tsx?$|\.py$", "", os.path.basename(rel))


# --------------------------------------------------------------------------- TS side


@dataclass
class TsCase:
    title: str
    path: list[str]
    line: int
    skipped: bool
    slow: bool
    expanded: int | None  # run-time cases of this call site (None: not statically resolvable)
    body: str = ""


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


# Loop-generated sites whose multiplier the AST cannot resolve (it iterates a value
# computed at run time).  Values read from the TS source by hand.
EXPANSION_OVERRIDES = {
    ("src/core/__tests__/realFluid.test.ts", "${name}: T→h→T round-trip < 1e-6 K"): 8,
    ("src/core/__tests__/realFluid.test.ts", "${name}: T→u→T round-trip < 1e-6 K"): 8,
    ("src/ui/tests/examples.test.ts", "validates with zero errors"): 14,
    ("src/ui/tests/examples.test.ts", "solveSteady converges and invariants hold"): 8,
    ("src/ui/tests/examples.test.ts", "solveTransient converges and invariants hold"): 6,
}


def load_ts(ts_root: str, ts_module: str) -> dict[str, TsFile]:
    files: list[str] = []
    for g in TS_GLOBS:
        files += sorted(os.path.relpath(p, ts_root) for p in glob.glob(os.path.join(ts_root, g)))
    out = subprocess.run(
        ["node", os.path.join(HERE, "ts_test_cases.mjs"), ts_root, ts_module, *files],
        check=True, capture_output=True, text=True,
    ).stdout
    res: dict[str, TsFile] = {}
    for rel, v in json.loads(out).items():
        tf = TsFile(rel)
        for c in v["cases"]:
            exp = None if (c["mult"] is None or c["count"] is None) else c["mult"] * c["count"]
            exp = EXPANSION_OVERRIDES.get((rel, c["title"]), exp)
            tf.cases.append(TsCase(c["title"], c["path"], c["line"], c["skipped"], c["slow"], exp, c.get("body", "")))
        res[rel] = tf
    for p in sorted(glob.glob(os.path.join(ts_root, "python/tests/*.py"))):
        rel = os.path.relpath(p, ts_root)
        tf = TsFile(rel)
        for i, ln in enumerate(open(p, encoding="utf8").read().split("\n"), 1):
            m = re.match(r"\s*def (test_\w+)", ln)
            if m:
                tf.cases.append(TsCase(m.group(1), [], i, False, False, 1))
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
    body: str = ""


def required_features(crate_dir: str) -> dict[str, str]:
    out: dict[str, str] = {}
    p = os.path.join(crate_dir, "Cargo.toml")
    if os.path.exists(p):
        for blk in re.split(r"\n(?=\[\[)", open(p, encoding="utf8").read()):
            if blk.startswith("[[test]]"):
                n = re.search(r'name\s*=\s*"([^"]+)"', blk)
                f = re.search(r"required-features\s*=\s*\[([^\]]*)\]", blk)
                if n and f:
                    out[n.group(1)] = f.group(1).replace('"', "").strip()
    return out


def load_rust(root: str) -> list[RsTest]:
    tests: list[RsTest] = []
    for crate in sorted(glob.glob(os.path.join(root, "crates/*"))):
        req = required_features(crate)
        for p in sorted(glob.glob(os.path.join(crate, "**/*.rs"), recursive=True)):
            rel = os.path.relpath(p, root)
            lines = open(p, encoding="utf8").read().split("\n")
            file_feat = req.get(os.path.splitext(os.path.basename(p))[0]) if "/tests/" in rel else None
            for ln in lines[:15]:
                m = re.match(r'\s*#!\[cfg\(feature\s*=\s*"([^"]+)"\)\]', ln)
                if m:
                    file_feat = m.group(1)
            i = 0
            while i < len(lines):
                if re.match(r"\s*#\[test\]", lines[i]):
                    ign, feat, doc = None, file_feat, []
                    j = i - 1
                    while j >= 0 and re.match(r"\s*(#\[|///|//)", lines[j]):
                        if re.match(r"\s*//", lines[j]):
                            doc.append(re.sub(r"^\s*//[/!]?\s?", "", lines[j]))
                        j -= 1
                    k = i
                    attrs = [lines[i]]
                    k = i + 1
                    while k < len(lines) and re.match(r"\s*(#\[|///|//)", lines[k]):
                        attrs.append(lines[k])
                        k += 1
                    for a in attrs + lines[j + 1 : i]:
                        m = re.match(r'\s*#\[ignore(?:\s*=\s*"([^"]*)")?\]', a)
                        if m:
                            ign = m.group(1) or "ignored"
                        m = re.match(r'\s*#\[cfg\(feature\s*=\s*"([^"]+)"\)\]', a)
                        if m:
                            feat = m.group(1)
                    m = re.match(r"\s*(?:async\s+)?fn\s+(\w+)", lines[k]) if k < len(lines) else None
                    if m:
                        depth, e = 0, k
                        while e < len(lines):
                            depth += lines[e].count("{") - lines[e].count("}")
                            if depth <= 0 and "{" in "".join(lines[k : e + 1]):
                                break
                            e += 1
                        tests.append(RsTest(m.group(1), rel, k + 1, " ".join(reversed(doc)), ign, feat,
                                            "\n".join(lines[k : e + 1])))
                    i = k
                else:
                    i += 1
    return tests


# --------------------------------------------------------------------------- pools
# TS test basename -> Rust test-file stems (crate-qualified when ambiguous).  The
# default for a core/validation/substrate file is its snake_case name.

CORE = "core"
POOLS: dict[str, list[str]] = {
    # core
    "components": ["core/components", "core/jacobian_consistency"],
    "components2": ["core/components", "core/jacobian_consistency", "core/solver"],
    "darrHartwig": ["core/dar_hartwig", "core/correlations_golden"],
    "externalTransport": ["core/external_transport", "core/external_transport_validation"],
    "fluidFrontTransport": ["core/fluid_front", "core/tt_wf_network", "core/correlations_golden"],
    "usercode": ["core/usercode_expression", "core/usercode_sandbox"],
    "usercodeIntegration": ["core/declarative_components", "core/logic_runtime", "core/text_projection", "core/controllers"],
    "thermal": ["core/thermal", "core/thermal_validation"],
    "solver": ["core/solver", "core/validate_network"],
    "transient": ["core/transient", "core/validate_network"],
    "realFluid": ["core/real_fluid", "core/validate_network", "core/real_fluid_counters", "core/real_fluid_threads"],
    "twoPhaseFlow": ["core/two_phase_flow", "core/validate_network"],
    "closureFluidState": ["core/closure_fluid_state", "core/validate_network"],
    "multiFluid": ["core/multi_fluid", "core/fluid_assignment"],
    "coreCleanup": ["core/core_cleanup", "core/fluid_assignment"],
    "ttWf": ["core/tt_wf", "core/correlations_golden"],
    "textProjection": ["core/text_projection"],
    "serve": ["cli/serve", "cli/cli"],
    # UI suites that run the solver (core / validation crates)
    "cavitatingVenturi@ui": ["core/cavitating_venturi_ui"],
    "chilldown": ["core/chilldown"],
    "chilldownBaseline": ["validation/chilldown_baseline"],
    "chilldownFlowModel": ["validation/chilldown_flow_model"],
    "chilldownTwoPhase": ["validation/chilldown_two_phase_validation", "validation/chilldown_two_phase"],
    "chilldownWallModel": ["validation/chilldown_wall_model"],
    "examples": ["core/examples", "app/examples"],
    "gfssp-benchmarks": ["core/gfssp_benchmarks"],
    "integration": ["core/integration"],
    "leeMartin": ["core/lee_martin"],
    "lh2StorageTank": ["core/lh2_storage_tank"],
    "nureth": ["core/nureth"],
    "sanity-examples": ["core/sanity_examples"],
    "reactingJunction": ["core/combustion", "app/junction_ui"],
    "repeat@ui": ["core/repeat"],
    "repeatGuardParity": ["core/repeat_guard_parity", "app/repeat_selection"],
    "resultFindings": ["core/result_findings"],
    # UI logic -> crates/app/tests
    "advancedComponents": ["core/advanced_components", "core/library_components", "app/component_library"],
    "analysisShell": ["app/run_records", "app/shell_state", "app/results_ui", "app/view_policy"],
    "canvasDnd": ["app/view_policy", "app/canvas_geometry"],
    "canvasGeometry": ["app/canvas_geometry"],
    "canvasLayout": ["app/canvas_geometry"],
    "canvasVisibility": ["app/view_policy"],
    "channelContext": ["app/channel_export", "app/channels", "app/channel_views"],
    "channelExplorer": ["app/channel_views", "app/channels", "app/format"],
    "channelExplorerComponent": ["app/results_ui", "app/channels", "app/channel_views", "app/plot_view"],
    "channelViews": ["app/channel_views", "app/plot_view"],
    "channels": ["app/channels"],
    "chartMath": ["app/chart_math", "app/units"],
    "colorData": ["app/color_data"],
    "componentAuthoring": ["app/component_library"],
    "componentLibrary": ["app/component_library"],
    "componentRegistry": ["app/view_policy"],
    "connectionGeometry": ["app/canvas_geometry"],
    "connectionRules": ["app/canvas_geometry"],
    "convergenceDiary": ["app/convergence_diary"],
    "convergenceDiarySection": ["app/convergence_diary", "app/ui_smoke", "app/results_ui"],
    "csv": ["app/channel_export"],
    "diaryPresentation": ["app/convergence_diary"],
    "entitySummary": ["app/shell_state"],
    "exampleLink": ["app/examples", "app/ui_smoke"],
    "examplesTextRoundTrip": ["app/examples", "core/ts_examples"],
    "flowPath": ["app/flow_plots"],
    "format": ["app/format"],
    "formulaBrowserLayout": ["app/formula_chips"],
    "formulaCompletion": ["app/formula_completion"],
    "formulaExpressionEditor": ["app/formula_chips", "app/ui_smoke"],
    "formulaUnitInput": ["app/formula_completion", "app/formula_chips", "app/units"],
    "groups": ["core/groups", "app/store_actions"],
    "junctionUi": ["app/junction_ui"],
    "labelLayout": ["app/view_policy", "app/canvas_geometry"],
    "modelText": ["app/text_model"],
    "physicalLayout": ["app/projection3d"],
    "plotSeries": ["app/flow_plots", "app/plot_view"],
    "problemTemplates": ["app/examples"],
    "projection3d": ["app/projection3d"],
    "provenance": ["app/provenance"],
    "repeatDialog": ["app/repeat_selection", "core/repeat"],
    "repeatStore": ["app/repeat_selection"],
    "resultPlots": ["app/flow_plots", "app/plot_view"],
    "runController": ["app/run_controller"],
    "runDiarySession": ["app/run_records", "app/convergence_diary"],
    "runHistory": ["app/run_records", "app/run_controller"],
    "runPreflight": ["app/component_library"],
    "runsFile": ["app/run_records"],
    "scheduleParse": ["app/view_policy"],
    "selectionInspect": ["app/run_records"],
    "settingsJson": ["app/view_policy"],
    "solverWorker": ["app/solver_runner"],
    "splitPipeDialog": ["app/repeat_selection", "core/split_pipe"],
    "storeActions": ["app/store_actions", "app/run_controller"],
    "sweepStore": ["app/sweep_store"],
    "sweepSummary": ["app/sweep_summary"],
    "sweepTargets": ["app/sweep_targets"],
    "sweepUi": ["app/sweep_ui"],
    "sweepVariants": ["app/sweep_variants"],
    "textModelSync": ["app/text_model"],
    "units": ["app/units"],
    "workerClient": ["app/solver_runner", "app/run_controller"],
    "workerProtocol": ["app/solver_runner"],
    "workspaceLayout": ["app/view_policy"],
    "zoomTiers": ["app/view_policy"],
}
# component/UI-test files with no per-file pool: any egui test may carry their logic
APP_ALL = ["app/*"]
EXPLICIT_APP_ALL = {
    "convectionModel", "errorBoundary", "kTablePanel", "moduleSmoke", "multiPropertyPanel", "namedFluidsUi",
    "pidSymbols", "propertyPanelGaps", "settingsFluidPicker", "settingsPhysics", "settingsTabs", "shellComponents",
    "solidPropertyField", "solidPropertyModes", "speciesEditor", "utils",
}

UI_THRESHOLD = 0.55
CORE_THRESHOLD = 0.40


def pool_for(rel: str, rust: list[RsTest]) -> list[RsTest]:
    b = base(rel)
    key = b + "@ui" if (rel.startswith("src/ui/") and b + "@ui" in POOLS) else b
    if key in POOLS:
        spec = POOLS[key]
    elif b in EXPLICIT_APP_ALL:
        spec = APP_ALL
    else:
        crate = "validation" if rel.startswith("src/validation") else "core"
        spec = [f"{crate}/{snake(b)}"]
    out = []
    for s in spec:
        crate, stem_ = s.split("/")
        for t in rust:
            parts = t.file.split("/")
            if parts[1] != crate:
                continue
            if stem_ == "*":
                if "/tests/" in t.file:
                    out.append(t)
            elif os.path.splitext(parts[-1])[0] == stem_ and "/tests/" in t.file:
                out.append(t)
    return out


# --------------------------------------------------------------------------- matching


def match_file(tf: TsFile, pool: list[RsTest], texts: dict[str, str], threshold: float):
    norm = {f: re.sub(r"[^a-z0-9]+", " ", t.lower()) for f, t in texts.items()}
    pool_files = {t.file for t in pool}
    res = []
    for c in tf.cases:
        slug = re.sub(r"[^a-z0-9]+", "_", c.title.lower()).strip("_")
        title = re.sub(r"\$\{[^}]*\}|%[a-z]|\$\w+", " ", c.title)
        tt, pt = set(tokens(title)), set(tokens(" ".join(c.path)))
        best: tuple[float, RsTest | None, str] = (0.0, None, "none")
        for t in pool:
            if t.name == slug:
                best = (1.0, t, "exact")
                break
        if best[1] is None:
            nt = re.sub(r"[^a-z0-9]+", " ", title.lower()).strip()
            if len(nt) >= 18:
                for f in sorted(pool_files):
                    if nt in norm.get(f, ""):
                        cand = next((t for t in pool if t.file == f), None)
                        best = (0.9, cand, "cited")
                        break
        if best[1] is None and tt:
            for t in pool:
                rt = set(tokens(t.name.replace("_", " ")))
                dt = set(tokens(t.doc))
                if not rt:
                    continue
                inter = len(tt & rt)
                if not inter:
                    continue
                jac = inter / len(tt | rt)
                cont = inter / min(len(tt), len(rt))
                ctx = len((tt | pt) & rt) / max(1, len(rt))
                dsc = len(tt & dt) / max(1, len(tt)) if dt else 0.0
                score = max(
                    jac,
                    0.8 * cont if min(len(tt), len(rt)) >= 3 else 0.0,
                    0.7 * ctx if len(rt) >= 3 else 0.0,
                    0.6 * dsc if len(tt) >= 3 else 0.0,
                )
                if score > best[0]:
                    best = (score, t, "name")
        ok = best[1] is not None and best[0] >= threshold
        res.append((c, best[1] if ok else None, best[0], best[2] if ok else "none"))
    return res


JS_COMMON = set("""expect toBe toEqual toBeCloseTo toBeLessThan toBeGreaterThan toBeDefined toBeUndefined toHaveLength toThrow
toContain toMatchObject toBeNull toBeTruthy toBeFalsy toHaveProperty toBeLessThanOrEqual toBeGreaterThanOrEqual
const function return await async length push filter forEach reduce includes Object keys values entries Math floor
round abs undefined null true false describe test beforeAll beforeEach afterEach slice join find some every concat
String Number Array isFinite console log import export from type interface default else while break continue throw
new this class extends""".split())


def idents_ts(body: str) -> set[str]:
    out = set()
    for w in re.findall(r"\b[A-Za-z][A-Za-z0-9]{4,}\b", body):
        if w in JS_COMMON:
            continue
        out.add(snake(w))
    return out


def idents_rs(body: str) -> set[str]:
    return set(re.findall(r"[a-z][a-z0-9_]{4,}", body))


def api_match(tf: TsFile, unmatched: list[TsCase], pool: list[RsTest]):
    """Secondary match for merged ports: the Rust test calls the same (snake_cased)
    API names as the TS case body.  Needs >= 3 shared identifiers covering >= 60 % of
    the (up to 6) most specific identifiers of the TS body."""
    # identifiers common to most cases of the file are helpers, not evidence
    allids = [idents_ts(c.body) for c in tf.cases]
    freq = Counter(i for s in allids for i in s)
    n = max(1, len(tf.cases))
    rs_ids = [(t, idents_rs(t.body)) for t in pool]
    res = {}
    for c in unmatched:
        ids = {i for i in idents_ts(c.body) if freq[i] / n <= 0.34 or n < 4}
        if len(ids) < 3:
            continue
        # keep the most distinctive: appear in the fewest Rust pool tests
        rarity = {i: sum(1 for _, r in rs_ids if i in r) for i in ids}
        cand = sorted((i for i in ids if rarity[i] > 0), key=lambda i: (rarity[i], i))[:6]
        if len(cand) < 3:
            continue
        best = (0.0, None)
        for t, r in rs_ids:
            sh = sum(1 for i in cand if i in r)
            sc = sh / len(cand)
            if sh >= 3 and sc > best[0]:
                best = (sc, t)
        if best[1] is not None and best[0] >= 0.6:
            res[id(c)] = best
    return res


# --------------------------------------------------------------------------- dispositions

REASON_TSX = "React component DOM test: the UI is egui (crates/app); no DOM to assert on. Behaviour that is pure state/logic is asserted in the named crates/app/tests files, rendering is covered by the egui_kittest smoke tests (ui_smoke.rs, results_ui.rs, sweep_ui_smoke.rs)"
REASON_WORKER = "JS Web-Worker/protocol plumbing replaced by the Rust SolveBackend (ThreadBackend / wasm WorkerBackend) with JSON messages; its contract is tested in crates/app/tests/solver_runner.rs and run_controller.rs (crates/app/README.md 'Running solves')"

# (basename, case-title regex, reason). Applied to cases left unmatched by name.
INTENTIONAL: list[tuple[str, str, str]] = [
    ("analysisShell", r"AnalysisDisclosure", REASON_TSX),
    ("pidSymbols", r".", "crates/app/README.md §2.15: P&ID glyphs are deliberately simple painted glyphs, not the PidSymbol.tsx artwork; the symbol geometry has no behavioural contract"),
    ("channelContext", r"^(focused|accepts a ChannelId|handles missing references|group selection|reads only the captured|never mutates the config|maps every point|centers degenerate|lays out a graph|identical coordinates)", "crates/app/README.md §7: the focus-context graph / network graph / layout of channelContext.ts is not called by anything in the TypeScript UI (only by its own tests) and was not ported"),
    ("channelViews", r"^(composes one axis|splits unit-unsafe|keeps a quantity-homogeneous|appends dashed|resamples|skips ragged|a steady current|handles empty/garbage|derives finite rows|adds baselineValue|omits baseline|is finite-only|yields no rows|preset view|custom view|honors the cap)", "crates/app/README.md §7: the aggregate chart / row composition of channelViews.ts is not called by the TypeScript UI and was not ported (the registry, presets and channel selection are ported)"),
    ("canvasDnd", r".", "HTML5 drag payload (DataTransfer MIME) of the React palette; egui drag-and-drop passes typed payloads in-process, so there is no serialisation contract to test"),
    ("labelLayout", r".", "no Rust module: labelLayout.ts (greedy screen-space AABB culling + `Name ×N` aggregation, fed through a React context) is replaced by the density-tier label policy of crates/app/src/state/zoom_tiers.rs (tested in crates/app/tests/view_policy.rs: dense_graphs_escalate_the_full_and_names_thresholds, the_declutter_verdict_applies_at_the_names_tier_but_selection_outranks_it, sparse_keeps_only_pointed_at_and_pinned_names)"),
    ("chartMath", r"niceTicks|clampDomain|formatValue|escalates precision|drops truly identical|leaves well-spread", "tick generation / axis domains are egui_plot's job (header of crates/app/tests/chart_math.rs); the series-colour half is ported"),
    ("componentLibrary", r"creates a component and refreshes|falls back to an unavailable", "crates/app/README.md decision 11: the companion library server is replaced by the platform library (native directory / web localStorage); creation is exclusive-create in library_fs.rs"),
    ("errorBoundary", r".", "React error boundary: no Rust analogue (a Rust panic is not a render exception; the app has no per-component recovery boundary)"),
    ("moduleSmoke", r".", "React module-import smoke test: superseded by the egui_kittest smoke tests (ui_smoke.rs: the_empty_studio_renders)"),
    ("workerClient", r".", REASON_WORKER),
    ("workerProtocol", r".", REASON_WORKER),
    ("solverWorker", r".", REASON_WORKER),
    ("examplesTextRoundTrip", r"^round-trips exactly", "per-example loop: covered by crates/app/tests/examples.rs::every_example_opens_and_round_trips_through_its_own_text_without_drift and crates/core/tests/ts_examples.rs::every_ts_example_decodes_and_round_trips"),
    ("realFluid", r"throws if initRealFluids was not called", "no WASM initialisation exists in the Rust build (RealFluid::new loads the embedded EOS data synchronously): the failure mode is unrepresentable"),
    ("solver", r"^$", ""),
    ("serve", r"resolveConfig", "serve configuration moved to CLI flags with env fallbacks (crates/cli/src/main.rs, clap): invalid ports are tested in crates/cli/tests/cli.rs::serve_rejects_invalid_ports; the env-literal rule for ALLOW_REMOTE_WRITES is clap's bool parsing"),
    ("textProjection", r"^$", ""),
    ("coreCleanup", r"closure", "docs/dev/porting-record.md: the closure-isolation case relies on JS closures over a mutable `let`; Rhai functions cannot capture mutable state, so it holds by construction"),
    ("derivedProperties", r"unknown component type", "docs/dev/porting-record.md: the typed schema rejects type: \"banana\" at decode time (unrepresentable)"),
]
for _b in ["convectionModel", "convergenceDiarySection", "formulaExpressionEditor", "formulaUnitInput", "kTablePanel",
           "multiPropertyPanel", "namedFluidsUi", "propertyPanelGaps", "repeatDialog", "settingsFluidPicker", "settingsPhysics",
           "settingsTabs", "shellComponents", "solidPropertyField", "solidPropertyModes", "speciesEditor", "splitPipeDialog",
           "channelExplorerComponent", "junctionUi"]:
    INTENTIONAL.append((_b, r".", REASON_TSX))

# Verified-by-hand equivalences the name heuristic cannot see (basename, title regex, Rust reference).
VERIFIED: list[tuple[str, str, str]] = [
    ("analysisShell", r"view model", "app/run_records.rs::run_strip_titles_and_outcomes, run_strip_composes_a_status_sentence, run_strip_idle_state_has_no_badges_and_a_zero_event_diary_still_badges"),
    ("examplesTextRoundTrip", r"covers exactly 14|zero named failures", "app/examples.rs::the_index_lists_fourteen_embedded_examples_in_four_groups, every_example_opens_and_round_trips_through_its_own_text_without_drift"),
    ("problemTemplates", r"describes its seeds", "app/examples.rs::templates_have_unique_ids_labels_and_described_seeds"),
    ("analyticDerivativesPH", r"matches central FD", "core/analytic_derivatives_ph.rs::analytic_derivatives_ph_matches_central_fd_of_state_ph (the it.each table is a loop in the Rust test)"),
    ("fluidFrontTransport", r"closes the GLOBAL tracer budget|gate action|front/wetting|solveStateStep", "core/fluid_front.rs bundled network tests (sections cite each TS case)"),
    ("serve", r"normalizes (plain|percent-encoded) dot segments|rejects malformed percent-encoding", "cli/serve.rs::resolve_static_path_stays_inside_the_root"),
    ("serve", r"falls back to application/octet-stream", "cli/serve.rs::mime_types_for_build_assets"),
    ("serve", r"refuses to overwrite", "cli/serve.rs::duplicate_names_are_409_and_never_overwrite / create_never_follows_an_existing_symlink"),
    ("serve", r"isLoopbackHost", "cli/serve.rs::loopback_hosts"),
    ("dual", r".", "core/dual.rs (every case ported under its own name)"),
    ("darrHartwig", r"xe=\$xe", "core/dar_hartwig.rs::xe_0_05_… / xe_0_3_mixed / xe_0_8_… (it.each rows)"),
    ("correlations", r"produces identical results to 1e-12", "core/correlations.rs::constant_h_steady_solve_reproduces_the_series_resistance_to_1e_12"),
    ("fluidCatalogue", r"does not require CoolProp WASM", "core/fluid_catalogue.rs::does_not_require_a_real_fluid_backend"),
    ("multiFluid", r"returns the context fluid itself", "core/multi_fluid.rs / fluid_assignment.rs::context_fluid_assignment_returns_the_context_fluid_…"),
    ("variants", r"explicit undefined|in-memory undefined", "core/variants.rs null-marker cases (JS undefined has no JSON form: a null marker)"),
    ("textProjection", r"zero named failures", "core/text_projection.rs::round_trips_exactly_with_zero_errors"),
    ("runDiarySession", r"Cancelled. rejection|rejection after the cancel|cancel with zero progress|worker error|non-Cancelled rejection|non-Error rejections|done wins|requestCancel after finalization", "app/run_records.rs::completion_or_error_after_cancel_is_cancelled, rejections_are_cancelled_when_named_so_or_after_the_guard_otherwise_error, cancel_with_zero_progress_and_error_after_progress, first_finalise_wins_for_every_later_settle"),
    ("runHistory", r"compatibility|sameTimeGrid|cap constant|optional diary|summary are unaffected", "app/run_records.rs::compatibility_rules, records_carry_an_optional_diary_that_does_not_change_identity; app/run_controller.rs::the_ring_buffer_is_per_variant_and_drops_the_oldest_with_its_baseline"),
    ("runsFile", r"keeps the mirror attached|leaves the token out|discardRuns|deleteRun|deleting the last run|renameRun survives", "app/run_records.rs::the_mirror_survives_a_model_edit_but_old_mirrors_fall_back_to_the_hash, the_mirror_only_reattaches_to_the_document_that_produced_it, runs_file_round_trips_and_is_recognisable; app/run_controller.rs::run_history_discard_rename_delete_and_the_storage_mirror"),
    ("utils", r"loadFromLocalStorage|round-trips (config|every bundled)|loadUnitPreferences", "app/shell_state.rs::booting_restores_the_autosaved_model_and_the_document_token, booting_from_empty_or_corrupt_storage_gives_the_default_model, file_storage_round_trips_through_the_filesystem; app/examples.rs::every_example_opens_and_round_trips_through_its_own_text_without_drift"),
    ("utils", r"parseModelFile", "app/text_model.rs::model_file_parsing_is_atomic"),
    ("utils", r"Tank blowdown passes validation", "core/examples.rs::every_example_validates_with_zero_errors_and_carries_a_3d_position_on_every_node"),
    ("solver", r"Fluid models", "core/solver.rs::fluid_models (ported by this audit)"),
    ("format", r"exponential notation only outside|respects the sigFigs|keeps real physical deltas|canonical \+0", "app/format.rs::format_sig_uses_exponential_notation_only_outside_the_plain_window, format_sig_respects_custom_sig_figs, clamp_display_delta_keeps_real_deltas_and_returns_positive_zero, format_sig_handles_zero_and_non_finite_values"),
    ("chartMath", r"stable hash colors|matchColorOf", "app/chart_math.rs::stable_hash_colours_are_deterministic_and_distinct_within_a_chart, followers_take_their_primarys_colour"),
    ("canvasLayout", r"readable canvas pitch|center-snaps already-readable|is idempotent", "app/canvas_geometry.rs::lays_a_physically_scaled_model_out_at_readable_canvas_pitch, normalisation_is_idempotent_and_borrowed_when_nothing_moves"),
    ("csv", r"builds rows and strips", "app/channel_export.rs::rows_and_comment_values"),
    ("entitySummary", r"returns null for an unknown id", "app/shell_state.rs::an_unknown_id_has_no_summary"),
    ("workspaceLayout", r"hides both sidebars", "app/view_policy.rs::the_canvas_sidebars_show_on_the_model_tab_only"),
    ("zoomTiers", r"falls back to shown when storage", "app/view_policy.rs::show_labels_defaults_to_shown_and_round_trips"),
    ("units", r"preset names match", "app/units.rs (preset tables)"),
]

# --------------------------------------------------------------------------- e2e (Playwright)
# crates/app/tests/{ui_smoke,results_ui,sweep_ui_smoke}.rs are the egui_kittest
# smoke tests (real egui frames, clicks and keyboard); the rest are state tests on
# the UI-agnostic `state` layer.  (spec basename, regex on the case title, mapping)
# A mapping starting with "UNMAPPED" has no Rust test; anything else lists the tests.
A = "crates/app/tests/"
E2E: list[tuple[str, str, str]] = [
    ("example-link", r"opens the example and clears", f"{A}examples.rs::parses_fragments_and_plans_the_startup_link; {A}ui_smoke.rs::startup_example_link_loads_the_example"),
    ("example-link", r"unknown example slug", f"{A}ui_smoke.rs::an_unknown_example_slug_leaves_the_model_alone"),
    ("example-link", r"over existing work asks", f"{A}ui_smoke.rs::a_startup_link_over_existing_work_asks_before_replacing"),
    ("example-link", r"documentation site", "UNMAPPED: the Docs button calls the platform's open-URL (nothing to assert without a browser)"),
    ("fluid-catalogue", r"favorites plus all HEOS", "crates/core/tests/fluid_catalogue.rs (catalogue content/sorting/favourites); UNMAPPED: the picker widget's rendering"),
    ("fluid-catalogue", r"search filters by name and alias", "crates/core/tests/fluid_catalogue.rs::resolves_registered_aliases_to_the_canonical_name (alias lookup); UNMAPPED: the picker's live filtering widget"),
    ("fluid-catalogue", r"no-transport fluids", "crates/core/tests/fluid_catalogue.rs::flags_nitrous_oxide_and_ortho_hydrogen_as_having_no_transport_models, rejects_no_transport_catalogue_fluids_with_a_clear_zero_transport_error"),
    ("fluid-catalogue", r"saved unknown fluid", "crates/core/tests/fluid_catalogue.rs::rejects_unknown_fluid_names_with_a_catalogue_aware_message; crates/app/src/state/fluids_ui.rs"),
    ("formula-chips", r"1\. Committed references render as chips", f"{A}formula_chips.rs (chip validity / broken reference kept); UNMAPPED: chip DOM rendering (README: the field shows raw reference source with a read-only chip strip)"),
    ("formula-chips", r"2\. Autocomplete inserts", f"{A}formula_completion.rs; {A}ui_smoke.rs::the_formula_browser_opens_with_its_tabs_and_inserts_a_reference"),
    ("formula-chips", r"3\. Select \+ Backspace", f"{A}ui_smoke.rs::backspace_after_a_reference_removes_the_whole_reference_atomically; {A}formula_chips.rs (atomic removal)"),
    ("formula-chips", r"4\. Double-click explodes", "UNMAPPED: crates/app/README.md — no chip selection / double-click explode surface (the field shows the raw reference source)"),
    ("formula-chips", r"5\. Plain-text toggle", "UNMAPPED: no chip/plain toggle in the egui field (README: formula fields are a text edit with a chip strip)"),
    ("formula-chips", r"6\. Autocomplete is portaled", "UNMAPPED: DOM portal; the egui popup is anchored to the field (no stacking context to test)"),
    ("formula-chips", r"7\. Formula Options", f"{A}ui_smoke.rs::the_formula_browser_opens_with_its_tabs_and_inserts_a_reference"),
    ("formula-chips", r"8\. typed formulas need no equals", f"{A}formula_completion.rs; {A}formula_chips.rs (functions browsable)"),
    ("formula-chips", r"9\. Formula Options from plain text", "UNMAPPED: no plain-text/visual mode switch in the egui field"),
    ("formula-correlation", r"1\. Shipped formula binding", f"{A}shell_state.rs::a_formula_binding_shows_as_its_expression; crates/core/tests/param_bindings.rs"),
    ("formula-correlation", r"2\. Convection model select", f"{A}store_actions.rs (edits); crates/core/tests/custom_correlation.rs (h equation + clean run); UNMAPPED: the select widget"),
    ("formula-correlation", r"3\. Fresh model: chooser-built conductor", f"{A}store_actions.rs::placing_nodes_uses_the_canvas_defaults_and_unique_ids; UNMAPPED: the chooser widget"),
    ("formula-correlation", r"4\. Formula field yields focus", "UNMAPPED: DOM focus management between the Text modal and a field"),
    ("pid-canvas", r".", f"UNMAPPED: P&ID glyph geometry / paint (README §2.15: simple painted glyphs); layout constants in {A}canvas_geometry.rs"),
    ("release-hardening", r"R1\.", f"{A}run_controller.rs::starting_a_run_clears_what_the_last_one_displayed; {A}results_ui.rs::a_second_run_appends_history_and_lists_in_the_outline"),
    ("release-hardening", r"R2\.", "UNMAPPED: toolbar overlap at 760–1440 px (browser layout; egui lays the toolbar out by construction)"),
    ("release-hardening", r"R3\.", f"{A}canvas_geometry.rs::lays_a_physically_scaled_model_out_at_readable_canvas_pitch; {A}ui_smoke.rs::every_example_renders_on_the_canvas_with_a_selection_in_the_inspector"),
    ("release-hardening", r"R4\.", f"{A}shell_state.rs::an_unauthored_model_is_not_validated"),
    ("repeat", r"1\. Repeat chains", "crates/core/tests/repeat.rs; crates/core/tests/examples.rs (model converges)"),
    ("repeat", r"2\. A repeat reverts in a single undo", f"{A}repeat_selection.rs; {A}store_actions.rs::duplication_is_undoable"),
    ("repeat", r"3\. Repeat is disabled with a reason", f"{A}repeat_selection.rs (seam analysis / disabled reasons)"),
    ("repeat", r"4\. Split pipe divides", "crates/core/tests/split_pipe.rs"),
    ("repeat", r"5\. A repeated model round-trips", "crates/core/tests/repeat.rs + text_projection.rs round-trip"),
    ("repeat", r"6\. The Repeat dialog and Split dialog warn", f"{A}repeat_selection.rs (controller-reference warnings)"),
    ("repeat", r"7\. Split is not offered", f"{A}repeat_selection.rs"),
    ("repeat", r"8\. Repeat is disabled with the boundary reason", f"{A}repeat_selection.rs"),
    ("settings-tabs", r"1\. Lands on Solver", f"{A}view_policy.rs::setup_lands_on_solver_and_lists_each_section_once; {A}ui_smoke.rs::every_setup_section_renders_for_a_rich_model"),
    ("settings-tabs", r"2\. Physics tab writes", f"{A}store_actions.rs::settings_edits_drop_cleared_keys_like_a_config_that_never_had_them"),
    ("settings-tabs", r"3\. Accepting a default leaves the key out", f"{A}store_actions.rs::settings_edits_drop_cleared_keys_like_a_config_that_never_had_them"),
    ("settings-tabs", r"4\. Advanced numerics", f"{A}store_actions.rs::applies_an_advanced_section_as_one_undoable_config_edit; {A}view_policy.rs::advanced_json_parses_the_expected_section_containers"),
    ("settings-tabs", r"5\. Species transport", f"{A}store_actions.rs::removing_the_last_species_cleans_up_node_mass_fractions"),
    ("settings-tabs", r"6\. A quasi-1-D solve", "crates/core/tests/compressible_duct_flow.rs (the solve); UNMAPPED: driving the Physics section widgets end to end"),
    ("studio-shell", r"1\. project outline", f"{A}shell_state.rs (selection / health); {A}results_ui.rs::a_second_run_appends_history_and_lists_in_the_outline"),
    ("studio-shell", r"2\. outline filter", "UNMAPPED: outline filter text box + Ctrl+\\ panel toggle (egui widget state)"),
    ("studio-shell", r"3\. properties dock is contextual", f"{A}ui_smoke.rs::every_example_renders_on_the_canvas_with_a_selection_in_the_inspector"),
    ("studio-shell", r"4\. command palette", f"{A}view_policy.rs::the_palette_lists_static_actions_then_one_jump_per_element, palette_filtering_matches_label_and_keywords_case_insensitively; {A}ui_smoke.rs::the_command_palette_and_subnetwork_tab_render"),
    ("studio-shell", r"5\. variants", f"{A}store_actions.rs (variant routing tests); {A}run_controller.rs::files_the_run_under_the_variant_active_at_start_after_a_mid_solve_switch"),
    ("studio-shell", r"6\. loading a different model clears", f"{A}run_controller.rs::loading_another_model_forgets_runs_and_plots; {A}store_actions.rs::loading_a_different_model_clears_variants_and_session_state"),
    ("studio-shell", r"7\. discarding results", f"{A}results_ui.rs::results_discard_asks_first; {A}run_controller.rs::run_history_discard_rename_delete_and_the_storage_mirror"),
    ("studio-shell", r"8\. Save writes the model", f"{A}results_ui.rs::save_writes_the_model_and_the_runs_sidecar_when_runs_exist; {A}run_records.rs::runs_file_*"),
    ("studio-shell", r"9\. new-model dialog", f"{A}examples.rs::templates_have_unique_ids_labels_and_described_seeds, every_template_builds_a_config_named_after_the_template"),
    ("sweep", r"1\. Steady sweep", f"{A}sweep_ui_smoke.rs::a_default_sweep_runs_to_completion_through_the_buttons_and_the_table_renders, export_csv_writes_one_row_per_variant_and_promote_files_the_run; {A}sweep_store.rs"),
    ("sweep", r"2\. Invalid definition", f"{A}sweep_ui_smoke.rs::a_blocked_definition_creates_no_job"),
    ("sweep", r"3\. Transient sweep", f"{A}sweep_ui_smoke.rs::a_running_sweep_locks_manual_run_and_cancel_keeps_the_finished_rows"),
    ("diary", r"1\. Steady run: diary section", f"{A}convergence_diary.rs (exports / provenance); {A}results_ui.rs::clicking_run_solves_a_steady_example_and_the_results_tab_renders_it"),
    ("diary", r"2\. Long adaptive run", f"{A}convergence_diary.rs (bounded diary, show all/fewer window, warnings)"),
    ("diary", r"3\. Cancel mid-run", f"{A}results_ui.rs::a_running_solve_shows_cancel_and_progress_and_cancel_keeps_the_partial_diary; {A}run_controller.rs::cancel_keeps_the_partial_diary_and_never_files_a_record"),
    ("diary", r"4\. Sweep variant diary", f"{A}sweep_ui_smoke.rs::a_variants_diary_opens_in_a_window_and_a_promoted_run_keeps_it"),
    ("analysis-redesign", r"1\. Steady run: an empty plot", f"{A}plot_view.rs::an_empty_plot_says_so; {A}results_ui.rs::clicking_run_solves_a_steady_example_and_the_results_tab_renders_it; UNMAPPED: disclosure open/closed state"),
    ("analysis-redesign", r"2\. Two runs", f"{A}results_ui.rs::a_second_run_appends_history_and_lists_in_the_outline; {A}run_controller.rs::run_history_discard_rename_delete_and_the_storage_mirror"),
    ("analysis-redesign", r"3\. Transient run: a time axis", f"{A}plot_view.rs::transient_time_plot_draws_one_series_per_channel_with_a_time_axis; UNMAPPED: hover tooltip DOM"),
    ("analysis-redesign", r"4\. Building a plot and inspecting time never mutate", f"{A}store_actions.rs::notes_dirty_the_file_but_never_stale_a_displayed_result; {A}run_controller.rs::plots_are_added_removed_and_the_active_tab_falls_to_a_neighbour"),
    ("analysis-redesign", r"5\. One plot, several axes", f"{A}flow_plots.rs; {A}plot_view.rs::station_plot_of_a_steady_example_is_one_pressure_line_in_display_units"),
    ("analysis-redesign", r"6\. Plots are independent tabs", f"{A}run_controller.rs::plots_are_added_removed_and_the_active_tab_falls_to_a_neighbour"),
    ("analysis-redesign", r"7\. Two runs on one plot", f"{A}plot_view.rs::a_baseline_and_compared_runs_overlay_dashed_in_the_mirrored_colour"),
    ("connection-orientation", r"1\.|2\.", f"{A}canvas_geometry.rs::connects_on_the_dominant_axis, handle_ids_match_the_sides_and_opposite_sides_face_each_other"),
    ("connection-orientation", r"3\.|4\.", f"{A}canvas_geometry.rs::flips_to_vertical_exactly_past_the_dominance_threshold, a_shared_x_column_is_vertical"),
    ("connection-orientation", r"5\. Group container", f"{A}canvas_geometry.rs::group_origin_inverts_group_center_without_rounding, edge_run_measures_length_angle_midpoint_and_chip_normal"),
    ("connection-orientation", r"6\.|7\.", "UNMAPPED: reversed-flow arrowhead / dashed-run / directional-symbol flip is painter output (README §2.15: simple glyphs)"),
    ("workspace-sidebars", r"1\. canvas tools are Diagram-only", f"{A}view_policy.rs::the_canvas_sidebars_show_on_the_model_tab_only"),
    ("workspace-sidebars", r"2\. group/subnetwork canvas tab", f"{A}view_policy.rs::a_subnetwork_tab_keeps_the_canvas_chrome_and_leaving_clears_it"),
    ("workspace-sidebars", r"3\. keyboard tab traversal", "UNMAPPED: DOM focus trap of the Text modal"),
    ("network", r"^$", ""),
]
E2E_NETWORK = {
    1: f"{A}ui_smoke.rs::the_empty_studio_renders",
    2: f"{A}results_ui.rs::clicking_run_solves_a_steady_example_and_the_results_tab_renders_it",
    3: f"{A}results_ui.rs::a_transient_example_streams_and_finishes_and_charts_render",
    4: f"{A}store_actions.rs (placing/connecting/editing); {A}run_controller.rs::tank_blowdown_runs_end_to_end_and_files_a_transient_record",
    5: f"{A}shell_state.rs::booting_restores_the_autosaved_model_and_the_document_token, every_edit_is_written_through_to_storage",
    6: f"{A}ui_smoke.rs::save_without_user_components_writes_the_canonical_text; {A}text_model.rs::model_file_parsing_is_atomic",
    7: f"{A}shell_state.rs::an_error_selects_the_element_it_names, the_health_pill_follows_its_priority_order",
    8: f"{A}view_policy.rs::setup_lands_on_solver_and_lists_each_section_once; {A}shell_state.rs (storage); {A}store_actions.rs::settings_edits_drop_cleared_keys_like_a_config_that_never_had_them",
    9: f"{A}canvas_geometry.rs::allows_fluid_branches_only_between_distinct_fluid_nodes (connection rules); UNMAPPED: the drag gesture itself",
    10: f"{A}units.rs; {A}format.rs",
    11: f"{A}chart_math.rs; {A}units.rs; UNMAPPED: tooltip DOM",
    12: f"{A}store_actions.rs::creates_a_subnetwork_from_two_ungrouped_nodes_and_ungroup_keeps_positions; {A}ui_smoke.rs::the_command_palette_and_subnetwork_tab_render",
    13: "UNMAPPED: retargeting a branch to a node outside its group through the property panel (store-level retarget is covered by crates/core/tests/topology.rs rules only)",
    14: "crates/core/tests/graph.rs / topology.rs (group topology); crates/core/tests/text_projection.rs (groups persist save/load); UNMAPPED: 'solves identically' compare on a grouped example",
    15: f"{A}ui_smoke.rs::every_example_renders_on_the_canvas_with_a_selection_in_the_inspector",
    16: "crates/core/tests/examples.rs::heated_pipe_with_radiating_wall_conjugate_ht_steady_converges_and_invariants_hold; " + f"{A}results_ui.rs::every_example_runs_and_renders_its_results",
    17: f"{A}store_actions.rs (placing thermal nodes); crates/core/tests/topology.rs (conduction ties)",
    18: f"{A}results_ui.rs::every_example_runs_and_renders_its_results; crates/validation/tests/chilldown_two_phase_validation.rs",
    19: f"{A}results_ui.rs::a_running_solve_shows_cancel_and_progress_and_cancel_keeps_the_partial_diary; {A}run_controller.rs::progress_updates_the_store_and_streams_the_live_trajectory",
    20: f"{A}run_controller.rs::a_cancelled_transient_keeps_its_partial_trajectory; {A}solver_runner.rs::a_cooperative_cancel_returns_the_partial_trajectory_marked_aborted",
    21: "UNMAPPED: the adaptive 'dt readout and stats' strip (adaptive stepping itself: crates/core/tests/adaptive.rs; run strip text: run_records.rs::run_strip_*)",
    22: f"{A}color_data.rs; {A}results_ui.rs::the_canvas_shows_the_scrubber_colour_legend_and_readouts_after_a_transient_run",
    23: f"{A}results_ui.rs::the_canvas_shows_the_scrubber_colour_legend_and_readouts_after_a_transient_run",
    24: f"{A}color_data.rs",
    25: "crates/core/tests/examples.rs::cryogenic_line_cooldown_transient_converges_and_invariants_hold",
    26: "crates/core/tests/examples.rs::water_distribution_network_steady_converges_and_invariants_hold; " + f"{A}result_tables.rs",
    27: "UNMAPPED: collapsible global map (minimap) overlay and its persisted preference",
    28: f"{A}ui_smoke.rs::every_example_renders_on_the_canvas_with_a_selection_in_the_inspector (rail renders); UNMAPPED: per-tool presence assertions",
    29: f"{A}store_actions.rs::creates_a_subnetwork_from_two_ungrouped_nodes_and_ungroup_keeps_positions",
    30: f"{A}result_tables.rs::sorting_and_csv; {A}text_model.rs",
    31: f"{A}result_tables.rs::baseline_adds_delta_columns_with_raw_csv_deltas; {A}run_records.rs (comparison); {A}run_controller.rs::the_ring_buffer_is_per_variant_and_drops_the_oldest_with_its_baseline",
    32: f"{A}view_policy.rs::parse_delimited_handles_tsv_csv_and_mixed_line_endings, cells_to_schedule_converts_display_units_to_si, first_monotonic_violation_finds_the_first_out_of_order_row",
    33: f"{A}store_actions.rs::duplicates_selected_nodes_with_internal_edges_reminted_ids_offset_and_copy_labels, duplication_is_undoable",
    34: "UNMAPPED: DOM z-order occlusion probe (no DOM)",
    35: f"{A}canvas_geometry.rs (layout); UNMAPPED: fit-on-load camera inside the viewport",
    36: f"{A}ui_smoke.rs::save_embeds_a_referenced_library_component_into_the_file_only; {A}component_library.rs",
    37: f"{A}text_model.rs::a_valid_text_edit_wholesale_replaces_the_file_as_exactly_one_history_entry, an_invalid_draft_never_touches_config_or_history_and_exposes_diagnostics",
    38: f"{A}text_model.rs::reveal_policy_store_to_text, caret_policy_text_to_store",
}

# --------------------------------------------------------------------------- python
PYTHON: dict[str, tuple[str, str]] = {
    "test_fluids": ("python/tests/test_fluids.py", "ported 1:1 (10 cases, same names)"),
    "test_network": ("python/tests/test_network.py", "ported (13 of 13 + 1 new: slug addressing); test_nonfinite_numbers_survive_round_trip became test_nonfinite_numbers_are_rejected_not_silently_nulled (docs/dev/porting-record.md: a non-finite float in a model is a ConfigDecodeError)"),
    "test_runtime": ("python/tests/test_native.py", "Node-bridge tests intentionally not ported (no Node: bundle installed, handshake versions, versions in sync with package.json, session isolation/restart, explicit session, bad node override, console output vs protocol — docs/dev/porting-record.md 'CLI and Python notes'); ported: codec_round_trips_nonfinite -> test_nonfinite_floats_cross_natively_in_both_directions, test_cli -> test_cli; new: native-only tests (GIL release, Ctrl-C, callbacks, threads)"),
    "conftest": ("python/tests/conftest.py", "fixtures for the Node session: intentionally not ported (no sessions)"),
}

# --------------------------------------------------------------------------- audit


def classify(rel: str, title: str, path: list[str] | None = None):
    b = base(rel)
    title = " › ".join((path or []) + [title])
    for fb, rx, ref in VERIFIED:
        if fb == b and re.search(rx, title):
            return "verified", ref
    for fb, rx, why in INTENTIONAL:
        if fb == b and why and re.search(rx, title):
            return "intentional", why
    return "gap", ""


def area_of(rel: str) -> str:
    if rel.startswith("src/core"):
        return "core"
    if rel.startswith("src/validation"):
        return "validation"
    if rel.startswith("src/substrate"):
        return "substrate"
    if rel.startswith("scripts"):
        return "scripts"
    if rel.startswith("src/ui"):
        return "ui"
    if rel.startswith("e2e"):
        return "e2e"
    return "python"


def audit(ts: dict[str, TsFile], rust: list[RsTest], root: str):
    texts = {f: open(os.path.join(root, f), encoding="utf8").read() for f in {t.file for t in rust}}
    rows = []
    for rel, tf in sorted(ts.items()):
        area = area_of(rel)
        if area in ("e2e", "python"):
            continue
        pool = pool_for(rel, rust)
        thr = UI_THRESHOLD if area == "ui" else CORE_THRESHOLD
        ms = match_file(tf, pool, texts, thr)
        api = api_match(tf, [c for c, t, _, _ in ms if t is None and classify(rel, c.title, c.path)[0] == "gap"], pool) if area == "ui" else {}
        cases, att = [], {}
        for c, t, score, how in ms:
            if t is not None:
                st, ref = "matched", f"{os.path.basename(t.file)}::{t.name}"
                att[(t.file, t.name)] = t
            elif id(c) in api:
                sc, t2 = api[id(c)]
                st, ref = "matched", f"{os.path.basename(t2.file)}::{t2.name} (API names)"
                att[(t2.file, t2.name)] = t2
                score = sc
            else:
                st, ref = classify(rel, c.title, c.path)
            cases.append((c, st, ref, score))
        cnt = Counter(st for _, st, _, _ in cases)
        done = cnt["matched"] + cnt["verified"]
        if cnt["gap"] == 0:
            status = "ported-complete" if done else "intentionally-not-ported"
            if done and cnt["intentional"]:
                status = f"ported-complete ({cnt['intentional']} intentionally not ported)"
        else:
            status = "ported-partial" if (done or cnt["intentional"]) else "MISSING"
        files = Counter(t.file for t in att.values())
        rows.append(dict(rel=rel, area=area, tf=tf, status=status, cases=cases, cnt=cnt, files=files,
                         attributed=len(att), pool=len(pool), tests=list(att.values())))
    return rows


def short(f: str) -> str:
    return re.sub(r"^crates/", "", f)


def render(rows, ts, rust, e2e_rows, py_rows, ports_added) -> str:
    L: list[str] = []
    w = L.append
    total_sites = sum(r["tf"].sites for r in rows)
    total_exp = sum(r["tf"].expanded for r in rows)
    e2e_sites = sum(ts[r].sites for r in ts if r.startswith("e2e"))
    py_sites = sum(ts[r].sites for r in ts if r.startswith("python"))
    w("# Test-coverage matrix: TypeScript → Rust port")
    w("")
    w("Generated by `tools/test_coverage_audit.py` against the git tag `last-typescript` (the TS tree) and the Rust "
      "tree of this branch. Rerun: see the module docstring of the script. **Do not edit by hand**: change the "
      "script's tables (`POOLS`, `INTENTIONAL`, `VERIFIED`, `E2E`) and regenerate.")
    w("")
    w("## How to read this")
    w("")
    w("* **TS sites** = `it(`/`test(` call sites (read with the TypeScript compiler API, so `describe` nesting is exact); "
      "**TS cases** = run-time cases after expanding `it.each` tables and loop-generated sites "
      "(`~` = at least one loop bound is not statically resolvable and counted once). `describeSlow` blocks "
      "(skipped without `RUN_SLOW=1`) are included and marked in the per-case list.")
    w("* **Rust attributed** = distinct Rust `#[test]`s matched to a TS case of the file by name "
      "(exact snake_case, a verbatim citation, or token overlap of title + `describe` path with the test name and its "
      "comment). A Rust test can answer several TS cases (bundled network tests), so *attributed* ≠ *cases*.")
    w("* Statuses: **ported-complete**; **ported-partial** (the unmatched cases are listed by name in Appendix A); "
      "**intentionally-not-ported** (reason given); **MISSING**.")
    w("* Verification level: for `src/core`, `src/validation`, `src/substrate`, `scripts` every case whose "
      "name-match score was < 0.8 was reviewed by hand against the TS source; for `src/ui/tests` the match is by "
      "name only (those Rust tests merge cases and rename them, so *ported-partial* there means \"no Rust test "
      "with a matching name\", not \"behaviour untested\").")
    w("* Rust tests carrying `#[ignore]` or a `scientific` feature gate are counted; their number is shown in the notes.")
    w("")
    w("## Totals")
    w("")
    by = defaultdict(lambda: [0, 0, 0, 0, 0])
    for r in rows:
        a = by[r["area"]]
        a[0] += 1
        a[1] += r["tf"].sites
        a[2] += r["tf"].expanded
        a[3] += r["attributed"]
        a[4] += sum(1 for c in r["cases"] if c[1] in ("matched", "verified"))
    w("| area | TS files | TS sites | TS cases | Rust attributed | TS sites ported (matched or verified) |")
    w("|---|---:|---:|---:|---:|---:|")
    for a in ["core", "substrate", "validation", "scripts", "ui"]:
        v = by[a]
        label = "scripts" if a == "scripts" else f"src/{a}"
        w(f"| {label} | {v[0]} | {v[1]} | {v[2]} | {v[3]} | {v[4]} |")
    n_none = sum(1 for e in e2e_rows if e[2].startswith("UNMAPPED"))
    n_part = sum(1 for e in e2e_rows if "UNMAPPED" in e[2] and not e[2].startswith("UNMAPPED"))
    w(f"| e2e (Playwright) | {len([r for r in ts if r.startswith('e2e')])} | {e2e_sites} | {e2e_sites} | – | "
      f"{len(e2e_rows) - n_none - n_part} mapped, {n_part} partly, {n_none} not mapped |")
    w(f"| python/tests | {len([r for r in ts if r.startswith('python')])} | {py_sites} | {py_sites} | – | see below |")
    w("")
    rc = Counter(t.file.split("/")[1] for t in rust)
    w(f"Rust: **{len(rust)}** `#[test]` functions in total — " + ", ".join(f"{k} {v}" for k, v in sorted(rc.items())) +
      f"; {sum(1 for t in rust if t.ignored)} `#[ignore]`d, {sum(1 for t in rust if t.feature)} behind a feature gate.")
    w(f"TS: **{total_sites}** call sites = **{total_exp}** cases in the {len(rows)} unit-test files "
      f"(+ {e2e_sites} Playwright cases, + {py_sites} Python cases).")
    st = Counter(r["status"].split(" (")[0] for r in rows)
    w("")
    w("File statuses: " + ", ".join(f"{k}: {v}" for k, v in sorted(st.items())) + ".")
    gaps = sum(r["cnt"]["gap"] for r in rows)
    inten = sum(r["cnt"]["intentional"] for r in rows)
    w(f"Cases without a Rust counterpart by name: **{gaps}** (listed in Appendix A); intentionally not ported: **{inten}**.")
    w("")
    if ports_added:
        w("## Gaps found and ported by this audit")
        w("")
        w("Every file below is new in this change; each case keeps the TS assertions and tolerances.")
        w("")
        for f, what in ports_added:
            w(f"* `{f}` — {what}")
        w("")
    titles = {
        "core": "src/core/__tests__", "substrate": "src/substrate/__tests__", "validation": "src/validation/__tests__",
        "scripts": "scripts/__tests__", "ui": "src/ui/tests",
    }
    for a, title in titles.items():
        rs = [r for r in rows if r["area"] == a]
        if not rs:
            continue
        w(f"## {title}")
        w("")
        w("| TS file | sites | cases | Rust file(s) | attributed | status | notes |")
        w("|---|---:|---:|---|---:|---|---|")
        for r in rs:
            tf = r["tf"]
            files = ", ".join(f"`{short(f)}` ({n})" for f, n in r["files"].most_common()) or "–"
            ign = sum(1 for t in r["tests"] if t.ignored)
            feat = sum(1 for t in r["tests"] if t.feature)
            notes = []
            if tf.approx:
                notes.append("cases approximate (loop bound not resolvable)")
            slow = sum(1 for c in tf.cases if c.slow)
            if slow:
                notes.append(f"{slow} TS describeSlow")
            if ign:
                notes.append(f"{ign} Rust `#[ignore]`")
            if feat:
                notes.append(f"{feat} Rust scientific-gated")
            if r["cnt"]["intentional"] and not r["cnt"]["gap"]:
                pass
            w(f"| `{os.path.basename(r['rel'])}` | {tf.sites} | {tf.expanded}{'~' if tf.approx else ''} | {files} | "
              f"{r['attributed']} | {r['status']} | {'; '.join(notes)} |")
        w("")
    # e2e
    w("## e2e/*.spec.ts (Playwright) → egui_kittest smoke tests and state tests")
    w("")
    w("The Playwright suite drove the React app in a browser. The egui app has `egui_kittest` harness tests "
      "(`crates/app/tests/ui_smoke.rs`, `results_ui.rs`, `sweep_ui_smoke.rs`: real egui frames with clicks/keys) and "
      "UI-agnostic state tests for every decision the UI makes. `UNMAPPED` = no Rust test covers the behaviour "
      "(pure browser/DOM/visual behaviour or a widget gesture with no state analogue).")
    w("")
    w("| spec | case | Rust mapping |")
    w("|---|---|---|")
    for spec, title, mp in e2e_rows:
        w(f"| `{spec}` | {title[:110].replace('|', '/')} | {mp.replace('|', '/')} |")
    w("")
    w(f"{len(e2e_rows)} Playwright cases: {len(e2e_rows) - n_none - n_part} fully mapped to Rust tests, "
      f"{n_part} mapped for their state/logic with an UNMAPPED widget/DOM part, {n_none} UNMAPPED.")
    w("")
    w("## python/tests")
    w("")
    w("| TS-era file | cases | Rust-era file | disposition |")
    w("|---|---:|---|---|")
    for name, (rustfile, why) in PYTHON.items():
        rel = f"python/tests/{name}.py"
        n = ts[rel].sites if rel in ts else 0
        w(f"| `{rel}` | {n} | `{rustfile}` | {why} |")
    w("")
    w("(`python/tests` is not run by `cargo test`; it needs `maturin develop` — CI job `python`. This audit "
      "compares case lists only.)")
    w("")
    # appendix
    w("## Appendix A — cases with no Rust test of that name, and intentional non-ports")
    w("")
    for r in rows:
        bad = [(c, st, ref) for c, st, ref, _ in r["cases"] if st in ("gap", "intentional")]
        if not bad:
            continue
        w(f"### `{r['rel']}` — {r['status']}")
        w("")
        reasons = Counter(ref for _, st, ref in bad if st == "intentional")
        for why, n in reasons.items():
            w(f"* **intentionally not ported ({n} case{'s' if n != 1 else ''})**: {why}")
        for c, st, ref in bad:
            if st == "gap":
                path = " › ".join(c.path)
                w(f"* **gap** L{c.line}{' (describeSlow)' if c.slow else ''}: {path + ' › ' if path else ''}{c.title}")
        if any(st == "intentional" for _, st, _ in bad):
            w("  * intentional cases: " + "; ".join(f"“{c.title[:70]}”" for c, st, _ in bad if st == "intentional")[:900])
        w("")
    w("## Appendix B — hand-verified equivalences (name heuristic could not see them)")
    w("")
    for r in rows:
        v = [(c, ref) for c, st, ref, _ in r["cases"] if st == "verified"]
        if v:
            w(f"* `{os.path.basename(r['rel'])}`: " + "; ".join(sorted({f"{ref}" for _, ref in v}))[:600])
    w("")
    return "\n".join(L) + "\n"


def e2e_table(ts):
    out = []
    network_idx = 0
    for rel in sorted(r for r in ts if r.startswith("e2e")):
        b = base(rel)
        for c in ts[rel].cases:
            mp = None
            if b == "network":
                m = re.match(r"(\d+)\.", c.title)
                if m:
                    mp = E2E_NETWORK.get(int(m.group(1)))
            else:
                for sb, rx, ref in E2E:
                    if sb == b and ref and re.search(rx, c.title):
                        mp = ref
                        break
            out.append((b, c.title, c.line, mp or "UNMAPPED: no mapping recorded"))
    return out


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--ts-root", required=True)
    ap.add_argument("--typescript-module", required=True, help="directory of an installed `typescript` npm package")
    ap.add_argument("--out", default=os.path.join(ROOT, "docs/dev/test-coverage-matrix.md"))
    ap.add_argument("--json")
    ap.add_argument("--ports", default=os.path.join(HERE, "test_coverage_ports.txt"),
                    help="file listing '<path> :: <what>' lines of tests added by the audit")
    a = ap.parse_args()
    ts = load_ts(a.ts_root, a.typescript_module)
    rust = load_rust(ROOT)
    rows = audit(ts, rust, ROOT)
    e2e_rows = [(b, t, l, m) for b, t, l, m in e2e_table(ts)]
    ports = []
    if os.path.exists(a.ports):
        for ln in open(a.ports, encoding="utf8"):
            if "::" in ln:
                f, what = ln.split("::", 1)
                ports.append((f.strip(), what.strip()))
    md = render(rows, ts, rust, [(b, t, m) for b, t, l, m in e2e_rows], None, ports)
    os.makedirs(os.path.dirname(a.out), exist_ok=True)
    open(a.out, "w", encoding="utf8").write(md)
    if a.json:
        json.dump(
            [dict(rel=r["rel"], status=r["status"], sites=r["tf"].sites, cases=r["tf"].expanded,
                  attributed=r["attributed"], gaps=[c.title for c, st, _, _ in r["cases"] if st == "gap"]) for r in rows],
            open(a.json, "w"), indent=1)
    print(f"wrote {a.out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
