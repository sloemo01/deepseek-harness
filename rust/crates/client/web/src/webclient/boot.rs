//! WASM boot entry.

use leptos::prelude::mount_to_body;
use wasm_bindgen::prelude::wasm_bindgen;

use super::app::BrowserApp;

/// Install the panic hook and mount the Rust/Leptos browser product.
#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    mount_to_body(|| BrowserApp());
}
