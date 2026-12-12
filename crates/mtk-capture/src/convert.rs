//! Conversion from the DIP's output formats to packed RGB8.
//!
//! The converters read 32-bit little-endian pixels. Callers should first copy
//! the frame out of the HAL's uncached DMA-BUF into ordinary memory, since many
//! small reads from uncached memory are slow.
//!
//! The source point keeps the input's own encoding in its ARGB2101010
//! container: `YCbCr` as Cr (bits 20..29), Y (10..19), Cb (0..9), or RGB as R,
//! G, B in the same slots. HDMI sources choose either; an Xbox, for example,
//! sends RGB in SDR and `YCbCr` in HDR. [`SourceEncoding`] selects the decode.

/// How the source point's 10-bit components are encoded, as reported by the
/// PQ HAL's capture point info.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SourceEncoding {
    /// Cr, Y, Cb, limited range.
    #[default]
    YCbCr,
    /// R, G, B, limited range.
    Rgb,
}

/// Converts BGRA8888 bytes (`outFormat` 4: B, G, R, A in memory) to RGB8.
///
/// Extra trailing bytes in `bgra` are ignored; `rgb` is cleared and refilled.
pub fn bgra8888_to_rgb8(bgra: &[u8], pixel_count: usize, rgb: &mut Vec<u8>) {
    rgb.clear();
    rgb.reserve(pixel_count * 3);
    for pixel in bgra.chunks_exact(4).take(pixel_count) {
        rgb.extend_from_slice(&[pixel[2], pixel[1], pixel[0]]);
    }
}

/// Converts the SDR source signal to RGB8.
///
/// Input words carry BT.709 gamma-encoded video in either [`SourceEncoding`],
/// so only the matrix (for `YCbCr`) and range conversion apply. The result
/// stays gamma-encoded, which is what Hyperion expects.
pub fn sdr_bt709_to_rgb8(
    words: &[u8],
    pixel_count: usize,
    encoding: SourceEncoding,
    rgb: &mut Vec<u8>,
) {
    rgb.clear();
    rgb.reserve(pixel_count * 3);
    for pixel in words.chunks_exact(4).take(pixel_count) {
        let word = u32::from_le_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]);
        let [red, green, blue] = match encoding {
            SourceEncoding::YCbCr => bt709_ycbcr_to_rgb(word),
            SourceEncoding::Rgb => limited_rgb(word),
        };
        rgb.extend_from_slice(&[to_u8(red), to_u8(green), to_u8(blue)]);
    }
}

fn component(word: u32, shift: u32) -> f32 {
    f32::from(u16::try_from((word >> shift) & 0x3ff).unwrap_or(0))
}

/// Limited-range 10-bit R, G, B (64..=940) to nominal 0..=1.
fn limited_rgb(word: u32) -> [f32; 3] {
    [20, 10, 0].map(|shift| (component(word, shift) - 64.0) / 876.0)
}

/// Limited-range Y and Cb/Cr, normalised to 0..=1 and -0.5..=0.5.
fn limited_ycbcr(word: u32) -> (f32, f32, f32) {
    let luma = (component(word, 10) - 64.0) / 876.0;
    let blue_difference = (component(word, 0) - 512.0) / 896.0;
    let red_difference = (component(word, 20) - 512.0) / 896.0;
    (luma, blue_difference, red_difference)
}

/// BT.709 `YCbCr` to R'G'B'.
fn bt709_ycbcr_to_rgb(word: u32) -> [f32; 3] {
    let (luma, blue_difference, red_difference) = limited_ycbcr(word);
    [
        luma + 1.5748 * red_difference,
        luma - 0.187_3 * blue_difference - 0.468_1 * red_difference,
        luma + 1.8556 * blue_difference,
    ]
}

