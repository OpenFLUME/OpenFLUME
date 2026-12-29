//! Integration tests of the `openflume` binary over the shipped examples.

use std::io::{BufRead, Read, Write};
use std::net::TcpStream;

use std::process::{Command as StdCommand, Stdio};
use std::time::Duration;

use assert_cmd::Command;
use serde_json::Value;
use tempfile::TempDir;

fn openflume() -> Command {
    assert_cmd::cargo::cargo_bin_cmd!("openflume")
}

struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run(args: &[&str]) -> Out {
    let o = openflume().args(args).output().unwrap();
    Out {
        code: o.status.code().unwrap(),
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
    }
}

fn run_stdin(args: &[&str], input: &str) -> Out {
    let o = openflume().args(args).write_stdin(input).output().unwrap();
    Out {
        code: o.status.code().unwrap(),
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
    }
}

fn solve_json(args: &[&str]) -> Value {
    let mut a = vec!["solve", "--json", "-q"];
    a.extend_from_slice(args);
    let out = run(&a);
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
    serde_json::from_str(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", out.stdout))
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

// ── examples ───────────────────────────────────────────────────────────────

fn slugs() -> Vec<String> {
    let out = run(&["examples", "list", "--json"]);
    assert_eq!(out.code, 0);
    let list: Value = serde_json::from_str(&out.stdout).unwrap();
    list.as_array()
        .unwrap()
        .iter()
        .map(|e| e["slug"].as_str().unwrap().to_string())
        .collect()
}

/// Examples that take seconds even optimised; covered with `--include-ignored`.
const SLOW: &[&str] = &[
    "cryogenic-line-cooldown",
    "lox-rp-1-thruster-transient-startup",
    "messenger-dual-mode-propulsion-mercury-orbit-insertion",
];

#[test]
fn examples_list_names_every_example() {
    let out = run(&["examples", "list"]);
    assert_eq!(out.code, 0);
    assert_eq!(out.stdout.lines().count(), 31);
    assert!(out.stdout.contains("tank-blowdown"));
    assert!(out.stdout.contains("Tank blowdown"));
    assert_eq!(slugs().len(), 31);
}

#[test]
fn every_example_validates() {
    for slug in slugs() {
        let out = run(&["validate", &format!("example:{slug}")]);
        assert_eq!(out.code, 0, "{slug}: {}", out.stderr);
        assert!(out.stdout.starts_with("ok: "), "{slug}: {}", out.stdout);
    }
}

#[test]
fn every_fast_example_solves_and_converges() {
    for slug in slugs() {
        if SLOW.contains(&slug.as_str()) {
            continue;
        }
        let out = run(&[
            "solve",
            &format!("example:{slug}"),
            "--json",
            "--compact",
            "-q",
        ]);
        assert_eq!(out.code, 0, "{slug}: {}", out.stderr);
        let v: Value = serde_json::from_str(&out.stdout).unwrap();
        assert_eq!(v["converged"], true, "{slug}");
    }
}

#[test]
#[ignore = "slow: seconds-long transients (cryogenic-line-cooldown, lox-rp-1-thruster-transient-startup, messenger-dual-mode-propulsion-mercury-orbit-insertion)"]
fn slow_examples_solve_and_converge() {
    for slug in SLOW {
        let v = solve_json(&[&format!("example:{slug}")]);
        assert_eq!(v["converged"], true, "{slug}");
    }
}

#[test]
fn orifice_matches_the_hand_calculation() {
    // mdot = Cd·A·sqrt(2·rho·dP) = 0.6 · 1e-4 · sqrt(2 · 1000 · 1e5) = 0.8485 kg/s.
    let v = solve_json(&["example:sanity-orifice-hand-calc"]);
    let expected = 0.6 * 1e-4 * (2.0f64 * 1000.0 * 1e5).sqrt();
    let mdot = f(&v["branches"]["o"]["mdot"]);
    assert!(
        ((mdot - expected) / expected).abs() < 1e-6,
        "{mdot} vs {expected}"
    );
    assert_eq!(f(&v["nodes"]["in"]["pressure"]), 200_000.0);
}

#[test]
fn examples_show_prints_loadable_text_and_json() {
    let fn_text = run(&["examples", "show", "three-pipe-junction"]);
    assert_eq!(fn_text.code, 0);
    assert!(fn_text.stdout.starts_with("// Fluid Network config v2"));
    let json = run(&[
        "examples",
        "show",
        "Three-pipe junction",
        "--format",
        "json",
    ]);
    assert_eq!(json.code, 0);
    let v: Value = serde_json::from_str(&json.stdout).unwrap();
    assert_eq!(v["meta"]["version"], 2);
    assert_eq!(run(&["examples", "show", "nope"]).code, 2);
}

#[test]
fn examples_write_never_overwrites_without_force() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().to_str().unwrap();
    let first = run(&["examples", "write", "tank-blowdown", "--dir", dir]);
    assert_eq!(first.code, 0, "{}", first.stderr);
    let path = tmp.path().join("tank-blowdown.fn");
    let original = std::fs::read_to_string(&path).unwrap();
    assert_eq!(original, run(&["examples", "show", "tank-blowdown"]).stdout);

    std::fs::write(&path, "mine").unwrap();
    let second = run(&["examples", "write", "tank-blowdown", "--dir", dir]);
    assert_eq!(second.code, 2);
    assert!(
        second.stderr.contains("already exists"),
        "{}",
        second.stderr
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");

    let forced = run(&[
        "examples",
        "write",
        "tank-blowdown",
        "--dir",
        dir,
        "--force",
    ]);
    assert_eq!(forced.code, 0);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);

    // JSON output lands in .json and solves identically to the .fn.
    let json_path = tmp.path().join("x.json");
    let j = run(&[
        "examples",
        "write",
        "sanity-orifice-hand-calc",
        "--format",
        "json",
        "-o",
        json_path.to_str().unwrap(),
    ]);
    assert_eq!(j.code, 0);
    let v = solve_json(&[json_path.to_str().unwrap()]);
    assert_eq!(v["converged"], true);
}

#[test]
fn the_steady_summary_counts_the_newton_iterations_of_the_shaft_speed_search() {
    let out = run(&["solve", "example:single-spool-gas-turbine-nasa-t-mats-maps"]);
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
    let line = out
        .stdout
        .lines()
        .find(|l| l.starts_with("steady: converged after"))
        .unwrap_or_else(|| panic!("{}", out.stdout));
    let v = solve_json(&["example:single-spool-gas-turbine-nasa-t-mats-maps"]);
    let newton = v["newtonIterations"].as_u64().unwrap();
    let solves = v["shafts"]["spool"]["iterations"].as_u64().unwrap();
    assert!(newton > solves, "{line}");
    assert!(
        line.contains(&format!(
            "after {newton} Newton iterations ({solves} shaft speed solves)"
        )),
        "{line}"
    );
}

// ── validate ───────────────────────────────────────────────────────────────

#[test]
fn validate_reports_every_problem_and_exits_2() {
    let out = run(&[
        "validate",
        "example:three-pipe-junction",
        "--set",
        "branches[0].to=missing-node",
    ]);
    assert_eq!(out.code, 2);
    assert!(out.stderr.contains("failed validation"), "{}", out.stderr);
    assert!(out.stderr.contains("missing-node"), "{}", out.stderr);

    let j = run(&[
        "validate",
        "example:three-pipe-junction",
        "--set",
        "branches[0].to=missing-node",
        "--json",
    ]);
    assert_eq!(j.code, 2);
    let v: Value = serde_json::from_str(&j.stdout).unwrap();
    assert_eq!(v["valid"], false);
    assert!(!v["errors"].as_array().unwrap().is_empty());
}

#[test]
fn solve_refuses_an_invalid_model_with_exit_2() {
    let out = run(&[
        "solve",
        "example:three-pipe-junction",
        "--set",
        "branches[0].to=missing-node",
    ]);
    assert_eq!(out.code, 2);
    assert!(out.stdout.is_empty());
}

/// A real fluid without a viscosity model runs on the μ = 0 fallback; the
/// model is valid, but `validate` and `solve` say so when an element reads μ.
#[test]
fn a_fluid_without_a_transport_model_is_valid_with_a_warning() {
    let venturi = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../core/tests/golden/builders/nitrous-oxide-cavitating-venturi-steady.fn"
    );
    let tmp = TempDir::new().unwrap();
    // Nitrous oxide has the NISTIR 8209 transport models: a Colebrook pipe
    // in place of the venturi reads μ and draws no warning.
    let n2o_pipe = tmp.path().join("n2o-pipe.fn");
    let text = std::fs::read_to_string(venturi).unwrap().replace(
        r#"cavitatingVenturi data: {"label":"Cavitating venturi","throatArea":0.0000049087,"cd":0.84,"recoveryFactor":0.55}"#,
        r#"pipe data: {"label":"Line","length":1,"diameter":0.002,"roughness":0.0000015}"#,
    );
    assert!(text.contains("pipe data"));
    std::fs::write(&n2o_pipe, text).unwrap();
    let out = run(&["validate", n2o_pipe.to_str().unwrap()]);
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
    assert!(!out.stderr.contains("warning:"), "stderr: {}", out.stderr);

    // Hydrogen sulfide has no conductivity model: the correlation on `conv`
    // reads k = 0.
    let path = tmp.path().join("h2s-convection.json");
    let model_json = serde_json::json!({
        "meta": { "name": "h2s", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "HydrogenSulfide" } },
        "nodes": [
            { "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
            { "id": "M", "type": "internal", "x": 100, "y": 0, "pressure": 1.5e5, "temperature": 300 },
            { "id": "B", "type": "boundary", "x": 200, "y": 0, "pressure": 1e5, "temperature": 300 }
        ],
        "solidNodes": [
            { "id": "W", "type": "solid", "x": 100, "y": 100, "temperature": 350, "mass": 1, "cp": 500 }
        ],
        "branches": [
            { "id": "b1", "from": "A", "to": "M", "component": { "type": "orifice", "area": 1e-5, "cd": 0.6 } },
            { "id": "b2", "from": "M", "to": "B", "component": { "type": "orifice", "area": 1e-5, "cd": 0.6 } }
        ],
        "conductors": [
            { "id": "conv", "from": "M", "to": "W", "type": { "kind": "convection", "area": 0.01,
                "correlation": { "model": "dittusBoelter", "diameter": 0.02, "flowArea": 3e-4 } } }
        ]
    });
    std::fs::write(&path, model_json.to_string()).unwrap();
    let model = path.to_str().unwrap();
    let out = run(&["validate", model]);
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("warning:") && out.stderr.contains("no thermal-conductivity model"),
        "stderr: {}",
        out.stderr
    );
    let j = run(&["validate", model, "--json"]);
    assert_eq!(j.code, 0);
    let v: Value = serde_json::from_str(&j.stdout).unwrap();
    assert_eq!(v["valid"], true);
    assert_eq!(v["warnings"].as_array().unwrap().len(), 1);
    // Models without the problem keep the old JSON shape.
    let ok: Value =
        serde_json::from_str(&run(&["validate", "example:tank-blowdown", "--json"]).stdout)
            .unwrap();
    assert!(ok.get("warnings").is_none());

    let solved = run(&["solve", model]);
    assert!(
        solved.stderr.contains("no thermal-conductivity model"),
        "stderr: {}",
        solved.stderr
    );
    let quiet = run(&["solve", model, "-q"]);
    assert!(
        !quiet.stderr.contains("warning:"),
        "stderr: {}",
        quiet.stderr
    );
}

