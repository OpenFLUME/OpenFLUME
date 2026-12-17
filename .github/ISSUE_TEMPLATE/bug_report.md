---
name: Bug report
about: Report a defect in the solver, editor, command line, Python package or tooling
title: ""
labels: bug
assignees: ""
---

## Before filing

Run the project gate locally and include the outcome:

```bash
cargo test
```

If it fails, include the failing command and its output.

## Description

What is wrong, in a sentence or two.

## Steps to reproduce

1. Go to '...'
2. Click on '...'
3. Run with settings '...'
4. See error

If the bug involves a specific network, attach the `.fn` file or a minimal
reduction of it.

## Expected behavior

What you expected to happen.

## Actual behavior

What actually happened. Include exact error messages, validation output, or
solver status text.

## Numerical concerns (if applicable)

If the bug concerns a numerical result (convergence, accuracy, physical
plausibility), state:

- The reference value you expected and its source (analytical, published
  benchmark, experiment)
- The tolerance you consider acceptable
- Units and assumptions

## Environment

- OS: [e.g. macOS 15, Ubuntu 24.04]
- Browser (if UI-related): [e.g. Chrome 128, Firefox 130]
- Editor (web or desktop), command line or Python package: [e.g. `openflume --version`, `pip show openflume`]
- Rust version (if built from source, `rustc --version`): [e.g. 1.95.0]
- Commit or version: [e.g. 0.5.0, or `git rev-parse HEAD`]

## Additional context

Screenshots, logs, or anything else that helps reproduce the issue.