/// BT.2020 non-constant-luminance `YCbCr` to R'G'B'.
fn bt2020_ycbcr_to_rgb(word: u32) -> [f32; 3] {
    let (luma, blue_difference, red_difference) = limited_ycbcr(word);
    [
        luma + 1.4746 * red_difference,
        luma - 0.164_55 * blue_difference - 0.571_35 * red_difference,
        luma + 1.8814 * blue_difference,
    ]
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Clamped to 0..=255.
fn to_u8(value: f32) -> u8 {
    (value * 255.0).round().clamp(0.0, 255.0) as u8
}

const PQ_LUT_SIZE: usize = 4096;
const SRGB_LUT_SIZE: usize = 4096;
/// Default HDR level shown as SDR white: BT.2408's HDR reference white.
pub const DEFAULT_HDR_WHITE_NITS: u32 = 203;
/// Accepted range for the HDR white level.
pub const HDR_WHITE_NITS_RANGE: std::ops::RangeInclusive<u32> = 50..=1000;
/// Brightest level kept distinct from white; brighter content clips. A common
/// mastering peak for HDR10 and Dolby Vision.
const HDR_PEAK_NITS: f32 = 1000.0;
/// Fraction of white below which the tone curve is the identity.
const SHOULDER_KNEE: f32 = 0.75;

/// Converts the HDR10 source signal to SDR RGB8.
///
/// Input words are the HAL's ARGB2101010 container at capture point 0 in
/// either [`SourceEncoding`], limited range, BT.2020 primaries (non-constant
/// luminance for `YCbCr`), PQ transfer. The tone curve matches `kms-egl`: PQ to
/// nits, scale the white level to 1.0, BT.2020 to BT.709 primaries,
/// [`shoulder`], sRGB encode.
#[derive(Clone, Debug)]
pub struct Hdr10Converter {
    /// PQ code value (0..=1 in `PQ_LUT_SIZE` steps) to linear light where
    /// 1.0 is the white level.
    pq_to_linear: Vec<f32>,
    /// [`HDR_PEAK_NITS`] relative to the white level.
    peak: f32,
    /// Linear 0..=1 in `SRGB_LUT_SIZE` steps to 8-bit sRGB.
    linear_to_srgb: Vec<u8>,
}

impl Default for Hdr10Converter {
    fn default() -> Self {
        Self::new(DEFAULT_HDR_WHITE_NITS)
    }
}

impl Hdr10Converter {
    /// Builds the lookup tables (about 20 KiB). `white_nits` is the HDR level
    /// shown as SDR white; it is clamped to [`HDR_WHITE_NITS_RANGE`].
    #[must_use]
    #[allow(clippy::cast_precision_loss)] // At most 1000, exact in f32.
    pub fn new(white_nits: u32) -> Self {
        let white =
            white_nits.clamp(*HDR_WHITE_NITS_RANGE.start(), *HDR_WHITE_NITS_RANGE.end()) as f32;
        let pq_to_linear = (0..PQ_LUT_SIZE)
            .map(|index| pq_to_nits(lut_position(index, PQ_LUT_SIZE)) / white)
            .collect();
        let linear_to_srgb = (0..SRGB_LUT_SIZE)
            .map(|index| encode_srgb(lut_position(index, SRGB_LUT_SIZE)))
            .collect();
        Self {
            pq_to_linear,
            peak: HDR_PEAK_NITS / white,
            linear_to_srgb,
        }
    }

    /// Converts `pixel_count` words from `words` into `rgb`, which is cleared first.
    pub fn convert(
        &self,
        words: &[u8],
        pixel_count: usize,
        encoding: SourceEncoding,
        rgb: &mut Vec<u8>,
    ) {
        rgb.clear();
        rgb.reserve(pixel_count * 3);
        for pixel in words.chunks_exact(4).take(pixel_count) {
            let word = u32::from_le_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]);
            let encoded = match encoding {
                SourceEncoding::YCbCr => bt2020_ycbcr_to_rgb(word),
                SourceEncoding::Rgb => limited_rgb(word),
            };
            for channel in self.decode(encoded) {
                rgb.push(self.srgb(shoulder(channel, self.peak)));
            }
        }
    }

    /// Decodes PQ-encoded BT.2020 R'G'B' to linear BT.709 light (1.0 = the
    /// white level).
    fn decode(&self, encoded: [f32; 3]) -> [f32; 3] {
        let [red, green, blue] = encoded.map(|value| self.pq(value));
        // BT.2020 to BT.709 primaries, in linear light.
        [
            1.660_491 * red - 0.587_641 * green - 0.072_850 * blue,
            -0.124_550 * red + 1.132_9 * green - 0.008_349 * blue,
            -0.018_151 * red - 0.100_579 * green + 1.118_73 * blue,
        ]
    }

    fn pq(&self, code: f32) -> f32 {
        self.pq_to_linear[lut_index(code, PQ_LUT_SIZE)]
    }

    fn srgb(&self, linear: f32) -> u8 {
        self.linear_to_srgb[lut_index(linear, SRGB_LUT_SIZE)]
    }
}

#[allow(clippy::cast_precision_loss)] // LUT sizes are far below f32's exact-integer range.
fn lut_position(index: usize, size: usize) -> f32 {
    index as f32 / (size - 1) as f32
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)] // Clamped to 0..=1 and scaled to the table, so the cast is in range.
fn lut_index(value: f32, size: usize) -> usize {
    (value.clamp(0.0, 1.0) * (size - 1) as f32).round() as usize
}

