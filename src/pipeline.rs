mod live;

use std::time::Duration;

#[cfg(feature = "json-image")]
use hyperion_client::{ClientConfig, HyperionClient};
use hyperion_client::{FlatbufferClient, FlatbufferConfig};
use tokio::time::{MissedTickBehavior, interval};
use tracing::{info, warn};

use crate::{
    capture::{
        CaptureSource, Frame, KMS_DEFAULT_OUTPUT_HEIGHT, KmsCapture, KmsCaptureOptions,
        MEDIATEK_DEFAULT_OUTPUT_HEIGHT, MediatekCapture, TestPatternCapture,
    },
    cli::{CaptureMethod, Cli, HyperionTransport},
};

enum Publisher {
    Live(live::Writer),
    Flatbuffers(FlatbufferClient),
    #[cfg(feature = "json-image")]
    JsonImage(HyperionClient),
}

impl Publisher {
    async fn publish(
        &mut self,
        frame: Frame,
        duration_ms: u32,
    ) -> Result<(), Box<dyn std::error::Error>> {
        match self {
            Self::Live(writer) => writer.submit(frame, duration_ms).map_err(Into::into),
            Self::Flatbuffers(client) => client
                .send_rgb8(frame.width(), frame.height(), frame.pixels(), duration_ms)
                .await
                .map_err(Into::into),
            #[cfg(feature = "json-image")]
            Self::JsonImage(client) => client
                .send_rgb8(frame.width(), frame.height(), frame.pixels(), duration_ms)
                .await
                .map_err(Into::into),
        }
    }
}

/// Builds the publisher for the configured transport; it connects on the first frame.
fn open_publisher(cli: &Cli) -> Result<Publisher, Box<dyn std::error::Error>> {
    Ok(match cli.hyperion_transport {
        HyperionTransport::Flatbuffers => {
            let host = cli.hyperion_url.host_str().ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "Hyperion URL must contain a host for FlatBuffers streaming",
                )
            })?;
            let mut config = FlatbufferConfig::new(host);
            config.port = cli.hyperion_flatbuffer_port;
            config.priority = cli.priority;
            if matches!(cli.capture, CaptureMethod::Mediatek) {
                Publisher::Live(live::Writer::start(config)?)
            } else {
                Publisher::Flatbuffers(FlatbufferClient::new(config)?)
            }
        }
        #[cfg(feature = "json-image")]
        HyperionTransport::JsonImage => {
            if cli.fps > 25 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "Hyperion's JSON image transport supports at most 25 FPS",
                )
                .into());
            }
            let mut config = ClientConfig::new(cli.hyperion_url.clone());
            config.token.clone_from(&cli.hyperion_token);
            config.priority = cli.priority;
            config.jpeg_quality = cli.jpeg_quality;
            Publisher::JsonImage(HyperionClient::new(config)?)
        }
    })
}

pub async fn run(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    let mut publisher = open_publisher(&cli)?;

    let mut source: Box<dyn CaptureSource> = match cli.capture {
        CaptureMethod::Kms => Box::new(KmsCapture::open_with_options(
            cli.drm_device,
            KmsCaptureOptions {
                connector: cli.drm_connector,
                max_output_height: cli.output_height.unwrap_or(KMS_DEFAULT_OUTPUT_HEIGHT),
                hdr_white_nits: cli.hdr_white_nits,
            },
        )?),
        CaptureMethod::Mediatek => Box::new(MediatekCapture::open(
            cli.mtk_capture_point,
            cli.output_height.unwrap_or(MEDIATEK_DEFAULT_OUTPUT_HEIGHT),
            cli.hdr_white_nits,
        )?),
        CaptureMethod::TestPattern => Box::new(TestPatternCapture::new(cli.width, cli.height)),
    };

    let frame_interval = Duration::from_secs_f64(1.0 / f64::from(cli.fps));
    let duration_ms = frame_duration_ms(frame_interval);
    let mut ticker = interval(frame_interval);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut reported_dimensions = None;
    // Repeated identical errors are logged once, so a long outage (for example
    // protected content on the TV) can't flood the log. Recovery is logged too.
    let mut capture_error = RepeatedError::default();
    let mut publish_error = RepeatedError::default();
    // Service managers and the Android TV supervisor stop the agent with SIGTERM.
    // Returning normally drops the capture source, which releases its resources
    // (the MediaTek HAL keeps a killed client's session open).
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    info!(fps = cli.fps, "capture pipeline started");

    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                info!("shutdown requested");
                return Ok(());
            }
            _ = terminate.recv() => {
                info!("terminate requested");
                return Ok(());
            }
            _ = ticker.tick() => {
                let frame = match source.capture() {
                    Ok(frame) => frame,
                    Err(error) => {
                        // KMS briefly has no active plane while one compositor
                        // releases the display and the next modesets it. Retry
                        // after the next tick so session switching cannot tear
                        // down the long-running service.
                        if capture_error.is_new(&error) {
                            warn!(%error, "failed to capture frame; will retry");
                        }
                        continue;
                    }
                };
                if capture_error.cleared() {
                    info!("capture recovered");
                }
                let dimensions = (frame.width(), frame.height());
                if reported_dimensions != Some(dimensions) {
                    info!(
                        width = dimensions.0,
                        height = dimensions.1,
                        "capture output dimensions changed"
                    );
                    reported_dimensions = Some(dimensions);
                }
                match publisher.publish(frame, duration_ms).await {
                    Ok(()) if publish_error.cleared() => info!("publishing to Hyperion again"),
                    Ok(()) => {}
                    Err(error) => {
                        // A dead writer needs a fresh agent. Ordinary network errors
                        // are retried inside the writer without disturbing capture.
                        if matches!(publisher, Publisher::Live(_)) { return Err(error); }
                        if publish_error.is_new(&error) {
                            warn!(%error, "failed to publish frame");
                        }
                    }
                }
            }
        }
    }
}

/// Tracks the last error of one kind so it is logged once per distinct message.
#[derive(Default)]
struct RepeatedError {
    last: Option<String>,
}

impl RepeatedError {
    /// Records `error`; true when it differs from the previous one.
    fn is_new(&mut self, error: &impl std::fmt::Display) -> bool {
        let text = error.to_string();
        if self.last.as_deref() == Some(text.as_str()) {
            return false;
        }
        self.last = Some(text);
        true
    }

    /// Clears the error state; true when there was an error to clear.
    fn cleared(&mut self) -> bool {
        self.last.take().is_some()
    }
}

/// Shortest time each frame stays valid in Hyperion.
const MIN_FRAME_DURATION: Duration = Duration::from_secs(2);

/// How long Hyperion keeps each frame. Three frame intervals alone is too tight:
/// a source can deliver frames more slowly than the configured rate (the MediaTek
/// source point yields every other input frame, and skipped ticks stretch the gap
/// to about 50 ms at 60 fps). When the input expires, Hyperion switches the LED
/// device off and on again for every gap. A stopped stream still clears at once,
/// because the client disconnects.
fn frame_duration_ms(frame_interval: Duration) -> u32 {
    let duration = frame_interval.saturating_mul(3).max(MIN_FRAME_DURATION);
    u32::try_from(duration.as_millis()).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_duration_has_a_floor() {
        assert_eq!(
            frame_duration_ms(Duration::from_secs_f64(1.0 / 60.0)),
            2_000
        );
        assert_eq!(frame_duration_ms(Duration::from_secs(1)), 3_000);
    }
}
