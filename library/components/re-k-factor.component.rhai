// Reynolds-dependent K-factor resistance (user-component example)
//
// A resistance whose loss coefficient K varies with the Reynolds number,
// computed from the flow conditions.  This is the user-code equivalent of
// the built-in customResistance with a kTable, but shows how to perform
// table interpolation in a script.
//
// Physics
//   Re = rho * |v| * D / mu,   v = mdot / (rho * area)
//   K  = piecewise-linear interpolation from the embedded K(Re) table
//   dP = K * mdot * |mdot| / (2 * rho * area^2)
//
// Parameters
//   diameter - hydraulic diameter for Re calculation [m]  (default 0.02)
//   area     - flow area [m^2]                            (default 3.14e-4)
//
// The K(Re) table below is a generic turbulent-transition curve:
//   Re < 2300  : K ~ 50 (laminar, large losses)
//   Re ~ 4000  : K ~ 5  (transition)
//   Re > 10000 : K ~ 1.2 (turbulent, lower losses)
//
// Pure function: no state, no clock, no random numbers.

const metadata = #{
    name: "re-k-factor",
    label: "Re-dependent K-factor",
    description: "Resistance with Reynolds-dependent loss coefficient. "
        + "Demonstrates table interpolation in user code.",
    version: "1.0.0",
    params: [
        #{ name: "diameter", label: "Hydraulic diameter", unit: "m", "default": 0.02, min: 1.0e-6 },
        #{ name: "area", label: "Flow area", unit: "m^2", "default": 3.14e-4, min: 1.0e-12 },
    ],
};

fn pressure_drop(args) {
    let mdot = args.mdot;
    let rho = args.rho;
    let a = max(if args.area == () { args.params.area } else { args.area }, 1.0e-12);
    let d = max(args.params.diameter, 1.0e-12);

    // Velocity and Reynolds number.
    let v = mdot / (rho * a);
    let re = (rho * abs(v) * d) / max(args.mu, 1.0e-30);

    // K(Re) table - [Re, K] pairs, monotonically increasing in Re.
    let table = [
        [0.0, 50.0],
        [100.0, 50.0],
        [1000.0, 5.0],
        [4000.0, 3.0],
        [10000.0, 1.5],
        [100000.0, 1.2],
        [1.0e6, 1.0],
    ];
    let last = table.len() - 1;

    // Piecewise-linear interpolation with clamping.
    let k = 0.0;
    if re <= table[0][0] {
        k = table[0][1];
    } else if re >= table[last][0] {
        k = table[last][1];
    } else {
        k = table[0][1]; // fallback
        for i in 1..table.len() {
            if re <= table[i][0] {
                let re0 = table[i - 1][0];
                let k0 = table[i - 1][1];
                let re1 = table[i][0];
                let k1 = table[i][1];
                let t = (re - re0) / (re1 - re0);
                k = k0 + t * (k1 - k0);
                break;
            }
        }
    }

    // Sign-preserving quadratic pressure drop.
    (k * mdot * abs(mdot)) / (2.0 * rho * a * a)
}
