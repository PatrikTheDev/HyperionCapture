use std::time::Duration;

use crate::cli::MediatekCapturePoint;
use mtk_capture::{Capture, CaptureOptions, CapturePoint};
use tracing::info;

use super::{CaptureError, CaptureSource, Frame};

/// Default output height for the MediaTek backend. The DIP scales in hardware,
/// but the result is read from uncached memory, so small frames are much cheaper
/// (0.3 ms at 160x90, 4 ms at 640x360 on the reference TV).
pub const DEFAULT_OUTPUT_HEIGHT: u32 = 180;

/// How long to wait between attempts while the input is protected.
const PROTECTED_RETRY: Duration = Duration::from_millis(500);
/// Logged as the capture origin while protected content blocks capture.
const PROTECTED_ORIGIN: &str = "capture refused (HAL 31)";

/// Capture through the MediaTek TV capture HAL (Android TVs on MediaTek SoCs).
///
/// The HAL session is reopened after other failures, so a restarted HAL service
/// does not end the service. Protected (HDCP) input keeps the session, and is
/// retried at a low rate until it ends.
#[derive(Debug)]
pub struct MediatekCapture {
    options: CaptureOptions,
    ps5: bool,
    session: Option<Capture>,
    hdmi: super::hdmi::Monitor,
    /// Last logged origin, e.g. "source point, Dolby Vision".
    origin: Option<String>,
}

impl MediatekCapture {
    /// Validates the options and opens the first HAL session.
    pub fn open(
        point: MediatekCapturePoint,
        output_height: u32,
        hdr_white_nits: u32,
    ) -> Result<Self, CaptureError> {
        let (width, height) =
            CaptureOptions::fit_height(mtk_capture::DEFAULT_SOURCE_SIZE, output_height);
        let options = CaptureOptions {
            point: point.into(),
            width,
            height,
            hdr_white_nits,
            ..CaptureOptions::default()
        };
        let session = Capture::open(options.clone()).map_err(|error| unavailable(&error))?;
        Ok(Self {
            options,
            ps5: matches!(point, MediatekCapturePoint::Ps5),
            session: Some(session),
            hdmi: super::hdmi::Monitor::new(),
            origin: None,
        })
    }
}

impl CaptureSource for MediatekCapture {
    fn capture(&mut self) -> Result<Frame, CaptureError> {
        // A new session also clears the previous mode's cached signal and Auto fallback timer.
        if let Some(mode) = self.hdmi.poll(self.ps5) {
            info!(?mode, "HDMI mode settled, reopening capture");
            self.session = None;
            if self.ps5 {
                self.options.point = if mode.compensated() {
                    CapturePoint::Output
                } else {
                    CapturePoint::Auto
                };
            }
            self.options.input_size = mode.input_size();
            self.options.input_encoding = mode.encoding();
        }
        let session = match &mut self.session {
            Some(session) => session,
            None => self
                .session
                .insert(Capture::open(self.options.clone()).map_err(|error| unavailable(&error))?),
        };
        let mut frame = match session.capture() {
            Ok(frame) => frame,
            Err(mtk_capture::Error::Protected) => {
                self.note_origin(PROTECTED_ORIGIN.to_owned());
                std::thread::sleep(PROTECTED_RETRY);
                return Err(unavailable(&mtk_capture::Error::Protected));
            }
            Err(error) => {
                self.session = None;
                return Err(unavailable(&error));
            }
        };
        if self.hdmi.compensate_output() && frame.origin == mtk_capture::FrameOrigin::Output {
            compensate(&mut frame.pixels);
            self.note_origin("output point, HDMI 3 compensated".to_owned());
        } else {
            self.note_origin(frame.origin.to_string());
        }
        Frame::new(frame.width, frame.height, frame.pixels).ok_or_else(|| {
            CaptureError::Unavailable("MediaTek HAL returned a malformed frame".to_owned())
        })
    }
}

impl MediatekCapture {
    /// Logs the capture origin when it changes; the Android app parses this line.
    fn note_origin(&mut self, origin: String) {
        if self.origin.as_deref() != Some(origin.as_str()) {
            info!(origin = %origin, "capture source changed");
            self.origin = Some(origin);
        }
    }
}

fn unavailable(error: &mtk_capture::Error) -> CaptureError {
    CaptureError::Unavailable(format!("MediaTek capture HAL: {error}"))
}

/// Empirical C8L panel-drive to lighting curve. The PS5 pitch measured around
/// (38,40,24) vs (67,84,18) at the input. Expand muted chroma about luma and
/// lift midtones, then roll off highlights. Fixed per pixel to avoid pumping.
fn compensate(rgb: &mut [u8]) {
    for pixel in rgb.chunks_exact_mut(3) {
        let luma =
            (54 * i32::from(pixel[0]) + 183 * i32::from(pixel[1]) + 19 * i32::from(pixel[2]) + 128)
                / 256;
        for channel in pixel.iter_mut() {
            let value = i32::from(*channel);
            let expanded = value + (value - luma) * 3 / 8;
            let level = (expanded - 10).max(0);
            let mapped = if level <= 64 {
                level * 5 / 2
            } else {
                // A continuous shoulder at 160, with headroom for white overlays.
                160 + (level - 64) * 125 / (level - 64 + 50)
            };
            *channel = u8::try_from(mapped).unwrap_or(255);
        }
        // The panel pushes yellow-green midtones toward olive. The measured
        // patch was (75, 89, 8) vs (81, 109, 22) in Auto. Fade the correction
        // to zero at yellow, pure green, and neutral colours.
        let (r, g, b) = (pixel[0], pixel[1], pixel[2]);
        let lift = g
            .saturating_sub(r)
            .saturating_mul(2)
            .min(g.saturating_sub(b) / 5)
            .min(r.saturating_sub(b) / 4);
        pixel[1] = g.saturating_add(lift);
        pixel[2] = b + lift * 3 / 4;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrected_greys_stay_neutral_and_monotone() {
        let mut last = 0;
        for value in 0..=255 {
            let mut rgb = [value; 3];
            compensate(&mut rgb);
            assert_eq!(rgb, [rgb[0]; 3]);
            assert!(rgb[0] >= last);
            if value == 0 {
                assert_eq!(rgb[0], 0);
            }
            last = rgb[0];
        }
        assert_eq!(last, 255);
    }

    #[test]
    fn pitch_matches_auto_without_tinting_primary_colours() {
        let mut rgb = [41, 45, 20, 128, 128, 0, 0, 128, 0, 128, 0, 0, 0, 0, 128];
        compensate(&mut rgb);
        for (actual, target) in rgb.iter().zip([81, 109, 22]) {
            assert!(actual.abs_diff(target) <= 10, "{rgb:?}");
        }
        assert_eq!(rgb[3], rgb[4]);
        for index in [5, 6, 8, 10, 11, 12, 13] {
            assert_eq!(rgb[index], 0);
        }
    }

    #[test]
    fn recovers_pitch_and_menu_without_clipping_highlights() {
        let mut samples = [38, 40, 24, 22, 25, 33, 128, 128, 128];
        compensate(&mut samples);
        for (actual, target) in samples.iter().zip([67, 84, 18, 26, 47, 67]) {
            assert!(actual.abs_diff(target) <= 11, "{samples:?}");
        }
        assert!((215..250).contains(&samples[6]));
    }
}
