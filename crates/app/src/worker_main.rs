//! The web build's solver worker (`trunk` builds this bin with
//! `data-type="worker"`).  Native builds have no worker: solves run on a
//! thread (`platform::solve_native`), so this binary is empty there.

#[cfg(not(target_arch = "wasm32"))]
fn main() {}

#[cfg(target_arch = "wasm32")]
fn main() {
    openflume_app::platform::solve_web::run_worker();
}
