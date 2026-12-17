# Security Policy

## Reporting a vulnerability

Please report suspected vulnerabilities privately through GitHub's security
advisory feature for this repository. Do not open a public issue until a fix or
disclosure plan has been agreed. Include reproduction steps, affected versions
or commits, and the expected impact.

There is no response-time commitment. Reports are acknowledged and assessed
as maintainers are available.

## Supported versions

Security fixes go to the default branch and the next release. There are no
maintained release branches.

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

What the sandbox does not give you:

- A component still decides the numbers it returns, so a malicious or buggy
  component can silently change a result. Review it like any other model
  content. The editor asks for consent before it runs embedded code that
  matches neither a local-library source nor a source hash you have trusted,
  and asks again when the source changes. Hashes identify content. They are
  not signatures.
- The limits are resource bounds. There is no formal proof of isolation. The
  sandbox is only as strong as the Rhai engine and its configuration
  (`crates/core/src/usercode/sandbox.rs`); report any escape, or any way to
  exceed the bounds, as a vulnerability.
- In the browser build the solver runs in a Web Worker so the page stays
  responsive. The worker is not a security boundary.

Expressions (formula bindings, logic rules, controllers) use the core's own
parser and never evaluate code.

The `openflume serve` command exposes files from its configured
component-library directory and serves the web build. It binds loopback by
default, refuses requests whose `Host` header does not name a loopback host
on a loopback bind, blocks path traversal and symlink escapes, restricts writes to
exclusive creation of slug-named `*.component.rhai` files with a size-capped,
time-limited request body, refuses chunked request bodies, and disables the
creation endpoint on a non-loopback interface unless `ALLOW_REMOTE_WRITES=1`
is set. Bind it only to the interfaces you intend, and check its directory and
environment before use. The web app keeps models on your machine, but imported
models, browser storage, downloads and the companion server still cross trust
boundaries.

## Export control

Nothing in this repository is export controlled. All source code,
documentation, material property data, and validation data derive from
lawfully published sources in the public domain (as defined in ITAR §120.34
and EAR §734.7). Contributions must not include export-controlled material.
Public availability alone is not enough: technical data released without
authorization remains controlled. See
[Contributing](CONTRIBUTING.md).
