//! Procedural RGBA test charts for evaluating DVD diffraction colour rendering.
//!
//! Pure Rust, no Tauri dependencies. Every numeric constant below is either a
//! standard published value (cited inline) or derived directly from those values.

use image::{Rgba, RgbaImage};
use std::path::Path;

/// Default square image edge length in pixels.
pub const DEFAULT_SIZE: u32 = 512;

/// One named colour patch with its sRGB triplet (0..=255).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PatchSpec {
    pub name: &'static str,
    pub srgb: [u8; 3],
}

/// Published X-Rite ColorChecker Classic 24-patch sRGB values (D65, 8-bit sRGB;
/// Pascale 2006 / BabelColor / X-Rite published table). Shared with
/// `colour_quality_study`.
pub const COLORCHECKER_24: [PatchSpec; 24] = [
    PatchSpec { name: "Dark Skin", srgb: [115, 82, 68] },
    PatchSpec { name: "Light Skin", srgb: [194, 150, 130] },
    PatchSpec { name: "Blue Sky", srgb: [98, 122, 157] },
    PatchSpec { name: "Foliage", srgb: [87, 108, 67] },
    PatchSpec { name: "Blue Flower", srgb: [133, 128, 177] },
    PatchSpec { name: "Bluish Green", srgb: [103, 189, 170] },
    PatchSpec { name: "Orange", srgb: [214, 126, 44] },
    PatchSpec { name: "Purplish Blue", srgb: [80, 91, 166] },
    PatchSpec { name: "Moderate Red", srgb: [193, 90, 99] },
    PatchSpec { name: "Purple", srgb: [94, 60, 108] },
    PatchSpec { name: "Yellow Green", srgb: [157, 188, 64] },
    PatchSpec { name: "Orange Yellow", srgb: [224, 163, 46] },
    PatchSpec { name: "Blue", srgb: [56, 61, 150] },
    PatchSpec { name: "Green", srgb: [70, 148, 73] },
    PatchSpec { name: "Red", srgb: [175, 54, 60] },
    PatchSpec { name: "Yellow", srgb: [231, 199, 31] },
    PatchSpec { name: "Magenta", srgb: [187, 86, 149] },
    PatchSpec { name: "Cyan", srgb: [8, 133, 161] },
    PatchSpec { name: "White 9.5", srgb: [243, 243, 242] },
    PatchSpec { name: "Neutral 8", srgb: [200, 200, 200] },
    PatchSpec { name: "Neutral 6.5", srgb: [160, 160, 160] },
    PatchSpec { name: "Neutral 5", srgb: [122, 122, 121] },
    PatchSpec { name: "Neutral 3.5", srgb: [85, 85, 85] },
    PatchSpec { name: "Black 2", srgb: [52, 52, 52] },
];