fn pq_to_nits(code: f32) -> f32 {
    const M1: f32 = 2610.0 / 16384.0;
    const M2: f32 = 2523.0 / 32.0;
    const C1: f32 = 3424.0 / 4096.0;
    const C2: f32 = 2413.0 / 128.0;
    const C3: f32 = 2392.0 / 128.0;
    let power = code.max(0.0).powf(1.0 / M2);
    let linear = ((power - C1).max(0.0) / (C2 - C3 * power).max(1e-6)).powf(1.0 / M1);
    linear * 10_000.0
}

/// Maps linear light (1.0 = white) into 0..=1, leaving everything below
/// [`SHOULDER_KNEE`] unchanged so shadows and mid-tones keep their level, and
/// rolling highlights off so `peak` reaches 1.0. The roll-off is an extended
/// Reinhard curve on the part above the knee, with slope 1 at the knee.
/// `kms-egl`'s shader implements the same curve.
fn shoulder(value: f32, peak: f32) -> f32 {
    let value = value.max(0.0);
    if value <= SHOULDER_KNEE {
        return value;
    }
    let headroom = 1.0 - SHOULDER_KNEE;
    let excess = (value - SHOULDER_KNEE) / headroom;
    let peak_excess = ((peak - SHOULDER_KNEE) / headroom).max(1.0);
    let compressed = excess * (1.0 + excess / (peak_excess * peak_excess)) / (1.0 + excess);
    (SHOULDER_KNEE + headroom * compressed).min(1.0)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Clamped to 0..=255.
fn encode_srgb(linear: f32) -> u8 {
    let linear = linear.clamp(0.0, 1.0);
    let encoded = if linear < 0.003_130_8 {
        12.92 * linear
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0).round().clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(cr: u32, luma: u32, cb: u32) -> [u8; 4] {
        (0b11 << 30 | cr << 20 | luma << 10 | cb).to_le_bytes()
    }

    #[test]
    fn swaps_bgra_to_rgb() {
        let mut rgb = Vec::new();
        bgra8888_to_rgb8(&[1, 2, 3, 255, 4, 5, 6, 255, 9, 9], 2, &mut rgb);
        assert_eq!(rgb, [3, 2, 1, 6, 5, 4]);
    }

    #[test]
    fn sdr_limited_range_maps_to_full_range() {
        let mut rgb = Vec::new();
        let input: Vec<u8> =
            [word(512, 64, 512), word(512, 940, 512), word(512, 502, 512)].concat();
        sdr_bt709_to_rgb8(&input, 3, SourceEncoding::YCbCr, &mut rgb);
        assert_eq!(&rgb[0..3], &[0, 0, 0]);
        assert_eq!(&rgb[3..6], &[255, 255, 255]);
        assert_eq!(&rgb[6..9], &[128, 128, 128]);
    }

    #[test]
    fn sdr_chroma_sign_selects_red_or_blue() {
        let mut rgb = Vec::new();
        let input: Vec<u8> = [word(700, 500, 512), word(512, 500, 700)].concat();
        sdr_bt709_to_rgb8(&input, 2, SourceEncoding::YCbCr, &mut rgb);
        assert!(rgb[0] > rgb[2], "high Cr is reddish: {rgb:?}");
        assert!(rgb[5] > rgb[3], "high Cb is bluish: {rgb:?}");
    }

    #[test]
    fn sdr_rgb_limited_range_maps_per_channel() {
        let mut rgb = Vec::new();
        // Words are R, G, B in the Cr, Y, Cb slots: black, white, and the
        // Xbox dashboard's dark blue as captured from a 4K120 RGB input.
        let input: Vec<u8> = [word(64, 64, 64), word(940, 940, 940), word(72, 104, 200)].concat();
        sdr_bt709_to_rgb8(&input, 3, SourceEncoding::Rgb, &mut rgb);
        assert_eq!(&rgb[0..3], &[0, 0, 0]);
        assert_eq!(&rgb[3..6], &[255, 255, 255]);
        assert_eq!(&rgb[6..9], &[2, 12, 40]);
    }

    #[test]
    fn rgb_input_decoded_as_ycbcr_turns_green() {
        // The failure this guards against: limited-range RGB black read as
        // YCbCr has Cb and Cr far below neutral, which decodes as green.
        let mut rgb = Vec::new();
        sdr_bt709_to_rgb8(&word(72, 72, 72), 1, SourceEncoding::YCbCr, &mut rgb);
        assert!(rgb[1] > rgb[0] && rgb[1] > rgb[2], "{rgb:?}");
        sdr_bt709_to_rgb8(&word(72, 72, 72), 1, SourceEncoding::Rgb, &mut rgb);
        assert!(rgb[0] == rgb[1] && rgb[1] == rgb[2], "{rgb:?}");
    }

    #[test]
    fn hdr10_rgb_matches_equivalent_ycbcr_grey() {
        let converter = Hdr10Converter::default();
        let mut from_rgb = Vec::new();
        let mut from_ycbcr = Vec::new();
        converter.convert(&word(500, 500, 500), 1, SourceEncoding::Rgb, &mut from_rgb);
        converter.convert(
            &word(512, 500, 512),
            1,
            SourceEncoding::YCbCr,
            &mut from_ycbcr,
        );
        assert_eq!(from_rgb, from_ycbcr);
        converter.convert(&word(700, 300, 300), 1, SourceEncoding::Rgb, &mut from_rgb);
        assert!(
            from_rgb[0] > from_rgb[1] && from_rgb[0] > from_rgb[2],
            "{from_rgb:?}"
        );
    }

    #[test]
    fn shoulder_keeps_shadows_and_reaches_white_at_peak() {
        let peak = HDR_PEAK_NITS / 203.0;
        for value in [0.0, 0.001, 0.05, 0.5, SHOULDER_KNEE] {
            assert!((shoulder(value, peak) - value).abs() < 1e-6, "{value}");
        }
        assert!((shoulder(peak, peak) - 1.0).abs() < 1e-5);
        assert!((shoulder(peak * 2.0, peak) - 1.0).abs() < 1e-6);
        let mut previous = 0.0;
        for step in 0..=1000_u16 {
            let value = shoulder(f32::from(step) * peak / 1000.0, peak);
            assert!(value >= previous, "monotonic at step {step}");
            previous = value;
        }
    }

    #[test]
    fn hdr_white_level_maps_to_white_and_dark_detail_survives() {
        // 10-bit limited-range luma for 203 nits (PQ 0.5807) and 1 nit (PQ 0.1498).
        let converter = Hdr10Converter::new(203);
        let mut rgb = Vec::new();
        let input: Vec<u8> = [word(512, 573, 512), word(512, 195, 512)].concat();
        converter.convert(&input, 2, SourceEncoding::YCbCr, &mut rgb);
        // 203 nits is above the knee, so slightly under white.
        assert!(rgb[0] >= 240, "{rgb:?}");
        // 1 nit is 0.5% of white: about sRGB 16, which ACES crushed to about 4.
        assert!((12..=20).contains(&rgb[3]), "{rgb:?}");

        let brighter = Hdr10Converter::new(100);
        brighter.convert(&input[4..], 1, SourceEncoding::YCbCr, &mut rgb);
        assert!(
            rgb[0] > 20,
            "a lower white level brightens shadows: {rgb:?}"
        );
    }

    #[test]
    fn pq_reference_points() {
        assert!(pq_to_nits(0.0) < 1e-3);
        assert!((pq_to_nits(1.0) - 10_000.0).abs() < 1.0);
        // PQ 0.5081 is 100 nits.
        assert!((pq_to_nits(0.508_078) - 100.0).abs() < 0.5);
    }

    #[test]
    fn hdr10_black_and_neutral_greys_stay_neutral() {
        let converter = Hdr10Converter::default();
        let mut rgb = Vec::new();
        // Limited-range black, a mid grey, and a bright grey with neutral chroma.
        let input: Vec<u8> =
            [word(512, 64, 512), word(512, 500, 512), word(512, 800, 512)].concat();
        converter.convert(&input, 3, SourceEncoding::YCbCr, &mut rgb);
        assert_eq!(&rgb[0..3], &[0, 0, 0]);
        for pixel in rgb.chunks_exact(3).skip(1) {
            assert!(pixel[0].abs_diff(pixel[1]) <= 1 && pixel[1].abs_diff(pixel[2]) <= 1);
        }
        assert!(rgb[3] < rgb[6], "brighter PQ code must map brighter");
    }

    #[test]
    fn hdr10_chroma_sign_selects_red_or_blue() {
        let converter = Hdr10Converter::default();
        let mut rgb = Vec::new();
        let input: Vec<u8> = [word(700, 500, 512), word(512, 500, 700)].concat();
        converter.convert(&input, 2, SourceEncoding::YCbCr, &mut rgb);
        assert!(rgb[0] > rgb[2], "high Cr is reddish: {rgb:?}");
        assert!(rgb[5] > rgb[3], "high Cb is bluish: {rgb:?}");
    }
}
