use std::time::Duration;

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
const PROTECTED_ORIGIN: &str = "protected input (HDCP)";

/// Capture through the MediaTek TV capture HAL (Android TVs on MediaTek SoCs).
///
/// The HAL session is reopened after other failures, so a restarted HAL service
/// does not end the service. Protected (HDCP) input keeps the session, and is
/// retried at a low rate until it ends.
#[derive(Debug)]
pub struct MediatekCapture {
    options: CaptureOptions,
    session: Option<Capture>,
    /// Last logged origin, e.g. "source point, Dolby Vision".
    origin: Option<String>,
}

impl MediatekCapture {
    /// Validates the options and opens the first HAL session.
    pub fn open(
        point: CapturePoint,
        output_height: u32,
        hdr_white_nits: u32,
    ) -> Result<Self, CaptureError> {
        let (width, height) =
            CaptureOptions::fit_height(mtk_capture::DEFAULT_SOURCE_SIZE, output_height);
        let options = CaptureOptions {
            point,
            width,
            height,
            hdr_white_nits,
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
        self.note_origin(frame.origin.to_string());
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
