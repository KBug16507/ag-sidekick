//! `sidekick-core`: Zero-idle-token local context capsule & side-channel explainer for Antigravity.

pub mod capsule;
pub mod capture;
pub mod config;
pub mod explain;
pub mod i18n;
pub mod platform;
pub mod prompts;
pub mod redact;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
