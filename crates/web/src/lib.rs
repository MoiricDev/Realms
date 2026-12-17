#[cfg(feature = "ssr")]
mod art;
#[cfg(feature = "ssr")]
mod atlas_page;
pub mod islands;

#[cfg(feature = "hydrate")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
    leptos::mount::hydrate_islands();
}

#[cfg(feature = "ssr")]
mod server;
#[cfg(feature = "ssr")]
mod transfer;
#[cfg(feature = "ssr")]
pub use server::{public_readonly_router, router};
