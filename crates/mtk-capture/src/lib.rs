//! Client for MediaTek's TV capture HAL, `vendor.mediatek.hardware.capture.ICapture`.
//!
//! On MediaTek TV SoCs (tested on a TCL 55C7L, MT5896, Android TV 14) video planes
//! are composited by the display hardware after `SurfaceFlinger`, so Android screen
//! capture returns black for HDMI and app video. The capture HAL drives the SoC's
//! DIP engine, which crops and downscales a point of the display pipeline into a
//! DMA-BUF supplied by the client. It is reachable from the `shell` SELinux domain,
//! so no root is needed.
//!
//! This crate contains the workspace's second reviewed unsafe boundary: binder
//! NDK FFI, DMA-BUF allocation, and memory mapping, all inside the
//! Android-only `android` module. The public API is safe. Everything outside
//! that module, including pixel conversion, is portable and unit-tested on
//! the host. See `docs/mediatek-tv/` for the reverse-engineered protocol.

#[cfg(target_os = "android")]
mod android;
pub mod convert;

use std::fmt;

pub use convert::SourceEncoding;

/// Default output width: enough for ambient lighting, cheap to read back.
pub const DEFAULT_WIDTH: u32 = 160;
/// Default output height.
pub const DEFAULT_HEIGHT: u32 = 90;
/// Default source size: the panel resolution of 4K MediaTek TVs.
pub const DEFAULT_SOURCE_SIZE: (u32, u32) = (3840, 2160);
/// Output widths must be a multiple of this so the DIP's row pitch equals
/// `width * 4` (verified for 64..=1920 in multiples of 16).
pub const WIDTH_ALIGNMENT: u32 = 16;
/// Largest output that was benchmarked.
pub const MAX_OUTPUT_SIZE: (u32, u32) = (1920, 1080);

/// Where in the display pipeline frames are taken.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CapturePoint {
    /// Prefer [`CapturePoint::Source`]. When the source point has no frames
    /// (a TV menu or app is in front of the input), fall back to
    /// [`CapturePoint::Output`] and retry the source every 10 seconds.
    #[default]
    Auto,
    /// The TV's final picture after its processing (HAL capture point 10,
    /// BGRA8888), including on-screen overlays, at the panel refresh (60 fps on
    /// the reference TV). With HDR or Dolby Vision input this is panel drive
    /// data (backlight boosted, LCD values lowered), so it captures dim.
    Output,
    /// The incoming signal before TV processing (HAL capture point 0, 10-bit
    /// `YCbCr` or RGB in an ARGB2101010 container, as the HDMI source sent
    /// it). The PQ HAL's HDR type and capture point info select the decode:
    /// SDR as BT.709, HDR10 and Dolby Vision as PQ / BT.2020 tone-mapped to
    /// SDR. Capture takes two input frames (30 fps for a 60 Hz input).
    Source,
}

impl fmt::Display for CapturePoint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Auto => "auto",
            Self::Output => "output",
            Self::Source => "source",
        })
    }
}

/// Capture configuration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CaptureOptions {
    /// Pipeline point to capture.
    pub point: CapturePoint,
    /// Output width in pixels; a multiple of [`WIDTH_ALIGNMENT`].
    pub width: u32,
    /// Output height in pixels.
    pub height: u32,
    /// Source frame size reported to the HAL; the full frame is cropped.
    pub source_size: (u32, u32),
    /// Stable HDMI timing for the input point only. Output uses the panel size.
    pub input_size: Option<(u32, u32)>,
    /// Component packing of the stable HDMI input. Only affects source decoding.
    pub input_encoding: Option<SourceEncoding>,
    /// HDR level, in nits, shown as SDR white when tone-mapping the source
    /// point; within [`convert::HDR_WHITE_NITS_RANGE`].
    pub hdr_white_nits: u32,
}

impl Default for CaptureOptions {
    fn default() -> Self {
        Self {
            point: CapturePoint::default(),
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            source_size: DEFAULT_SOURCE_SIZE,
            input_size: None,
            input_encoding: None,
            hdr_white_nits: convert::DEFAULT_HDR_WHITE_NITS,
        }
    }
}

impl CaptureOptions {
    /// Checks the constraints the HAL and the read-back path rely on.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidOptions`] describing the first violated limit.
    pub fn validate(&self) -> Result<(), Error> {
        let (max_width, max_height) = MAX_OUTPUT_SIZE;
        if self.width == 0 || self.width % WIDTH_ALIGNMENT != 0 || self.width > max_width {
            return Err(Error::InvalidOptions(format!(
                "width {} must be a non-zero multiple of {WIDTH_ALIGNMENT} up to {max_width}",
                self.width
            )));
        }
        if self.height == 0 || self.height > max_height {
            return Err(Error::InvalidOptions(format!(
                "height {} must be between 1 and {max_height}",
                self.height
            )));
        }
        let (source_width, source_height) = self.source_size;
        if source_width == 0
            || source_height == 0
            || matches!(self.input_size, Some((0, _) | (_, 0)))
        {
            return Err(Error::InvalidOptions(
                "source size must be non-zero".to_owned(),
            ));
        }
        if !convert::HDR_WHITE_NITS_RANGE.contains(&self.hdr_white_nits) {
            return Err(Error::InvalidOptions(format!(
                "HDR white level {} nits must be between {} and {}",
                self.hdr_white_nits,
                convert::HDR_WHITE_NITS_RANGE.start(),
                convert::HDR_WHITE_NITS_RANGE.end()
            )));
        }
        Ok(())
    }