/// A huge `endTime / dt` used to abort the process on a failed allocation
/// ("memory allocation of 8000000000000000000 bytes failed"); it is now a
/// validation error.
#[test]
fn an_excessive_transient_step_count_is_a_validation_error_with_exit_2() {
    let out = run(&[
        "solve",
        "example:tank-blowdown",
        "--set",
        "settings.endTime=1e12",
        "--set",
        "settings.dt=1e-6",
        "-q",
    ]);
    assert_eq!(out.code, 2, "stderr: {}", out.stderr);
    assert!(out.stdout.is_empty());
    assert!(
        out.stderr.contains("more than the limit of 10000000"),
        "stderr: {}",
        out.stderr
    );
}

#[test]
fn unreadable_and_unparsable_input_exit_2() {
    assert_eq!(run(&["solve", "/definitely/not/here.fn"]).code, 2);
    let bad = run_stdin(&["validate", "-"], "garbage\n");
    assert_eq!(bad.code, 2);
    assert!(
        bad.stderr.contains("could not parse model"),
        "{}",
        bad.stderr
    );
    let bad_json = run_stdin(
        &["validate", "-"],
        "{\"meta\": {\"name\": \"x\", \"version\": 99}}",
    );
    assert_eq!(bad_json.code, 2);
    assert!(
        bad_json.stderr.contains("meta.version"),
        "{}",
        bad_json.stderr
    );
}

#[test]
fn usage_errors_exit_2() {
    assert_eq!(run(&["solve"]).code, 2);
    assert_eq!(run(&["frobnicate"]).code, 2);
    assert_eq!(
        run(&["solve", "example:tank-blowdown", "--mode", "sideways"]).code,
        2
    );
    assert_eq!(run(&["solve", "example:nope"]).code, 2);
}

// ── solve ──────────────────────────────────────────────────────────────────

#[test]
fn a_non_converged_solve_exits_1_and_still_prints_its_best_state() {
    let out = run(&[
        "solve",
        "example:water-distribution-network",
        "--set",
        "settings.maxIterations=1",
        "-q",
        "--json",
    ]);
    assert_eq!(out.code, 1, "{}", out.stderr);
    let v: Value = serde_json::from_str(&out.stdout).unwrap();
    assert_eq!(v["converged"], false);
}

#[test]
fn set_edits_the_model_by_id_or_index() {
    let base = f(&solve_json(&["example:sanity-orifice-hand-calc"])["branches"]["o"]["mdot"]);
    for path in [
        "branches[o].component.area",
        "branches.o.component.area",
        "branches[0].component.area",
    ] {
        let v = solve_json(&[
            "example:sanity-orifice-hand-calc",
            "--set",
            &format!("{path}=0.0002"),
        ]);
        let mdot = f(&v["branches"]["o"]["mdot"]);
        assert!(((mdot - 2.0 * base) / base).abs() < 1e-6, "{path}: {mdot}");
    }
    // A formula binding goes through as JSON.
    let v = solve_json(&[
        "example:sanity-orifice-hand-calc",
        "--set",
        r#"branches[o].component.area={"expr":"2e-4"}"#,
    ]);
    assert!(((f(&v["branches"]["o"]["mdot"]) - 2.0 * base) / base).abs() < 1e-6);
}

