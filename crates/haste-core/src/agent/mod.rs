//! Haste's own small agent: model access, direct control (CDP + Compi),
//! Cua Driver fallback, the safety gate, and the background run loop.

pub mod browser;
pub mod cdp;
pub mod cua;
pub mod direct;
pub mod extension;
pub mod gate;
pub(crate) mod launch;
pub mod mcp;
pub mod model;
pub mod prompt;
pub mod run;
pub mod tools;
