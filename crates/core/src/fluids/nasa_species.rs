//! GENERATED FILE: do not edit by hand.
//! Regenerate with: `python3 tools/build-nasa-species.py <cea>/data/thermo.inp`
//!
//! NASA Glenn coefficients (McBride, Zehe & Gordon, NASA/TP-2002-211556,
//! 2002) from the CEA thermodynamic library `data/thermo.inp`
//! (<https://github.com/nasa/cea>, Apache-2.0):
//! `cp/R = a1/T^2 + a2/T + a3 + a4 T + a5 T^2 + a6 T^3 + a7 T^4` with the
//! integration constants b1 (H/R) and b2 (S/R), on 200-1000 K and
//! 1000-6000 K.

// Coefficients are data, not mathematical constants.
#![allow(clippy::approx_constant, clippy::excessive_precision)]

use super::thermally_perfect::{NasaInterval, NasaSpecies};

/// N2: `Ref-Elm. Gurvich,1978 pt1 p280 pt2 p207.`
pub const N2: NasaSpecies = NasaSpecies {
    name: "N2",
    molar_mass: 28.0134e-3,
    intervals: [
        NasaInterval {
            t_min: 200.0,
            t_max: 1000.0,
            a: [22103.71497, -381.846182, 6.08273836, -0.00853091441, 1.384646189e-05, -9.62579362e-09, 2.519705809e-12],
            b: [710.846086, -10.76003744],
        },
        NasaInterval {
            t_min: 1000.0,
            t_max: 6000.0,
            a: [587712.406, -2239.249073, 6.06694922, -0.00061396855, 1.491806679e-07, -1.923105485e-11, 1.061954386e-15],
            b: [12832.10415, -15.86640027],
        },
    ],
};

/// O2: `Ref-Elm. Gurvich,1989 pt1 p94 pt2 p9.`
pub const O2: NasaSpecies = NasaSpecies {
    name: "O2",
    molar_mass: 31.9988e-3,
    intervals: [
        NasaInterval {
            t_min: 200.0,
            t_max: 1000.0,
            a: [-34255.6342, 484.700097, 1.119010961, 0.00429388924, -6.83630052e-07, -2.0233727e-09, 1.039040018e-12],
            b: [-3391.45487, 18.4969947],
        },
        NasaInterval {
            t_min: 1000.0,
            t_max: 6000.0,
            a: [-1037939.022, 2344.830282, 1.819732036, 0.001267847582, -2.188067988e-07, 2.053719572e-11, -8.19346705e-16],
            b: [-16890.10929, 17.38716506],
        },
    ],
};

/// Ar: `Ref-Elm. Moore,1971. Gordon,1999.`
pub const AR: NasaSpecies = NasaSpecies {
    name: "Ar",
    molar_mass: 39.948e-3,
    intervals: [
        NasaInterval {
            t_min: 200.0,
            t_max: 1000.0,
            a: [0.0, 0.0, 2.5, 0.0, 0.0, 0.0, 0.0],
            b: [-745.375, 4.37967491],
        },
        NasaInterval {
            t_min: 1000.0,
            t_max: 6000.0,
            a: [20.10538475, -0.0599266107, 2.500069401, -3.99214116e-08, 1.20527214e-11, -1.819015576e-15, 1.078576636e-19],
            b: [-744.993961, 4.37918011],
        },
    ],
};

/// CO2: `Gurvich,1991 pt1 p27 pt2 p24.`
pub const CO2: NasaSpecies = NasaSpecies {
    name: "CO2",
    molar_mass: 44.0095e-3,
    intervals: [
        NasaInterval {
            t_min: 200.0,
            t_max: 1000.0,
            a: [49436.5054, -626.411601, 5.30172524, 0.002503813816, -2.127308728e-07, -7.68998878e-10, 2.849677801e-13],
            b: [-45281.9846, -7.04827944],
        },
        NasaInterval {
            t_min: 1000.0,
            t_max: 6000.0,
            a: [117696.2419, -1788.791477, 8.29152319, -9.22315678e-05, 4.86367688e-09, -1.891053312e-12, 6.33003659e-16],
            b: [-39083.5059, -26.52669281],
        },
    ],
};

