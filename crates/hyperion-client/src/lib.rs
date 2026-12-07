//! Typed clients for sending captured frames to Hyperion.
//!
//! [`FlatbufferClient`] is intended for continuous raw RGB video. With the
//! default `json-image` feature, `HyperionClient` also sends independent JPEG
//! images through the HTTP JSON API, which Hyperion limits to 25 updates per
//! second. The HTTP client works with both Hyperion.NG and `HyperHDR`. Disable
//! default features to build only the `FlatBuffers` transport.

mod flatbuffer;
#[cfg(feature = "json-image")]
mod json_image;

pub use flatbuffer::{
    DEFAULT_FLATBUFFER_PORT, Error as FlatbufferError, FlatbufferClient, FlatbufferConfig,
    MAX_FLATBUFFER_PRIORITY, MIN_FLATBUFFER_PRIORITY,
};
#[cfg(feature = "json-image")]
pub use json_image::{ClientConfig, Error, HyperionClient};

/// Default input priority used for captured frames.
pub const DEFAULT_PRIORITY: u16 = 150;
/// Lowest priority accepted by Hyperion for image inputs.
pub const MIN_PRIORITY: u16 = 1;
/// Highest priority accepted by Hyperion for image inputs.
pub const MAX_PRIORITY: u16 = 253;