#[test]
fn set_errors_are_reported_with_paths_and_exit_2() {
    for (assignment, needle) in [
        ("settings.bogus=1", "settings.bogus"),
        ("branches[zz].x=1", "no element with id"),
        ("nope.x=1", "no such field"),
        ("settings.tolerance=\"loose\"", "settings.tolerance"),
        ("nonsense", "PATH=VALUE"),
    ] {
        let out = run(&["solve", "example:three-pipe-junction", "--set", assignment]);
        assert_eq!(out.code, 2, "{assignment}");
        assert!(out.stderr.contains(needle), "{assignment}: {}", out.stderr);
    }
}

#[test]
fn mode_override_runs_a_transient_model_steady() {
    let v = solve_json(&["example:tank-blowdown", "--mode", "steady"]);
    assert!(v.get("times").is_none());
    assert!(v["iterations"].is_number());
}

/// The model is validated as written (transient, where controllers are
/// valid), by the CLI and by the solver entry point alike, so `--mode steady`
/// runs a model that has a controller.
#[test]
fn mode_override_runs_a_transient_model_with_a_controller_steady() {
    let v = solve_json(&["example:electric-pump-feed-speed-ramp", "--mode", "steady"]);
    assert!(v.get("times").is_none());
    assert_eq!(v["converged"], Value::Bool(true));
}

/// `--mode` against `settings.mode` warns once on stderr, naming only what
/// the model has, and leaves the result and exit code alone.
#[test]
fn mode_override_warns_what_it_leaves_out() {
    let warning = |out: &Out| -> Vec<String> {
        out.stderr
            .lines()
            .filter(|l| l.starts_with("warning: solving this "))
            .map(str::to_string)
            .collect()
    };
    let cases = [
        (
            "example:electric-pump-feed-speed-ramp",
            "steady",
            "warning: solving this transient model in steady mode ignores its controllers",
        ),
        (
            "example:entrapped-air-line",
            "steady",
            "warning: solving this transient model in steady mode ignores its gas cushions",
        ),
        (
            "example:thermoelectric-detector-cooler",
            "steady",
            "warning: solving this transient model in steady mode ignores its thermoelectric current schedules",
        ),
        (
            "example:piston-tank-blowdown",
            "steady",
            "warning: solving this transient model in steady mode ignores its interface dynamics",
        ),
        (
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../core/tests/golden/builders/chilldown2p-n2-l6-ttwf-dt2.5-end5.fn"
            ),
            "steady",
            "warning: solving this transient model in steady mode ignores its TT-WF wetted-fraction evolution",
        ),
        (
            "example:single-spool-gas-turbine-nasa-t-mats-maps",
            "transient",
            "warning: solving this steady model in transient mode skips the transient-only checks of: internal node volumes and initial states; shaft inertia",
        ),
    ];
    for (model, mode, expected) in cases {
        let out = run(&[
            "solve",
            model,
            "--mode",
            mode,
            "--set",
            "settings.maxIterations=1",
            "--set",
            "settings.endTime=0.001",
            "--set",
            "settings.dt=0.001",
        ]);
        assert_eq!(warning(&out), [expected], "{model}: {}", out.stderr);
    }

    // Nothing left out (tank-blowdown has none of the features), the model's
    // own mode, and -q: no warning.
    for args in [
        &["solve", "example:tank-blowdown", "--mode", "steady"][..],
        &[
            "solve",
            "example:electric-pump-feed-speed-ramp",
            "--mode",
            "transient",
        ][..],
        &[
            "solve",
            "example:electric-pump-feed-speed-ramp",
            "--mode",
            "steady",
            "-q",
        ][..],
    ] {
        let out = run(args);
        assert_eq!(out.code, 0, "{args:?}: {}", out.stderr);
        assert!(warning(&out).is_empty(), "{args:?}: {}", out.stderr);
    }

    // The warning changes neither the result nor the exit code.
    let args = ["example:electric-pump-feed-speed-ramp", "--mode", "steady"];
    let mut quiet = vec!["solve", "--json", "-q"];
    quiet.extend_from_slice(&args);
    let mut loud = vec!["solve", "--json"];
    loud.extend_from_slice(&args);
    let (q, l) = (run(&quiet), run(&loud));
    assert_eq!((q.code, l.code), (0, 0));
    assert_eq!(q.stdout, l.stdout);
    assert_eq!(warning(&l).len(), 1, "{}", l.stderr);

    // A sweep warns once, for the base model.
    let out = run(&[
        "sweep",
        "example:electric-pump-feed-speed-ramp",
        "--mode",
        "steady",
        "--param",
        "settings.maxIterations=1,2",
    ]);
    assert_eq!(
        warning(&out),
        ["warning: solving this transient model in steady mode ignores its controllers"],
        "{}",
        out.stderr
    );
}

#[test]
fn transient_solve_with_a_shortened_end_time() {
    let v = solve_json(&["example:tank-blowdown", "--set", "settings.endTime=1"]);
    let times = v["times"].as_array().unwrap();
    assert_eq!(f(&times[0]), 0.0);
    assert!((f(times.last().unwrap()) - 1.0).abs() < 1e-9);
    let p = v["nodes"]["tank"]["pressure"].as_array().unwrap();
    assert_eq!(p.len(), times.len());
    assert!((f(&p[0]) - 500_000.0).abs() < 1e-6);
    assert!(
        p.windows(2).all(|w| f(&w[1]) < f(&w[0])),
        "tank pressure falls monotonically"
    );
}

#[test]
fn csv_steady_is_long_form() {
    let out = run(&["solve", "example:sanity-orifice-hand-calc", "--csv", "-q"]);
    assert_eq!(out.code, 0);
    let mut lines = out.stdout.lines();
    assert_eq!(lines.next(), Some("kind,id,quantity,value"));
    assert!(
        out.stdout
            .lines()
            .any(|l| l.starts_with("node,in,pressure,200000"))
    );
    assert!(
        out.stdout
            .lines()
            .any(|l| l.starts_with("branch,o,mdot,0.8485"))
    );
    assert!(
        out.stdout
            .lines()
            .any(|l| l == "result,energyClosure,bound,0.0001"),
        "{}",
        out.stdout
    );
}

#[test]
fn csv_transient_is_one_row_per_step() {
    let out = run(&[
        "solve",
        "example:tank-blowdown",
        "--set",
        "settings.endTime=0.2",
        "--csv",
        "-q",
    ]);
    assert_eq!(out.code, 0);
    let mut lines = out.stdout.lines();
    let header: Vec<&str> = lines.next().unwrap().split(',').collect();
    assert_eq!(header[0], "time");
    assert!(header.contains(&"node.tank.pressure"));
    assert!(header.contains(&"branch.orifice.mdot"));
    let rows: Vec<&str> = lines.collect();
    assert!(rows.len() > 2);
    assert!(rows.iter().all(|r| r.split(',').count() == header.len()));
    assert!(rows[0].starts_with("0,") || rows[0].starts_with("0.0,"));
}

#[test]
fn out_writes_a_file_and_leaves_stdout_empty() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("result.json");
    let out = run(&[
        "solve",
        "example:sanity-orifice-hand-calc",
        "--json",
        "-q",
        "-o",
        path.to_str().unwrap(),
    ]);
    assert_eq!(out.code, 0);
    assert!(out.stdout.is_empty());
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(v["converged"], true);
}

