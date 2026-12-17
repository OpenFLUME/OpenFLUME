#!/usr/bin/env python3
"""Driver of the chilldown sensitivity study (docs/dev/porting-record.md, "FINDING 1 follow-up").

Runs `scripts/rust-port/chill-sensitivity.ts` (TypeScript solver) and the
`chill_sensitivity` example (Rust solver) over the same seeded ladder of
relative initial-wall-temperature perturbations and prints, per decade of the
perturbation, the spread of the chilldown time (knee) of each solver and the
TS-minus-Rust difference at equal perturbation.

    python3 scripts/rust-port/chill_sensitivity.py --row subLN2-P61.74 \
        --out /path/to/scratch [--N 3] [--dt 5] [--per-decade 12] [--jobs 8]

The ladder: eps = 0, the four explicit values 1e-15, 1e-13, 1e-11, 1e-9, and
`per-decade` random values (random sign, mantissa uniform in [1, 10)) in every
decade 1e-15 … 1e-4 (seeded: the same ladder on every run).  Results go to
<out>/<row>-N<N>.json.
"""
import argparse, json, os, random, statistics, subprocess, sys, math
from concurrent.futures import ThreadPoolExecutor

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))


def ladder(per_decade, lo=-15, hi=-4, seed=20261213):
    rnd = random.Random(seed)
    eps = [0.0, 1e-15, 1e-13, 1e-11, 1e-9]
    for k in range(lo, hi):
        for _ in range(per_decade):
            eps.append(rnd.choice([-1, 1]) * float(f"{rnd.uniform(1, 10):.3g}e{k}"))
    return eps


def run_chunks(cmd_for, eps, jobs):
    chunks = [eps[i::jobs] for i in range(jobs) if eps[i::jobs]]

    def go(ch):
        p = subprocess.run(cmd_for(ch), cwd=ROOT, capture_output=True, text=True)
        if p.returncode:
            sys.stderr.write(p.stderr[-2000:])
        return [json.loads(l[7:]) for l in p.stdout.splitlines() if l.startswith("RESULT ")]

    with ThreadPoolExecutor(jobs) as ex:
        return [r for part in ex.map(go, chunks) for r in part]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--row", required=True)
    ap.add_argument("--N", type=int, default=3)
    ap.add_argument("--dt", type=float)
    ap.add_argument("--per-decade", type=int, default=12)
    ap.add_argument("--jobs", type=int, default=8)
    ap.add_argument("--out", required=True)
    ap.add_argument("--sides", default="ts,rust")
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)
    eps = ladder(a.per_decade)
    dt = [f"--dt={a.dt}"] if a.dt else []
    res = []
    if "ts" in a.sides:
        res += run_chunks(
            lambda ch: ["npx", "tsx", "scripts/rust-port/chill-sensitivity.ts", f"--row={a.row}",
                        f"--N={a.N}", *dt, "--eps=" + ",".join(repr(e) for e in ch)], eps, a.jobs)
    if "rust" in a.sides:
        res += run_chunks(
            lambda ch: ["target/release/examples/chill_sensitivity", f"--row={a.row}",
                        f"--N={a.N}", *dt, "--eps=" + ",".join(repr(e) for e in ch)], eps, a.jobs)
    path = os.path.join(a.out, f"{a.row}-N{a.N}.json")
    json.dump(res, open(path, "w"))
    report(res)


def report(res):
    by = {}
    for r in res:
        by.setdefault((r["side"], r["eps"]), r)
    eps = sorted({e for (_, e) in by})

    def decade(e):
        return None if e == 0 else math.floor(math.log10(abs(e)) + 1e-9)

    print("decade | n | TS knee mean ± sd [min, max] | Rust knee mean ± sd [min, max] | max|TS-Rust| at equal eps")
    groups = {}
    for e in eps:
        groups.setdefault(decade(e), []).append(e)
    for d in sorted(groups, key=lambda x: -99 if x is None else x):
        row = []
        for side in ("ts", "rust"):
            v = [by[(side, e)]["kneeS"] for e in groups[d] if (side, e) in by and by[(side, e)]["kneeS"] is not None]
            if v:
                row.append(f"{statistics.mean(v):.3f} ± {statistics.pstdev(v):.3f} [{min(v):.3f}, {max(v):.3f}]")
            else:
                row.append("-")
        diffs = [abs(by[("ts", e)]["kneeS"] - by[("rust", e)]["kneeS"]) for e in groups[d]
                 if ("ts", e) in by and ("rust", e) in by
                 and by[("ts", e)]["kneeS"] is not None and by[("rust", e)]["kneeS"] is not None]
        print(f"{'0' if d is None else '1e%d' % d} | {len(groups[d])} | {row[0]} | {row[1]} | {max(diffs) if diffs else float('nan'):.3f}")


if __name__ == "__main__":
    main()
