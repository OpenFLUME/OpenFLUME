// Example local component: generic K-factor resistance.
//
// Files are self-contained Rhai scripts: no imports, no exports. The script
// declares a `metadata` map and the function `pressure_drop(args)`
// (optionally `heat(args)`). Functions cannot see global variables, so a
// component cannot keep state between calls (the purity contract).
//
// Optional `args` fields (T, pFrom, pTo, area, fluid) are `()` when unknown.

const metadata = #{
    // This name is the componentLibrary key referenced by userComponent branches.
    name: "example-resistance",
    label: "Example Resistance (K-factor)",
    description: "Generic incompressible K-factor resistance.",
    version: "1.0.0",
    params: [
        #{ name: "K", label: "Loss coefficient K", unit: "1", "default": 2.0, min: 0.0 },
    ],
};

// Return pressure drop from the branch "from" node to its "to" node [Pa].
fn pressure_drop(args) {
    let area = if args.area == () { 1.0e-4 } else { args.area };
    let flow_area = max(area, 1.0e-12);
    args.params.K * args.mdot * abs(args.mdot) / (2.0 * args.rho * flow_area * flow_area)
}
