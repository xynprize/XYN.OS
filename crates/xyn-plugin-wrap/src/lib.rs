//! CLAP export shared by the Xyn instrument plug-ins.
#![deny(unsafe_code)]

#[allow(unsafe_code)]
mod ffi;
mod state;

// Allow Criterion to load the same factory without opening a shared library.
#[cfg(feature = "bench-support")]
#[doc(hidden)]
pub use ffi::BundleEntry;
