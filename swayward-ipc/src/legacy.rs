//! Types inherited from niri's line-delimited JSON protocol.
//!
//! The compositor does not serve this protocol: it opens no socket for it and sets no environment
//! variable naming one. It still uses some of these types internally, such as [`Output`] and
//! [`Event`]. For IPC, use [`crate::sway_socket::SwaySocket`] with `$SWAYSOCK`.
//!
//! ## Backwards compatibility
//!
//! These types are not stable under Rust semantic versioning. New struct fields and enum
//! variants can appear in patch releases. The crate is not published to
//! crates.io. Depend on a release tag, which also keeps breaking changes out:
//!
//! ```toml
//! [dependencies]
//! swayward-ipc = { git = "https://github.com/swayward-wm/swayward", tag = "swayward-v26.12.0" }
//! ```
//!
//! ## Features
//!
//! This crate defines the following features:
//! - `json-schema`: derives the [schemars](https://lib.rs/crates/schemars) `JsonSchema` trait for
//!   the types.
//! - `clap`: derives clap command-line parsing traits for selected types.
#![warn(missing_docs)]

use std::collections::HashMap;
use std::str::FromStr;
use std::time::Duration;

use serde::{Deserialize, Serialize};

mod action;
mod event;
mod output;
mod parse;
mod request;
mod types;

pub use action::*;
pub use event::*;
pub use output::*;
pub use request::*;
pub use types::*;

#[cfg(test)]
mod tests;