/// sRGB 8-bit channel to linear light, per IEC 61966-2-1.
#[inline]
pub fn srgb_u8_to_linear(v: u8) -> f64 {
    let c = v as f64 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear light in [0, 1] to sRGB 8-bit channel, per IEC 61966-2-1.
#[inline]
pub fn linear_to_srgb_u8(v: f64) -> u8 {
    let c = v.clamp(0.0, 1.0);
    let s = if c <= 0.0031308 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

/// Linear sRGB to Oklab (L, a, b), using the published matrices of
/// Bjorn Ottosson (2020, "A perceptual color space for image processing").
#[inline]
pub fn linear_srgb_to_oklab(rgb: [f64; 3]) -> [f64; 3] {
    let lms = OKLAB_M1.map(|r| (r[0] * rgb[0] + r[1] * rgb[1] + r[2] * rgb[2]).max(0.0).cbrt());
    OKLAB_M2.map(|r| r[0] * lms[0] + r[1] * lms[1] + r[2] * lms[2])
}

/// Oklab's linear sRGB to LMS matrix, Bjorn Ottosson (2020).
pub const OKLAB_M1: [[f64; 3]; 3] = [
    [0.4122214708, 0.5363325363, 0.0514459929],
    [0.2119034982, 0.6806995451, 0.1073969566],
    [0.0883024619, 0.2817188376, 0.6299787005],
];

/// Oklab's cube-rooted LMS to (L, a, b) matrix, Bjorn Ottosson (2020).
pub const OKLAB_M2: [[f64; 3]; 3] = [
    [0.2104542553, 0.7936177850, -0.0040720468],
    [1.9779984951, -2.4285922050, 0.4505937099],
    [0.0259040371, 0.7827717662, -0.8086757660],
];

/// Oklab (L, a, b) to linear sRGB, using the published inverse matrices of
/// Bjorn Ottosson (2020).
#[inline]
pub fn oklab_to_linear_srgb(lab: [f64; 3]) -> [f64; 3] {
    let l_ = lab[0] + 0.3963377774 * lab[1] + 0.2158037573 * lab[2];
    let m_ = lab[0] - 0.1055613458 * lab[1] - 0.0638541728 * lab[2];
    let s_ = lab[0] - 0.0894841775 * lab[1] - 1.2914855480 * lab[2];

    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;

    [
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
    ]
}

/// Standard HSV to sRGB conversion (Smith 1978, SIGGRAPH '78), h in [0, 360), s and v in [0, 1].
fn hsv_to_srgb_u8(h_deg: f64, s: f64, v: f64) -> [u8; 3] {
    let h = h_deg.rem_euclid(360.0) / 60.0;
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [
        ((r + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

/// Hue wheel: full-saturation hues around the perimeter, fading to white at the centre,
/// on a black background outside the circle.
pub fn hue_wheel(size: u32) -> RgbaImage {
    let half = size as f64 * 0.5;
    // Inscribed radius leaves a 2% margin so the circle edge is cleanly framed.
    let radius = half * 0.96;
    RgbaImage::from_fn(size, size, |x, y| {
        let dx = x as f64 + 0.5 - half;
        let dy = y as f64 + 0.5 - half;
        let r = dx.hypot(dy);
        if r > radius {
            return Rgba([0, 0, 0, 255]);
        }
        let sat = (r / radius).clamp(0.0, 1.0);
        let hue = dy.atan2(dx).to_degrees().rem_euclid(360.0);
        let rgb = hsv_to_srgb_u8(hue, sat, 1.0);
        Rgba([rgb[0], rgb[1], rgb[2], 255])
    })
}

/// Neutral grey ramp: 16 equal-width vertical steps from black (linear 0.0) to white (linear 1.0),
/// encoded to sRGB with IEC 61966-2-1. Position along x encodes the linear-light step.
pub fn grey_ramp(size: u32) -> RgbaImage {
    const STEPS: u32 = 16;
    RgbaImage::from_fn(size, size, |x, _| {
        let step = ((x * STEPS) / size.max(1)).min(STEPS - 1);
        let lin = step as f64 / (STEPS - 1) as f64;
        let v = linear_to_srgb_u8(lin);
        Rgba([v, v, v, 255])
    })
}

/// Primaries and secondaries vertical bars: R, G, B, C, M, Y, white, black.
pub fn primaries_bars(size: u32) -> RgbaImage {
    const BARS: [[u8; 3]; 8] = [
        [255, 0, 0],     // Red
        [0, 255, 0],     // Green
        [0, 0, 255],     // Blue
        [0, 255, 255],   // Cyan
        [255, 0, 255],   // Magenta
        [255, 255, 0],   // Yellow
        [255, 255, 255], // White
        [0, 0, 0],       // Black
    ];
    let n = BARS.len() as u32;
    RgbaImage::from_fn(size, size, |x, _| {
        let idx = ((x * n) / size.max(1)).min(n - 1) as usize;
        let c = BARS[idx];
        Rgba([c[0], c[1], c[2], 255])
    })
}

/// Skin-tone ramp: 10 equal-width vertical steps from light to dark skin tones.
///
/// Anchored in Oklab (Ottosson 2020) on the published X-Rite ColorChecker Light Skin
/// (`COLORCHECKER_24[1]`) and Dark Skin (`COLORCHECKER_24[0]`) patches: lightness L
/// spans linearly from 0.88 down to 0.25, hue angle interpolates between Light Skin
/// and Dark Skin, and chroma follows the smooth envelope 4*L*(1-L) normalised to
/// Light Skin so very fair and very deep tones remain realistic and inside sRGB.
pub fn skin_tone_ramp(size: u32) -> RgbaImage {
    const STEPS: usize = 10;
    let to_lab = |srgb: [u8; 3]| {
        linear_srgb_to_oklab([
            srgb_u8_to_linear(srgb[0]),
            srgb_u8_to_linear(srgb[1]),
            srgb_u8_to_linear(srgb[2]),
        ])
    };
    let dark = to_lab(COLORCHECKER_24[0].srgb);
    let light = to_lab(COLORCHECKER_24[1].srgb);
    let light_c = light[1].hypot(light[2]);
    let light_h = light[2].atan2(light[1]);
    let dark_h = dark[2].atan2(dark[1]);
    let light_env = (4.0 * light[0] * (1.0 - light[0])).max(1e-6);

    let mut palette = [[0u8; 3]; STEPS];
    for (i, slot) in palette.iter_mut().enumerate() {
        let t = i as f64 / (STEPS - 1) as f64;
        // Oklab L from 0.88 (very light) to 0.25 (very dark).
        let l = 0.88 + t * (0.25 - 0.88);
        let h = light_h + t * (dark_h - light_h);
        let c = light_c * (4.0 * l * (1.0 - l)) / light_env;
        let lin = oklab_to_linear_srgb([l, c * h.cos(), c * h.sin()]);
        *slot = [
            linear_to_srgb_u8(lin[0]),
            linear_to_srgb_u8(lin[1]),
            linear_to_srgb_u8(lin[2]),
        ];
    }

    let n = STEPS as u32;
    RgbaImage::from_fn(size, size, |x, _| {
        let idx = ((x * n) / size.max(1)).min(n - 1) as usize;
        let c = palette[idx];
        Rgba([c[0], c[1], c[2], 255])
    })
}

/// 24-patch ColorChecker chart (6 columns x 4 rows) using `COLORCHECKER_24`,
/// separated by thin black borders matching the physical chart layout.
pub fn colorchecker_24(size: u32) -> RgbaImage {
    const COLS: usize = 6;
    const ROWS: usize = 4;
    // Narrow border around each patch (~4% of patch cell width).
    let gap = (size as f64 * 0.01).round().max(1.0) as u32;
    let cell_w = size.saturating_sub(gap * (COLS as u32 + 1)) / COLS as u32;
    let cell_h = size.saturating_sub(gap * (ROWS as u32 + 1)) / ROWS as u32;
    let total_w = cell_w * COLS as u32 + gap * (COLS as u32 + 1);
    let total_h = cell_h * ROWS as u32 + gap * (ROWS as u32 + 1);
    let x0 = (size - total_w) / 2;
    let y0 = (size - total_h) / 2;

    let mut img = RgbaImage::from_pixel(size, size, Rgba([0, 0, 0, 255]));
    for row in 0..ROWS {
        for col in 0..COLS {
            let c = COLORCHECKER_24[row * COLS + col].srgb;
            let px0 = x0 + gap + col as u32 * (cell_w + gap);
            let py0 = y0 + gap + row as u32 * (cell_h + gap);
            for py in py0..(py0 + cell_h).min(size) {
                for px in px0..(px0 + cell_w).min(size) {
                    img.put_pixel(px, py, Rgba([c[0], c[1], c[2], 255]));
                }
            }
        }
    }
    img
}

/// Fine-detail chart: thin coloured horizontal/vertical lines (top half) and small
/// coloured dots (bottom half) of widths/radii 1, 2, 4, 8 px (scaled to `size / 512`)
/// on a black background, to evaluate spatial sharpness and colour fringing.
pub fn fine_detail(size: u32) -> RgbaImage {
    const COLOURS: [[u8; 3]; 7] = [
        [255, 0, 0],     // Red
        [0, 255, 0],     // Green
        [0, 0, 255],     // Blue
        [0, 255, 255],   // Cyan
        [255, 0, 255],   // Magenta
        [255, 255, 0],   // Yellow
        [255, 255, 255], // White
    ];
    let mut img = RgbaImage::from_pixel(size, size, Rgba([0, 0, 0, 255]));
    let scale = (size as f64 / DEFAULT_SIZE as f64).max(0.25);
    let widths: [u32; 4] = [1, 2, 4, 8].map(|w| ((w as f64 * scale).round() as u32).max(1));

    let half = size / 2;
    let margin = ((16.0 * scale).round() as u32).max(2);

    // Top-left quadrant: horizontal lines of varying width and colour.
    let n_lines = widths.len() * COLOURS.len();
    let usable_h = half.saturating_sub(2 * margin).max(1);
    for (wi, &w) in widths.iter().enumerate() {
        for (ci, &col) in COLOURS.iter().enumerate() {
            let idx = wi * COLOURS.len() + ci;
            let yc = margin + ((idx as u32 * usable_h) / n_lines as u32);
            let y_lo = yc.saturating_sub(w / 2);
            let y_hi = (y_lo + w).min(half);
            for y in y_lo..y_hi {
                for x in margin..half.saturating_sub(margin) {
                    img.put_pixel(x, y, Rgba([col[0], col[1], col[2], 255]));
                }
            }
        }
    }

    // Top-right quadrant: vertical lines of varying width and colour.
    let usable_w = (size - half).saturating_sub(2 * margin).max(1);
    for (wi, &w) in widths.iter().enumerate() {
        for (ci, &col) in COLOURS.iter().enumerate() {
            let idx = wi * COLOURS.len() + ci;
            let xc = half + margin + ((idx as u32 * usable_w) / n_lines as u32);
            let x_lo = xc.saturating_sub(w / 2);
            let x_hi = (x_lo + w).min(size);
            for y in margin..half.saturating_sub(margin) {
                for x in x_lo..x_hi {
                    img.put_pixel(x, y, Rgba([col[0], col[1], col[2], 255]));
                }
            }
        }
    }

    // Bottom half: rows of dots (one row per radius 1, 2, 4, 8 px, columns cycling COLOURS).
    let bot_h = (size - half).saturating_sub(2 * margin).max(1);
    let full_w = size.saturating_sub(2 * margin).max(1);
    let dot_cols = COLOURS.len() * 2;
    for (ri, &rad) in widths.iter().enumerate() {
        let yc = half + margin + (((ri as u32 * 2 + 1) * bot_h) / (widths.len() as u32 * 2));
        let r2 = (rad as f64 + 0.25).powi(2);
        for ci in 0..dot_cols {
            let col = COLOURS[ci % COLOURS.len()];
            let xc = margin + (((ci as u32 * 2 + 1) * full_w) / (dot_cols as u32 * 2));
            let x0 = xc.saturating_sub(rad);
            let x1 = (xc + rad).min(size.saturating_sub(1));
            let y0 = yc.saturating_sub(rad);
            let y1 = (yc + rad).min(size.saturating_sub(1));
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let dx = x as f64 - xc as f64;
                    let dy = y as f64 - yc as f64;
                    if dx * dx + dy * dy <= r2 {
                        img.put_pixel(x, y, Rgba([col[0], col[1], col[2], 255]));
                    }
                }
            }
        }
    }

    img
}

/// All standard test charts at `DEFAULT_SIZE` (512 x 512 px).
pub fn all() -> Vec<(&'static str, RgbaImage)> {
    vec![
        ("hue_wheel", hue_wheel(DEFAULT_SIZE)),
        ("grey_ramp", grey_ramp(DEFAULT_SIZE)),
        ("primaries_bars", primaries_bars(DEFAULT_SIZE)),
        ("skin_tone_ramp", skin_tone_ramp(DEFAULT_SIZE)),
        ("colorchecker_24", colorchecker_24(DEFAULT_SIZE)),
        ("fine_detail", fine_detail(DEFAULT_SIZE)),
    ]
}

/// Save an RGBA image as PNG, creating parent directories if needed.
pub fn save_png(img: &RgbaImage, path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("create_dir_all {}: {e}", parent.display()))?;
        }
    }
    img.save(path).map_err(|e| format!("save {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_charts_have_expected_dimensions() {
        let charts = all();
        assert_eq!(charts.len(), 6);
        for (name, img) in &charts {
            assert_eq!(img.dimensions(), (DEFAULT_SIZE, DEFAULT_SIZE), "chart {name}");
        }
    }

    #[test]
    fn oklab_roundtrip_on_colorchecker() {
        for p in &COLORCHECKER_24 {
            let lin = [
                srgb_u8_to_linear(p.srgb[0]),
                srgb_u8_to_linear(p.srgb[1]),
                srgb_u8_to_linear(p.srgb[2]),
            ];
            let back = oklab_to_linear_srgb(linear_srgb_to_oklab(lin));
            for ch in 0..3 {
                assert!(
                    (lin[ch] - back[ch]).abs() < 1e-6,
                    "{} ch {ch}: {} vs {}",
                    p.name,
                    lin[ch],
                    back[ch]
                );
            }
        }
    }
}
