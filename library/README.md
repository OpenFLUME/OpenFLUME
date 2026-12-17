# Component library

`library/components/` holds user component definitions: [Rhai](https://rhai.rs)
scripts for project-specific hardware that the built-in components
(`crates/core/src/components/`) do not cover. The desktop editor reads this
directory directly. For the web build, `openflume serve` serves the app and
the library from one process:

```bash
cd crates/app && trunk build --release && cd ../..   # static site in crates/app/dist
cargo run --release -p openflume-cli -- serve      # finds crates/app/dist itself
```

Then open the printed URL (default <http://127.0.0.1:4174/>). The library API
(`GET /api/library`, `POST /api/library/components`), its bounds, status codes
and options are documented in
[docs/cli.md](../docs/cli.md#serve). Set `LIBRARY_DIR` or `--library` to use
another directory.

## File format

- Files live under `library/components/` (or `$LIBRARY_DIR`) and end in
  `.component.rhai`. Subdirectories are scanned recursively; other files are
  ignored.
- Each file is a self-contained Rhai script with no imports and no exports. It
  declares a `metadata` map (`name`, `label?`, `description?`, `version?`,
  `params?`) and the function `pressure_drop(args)`, plus an optional
  `heat(args)`. `metadata.params` is an array of
  `#{ name, label?, unit?, "default", min?, max? }`; quote `"default"`,
  because it is a reserved word in Rhai. Every default is a finite number.
  Branches reference `metadata.name` and supply per-instance `params` and an
  optional `area`.
- `pressure_drop(args)` receives `mdot`, `rho`, `mu`, `t`, optional `T`,
  `pFrom`, `pTo` and `area` (absent means `()`), `params`, and a read-only
  `fluid` accessor for the branch. It returns a finite pressure drop in Pa. It
  cannot read registers, the network or solver internals.
- `heat(args)` receives `mdot`, `Tup`, `cp`, optional `P`, `h` and `area`,
  `params` and `fluid`, and returns a finite heat rate in W.
- [`components/example-resistance.component.rhai`](components/example-resistance.component.rhai)
  is a commented template, a K-factor resistance.

The full contract is in [docs/usercode.md](../docs/usercode.md).

## Trust model

Component files are code. They run in a sandboxed Rhai engine with no
file-system, network or module access, no clock, no `eval`, and bounded
operations, recursion and sizes. A component can only return a number, but
that number can silently change your physics. When a model embeds source that
does not match the local library, the editor asks before running it and
remembers your answer by source hash.

- Only put files here that you would run as code, and read component files
  from other people line by line before you add them, including files you
  `POST` to the server.
- The server binds to loopback by default. Its write endpoint creates new
  files only, under slug names directly in the library root, with a 256 KiB
  body cap and a read timeout. It is not authenticated: anything that can
  reach the port can add component code, and the editor runs it on the next
  load.
- On a non-loopback bind (`--host` or `OPENFLUME_HOST`), the server serves
  executable source and the app to that interface. The write endpoint answers
  403 there unless `ALLOW_REMOTE_WRITES=1` is set, and the server prints a
  warning at startup when it is.
- Keep library files in version control so changes to physics code show up
  in diffs.
