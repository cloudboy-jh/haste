//! Haste core: standalone Parakeet voice engine, window context, global
//! hotkeys, OS keychain auth (ChatGPT Responses API + OpenRouter PKCE),
//! CDP/Compi/Cua background loop, safety gate, and persisted history.

pub mod agent;
pub mod auth;
pub mod clipboard;
pub mod compi;
pub mod context;
pub mod error;
pub mod hotkey;
pub mod overlay;
pub mod session;
pub mod storage;
pub mod voice;
pub mod which;
