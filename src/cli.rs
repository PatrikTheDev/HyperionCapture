use clap::{Parser, ValueEnum};
use url::Url;

/// Capture a Linux display or a MediaTek Android TV picture and publish frames to Hyperion.
#[derive(Clone, Debug, Parser)]
#[command(version, about)]
pub struct Cli {
    /// Hyperion server URL; its host is also used for flat-buffer streaming.
    #[arg(long, env = "HYPERION_URL", default_value = "http://127.0.0.1:8090/")]
    pub hyperion_url: Url,

    #[cfg(feature = "json-image")]
    /// Hyperion API bearer token.
    ///
    /// Used only by the JSON image transport; Hyperion's flat-buffer protocol
    /// does not define token authentication.
    #[arg(long, env = "HYPERION_TOKEN", hide_env_values = true)]
    pub hyperion_token: Option<String>,

    /// Transport used to publish captured frames.
    #[arg(
        long,
        env = "HYPERION_TRANSPORT",
        value_enum,
        default_value_t = HyperionTransport::Flatbuffers
    )]
    pub hyperion_transport: HyperionTransport,

    /// Hyperion flat-buffer TCP port; the host comes from --hyperion-url.
    #[arg(long, env = "HYPERION_FLATBUFFER_PORT", default_value_t = 19_400)]
    pub hyperion_flatbuffer_port: u16,

    /// Input priority; use 100-199 for flat buffers or 1-253 for JSON images.
    #[arg(
        long,
        env = "HYPERION_PRIORITY",
        default_value_t = 150,
        value_parser = clap::value_parser!(u16).range(1..=253)
    )]
    pub priority: u16,

    /// Capture frames per second. The JSON image fallback supports at most 25.
    #[arg(
        long,
        env = "HYPERION_FPS",
        default_value = "20",
        value_parser = clap::value_parser!(u16).range(1..=120)
    )]
    pub fps: u16,

    #[cfg(feature = "json-image")]
    /// JPEG quality used only by the JSON image transport.
    #[arg(
        long,
        env = "HYPERION_JPEG_QUALITY",
        default_value = "85",
        value_parser = clap::value_parser!(u8).range(1..=100)
    )]
    pub jpeg_quality: u8,

    /// Capture source. Defaults to `mediatek` on Android and `kms` elsewhere.
    #[arg(
        long,
        env = "HYPERION_CAPTURE",
        value_enum,
        default_value_t = CaptureMethod::platform_default()
    )]
    pub capture: CaptureMethod,

    /// MediaTek pipeline point: the raw input signal with automatic HDR handling,
    /// falling back to the TV's processed picture when the input isn't shown.
    #[arg(
        long,
        env = "HYPERION_MTK_CAPTURE_POINT",
        value_enum,
        default_value_t = MediatekCapturePoint::Auto
    )]
    pub mtk_capture_point: MediatekCapturePoint,

    /// HDR level, in nits, shown as full SDR white when tone-mapping HDR10, HLG
    /// or Dolby Vision. Lower values brighten everything; content brighter than
    /// this rolls off and clips at 1000 nits. The default is BT.2408's HDR
    /// reference white.
    #[arg(
        long,
        env = "HYPERION_HDR_WHITE_NITS",
        default_value_t = mtk_capture::convert::DEFAULT_HDR_WHITE_NITS,
        value_parser = clap::value_parser!(u32).range(50..=1000)
    )]
    pub hdr_white_nits: u32,

    /// DRM card to capture, such as /dev/dri/card0.
    #[arg(long, env = "HYPERION_DRM_DEVICE", default_value = "/dev/dri/card0")]
    pub drm_device: String,

    /// DRM connector to capture, such as DP-1; defaults to the first active output.
    #[arg(long, env = "HYPERION_DRM_CONNECTOR")]
    pub drm_connector: Option<String>,

    /// Maximum output height after hardware scaling; aspect ratio is preserved.
    /// Defaults to 480 for KMS and 180 for MediaTek.
    #[arg(
        long,
        env = "HYPERION_OUTPUT_HEIGHT",
        value_parser = clap::value_parser!(u32).range(1..=4320)
    )]
    pub output_height: Option<u32>,

    /// Test-pattern width; only used with `--capture test-pattern`.
    #[arg(long, default_value = "320", value_parser = clap::value_parser!(u32).range(1..))]
    pub width: u32,

    /// Test-pattern height; only used with `--capture test-pattern`.
    #[arg(long, default_value = "180", value_parser = clap::value_parser!(u32).range(1..))]
    pub height: u32,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum CaptureMethod {
    /// Direct DRM/KMS capture, independent of the desktop compositor.
    Kms,
    /// MediaTek TV capture HAL (Android TVs on MediaTek SoCs, run from adb shell).
    Mediatek,
    /// Generated RGB frames for development and API testing.
    TestPattern,
}

impl CaptureMethod {
    /// The production backend for the platform this binary was built for.
    pub const fn platform_default() -> Self {
        if cfg!(target_os = "android") {
            Self::Mediatek
        } else {
            Self::Kms
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum MediatekCapturePoint {
    /// Use compensated panel capture for HDMI 3 BT.2020 RGB on the TCL C8L, Auto elsewhere.
    Ps5,
    /// Source when the input is shown, otherwise output (TV menus and apps).
    Auto,
    /// The TV's final picture at 60 FPS, including overlays; dim with HDR input.
    Output,
    /// The raw input signal; SDR, HDR10 and Dolby Vision are detected and
    /// decoded here. Limited to half the input frame rate.
    Source,
}

impl From<MediatekCapturePoint> for mtk_capture::CapturePoint {
    fn from(point: MediatekCapturePoint) -> Self {
        match point {
            MediatekCapturePoint::Auto | MediatekCapturePoint::Ps5 => Self::Auto,
            MediatekCapturePoint::Output => Self::Output,
            MediatekCapturePoint::Source => Self::Source,
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum HyperionTransport {
    /// Persistent raw RGB streaming over Hyperion's flat-buffer TCP protocol.
    Flatbuffers,
    /// Independent JPEG images over the HTTP JSON API of Hyperion.NG or `HyperHDR`.
    #[cfg(feature = "json-image")]
    JsonImage,
}
