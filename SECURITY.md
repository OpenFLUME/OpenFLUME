# Security Policy

## Reporting a vulnerability

Please report suspected vulnerabilities privately through GitHub's security
advisory feature for this repository. Do not open a public issue until a fix or
disclosure plan has been agreed. Include reproduction steps, affected versions
or commits, and the expected impact.

No formal response-time SLA is currently offered, but reports will be
acknowledged and assessed as maintainers are available.

## Supported versions

This project is pre-release and currently supports only the latest code on the
default branch. There are no maintained release branches.

## Trust boundaries

Network files may contain embedded user components (`componentLibrary`). These
are [Rhai](https://rhai.rs) scripts, not native or JavaScript code. The core
compiles and runs them in a restricted engine:

- no file-system, network, process or module access (`import` and `eval` are
  disabled; the only functions available are Rhai's pure math, string, array
  and map packages and a read-only fluid-property accessor);
- no clock or random source, so evaluation is deterministic;
- `print` and `debug` output is discarded;
- every call is bounded: 1,000,000 operations, call depth 32, expression depth
  64, strings up to 4 KiB, arrays up to 4,096 elements, maps up to 256
  entries, and source up to 256 KiB. A runaway loop fails with an error instead
  of hanging the solve.

The same limits apply in the desktop app, the web build, the `openflume`
command line and the Python package, because they all run the one core.

What this does **not** give you:

- A component still decides the numbers it returns, so a malicious or buggy
  component can silently change a result. It remains model content to review
  (the app asks for consent before running embedded code that does not match a
  local-library source or a source hash you previously trusted; changing the
  source asks again). Hashes identify content; they are not signatures.
- The limits are resource bounds, not a formal proof of isolation. The sandbox
  is only as strong as the Rhai engine and its configuration
  (`crates/core/src/usercode/sandbox.rs`); report any escape, or any way to
  exceed the bounds, as a vulnerability.
- In the browser build the solver runs in a Web Worker for responsiveness. That
  keeps computation off the UI thread; it is not a security boundary.

Expressions (formula bindings, logic rules, controllers) use the core's own
parser and never evaluate code.

The `openflume serve` command exposes files from its configured
component-library directory and serves the web build. It binds loopback by
default, blocks path traversal and symlink escapes, restricts writes to
exclusive creation of slug-named `*.component.rhai` files with a size-capped,
time-limited request body, refuses chunked request bodies, and disables the
creation endpoint on a non-loopback interface unless `ALLOW_REMOTE_WRITES=1`
is set. Bind it only to intended interfaces and review its directory and
environment configuration before use. The web app is local-first, but imported
models, local storage, downloads, and companion server access still cross trust
boundaries.

## Export control

Nothing in this repository is export controlled. All source code,
documentation, material property data, and validation data derive from
lawfully published sources in the public domain (as defined in ITAR §120.34
and EAR §734.7). Contributions must not include export-controlled material.
Note that public availability alone is not sufficient: technical data
released without authorization remains controlled. See
[Contributing](CONTRIBUTING.md).
