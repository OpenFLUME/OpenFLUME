#!/bin/zsh
# Usage: scripts/rust-port/diff-report.sh <name> <md-file> [figures-dir]
# Runs the Rust generator into $T/rs and diffs against the TS reference run ($T/ts-ref/docs/validation).
T=${REPORT_TMP:-/private/var/folders/sj/sc7cl8bx2f18cmk66lplkzyc0000gn/T/opencode}
cd "$(dirname $0)/../.."
s=$(date +%s)
target/release/openflume-report run --out $T/rs $1 > $T/rs-$1.log 2>&1 || { tail -5 $T/rs-$1.log; exit 1; }
echo "$1: $(( $(date +%s) - s )) s"
diff $T/ts-ref/docs/validation/$2 $T/rs/$2 > $T/diff-$1.txt && echo "md identical" || echo "md differs: $(grep -c '^[<>]' $T/diff-$1.txt) lines (see $T/diff-$1.txt)"
if [ -n "$3" ]; then diff -rq $T/ts-ref/docs/validation/figures/$3 $T/rs/figures/$3 && echo "figures identical"; fi
