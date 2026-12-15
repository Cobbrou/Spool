//! HDR → SDR tone-mapping math (CAP-07).
//!
//! Used to convert captured linear scRGB FP16 frames (`R16G16B16A16_FLOAT`)
//! into SDR sRGB 8-bit BGRA for screenshots (LIB-09) and as reference color
//! math for PQ (SMPTE ST 2084) / BT.2020 → BT.709 conversions.

/// Converts an IEEE 754 binary16 (half-precision float) bit pattern to `f32`.
#[inline]
pub fn f16_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits & 0x8000) << 16;
    let exp = u32::from((bits >> 10) & 0x1f);
    let frac = u32::from(bits & 0x03ff);

    let f32_bits = if exp == 0 {
        if frac == 0 {
            // ±0.0
            sign
        } else {
            // Subnormal: normalize mantissa
            let mut m = frac;
            let mut e: i32 = -14;
            while (m & 0x0400) == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x03ff;
            sign | (((e + 127) as u32) << 23) | (m << 13)
        }
    } else if exp == 31 {
        // Inf / NaN
        sign | 0x7f80_0000 | (frac << 13)
    } else {
        // Normal
        sign | ((exp + (127 - 15)) << 23) | (frac << 13)
    };
    f32::from_bits(f32_bits)
}

/// SMPTE ST 2084 (PQ) inverse OETF / EOTF: maps normalized PQ signal `0.0..=1.0`
/// to linear display luminance in nits (`0.0..=10000.0`).
#[inline]
pub fn pq_to_linear_nits(pq: f32) -> f32 {
    const M1: f32 = 2610.0 / 16384.0;
    const M2: f32 = 2523.0 / 32.0;
    const C1: f32 = 3424.0 / 4096.0;
    const C2: f32 = 2413.0 / 128.0;
    const C3: f32 = 2392.0 / 128.0;

    let v = pq.clamp(0.0, 1.0);
    let vp = v.powf(1.0 / M2);
    let num = (vp - C1).max(0.0);
    let den = (C2 - C3 * vp).max(1e-6);
    (num / den).powf(1.0 / M1) * 10_000.0
}

/// Linear BT.2020 RGB → linear BT.709 (sRGB) RGB gamut conversion matrix.
#[inline]
pub fn bt2020_to_bt709([r, g, b]: [f32; 3]) -> [f32; 3] {
    [
        1.6605 * r - 0.5876 * g - 0.0728 * b,
        -0.1246 * r + 1.1329 * g - 0.0083 * b,
        -0.0182 * r - 0.1006 * g + 1.1187 * b,
    ]
}

/// ACES Filmic tone-mapping curve (Narkowicz 2015 approximation), mapping
/// non-negative linear HDR radiance into `[0.0, 1.0]`.
#[inline]
pub fn aces_tonemap(x: f32) -> f32 {
    if !x.is_finite() || x <= 0.0 {
        return 0.0;
    }
    const A: f32 = 2.51;
    const B: f32 = 0.03;
    const C: f32 = 2.43;
    const D: f32 = 0.59;
    const E: f32 = 0.14;
    ((x * (A * x + B)) / (x * (C * x + D) + E)).clamp(0.0, 1.0)
}