#[test]
fn the_default_output_is_a_readable_summary() {
    let out = run(&["solve", "example:sanity-orifice-hand-calc", "-q"]);
    assert_eq!(out.code, 0);
    assert!(out.stdout.contains("steady: converged"), "{}", out.stdout);
    assert!(
        out.stdout.contains("energy closure: global"),
        "{}",
        out.stdout
    );
    assert!(out.stdout.contains("mdot"));
}

#[test]
fn solving_from_stdin_sniffs_json_and_text() {
    let text = run(&["examples", "show", "sanity-orifice-hand-calc"]).stdout;
    let json = run(&[
        "examples",
        "show",
        "sanity-orifice-hand-calc",
        "--format",
        "json",
    ])
    .stdout;
    for input in [text, json] {
        let out = run_stdin(&["solve", "-", "--json", "-q"], &input);
        assert_eq!(out.code, 0, "{}", out.stderr);
        let v: Value = serde_json::from_str(&out.stdout).unwrap();
        assert_eq!(v["converged"], true);
    }
}

#[test]
fn variants_can_be_selected() {
    // Build a model with one variant that raises the inlet to 300 kPa, so the
    // pressure drop doubles and the flow scales by sqrt(2).
    let json = run(&[
        "examples",
        "show",
        "sanity-orifice-hand-calc",
        "--format",
        "json",
    ])
    .stdout;
    let mut model: Value = serde_json::from_str(&json).unwrap();
    model["variants"] = serde_json::json!([{
        "id": "big", "name": "Big orifice",
        "patch": { "nodes": { "in": { "pressure": 300000 } } }
    }]);
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("v.json");
    std::fs::write(&path, model.to_string()).unwrap();
    let p = path.to_str().unwrap();

    let base = f(&solve_json(&[p])["branches"]["o"]["mdot"]);
    for name in ["big", "Big orifice"] {
        let v = solve_json(&[p, "--variant", name]);
        let mdot = f(&v["branches"]["o"]["mdot"]);
        assert!(
            ((mdot - std::f64::consts::SQRT_2 * base) / base).abs() < 1e-6,
            "{name}: {mdot} vs {base}"
        );
    }
    let missing = run(&["solve", p, "--variant", "nope"]);
    assert_eq!(missing.code, 2);
    assert!(missing.stderr.contains("available"), "{}", missing.stderr);
}

// ── convert ────────────────────────────────────────────────────────────────

#[test]
fn convert_round_trips_text_and_json_without_changing_the_result() {
    let tmp = TempDir::new().unwrap();
    let fn_path = tmp.path().join("a.fn");
    let json_path = tmp.path().join("a.json");
    let back_path = tmp.path().join("b.fn");
    run(&[
        "examples",
        "write",
        "three-pipe-junction",
        "-o",
        fn_path.to_str().unwrap(),
    ]);

    // The target defaults to the opposite format; --out's extension decides it too.
    let to_json = run(&[
        "convert",
        fn_path.to_str().unwrap(),
        "-o",
        json_path.to_str().unwrap(),
    ]);
    assert_eq!(to_json.code, 0, "{}", to_json.stderr);
    let parsed: Value =
        serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
    assert_eq!(parsed["meta"]["version"], 2);
    let to_fn = run(&[
        "convert",
        json_path.to_str().unwrap(),
        "-o",
        back_path.to_str().unwrap(),
    ]);
    assert_eq!(to_fn.code, 0, "{}", to_fn.stderr);
    // fn → json → fn → json is stable (the .fn writer orders fields canonically,
    // so the first text may differ from the hand-written example's order).
    let again = tmp.path().join("again.json");
    let again_out = run(&[
        "convert",
        back_path.to_str().unwrap(),
        "-o",
        again.to_str().unwrap(),
    ]);
    assert_eq!(again_out.code, 0, "{}", again_out.stderr);
    let json_a: Value =
        serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
    let json_b: Value = serde_json::from_str(&std::fs::read_to_string(&again).unwrap()).unwrap();
    assert_eq!(json_a, json_b);

    let a = solve_json(&[fn_path.to_str().unwrap()]);
    let b = solve_json(&[json_path.to_str().unwrap()]);
    for (id, flow) in a["branches"].as_object().unwrap() {
        assert_eq!(flow["mdot"], b["branches"][id]["mdot"], "{id}");
    }

    // stdout, explicit --to.
    let out = run(&["convert", json_path.to_str().unwrap(), "--to", "fn"]);
    assert_eq!(out.stdout, std::fs::read_to_string(&back_path).unwrap());
}

#[test]
fn convert_rejects_unparsable_input() {
    assert_eq!(run_stdin(&["convert", "-"], "nonsense").code, 2);
}

// ── fluids ─────────────────────────────────────────────────────────────────

#[test]
fn fluids_list_shows_the_catalogue() {
    let all = run(&["fluids", "list", "--json"]);
    assert_eq!(all.code, 0);
    let all: Vec<Value> = serde_json::from_str(&all.stdout).unwrap();
    assert_eq!(all.len(), 124);
    let curated = run(&["fluids", "list", "--curated", "--json"]);
    let curated: Vec<Value> = serde_json::from_str(&curated.stdout).unwrap();
    assert_eq!(curated.len(), 9);
    let names: Vec<&str> = all.iter().map(|e| e["name"].as_str().unwrap()).collect();
    for n in ["Nitrogen", "Oxygen", "Hydrogen", "Methane", "Water"] {
        assert!(names.contains(&n), "{n}");
    }
    let text = run(&["fluids", "list"]);
    assert!(text.stdout.lines().any(|l| l.starts_with("Nitrogen")));
}

