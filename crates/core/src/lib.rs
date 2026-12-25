//! Everything the five apps share: address parsing, stored data, motion and design values.
pub mod address;
pub mod agent;
pub mod extension;
pub mod ffi;
pub mod pattern;
pub mod spring;
pub mod migrate;
pub mod remote;
pub mod shield;
pub mod store;
pub mod theme;
pub mod tokens;

pub use extension::{Extension, Extensions};
pub use address::{SearchEngine, display_host, resolve};
pub use spring::Spring;
pub use store::{Entry, Bright, Look, SavedDownload, SavedTab, Settings, Store};
pub use tokens::Tokens;
