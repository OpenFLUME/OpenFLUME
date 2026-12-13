//! Development aid: dump `probe_jacobians` at the initial state of a `.fn`
//! model (`probe_fn model.fn <dt|nan> out.json`), mirroring the TS probe.
use openflume_core::solver::{
    ProbeOptions, build_solver_context, create_initial_state, probe_jacobians,
};
use openflume_core::text::parse_text;
use openflume_core::transient::apply_boundary_conditions;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let cfg = parse_text(&std::fs::read_to_string(&a[1]).unwrap())
        .config
        .unwrap();
    let dt: f64 = a[2].parse().unwrap_or(f64::NAN);
    let ctx = build_solver_context(&cfg).unwrap();
    let mut state = create_initial_state(&ctx, &cfg).unwrap();
    apply_boundary_conditions(&ctx, &mut state, 0.0).unwrap();
    let prev = state.clone();
    let opts = if dt.is_nan() {
        ProbeOptions::default()
    } else {
        apply_boundary_conditions(&ctx, &mut state, dt).unwrap();
        ProbeOptions {
            dt: Some(dt),
            t: Some(dt),
            prev_state: Some(&prev),
        }
    };
    let p = probe_jacobians(&ctx, &state, opts, None).unwrap();
    let v = serde_json::json!({"x": p.x, "R0": p.r0, "hybrid": p.hybrid, "fd": p.fd});
    std::fs::write(&a[3], v.to_string()).unwrap();
}
