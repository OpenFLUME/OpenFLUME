# OpenFLUME

![OpenFLUME](docs/public/logo.svg)

[![CI](https://github.com/OpenFLUME/OpenFLUME/actions/workflows/ci.yml/badge.svg)](https://github.com/OpenFLUME/OpenFLUME/actions/workflows/ci.yml)
[![Deploy demo](https://github.com/OpenFLUME/OpenFLUME/actions/workflows/deploy.yml/badge.svg)](https://github.com/OpenFLUME/OpenFLUME/actions/workflows/deploy.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![DOI](https://zenodo.org/badge/1341200353.svg)](https://doi.org/10.5281/zenodo.22051608)
[![PyPI](https://img.shields.io/pypi/v/openflume.svg)](https://pypi.org/project/openflume/)
[![Docs](https://img.shields.io/badge/docs-openflume.github.io-197cb4.svg)](https://openflume.github.io/)

OpenFLUME (Open FLUid Model Environment) is an open-source thermo-fluid network solver in the tradition of NASA GFSSP and SINDA/FLUINT. You draw a network of nodes and branches. It solves the coupled mass, momentum and energy equations, steady or transient, with real-fluid properties, conjugate heat transfer, two-phase flow, compressible duct flow and combustion.

It is for engineers who size feed systems, cryogenic transfer lines, tank blowdowns, coolant loops and radiators, and for the students who learn on those problems. It runs as a desktop app, in the browser, from the command line and from Python.

**[Open the web app](https://openflume.github.io/OpenFLUME/)**. There is nothing to install, and your models stay on your machine. · **[Documentation](https://openflume.github.io/)**

![A cryogenic transfer line chills down: the canvas colors each station by temperature as the quench front moves down the line, and the plot follows the wall temperature.](docs/figures/demo.gif)

Open a model in one click: [tank blowdown](https://openflume.github.io/OpenFLUME/#example=tank-blowdown) · [cryogenic line chilldown](https://openflume.github.io/OpenFLUME/#example=cryogenic-line-cooldown) · [LOX/RP-1 thruster startup](https://openflume.github.io/OpenFLUME/#example=lox-rp-1-thruster-transient-startup) · [spacecraft radiator loop](https://openflume.github.io/OpenFLUME/#example=spacecraft-radiator-panel-ammonia-loop-heat-pipe) · [all 15 examples](https://openflume.github.io/examples.html)

## Install and run

| You want | Do this |
| --- | --- |
| The editor, no install | Open [openflume.github.io/OpenFLUME](https://openflume.github.io/OpenFLUME/) |
| The desktop editor | Download it from the [latest release](https://github.com/OpenFLUME/OpenFLUME/releases/latest): `OpenFLUME-<version>-aarch64.dmg` for a Mac with Apple silicon, `-x86_64.dmg` for an Intel Mac, `OpenFLUME-<version>-x86_64.msi` for Windows, and `openflume_<version>_amd64.deb` or `OpenFLUME-<version>-x86_64.AppImage` for Linux. On a Mac, drag OpenFLUME to Applications. |
| The command line | The desktop editor carries it. On macOS, choose **Install command-line tool** in the command palette (Cmd+K) or the About box. The Windows installer adds `openflume.exe` to your PATH, and the .deb installs `/usr/bin/openflume`. Without the editor, download the `openflume` archive from the same release or run `cargo install --path crates/cli`. See [Command line](docs/cli.md). |
| Python | `pip install openflume`. See [Python package](docs/python.md). |
| The solver as a Rust library | Depend on `crates/core` (`openflume-core`). See [manual §5.5](docs/user-manual.md#55-using-the-core-as-a-library). |
| To build from source | Install Rust 1.92 or newer with [rustup](https://rustup.rs), then `git clone https://github.com/OpenFLUME/OpenFLUME.git && cd OpenFLUME && cargo run -p openflume-app --release` |

The macOS app is not notarized by Apple yet, so macOS blocks its first start. On macOS 15 and later, open **System Settings → Privacy & Security** and click **Open Anyway**; on earlier versions, right-click OpenFLUME in Applications and choose **Open**.

In the editor, open **Examples**, pick **Sanity: orifice hand-calc** and click **Run**. The flow matches a hand calculation to 0.5 %. From a terminal: `openflume solve example:sanity-orifice-hand-calc`.

```python
import openflume as of

result = of.load("feed_system.fn").solve()   # a model saved from the editor
print(result.converged, result.node("tank")["pressure"])
```

Python wheels exist for CPython 3.10 and newer on Linux x86_64 and aarch64 (glibc and musl), macOS (Apple silicon and Intel) and Windows x86_64. On any other platform pip reports that no matching distribution exists.

## Documentation

- [Getting started](https://openflume.github.io/guides/getting-started.html), then the guides for [tank blowdown](https://openflume.github.io/guides/tank-blowdown.html), [feed systems](https://openflume.github.io/guides/feed-system.html) and [cryogenic chilldown](https://openflume.github.io/guides/cryogenic-chilldown.html)
- [User manual](docs/user-manual.md): equations, components, solver methods, the editor, worked examples and verification
- [Notes for GFSSP and SINDA/FLUINT users](https://openflume.github.io/guides/from-gfssp.html) and [teaching labs](https://openflume.github.io/teach/)
- [Command line](docs/cli.md), [Python](docs/python.md), [user code](docs/usercode.md), [fluid catalog](docs/fluid-catalogue.md)
- [Full index](docs/README.md)

## Validation

Every check belongs to one of three classes. Analytic verification compares against a closed-form solution, so a discrepancy is a code defect. Code-to-code benchmarks compare against published GFSSP and SINDA/FLUINT cases. Validation compares against digitized experimental data: NBS cryogenic chilldown, NASA critical-flow and tank self-pressurization tests, Hord's venturi cavitation data and the Shuttle radiator thermal-vacuum test.

Thirteen [validation reports](docs/validation/index.md) are generated from live solves. `openflume-report check` regenerates them and compares the result with the committed text, and CI reruns the full scientific suite weekly. Correlations without validation are labeled as such in [manual §8.5](docs/user-manual.md#85-correlation-status). If OpenFLUME disagrees with a reference you trust, [open an issue](https://github.com/OpenFLUME/OpenFLUME/issues/new/choose) with the reference and its tolerance.

OpenFLUME is a lumped-parameter network code. It has no shock capture, no acoustic wave propagation and no separated-flow two-phase model. The full list is in [manual §1.7](docs/user-manual.md#17-scope-boundaries).

## Contributing

Validation cases and documented disagreements with published references are the most welcome contributions. Read [CONTRIBUTING.md](CONTRIBUTING.md) first: numerical claims state their reference, tolerance and units, and no contribution may contain export-controlled material. See also the [Code of Conduct](CODE_OF_CONDUCT.md), [Security](SECURITY.md) and the [Changelog](CHANGELOG.md).

## Cite

> Rising, J. (2026). OpenFLUME: Open FLUid Model Environment (v0.5.0). Zenodo. [https://doi.org/10.5281/zenodo.22051608](https://doi.org/10.5281/zenodo.22051608)

Metadata is in [CITATION.cff](CITATION.cff); BibTeX and version DOIs are on the [citation page](https://openflume.github.io/cite.html).

## License

OpenFLUME is released under the [MIT License](LICENSE).

`crates/heos` (`openflume-heos`) implements the Helmholtz-energy (HEOS) backend of [CoolProp](https://github.com/CoolProp/CoolProp) in Rust and embeds CoolProp's fluid data (`crates/heos/data/fluids.bin`). CoolProp is Copyright (c) 2012-2018 Ian H. Bell and other CoolProp developers and is distributed under the MIT License; its notice is in [crates/heos/LICENSE-CoolProp](crates/heos/LICENSE-CoolProp).
