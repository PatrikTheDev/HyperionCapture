//! Read the active HDMI timing on TCL sets exposing MediaTek's `HDMI_INFO`.
//! Missing or ambiguous telemetry leaves the existing capture session alone.

use std::time::{Duration, Instant};

use mtk_capture::SourceEncoding;

const HDMI_INFO: &str = "/sys/devices/platform/mtk_srccap0/mtk_dbg/hdmirx/HDMI_INFO";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Mode {
    Panel,
    Input {
        port: u32,
        size: (u32, u32),
        encoding: Option<SourceEncoding>,
        compensated: bool,
    },
}

impl Mode {
    fn parse(text: &str, ps5: bool) -> Option<Self> {
        let value = |label: &str, index: usize| -> Option<u32> {
            let row = text
                .lines()
                .find_map(|line| line.trim_start().strip_prefix(label))?;
            row.split_whitespace().nth(index)?.parse().ok()
        };
        let active = value("ActiveSrc(UI)", 0)?;
        if active == 0 {
            return Some(Self::Panel);
        }
        if !(10..=13).contains(&active) || !text.contains("10:HDMI1") {
            return None;
        }
        let index = usize::try_from(active - 10).ok()?;
        if value("DE Stable", index)? != 1 {
            return None;
        }
        let size = (value("Width", index)?, value("Height", index)?);
        // The G17 reports encoding per port. Color Space(2) is colorimetry,
        // not packing. Ignore incomplete rows rather than shifting columns.
        let encoding = text.lines().find_map(|line| {
            let mut fields = line
                .trim_start()
                .strip_prefix("Color Space(1)")?
                .split_whitespace();
            if fields.clone().count() != 4 {
                return None;
            }
            match fields.nth(index)? {
                "RGB" => Some(SourceEncoding::Rgb),
                "YCC444" | "YCC422" | "YCC420" => Some(SourceEncoding::YCbCr),
                _ => None,
            }
        });
        // Match the measured PS5 signal only. Do not infer HDR from RGB alone.
        let compensated = ps5
            && active == 12
            && encoding == Some(SourceEncoding::Rgb)
            && text.lines().any(|line| {
                let Some(row) = line.trim_start().strip_prefix("Color Space(2)") else {
                    return false;
                };
                let mut fields = row.split_whitespace();
                fields.clone().count() == 4 && fields.nth(index) == Some("BT_2020_EC6")
            });
        match size {
            (3840, 2160) | (2560, 1440) | (1920, 1080) | (1280, 720) => Some(Self::Input {
                port: active - 9,
                size,
                encoding,
                compensated,
            }),
            (0, _) | (_, 0) => None,
            // A stable, unsupported timing must clear the previous input crop.
            _ => Some(Self::Panel),
        }
    }

    pub(super) fn compensated(self) -> bool {
        matches!(
            self,
            Self::Input {
                compensated: true,
                ..
            }
        )
    }

    fn read(ps5: bool) -> Option<Self> {
        Self::parse(&std::fs::read_to_string(HDMI_INFO).ok()?, ps5)
    }

    pub(super) fn input_size(self) -> Option<(u32, u32)> {
        match self {
            Self::Panel => None,
            Self::Input { size, .. } => Some(size),
        }
    }

    pub(super) fn encoding(self) -> Option<SourceEncoding> {
        match self {
            Self::Panel => None,
            Self::Input { encoding, .. } => encoding,
        }
    }
}

#[derive(Debug)]
pub(super) struct Monitor {
    current: Mode,
    candidate: Option<Mode>,
    next_poll: Instant,
    confirmed: bool,
}

impl Monitor {
    pub(super) fn new() -> Self {
        Self {
            current: Mode::Panel,
            candidate: None,
            next_poll: Instant::now(),
            confirmed: false,
        }
    }

    pub(super) fn poll(&mut self, ps5: bool) -> Option<Mode> {
        let now = Instant::now();
        if now < self.next_poll {
            return None;
        }
        self.next_poll = now + Duration::from_millis(750);
        self.observe(Mode::read(ps5))
    }

    pub(super) fn compensate_output(&self) -> bool {
        self.confirmed && self.current.compensated()
    }