    /// Output size that preserves the source aspect ratio for `max_height`,
    /// with the width rounded to [`WIDTH_ALIGNMENT`].
    #[must_use]
    pub fn fit_height(source_size: (u32, u32), max_height: u32) -> (u32, u32) {
        let (max_width, max_output_height) = MAX_OUTPUT_SIZE;
        let height = max_height.clamp(1, max_output_height);
        let (source_width, source_height) = source_size;
        let exact = u64::from(height) * u64::from(source_width) / u64::from(source_height.max(1));
        let aligned = (exact + u64::from(WIDTH_ALIGNMENT) / 2) / u64::from(WIDTH_ALIGNMENT)
            * u64::from(WIDTH_ALIGNMENT);
        let width = u32::try_from(aligned)
            .unwrap_or(max_width)
            .clamp(WIDTH_ALIGNMENT, max_width);
        (width, height)
    }
}

/// Which pipeline point and decode produced a frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameOrigin {
    /// The TV's processed picture.
    Output,
    /// The raw input, SDR, decoded as BT.709.
    SourceSdr {
        /// How the input's components were encoded.
        encoding: SourceEncoding,
    },
    /// The raw input, decoded as PQ / BT.2020 and tone-mapped. `hdr_type` is the
    /// PQ HAL's `EN_PQ_HDR_TYPE` (1 Dolby Vision, 2 HDR10/HDR10+ on the reference
    /// TV), or -1 when the PQ HAL couldn't be read and PQ was assumed.
    SourceHdr {
        /// Raw `EN_PQ_HDR_TYPE` value.
        hdr_type: i32,
        /// How the input's components were encoded.
        encoding: SourceEncoding,
    },
}

impl fmt::Display for SourceEncoding {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::YCbCr => "YCbCr",
            Self::Rgb => "RGB",
        })
    }
}

impl fmt::Display for FrameOrigin {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Output => formatter.write_str("output point"),
            Self::SourceSdr { encoding } => write!(formatter, "source point, SDR {encoding}"),
            Self::SourceHdr {
                hdr_type: 1,
                encoding,
            } => write!(formatter, "source point, Dolby Vision {encoding}"),
            Self::SourceHdr {
                hdr_type: 2,
                encoding,
            } => write!(formatter, "source point, HDR10 {encoding}"),
            Self::SourceHdr {
                hdr_type: -1,
                encoding,
            } => write!(
                formatter,
                "source point, {encoding}, PQ assumed (HDR type unavailable)"
            ),
            Self::SourceHdr { hdr_type, encoding } => write!(
                formatter,
                "source point, {encoding}, HDR type {hdr_type} (decoded as PQ)"
            ),
        }
    }
}

/// One packed, top-down RGB8 frame.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RgbFrame {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 3` bytes.
    pub pixels: Vec<u8>,
    /// Where and how the frame was captured.
    pub origin: FrameOrigin,
}

/// Capture errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The crate was built for a platform without the MediaTek HAL.
    #[error("MediaTek capture HAL is only available on Android")]
    Unsupported,
    /// Options violate a HAL or read-back constraint.
    #[error("invalid capture options: {0}")]
    InvalidOptions(String),
    /// A platform symbol or service could not be resolved.
    #[error("capture HAL unavailable: {0}")]
    Unavailable(String),
    /// A binder transaction failed before the HAL produced a result.
    #[error("{call}: binder transaction failed: {detail}")]
    Binder {
        /// HAL method being called.
        call: &'static str,
        /// Status code or exception description.
        detail: String,
    },
    /// The TV refused capture. Code 31 alone does not establish HDMI encryption.
    #[error("TV refused capture (HAL 31)")]
    Protected,
    /// The HAL returned a non-zero `CaptureReturn` code.
    #[error("{call}: HAL returned error code {code}")]
    Hal {
        /// HAL method being called.
        call: &'static str,
        /// `CaptureReturn` value. Notable codes: 3 unsupported format,
        /// 7 not armed or invalid engine, 19 timeout.
        code: i32,
    },
    /// DMA-BUF allocation or mapping failed.
    #[error("{context}: {source}")]
    Io {
        /// Operation that failed.
        context: &'static str,
        /// Underlying OS error.
        source: std::io::Error,
    },
}

#[cfg(target_os = "android")]
pub use android::Capture;

/// Placeholder for non-Android builds; [`Capture::open`] always fails.
#[cfg(not(target_os = "android"))]
#[derive(Debug)]
pub struct Capture {
    _private: (),
}

#[cfg(not(target_os = "android"))]
impl Capture {
    /// Always fails with [`Error::Unsupported`] outside Android.
    ///
    /// # Errors
    ///
    /// Always returns an error on this platform.
    #[allow(clippy::needless_pass_by_value)] // Same signature as the Android implementation.
    pub fn open(options: CaptureOptions) -> Result<Self, Error> {
        options.validate()?;
        Err(Error::Unsupported)
    }

    /// Always fails with [`Error::Unsupported`] outside Android.
    ///
    /// # Errors
    ///
    /// Always returns an error on this platform.
    pub fn capture(&mut self) -> Result<RgbFrame, Error> {
        Err(Error::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_options_are_valid() {
        assert!(CaptureOptions::default().validate().is_ok());
    }

    #[test]
    fn rejects_unaligned_width() {
        let options = CaptureOptions {
            width: 100,
            ..CaptureOptions::default()
        };
        assert!(matches!(options.validate(), Err(Error::InvalidOptions(_))));
    }

    #[test]
    fn fits_16_by_9_heights_to_aligned_widths() {
        assert_eq!(CaptureOptions::fit_height((3840, 2160), 90), (160, 90));
        assert_eq!(CaptureOptions::fit_height((3840, 2160), 180), (320, 180));
        assert_eq!(CaptureOptions::fit_height((3840, 2160), 480), (848, 480));
        assert_eq!(CaptureOptions::fit_height((3840, 2160), 4320), (1920, 1080));
    }
}