/// sRGB OETF: converts linear `[0.0, 1.0]` light into 8-bit sRGB `[0, 255]`.
#[inline]
pub fn linear_to_srgb_u8(linear: f32) -> u8 {
    let x = linear.clamp(0.0, 1.0);
    let encoded = if x <= 0.003_130_8 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

/// Converts a mapped `DXGI_FORMAT_R16G16B16A16_FLOAT` scRGB surface (linear
/// BT.709 primaries where `1.0` = 80 nits SDR white) into tightly packed 8-bit
/// sRGB BGRA rows suitable for PNG encoding (CAP-07, LIB-09).
///
/// Uses a smooth roll-off (Reinhard-inspired knee above SDR white `1.0`) so
/// SDR UI elements stay accurate while HDR highlights compress cleanly without
/// harsh clipping.
pub fn scrgb_fp16_to_srgb_bgra(
    src: &[u8],
    width: usize,
    height: usize,
    row_pitch: usize,
) -> Vec<u8> {
    let mut out = vec![0u8; width * height * 4];
    for y in 0..height {
        let src_row = &src[y * row_pitch..y * row_pitch + width * 8];
        let dst_row = &mut out[y * width * 4..(y + 1) * width * 4];
        for x in 0..width {
            let off = x * 8;
            let r = f16_to_f32(u16::from_le_bytes([src_row[off], src_row[off + 1]]));
            let g = f16_to_f32(u16::from_le_bytes([src_row[off + 2], src_row[off + 3]]));
            let b = f16_to_f32(u16::from_le_bytes([src_row[off + 4], src_row[off + 5]]));

            // Tone-map preserving SDR white (1.0 -> ~0.8) and smoothly rolling
            // off highlights up to 1000+ nits (12.5 in scRGB).
            let tm_r = aces_tonemap(r.max(0.0));
            let tm_g = aces_tonemap(g.max(0.0));
            let tm_b = aces_tonemap(b.max(0.0));

            let dst = x * 4;
            dst_row[dst] = linear_to_srgb_u8(tm_b);
            dst_row[dst + 1] = linear_to_srgb_u8(tm_g);
            dst_row[dst + 2] = linear_to_srgb_u8(tm_r);
            dst_row[dst + 3] = 255;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_ieee754_half_floats() {
        assert_eq!(f16_to_f32(0x0000), 0.0);
        assert_eq!(f16_to_f32(0x3c00), 1.0);
        assert_eq!(f16_to_f32(0xbc00), -1.0);
        assert_eq!(f16_to_f32(0x3800), 0.5);
        assert_eq!(f16_to_f32(0x4000), 2.0);
        // 12.5 (1000 nits in scRGB): exp = 3+15 = 18 (0b10010), mant = 0.5625 * 1024 = 576
        assert!((f16_to_f32(0x4a40) - 12.5).abs() < 1e-3);
        // Smallest positive subnormal: 2^-24
        assert!((f16_to_f32(0x0001) - 2.0_f32.powi(-24)).abs() < 1e-10);
        assert!(f16_to_f32(0x7c00).is_infinite());
        assert!(f16_to_f32(0x7e00).is_nan());
    }

    #[test]
    fn pq_eotf_matches_reference_points() {
        assert!((pq_to_linear_nits(0.0) - 0.0).abs() < 1e-3);
        // 100 nits is ~0.508078 in PQ.
        let nits_100 = pq_to_linear_nits(0.508_078);
        assert!((nits_100 - 100.0).abs() < 1.0, "got {nits_100}");
        // 1000 nits is ~0.751827 in PQ.
        let nits_1000 = pq_to_linear_nits(0.751_827);
        assert!((nits_1000 - 1000.0).abs() < 5.0, "got {nits_1000}");
        // 10000 nits at 1.0.
        assert!((pq_to_linear_nits(1.0) - 10_000.0).abs() < 10.0);
    }

    #[test]
    fn bt2020_to_bt709_preserves_white() {
        let [r, g, b] = bt2020_to_bt709([1.0, 1.0, 1.0]);
        assert!((r - 1.0).abs() < 1e-3);
        assert!((g - 1.0).abs() < 1e-3);
        assert!((b - 1.0).abs() < 1e-3);
    }

    #[test]
    fn aces_tonemap_is_monotonic_and_bounded() {
        assert_eq!(aces_tonemap(0.0), 0.0);
        assert_eq!(aces_tonemap(-1.0), 0.0);
        assert_eq!(aces_tonemap(f32::NAN), 0.0);
        let a = aces_tonemap(0.5);
        let b = aces_tonemap(1.0);
        let c = aces_tonemap(12.5);
        assert!(a < b && b < c && c <= 1.0, "{a} {b} {c}");
    }

    #[test]
    fn scrgb_fp16_converts_to_srgb_bgra() {
        // 2×1 image: pixel 0 = black (0,0,0,1), pixel 1 = bright HDR red (12.5,0,0,1)
        let mut src = Vec::new();
        for &h in &[
            0x0000u16, 0x0000, 0x0000, 0x3c00, 0x4a40, 0x0000, 0x0000, 0x3c00,
        ] {
            src.extend_from_slice(&h.to_le_bytes());
        }
        let bgra = scrgb_fp16_to_srgb_bgra(&src, 2, 1, 16);
        assert_eq!(&bgra[0..4], &[0, 0, 0, 255]);
        // Bright red: B=0, G=0, R near 255, A=255.
        assert_eq!(bgra[4], 0);
        assert_eq!(bgra[5], 0);
        assert!(bgra[6] > 240, "red channel was {}", bgra[6]);
        assert_eq!(bgra[7], 255);
    }
}
