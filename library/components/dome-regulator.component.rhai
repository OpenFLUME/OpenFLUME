// Dome-loaded pressure regulator (user-component example)
//
// A dome-loaded regulator uses gas pressure in a dome chamber (rather than a
// spring) to set the outlet pressure.  The dome pressure P_dome acts as the
// setpoint: when downstream pressure P_to is below P_dome the valve opens,
// when it exceeds P_dome the valve closes.
//
// This component models the proportional opening behaviour as a pure
// pressure_drop law:
//
//   opening  = clamp((P_dome - P_to) / band, 0, 1)   [tanh-smoothed]
//   CdA_eff  = CdA_max * opening
//   dP       = mdot * |mdot| / (2 * rho * CdA_eff^2)
//
// Parameters
//   P_dome   - dome / setpoint pressure [Pa]           (default 200 000)
//   CdA_max  - fully-open effective flow coefficient x area [m^2]  (default 1e-4)
//   band     - proportional band [Pa]                   (default 50 000)
//              (valve modulates fully across this range below P_dome)
//   eps      - near-zero-flow smoothing [Pa]            (default 1 000)
//
// Notes
//   * This is a *proportional* model, not an exact setpoint holder.
//     For exact downstream pressure control use the built-in Regulator
//     component, which the solver handles via a residual constraint.
//   * The dome pressure can be varied per-instance to model different
//     setpoints, or swept to study regulator response curves.
//   * args.pTo is used as the sensed downstream pressure.  When pTo is
//     unavailable (`()`, e.g. certain solver modes), the valve defaults to
//     fully open so the network remains solvable.
//   * Pure function: no state, no clock, no random numbers.

const metadata = #{
    name: "dome-regulator",
    label: "Dome-loaded regulator",
    description: "Proportional-opening pressure regulator with dome-pressure setpoint. "
        + "Models valve opening as a function of downstream pressure error.",
    version: "1.0.0",
    params: [
        #{ name: "P_dome", label: "Dome pressure", unit: "Pa", "default": 200000.0, min: 0.0 },
        #{ name: "CdA_max", label: "Max CdA (fully open)", unit: "m^2", "default": 1.0e-4, min: 0.0 },
        #{ name: "band", label: "Proportional band", unit: "Pa", "default": 50000.0, min: 1.0 },
        #{ name: "eps", label: "Smoothing", unit: "Pa", "default": 1000.0, min: 1.0 },
    ],
};

fn pressure_drop(args) {
    let params = args.params;
    let mdot = args.mdot;

    // Valve opening fraction: 1 when P_to << P_dome, 0 when P_to >= P_dome.
    // tanh smoothing replaces the hard clamp for solver differentiability.
    // When pTo is unavailable the valve defaults to fully open.
    let opening = if type_of(args.pTo) == "f64" && args.pTo.is_finite() {
        0.5 * (1.0 + ((params.P_dome - args.pTo) / params.band).tanh())
    } else {
        1.0
    };

    // Effective CdA with floor to avoid singularity when closed.
    let cda = max(params.CdA_max * opening, 1.0e-12);

    // Sign-preserving quadratic pressure drop.  The linear eps term
    // dominates near mdot = 0, keeping the FD Jacobian finite there.
    (params.eps * mdot + mdot * abs(mdot)) / (2.0 * args.rho * cda * cda)
}
