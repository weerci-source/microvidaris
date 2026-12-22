//! Microvidaris — first-stage Linux camera diagnostics.
#![forbid(unsafe_code)]

#[cfg(not(target_os = "linux"))]
compile_error!("Microvidaris 0.1 supports Linux only.");

pub mod backend;
pub mod capabilities;
pub mod cli;
pub mod error;
pub mod keys;
pub mod locale;

pub use error::{Error, Result};
