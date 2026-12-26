mod frame;
mod hdmi;
mod kms;
mod mediatek;
mod test_pattern;

pub use frame::Frame;
pub use kms::{DEFAULT_OUTPUT_HEIGHT as KMS_DEFAULT_OUTPUT_HEIGHT, KmsCapture, KmsCaptureOptions};
pub use mediatek::{DEFAULT_OUTPUT_HEIGHT as MEDIATEK_DEFAULT_OUTPUT_HEIGHT, MediatekCapture};
pub use test_pattern::TestPatternCapture;

/// A source of packed RGB8 frames.
pub trait CaptureSource {
    /// Captures the next available frame.
    fn capture(&mut self) -> Result<Frame, CaptureError>;
}

/// Capture backend errors.
#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("capture backend is unavailable: {0}")]
    Unavailable(String),
}
