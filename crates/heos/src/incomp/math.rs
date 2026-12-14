//! The transcendental functions of the incompressible backend, in one
//! place and backed by the `libm` crate so that results are identical on
//! every OS and target (std's `exp`/`ln`/`powf` call the platform libm,
//! whose last bit differs between macOS, glibc, MSVC and wasm32).

#[inline]
pub(crate) fn exp(x: f64) -> f64 {
    libm::exp(x)
}

#[inline]
pub(crate) fn ln(x: f64) -> f64 {
    libm::log(x)
}

#[inline]
pub(crate) fn powf(x: f64, y: f64) -> f64 {
    libm::pow(x, y)
}