#[test]
fn fluids_list_incomp_shows_the_coolants_with_basis_and_ranges() {
    let out = run(&["fluids", "list", "--incomp", "--json"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let all: Vec<Value> = serde_json::from_str(&out.stdout).unwrap();
    // CoolProp's 126 INCOMP fluids less its 6 `Example*` entries.
    assert_eq!(all.len(), 120);
    assert!(
        all.iter()
            .all(|e| !e["name"].as_str().unwrap().starts_with("Example"))
    );
    let mpg = all.iter().find(|e| e["name"] == "MPG").unwrap();
    assert_eq!(mpg["basis"], "mass");
    assert_eq!((f(&mpg["tMin"]), f(&mpg["tMax"])), (173.15, 373.15));
    assert_eq!((f(&mpg["xMin"]), f(&mpg["xMax"])), (0.0, 0.6));
    let t66 = all.iter().find(|e| e["name"] == "T66").unwrap();
    assert_eq!(t66["basis"], "pure");
    assert!(t66["xMin"].is_null());
    let text = run(&["fluids", "list", "--incomp"]);
    assert!(
        text.stdout
            .lines()
            .any(|l| l.starts_with("MPG ") && l.contains("mass"))
    );
}

#[test]
fn fluids_props_evaluates_an_incomp_coolant() {
    // Reference: openflume_heos::IncompFluid MPG[0.4] at 2 bar, 300 K
    // (CoolProp 7.2 INCOMP::MPG-40%: ρ = 1028.3000 kg/m³, cp = 3728.7985).
    let v = props_json(&["INCOMP::MPG-40%", "-P", "2e5", "-T", "300"]);
    assert!((f(&v["density"]) - 1028.300024).abs() < 1e-5, "{v}");
    assert!((f(&v["cp"]) - 3728.798505).abs() < 1e-5, "{v}");
    assert!(v["speedOfSound"].is_null());
    let bad = run(&[
        "fluids",
        "props",
        "INCOMP::MPG-40%",
        "-P",
        "2e5",
        "-T",
        "240",
        "--prop",
        "density",
    ]);
    assert_eq!(bad.code, 2);
    assert!(bad.stdout.contains("freezing point"), "{}", bad.stdout);
}

fn props_json(args: &[&str]) -> Value {
    let mut a = vec!["fluids", "props", "--json"];
    a.extend_from_slice(args);
    let out = run(&a);
    assert_eq!(out.code, 0, "{}", out.stderr);
    serde_json::from_str(&out.stdout).unwrap()
}

#[test]
fn nitrogen_density_at_one_atmosphere_is_near_ideal() {
    // N2, 1 atm, 300 K: rho ≈ P·M/(R·T) = 101325·0.0280134/(8.314462618·300)
    // = 1.1380 kg/m³ (compressibility Z ≈ 0.9997).
    let v = props_json(&["Nitrogen", "-P", "101325", "-T", "300"]);
    let rho = f(&v["density"]);
    assert!(((rho - 1.1380) / 1.1380).abs() < 1e-3, "{rho}");
    // The alias resolves to the same fluid.
    assert_eq!(
        props_json(&["N2", "-P", "101325", "-T", "300"])["density"],
        v["density"]
    );
}

#[test]
fn oxygen_saturation_and_critical_point() {
    // Normal boiling point of O2 ≈ 90.19 K; critical point ≈ 154.58 K, 5.043 MPa.
    let v = props_json(&["Oxygen", "-P", "101325"]);
    assert!((f(&v["saturationTemperature"]) - 90.19).abs() < 0.05);
    let c = props_json(&["Oxygen"]);
    assert!((f(&c["criticalTemperature"]) - 154.58).abs() < 0.05);
    assert!(((f(&c["criticalPressure"]) - 5.043e6) / 5.043e6).abs() < 1e-3);
}

#[test]
fn quality_input_gives_the_two_phase_state() {
    let v = props_json(&["Water", "-P", "101325", "-Q", "0.5"]);
    let q = f(&v["state.quality"]);
    assert!((q - 0.5).abs() < 0.01, "{q}");
    assert_eq!(v["state.phase"], "twoPhase");
}

#[test]
fn analytic_models_and_unsupported_properties() {
    let v = props_json(&[
        "--model",
        "idealGas",
        "--param",
        "R=287",
        "--param",
        "gamma=1.4",
        "-P",
        "100000",
        "-T",
        "300",
    ]);
    let rho = f(&v["density"]);
    assert!(((rho - 1e5 / (287.0 * 300.0)) / rho).abs() < 1e-12);
    // Incompressible liquids have no entropy: null in the listing...
    let w = props_json(&[
        "--model",
        "incompressible",
        "--preset",
        "water",
        "-P",
        "1e5",
        "-T",
        "300",
    ]);
    assert!(w["entropy"].is_null());
    // ...and an error when asked for explicitly.
    let out = run(&[
        "fluids",
        "props",
        "--model",
        "incompressible",
        "--preset",
        "water",
        "-P",
        "1e5",
        "-T",
        "300",
        "--prop",
        "entropy",
    ]);
    assert_eq!(out.code, 2);
    assert!(out.stdout.contains("n/a"), "{}", out.stdout);
}

#[test]
fn props_input_errors_exit_2() {
    assert_eq!(run(&["fluids", "props"]).code, 2);
    assert_eq!(
        run(&["fluids", "props", "Unobtainium", "-P", "1e5", "-T", "300"]).code,
        2
    );
    assert_eq!(run(&["fluids", "props", "Nitrogen", "-T", "300"]).code, 2);
    assert_eq!(
        run(&[
            "fluids", "props", "Nitrogen", "-P", "1e5", "-T", "300", "-H", "1"
        ])
        .code,
        2
    );
    assert_eq!(
        run(&[
            "fluids", "props", "Nitrogen", "-P", "1e5", "-T", "300", "--prop", "bogus"
        ])
        .code,
        2
    );
}

#[test]
fn mixture_props_are_the_dalton_mixture_state() {
    // Reference: DaltonMixture::state_pt and ::transport of the same
    // components at the same (P, T, Y), called here. Tolerance: exact (0
    // ulp); JSON numbers round-trip f64.
    let (p, t, y) = (50e5, 300.0, [0.125, 0.875]);
    let v = props_json(&[
        "--mixture",
        "Helium:0.125,Nitrogen:0.875",
        "-P",
        "50e5",
        "-T",
        "300",
    ]);
    let mix = openflume_core::fluids::DaltonMixture::new(&["Helium", "Nitrogen"]).unwrap();
    let st = mix.state_pt(p, t, &y, true).unwrap();
    let tr = mix.transport(&st);
    assert_eq!(v["backend"], "heos");
    assert_eq!(f(&v["density"]), st.rho, "{v}");
    assert_eq!(f(&v["enthalpy"]), st.h);
    assert_eq!(f(&v["entropy"]), st.s);
    assert_eq!(f(&v["cp"]), st.cp.unwrap());
    assert_eq!(f(&v["speedOfSound"]), st.sound_speed.unwrap());
    assert_eq!(f(&v["viscosity"]), tr.mu.unwrap());
    assert_eq!(f(&v["thermalConductivity"]), tr.k.unwrap());
    let pk = st.partial_pressures();
    for (i, name) in ["Helium", "Nitrogen"].iter().enumerate() {
        assert_eq!(f(&v[format!("{name}.massFraction")]), y[i]);
        assert_eq!(f(&v[format!("{name}.moleFraction")]), st.mole_fractions[i]);
        assert_eq!(f(&v[format!("{name}.partialPressure")]), pk[i]);
        assert!(v[format!("{name}.condensateFraction")].is_null(), "{v}");
    }
    // Mole fractions in give the same state as the mass fractions they
    // convert to: x_He = (Y/M)_He / Σ Y/M, so the round trip agrees to the
    // rounding of the conversion, 1e-12 relative in ρ.
    let x = st.mole_fractions.clone();
    let spec = format!("Helium:{},Nitrogen:{}", x[0], x[1]);
    let m = props_json(&[
        "--mixture",
        &spec,
        "--mole-fractions",
        "-P",
        "50e5",
        "-T",
        "300",
    ]);
    assert!(((f(&m["density"]) - st.rho) / st.rho).abs() < 1e-12, "{m}");
    // Partial pressures in: the pressure is their sum, to the 1e-13
    // relative residual of each component's (p_k, T) density root.
    let pp = props_json(&[
        "--mixture",
        "Helium:1e5,Nitrogen:1e5",
        "--partial-pressures",
        "-T",
        "300",
    ]);
    assert!((f(&pp["pressure"]) - 2e5).abs() < 1e-7, "{pp}");
    assert!(
        (f(&pp["Helium.partialPressure"]) - 1e5).abs() < 1e-7,
        "{pp}"
    );
}

#[test]
fn a_mixture_with_one_present_component_prints_the_pure_fluid() {
    // Reference: `fluids props Nitrogen --backend heos` at 50 bar, 300 K.
    // Tolerance: the printed precision (10 significant digits); Dalton's
    // law at Y_He = 0 is pure nitrogen, up to the 1e-13 relative pressure
    // residual of the mixture's density root.
    let rows = |args: &[&str]| -> Vec<(String, String)> {
        let out = run(args);
        assert_eq!(out.code, 0, "{}", out.stderr);
        out.stdout
            .lines()
            .filter_map(|l| {
                let mut it = l.split_whitespace();
                Some((it.next()?.to_string(), it.next()?.to_string()))
            })
            .collect()
    };
    let pure = rows(&[
        "fluids",
        "props",
        "Nitrogen",
        "--backend",
        "heos",
        "-P",
        "50e5",
        "-T",
        "300",
    ]);
    let mix = rows(&[
        "fluids",
        "props",
        "--mixture",
        "Helium:0,Nitrogen:1",
        "-P",
        "50e5",
        "-T",
        "300",
    ]);
    assert_eq!(pure.len(), 10, "{pure:?}");
    for (name, value) in &pure {
        let got = mix
            .iter()
            .find(|(n, _)| n == name)
            .unwrap_or_else(|| panic!("{name} missing from {mix:?}"));
        assert_eq!(&got.1, value, "{name}");
    }
}

#[test]
fn a_fogged_mixture_reports_its_condensate() {
    // He + N2O at 6 MPa, 293 K, Y_He = 0.005: helium carries about 0.96 MPa,
    // so N2O sits at its vapor pressure (about 5.04 MPa, CoolProp HEOS) at a
    // partial density of about 314 kg/m³, between the saturated vapor
    // (157 kg/m³) and liquid (786 kg/m³) densities. Lever rule:
    // 1 − q = (1/ρ_v − 1/ρ_k)/(1/ρ_v − 1/ρ_l) ≈ 0.62.
    let v = props_json(&[
        "--mixture",
        "Helium:0.005,NitrousOxide:0.995",
        "-P",
        "6e6",
        "-T",
        "293",
    ]);
    let c = f(&v["NitrousOxide.condensateFraction"]);
    assert!((c - 0.62).abs() < 0.02, "{v}");
    assert!(v["Helium.condensateFraction"].is_null());
    let p_n2o = f(&v["NitrousOxide.partialPressure"]);
    assert!((p_n2o - 5.04e6).abs() < 0.01e6, "{p_n2o}");
    // Wilke's rule over helium and the NISTIR 8209 N2O viscosity.
    assert!(f(&v["viscosity"]) > 0.0, "{v}");
    // Xenon has no HEOS viscosity model: unavailable, never 0.
    let text = run(&[
        "fluids",
        "props",
        "--mixture",
        "Helium:0.5,Xenon:0.5",
        "-P",
        "1e5",
        "-T",
        "300",
    ]);
    assert_eq!(text.code, 0);
    assert!(
        text.stdout.contains("n/a (no viscosity model for Xenon)"),
        "{}",
        text.stdout
    );
}

#[test]
fn mixture_input_errors_exit_2() {
    let bad = |args: &[&str], message: &str| {
        let mut a = vec!["fluids", "props", "--mixture"];
        a.extend_from_slice(args);
        let out = run(&a);
        assert_eq!(out.code, 2, "{args:?}: {}", out.stdout);
        assert!(out.stderr.contains(message), "{args:?}: {}", out.stderr);
    };
    let pt = ["-P", "1e6", "-T", "300"];
    let with = |spec: &'static str, rest: &[&'static str]| {
        let mut a = vec![spec];
        a.extend_from_slice(rest);
        a
    };
    bad(
        &with("Unobtainium:1", &pt),
        "\"Unobtainium\" is not a CoolProp HEOS fluid",
    );
    bad(
        &with("Helium:0.5,Nitrogen:0.6", &pt),
        "mass fractions sum to 1.1",
    );
    bad(
        &with("Helium:-0.1,Nitrogen:1.1", &pt),
        "must be finite and not negative",
    );
    bad(&with("Helium=1", &pt), "expected NAME:VALUE");
    bad(&with("Helium:x", &pt), "\"x\" is not a number");
    bad(&with("Helium:0.5,Helium:0.5", &pt), "listed twice");
    bad(&["Helium:0.5,Nitrogen:0.5", "-T", "300"], "needs -P");
    bad(
        &[
            "Helium:1e5,Nitrogen:1e5",
            "--partial-pressures",
            "-P",
            "2e5",
            "-T",
            "300",
        ],
        "takes -T and no -P",
    );
    bad(
        &with(
            "Helium:0.5,Nitrogen:0.5",
            &["-P", "1e6", "-T", "300", "--backend", "tabular"],
        ),
        "evaluated on HEOS",
    );
    // Arguments that do not apply to a mixture are usage errors.
    bad(
        &with(
            "Nitrogen:1",
            &["-P", "1e6", "-T", "300", "--prop", "density"],
        ),
        "cannot be used with",
    );
}

// ── sweep ──────────────────────────────────────────────────────────────────

fn sweep_rows(args: &[&str]) -> (Out, Vec<Vec<String>>, Vec<String>) {
    let mut a = vec!["sweep", "-q"];
    a.extend_from_slice(args);
    let out = run(&a);
    let mut lines = out.stdout.lines();
    let header: Vec<String> = lines
        .next()
        .map(|h| h.split(',').map(String::from).collect())
        .unwrap_or_default();
    let rows = lines
        .map(|l| l.split(',').map(String::from).collect())
        .collect();
    (out, rows, header)
}

#[test]
fn sweep_product_runs_every_combination_in_order() {
    let (out, rows, header) = sweep_rows(&[
        "example:sanity-orifice-hand-calc",
        "--param",
        "branches[o].component.cd=0.5,0.6",
        "--param",
        "nodes[in].pressure=150000,200000,300000",
        "--output",
        "branches.o.mdot",
    ]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(
        header,
        [
            "branches[o].component.cd",
            "nodes[in].pressure",
            "status",
            "iterations",
            "residual",
            "seconds",
            "branches.o.mdot"
        ]
    );
    assert_eq!(rows.len(), 6);
    assert!(rows.iter().all(|r| r[2] == "converged"));
    // mdot = Cd·A·sqrt(2·rho·dP); out is 100 kPa.
    for r in &rows {
        let cd: f64 = r[0].parse().unwrap();
        let p_in: f64 = r[1].parse().unwrap();
        let expected = cd * 1e-4 * (2.0 * 1000.0 * (p_in - 1e5)).sqrt();
        let got: f64 = r[6].parse().unwrap();
        assert!(
            ((got - expected) / expected).abs() < 1e-6,
            "{r:?}: {got} vs {expected}"
        );
    }
    // First parameter varies slowest.
    let firsts: Vec<&str> = rows.iter().map(|r| r[0].as_str()).collect();
    assert_eq!(firsts, ["0.5", "0.5", "0.5", "0.6", "0.6", "0.6"]);
}

#[test]
fn sweep_zip_and_ranges_are_thread_count_independent() {
    let base = [
        "example:sanity-orifice-hand-calc",
        "--param",
        "branches[o].component.cd=lin:0.5:0.8:4",
        "--param",
        "nodes[in].pressure=log:1.5e5:4e5:4",
        "--zip",
        "--output",
        "branches.o.mdot",
    ];
    let mut one = base.to_vec();
    one.extend(["--threads", "1"]);
    let mut many = base.to_vec();
    many.extend(["--threads", "4"]);
    let (a, rows_a, _) = sweep_rows(&one);
    let (b, rows_b, _) = sweep_rows(&many);
    assert_eq!((a.code, b.code), (0, 0), "{} {}", a.stderr, b.stderr);
    assert_eq!(rows_a.len(), 4);
    // Everything but the timing column is identical.
    let strip = |rows: &[Vec<String>]| -> Vec<Vec<String>> {
        rows.iter()
            .map(|r| {
                r.iter()
                    .enumerate()
                    .filter(|(i, _)| *i != 5)
                    .map(|(_, v)| v.clone())
                    .collect()
            })
            .collect()
    };
    assert_eq!(strip(&rows_a), strip(&rows_b));
}

#[test]
fn sweep_spec_file_and_json_output() {
    let tmp = TempDir::new().unwrap();
    let spec = tmp.path().join("spec.json");
    std::fs::write(
        &spec,
        r#"{
            "parameters": [{"path": "branches[o].component.cd", "values": [0.5, 0.7]}],
            "outputs": ["nodes.in.pressure", "branches.o.mdot"]
        }"#,
    )
    .unwrap();
    let out = run(&[
        "sweep",
        "example:sanity-orifice-hand-calc",
        "--spec",
        spec.to_str().unwrap(),
        "--json",
        "--keep-results",
        "-q",
    ]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let v: Value = serde_json::from_str(&out.stdout).unwrap();
    assert_eq!(v["cases"], 2);
    assert_eq!(v["converged"], 2);
    let rows = v["rows"].as_array().unwrap();
    assert_eq!(f(&rows[0]["outputs"]["nodes.in.pressure"]), 200_000.0);
    assert!(f(&rows[1]["outputs"]["branches.o.mdot"]) > f(&rows[0]["outputs"]["branches.o.mdot"]));
    assert_eq!(rows[0]["result"]["converged"], true);
}

#[test]
fn sweep_reduces_transient_histories() {
    let (out, rows, header) = sweep_rows(&[
        "example:tank-blowdown",
        "--set",
        "settings.endTime=0.5",
        "--param",
        "branches[orifice].component.cd=0.6,0.8",
        "--output",
        "nodes.tank.pressure:min",
        "--output",
        "nodes.tank.pressure:max",
        "--output",
        "nodes.tank.pressure",
    ]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let col = |name: &str| header.iter().position(|h| h == name).unwrap();
    for r in &rows {
        let min: f64 = r[col("nodes.tank.pressure:min")].parse().unwrap();
        let max: f64 = r[col("nodes.tank.pressure:max")].parse().unwrap();
        let fin: f64 = r[col("nodes.tank.pressure")].parse().unwrap();
        assert!((max - 500_000.0).abs() < 1e-6);
        assert!(min == fin && min < max, "monotone fall: min = final");
    }
    // A larger discharge coefficient empties the tank faster.
    let fin = |i: usize| rows[i][col("nodes.tank.pressure")].parse::<f64>().unwrap();
    assert!(fin(1) < fin(0));
}

#[test]
fn sweep_reports_bad_cases_without_stopping_the_rest() {
    // A negative orifice area fails validation for that case only.
    let (out, rows, _) = sweep_rows(&[
        "example:sanity-orifice-hand-calc",
        "--param",
        "branches[o].component.area=0.0001,-1,0.0002",
        "--output",
        "branches.o.mdot",
    ]);
    assert_eq!(out.code, 2, "{}", out.stderr);
    let status: Vec<&str> = rows.iter().map(|r| r[1].as_str()).collect();
    assert_eq!(status, ["converged", "invalid", "converged"]);
    assert_eq!(rows[1][5], "nan");
}

#[test]
fn sweep_input_errors_exit_2() {
    for args in [
        vec!["example:tank-blowdown"], // no parameters
        vec!["example:tank-blowdown", "--param", "nonsense"],
        vec![
            "example:tank-blowdown",
            "--param",
            "a=1,2",
            "--param",
            "b=1,2,3",
            "--zip",
        ],
        vec!["example:tank-blowdown", "--param", "a=lin:1:2"],
        vec!["example:tank-blowdown", "--param", "a=1", "--output", "bad"],
        vec!["example:tank-blowdown", "--spec", "/no/such/spec.json"],
    ] {
        let mut a = vec!["sweep", "-q"];
        a.extend(&args);
        assert_eq!(run(&a).code, 2, "{args:?}");
    }
}

// ── serve ──────────────────────────────────────────────────────────────────

/// The port a `serve --port 0` child bound, read from its first stdout line
/// (`[serve] OpenFLUME app:  http://HOST:PORT/`); `None` if it exits first.
/// A reader thread drains the rest of stdout so the child never blocks on a
/// full pipe.
fn bound_port(child: &mut std::process::Child) -> Option<u16> {
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut tx = Some(tx);
        for line in std::io::BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if let Some(url) = line.strip_prefix("[serve] OpenFLUME app:") {
                let port = url.trim().trim_end_matches('/').rsplit(':').next();
                if let (Some(tx), Some(port)) = (tx.take(), port) {
                    let _ = tx.send(port.parse::<u16>().ok());
                }
            }
        }
    });
    rx.recv_timeout(Duration::from_secs(60)).ok().flatten()
}