/// H2O: `Hf:Cox,1989. Woolley,1987. TRC(10/88) tuv25.`
pub const H2O: NasaSpecies = NasaSpecies {
    name: "H2O",
    molar_mass: 18.01528e-3,
    intervals: [
        NasaInterval {
            t_min: 200.0,
            t_max: 1000.0,
            a: [-39479.6083, 575.573102, 0.931782653, 0.00722271286, -7.34255737e-06, 4.95504349e-09, -1.336933246e-12],
            b: [-33039.7431, 17.24205775],
        },
        NasaInterval {
            t_min: 1000.0,
            t_max: 6000.0,
            a: [1034972.096, -2412.698562, 4.64611078, 0.002291998307, -6.83683048e-07, 9.42646893e-11, -4.82238053e-15],
            b: [-13842.86509, -7.97814851],
        },
    ],
};

/// CO: `Gurvich,1979 pt1 p25 pt2 p29.`
pub const CO: NasaSpecies = NasaSpecies {
    name: "CO",
    molar_mass: 28.0101e-3,
    intervals: [
        NasaInterval {
            t_min: 200.0,
            t_max: 1000.0,
            a: [14890.45326, -292.2285939, 5.72452717, -0.00817623503, 1.456903469e-05, -1.087746302e-08, 3.027941827e-12],
            b: [-13031.31878, -7.85924135],
        },
        NasaInterval {
            t_min: 1000.0,
            t_max: 6000.0,
            a: [461919.725, -1944.704863, 5.91671418, -0.000566428283, 1.39881454e-07, -1.787680361e-11, 9.62093557e-16],
            b: [-2466.261084, -13.87413108],
        },
    ],
};

/// H2: `Ref-Elm. Gurvich,1978 pt1 p103 pt2 p31.`
pub const H2: NasaSpecies = NasaSpecies {
    name: "H2",
    molar_mass: 2.01588e-3,
    intervals: [
        NasaInterval {
            t_min: 200.0,
            t_max: 1000.0,
            a: [40783.2321, -800.918604, 8.21470201, -0.01269714457, 1.753605076e-05, -1.20286027e-08, 3.36809349e-12],
            b: [2682.484665, -30.43788844],
        },
        NasaInterval {
            t_min: 1000.0,
            t_max: 6000.0,
            a: [560812.801, -837.150474, 2.975364532, 0.001252249124, -3.74071619e-07, 5.9366252e-11, -3.6069941e-15],
            b: [5339.82441, -2.202774769],
        },
    ],
};

/// H: `D0(H2):Herzberg,1970. Moore,1972. Gordon,1999.`
pub const H: NasaSpecies = NasaSpecies {
    name: "H",
    molar_mass: 1.00794e-3,
    intervals: [
        NasaInterval {
            t_min: 200.0,
            t_max: 1000.0,
            a: [0.0, 0.0, 2.5, 0.0, 0.0, 0.0, 0.0],
            b: [25473.70801, -0.446682853],
        },
        NasaInterval {
            t_min: 1000.0,
            t_max: 6000.0,
            a: [60.7877425, -0.1819354417, 2.500211817, -1.226512864e-07, 3.73287633e-11, -5.68774456e-15, 3.410210197e-19],
            b: [25474.86398, -0.448191777],
        },
    ],
};

/// O: `D0(O2):Brix,1954. Moore,1976. Gordon,1999.`
pub const O: NasaSpecies = NasaSpecies {
    name: "O",
    molar_mass: 15.9994e-3,
    intervals: [
        NasaInterval {
            t_min: 200.0,
            t_max: 1000.0,
            a: [-7953.6113, 160.7177787, 1.966226438, 0.00101367031, -1.110415423e-06, 6.5175075e-10, -1.584779251e-13],
            b: [28403.62437, 8.40424182],
        },
        NasaInterval {
            t_min: 1000.0,
            t_max: 6000.0,
            a: [261902.0262, -729.872203, 3.31717727, -0.000428133436, 1.036104594e-07, -9.43830433e-12, 2.725038297e-16],
            b: [33924.2806, -0.667958535],
        },
    ],
};

/// OH: `D0(H-OH): Ruscic,2002. Gurvich,1978 pt1 p110 pt2 p37.`
pub const OH: NasaSpecies = NasaSpecies {
    name: "OH",
    molar_mass: 17.00734e-3,
    intervals: [
        NasaInterval {
            t_min: 200.0,
            t_max: 1000.0,
            a: [-1998.85899, 93.0013616, 3.050854229, 0.001529529288, -3.157890998e-06, 3.31544618e-09, -1.138762683e-12],
            b: [2991.214235, 4.67411079],
        },
        NasaInterval {
            t_min: 1000.0,
            t_max: 6000.0,
            a: [1017393.379, -2509.957276, 5.11654786, 0.000130529993, -8.28432226e-08, 2.006475941e-11, -1.556993656e-15],
            b: [20196.40206, -11.01282337],
        },
    ],
};
