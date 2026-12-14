---
title: Why a thermo-fluid solver should run in the browser
description: The architecture behind OpenFLUME (Web Worker solver, CoolProp in WebAssembly, local-first storage, a Python package) and its trade-offs.
date: 2026-12-01
author: John Rising
---

# Why a thermo-fluid solver should run in the browser

_John Rising · 2026-12-01_

Engineering solvers have traditionally been desktop programs: licensed per seat, installed by an administrator, sometimes tied to one operating system. Newer ones run in the cloud, where your model goes up and results come back. OpenFLUME runs the whole solver in a browser tab, on your machine, from static files (and, since 0.5.0, also as a desktop app).

> **Update for 0.5.0.** This post was written for 0.4.1, a TypeScript solver calling `coolprop-wasm`. Version 0.5.0 is a Rust rewrite, so the architecture and performance sections below were rewritten to match it. The goals are unchanged, and the browser is still a first-class host: the same code now also builds as a native desktop app, a command line and a Python extension. The 0.4.1 measurements are kept in [real-fluid-performance.md](../real-fluid-performance.md) as a historical study.

Architecture details come from [docs/architecture.md](../architecture.md); performance numbers come from [docs/real-fluid-performance.md](../real-fluid-performance.md).

## Design goals

I wanted three properties, and the browser is the platform that provides all of them without asking anyone for anything.

**Zero install.** Anyone, including an engineer on a locked-down laptop, can follow a link and be solving a network seconds later, with no license server, administrator rights, or account. If I send someone a model, they can run it.

**Local-first.** The app is static files on GitHub Pages, the solver runs in your browser, and models are saved to local files and browser storage, so nothing is uploaded and you can verify that yourself. Running locally keeps model data on your machine; it doesn't by itself settle export-control questions, which remain yours to judge.

**One core, many hosts.** One Rust solver library (`openflume-core`) is compiled to WebAssembly for the browser, to a native desktop app, to the `openflume` command line, and to a Python extension. There is one implementation and one verification record, and the four hosts give the same answers.

## Architecture

### The solver runs in a Web Worker

In the browser, each solve runs in a dedicated Web Worker running the same crate's WebAssembly. The page sends the model and mode as JSON; the worker validates the model, posts throttled progress messages, and returns the result. A solve is a blocking call that cannot be suspended, so the worker is what keeps the page responsive. On the desktop the same job runs on a plain thread instead.

**Cancel** works two ways. On the desktop it is cooperative: the solver checks a shared token once per Newton iteration, so a cancelled transient returns its partial trajectory, labeled as partial. In the browser, cooperative cancel from the page would need `SharedArrayBuffer`, which requires cross-origin isolation headers a static host doesn't send by default, so Cancel terminates the worker and a fresh one is created on the next run; the partial data is the last progress report.

The worker keeps the UI responsive but is not a security boundary. User-authored components are now [Rhai](https://rhai.rs) scripts run in a restricted engine inside the solver: no file-system or network access, no clock, and every call bounded in operations, depth and size. That makes a component unable to harm your machine, but it still decides the physics it returns, so treat a model file that contains code like any other model input.

### Real fluids without a WebAssembly sidecar

Real-fluid properties come from `openflume-heos`, a pure-Rust implementation of CoolProp's Helmholtz-energy equations of state. It loads CoolProp's MIT-licensed fluid data, embedded in the binary, covers the 124 HEOS fluids of the catalogue, and is verified against reference tables generated from CoolProp (see [Provenance of the Rust port](../architecture.md#provenance-of-the-rust-port)). There is no separate module to download or initialise, in the browser or anywhere else.

### Local-first persistence

Models save as `.fn` files, a line-oriented, lossless text format that diffs cleanly in version control. The editor autosaves your current model (to browser storage in the browser, to a configuration directory on the desktop) and mirrors run results so a reload resumes the session. **Save** also writes a portable `<model>.runs.json` sidecar with each run's config snapshot, result, and solver diary. Autosave is not a backup; save the `.fn` file and sidecar if the work matters.

### The Python package is the same core

`pip install openflume` does not reimplement the solver ([docs/python.md](../python.md)). It is a native extension module built with PyO3 from the same Rust crates, one wheel per platform and no other runtime. Solves release the GIL, so threads run in parallel, Ctrl-C cancels a running solve, and parameter sweeps run on native threads in one process.

## Performance

The 0.4.1 study found real-fluid solves dominated by first-visit CoolProp flashes through WebAssembly, and concluded that porting the solver alone would not help much. The rewrite replaced both halves at once: the property backend and the solver. Measured on one machine (Apple M4 Max, release build; absolute numbers are machine-dependent):

| Operation                                        | Rust                                  |
| ------------------------------------------------ | ------------------------------------- |
| Nitrogen `HmassP` flash at 1 MPa, liquid / vapor | 12.1 µs / 12.7 µs per flash           |
| Same, from the study's `coolprop-wasm` build     | 119 µs per cached-state flash (a different machine, so indicative only) |
| Threads sharing one `RealFluid`, cache-miss path | 72 k, 142 k, 278 k, 490 k calls/s at 1, 2, 4, 8 threads |

And whole solves, Rust against the TypeScript solver, from the golden comparison in `docs/dev/porting-record.md` (release build, one core):

| Example                                    | Rust    | TypeScript |
| ------------------------------------------ | ------- | ---------- |
| N₂O cavitating venturi (transient)         | 10.2 ms | 31.8 ms    |
| Cryogenic line chilldown (two-phase)       | 167.8 ms | 451.1 ms  |
| LH₂ tank no-vent fill                      | 229.0 ms | 500.7 ms  |
| Cryogenic line cooldown                    | 2.68 s  | 16.7 s     |
| LOX/RP-1 thruster, transient startup       | 7.9 s   | 64.1 s     |

Across every shipped example the Rust solvers are 1.6× to 109× faster, median about 3.9×. The analytic Jacobian and the bounded exact-key caches of the 0.4.1 design were kept. The algorithms, tolerances and fallbacks are unchanged, which is why the verification record carries over.

## Trade-offs

- **The browser build has no cooperative cancellation.** Killing the worker is fine for a UI; the desktop app, the command line and Python all cancel cooperatively.
- **Sweeps.** `openflume sweep` and `openflume.sweep` run cases in parallel on native threads. The editor's own Sweep tab, which in 0.4.1 ran variants sequentially in the browser, is not yet ported to the 0.5.0 editor.
- **Equation-of-state last digits.** A pure-Rust EOS agrees with CoolProp to the tolerances in its reference tests, but not bit for bit. Almost everything agrees to far better than the stated tolerances of the reports; the exception is chilldown of subcooled liquid nitrogen, where a film-boiling handoff amplifies a 10⁻¹² difference into a visibly different trajectory ([user manual §8.4](../user-manual.md#_8-4-validation-against-experiment)).

The physics scope has its own, more important limits ([§1.7 Scope Boundaries](../user-manual.md#_1-7-scope-boundaries)): no shock capture, no acoustic wave propagation, HEM-only two-phase flow, cavitation only at the venturi closure, a pump curve for turbomachinery, and no general junction mixing.