fn http_get(port: u16, path: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out
}

#[test]
fn serve_starts_serves_and_stops() {
    let tmp = TempDir::new().unwrap();
    let dist = tmp.path().join("dist");
    std::fs::create_dir_all(&dist).unwrap();
    std::fs::write(dist.join("index.html"), "<title>hello</title>").unwrap();
    let lib = tmp.path().join("lib");
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::write(lib.join("p.component.rhai"), "// p\n").unwrap();
    let bin = assert_cmd::cargo::cargo_bin!("openflume");
    let mut child = StdCommand::new(bin)
        .args(["serve", "--port", "0", "--dir"])
        .arg(&dist)
        .arg("--library")
        .arg(&lib)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The listener is bound before the address line is printed.
    let port = bound_port(&mut child);
    let up = port.is_some();
    let port = port.unwrap_or(0);
    let page = http_get(port, "/");
    let list = http_get(port, "/api/library");
    child.kill().unwrap();
    let _ = child.wait();
    assert!(up, "server did not start");
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(page.contains("<title>hello</title>"));
    assert!(list.contains("p.component.rhai"), "{list}");
}

/// Spawn `openflume serve --port 0`; the flag is false if it never listened.
fn spawn_serve(dir: &std::path::Path, envs: &[(&str, &str)]) -> (std::process::Child, u16, bool) {
    let bin = assert_cmd::cargo::cargo_bin!("openflume");
    let mut cmd = StdCommand::new(bin);
    cmd.args(["serve", "--port", "0"])
        .current_dir(dir)
        .env_remove("OPENFLUME_HOST")
        .env_remove("DIST_DIR")
        .env_remove("LIBRARY_DIR")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().unwrap();
    let port = bound_port(&mut child);
    (child, port.unwrap_or(0), port.is_some())
}

