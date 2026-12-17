# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
Dates follow [ISO 8601](https://www.iso.org/iso-8601-date-and-time-format.html)
(`YYYY-MM-DD`).

## [Unreleased]

## [0.5.0] - 2026-12-13 — Rust rewrite

OpenFLUME is rewritten in Rust. The physics, tolerances, iteration limits and fallback chains are a faithful port of 0.4.1: every example solves to the same result as the TypeScript solver (see [Provenance of the Rust port](docs/architecture.md#provenance-of-the-rust-port)). The `.fn` text format and the JSON field names are kept, so existing models load, with the exceptions under "Breaking changes". The TypeScript tree, Node.js tooling, the bundled Node runtime of the Python package, and the `coolprop-wasm` dependency are removed.

### Changed

- **Rust workspace** (edition 2024, stable toolchain): `openflume-heos` (real-fluid properties), `openflume-core` (schema, `.fn` text format, fluids, components, correlations, steady and transient solvers, validation), `openflume-validation` (digitized data, metrics and the report generators), `openflume-cli` (the `openflume` binary and its library layer), `openflume-python` (PyO3 extension) and `openflume-app` (the editor). Dependencies point inward; `core` depends on no UI, CLI, Python or validation code.
- **Editor**: one egui/eframe application for a native desktop window (`cargo run -p openflume-app --release`) and a WebAssembly web build (`cd crates/app && trunk serve`) that still runs entirely in the browser. The native build solves on a worker thread with cooperative cancellation (a cancelled transient keeps its partial trajectory); the web build solves in a dedicated Web Worker, which is started after the first frame, kept across ordinary solver errors, and terminated on cancel or crash. CI runs the scientific tier on pull requests that touch the physics, examples or validation data, and with the slow cases on pushes to `main`; deploys do not wait for it.
- **Real fluids**: a pure-Rust Helmholtz-energy equation-of-state backend (`openflume-heos`, a port of CoolProp's HEOS backend that loads CoolProp's MIT-licensed fluid data) replaces `coolprop-wasm`. It is verified against reference tables generated from CoolProp, the 124-fluid catalogue is unchanged, and nothing has to be loaded or initialised separately (the web build's one WebAssembly module contains the solver and the fluid data). `RealFluid` is `Send + Sync`: caches are per instance and bounded, so threads sharing a fluid scale.
- **Tabular real-fluid backend is the default.** Real fluids are evaluated from bicubic (P, h) tables over HEOS, built lazily in tiles on first use (deterministic, independent of build order or thread), with node values and partials taken from HEOS so the Jacobian is the exact derivative of the interpolant. No table cell straddles the saturation dome; two-phase states mix 1-D saturation curves as HEOS does; the near-critical band, out-of-range states and rejected cells fall back to HEOS ([tabular backend](docs/dev/tabular-backend.md)). Against HEOS over the 12 key fluids: T ≤ 8.7e-8, ρ ≤ 2.0e-7, cp ≤ 5.8e-7, μ ≤ 3.3e-7, k ≤ 1.1e-6 relative; 19–37× faster per state once warm. Long and repeated solves are faster (the cryogenic line cooldown 2.59 s → 1.69 s cold); a short single solve pays the table build (the radiator example 11 ms → 69 ms cold). `fluid.params.backend: "heos"` selects the equation of state directly; files without the key, including every pre-0.5 file, run on tabular. CLI `solve --backend tabular|heos` and `--diagnostics` (table hits and HEOS fallbacks by reason), `fluids props --backend`; Python `Fluid.real(name, backend=)` and `solve(..., backend=)`; a property-backend selector in the editor's fluid settings.
- **Fluid property API**: `FluidModel` is state-based (`state_ph`, `state_pt`, `saturation`, `derivatives_ph`, …) and the `RealFluidApi` downcasts are gone; a backend plugs in at one dispatch point ([fluid model API](docs/dev/fluid-model-api.md)).
- **Verification tiers for the backends**: the TypeScript-parity suites pin `backend = heos`, so the bit-parity evidence is unchanged; a new tier (`crates/core/tests/tabular_vs_heos.rs`) bounds tabular against HEOS on every real-fluid example and builder, per case at about twice the measured deviation. The largest are a ParaHydrogen conductivity kink near 23.47 K that the table smooths (7.7e-5 in k; states agree to 1e-10) and a 2e-9 absolute difference on a near-zero quality (2.0e-5 relative). Three subcooled-LN₂ chilldowns land on a different branch at a dome-crossing step, the same mechanism that separates TypeScript and HEOS; they are compared up to the split. No case's Newton total rises more than 11.5 %.
- **Residuals are written once**, generic over the numeric type (`f64` or dual number). The scalar and dual mirror of the residual kernel, recorded as structural debt in 0.4.1, is gone; the `instanceof RealFluid` narrowings became `FluidCapabilities` flags on `FluidModel`.
- **Performance**: the Rust solvers are 1.6× to 109× faster than the TypeScript solver on the shipped examples (median about 3.9×; for example the LOX/RP-1 thruster combustor 0.65 s against 4.8 s, the cryogenic line cooldown 2.7 s against 16.7 s, the LOX/RP-1 transient startup 7.9 s against 64 s; release build, one core).
- **HEOS verification**: of 1,046,093 reference cells, 985,790 are compared numerically against CoolProp (53,630 cells where CoolProp has no transport model and 6,477 where both sides throw are counted separately). The worst deviation on regular cells is 9.31e-9; the report also prints the floor-dominated and exempt counts and the worst including exempt cells. The scale floor applies only to quantities that cross zero. New near-critical tests (p/pc and T/Tc 0.99–1.01, 14 fluids) against native CoolProp 7.2.0: 0 failures, worst 4.5e-10; CoolProp and the port both refuse the same 20 of 919 states (Oxygen, R21, Air). `openflume-heos` ships CoolProp's MIT notice (`crates/heos/LICENSE-CoolProp`; README "Third-party notices").
- **Python package** is a native extension (`openflume._openflume`, PyO3 + maturin, one `abi3` wheel per platform) instead of a bundled Node.js bridge. The API (`openflume.load`, `Network`, results, `Fluid`, CLI) is kept; solves, sweeps and property evaluations release the GIL and Ctrl-C cancels a running solve. See [Python package](docs/python.md).
- **Validation reports** are generated by `openflume-report` (`crates/validation`) from the Rust solvers; the reports in `docs/validation/` were regenerated. Twelve of the thirteen are identical to the TypeScript output except for residuals at the solver's round-off floor (printed in scientific notation, for example `4.7e-14 %` instead of `5.9e-14 %`) and wall-clock statements. No gate flipped and no number left its stated tolerance. `openflume-report check` regenerates a report and compares it with the committed text (numbers within a relative tolerance, everything else identical); it runs in CI. In the chilldown report the subcooled-LN₂ rows, and the statistics and sentences that quote them, are numerically chaotic and differ between platforms. Instead of digit by digit, the check holds each row's 3-segment knee to the min–max envelope of a checked-in perturbation ensemble, widened by 1 s ([validation overview](docs/validation/index.md)).
- **Validation reports run on the default (tabular) backend**, and the thirteen reports in `docs/validation/` were regenerated on it. Each report states its backend in a provenance line. The real fluids of the model under test follow the backend: the solved networks, and the post-processing of solved states (chilldown T_sat(p), Mach numbers, the MRS energy closure). References, data QC and experiment-derived solve inputs stay on HEOS: the HEM critical flux, the homogeneous self-pressurization rate, P_sat transcription QC and inlet-regime classification. `openflume-report run|check --backend heos|tabular` selects the backend. `check` compares only with committed evidence of the same backend, with exact tolerances (1e-6 relative or one printed digit). `check --backend heos --against-default` cross-checks HEOS against the committed tabular reports. Every verdict, mark and flag must be identical, and every number outside the chilldown chaotic units must agree within one printed digit or 1e-5 relative. CI runs both checks: quick reports on every pull request, all reports weekly. Measured between the backends ([impact record](docs/validation/tabular-backend-impact.md)), outside the chilldown report's chaotic units, one printed digit moves, in MRS (144.43 → 144.44 F, extrapolated TP1A panel 5). In the regenerated MRS report the steady energy-closure gate tightens the worst panel closure from 3.4e-4 to 2.0e-4 (N = 16: 8.4e-4 → 2.0e-4) and moves the outlet bias from +4.97 to +4.98 F. RMS 5.21 F and max 7.71 F are unchanged.
- **Fixed: mixed backends in the report generators** (introduced with the tabular default). Networks built from `realFluid` specs without `params.backend` ran on tabular, while post-processing called HEOS directly, and `openflume-report check chilldown` failed at subcooled LH₂ 111.72 psia (40.4 → 41.2 s). Every report solve now names its backend explicitly. The report solvers refuse a real-fluid network without one.
- **Chilldown check: two more branch-sensitive subcooled-LH₂ units** are chaotic units: the 300 K start of 111.72 psia and the Fig. 5 trace run. They get the treatment of the 86.73 psia 6-segment subset row. With 27 perturbations of the initial wall temperature per backend, HEOS reaches the tabular knee at ε = −1e-10 (111.72 psia) and at ε = ±3e-15 (Fig. 5), and vice versa. The results are checked in next to the subcooled-LN₂ ensembles. On the tabular backend all five subcooled-LN₂ 3-segment knees lie inside their ensemble bands. A 137-solve ensemble of 61.74 psia shows no detectable difference from HEOS (KS D = 0.099, critical value 0.182). The `chill_sensitivity` example takes `--backend`, `--T0` (absolute initial wall temperature) and `--run` (a trace run), and prints the knee at all four stations.
- **Chilldown report: the subcooled liquid-nitrogen rows differ** from the published v0.4.1 report, which is the baseline for every number here. The full list of changed cells is in [Chilldown changes in the Rust port](docs/validation/chilldown-port-changes.md). These rows are numerically chaotic, and the sensitivity is intrinsic to the TypeScript solver as well. From the same configuration the two solvers agree to 1e-14 to 1e-12 relative, with identical Newton counts, until the outlet node reaches the saturated-liquid edge of the dome on the film-boiling shelf. There a round-off-level choice between unsettled outer iterates puts the trajectories on different branches. A relative perturbation of 1e-15 to 1e-4 of the initial wall temperature spreads the 3-segment knee by a standard deviation of 6–19 s in the TypeScript solver alone. The TypeScript and Rust ensembles show no detectable difference (two-sample Kolmogorov–Smirnov, n = 57–111 per row, p ≥ 0.89; the test only detects D above about 0.18–0.25). Equivalence is not shown, though: a paired TOST on the knee time fails at a ±0.8 s margin in every row. Against v0.4.1:
  The numbers are those of the reports regenerated on the default (tabular) backend.
  - The 61.74 psia 3-segment time moves from 191.7 s (+48.6 %) to 184.6 s (+43.1 %), and the 30-segment time from 208.4 s (+61.6 %) to 201.4 s (+56.2 %, one stalled step).
  - The 74.97 psia 3-segment time moves from 149.6 s (+49.6 %) to 148.8 s (+48.8 %).
  - The 30-segment subset's mean absolute error moves from 25.5 % to 24.2 %. A fresh TypeScript run during the port gave 22.9 %; it is not archived and cannot be reproduced from the repository.
  - The 12.05 psia outlet variant moves from +174.3 % to +99.6 % (3 segments). At 30 segments it reaches the knee at 240.6 s (+86.5 %, two stalled steps), where v0.4.1 stopped at the time limit before the knee.
  - The 6- and 12-segment refinements move from +40.4 % to +54.4 % and from +57.9 % (flagged) to +42.8 % (flagged, one stalled step).
  - With a 300 K start the 49.97 psia time moves from +34.9 % to +37.9 %.
  - Stalled-step counts of the 30-segment solves change.
  - Three subcooled-LH₂ units are branch-sensitive and are checked as chaotic units. 86.73 psia at 6 segments equals v0.4.1 on the tabular backend, 51.6 s (−16.8 %); HEOS gives 50.5 s. Perturbing the initial wall temperature by 10⁻¹⁵ to 10⁻⁵ relative gives knees from 50.5 s to 53.7 s, and 51.6 s is the most frequent branch. The 300 K start of 111.72 psia moves from 40.4 s to 41.2 s. The Fig. 5 trace run's pooled RMSE moves from 63.1 to 63.8 K (station 4: 150.7 to 153.4 K). Both values are branches that HEOS also reaches under perturbation.
  - Saturated LN₂ and LH₂ rows, every other subcooled-LH₂ cell and every statistic that excludes subcooled LN₂ are unchanged to the printed digit.

  An earlier regeneration also differed on further subcooled-LH₂ cells (K = 5: −19.4 %, Fig. 5 RMSE 63.8 K). Three TypeScript-parity bugs were found then and are fixed (the Fig. 5 value is also a branch draw, see above): a stale `u_prev` cache across a reacting junction's product-gas swap, the operation order of the dual-number pipe pressure drop, and CEA's ln(Pc) computed without fdlibm's `log`. No porting defect explains the subcooled-LN₂ differences. The slow 74.97 psia gate (0.5–1.6 × measured) is now applied to the median of 11 perturbed solves, because single solves exceed 160 s in 12 of 71 TypeScript and 9 of 71 Rust perturbations.

### Added

- **Incompressible coolants** (`fluid: {"model": "incompCoolant", "params": {"fluidName": "MPG", "concentration": 0.4}}`): CoolProp's INCOMP library, 74 pure heat-transfer fluids (Therminols, Syltherm, Dowtherm, HFEs, Paratherms, …) and 52 aqueous and other solutions (MEG, MPG, brines, ice slurries, …) with temperature- and concentration-dependent ρ, cp, h, s, μ, k. They agree with native CoolProp 7.2.0 (whose INCOMP code and data equal the ported revision) to 1e-12 relative or better (entropy 5.4e-12). Validation checks the fit range, the freezing point (error below it, warning within 2 K above it), the vapour pressure and the concentration with its mass or volume basis, and suggests the closest names. CLI `fluids list --incomp` and `fluids props INCOMP::…`; Python `Fluid.coolant(name, x)` and `fluids(incomp=True)`; an "Incompressible coolants" picker in the editor. New example "Glycol coolant loop" (MPG-40 % cold plate and radiator), checked against a hand calculation (energy balance, ε-NTU, Darcy–Weisbach with the fit viscosity).
- **`openflume` command line** (`crates/cli`, [docs/cli.md](docs/cli.md)): `solve`, `validate`, `convert` (`.fn` ⇄ JSON), `examples`, `fluids`, `sweep` (parallel, on all cores) and `serve`. `--set PATH=VALUE` edits any field of the persisted model before a run. Exit codes: 0 success, 1 not converged or solver failure, 2 invalid input, 130 interrupted.
- **Checked library examples** for using `openflume-core` from Rust (`crates/core/examples/library_*.rs`, user manual §5.5).
- The native app shows the OpenFLUME "O" as its window and Dock icon.
- **Editor About box** (toolbar Info button) with version, licence and credits, including "Fluid properties: pure-Rust port of CoolProp's HEOS (MIT, Bell et al.)".
- **Autosave recovery**: an autosave from 0.2–0.4 that no longer decodes is backed up under `fluids-network-config-v1.unreadable`, opened without its unknown fields when possible, and never overwritten silently; a banner offers download and dismissal.
- **Transport-model warning**: a real fluid with no viscosity or conductivity model (for example NitrousOxide) gets a validation warning, because the solver falls back to zero (frictionless flow, or k = 0 in convection correlations). The fallback itself is unchanged from 0.4.1.
- Python wheels for musllinux (x86_64, aarch64) in addition to manylinux, macOS and Windows.
- Python `Network.sweep`, `of.sweep` and `Network.assign` (native parallel sweeps and path assignment, like the CLI's `--set`); `Network.example` and `of.example` also accept the example slug; `CoreError.kind`.

### Breaking changes

- **User components are sandboxed Rhai scripts**, not JavaScript. Library files are `*.component.rhai` (was `*.component.js`); the persisted `componentLibrary[...].format` names (`defineComponent`, `inline`) are kept, but `code` must be Rhai: `const metadata = #{ ... };` and `fn pressure_drop(args) { ... }` (and optionally `fn heat(args)`), with no `defineComponent` call. JavaScript components must be rewritten; the contract (args, fluid accessor, purity) is in [User code](docs/usercode.md). Components can no longer touch the page, the file system or the network, have no clock, and are bounded to 1,000,000 operations and 10,000 fluid-property calls per call, call depth 32, 4 KiB strings and 256 KiB source. Cancelling a solve (Stop, Ctrl-C, `KeyboardInterrupt`) interrupts a running script. Rhai functions cannot see global variables, so a component cannot keep state between calls.
- **Strict decoding**: unknown fields and wrongly typed values in a model are rejected at decode time with their path (previously unknown keys were passed through, and some type errors were validation messages). An unknown enumeration value (for example `closureFluidState: "sometimes"`) is a decode error rather than a validation message.
- **Fixed-step transient limit**: `endTime/dt` may not exceed 10,000,000 steps, and a non-finite `endTime` or `dt` is rejected at validation (exit 2 from the command line). Previously a huge step count could abort the process on a failed allocation. Use adaptive stepping for longer runs.
- **Python**: `find_node` and `CoreError.js_stack` are removed (`CoreError.kind` replaces `js_type`). `Session`, `default_session`, `shutdown`, `BridgeError`, the `session=` keywords and `CoreError.js_type` still work but emit a `DeprecationWarning` and will be removed in 0.6. Failed validation now exits 2 from the command line (it was 1 from the old Python CLI); the Python `openflume` command accepts the binary's `example:SLUG`, `-`, `solve --out/--json` and `validate --json`. There is no source distribution (sdist); wheels are built per platform, and source builds need a checkout. On a platform without a wheel, pip resolves to the 0.4.1 Node-bridge package; require `openflume>=0.5`.
- **`openflume serve`** reads its bind host from `OPENFLUME_HOST` (not `HOST`), refuses requests whose `Host` header is not loopback on a loopback bind (DNS-rebinding protection), and finds `crates/app/dist` and `library/components` from anywhere in a checkout.
- **Editor**: PNG chart export is not ported (charts export SVG and CSV), and the chart box-zoom is a secondary-button drag. The Sweep tab is ported (linear ranges and option lists, CSV and JSON export; [user manual §6.9](docs/user-manual.md#_6-9-parameter-sweeps)). The companion server `scripts/serve.ts` is replaced by `openflume serve`.
- `npm` scripts, Vite, Vitest, Playwright, ESLint and Prettier are gone from the code base; the documentation site (`site/`) is the only remaining Node project.

### Editor redesign (canvas and results)

Designed around the most common path: open or draw a network, run it, read pressure, flow and temperature on the network or over time.

- **Results on the canvas.** Run stays on the Model tab, colours the network by pressure and opens a results dock under the canvas: compact node and branch tables for a steady run, a plot for a transient one. The dock opens on every Run unless you collapsed it in this session. Colour chips (Pressure, Temperature, Mass flow, ΔP, Quality when two-phase) switch the colouring in one click.
- **Quantity views replace the plot tabs**: Pressure, Temperature, Mass flow, Quality (two-phase only), Profile along path and Custom. A quantity view picks its series by a stated rule: tanks and driven boundaries first, then about five stations evenly spaced along long chains, at most six series. Older plots open as Custom views.
- **One time control.** The scrubber, with play and pause, lives in the dock and drives the canvas colouring, the labels and the plot cursor.
- **Plot from the canvas.** Selecting an element previews its series dashed on the plot; Keep pins it and × removes it. The plot toolbar is gestures plus Fit and a ⋯ menu (compare runs, SVG and CSV export, plot options).
- **Parts panel.** A searchable, grouped Parts panel (a tab beside the Outline) replaces the 17-button canvas rail. Drag a part onto the canvas, or click it and then the canvas. View toggles sit in a small cluster at the bottom left.
- **No canvas modes.** Dragging on empty canvas draws a selection box (Shift adds); scroll, Space-drag or middle-drag pans; pinch or Ctrl/Cmd+scroll zooms. A plain mouse wheel now pans (it zoomed before). A click selects and shows the element's results at the top of the inspector.
- **Connecting by dragging.** Dragging from a node's port connects with the last-used component type (Pipe at first), with no chooser; dropping on empty canvas adds a node too, in one undo step. A "Pipe ▾" chip on the new branch changes the type.
- **Shortcuts**: B, N, S, A and T place parts; P, V and O arm a component; `/` searches parts; F fits the view; Ctrl/Cmd+Enter runs. None fire while typing.
- **Next step.** Fluid and Mode chips and a next-step pill sit above the canvas, and an empty canvas offers an example, a template or three steps to start.
- The canvas tools no longer overlap the tab strip at the minimum window size.
- **Grid**: a canvas grid toggle (view cluster, command palette, **G**), remembered between sessions. The 2D grid adapts to the zoom (powers of ten, minor lines fading in), and in 3D the grid is a ground plane in world coordinates that orbits and zooms with the model, fades with distance and at grazing angles, and draws the x/y axes.
- **Colour range**, as in 0.4: one two-knob bar over the data range at the current time, end colours outside the knobs, min | mid | max fields in display units and "auto" to reset; the pinned range is kept per quantity across scrubbing and new runs.
- **Overlapping connections fan out.** Connections between the same two nodes spread into evenly spaced curves (the middle one straight for an odd count); a connection that would run along another or through an unrelated node curves around it and keeps its side while you drag; a connection with nothing in its way stays straight. Component symbols, labels, selection, hover and clicks follow the curve. In 3D only connections between the same two nodes fan out. A node's name moves above, right or left of the node when one of its own connections would cross it.
- **Change type** from a selected connection's action bar (one undo step), not only from the context menu.
- View options use eye / crossed-eye toggles, the global map has a map icon, and toggles that are on look pressed.
- "Repeat…" (N chained copies) is now "Repeat as chain…" everywhere, with a "Repeat ×N" button, and is in the right-click menu; Duplicate (one copy, Ctrl/Cmd+D) is unchanged.
- Canvas labels declutter: on dense networks, names and readouts that would overlap are skipped by priority (selected and hovered first, then boundaries and tanks), and selected and hovered elements always show their full labels.
- One status rule: the toolbar pill follows the canvas header's next step and then shows the run outcome; Run on an empty model opens Parts, and a refused run says why.
- The results dock opens tall enough for a readable chart on short windows, and the canvas refits when it opens unless you have moved the view.

- **Design system.** The editor takes its structure (roles, spacing, type scale, form and component rules) from IBM Carbon and its surfaces from iOS dark mode, with a handful of OpenFLUME decisions: the logo blue `#197cb4` as the accent; your system's UI font (SF Pro, Segoe UI or the fontconfig default; the web build bundles an Inter subset), 13 px body text and nothing below 12 px; six elevation levels (canvas, docked panels, floating canvas controls, dialogs, menus, tooltips), each lighter than the one below, with lit edges and soft shadows, and fills instead of outlines for buttons and fields; numbers in tables and the inspector right-aligned in tabular digits; two control heights (32 and 24 px, calibrated against VS Code, JetBrains and Zed), one corner radius, and perceptual colour maps chosen per quantity (viridis for pressure, mass flow and ΔP; a cold-to-warm diverging map for temperature; magma for quality), all checked for colour-vision deficiency. Every colour, size, spacing and radius comes from one token module, and a lint fails the build on any other ([design system](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/dev/design-system.md)).
- **IDE-style window**: editor tabs, a status bar (run state, issues, fluid and mode, save state, units), tool-window headers on the docks, a tree outline with indentation guides, a property-sheet inspector and a restyled command palette.
- Plot series use Carbon's categorical palette, and each element keeps its colour across views and quantities.
- **Results plots.**
  - **Legend:** one row showing each series' value at the time cursor or at the hovered time, with units; extra series collapse to "+N more"; × appears on hover; Alt-click shows one series alone. Hovering the plot shows every series' value at that time.
  - **Boundaries:** constant boundary values are labelled reference lines, drawn only inside the plotted range (⋯ → Boundary values to hide them). They no longer stretch the axis or appear as series.
  - **Grid and axes:** major gridlines sit only at "nice" 1-2-5 ticks spaced so labels never touch, and the time axis fits the run exactly. The time cursor is a thin accent line drawn under the data, with a drag handle.
  - **Layout:** plots fill the results dock and the Results tab.
  - **Steady results** open on Table and Profile. Profile has quantity chips, follows the main flow path (most throughput, then most stations), shown as "Path: A → B" with station names along the top. Custom views live under ⋯ and start with series; an empty view offers an Add series button.
  - **View tabs:** one ⋯ menu per view (Rename / Duplicate / Close) and a "+ New view" tab.
  - **Findings:** "⚠ N finding(s)" in the dock header names each finding and selects it on click (findings belong to the run; the status bar's issues to the model).
  - **Compared runs** each take their own line style and are named "element · run". Series colours are reordered so neighbours never look alike, and the selection preview is white.
  - The SVG export matches the view on screen (zoom, log scale, ticks).
- **Setup pages redesigned** (Physics, Solver, Fluids, Units, Species, Extensibility): a label column with the help under each control, "No effect now" reasons on controls that don't apply, a live summary at the top of Physics and Solver, the model advisor's suggestions where they exist, and Advanced groups that show what has been changed from the published values. The 0.4 help text the port had dropped is back. Time fields use the display time unit, and choosing Adaptive stepping stores the adaptive settings shown.

### Fixed (editor, since the first 0.5.0 review)

- File dialogs no longer freeze the window: Open, Save, Save As, the exports and library import run asynchronously, one at a time, and Cancel is handled (on the web, also in browsers that don't report cancelling the file picker). An edit made while Save is open stays marked unsaved.
- Every save and export reports a failed write ("Failed to save <file>: <reason>"); the Model-table CSV and the library-folder setting used to fail silently.
- When a branch, a conductor and a node share an id: paste no longer repoints `node('x')` formulas at a pasted branch's copy, the inspector no longer shows a same-id branch's results for a node, a branch's type chip no longer stays on for a same-id conductor, and the two connections no longer share one routing side.
- The editor no longer copies the model and re-derives results every frame (on the LOX/RP-1 thruster, about 94k allocations per idle frame became 12k, and 227k with a result shown became 16k).

- Plotted series with gaps (quality, which is defined only in two-phase states) were placed by sample index instead of time, so they appeared at the wrong times.
- Steady profiles drew only the first 40 channels of a path (the LOX/RP-1 nozzle profile started at 21 cm); they now cover the whole path.
- The Results tab overflowed a 760 px window.

- The Miropolskii closure fields showed wrong published values as placeholders (0.8/1/0/0 instead of 0.4/0.1/0.4/0.4).
- A wrongly shaped Extensibility JSON cleared the whole section instead of being rejected.
- Renaming or removing a species updates the reactions that use it, as in 0.4.

- The command palette closes on a click outside, on Escape, when the window loses focus and after running a command; the dismissing click no longer reaches the widget underneath.
- The canvas time scrubber's Play plays through to the end and stops, and the bar no longer shifts while playing.
- Resting the pointer on a results chart no longer keeps the app repainting.
- Delete, undo and the other shortcuts no longer act on the model behind an open dialog, and chart arrow keys no longer fire while typing.
- The outline's variant picker stays open for Rename and for typing a new variant name; the canvas View menu stays open while toggling visibility.
- Clicking a formula autocomplete suggestion inserts it instead of committing the half-typed text.
- The Model table and Text views fit the window at every size (they ran off both edges, or stopped at 400 px), the Model table sorts numbers by value (thousands separators made "517,000 Pa" sort before "83,000 Pa"), and Open returns to the diagram with the element selected.
- Results tables pin their header row, scroll to the row of an element selected on the diagram, and add the ID to names that repeat ("Chamber · barrel1").
- 3D view: Back, Bottom and Left presets join Front, Top and Right ("Side" is now "Right"), so every side, including −Z from below, is one click away; the axis gizmo marks both ends of each axis.
- Setup number fields keep a rejected entry, show why under the field, write nothing to the model until the entry is valid, and revert on Escape (an invalid dt, end time or relaxation used to clear the field). Fluid constants, concentration, species weights and Arrhenius constants are required where they used to keep the old value silently.
- A species file with mismatched property-array lengths is reported as a validation issue with its path instead of crashing the editor; the solver reports a short cp, formation-enthalpy or viscosity array as an error.
- Trust region can be selected for transient solves again (the port had locked it; the solver supports it). A hint says that both strategies apply only to real-fluid networks.
- The Relaxation help states the real default: an empty field means 1 (full Newton steps), steady and transient; new models and the examples start at 0.9.
- `ṁ` and `ˣ` no longer render as boxes (a font fallback list with a Noto Sans subset, and a test that scans every UI string, example and catalogue for missing glyphs).

### Known deviations and findings

- **Results are bit-identical on macOS, Linux, Windows and in the browser.** Every transcendental function goes through `openflume_heos::math`: HEOS uses ports of the musl `exp`/`log`/`pow` that coolprop-wasm ran, the solver uses ports of V8's `Math.*` (bit-identical to Node), and clippy bans the std methods in library code. `Math.pow` cannot be reproduced exactly (V8 calls the platform `pow`); OpenFLUME follows V8's `y = 2` and `y = 0.5` special cases on top of musl `pow`. In user components the Rhai math functions are deterministic but the `**` operator is not ([User code](docs/usercode.md)). The real-fluid `cryogenic-line-cooldown` example is about 13 % slower for it.
- The Rust and TypeScript solvers differ by up to 1e-7 relative on a few real-fluid chilldown and tank examples (measured worst 6.6e-8; the two equation-of-state implementations differ by one unit in the last place near saturation edges, amplified by the Newton solves). Analytic examples agree to 1.75e-11 or better, and 27 of 36 are bit-identical, including `lox-rp-1-thruster-transient-startup`. Goldens are asserted per case at about twice the measured deviation (analytic 5e-11, real-fluid floor 2e-11), with iteration counts; the golden comparator distinguishes NaN, ±∞ and null.
- Fixed during the port review: a cached `u_prev` survived a reacting junction's product-gas swap, so gas-node energy storage residuals were up to 6 % off; the pipe's dual pressure drop now keeps the TypeScript operation order, and the CEA table lookup takes ln(Pc) with the fdlibm `log` that V8 uses (`libm` crate).
- **Steady energy closure** (deliberate deviation from 0.4.1): the steady soft-convergence exit inherited from the TypeScript solver accepted a small per-iteration enthalpy change, which does not bound the remaining error of a slowly converging energy sweep; a closed real-fluid loop could be certified with about 1 % of its duty unbalanced. The exit now also requires the energy balance to close within 1e-4 of the network's throughput (Σṁ|Δh| plus Σ|Q|), globally and at every node. Every strict-exit steady solve in the test suite closes to 2.0e-6 or better; no TypeScript golden case changes. Every steady result reports `energyClosure` (global and worst node, W and relative), shown by `openflume solve`, `--csv`, Python `SteadyResult.energy_closure` and the editor's run summary, with a warning when a converged result closes worse than the bound ([solver convergence](docs/solver-convergence.md) §3.4).
- Fixed during the port review: a failed EOS flash could leave the reused HEOS state broken so later property calls on the same fluid failed (Air near the critical pressure); core now replaces the state after any failed update. A NaN conductivity (Helium in part of the dense gas, as in CoolProp 7.2.0) could leak from the `safe_state_ph` recovery path; non-finite μ or k is now a typed out-of-range result.
- HEOS refuses PT states of Nitrogen below its triple pressure (its PH flash solves them), as the ported CoolProp revision does; CoolProp 7.2.0 solves them. Kept for TypeScript parity.
- A pressure bit-equal to a fluid's critical pressure takes the supercritical branch of the (H|S|U, p) flashes in `openflume-heos` (CoolProp decides it from a rounding-dependent 0/0 quality).

## [0.4.1] - 2026-11-11

Transient performance fixes and two transient solver settings whose defaults keep the previous behavior. With default settings, solutions are bit-identical to 0.4.0; transient results gain the diagnostic fields `stepOuterIterations` and `outerCapSteps`.

### Added

- `settings.closureFluidState: "lagged"` (transient; default `"current"`, bit-identical to 0.4.0). Every convection correlation, named models and custom expressions alike, is evaluated with the fluid-node inputs of the start-of-step state: pressure, enthalpy and everything derived from them (T, quality, phase, density, transport and saturation properties), and the branch flows behind G and Re. The wall temperature stays the current iterate, so regime switches on wall superheat stay implicit, and the conductor heat rate is still h·A·(T_wall − T_fluid) at the current iterate. Within a step h then depends only on the wall temperature. This removes the outer-loop feedback of a correlation that depends steeply on the iterate's own fluid state, such as a custom h with a dry-out taper `smoothstep(0.95, 1, quality)`, where the iteration swung between a wet and a dry state, ran to the 1000-outer cap and returned its lowest-residual iterate. It costs an O(Δt) lag in h's response to the fluid state. Retries and adaptive half steps lag to the start of their own (sub)step, the recorded `heatTransferCoeff`/`heatRate` use the same inputs, and steady solves ignore the setting ([user manual §4.4.1](docs/user-manual.md), [`solver-convergence.md`](docs/solver-convergence.md) §3.3). On the 7 m LN₂ chilldown line (10 segments, dt = 0.25 s), 0 to 40 s takes 10 s instead of 208 s and no step reaches the cap (18 did; at most 32 outers per step, median 3); the full 200 s run takes 69 s. Wall-temperature histories differ from the default mode by 0.53 K RMS on average over the wall nodes (largest 15 K, at the inlet wall as the quench front passes); at dt = 0.125 s the difference halves (0.27 K, largest 7.2 K), as an O(Δt) lag should. On this line the lag is the larger time-step error: halving dt in the default mode moves the wall temperatures by 0.09 K RMS. On a 15-segment liquid-hydrogen line (0 to 2 s), 6.5 s instead of 37 s, no cap hit (1 before), wall temperatures within 1.6 K.
- `settings.maxOuterIterations` (transient, positive integer, default 1000) exposes the cap on the outer coupling iterations of one step attempt, as a safety net. Fixed-step results report the outer iterations of each step in `stepOuterIterations` (summed over the retry attempts, like `stepNewtonIterations`), and every transient result reports `outerCapSteps`, the number of steps (adaptive stepping: candidate solves) in which an attempt ran to the cap. Both settings are validated in every mode and pass through the Python package's `settings` dict unchanged.
- `scripts/transient-perf-harness.ts --set key=value` overrides a `settings` field for a run (for example `--set closureFluidState=lagged --set dt=0.125`) and prints the outer-iteration summary.

### Performance

- Transient real-fluid steps whose coupled outer iteration falls into an exact periodic orbit no longer grind to the 1000-outer cap. With a discontinuous custom h correlation (a liquid/vapour branch switch), every inner Newton certifies but the state swings between the same iterates forever, so neither the settle test nor the above-bar progress detector fires. The outer loop now snapshots the state it carries between outer iterations (`src/core/solver/outerCycle.ts`). When a snapshot repeats bit for bit, the remaining outers would replay the recorded ones exactly, so the loop stops and adds up their iteration counts. The returned state, every history and `stepNewtonIterations` are bit-identical to the full run. On a 7 m LN₂ chilldown line (10 segments, dt = 0.25 s, 200 s) 11 steps hit such an orbit; they took about 12 to 22 s each and now take 1.5 to 8 s. Orbits that repeat only up to round-off (113 steps of the same run, about 14 s each) are not detected and still run to the cap. With `settings.closureFluidState: "lagged"` (see Added) no step of that run reaches the cap.
- Expressions (custom h correlations, logic rules, parameter formulas) are evaluated over a hash-consed DAG, and a repeated subexpression is computed once per evaluation instead of at every occurrence, with bit-identical results. Only subexpressions built from literals, variables and built-in functions are shared; one that calls a function supplied by the caller's scope is re-evaluated, and such a call clears the shared values. Generated correlations repeat subtrees heavily: the 1 MB chilldown h expression has 143,573 nodes but only 1,388 distinct subtrees, and the liquid branch now evaluates 17 to 43 times faster (0.5 to 1.7 ms down to 30 to 40 µs). `buildSolverContext` parses a custom h source that several conductors share once.
- `scripts/transient-perf-harness.ts` prints per-step wall time, residual, Jacobian, linear-solve, custom-h and property-call counts for any transient `NetworkConfig`. `scripts/compare-transient-results.ts` compares two saved results element by element. `setPerfEnabled(true, { trackUniqueKeys: false })` turns off the exact-key sets, which grow without bound on long runs.

## [0.4.0] - 2026-11-10

### Added

- Catalogue fluids with no built-in viscosity or conductivity (for example R21, the Shuttle radiator coolant) can now be used in a network that carries its own transport. Declare `fluid.params.transport = "external"` on a `realFluid`. Density, specific heat and enthalpy still come from CoolProp, imposed-flow (`flowSource`) branches need no viscosity, and a `custom` convection expression supplies its own mu(T) and k(T). Validation protects the promise (`src/core/validate/externalTransport.ts`). On such a fluid every branch component that reads viscosity (`pipe`, `heatedPipe`, `bend`, `rectChannel`, `capillaryChannel`, `customResistance`, `userComponent`) is rejected, a named convection model is rejected, and a custom expression that reads the absent `mu`, `k`, `Pr` or `Re` is rejected, each with a message that says why. Fluids without the declaration behave exactly as before and are still rejected with a zero-transport error that now names the opt-in. Used by the MRS radiator validation case (`src/validation/mrsRadiator.ts`).
- Shuttle Modular Radiator System (MRS) thermal-vacuum case, a deliberately small system-level test of the thermal network ([report](docs/validation/mrs-report.md), pre-registered in [`mrs-protocol.md`](docs/validation/mrs-protocol.md)). It recreates two measured series chains (test points 1A and 54 of LTV T169-28, NASA CR-140269, 16 panel outlet temperatures) with a resolved panel model (`src/validation/mrsRadiator.ts`: eleven tubes, fins, radiation to a -280 F sink, imposed leg flows, R21 transport from the REFPROP R21 model) and compares them with the test, the 1973 model's tabulated predictions and an independent hand calculation (`scripts/reference/mrs_hand_calc.py`). The report is regenerated by `scripts/mrs-validation-report.ts`, the CI gate (`src/validation/__tests__/mrsRadiator.test.ts`) solves one chain of four panels at 4 segments in about 6 s. It verifies conduction, radiation, convection to the fluid with external transport, and the series and parallel bookkeeping of imposed flows, with energy and mass closure of every panel. It does not verify hydraulics (the flows are imposed), the prime tube, the low-load frozen-tube regime, or the other nine primary points of the protocol.
- NASA SP-125 A-1 stage engine balance, a basic code-to-code balance against a published design example ([report](docs/validation/engine-balance-report.md), pre-registered in [`engine-balance-protocol.md`](docs/validation/engine-balance-protocol.md)). A 750 klbf LOX/RP-1 gas-generator-cycle engine is built from existing components (`src/validation/a1Engine.ts`): square-law feed-line restrictions sized from the printed drops, two pumps with a stated head-flow shape through the design point and affinity scaling, a reacting junction chamber with a choked throat, the gas generator lines and the turbine as a choked orifice with the book's gas state. Turbine power, pump powers and the balance residual are post-processed, because OpenFLUME has no turbine component and no shaft speed unknown. The balance is closed by a script-level iteration on the common shaft speed with an inner root find on the gas generator pressure, so it is nested and not a simultaneous solve. The report compares 31 printed values with the model, lists the book's own internal inconsistencies, and states which numbers are reproduced by sizing. The CI gate (`src/validation/__tests__/a1Engine.test.ts`) runs in about 6 s. It verifies the pressure-budget bookkeeping and the post-processed power balance of a design example. It does not verify any turbomachinery physics, the gas generator thermochemistry, or a simultaneous pump and turbine solve. Regenerated by `scripts/engine-balance-report.ts`.
- Anzelius–Schumann analytic verification of transient conjugate wall–fluid heat transfer, as case 6 of the [thermal network report](docs/validation/thermal-network-report.md). The closed form (`src/validation/schumann.ts`, wall θ_w = J(τ, ζ) with J the Marcum Q₁ function) is evaluated without scipy as a positive Poisson-mixture series, held to 1e-10 relative against an 80-digit decimal evaluation and scipy over arguments up to 1200 and results down to 1e-54. The network builder and comparison (`src/validation/schumannConjugate.ts`) set up the 26 in, 3/16 in ID aluminum tube of Cross et al. (2002) with constant h, an incompressible fluid and constant mass flow. CI gates (`schumann.test.ts`, `schumannConjugate.test.ts`) check the closed form against reference values and limits, the wall temperature at three stations within 1.5 times the measured error at N = 20 and Δt = 0.25 s (b = 0.94 and 4 1/m: 7.1e-3 and 2.1e-2 of the initial wall–inlet difference measured), first-order convergence under joint refinement of N and Δt (observed order 0.8 to 1.2), no stalled steps, and the global energy balance. The report sweeps N = 10, 20, 40 against Δt = 2 to 0.03125 s (3.0e-3 and 1.0e-2 at the finest corner, observed order 0.94 to 0.99) and plots the closed form against OpenFLUME at three stations. The case verifies the advective coupling, time integration and upwind discretization, not any boiling closure.
- Fixed-stepping transient results carry `stepNewtonIterations`, the inner Newton iterations (Jacobian evaluations) of each step summed over its outer iterations. The residual series do not show cost: a step can certify after running every inner loop to `maxIterations`.
- `#example=<slug>` in the app URL opens a built-in example directly (for example `#example=tank-blowdown`). If the browser already holds a model, you are asked before it is replaced.
- Documentation website at https://openflume.github.io/, built with VitePress (`site/`) from `docs/` and published by the `OpenFLUME/openflume.github.io` repository. It adds getting-started and tutorial guides, an examples gallery, notes for GFSSP and SINDA/FLUINT users, comparison pages, a verification overview, teaching labs, a blog, and a citation page. CI builds the site on every pull request to catch dead links.
- OpenGraph/Twitter card metadata, `SoftwareApplication` structured data, and a social preview image (`public/og-image.png`, rendered by `scripts/brand/render-og-image.ts`) for the app. The docs site also publishes an `llms.txt`.
- Three validation-against-experiment reports, generated from live solves with CI gates: [cryogenic chilldown](docs/validation/chilldown-report.md) (NBS 9264 Table 6 compared three ways — experiment, GFSSP's published predictions, OpenFLUME — with grid and definition sensitivity and the trusted wall-temperature traces), [choked flow and cavitation](docs/validation/choked-flow-report.md) (nitrogen and methane through four nozzles and a sharp-edged orifice, NASA TP-1484 and TM X-71760, segmented by inlet regime; Hord's liquid-hydrogen venturi cavities, NASA CR-2054), and [tank self-pressurization](docs/validation/tank-self-pressurization-report.md) (NASA TM-103804). The datasets are transcribed into `src/validation/generated/experimentalData.ts` by `npm run gen:experimental-data`, with a source hash checked in CI.
- [Code-to-code benchmarks report](docs/validation/benchmarks-report.md) (`scripts/benchmarks-report.ts`): for each benchmark of user manual §8.3, the reference type (GFSSP output, SINDA/FLUINT output, analytic fin solution, ε-NTU, independent RK4), the error the solver achieves, and the test gate. Example 13 is labeled analytic verification and SINDA/FLUINT Sample F as emulated with logic rules. The benchmark tests log the achieved values.

### Fixed

- Transient steps at the edge of the saturation dome could stall in every tier of the retry cascade: all tiers start from the same predictor, and where a node's step solution lies just outside the dome the kink of ρ(P, h) at the saturation line can hold the iteration inside it. When every tier fails, one more attempt now starts each in-dome node 5 % of the latent heat outside its nearer saturation edge. The NBS 9264 subcooled LN₂ 74.97 psia row (3 segments) stalled at t = 85 s on Node 22.13, the CI version, and the slow chilldown baseline failed on `main`; on Node 22.13 the restart removes all stalled steps of the eighteen 3-segment rows, and rows that already converged are unchanged. `.nvmrc` is now 22.13.0, the `engines` minimum used by CI (was 22.9.0). The chilldown report's per-solve limit is 1200 s (was 420 s; the 30-segment subcooled LH₂ 86.73 psia solve took about 420 s on Node 22.13). The validation reports were regenerated on Node 22.13; only the chilldown numbers moved. Over the eighteen Table-6 rows the mean absolute error is 20.0 % (signed mean +5.4 %, 5 of 18 late; was 19.3 %, +6.3 %, 6 late), against 7.6 % for GFSSP, and no row is flagged (was three); without the subcooled LN₂ rows it is 10.2 % over 13 rows (GFSSP 8.3 %). Subcooled LH₂ 36.75 psia is 120.9 s (−18.3 %; was 139.0 s, flagged), subcooled LH₂ 111.72 psia 40.0 s, subcooled LN₂ 36.75 psia 320.5 s (+44.4 %). The subcooled LN₂ 61.74 psia case now reaches the knee at 30 segments, 208.4 s (+61.6 %) with one stalled step, so the 30-segment subset is four cases at 25.5 % (GFSSP 5.6 %; was three cases at 13.5 %, GFSSP 4.6 %). At the documented 12.05 psia outlet that case is +174.3 % at 3 segments (was +102 %, flagged). The report's text on flagged rows, the 30-segment outlet-pressure solves and stopped solves is now generated from the results.
- Transient inner Newton loops ran to `maxIterations` when the raw residual settled on a floating-point floor just above `tolerance` (#54). The Anzelius–Schumann network at N = 60 and tolerance 1e-10 spent 500 Jacobian evaluations per step, 39 s for 20 steps, and then certified each step on the scaled residual anyway. The no-progress bail did not cover the band between `tolerance` and 100 times `tolerance`. In a transient step the inner loop now also stops after two iterations without a 1e-4 relative improvement when the raw norm is in that band and the certifying scaled residual at the best iterate is below `tolerance` itself (mass rows judged against the flow-scaled floor). A later outer iteration of the same step that starts at or below that floor is accepted without iterating. The 20 steps now take 0.24 s at N = 60 and 0.39 s at N = 80 with bit-identical results, and N ≤ 50 is unchanged.
- A gas or single-phase real-fluid `orifice` with flow against its declared direction converged to zero flow: the closure picked its upstream state by the sign of the flow and never returned a negative flow. It is now evaluated at the higher-pressure node and signed by the pressure difference, and its momentum row is written in pressure units so that Newton does not cycle at a zero-flow (dead-end) orifice.
- Steady solves of a dead-end gas node behind a compressible `orifice` (the Tank blowdown example solved steady) ran to the 1 Pa pressure floor once the orifice residual was signed by the pressure difference: the first Newton target lay far below zero, the clamp left the node where the orifice chokes into it, and its pressure column was empty. The pseudo-transient shift now has the physical sign on mass rows (net inflow raises pressure), an empty pressure column gets a unit pseudo-storage term instead of the dense solver's arbitrary pivot, steady solves limit the per-iteration pressure drop of a gas node on an orifice branch to 20 % (damping only; the root is unchanged), and a node with no inflow, heat or convection keeps its temperature. The solve now converges to equal pressures and zero flow.
- `areaChange`: the reversible term ½ρ(v_out² − v_in²) was unsigned, so under flow reversal a declared geometry and its mirror image gave different pressure drops; it is now odd in ṁ like the loss. With `momentumFlux` on, a contraction also received a second reversible acceleration term (and an expansion none), because the momentum-flux code read the component's areas as taper end areas; it now adds only the density-change acceleration.
- NBS 9264 chilldown validation: the cases use temperature-dependent OFHC copper wall properties (`wallMaterial: "ofhc-copper"`), and the report solves all eighteen Table-6 rows with GFSSP alongside.
- NBS 9264 chilldown line model: the end wall nodes had no fluid node of their own, and the outlet wall (the wall that defines the station-4 chilldown time) was chilled by fluid a segment length L/N upstream of it. At a 10 s step the subcooled LN₂ knee of the 61.74 psia case grew by 44 s from 3 to 12 segments for that reason alone. `buildChilldownTwoPhase` has a new `endNodeLayout: "internal"` option that reproduces GFSSP's layout (AIAA 2015-3850 §4.3: N segments between N + 1 internal fluid nodes, each with a wall node, and the boundary nodes on short branches), so every wall node convects to a solved fluid node at its own position; with it the same knee moves by 5 s. The default is unchanged (`endNodeLayout: "boundary"`); the validation solves use the new layout through `NBS_LINE_WALL_MODEL`. The end wall nodes carry half a segment and the end fluid nodes half a segment of volume, so the total wall mass, wetted area and fluid volume are the line's.
- NBS 9264 chilldown validation, knee definition: the Table-6 chilldown times used T_sat at the late-time local pressure plus 15 K while the digitized-trace comparison used the inlet temperature plus 15 K, a threshold 15–19 K higher for saturated nitrogen, which reversed the sign of the error for the same run. One definition (`localSaturationThreshold`) is now applied to the model and to the digitized trace of the run.
- NBS 9264 chilldown validation, initial temperature: the solves started from 300 K although the digitized traces start between 269 and 307 K. Each solve now starts from its run's measured initial wall temperature (`nbsInitialTemperature.ts`; the nine rows without a digitized run use the mean of the eleven runs, with the lowest and highest as the sensitivity bracket).
- CoolProp flashes aborted on compressed liquid: the P–h clamp could leave a single-phase state below the property library's range, the flash threw, and a few hundred thrown exceptions ended in a WebAssembly abort that made the module unusable for the rest of the process (refined subcooled chilldown solves). `clampToValidPH` now floors the enthalpy at the compressed-liquid minimum inside the band where that floor can bind, with unit tests.
- NBS 9264 chilldown report: bounded and honest about cost. All eighteen rows are solved at 3 segments and a four-case subset (saturated and subcooled LN₂ and LH₂) at 3, 6, 12 and GFSSP's 30 segments, with a time-step study; each solve is a child process with a 300 s limit and failures and non-converged solves are listed. The mean absolute error over the eighteen rows was 24.3 % (GFSSP 7.6 %) before the flow-model changes below; subcooled LN₂ is not quoted at 30 segments. The earlier 13.5 % was computed with a 300 K start, a threshold that differed between the table and the traces, and the earlier layout. The CI gate on the subcooled 74.97 psia case no longer asserts that it is shorter than the saturated case (the model's is longer), and it keeps the factor-of-1.6 band.
- NBS 9264 chilldown validation, flow model: the solves ran without longitudinal inertia, which GFSSP's chilldown formulation includes (Cross, Majumdar, Bennett and Malla 2002, Eq. 17), and the outflow of the vapor-filled line was supersonic at the outlet node (Mach up to 1.93 at 30 segments, now at most 0.72). `buildChilldownTwoPhase` has a new `longitudinalInertia` option (the momentum-flux and kinetic-energy terms) and a new `inletRestrictionK` option that replaces the short inlet branch by a K-factor `resistance` on the line's area, standing for the dewar valve and entrance (GFSSP's inlet restriction coefficient is not published; K = 2 from a sharp-edged entrance plus an open valve, with K = 1 and 5 as the sensitivity, never fitted). Without it the first fluid node sat at the dewar pressure and a subcooled inlet flipped it between liquid and two-phase, which stalled six of the eighteen N = 3 solves (three with it). Defaults are unchanged; the validation solves use both through `NBS_LINE_FLOW_MODEL`. The outlet stays at 101 325 Pa: at the documented 12.05 psia the subcooled LN₂ outlet node stays two-phase without GFSSP's exit restriction, whose coefficient is not published, and the 61.74 psia knee goes from +49 % to +102 %. Over the eighteen rows the mean absolute error is now 19.3 % (GFSSP 7.6 %); without the three flagged rows 19.7 %, and without the subcooled LN₂ rows as well 10.1 % over eleven rows (GFSSP 8.7 %). The report flags every solve with stalled steps, lists the energy closure of every row and excludes flagged rows from the summary statistics, and the solve harness counts the kinetic energy in the closure and returns the partial histories of a solve stopped at its time limit. The CI gates keep their bands (saturated 74.97 psia now 129.4 s, slow-suite saturated mean 7.8 %).
- Report charts: a non-finite point (a failed solve) no longer blanks the whole chart; it is left out as a gap. The subcooled LN₂ grid-study figure of the chilldown report was empty.
- NBS 9264 trust levels are assigned from the experimental record alone (overlapping cold tails, or a valve opened before the chart's zero time), not from the model's error. Four subcooled hydrogen runs are diagnostic only and seven runs, saturated and subcooled, are trusted.
- Tank-transient report: the two-tank and scheduled-valve RK4 references modeled the orifice as incompressible Bernoulli while the solver applies the isentropic gas-orifice closure; both now use the same closure. The report states that every pressure and temperature trace agrees within 1.5 % and the scheduled-valve flow trace within 5.6 % of its peak. The hydraulics report counts all 51 compared quantities.
- Validation figures: report captions are no longer drawn inside schematic images, and axis labels and titles use readable text (p/p\*, Pv, Cd, frozen γ, psia in the chilldown trace titles).
- User manual: fourteen shipped examples and nineteen branch types (#21); the friction-factor transition as implemented, 64/Re below Re 2300 and a smoothstep blend to Swamee–Jain at 4000 (#22); the heated-pipe and radiator examples as they ship (#24); reacting junctions run in transients; the compressible duct cases are analytic verification; the Darr & Hartwig (2020) title. The README's experimental-validation statement now names only the datasets that reports compare (#23).
- Steady central-scheme (`momentumFluxScheme: "central"`) solves of constant-area compressible ducts could report "converged" on an expansion-shock root with no warning. A uniform 20-segment Fanno duct started cold at relaxation 0.5 jumped from M 0.70 to M 1.40 mid-duct and left the last internal node at 122 kPa, M 1.25. The second-law audit treated every node of a constant-area duct as an area minimum, which put the whole duct in the relaxed near-sonic tolerance, and a jump that includes the branch's friction can raise entropy. The audit now requires a strict area minimum and also rejects subsonic-to-supersonic crossings away from one (unless the downwind node is cooled or the passage widens there). Re-seeded re-solves are capped at 12 instead of 2, so a jump can be walked out of a long duct; the same duct now reaches the physical root (mass flow within 0.05 % of the Fanno value) at every relaxation tested.

## [0.3.1] - 2026-11-03

### Added

- `openflume` Python package (`python/`, `pip install openflume`). It provides load/validate/solve for `.fn` and JSON models, steady and transient results with numpy/pandas conversion, fluid properties and CEA combustion lookups, the built-in examples, and an `openflume` CLI. It runs the unmodified core in a bundled Node.js runtime (`npm run build:python`). The wheel is tested on Linux, macOS, and Windows in CI and published to PyPI from release tags with trusted publishing. See [docs/python.md](docs/python.md).

## [0.3.0] - 2026-11-03

### Added

- **Microfluidic networks.** New `rectChannel` branch: a rectangular
  microchannel with the exact laminar duct resistance for any aspect ratio
  (Fourier series summed to machine precision; reproduces Shah & London f·Re
  to 0.02 %), blending to Swamee–Jain on the hydraulic diameter above Re 2300.
  Reported Reynolds numbers use D_h. See user manual §4.3.18.
- **Capillary-driven flow.** New `capillaryChannel` branch and node
  `initiallyWet`: partly filled rectangular channels with Young–Laplace
  capillary pressure (per-wall contact angles), displaced-gas resistance,
  hydrostatics, stop (burst) valves using the Cho et al. (2007) burst
  pressure, trigger valves, hydrophobic-entrance pinning and air-trap
  detection. Meniscus motion is integrated against a Thevenin equivalent of
  the surrounding network, exact for reservoir-driven (Washburn) and
  syringe-driven filling. `TransientResult.capillary` /
  `SteadyResult.capillary` record fill, status, node wetness and an event
  log; Results plots gain **Liquid fill** and **Wetted (0/1)** channels. New
  example **Capillary circuit (stop + trigger valve)**. See user manual
  §4.3.19 and §7.14.
- Display units µm, µm², mL, µL, nL, mL/min, µL/min and nL/min.
- **Microfluidics validation report** (`docs/validation/microfluidics-report.md`,
  `scripts/microfluidics-validation-report.ts`) and a scientific-tier suite
  (`src/validation/__tests__/microfluidics.test.ts`) rebuilding six published
  microfluidic networks from their open-access papers (Vasilakis 2019,
  Tan & Takeuchi 2007, Guermonprez 2015, Reis 2021, Olanrewaju 2016,
  Lee 2012).

### Fixed

- **Microfluidic compliance transients no longer freeze.** The Newton
  stopping test compared an absolute `tolerance` with a residual whose mass
  rows are in kg/s; at microfluidic flows (~1e-8 kg/s) every mass imbalance
  already passed, so storage-driven steps (gas cushions) were accepted at
  their warm start. Below 1e-3 kg/s the mass-flow rows are now weighted by
  the network's flow scale; at or above it the solver is unchanged bit for
  bit. A bubble-damped syringe network now matches its exact ODE to 1e-3 at
  both tol 1e-9 and the UI default 1e-6 (previously 1.2 % and 37 % error).

### Changed

- Length, area and volume auto-scaling now include µm / µm² / mL / µL / nL,
  so a 0.2 mm dimension displays as 200 µm.
- `BranchComponent` gains optional `hydraulicDiameter`, `defaultInitialMdot`
  and `exactNearZeroFlow`; components that set `exactNearZeroFlow` skip the
  residual wrappers' 1e-7 kg/s zero-flow secant, which would otherwise erase
  any constant pressure offset at microfluidic flow rates. Existing
  components are unchanged.

## [0.2.2] - 2026-09-14

### Added

- Transient reacting junctions: CEA-coupled chambers now run in transient
  mode (coupled `[P, ṁ, h]` system for ideal-gas/incompressible
  `kineticEnergy` networks). Chamber mass storage is genuine (`d(ρV)/dt`);
  the energy closure stays quasi-steady. `TransientResult.junctions` records
  a per-step summary trajectory, shown in the property panel. New example
  **LOX/RP-1 thruster (transient startup)**. See [`docs/combustion.md`](docs/combustion.md).
- **Repeat and Split — discretizing a line is a command, not a chore.**
  Select the nodes of one repeated unit and choose **Repeat…** from the
  canvas selection-actions menu: the unit is chained end-to-end into N total
  instances (`src/core/repeat.ts`), with the seam branch cloned per instance,
  boundary-crossing conductors tied to the same external node, `{ expr }`
  formulas rewritten to reference each copy's own members, and — via the
  **Link parameters to the first instance** checkbox, on by default — copied
  literal parameters bound to instance 1 as `{ "expr": "pipe('seg1').length" }`-style
  formulas, so retuning the first segment retunes the whole line. A pipe or
  heated pipe can instead be split in place via **Split…** in the canvas
  selection-actions menu, which divides the extensive fields (length,
  elevation change, and a heated pipe's `ua`) across the segments rather than
  duplicating them. Each operation is a single undo step. Known limitations
  (series chaining only; controllers, logic rules, and reacting junctions are
  not cloned; the count is not stored) are stated in the user's manual,
  §3.13.

### Changed

- **The formula tokenizer moved to `src/core/usercode/`** so core-side
  authoring transforms (`core/usercode/rewriteIds.ts`, used by Repeat and
  Duplicate) can share it without a ui→core dependency inversion;
  `src/ui/formulaTokens.ts` remains as a re-export shim, so existing UI
  imports keep working.
- Adaptive step-doubling error control now covers every dynamic state: the
  mass flow of fluid-inertia branches (new `adaptive.absTolMdot`, default
  1e-4 kg/s) and the integrated state of stateful components (a dynamic check
  valve's opening). Components are advanced along both candidate trajectories
  and rolled back on rejection — the two-half-step path sees the mid-step
  valve position — so slam-shut and chatter now drive the step size instead
  of being integrated once after the fact. Fixed stepping is unchanged.
- Library API (`src/core/index.ts`): `FluidModel` gains a required
  `capabilities: { twoPhase, enthalpyState }` member that the solver dispatches
  its formulation on (`ANALYTIC_FLUID_CAPABILITIES` is exported for
  constant-property models); `BranchComponent` gains optional `snapshotState` /
  `restoreState` / `dynamicState` hooks alongside `advanceState` for
  components with integrated state; `validateReferences` (editor-level
  referential integrity) is exported beside `validateNetwork`; and the text
  projection's `ParseResult` now carries `document` (editable) as well as
  `config` (solvable), with every `ParseError` tagged by `stage`.
- CoolProp is now loaded only inside the solver worker. The toolbar used to
  initialise a second instance on the main thread to show a "CoolProp ready"
  pill, costing a duplicate 6.5 MB WASM fetch and a duplicated chunk; the
  health pill now reports "Loading fluid properties…" from the worker's own
  status while a run initialises.

### Fixed

- **Duplicate now retargets formulas at the copies.** Duplicating entities
  whose fields held `{ expr }` references to fellow copied members (a node
  whose volume is `pipe('p1').volume`, duplicated together with `p1`)
  previously produced copies that silently kept pointing at the _originals_;
  the expressions are now rewritten through the duplicate's id map.
- Adaptive time stepping no longer attempts a ~1e-16 s step when the
  accumulated time lands a few ulps short of `endTime`. With a fluid-inertia
  branch that degenerate step could not converge and the whole run was
  reported unconverged at its own end time.
- A saved work-in-progress model that the solver would reject (no boundary
  node yet, a transient without volumes, …) now reopens. Load used to run
  full solver validation and refuse the file, while Save had written it
  without complaint; the editor now opens it and shows the remaining issues.
  Files with dangling references or duplicate ids — states the editor
  itself can never produce — are still rejected.
- Transient steps of incompressible / ideal-gas / compressible-liquid networks
  are now certified `converged` only when the inner Newton actually met the
  row-floor-scaled residual bar, the same test real-fluid steps already used.
  They were previously certified unconditionally, which hid unsolvable steps:
  the **Entrapped-air line** example's first step could not balance its
  momentum rows (the pipes' `initialMdot` warm start was being used as ṁ(0)
  in the fluid-inertia term behind a closed valve) and was reported converged.
  The example now starts its water column at rest, and `initialMdot` is
  documented as a true initial condition for inertia pipes.
- A transient step whose reaction sub-step (Arrhenius kinetics, integrated
  after the transport solve) fails to integrate is no longer reported
  `converged`. The failure was silently swallowed, leaving the node at its
  pre-reaction state inside a certified step; the step now reports
  `converged: false` (and adaptive stepping rejects and shrinks it).
- A step during which a real-fluid property evaluation fell through to the
  last-resort fabricated state (`T = 300 K, ρ = 100 kg/m³`, kept only to
  avoid a WASM crash) is no longer certified. Steady solves report
  `converged: false` with a `propertyFallbacks` count; transient steps discard
  the affected retry tier and re-solve, so a fabricated value can never reach
  an accepted state unnoticed.
- Variant patches now record every top-level document edit (`fluids`,
  `species`, `controllers`, `notes`, `groups`, `logic`, `registers`,
  `junctions`, `closureParams`, `componentLibrary`) via a new `patch.fields`
  bucket, and deleted fields use a JSON-safe `null` marker. Previously such
  edits were displayed while a variant was active but silently dropped from
  the saved patch, so they vanished on the next variant switch or reload.
  Renaming the model while a variant is active now edits the file rather than
  being lost.
- Manual runs are filed under the variant that was active when the run
  _started_. Switching variants mid-solve used to misfile the completed run
  under the newly active variant; loading another model mid-solve used to
  push the old model's run into the new model's history.
- Run history now survives a reload after the model has been edited. The
  localStorage mirror was keyed on the config hash, which every edit moved
  past, so any edit after a run silently orphaned the session's history on
  the next reload. It is now keyed on a per-document session token.

### Security

- Sweeps now pass through the same preflight as a manual run before any
  variant reaches the solver worker: embedded user-component code must be
  trusted, referenced components must be embedded, and the model must
  validate. Previously a sweep could execute embedded component code that the
  manual Run button would have blocked pending the user's approval.

## [0.2.1] - 2026-08-23

### Added

- **Results tab overhaul: plots you compose, instead of views we chose.**
  - The tab now holds any number of **plots**, each its own tab (add, rename by
    double-click, close). A plot is an **x axis** plus a **list of channels** —
    that is the entire model. Two questions can be on screen at once instead of
    one replacing the other, and plots live in the store so leaving the tab
    does not discard them.
  - **The x axis is the only mode there is**: Time (transient), Station along a
    flow path, Position X/Y/Z, or Element order. It decides what a channel
    means, and the distinction is load-bearing: on a time axis a channel is a
    SERIES (three node pressures draw three lines), on any spatial axis it is a
    POINT (three node pressures draw one line across the network, because what
    varies along the axis is the element, not the sample). Getting that
    backwards is what makes a generic plotter useless for network results.
  - Plotting node pressures against **Station** is therefore the hydraulic
    grade line, answering "where is my pressure going" rather than "how big is
    each value".
    - Flow direction is a RESULT, not a declaration: `type: "boundary"` marks a
      reservoir and a branch's `from → to` is only a sign convention. New
      `src/ui/flowPath.ts` orients the network by the solved `mdot` signs and
      walks it downstream, so reverse flow renders the right way round.
    - The path selector offers every candidate, best first by throughput (the
      narrowest segment, not the first — paths out of one inlet share their
      opening run). A tee contributes one path per outlet, two uncoupled
      streams contribute their own, a closed circulation loop with a single
      boundary is offered as a loop, and a discharging tank seeds a path from
      the internal node the mass is leaving.
    - Per-span quantities (a branch's mass flow or ΔP) draw as stairs, because
      a component's value does not vary along itself.
  - **Axes degrade honestly**: Station is real metres when every component on
    the path carries a length or its endpoints carry physical positions, and an
    index that says so when even one does not. An element with no coordinate on
    the chosen axis is left out and named, never placed at zero.
  - **A new plot is EMPTY.** Nothing is pre-selected: which of several hundred
    channels matters is not something the tool can guess.
  - **The x axis is chosen AT the axis**: the label under the chart is the
    control, with the flow-path selector beside it. Exports still name the
    axis in their title line, so a downloaded image loses nothing.
  - **The channel picker states what is plotted.** A **Plotted** block at the
    top lists the plot's channels with their values and an × to drop each,
    because "what am I looking at" should never require scrolling a list.
    Below it, one line of familiar controls narrows everything the result
    carries: a search box, a sort menu (by quantity, the default, or by
    element) and a filter menu (element types, each with its canvas glyph).
    The previous row of bare toggle buttons read as neither a filter nor a
    sort. Presets became one compact control rather than the front door.
  - **Findings** (`src/core/resultFindings.ts`, the post-run companion to
    `modelAdvisor.ts`) — deterministic readings with their reasons: the
    component that dominates the pressure drop, branches running backwards,
    near-sonic and sonic flow, mass that does not balance at a steady junction,
    and solver advisories passed through verbatim. Each selects the element it
    names. Silent when the result reads cleanly. "Dominant" requires both half
    the total loss AND twice the runner-up, so an even 50/50 split is not
    reported as domination.
  - `src/core/graph.ts` — the adjacency, traversal and station-axis primitives
    both this and `geometry.ts` needed; `geometry.ts`'s private pipe-path
    helpers now come from there, so there is one implementation.
  - **The Results tab's title IS the run selector.** The sticky run strip is gone;
    the heading that said "Plots" now names the displayed run, switches to any
    record, and carries the outcome badge, the run's evidence and its
    partial/baseline flags. A heading that says nothing over a bar that repeats
    itself was two lines of chrome for one fact. The strip's jump buttons go
    with it — each section already opens from its own header.
  - **Charts label their axes like charts**: the y quantity is written down the
    y axis rather than in a header line above the plot, which pairs with the x
    axis selector already sitting in the x label's place.
  - **Any number of runs on one plot.** A plot's **Results** row names the run it
    reads and offers **+ Compare run…** for every other record; the same
    channels are resolved against each and drawn on the same axes, dashed and
    colour-matched to the channel they mirror, each labelled with its run. This
    is the comparison run history exists for — "which design was better?" — and
    it is per-plot, so one tab can compare two designs while the next reads the
    latest run alone (cap: four overlays).
    - Each overlay is resolved against **its own captured config**, so a
      variant that moved a node or lengthened a pipe plots on the geometry it
      actually ran.
    - `resampleOnto` (`plotSeries.ts`) interpolates an overlay onto the plot's
      x grid instead of reading it off by index, which would silently slide a
      run sampled on a different timestep along the axis — the exact error a
      comparison plot exists to prevent. Per-span quantities hold their value
      rather than sloping, and nothing is extrapolated past what a run covers.
    - The pinned baseline now renders through this same path rather than its
      own one-off overlay.
  - `InteractiveChart` gained per-series stepped rendering, and now skips
    non-finite samples instead of letting one `NaN` invalidate the whole
    polyline and drop the series.
- **Simulation variants** — a model file can now carry named alternatives to
  its network, so one `.fn` holds the design and the cases you want to compare
  against it.
  - Stored inside the `.fn` file as a new `variants:` field holding SPARSE
    patches (settings, per-element field overrides, added and removed
    elements) rather than copies, so the file stays small and readable as a
    diff and base edits keep propagating into every variant that does not
    override them. Files without variants serialize byte-identically, so the
    format extension is backwards compatible with no header bump.
  - `src/core/variants.ts` owns `applyVariant` / `diffVariant` as exact
    inverses (property-tested round trip). Patches naming elements the base no
    longer has are skipped and reported rather than thrown, because base edits
    and variant patches are authored independently.
  - Editing while a variant is active records into that variant's patch and
    leaves the base network untouched. Variants are excluded from the
    provenance hash, so adding one cannot stale another's results.
  - A **variant picker** at the top of the project outline switches variants
    and labels every section below it; rows the active variant overrides are
    marked, and the variant name also appears in the toolbar so it stays
    visible when the outline is hidden (Ctrl+\).
- **Runs are scoped to their model and variant.** Each run records the variant
  that produced it and appears in a flat, chronological, variant-tagged
  **Results** list; the ring-buffer cap is now per variant. Loading a different
  model clears the history, fixing runs from a previous file appearing in the
  new one's Results tab. A run from _another_ variant can be pinned as the
  comparison baseline, which is how variants are compared — the existing delta
  columns and dashed chart overlay do the work.
- **Results sidecar** — results are no longer session-only. They are mirrored
  into browser storage (so a reload resumes the session) and written to a
  portable `<model>.runs.json` containing each run's config snapshot, result,
  and diary. **Save** in the toolbar writes the model and, when there are runs,
  the sidecar with it, so one action captures the whole session; **Save** in
  the outline's Results section writes the sidecar alone. **Load** accepts a
  sidecar and attaches its runs to the open model.
- **Results can be discarded.** The **×** on a run row discards that run and
  **Discard** in the Results section header drops the whole list. Both confirm
  first, naming the run or counting the runs at stake, and both clear the
  browser-storage mirror — which also fixes the per-run delete in the Results
  tab: it used to leave the run in storage, so a reload brought it back.
  Neither is undoable, which the confirmations say.
- **Project outline polish**
  - Element rows now carry the **same symbol the canvas draws** — circle
    (internal node), rounded square (boundary), diamond (solid, dashed when
    ambient), and the component's P&ID glyph for branches and conductors — via
    a new shared `EntityGlyph` that the canvas creation rail also uses, so the
    two can no longer drift. Text badges (`PIPE`, `BND`) are gone.
  - **Instant hover summary cards**: hovering a row opens a panel naming the
    element, its endpoints, the two or three parameters that define it (with
    formula bindings shown as their expression), and its solved values when a
    run is displayed.
  - **Drag-reorder** within a section. Ordering round-trips through the `.fn`
    file and is undoable, but never marks results stale — see below.
  - Larger rotating chevrons and status icons in place of the tiny Unicode
    triangles and 7px dots.
- **Studio shell — a docked-IDE window layout** (COMSOL/FLACS direction)
  replaces the floating-panel layout. Three prototype shells (docked IDE,
  guided workflow stages, canvas-first minimal chrome) were built behind a
  `?shell=` flag, evaluated side by side, and the docked IDE won with the
  canvas-first prototype's command palette folded in; the flag and the losing
  shells were then removed. The new window is:
  - **Project outline** (left, Ctrl+\ toggles): one searchable tree over the
    whole project — Setup (solver / physics / fluids with named-fluid
    children / species / units / extensibility, each annotated with its
    current value; clicking opens the Setup tab on that section),
    every model entity (click to select and zoom), and the run history.
    Rows carry status icons fed by the readiness checks and validation errors,
    so "what is wrong and where" is answered by the tree.
  - **Docked properties inspector** (right, resizable) replacing the floating
    overlay — the panel no longer occludes the canvas, and it mounts only when
    something is selected so the canvas keeps the width otherwise.
  - **Setup as a workspace tab** replacing the modal settings dialog
    (see Changed).
  - **Command palette** (Cmd/Ctrl+K): run/cancel, place elements, open views,
    and jump to any element by id.
- **Full-detail zoom is now density-aware** — small models (≤50 elements)
  keep their canvas readout chips down to zoom 0.6 (dense models keep the
  conservative 0.75), compensating for the narrower canvas pane between the
  docks.
- **Problem-type templates in the New-model flow** — New now opens a template
  picker: Blank network (default, preserving the historical flow) plus six
  seeded starting points (liquid distribution, gas blowdown, conjugate heated
  pipe, counterflow heat exchanger, cryogenic chilldown, thruster feed) that
  pre-configure fluid, solver mode and numerics, physics flags, and a runnable
  starter topology, each labelled with what it seeds.
- **Deterministic solver-settings advisor** — `suggestSolverSettings()` in the
  core inspects the model (schedules → transient with derived dt/end time, gas
  through area changes → momentum flux + kinetic energy, two-phase-prone setups
  → extra under-relaxation, stiff transients → adaptive stepping) and the
  Solver settings tab shows each suggestion with its reason and a one-click
  Apply all. Silent when current settings already match.
- **Model readiness checklist** — `assessModelReadiness()` plus a checklist
  panel that combines advisory setup checks (topology, boundary conditions,
  connectivity, fluid, solve settings) with the live validation errors;
  each row click-selects the offending element. Hosted in the Studio drawer,
  the Guided Solve stage, and summarized in the canvas-first status strip.

- **Sectioned global settings** — six horizontal sections (Solver, Physics,
  Fluids, Species, Units, Extensibility) instead of one scrolling column of
  grids. It opens on Solver and returns there when you leave, so the basics
  stay one click away while the advanced surfaces get room.
- **Compressible formulation in the UI** — `settings.momentumFlux`,
  `kineticEnergy`, `momentumFluxScheme`, and `transonicAdmissibility` are
  editable on the new Physics tab, with the interlocks made visible (the scheme
  select is inert without momentum flux, the second-law audit is enabled only
  for the steady central-scheme case it applies to) and a derived line naming
  the formulation the current flags select. Previously these were reachable only
  by hand-editing the model text.
- **Newton strategy in the UI** — `settings.steadySolver`, `globalization`,
  `jacobian`, and the experimental `certifyAfterCoupling`, plus the adaptive
  absolute floors `adaptive.absTolP` / `absTolT`, behind an Advanced numerics
  disclosure on the Solver tab.
- **Closure-calibration editor** — `config.closureParams` (Dittus–Boelter,
  Miropolskii, Swamee–Jain constants plus the `solidCpScale` material
  multiplier) with published defaults as placeholders. Clearing a field deletes
  the key and an emptied group is dropped, so a network that overrides nothing
  stays bit-identical to one that never carried the field.
- **Species editor** — `config.species` gets a Settings tab: the species roster
  with optional whole-column cp / formation-enthalpy / viscosity properties, and
  an Arrhenius reaction list whose stoichiometry is entered per declared species
  so a reaction cannot name an unknown one. Node `massFractions` become editable
  in the property panel once species exist, with a running sum and a normalize
  action; removing a species purges its fractions.
- **Property-panel fields that had no control** — `branch.initialMdot` (as
  _Initial flow guess_, reading _Auto (0.1 kg/s)_ when unset),
  `pipe.frictionFactor` behind a Correlation/Constant-f mode selector (absent and
  zero are different configurations, so the mode is explicit),
  `pipe.diameterOut` behind a _Tapered outlet_ toggle,
  `heatedPipe.boilingModel`, `node.quality` behind a realFluid-only state-variable
  selector that keeps it mutually exclusive with temperature, and
  `node.fluidFrontInlet` on boundary nodes once a conductor opts into front
  transport.

### Changed

- **One orifice, one mass-flow law.** `orifice` and `orificeCompressible` are
  a single component. Mass flow is $\dot m = C_d A Y(r,\kappa)\sqrt{2\rho\Delta P}$
  with the ISO/AGA expansibility factor $Y$: $Y=1$ for liquids, $Y(r,\kappa)$
  (and choking at $r_*$) for gases. $\kappa$ is $\gamma$ for an ideal gas and
  $a^2\rho/P$ for a real fluid. Saved models that still say `orificeCompressible`
  load as `orifice`.

- **The steady bar charts are gone.** They normalized every channel to the
  largest value in the set, so the ordering carried no meaning and a tee
  rendered like a twenty-station chilldown: everything about how the components
  relate was lost. Plot against an axis instead — Element order gives the same
  comparison without pretending to be more.
- **The View dropdown and the preset/custom duality are gone**, along with the
  pinned set, the "primary" channel and follow-the-selection. A plot owns its
  channel list outright, so there is nothing to cap and nothing to derive;
  `src/ui/channelExplorer.ts` shrank to formatting and search.
- **The run overview cards are gone** — solve outcome, pressure and temperature
  envelopes, peak mass flow, numerical evidence, mass balance. Every one was
  already answered somewhere the analyst actually looks: the outcome and
  residual in the run strip, the envelopes in the plots themselves, and
  conservation by the mass-imbalance finding, which says so only when it is
  wrong instead of printing "0% of peak flow" on every healthy run.
- **Row status is an icon, and only for trouble** — an amber warning triangle
  or a red error circle, with healthy rows left unmarked. The green dot it
  replaces was wrong twice over: it read as one more entity glyph beside the
  outline's green boundary-node squares, and a column of "everything is fine"
  markers is noise you have to read past to find the one row that matters.
  Interior marks sit on top of the filled shapes rather than being knocked out
  of them, so the icons hold up on every row background. The variant picker's
  outcome marker shares the same component.
- **A pinned comparison baseline stays gold.** The star only turned gold on
  hover, so which run was pinned was invisible once the pointer moved away; it
  now stays lit and carries `aria-pressed`. Restoring a session also selects
  the newest run again, which fixes a pin that silently did nothing after a
  reload: pinning a baseline needs a displayed run to compare against, and
  nothing was selected.
- **Global Settings is now the Setup workspace tab**, alongside Model, Sweep,
  and Results. It had already stopped being a dialog; making it a tab makes
  the tab strip the one place that answers "which view am I in", and it now
  carries the same name as the outline section that links into it. The
  toolbar's Settings button is gone (the tab and the outline rows reach it),
  Escape no longer exits the view because a tab is not a dismissable overlay,
  and the store models it as `activeTab === 'config'` rather than a separate
  `showSettings` flag. Its six sections are unchanged, and it still opens on
  Solver and returns there when you leave.
- **The analysis workspace is the Results tab**, matching the outline's Results
  section and the run records it lists.
- **User-manual screenshots recaptured** from the 0.2.1 studio shell (docked
  outline, Setup / Results tabs, and composed plots). Regenerate with
  `npm run build && npx tsx scripts/capture-manual-figures.ts`.
- **The provenance hash now ignores entity array order.** Two configs that
  differ only in the order elements are listed describe the same network — the
  solver publishes the same id-keyed results — so `configHash` canonicalizes
  the order away, exactly as it already strips `notes`. This is what lets the
  new drag-reorder be a real, saved, undoable edit without invalidating a
  pinned run baseline. (Reordering does permute the solver's DOF layout, so a
  re-solve is physically identical but not bit-identical.)
- **The Sweep workspace's Promote now creates a saved variant** instead of
  appending a bare record to run history: the swept value becomes the variant's
  name, the swept field becomes its patch, and the promoted run is filed under
  it. Sweeps remain the session-only batch explorer; Promote is how an
  interesting point graduates into something that survives the session.
- **The run-and-readiness drawer is gone.** Run outcome already lives in the
  toolbar status pill and per-element readiness in the outline's status icons, so
  a third copy of both only cost the canvas height. `assessModelReadiness()`
  stays as the source of the outline's amber dots. The command-palette button
  moved to the toolbar.
- **Run orchestration extracted from the toolbar** — the worker/diary/trust
  lifecycle of a manual run now lives in `src/ui/runController.ts`, so any
  surface (toolbar, command palette, outline) starts and cancels runs through
  one shared, behavior-identical path.
- **Shell chrome decomposed for reuse** — the canvas tool rail is its own
  `CanvasRail` component, the Global Settings tab strip + bodies are mountable
  anywhere via `SettingsSections` (whole or one section at a time), and the
  workspace tabs / center view moved to shared shell building blocks. All
  legacy test ids are unchanged.
- **`customResistance` K(Re) tables are editable in the property panel**, as a
  Reynolds/K point grid beside the existing readout of the curve and the K last
  interpolated. A constant K can be promoted to a table (seeded flat, so K does
  not jump) and a table collapsed back. The panel no longer sends users to the
  model text view, and the optional `diameter` a table needs can be added from
  the panel rather than only edited when already present.
- **Entity and settings patches drop cleared keys** — `updateSettings`,
  `updateNode`, `updateBranch`, `updateSolidNode`, and `updateConductor` now
  remove `undefined`-valued keys at any depth instead of leaving them for the
  next `cloneConfig` JSON round-trip to strip. The in-memory config equals what
  a reload would produce, so text projection and provenance hashing see the same
  model.

## [0.2.0] - 2026-08-22

### Added

- **CEA-coupled reacting junctions** (`config.junctions`) — steady
  `kineticEnergy` solves can now join unlike oxidizer and fuel streams at a
  chamber node and close chamber pressure, O/F, temperature, and product-gas
  properties inside the monolithic Newton system. Offline NASA CEA tables
  cover LOX/RP-1 and LOX/CH₄ over 0.2–30 MPa and O/F 1–5. The shipped
  LOX/RP-1 thruster combines this closure with a choked nozzle and a
  42-station three-layer regenerative jacket; the combustion validation
  report checks CEA identities, chamber/injector balances, nozzle profiles,
  and the wall resistance network.
- **Limited-upwind momentum faces** (`settings.momentumFluxScheme`, default
  `"upwind"`) — GFSSP-style donor-cell momentum advection with MUSCL/van
  Albada limited face densities on compressible branches. Removes the
  central form's discrete expansion-shock roots by construction, making
  transonic solves seed-robust (choked flow lands 2–6 % high, first-order
  at the sonic cell). The legacy exact-integral `"central"` scheme remains
  available and is certified post-hoc by a second-law admissibility audit
  (`settings.transonicAdmissibility`) with re-seeding and
  `SteadyResult.warnings`.
- **Real-fluid transonic flow** — real-fluid (CoolProp) branches are
  upwind-eligible whenever `kineticEnergy` is on, so real fluids choke
  emergently through the same coupled `[P, ṁ, h]` Mach coupling as ideal
  gases. Validated with a nitrogen choked CD nozzle against an analytic
  ideal-gas twin (0.17 % mass-flow agreement, flat-cold-start robustness).
- **Bounded fused real-fluid value caches** — one 8192-entry exact-key
  `(fluid, P, h)` cache now serves `statePH`, `internalEnergyPH`, and
  `derivativesPH` together, while bounded generation caches cover supporting
  property lookups. This removes repeated flashes without the unbounded heap
  growth previously seen in long transients.

### Fixed

- **The toolbar no longer clips Cancel while a run is in flight** — the status
  cluster refused to shrink, so a narrow window cut into the button that stops
  a long transient. Run and Cancel are now unclippable and the in-flight
  progress readout is the one thing that yields: a number you cannot finish
  reading is cheaper to lose than the only way to stop the run.
- **Reported branch ΔP under `momentumFlux`** — the reported pressure drop
  now mirrors the converged momentum row exactly (`P_from − P_to` less the
  fluid-inertia term) instead of re-deriving a legacy constant-area central
  acceleration term that disagreed with the default upwind scheme, tapered
  branches, and junction-inlet exclusions.
- **Critical-point lookup fails loudly** — a failed CoolProp `PCRIT`/`TCRIT`
  read now throws instead of silently caching a fabricated critical point
  (`Pc = 1e7 Pa, Tc = 300 K`) that misrouted every downstream phase-region
  decision for the process lifetime.
- **Near-critical two-phase states** — the `h_g − h_f` gap is clamped in
  `statePH`'s dome branch and `twoPhaseDerivs`, so pressures approaching
  `Pc⁻` yield huge-but-finite qualities/derivatives instead of NaN/∞ in the
  Newton Jacobian. PT- and PH-path property reads gained output finiteness
  guards.
- **Zero-flow NaNs** — `darcyFrictionFactor` guards a non-finite Reynolds
  number (mdot = 0 with a zero-viscosity fluid) like its dual twin, fixing
  `Pipe`/`Bend.pressureDrop`; `HeatedPipe.getBranchHeat` returns 0 at zero
  flow instead of NaN when `ua = 0`.
- **`solveDense` regularization keeps the pivot sign** — a near-singular
  negative pivot no longer flips the Newton step direction.
- **Convection dispatcher fails loudly on an unknown correlation model**
  instead of silently evaluating it as Darr–Hartwig.
- **Pump curve validation** now requires strictly increasing flow points
  (the interpolator's assumption).
- **Canvas subnetwork creation** — a selected solid node's position is
  looked up by id (a truthiness bug could place the group container far
  from its members).
- **Formula previews** — committed formulas remain visible in the property
  panel when parameter resolution succeeds without returning that field in
  the resolved-binding map.
- **Schedule editor** — pasted multi-row blocks keep both columns; pending
  cell edits are committed and cleared before row remove/sort (a stale
  index could corrupt a reindexed row in Safari/Firefox); numeric cells
  reject trailing garbage ("10 ft") instead of silently truncating.
- **UI robustness** — `KTableField` no longer crashes on an empty K-table;
  solid-node temperature CSV export emits an empty cell instead of "NaN";
  store removal actions no longer materialize absent optional arrays;
  large-array `Math.min/max` spreads replaced with loop helpers; chart PNG
  export reports image-load failures; conditional React hooks in
  `CustomNode`/`CustomSolidNode` hoisted above the ghost early-return;
  connect-tool canvas rebuilds reuse one topology model (was O(N²)); stale
  React Flow callbacks no longer turn single selections into bulk selections;
  newly authored local components connect and embed immediately; and formula
  options open reliably from literal visual fields.
- **Solver worker hardening** — exfiltration-capable globals (`fetch`,
  `XMLHttpRequest`, `WebSocket`, `indexedDB`, `caches`, …) are stripped
  from the worker scope before any solve, as defense in depth around
  user-authored component code; the dead in-band cancel protocol was
  removed (cancel is terminate+respawn).
- **CI/config** — the scheduled/main job now runs the slow scientific
  suite (`RUN_SLOW=1`) and the full Playwright e2e suite (previously never
  run anywhere); `react-hooks/rules-of-hooks` is a lint error;
  `scripts/**` is typechecked; deploy credentials are scoped to the deploy
  job; stale example counts corrected; and the repository lint baseline is
  clean with zero warnings. Full scientific and four-way-sharded e2e jobs now
  gate pull requests, with Playwright diagnostics retained as artifacts.

### Changed

- **Solver hot paths** — nodal incidence and convection tables replace
  repeated whole-network scans; static predicates, residual seeds, and dual
  workspaces are reused; and accepted-step state restoration refills existing
  containers. These changes preserve accumulation order while reducing
  residual and Jacobian overhead on large networks.
- **Named-fluid settings** — every named continuum now has the same model,
  preset, CoolProp picker, and editable numeric-parameter controls as the
  default fluid, with unique accessible labels for repeated fields.
- **LOX/RP-1 thruster example** — the nozzle and regenerative jacket use a
  42-station table-driven grid, and the supersonic exhaust boundary is set to
  the matched-expansion pressure. Validation figures and the central-scheme
  admissibility findings were regenerated for the refined grid.
- **Example library** — dropped the standalone regenerative-cooling-channel
  and choked-CD-nozzle examples. Regenerative cooling and the choked nozzle
  now live only in the LOX/RP-1 thruster (combustor), which already couples
  both to a CEA reacting junction. Twelve shipped examples remain.
  Benchmark names no longer lead with GFSSP or SINDA/FLUINT; the citation
  is on the canvas note (e.g. "Reference: GFSSP Figure 10").
- **Real-fluid performance report** — re-measured on the current solver
  (limited-upwind faces, real-fluid transonic `[P, ṁ, h]`). Analytic Jacobian
  still dominates CoolProp cost; the report now measures and documents the
  implemented bounded fused value caches. Regenerable via
  `npx tsx scripts/real-fluid-performance.ts`.

## [0.1.0] - 2026-08-20

Initial public release of OpenFLUME (Open FLUid Model Environment).

### Added

- **Browser-first simulation** — a local-first finite-volume thermo-fluid
  network application and TypeScript solver library. Models solve in a web
  worker; no cloud service is required. An optional local companion server can
  serve the built app and discover local component files.
- **Steady and transient solvers** — coupled Newton–Raphson steady analysis and
  backward-Euler transient analysis with fixed or adaptive stepping, hybrid
  automatic/finite-difference Jacobians, scaling, line search and trust-region
  globalization, real-fluid PTC regularization, fluid inertia, trapped-gas
  cushions, schedules, event alignment, cancellation, and residual-based
  convergence reporting.
- **Fluid and energy models** — incompressible and thermally expandable
  liquids, ideal gases, and 124 CoolProp HEOS real fluids with two-phase
  properties. The enthalpy-primary `[P, ṁ, h]` system supports kinetic energy
  with every EOS; named fluid continua with different EOS classes can coexist
  and exchange heat through solids.
- **Compressible duct flow** — optional quasi-1-D momentum-flux and
  stagnation-enthalpy transport for Fanno friction, Rayleigh heating,
  converging-diverging nozzles, choking, and seeded supersonic expansion.
- **Flow components** — pipe, incompressible and compressible orifices,
  resistance, scheduled valve, static and dynamic check valves, relief valve,
  pump, bend, area change, cavitating venturi, flow source, pressure regulator,
  heated pipe, pressure-drop table, Reynolds-dependent resistance, and trusted
  user components. The dynamic check valve includes accepted-step
  spring-mass-damper poppet dynamics in transient runs; steady runs hold its
  configured initial position.
- **Conjugate heat transfer** — solid and ambient nodes coupled by conduction,
  convection, and radiation. Convection supports specified/custom
  coefficients, Dittus–Boelter, Miropolskii, Darr–Hartwig, and TT-WF models.
  Solid specific heat and conductivity support constants, sourced materials,
  temperature tables, temperature equations, and transient time tables.
  Opt-in fluid-front transport can gate TT-WF dry-side heat release.
- **Material catalogue** — sourced, range-aware properties for OFHC copper,
  GRCop-84, Aluminum 6061-T6, stainless steels 304 and 316, Inconel 718, PTFE,
  and anisotropic G-10 CR, with documented interpolation, clamping, provenance,
  and regression coverage.
- **Species and controls** — optional transient ideal-gas species advection and
  node-local stiff Arrhenius chemistry, plus safe expressions, lifecycle
  registers, stop/logic rules, and transient PID controllers.
- **Visual model editor** — drag-and-drop P&ID canvas, click or drag
  connections, component-specific property panels, undo/redo, multi-selection,
  model tables, physical-coordinate and 3-D views, free-form notes, automatic
  orientation, and subnetwork groups with tabs and ghost ports.
- **Formula-bound parameters** — selected geometry, component, and conductor
  fields can reference other model geometry through a safe static expression
  language, with dependency validation, unit-aware previews, and lossless text
  round trips.
- **Units and visualization** — SI, metric-engineering, and US-customary
  display presets (including Rankine), engineering formatting, time scrubbing,
  and shared canvas/channel coloring for all reported node, branch, and
  conductor quantities, including vapor quality.
- **Analysis workspace** — channel presets and custom plots, transient charts,
  result tables, run details and history, run comparison, solver convergence
  diaries, partial cancelled trajectories, and provenance-bearing CSV, JSON,
  and text exports.
- **Derived results** — enthalpy, internal energy, entropy, viscosity, specific
  heat, thermal conductivity, speed of sound, velocity, pressure drop,
  Reynolds and Mach numbers, volumetric flow, mass flux, dynamic pressure, heat
  flux, and heat-transfer coefficient where supported by the model.
- **Parameter exploration** — session-only linear sweeps of supported scalar
  fields, sequential worker execution, cancellation/rerun, variant comparison,
  provenance CSV export, stale-model detection, and promotion into Analysis
  history without mutating the source model.
- **Persistence and source editing** — lossless `.fn` text projection, Model
  Text editor, save/load, browser autosave, model provenance hashes, and canvas
  notes that do not invalidate numerical results.
- **Examples** — 13 shipped networks covering inspection, applications,
  published benchmarks, and extensibility, including tank blowdown, a
  single-phase cryogenic line-cooldown surrogate, conjugate heat transfer,
  mixed-fluid regenerative cooling, and a choked rocket chamber/nozzle.
- **Documentation and verification** — a complete user manual, architecture
  and extensibility references, worked examples, material/property references,
  and reproducible validation reports for incompressible hydraulics,
  compressible flow, thermal networks, tank transients, and rigid-column fluid
  transients. Automated coverage includes fast/full/slow Vitest tiers and
  Playwright end-to-end tests.
- **Validation and diagnostics** — pre-solve structural, physical, expression,
  and property validation with field-specific errors, plus issues and
  convergence evidence surfaced in the interface.

### Known limitations

- Compressible duct flow does not capture shocks, acoustic waves, or
  Rankine–Hugoniot jumps. Supersonic nozzle solutions require appropriate
  initialization, and thrust is not calculated.
- Fully coupled near-sonic kinetic-energy analysis is steady-oriented;
  transients use a segregated stagnation-enthalpy update and are not intended
  to track moving choking fronts.
- Real-fluid two-phase flow uses a homogeneous-equilibrium model; separated
  flow effects and general cavitation inception are not modeled, and difficult
  saturation-dome states can exhibit documented convergence limits.
- Fluid inertia is a lumped rigid-column model, not distributed water-hammer
  or method-of-characteristics wave propagation.
- Unlike fluid continua cannot mix at a junction and may couple only through
  solid walls.
- Reacting species transport is transient-only, and PID controllers do not
  provide anti-windup.
- User components execute trusted JavaScript and are not a security sandbox.
- The shipped cryogenic cooldown example is a qualitative single-phase
  surrogate, not a prediction of absolute two-phase chilldown time.
- The text projection (`.fn`) stores raw SI numbers only (property panels and
  results honor the display-unit preferences).
- Parameter sweeps and convergence diaries are session-only (not persisted).

[Unreleased]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.5.0...HEAD
[0.5.0]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.4.1...v0.5.0
[0.4.1]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.3.1...v0.4.0
[0.3.1]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.2.2...v0.3.0
[0.2.2]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/OpenFLUME/OpenFLUME/releases/tag/v0.1.0