    // Ignore link training, unstable readings and VRR frame-rate fluctuations.
    fn observe(&mut self, sample: Option<Mode>) -> Option<Mode> {
        // Stop applying the curve on the first missing or conflicting reading.
        self.confirmed = sample == Some(self.current);
        let changed = sample.filter(|mode| *mode != self.current);
        if changed != self.candidate {
            self.candidate = changed;
            return None;
        }
        self.current = self.candidate.take()?;
        self.confirmed = true;
        Some(self.current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIGNAL: &str = "ActiveSrc(UI) 12 (10:HDMI1)\r\nDE Stable 1 0 1 0\r\nWidth 720 0 2560 0\r\nHeight 480 0 1440 0\r\nRefresh Rate(mHz) 59834 0 119865 0";
    const PS5: Mode = Mode::Input {
        port: 3,
        size: (2560, 1440),
        encoding: None,
        compensated: false,
    };

    #[test]
    fn uses_active_column_not_first_connected_port() {
        assert_eq!(Mode::parse(SIGNAL, false), Some(PS5));
        assert_eq!(
            Mode::parse(&SIGNAL.replace("12 (", "0 ("), false),
            Some(Mode::Panel)
        );
        assert_eq!(Mode::parse(&SIGNAL.replace("12 (", "11 ("), false), None);
        assert_eq!(Mode::parse(&SIGNAL.replace("2560", "0"), false), None);
        assert_eq!(Mode::parse(&SIGNAL.replace("12 (", "14 ("), false), None);
        assert_eq!(Mode::parse("", false), None);
    }

    #[test]
    fn follows_the_active_ports_encoding_at_constant_resolution() -> Result<(), &'static str> {
        let base = "ActiveSrc(UI) 12 (10:HDMI1)\r\nDE Stable 1 0 1 1\r\nWidth 720 0 3840 3840\r\nHeight 480 0 2160 2160\r\nColor Space(2) N/A N/A BT_2020_EC6 BT_709";
        let sample = |row: &str| {
            Mode::parse(&format!("{base}\r\nColor Space(1) {row}"), false)
                .ok_or("expected stable HDMI signal")
        };
        let rgb = sample("RGB RGB RGB YCC422")?;
        let ycc = sample("RGB RGB YCC422 RGB")?;
        assert_eq!(rgb.encoding(), Some(SourceEncoding::Rgb));
        assert_eq!(ycc.encoding(), Some(SourceEncoding::YCbCr));
        assert_eq!(sample("RGB RGB N/A YCC422")?.encoding(), None);
        assert_eq!(sample("RGB RGB YCC422")?.encoding(), None);
        assert_eq!(
            Mode::parse(base, false)
                .ok_or("valid timing without encoding")?
                .encoding(),
            None
        );
        let mut monitor = Monitor::new();
        for mode in [rgb, ycc, Mode::Panel] {
            assert_eq!(monitor.observe(Some(mode)), None);
            assert_eq!(monitor.observe(Some(mode)), Some(mode));
            assert_eq!(monitor.current.encoding(), mode.encoding());
        }
        assert_eq!(monitor.current.encoding(), None);
        Ok(())
    }

    #[test]
    fn stable_unsupported_timing_clears_previous_crop() {
        let mut monitor = Monitor::new();
        let sd = SIGNAL.replace("2560", "720").replace("1440", "480");
        assert_eq!(monitor.observe(Some(PS5)), None);
        assert_eq!(monitor.observe(Some(PS5)), Some(PS5));
        assert_eq!(monitor.observe(Mode::parse(&sd, false)), None);
        assert_eq!(monitor.observe(Mode::parse(&sd, false)), Some(Mode::Panel));
        assert_eq!(monitor.current.input_size(), None);
    }

    #[test]
    fn correction_requires_opt_in_and_confirmed_hdmi3_signal() -> Result<(), &'static str> {
        let signal = format!(
            "{SIGNAL}\nColor Space(1) RGB RGB RGB RGB\nColor Space(2) N/A N/A BT_2020_EC6 BT_2020_EC6"
        );
        let parse = |s: &str, enabled| Mode::parse(s, enabled).ok_or("missing signal");
        let target = parse(&signal, true)?;
        assert!(target.compensated());
        assert!(!parse(&signal, false)?.compensated());
        for other in [
            signal.replace("BT_2020_EC6", "BT_709"),
            signal.replace("RGB", "YCC422"),
            signal.replace("N/A N/A ", "N/A "),
            signal
                .replace("12 (", "13 (")
                .replace("1 0 1 0", "1 0 1 1")
                .replace("1440 0", "1440 2160")
                .replace("2560 0", "2560 3840"),
        ] {
            assert!(!parse(&other, true)?.compensated());
        }
        let mut monitor = Monitor::new();
        monitor.observe(Some(target));
        assert!(!monitor.compensate_output());
        monitor.observe(Some(target));
        assert!(monitor.compensate_output());
        monitor.observe(None);
        assert!(!monitor.compensate_output());
        monitor.observe(Some(Mode::Panel));
        assert!(!monitor.compensate_output());
        assert_eq!(monitor.observe(Some(Mode::Panel)), Some(Mode::Panel));
        Ok(())
    }

    #[test]
    fn resets_once_after_stable_mode_change() {
        let mut monitor = Monitor::new();
        let four_k = Mode::Input {
            port: 3,
            size: (3840, 2160),
            encoding: None,
            compensated: false,
        };
        for mode in [four_k, PS5, Mode::Panel] {
            assert_eq!(monitor.observe(Some(mode)), None);
            assert_eq!(monitor.observe(None), None);
            assert_eq!(monitor.observe(Some(mode)), None);
            assert_eq!(monitor.observe(Some(mode)), Some(mode));
            assert_eq!(monitor.observe(Some(mode)), None);
            assert_eq!(monitor.observe(Some(mode)), None);
        }
        assert_eq!(Mode::Panel.input_size(), None);
        assert_eq!(PS5.input_size(), Some((2560, 1440)));
    }
}