#[test]
fn serve_ignores_the_generic_host_variable() {
    let tmp = TempDir::new().unwrap();
    // Containers export HOST as a machine name; binding to it would fail
    // or expose the server.
    let (mut child, _, up) = spawn_serve(tmp.path(), &[("HOST", "no-such-host.invalid")]);
    let _ = child.kill();
    let _ = child.wait();
    assert!(up, "serve must bind 127.0.0.1 regardless of HOST");
}

#[test]
fn serve_reads_openflume_host() {
    let tmp = TempDir::new().unwrap();
    let (mut child, _, up) = spawn_serve(tmp.path(), &[("OPENFLUME_HOST", "no-such-host.invalid")]);
    let status = child.wait().unwrap();
    assert!(!up);
    assert_eq!(status.code(), Some(2));
    let mut err = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    assert!(
        err.contains("cannot listen on no-such-host.invalid"),
        "{err}"
    );
}

#[test]
fn serve_finds_the_trunk_build_from_the_repository_root() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    std::fs::create_dir_all(root.join("crates/app/dist")).unwrap();
    std::fs::write(root.join("crates/app/Cargo.toml"), "").unwrap();
    std::fs::write(
        root.join("crates/app/dist/index.html"),
        "<title>trunk</title>",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("library/components")).unwrap();
    std::fs::write(root.join("library/components/q.component.rhai"), "// q\n").unwrap();
    std::fs::create_dir_all(root.join("docs")).unwrap();
    // From the root and from a subdirectory of the checkout.
    for cwd in [root.to_path_buf(), root.join("docs")] {
        let (mut child, port, up) = spawn_serve(&cwd, &[]);
        let page = up.then(|| http_get(port, "/"));
        let list = up.then(|| http_get(port, "/api/library"));
        let _ = child.kill();
        let _ = child.wait();
        assert!(up, "server did not start in {}", cwd.display());
        assert!(page.unwrap().contains("<title>trunk</title>"));
        assert!(list.unwrap().contains("q.component.rhai"));
    }
}

