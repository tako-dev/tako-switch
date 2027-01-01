//! Thin facade for the local unified Tako HTTP/SSE gateway (`agy_proxy`).
//!
//! Legacy catalog, pricing, model-option builders, Codex fusion merger, request handler,
//! daemon lifecycle, and legacy test suites live in `src-tauri/src/agy_proxy_parts/`.
//! All existing public and crate-internal symbols are re-exported here for 100% compatibility.

#[path = "agy_proxy_parts/byok_catalog.rs"]
mod byok_catalog;
#[path = "agy_proxy_parts/catalog_options.rs"]
mod catalog_options;
#[path = "agy_proxy_parts/codex_catalog.rs"]
mod codex_catalog;
#[path = "agy_proxy_parts/daemon.rs"]
mod daemon;
#[path = "agy_proxy_parts/pricing.rs"]
mod pricing;
#[path = "agy_proxy_parts/proxy_handler.rs"]
mod proxy_handler;

#[cfg(test)]
#[path = "agy_proxy_parts/legacy_tests.rs"]
mod legacy_tests;

pub use byok_catalog::*;
pub use catalog_options::*;
pub use codex_catalog::*;
pub use daemon::*;
pub use pricing::*;

pub(crate) use catalog_options::{
    is_non_chat_or_noise_model, last_agy_discovery_ms, persisted_main_pricing,
    prepare_agy_discovery, workbuddy_context_window, workbuddy_fallback_efforts,
    CLAUDE_MODEL_SETTINGS_KEY_CAP,
};
pub(crate) use codex_catalog::migrate_codex_fusion_model_in_doc;
#[allow(unused_imports)]
pub(crate) use pricing::credential_fingerprint;
