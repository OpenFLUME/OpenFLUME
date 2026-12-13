// Heated resistance (user-component example)
//
// A K-factor hydraulic resistance with an additional heat(args) function
// that models convective heat transfer from a constant-temperature wall
// to the fluid stream using the epsilon-NTU method.
//
// This is the user-code equivalent of the built-in HeatedPipe's thermal
// model, paired with a simple resistance hydraulic model.
//
// Hydraulics
//   dP = K * mdot * |mdot| / (2 * rho * area^2)
//
// Heat (epsilon-NTU)
//   Q = (1 - exp(-UA / (mdot * cp))) * mdot * cp * (T_wall - T_up)
//   Q > 0 heats the fluid (wall hotter than stream); Q < 0 cools it.
//   As mdot -> 0, Q -> 0 gracefully.
//
// Parameters
//   K        - loss coefficient                         (default 2)
//   area     - flow area [m^2]                           (default 1e-4)
//   ua       - overall heat transfer coeff x area [W/K]  (default 10)
//   wallTemp - wall temperature [K]                      (default 350)
//
// The heat(args) function receives:
//   mdot, Tup (upstream temperature, K), cp (specific heat, J/(kg K)),
//   params, and - when known, else () - P, h, area, fluid
//
// Pure function: no state, no clock, no random numbers.

const metadata = #{
    name: "heated-resistance",
    label: "Heated resistance",
    description: "K-factor resistance with epsilon-NTU wall heat transfer. "
        + "Demonstrates the heat(args) function for thermal coupling.",
    version: "1.0.0",
    params: [
        #{ name: "K", label: "Loss coefficient", unit: "1", "default": 2.0, min: 0.0 },
        #{ name: "area", label: "Flow area", unit: "m^2", "default": 1.0e-4, min: 1.0e-12 },
        #{ name: "ua", label: "UA (heat transfer)", unit: "W/K", "default": 10.0, min: 0.0 },
        #{ name: "wallTemp", label: "Wall temperature", unit: "K", "default": 350.0, min: 0.0 },
    ],
};

fn pressure_drop(args) {
    let area = if args.area == () { args.params.area } else { args.area };
    let a = max(area, 1.0e-12);
    args.params.K * args.mdot * abs(args.mdot) / (2.0 * args.rho * a * a)
}

fn heat(args) {
    let mcp = max(abs(args.mdot) * args.cp, 1.0e-9);
    let effectiveness = 1.0 - exp(-args.params.ua / mcp);
    effectiveness * mcp * (args.params.wallTemp - args.Tup)
}
