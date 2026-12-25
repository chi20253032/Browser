//! Everything the five apps share: address parsing, stored data, motion and design values.
pub mod address;
pub mod ffi;
pub mod spring;
pub mod store;
pub mod tokens;

pub use address::{SearchEngine, display_host, resolve};
pub use spring::Spring;
pub use store::{Entry, SavedTab, Settings, Store};
pub use tokens::Tokens;
