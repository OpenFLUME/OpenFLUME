# Tools

| path | what |
| ---- | ---- |
| `build-cea-tables.py` | generates `crates/core/src/combustion/cea_tables.rs` from NASA CEA (`pip install cea==3.3.2 numpy`; `--check` byte-compares the committed file, run in CI) |
| `build-nasa-species.py` | generates `crates/core/src/fluids/nasa_species.rs`, the NASA Glenn coefficients of the thermally perfect gas species, from CEA's `data/thermo.inp` (`git clone https://github.com/nasa/cea`; `--check` byte-compares the committed file) |
| `build-docs-redirects.py` | redirect stubs from `/OpenFLUME/docs/` to the docs site (run by `deploy.yml`) |
| `render-app-icon.py` | renders the "O" mark of `docs/public/favicon.svg` on a tile to the window icon `crates/app/assets/icon-256.png` and the package icons in `crates/app/packaging/icons` (`.icns`, `.ico`, PNGs) (`uv run tools/render-app-icon.py`; needs the Cairo library) |
| `heos-incomp-pack.py` | packs CoolProp's incompressible liquids into `crates/heos/data/incomp.bin` (provenance in `crates/heos/data/README.md`) |
| `heos-incomp-reference.py` | native-CoolProp 7.2.0 reference table for the incompressible backend (`crates/heos/tests/reference_incomp/`) |
| `gerg-mixture-reference.py` | GERG-2008 reference table (CoolProp 7.2.0 HEOS mixture backend) for the Dalton mixture's cross-term envelope: He–N₂, He–O₂, He–H₂ over the mixing ullage boxes (`crates/core/tests/reference/gerg_mixtures.json`, read by `crates/core/tests/gerg_envelope.rs`) |
| `reference/` | independent Python comparators/table builders for the MRS validation (`validation/data/digitized/mrs/README.md`) |
| `typescript-reference/` | provenance: the TypeScript scripts that generated the checked-in goldens (README inside) |
| `render-demo.py` | the demo animation `docs/public/demo.{mp4,webm}`, `demo-poster.png` and `docs/figures/demo.gif`, from `crates/app/tests/demo_animation.rs` (`uv run tools/render-demo.py`) |
| `render-og-image.py` | the social image `docs/public/og-image.png` and `crates/app/assets/og-image.png` (`uv run tools/render-og-image.py`) |
