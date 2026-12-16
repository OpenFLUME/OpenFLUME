# Tools

| path | what |
| ---- | ---- |
| `build-cea-tables.py` | generates `crates/core/src/combustion/cea_tables.rs` from NASA CEA (`pip install cea==3.3.2 numpy`; `--check` byte-compares the committed file, run in CI) |
| `build-docs-redirects.py` | redirect stubs for the old `/OpenFLUME/docs/` address (run by `deploy.yml`) |
| `render-app-icon.py` | renders the "O" mark of `docs/public/favicon.svg` to the native app icon `crates/app/assets/icon-256.png` (`uv run tools/render-app-icon.py`; needs the Cairo library) |
| `heos-incomp-pack.py` | packs CoolProp's incompressible liquids into `crates/heos/data/incomp.bin` (provenance in `crates/heos/data/README.md`) |
| `heos-incomp-reference.py` | native-CoolProp 7.2.0 reference table for the incompressible backend (`crates/heos/tests/reference_incomp/`) |
| `reference/` | independent Python comparators/table builders for the MRS validation (`validation/data/digitized/mrs/README.md`) |
| `typescript-reference/` | provenance: the TypeScript scripts that generated the checked-in goldens (README inside) |
| `test_coverage_audit.py`, `ts_test_cases.mjs`, `test_coverage_ports.txt` | audit of the TypeScript → Rust test port: extracts every case of the `last-typescript` tag with the TypeScript compiler API, matches it to the Rust tests and writes `docs/dev/test-coverage-matrix.md` (usage in the script's docstring; needs a TS worktree and any installed `typescript` npm package) |