#[test]
fn serve_without_a_build_warns_with_an_existing_doc() {
    let tmp = TempDir::new().unwrap();
    let (mut child, _, up) = spawn_serve(tmp.path(), &[]);
    let _ = child.kill();
    let _ = child.wait();
    assert!(up);
    let mut err = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    assert!(err.contains("trunk build --release"), "{err}");
    assert!(err.contains("crates/app/README.md"), "{err}");
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(repo.join("crates/app/README.md").is_file());
}

#[test]
fn serve_rejects_invalid_ports() {
    for port in ["abc", "-1", "70000"] {
        let out = run(&["serve", "--port", port]);
        assert_eq!(out.code, 2, "port {port}");
    }
    let out = openflume()
        .arg("serve")
        .env("PORT", "abc")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn serve_help_documents_the_trust_flags() {
    let out = run(&["serve", "--help"]);
    assert_eq!(out.code, 0);
    for needle in [
        "--host",
        "--port",
        "--dir",
        "--library",
        "--allow-remote-writes",
    ] {
        assert!(out.stdout.contains(needle), "{needle}");
    }
}

#[cfg(unix)]
#[test]
fn ctrl_c_cancels_a_running_solve_and_writes_the_partial_result() {
    let tmp = TempDir::new().unwrap();
    let out_path = tmp.path().join("partial.json");
    let bin = assert_cmd::cargo::cargo_bin!("openflume");
    let mut child = StdCommand::new(bin)
        .args([
            "solve",
            "example:lox-rp-1-thruster-transient-startup",
            "--json",
            "-o",
        ])
        .arg(&out_path)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The "solving" line is printed once the Ctrl-C handler is installed.
    // Give the solve a moment to get going (the full run takes seconds), then ^C.
    let mut stderr = std::io::BufReader::new(child.stderr.take().unwrap());
    let mut first = String::new();
    std::io::BufRead::read_line(&mut stderr, &mut first).unwrap();
    assert!(first.starts_with("solving "), "{first}");
    std::thread::sleep(Duration::from_millis(500));
    let status = StdCommand::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(status.success());
    let started = std::time::Instant::now();
    let mut rest = String::new();
    stderr.read_to_string(&mut rest).unwrap();
    let status = child.wait().unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the solve stopped promptly"
    );
    assert_eq!(status.code(), Some(130));
    assert!(rest.contains("interrupted"), "{rest}");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&out_path).unwrap()).unwrap();
    assert_eq!(v["aborted"], true);
    assert_eq!(v["converged"], false);
}

// ── property backend ───────────────────────────────────────────────────────

/// `solve --backend` overrides every real fluid's backend; `--diagnostics`
/// adds the solver diagnostics, whose `tabular` block counts the table hits
/// and HEOS fallbacks (absent on HEOS); the stderr summary names the backend.
#[test]
fn solve_backend_override_and_diagnostics() {
    let base = [
        "example:extension-cryo-tank-vent-control-transient",
        "--set",
        "settings.endTime=2",
        "--diagnostics",
    ];
    let mut args = base.to_vec();
    let tab = solve_json(&args);
    let t = &tab["diagnostics"]["tabular"];
    assert!(f(&t["tableHits"]) > 0.0, "{t}");
    args.extend(["--backend", "heos"]);
    let heos = solve_json(&args);
    assert!(
        heos["diagnostics"].get("tabular").is_none(),
        "{}",
        heos["diagnostics"]
    );
    // Same physics to the tables' interpolation error (tabular_vs_heos.rs).
    let p = |r: &Value| f(&r["nodes"]["tank"]["pressure"][1]);
    let (a, b) = (p(&tab), p(&heos));
    assert!((a - b).abs() <= 1e-5 * b, "{a} vs {b}");

    let out = run(&["solve", base[0], "--set", "settings.endTime=2"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(
        out.stderr.contains("property backend: ") && out.stderr.contains("tabular (default)"),
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("tabular backend: "), "{}", out.stderr);
    let out = run(&[
        "solve",
        base[0],
        "--set",
        "settings.endTime=2",
        "--backend",
        "heos",
    ]);
    assert!(out.stderr.contains(": heos"), "{}", out.stderr);
    assert!(!out.stderr.contains("tabular backend: "), "{}", out.stderr);
    // Only real-fluid backends are offered (INCOMP is chosen by the model kind).
    let out = run(&["solve", base[0], "--backend", "incomp"]);
    assert_eq!(out.code, 2, "{}", out.stderr);
}

#[test]
fn fluids_props_reports_and_selects_the_backend() {
    let out = run(&[
        "fluids", "props", "N2", "-P", "1e5", "-T", "300", "--prop", "density", "--json",
    ]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let v: Value = serde_json::from_str(&out.stdout).unwrap();
    assert_eq!(v["backend"], "tabular");
    let out = run(&[
        "fluids",
        "props",
        "N2",
        "-P",
        "1e5",
        "-T",
        "300",
        "--prop",
        "density",
        "--json",
        "--backend",
        "heos",
    ]);
    let w: Value = serde_json::from_str(&out.stdout).unwrap();
    assert_eq!(w["backend"], "heos");
    let (a, b) = (f(&v["density"]), f(&w["density"]));
    assert!((a - b).abs() <= 1e-7 * b, "{a} vs {b}");
}

#[test]
fn the_summary_lists_tanks_and_the_csv_their_histories() {
    let out = run(&[
        "solve",
        "example:n2o-self-pressurizing-feed-two-zone-tank",
        "-q",
    ]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let row = out
        .stdout
        .lines()
        .find(|l| l.starts_with("runTank"))
        .expect("a tank row");
    assert!(row.ends_with("lower (liquid depleted)"), "{row}");
    let csv = run(&[
        "solve",
        "example:n2o-self-pressurizing-feed-two-zone-tank",
        "--csv",
        "-q",
    ]);
    let header = csv.stdout.lines().next().unwrap();
    assert!(header.contains("tank.runTank.fillFraction"));
    assert!(header.contains("tank.runTank.liquidDepleted"));
}
