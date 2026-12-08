//! Conversion from the DIP's output formats to packed RGB8.
//!
//! Both converters read 32-bit little-endian pixels. Callers should first copy
//! the frame out of the HAL's uncached DMA-BUF into ordinary memory, since many
//! small reads from uncached memory are slow.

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
/// Input words use the same container as [`Hdr10Converter`] (bits 20..29 Cr,
/// 10..19 Y, 0..9 Cb, limited range), but carry BT.709 gamma-encoded video, so
/// only the matrix and range conversion apply. The result stays gamma-encoded,
/// which is what Hyperion expects.
pub fn sdr_bt709_to_rgb8(words: &[u8], pixel_count: usize, rgb: &mut Vec<u8>) {
    rgb.clear();
    rgb.reserve(pixel_count * 3);
    for pixel in words.chunks_exact(4).take(pixel_count) {
        let word = u32::from_le_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]);
        let component = |shift: u32| f32::from(u16::try_from((word >> shift) & 0x3ff).unwrap_or(0));
        let luma = (component(10) - 64.0) / 876.0;
        let blue_difference = (component(0) - 512.0) / 896.0;
        let red_difference = (component(20) - 512.0) / 896.0;
        // BT.709 YCbCr to R'G'B'.
        let red = luma + 1.5748 * red_difference;
        let green = luma - 0.187_3 * blue_difference - 0.468_1 * red_difference;
        let blue = luma + 1.8556 * blue_difference;
        rgb.extend_from_slice(&[to_u8(red), to_u8(green), to_u8(blue)]);
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Clamped to 0..=255.
fn to_u8(value: f32) -> u8 {
    (value * 255.0).round().clamp(0.0, 255.0) as u8
}

const PQ_LUT_SIZE: usize = 4096;
const SRGB_LUT_SIZE: usize = 4096;
/// Nits mapped to linear 1.0 before tone mapping, matching the KMS shader.
const SDR_REFERENCE_NITS: f32 = 203.0;

/// Converts the HDR10 source signal to SDR RGB8.
///
/// Input words are the HAL's ARGB2101010 container at capture point 0:
/// bits 20..29 Cr, 10..19 Y, 0..9 Cb, limited range, BT.2020 non-constant
/// luminance, PQ transfer. The tone curve matches `kms-egl`: PQ to nits, scale
/// 203 nits to 1.0, BT.2020 to BT.709 primaries, ACES fitted, sRGB encode.
#[derive(Clone, Debug)]
pub struct Hdr10Converter {
    /// PQ code value (0..=1 in `PQ_LUT_SIZE` steps) to linear light where
    /// 1.0 is [`SDR_REFERENCE_NITS`].
    pq_to_linear: Vec<f32>,
    /// Linear 0..=1 in `SRGB_LUT_SIZE` steps to 8-bit sRGB.
    linear_to_srgb: Vec<u8>,
}

impl Default for Hdr10Converter {
    fn default() -> Self {
        Self::new()
    }
}

impl Hdr10Converter {
    /// Builds the lookup tables (about 20 KiB).
    #[must_use]
    pub fn new() -> Self {
        let pq_to_linear = (0..PQ_LUT_SIZE)
            .map(|index| pq_to_nits(lut_position(index, PQ_LUT_SIZE)) / SDR_REFERENCE_NITS)
            .collect();
        let linear_to_srgb = (0..SRGB_LUT_SIZE)
            .map(|index| encode_srgb(lut_position(index, SRGB_LUT_SIZE)))
            .collect();
        Self {
            pq_to_linear,
            linear_to_srgb,
        }
    }

    /// Converts `pixel_count` words from `words` into `rgb`, which is cleared first.
    pub fn convert(&self, words: &[u8], pixel_count: usize, rgb: &mut Vec<u8>) {
        rgb.clear();
        rgb.reserve(pixel_count * 3);
        for pixel in words.chunks_exact(4).take(pixel_count) {
            let word = u32::from_le_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]);
            let linear = self.decode(word);
            for channel in linear {
                rgb.push(self.srgb(aces_fitted(channel)));
            }
        }
    }

    /// Decodes one word to linear BT.709 light (1.0 = SDR reference white).
    fn decode(&self, word: u32) -> [f32; 3] {
        let component = |shift: u32| f32::from(u16::try_from((word >> shift) & 0x3ff).unwrap_or(0));
        let luma = (component(10) - 64.0) / 876.0;
        let blue_difference = (component(0) - 512.0) / 896.0;
        let red_difference = (component(20) - 512.0) / 896.0;
        // BT.2020 non-constant-luminance YCbCr to R'G'B'.
        let red = luma + 1.4746 * red_difference;
        let green = luma - 0.164_55 * blue_difference - 0.571_35 * red_difference;
        let blue = luma + 1.8814 * blue_difference;
        let [red, green, blue] = [red, green, blue].map(|value| self.pq(value));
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

fn aces_fitted(value: f32) -> f32 {
    let value = value.max(0.0);
    ((value * (2.51 * value + 0.03)) / (value * (2.43 * value + 0.59) + 0.14)).clamp(0.0, 1.0)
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
        sdr_bt709_to_rgb8(&input, 3, &mut rgb);
        assert_eq!(&rgb[0..3], &[0, 0, 0]);
        assert_eq!(&rgb[3..6], &[255, 255, 255]);
        assert_eq!(&rgb[6..9], &[128, 128, 128]);
    }

    #[test]
    fn sdr_chroma_sign_selects_red_or_blue() {
        let mut rgb = Vec::new();
        let input: Vec<u8> = [word(700, 500, 512), word(512, 500, 700)].concat();
        sdr_bt709_to_rgb8(&input, 2, &mut rgb);
        assert!(rgb[0] > rgb[2], "high Cr is reddish: {rgb:?}");
        assert!(rgb[5] > rgb[3], "high Cb is bluish: {rgb:?}");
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
        let converter = Hdr10Converter::new();
        let mut rgb = Vec::new();
        // Limited-range black, a mid grey, and a bright grey with neutral chroma.
        let input: Vec<u8> =
            [word(512, 64, 512), word(512, 500, 512), word(512, 800, 512)].concat();
        converter.convert(&input, 3, &mut rgb);
        assert_eq!(&rgb[0..3], &[0, 0, 0]);
        for pixel in rgb.chunks_exact(3).skip(1) {
            assert!(pixel[0].abs_diff(pixel[1]) <= 1 && pixel[1].abs_diff(pixel[2]) <= 1);
        }
        assert!(rgb[3] < rgb[6], "brighter PQ code must map brighter");
    }

    #[test]
    fn hdr10_chroma_sign_selects_red_or_blue() {
        let converter = Hdr10Converter::new();
        let mut rgb = Vec::new();
        let input: Vec<u8> = [word(700, 500, 512), word(512, 500, 700)].concat();
        converter.convert(&input, 2, &mut rgb);
        assert!(rgb[0] > rgb[2], "high Cr is reddish: {rgb:?}");
        assert!(rgb[5] > rgb[3], "high Cb is bluish: {rgb:?}");
    }
}
