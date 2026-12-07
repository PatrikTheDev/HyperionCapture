use mtk_capture::{Capture, CaptureOptions, CapturePoint, FrameOrigin};
use tracing::info;

use super::{CaptureError, CaptureSource, Frame};

/// Default output height for the MediaTek backend. The DIP scales in hardware,
/// but the result is read from uncached memory, so small frames are much cheaper
/// (0.3 ms at 160x90, 4 ms at 640x360 on the reference TV).
pub const DEFAULT_OUTPUT_HEIGHT: u32 = 180;

/// Capture through the MediaTek TV capture HAL (Android TVs on MediaTek SoCs).
///
/// The HAL session is reopened after any failure, so a restarted HAL service or
/// a transient error (such as a protected source) does not end the service.
#[derive(Debug)]
pub struct MediatekCapture {
    options: CaptureOptions,
    session: Option<Capture>,
    origin: Option<FrameOrigin>,
}

impl MediatekCapture {
    /// Validates the options and opens the first HAL session.
    pub fn open(point: CapturePoint, output_height: u32) -> Result<Self, CaptureError> {
        let (width, height) =
            CaptureOptions::fit_height(mtk_capture::DEFAULT_SOURCE_SIZE, output_height);
        let options = CaptureOptions {
            point,
            width,
            height,
            ..CaptureOptions::default()
        };
        let session = Capture::open(options.clone()).map_err(|error| unavailable(&error))?;
        Ok(Self {
            options,
            session: Some(session),
            origin: None,
        })
    }
}

impl CaptureSource for MediatekCapture {
    fn capture(&mut self) -> Result<Frame, CaptureError> {
        let session = match &mut self.session {
            Some(session) => session,
            None => self
                .session
                .insert(Capture::open(self.options.clone()).map_err(|error| unavailable(&error))?),
        };
        let frame = match session.capture() {
            Ok(frame) => frame,
            Err(error) => {
                self.session = None;
                return Err(unavailable(&error));
            }
        };
        if self.origin != Some(frame.origin) {
            info!(origin = %frame.origin, "capture source changed");
            self.origin = Some(frame.origin);
        }
        Frame::new(frame.width, frame.height, frame.pixels).ok_or_else(|| {
            CaptureError::Unavailable("MediaTek HAL returned a malformed frame".to_owned())
        })
    }
}

fn unavailable(error: &mtk_capture::Error) -> CaptureError {
    CaptureError::Unavailable(format!("MediaTek capture HAL: {error}"))
}
