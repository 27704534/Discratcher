//! Quantitative research suite for DVD diffraction colour pictures:
//! brightness, colour accuracy, spatial sharpness, and physical limits.
//!
//! Run with:
//! `cargo test -p disc-core --release colour_quality_study -- --ignored --nocapture`

use super::codebook::{Codebook, Entry, CORE_BYTES, ENTRY_BYTES};
use super::design::{
    entry_spectrum, groove_rainbow, plain_spectrum, shared_codebook, solve_simplex_qp,
    swatch_codebook, Responses, DEFAULT_SIGMA_R, DEFAULT_SOURCE_BLUR, G_MAX,
};
use super::efm_plus;
use super::frame::{frame_slots, main_byte_bit, FRAMES_PER_SECTOR, FRAME_BITS};
use super::lightfield::{Illuminant, PLAIN_LEAK};
use super::model3d::scene_to_disc;
use super::optics::{self, Spectrum};
use super::scene::{g_at, Scene};
use super::turntable::{eye_and_lamp, turn, Options, PICTURE_CHROMA};
/// Half the distance between the two eyes, mm.
const EYE_HALF_MM: f64 = 32.0;
use crate::ecma267::SECTOR_CHANNEL_BITS;
use crate::preset::reference_preset;
use crate::spiral::Spiral;
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap};

const COLOUR_VIEWS: usize = 5;
const G_BINS: usize = 400;
const GR_BINS: usize = 64;
const NM0: f64 = 400.0;
const NM_DX: f64 = 5.0;
const NM_N: usize = 61; // 400..=700 nm

struct PatchSpec {
    name: &'static str,
    srgb: [u8; 3],
}

const PATCHES: [PatchSpec; 24] = [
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

#[inline]
fn srgb_to_linear(v: u8) -> f64 {
    let c = v as f64 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn luma_f32(p: [f32; 3]) -> f64 {
    0.2126 * p[0] as f64 + 0.7152 * p[1] as f64 + 0.0722 * p[2] as f64
}

#[inline]
fn luma_f64(p: [f64; 3]) -> f64 {
    0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]
}

fn linear_srgb_to_xyz(rgb: [f64; 3]) -> [f64; 3] {
    [
        0.4124564 * rgb[0] + 0.3575761 * rgb[1] + 0.1804375 * rgb[2],
        0.2126729 * rgb[0] + 0.7151522 * rgb[1] + 0.0721750 * rgb[2],
        0.0193339 * rgb[0] + 0.1191920 * rgb[1] + 0.9503041 * rgb[2],
    ]
}

fn lab_f(t: f64) -> f64 {
    const DELTA: f64 = 6.0 / 29.0;
    const DELTA3: f64 = DELTA * DELTA * DELTA;
    const FACTOR: f64 = 1.0 / (3.0 * DELTA * DELTA);
    const OFFSET: f64 = 4.0 / 29.0;
    let t = t.max(0.0);
    if t > DELTA3 {
        t.cbrt()
    } else {
        FACTOR * t + OFFSET
    }
}

fn linear_srgb_to_lab(rgb: [f64; 3], ref_white_scale: f64) -> [f64; 3] {
    let xyz = linear_srgb_to_xyz(rgb);
    let w = ref_white_scale.max(1e-9);
    let white = linear_srgb_to_xyz([w, w, w]);
    let fx = lab_f(xyz[0] / white[0]);
    let fy = lab_f(xyz[1] / white[1]);
    let fz = lab_f(xyz[2] / white[2]);
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

fn delta_e76(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (dl, da, db) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    (dl * dl + da * da + db * db).sqrt()
}

fn hue_error_deg(a: [f64; 3], b: [f64; 3]) -> f64 {
    let ha = a[2].atan2(a[1]).to_degrees();
    let hb = b[2].atan2(b[1]).to_degrees();
    let mut d = (ha - hb).abs() % 360.0;
    if d > 180.0 {
        d = 360.0 - d;
    }
    d
}

#[derive(Clone, Copy)]
enum CustomIllum {
    FlatWhite,
    D65Sunlight,
    HighCriLed,
    PhoneLed,
    WarmLed3000K,
}

impl CustomIllum {
    fn label(self) -> &'static str {
        match self {
            CustomIllum::FlatWhite => "Flat White (model)",
            CustomIllum::D65Sunlight => "D65 / Sunlight",
            CustomIllum::HighCriLed => "High-CRI LED (95)",
            CustomIllum::PhoneLed => "Phone Flash LED",
            CustomIllum::WarmLed3000K => "Warm 3000K LED",
        }
    }

    fn power(self, nm: f64) -> f64 {
        match self {
            CustomIllum::FlatWhite => 1.0,
            CustomIllum::D65Sunlight => {
                // Smooth blackbody-like daylight ~6500K with slight UV/violet drop.
                let lam = nm * 1e-9;
                let c2 = 1.4388e-2;
                let t = 6500.0;
                let bb = lam.powi(-5) / ((c2 / (lam * t)).exp() - 1.0);
                let ref_lam = 550e-9_f64;
                let bb550 = ref_lam.powi(-5) / ((c2 / (ref_lam * t)).exp() - 1.0);
                bb / bb550
            }
            CustomIllum::HighCriLed => {
                // Violet/blue pump + broad green-yellow + red nitride phosphor (CRI ~95).
                let blue = 0.78 * (-0.5 * ((nm - 452.0) / 11.0).powi(2)).exp();
                let cyan_fill = 0.30 * (-0.5 * ((nm - 492.0) / 18.0).powi(2)).exp();
                let green = 0.78 * (-0.5 * ((nm - 555.0) / 48.0).powi(2)).exp();
                let red = 0.88 * (-0.5 * ((nm - 625.0) / 36.0).powi(2)).exp();
                blue + cyan_fill + green + red
            }
            CustomIllum::PhoneLed => Illuminant::PhoneLed.power(nm),
            CustomIllum::WarmLed3000K => {
                let blue = 0.38 * (-0.5 * ((nm - 452.0) / 10.0).powi(2)).exp();
                let sig = if nm < 600.0 { 46.0 } else { 44.0 };
                blue + 1.0 * (-0.5 * ((nm - 600.0) / sig).powi(2)).exp()
            }
        }
    }
}

/// Build responses from explicit spectra on a controlled reference luminance scale.
/// If `fixed_peak` is `Some(p)`, divides by `p` (preserving absolute physical brightness
/// across experiments); otherwise normalizes to the peak of `specs[..ref_count]` + plain.
fn build_responses_from_specs(
    specs: &[Spectrum],
    ref_count: usize,
    source_blur: f64,
    sigma_r: f64,
    illum: CustomIllum,
    fixed_peak: Option<f64>,
) -> (Responses, f64) {
    let lams: Vec<f64> = (0..NM_N).map(|i| (NM0 + i as f64 * NM_DX) * 1e-3).collect();
    let mut cmf: Vec<[f64; 3]> = (0..NM_N)
        .map(|i| {
            let nm = NM0 + i as f64 * NM_DX;
            let c = optics::cie_xyz(nm);
            let p = illum.power(nm);
            [c[0] * p, c[1] * p, c[2] * p]
        })
        .collect();
    let y_sum: f64 = cmf.iter().map(|c| c[1]).sum();
    for c in cmf.iter_mut() {
        for v in c.iter_mut() {
            *v /= y_sum;
        }
    }
    let inv_2s2 = 1.0 / (2.0 * sigma_r * sigma_r);
    let env: Vec<Vec<f64>> = (0..GR_BINS)
        .map(|ir| {
            let gr = ir as f64 / (GR_BINS - 1) as f64 * G_MAX;
            lams.iter().map(|&lam| (-(gr / lam).powi(2) * inv_2s2).exp()).collect()
        })
        .collect();
    let raw: Vec<Vec<[f64; 3]>> = specs
        .par_iter()
        .map(|s| {
            let s = s.blurred(source_blur);
            let mut table = Vec::with_capacity(G_BINS * GR_BINS);
            let mut p_lam = vec![0.0f64; NM_N];
            for it in 0..G_BINS {
                let gt = it as f64 / (G_BINS - 1) as f64 * G_MAX;
                for (il, &lam) in lams.iter().enumerate() {
                    p_lam[il] = s.at(gt / lam) as f64;
                }
                for e_row in &env {
                    let mut xyz = [0.0f64; 3];
                    for (il, c) in cmf.iter().enumerate() {
                        let p = p_lam[il] * e_row[il];
                        xyz[0] += p * c[0];
                        xyz[1] += p * c[1];
                        xyz[2] += p * c[2];
                    }
                    table.push(optics::xyz_to_linear_srgb(xyz));
                }
            }
            table
        })
        .collect();
    let peak = if let Some(p) = fixed_peak {
        p
    } else {
        let plain_idx = specs.len() - 1;
        let n_ref = ref_count.min(plain_idx);
        raw[..n_ref]
            .iter()
            .chain(std::iter::once(&raw[plain_idx]))
            .flatten()
            .map(|c| luma_f64(*c))
            .fold(1e-12, f64::max)
    };
    let rgb = raw
        .into_iter()
        .map(|v| {
            v.into_iter()
                .map(|c| {
                    [
                        (c[0] / peak).max(0.0) as f32,
                        (c[1] / peak).max(0.0) as f32,
                        (c[2] / peak).max(0.0) as f32,
                    ]
                })
                .collect()
        })
        .collect();
    (Responses { options: specs.len(), gt_bins: G_BINS, gr_bins: GR_BINS, rgb }, peak)
}

fn codebook_specs(cb: &Codebook, bit_um: f64, edge_um: f64) -> Vec<Spectrum> {
    let mut specs: Vec<Spectrum> = cb
        .entries
        .iter()
        .map(|e| {
            let enc = efm_plus::encode_after_sync(&e.bytes[..CORE_BYTES]);
            optics::spectrum(&efm_plus::transitions(&enc.codes), CORE_BYTES as u32 * 16, bit_um, edge_um)
        })
        .collect();
    let lut = crate::ecma267::build_scrambler_lut();
    let enc_p = efm_plus::encode_after_sync(&lut[0][..1024]);
    specs.push(optics::spectrum(&efm_plus::transitions(&enc_p.codes), 1024 * 16, bit_um, edge_um));
    specs
}

#[derive(Clone, Copy)]
enum SolverKind {
    /// Exact production `turntable::solve_colour_cell`: Y row + sqrt(chroma)*(C - Y) rows with PLAIN_LEAK.
    TurntableChromaSplit,
    /// `design::solve` style: Y row + sqrt(chroma)*C rows with PLAIN_LEAK.
    DirectRgb,
}

fn solve_colour_cell_sim(
    x: f64,
    y: f64,
    srgb: [u8; 3],
    exposure: f64,
    chroma: f64,
    plain_leak: f64,
    poses: &[([f64; 3], [f64; 3])],
    resp: &Responses,
    kind: SolverKind,
) -> Vec<f64> {
    let k = resp.options;
    let plain = k - 1;
    let target_lin = [srgb_to_linear(srgb[0]), srgb_to_linear(srgb[1]), srgb_to_linear(srgb[2])];
    let target_luma = luma_f64(target_lin);
    let t = target_luma * exposure;
    let colour = chroma.max(0.0).sqrt();

    let (mut g, mut h) = (vec![0.0f64; k * k], vec![0.0f64; k]);
    let mut row = vec![0.0f64; k];
    let mut add = |row: &[f64], b: f64| {
        for p in 0..k {
            h[p] += row[p] * b;
            let (a, g_slice) = (row[p], &mut g[p * k + p..(p + 1) * k]);
            for (gv, rv) in g_slice.iter_mut().zip(&row[p..]) {
                *gv += a * rv;
            }
        }
    };

    for &(eye, lamp) in poses {
        let (gt, gr) = g_at(&Scene { light_mm: lamp, camera_mm: eye, ..Default::default() }, x, y);
        let cols: Vec<[f32; 3]> = (0..k).map(|j| resp.at(j, gt, gr)).collect();
        let plain_y = luma_f32(cols[plain]);
        for j in 0..k {
            row[j] = (1.0 - plain_leak) * luma_f32(cols[j]);
        }
        add(&row, (t - plain_leak * plain_y).max(0.0));
        if colour > 0.0 && t > 1e-6 {
            match kind {
                SolverKind::TurntableChromaSplit => {
                    for ch in 0..3 {
                        for j in 0..k {
                            row[j] = colour * (1.0 - plain_leak) * (cols[j][ch] as f64 - luma_f32(cols[j]));
                        }
                        let target_chroma = (target_lin[ch] - target_luma) * exposure;
                        add(&row, colour * (target_chroma - plain_leak * (cols[plain][ch] as f64 - plain_y)));
                    }
                }
                SolverKind::DirectRgb => {
                    for ch in 0..3 {
                        for j in 0..k {
                            row[j] = colour * (1.0 - plain_leak) * cols[j][ch] as f64;
                        }
                        let target_ch = target_lin[ch] * exposure;
                        add(&row, colour * (target_ch - plain_leak * cols[plain][ch] as f64).max(0.0));
                    }
                }
            }
        }
    }

    for p in 0..k {
        for q in 0..p {
            g[p * k + q] = g[q * k + p];
        }
    }
    solve_simplex_qp(&g, &h, k)
}

fn eval_cell(
    x: f64,
    y: f64,
    w: &[f64],
    plain_leak: f64,
    eye: [f64; 3],
    lamp: [f64; 3],
    resp: &Responses,
) -> [f64; 3] {
    let k = resp.options;
    let plain = k - 1;
    let (gt, gr) = g_at(&Scene { light_mm: lamp, camera_mm: eye, ..Default::default() }, x, y);
    let pl = resp.at(plain, gt, gr);
    let mut rgb = [0.0f64; 3];
    for (j, &wj) in w.iter().enumerate() {
        if wj > 0.0 {
            let c = resp.at(j, gt, gr);
            rgb[0] += wj * c[0] as f64;
            rgb[1] += wj * c[1] as f64;
            rgb[2] += wj * c[2] as f64;
        }
    }
    for ch in 0..3 {
        rgb[ch] = (1.0 - plain_leak) * rgb[ch] + plain_leak * pl[ch] as f64;
    }
    rgb
}

/// Build a set of sample points on a 30-deg wedge around `axis_deg` clockwise from 12 o'clock.
fn wedge_points(axis_deg: f64) -> Vec<(f64, f64)> {
    let axis = axis_deg.to_radians();
    let mut pts = Vec::new();
    for &r in &[28.0_f64, 34.0, 41.0, 48.0, 54.0] {
        for &rel_deg in &[-12.0_f64, -6.0, 0.0, 6.0, 12.0] {
            let th = axis + rel_deg.to_radians();
            pts.push((r * th.sin(), -r * th.cos()));
        }
    }
    pts
}

fn poses_for(distance_mm: f64, lamp_scene: [f64; 3], eye_half_mm: f64, n_views: usize, angle_deg: f64) -> Vec<([f64; 3], [f64; 3])> {
    let opts = Options { distance_mm, ..Default::default() };
    let ang = angle_deg.to_radians();
    if n_views <= 1 || eye_half_mm <= 0.0 {
        vec![eye_and_lamp(&opts, lamp_scene, 0.0, ang)]
    } else {
        (0..n_views)
            .map(|i| eye_and_lamp(&opts, lamp_scene, eye_half_mm * (2.0 * i as f64 / (n_views - 1) as f64 - 1.0), ang))
            .collect()
    }
}

#[derive(Default, Clone, Debug)]
struct Metrics {
    mean_y: f64,
    white_y: f64,
    rgb_y: f64,
    black_y: f64,
    contrast: f64,
    mean_de_abs: f64,
    mean_de_rel: f64,
    mean_dh_deg: f64,
    chroma_ratio: f64,
    neutral_c: f64,
    mean_gt: f64,
    mean_gr: f64,
    eye_dgt: f64,
}

fn run_colorchecker_eval(
    pts: &[(f64, f64)],
    solve_poses: &[([f64; 3], [f64; 3])],
    eval_poses: &[([f64; 3], [f64; 3])],
    solve_resp: &Responses,
    eval_resp: &Responses,
    exposure: f64,
    chroma: f64,
    plain_leak: f64,
    kind: SolverKind,
) -> Metrics {
    // Evaluate all 24 patches across all points (each point tests all 24 patches so geometry is uniform across patches!).
    let patch_lin: [[f64; 3]; 24] = std::array::from_fn(|p| {
        let s = PATCHES[p].srgb;
        [srgb_to_linear(s[0]), srgb_to_linear(s[1]), srgb_to_linear(s[2])]
    });

    // Geometry stats
    let mut sum_gt = 0.0;
    let mut sum_gr = 0.0;
    let mut sum_dgt = 0.0;
    for &(x, y) in pts {
        let (e_mid, l_mid) = eval_poses[eval_poses.len() / 2];
        let (gt, gr) = g_at(&Scene { light_mm: l_mid, camera_mm: e_mid, ..Default::default() }, x, y);
        sum_gt += gt.abs();
        sum_gr += gr.abs();
        let (e0, l0) = eval_poses[0];
        let (e1, l1) = eval_poses[eval_poses.len() - 1];
        let g0 = g_at(&Scene { light_mm: l0, camera_mm: e0, ..Default::default() }, x, y).0;
        let g1 = g_at(&Scene { light_mm: l1, camera_mm: e1, ..Default::default() }, x, y).0;
        sum_dgt += (g0 - g1).abs();
    }

    // Solve weights per (point, patch) and also pure black [0,0,0] for true contrast ratio.
    let results: Vec<([f64; 3], [f64; 3], usize)> = pts
        .par_iter()
        .flat_map_iter(|&(x, y)| {
            let mut out = Vec::with_capacity(25);
            for p in 0..24 {
                let w = solve_colour_cell_sim(x, y, PATCHES[p].srgb, exposure, chroma, plain_leak, solve_poses, solve_resp, kind);
                for &(eye, lamp) in eval_poses {
                    let ach = eval_cell(x, y, &w, plain_leak, eye, lamp, eval_resp);
                    out.push((ach, patch_lin[p], p));
                }
            }
            // Pure black [0, 0, 0]
            let wb = solve_colour_cell_sim(x, y, [0, 0, 0], exposure, chroma, plain_leak, solve_poses, solve_resp, kind);
            for &(eye, lamp) in eval_poses {
                let ach = eval_cell(x, y, &wb, plain_leak, eye, lamp, eval_resp);
                out.push((ach, [0.0; 3], 24));
            }
            out
        })
        .collect();

    let mut sum_y = 0.0_f64;
    let mut cnt_24 = 0.0_f64;
    let mut white_y_sum = 0.0_f64;
    let mut white_cnt = 0.0_f64;
    let mut rgb_y_sum = 0.0_f64;
    let mut rgb_cnt = 0.0_f64;
    let mut black_y_sum = 0.0_f64;
    let mut black_cnt = 0.0_f64;

    for &(ach, _, p) in &results {
        let y = luma_f64(ach);
        if p < 24 {
            sum_y += y;
            cnt_24 += 1.0;
        }
        if p == 18 {
            white_y_sum += y;
            white_cnt += 1.0;
        }
        if p == 12 || p == 13 || p == 14 {
            rgb_y_sum += y;
            rgb_cnt += 1.0;
        }
        if p == 24 {
            black_y_sum += y;
            black_cnt += 1.0;
        }
    }

    let white_y = white_y_sum / white_cnt.max(1.0);
    let black_y = black_y_sum / black_cnt.max(1.0);
    // White 9.5 linear luminance is ~0.896; scale achieved RGB so white_y matches 0.896 for exposure-adapted dE_rel.
    let white_tgt_y = luma_f64(patch_lin[18]);
    let adapt_ref = (white_y / white_tgt_y).max(1e-6);

    let mut de_abs_sum = 0.0_f64;
    let mut de_rel_sum = 0.0_f64;
    let mut dh_sum = 0.0_f64;
    let mut dh_cnt = 0.0_f64;
    let mut c_ach_sum = 0.0_f64;
    let mut c_tgt_sum = 0.0_f64;
    let mut neut_c_sum = 0.0_f64;
    let mut neut_cnt = 0.0_f64;

    for &(ach, tgt_unit, p) in &results {
        if p >= 24 {
            continue;
        }
        let tgt_exp = [tgt_unit[0] * exposure, tgt_unit[1] * exposure, tgt_unit[2] * exposure];
        let lab_tgt = linear_srgb_to_lab(tgt_exp, exposure);
        let lab_abs = linear_srgb_to_lab(ach, exposure);
        let lab_rel = linear_srgb_to_lab(ach, adapt_ref);
        de_abs_sum += delta_e76(lab_abs, lab_tgt);
        de_rel_sum += delta_e76(lab_rel, lab_tgt);
        if p < 18 {
            dh_sum += hue_error_deg(lab_rel, lab_tgt);
            dh_cnt += 1.0;
            c_ach_sum += lab_rel[1].hypot(lab_rel[2]);
            c_tgt_sum += lab_tgt[1].hypot(lab_tgt[2]);
        } else {
            neut_c_sum += lab_rel[1].hypot(lab_rel[2]);
            neut_cnt += 1.0;
        }
    }

    Metrics {
        mean_y: sum_y / cnt_24.max(1.0),
        white_y,
        rgb_y: rgb_y_sum / rgb_cnt.max(1.0),
        black_y,
        contrast: white_y / black_y.max(1e-6),
        mean_de_abs: de_abs_sum / cnt_24.max(1.0),
        mean_de_rel: de_rel_sum / cnt_24.max(1.0),
        mean_dh_deg: dh_sum / dh_cnt.max(1.0),
        chroma_ratio: c_ach_sum / c_tgt_sum.max(1e-6),
        neutral_c: neut_c_sum / neut_cnt.max(1.0),
        mean_gt: sum_gt / pts.len() as f64,
        mean_gr: sum_gr / pts.len() as f64,
        eye_dgt: sum_dgt / pts.len() as f64,
    }
}

/// Enumerate choice-free EFM+ periodic cycles of length 1..=3 bytes starting from (State 1, tz 0)
/// and returning to (State 1, tz 0), then select the strongest spectral-peak entry per 0.02 /um bin.
fn build_dense_efm_codebook(bit_um: f64) -> Codebook {
    // Build transition table for choice-free edges (b >= 88, no S1/S4 alt allowed).
    // State index: (s in 1..=4, tz in 0..=10)
    let mut edges: HashMap<(u8, u32), Vec<(u8, u8, u32)>> = HashMap::new();
    for s in 1..=4u8 {
        for tz in 0..=10u32 {
            let mut list = Vec::new();
            for b in 88u8..=255u8 {
                let (c, ns) = efm_plus::main_code(b, s);
                if s == 1 || s == 4 {
                    let alt = efm_plus::main_code(b, 5 - s).0;
                    let z = tz + alt.leading_zeros();
                    if (2..=10).contains(&z) {
                        continue;
                    }
                }
                let ntz = c.trailing_zeros();
                list.push((b, ns, ntz));
            }
            edges.insert((s, tz), list);
        }
    }

    let start = (1u8, 0u32);
    let mut motifs: Vec<Vec<u8>> = Vec::new();
    // Length 1, 2, 3 cycles returning to (1, 0)
    if let Some(e1) = edges.get(&start) {
        for &(b1, s1, tz1) in e1 {
            if (s1, tz1) == start {
                motifs.push(vec![b1]);
            }
            if let Some(e2) = edges.get(&(s1, tz1)) {
                for &(b2, s2, tz2) in e2 {
                    if (s2, tz2) == start {
                        motifs.push(vec![b1, b2]);
                    }
                    if let Some(e3) = edges.get(&(s2, tz2)) {
                        for &(b3, s3, tz3) in e3 {
                            if (s3, tz3) == start {
                                motifs.push(vec![b1, b2, b3]);
                            }
                        }
                    }
                }
            }
        }
    }
    println!("  [S4 graph search] found {} choice-free 1..3-byte cycles returning to (S1, tz=0)", motifs.len());

    // Score each cycle by peak spectral power S(f0) and purity on 81 bytes, keeping DSV <= 60.
    // Bin by f0 in 0.02 /um steps across 0.40..1.30 /um; keep the highest-peak-power entry per bin.
    let scored: Vec<(i32, f64, f64, i32, Vec<u8>)> = motifs
        .par_iter()
        .filter_map(|m| {
            let bytes: Vec<u8> = (0..ENTRY_BYTES).map(|i| m[i % m.len()]).collect();
            let enc = efm_plus::encode_after_sync(&bytes);
            if !enc.choices.is_empty() || !efm_plus::rll_ok(&enc.codes) {
                return None;
            }
            let (_, dsv_peak) = efm_plus::dsv(&efm_plus::nrzi(&enc.codes));
            if dsv_peak > 60 {
                return None;
            }
            let spec = optics::spectrum(&efm_plus::transitions(&enc.codes[..CORE_BYTES]), CORE_BYTES as u32 * 16, bit_um, 0.0);
            let mut best_k = 0usize;
            let mut best_p = 0.0f32;
            let mut total = 0.0f64;
            for (k, &v) in spec.s.iter().enumerate() {
                let f = k as f64 * spec.df;
                if (0.15..=3.5).contains(&f) {
                    total += v as f64;
                    if v > best_p {
                        best_p = v;
                        best_k = k;
                    }
                }
            }
            let f0 = best_k as f64 * spec.df;
            if !(0.40..=1.35).contains(&f0) {
                return None;
            }
            let mut inside = 0.0f64;
            for (k, &v) in spec.s.iter().enumerate() {
                let f = k as f64 * spec.df;
                if (f - f0).abs() <= 0.03 {
                    inside += v as f64;
                }
            }
            let purity = inside / total.max(1e-12);
            if purity < 0.45 {
                return None;
            }
            let bin = (f0 / 0.015).round() as i32;
            Some((bin, best_p as f64, purity, dsv_peak, bytes))
        })
        .collect();

    let mut best_by_bin: BTreeMap<i32, (f64, f64, i32, Vec<u8>)> = BTreeMap::new();
    for (bin, peak_p, purity, dsv_peak, bytes) in scored {
        let entry = best_by_bin.entry(bin).or_insert((0.0, 0.0, 0, Vec::new()));
        if peak_p > entry.0 {
            *entry = (peak_p, purity, dsv_peak, bytes);
        }
    }

    let entries: Vec<Entry> = best_by_bin
        .into_iter()
        .map(|(bin, (_p, purity, dsv_peak, bytes))| Entry {
            bytes,
            f0: bin as f64 * 0.015,
            purity,
            dsv_peak,
        })
        .collect();
    println!("  [S4 graph search] kept {} dense optimal choice-free periodic entries (0.015 /um bins):", entries.len());
    println!("  | f0 (/um) | purity | dsv | motif (first 6B) | norm_peak_Y (approx) |");
    println!("  |---:|---:|---:|---|---:|");
    for e in &entries {
        let enc = efm_plus::encode_after_sync(&e.bytes[..CORE_BYTES]);
        let sp = optics::spectrum(&efm_plus::transitions(&enc.codes), CORE_BYTES as u32 * 16, bit_um, 0.0);
        let pk = sp.s.iter().copied().fold(0.0f32, f32::max);
        println!(
            "  | {:.3} | {:.3} | {:2} | {:02X?} | {:.2} (raw S) |",
            e.f0, e.purity, e.dsv_peak, &e.bytes[..6], pk
        );
    }
    Codebook { bit_um, entries }
}

/// Ideal DVD RLL(2,10) 3T..11T binary square-wave spectra (physical upper bound without EFM+ coding limits).
fn build_ideal_rll_spectra(bit_um: f64, edge_um: f64) -> Vec<Spectrum> {
    let len_bits = CORE_BYTES as u32 * 16; // 1296 channel bits
    let mut specs = Vec::new();
    // Symmetric and near-symmetric runs (aT mark, bT space) for a, b in 3..=11, |a-b| <= 1
    // Covers periods 6T (1.250 /um) down to 22T (0.341 /um), plus 2-period rational blends for dense coverage.
    let mut patterns: Vec<Vec<u32>> = Vec::new();
    for a in 3..=11u32 {
        patterns.push(vec![a, a]);
        if a < 11 {
            patterns.push(vec![a, a + 1]);
            patterns.push(vec![a, a, a, a + 1]);
            patterns.push(vec![a, a + 1, a + 1, a + 1]);
        }
    }
    for pat in patterns {
        let mut trans = Vec::new();
        let mut pos = 0u32;
        let mut idx = 0usize;
        while pos < len_bits {
            trans.push(pos);
            pos += pat[idx % pat.len()];
            idx += 1;
        }
        specs.push(optics::spectrum(&trans, len_bits, bit_um, edge_um));
    }
    // Append plain spectrum as last option
    let lut = crate::ecma267::build_scrambler_lut();
    let enc_p = efm_plus::encode_after_sync(&lut[0][..1024]);
    specs.push(optics::spectrum(&efm_plus::transitions(&enc_p.codes), 1024 * 16, bit_um, edge_um));
    specs
}

#[test]
#[ignore]
fn colour_quality_study() {
    let preset = reference_preset();
    let bit_um = preset.channel_bit_length_nm * 1e-3;
    let shared = shared_codebook(bit_um);
    let (cb, resp) = (&shared.0, &shared.1);
    let swatch = swatch_codebook(bit_um);
    let n_swatch = swatch.entries.len();

    // Compute exact reference peak used by design::shared_codebook on our 5nm grid
    let base_specs = codebook_specs(cb, bit_um, 0.0);
    let (resp_base, ref_peak) = build_responses_from_specs(
        &base_specs,
        n_swatch,
        DEFAULT_SOURCE_BLUR,
        DEFAULT_SIGMA_R,
        CustomIllum::FlatWhite,
        None,
    );

    println!("\n======================================================================");
    println!("S0: PHYSICS & CODEBOOK AUDIT (bit_um = {:.4}, options = {})", bit_um, resp.options);
    println!("======================================================================");
    let main_bits = 2048 * 16;
    let total_bits = SECTOR_CHANNEL_BITS;
    let leak_exact = 1.0 - main_bits as f64 / total_bits as f64;
    let slots = frame_slots();
    let frame0_bytes = slots[0].len;
    let sync_frame_mm = FRAME_BITS as f64 * bit_um * 1e-3;
    let avg_slot_spacing_mm = (SECTOR_CHANNEL_BITS as f64 * bit_um * 1e-3) / slots.len() as f64;
    println!(
        "Sector layout: {} sync frames x {} bits = {} channel bits; main data = {} bits (controlled {:.2}%, PLAIN_LEAK = {:.2}%).",
        FRAMES_PER_SECTOR, FRAME_BITS, total_bits, main_bits, (1.0 - leak_exact) * 100.0, leak_exact * 100.0
    );
    println!(
        "Uncontrolled Frame 0 (not after_sync, follows 12B header): {} bytes = {:.2}% of main data ({:.2}% of sector).",
        frame0_bytes,
        frame0_bytes as f64 / 2048.0 * 100.0,
        (frame0_bytes * 16) as f64 / total_bits as f64 * 100.0
    );
    println!(
        "Track geometry: sync frame = {:.4} mm, mean main-slot spacing = {:.4} mm, pitch = {:.4} um, rms_residual = {:.3} deg ({:.3} mm at r=41mm).",
        sync_frame_mm,
        avg_slot_spacing_mm,
        preset.base_pitch_um,
        preset.rms_residual_deg,
        41.0 * preset.rms_residual_deg.to_radians()
    );

    // Groove rainbow peak vs marks peak in HoloPreview
    let mut groove_max_y = 0.0f64;
    let mut groove_max_rgb = [0.0f32; 3];
    for i in 0..512 {
        let gr = i as f64 / 511.0 * G_MAX;
        let g = groove_rainbow(gr, preset.base_pitch_um);
        let y = luma_f32(g);
        if y > groove_max_y {
            groove_max_y = y;
            groove_max_rgb = g;
        }
    }
    let mut swatch_max_y = 0.0f64;
    let mut periodic_max_y = 0.0f64;
    for j in 0..n_swatch {
        for &c in &resp.rgb[j] {
            swatch_max_y = swatch_max_y.max(luma_f32(c));
        }
    }
    for j in n_swatch..cb.entries.len() {
        for &c in &resp.rgb[j] {
            periodic_max_y = periodic_max_y.max(luma_f32(c));
        }
    }
    println!(
        "Preview normalization: ref_peak (raw S integral) = {:.6}; swatch max Y = {:.3}, periodic max Y = {:.3}, groove_rainbow max Y = {:.3} (RGB = [{:.3}, {:.3}, {:.3}]).",
        ref_peak, swatch_max_y, periodic_max_y, groove_max_y, groove_max_rgb[0], groove_max_rgb[1], groove_max_rgb[2]
    );

    // Codebook entry summary table
    println!("\n| idx | kind | f0 (/um) | purity | dsv | duty | raw_peak_S | norm_peak_Y (gr=0) | gt@B(460) | gt@G(540) | gt@R(620) |");
    println!("|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|");
    for (j, e) in cb.entries.iter().enumerate() {
        let kind = if j < n_swatch { "SA" } else { "Periodic" };
        let enc = efm_plus::encode_after_sync(&e.bytes[..CORE_BYTES]);
        let lv = efm_plus::nrzi(&enc.codes);
        let duty = lv.iter().filter(|&&b| b).count() as f64 / lv.len() as f64;
        let spec = entry_spectrum(&e.bytes, bit_um);
        let raw_peak = spec.s.iter().copied().fold(0.0f32, f32::max);
        let norm_peak_y = (0..resp.gt_bins)
            .map(|it| luma_f32(resp.rgb[j][it * resp.gr_bins]))
            .fold(0.0f64, f64::max);
        println!(
            "| {:2} | {:8} | {:.3} | {:.3} | {:2} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} |",
            j, kind, e.f0, e.purity, e.dsv_peak, duty, raw_peak, norm_peak_y,
            e.f0 * 0.46, e.f0 * 0.54, e.f0 * 0.62
        );
    }
    let plain_idx = cb.entries.len();
    let plain_spec = plain_spectrum(bit_um);
    let plain_peak_y = (0..resp.gt_bins)
        .map(|it| luma_f32(resp.rgb[plain_idx][it * resp.gr_bins]))
        .fold(0.0f64, f64::max);
    println!(
        "| {:2} | Plain    | broadband | - | - | ~0.50 | {:.3} | {:.3} | - | - | - |",
        plain_idx,
        plain_spec.s.iter().copied().fold(0.0f32, f32::max),
        plain_peak_y
    );

    // Edge blur (edge_um) physical rolloff on high-frequency entries
    println!("\n### S0b: Thermal/Optical Pit Edge Blur (edge_um) Rolloff (fixed physical scale)");
    println!("| edge_um | MTF@0.47/um | MTF@0.70/um | MTF@0.94/um | MTF@1.17/um | MTF@1.25/um | White Y (3h) | Mean dE_rel | Chroma ratio |");
    println!("|---:|---:|---:|---:|---:|---:|---:|---:|---:|");
    let pts_3h = wedge_points(90.0);
    let far_lamp = [0.0, 150.0, 400.0];
    let poses_3h_2eye = poses_for(350.0, far_lamp, EYE_HALF_MM, COLOUR_VIEWS, 0.0);
    for &edge_um in &[0.0, 0.02, 0.04, 0.06, 0.08, 0.10] {
        let specs_e = codebook_specs(cb, bit_um, edge_um);
        let (resp_e, _) = build_responses_from_specs(
            &specs_e,
            n_swatch,
            DEFAULT_SOURCE_BLUR,
            DEFAULT_SIGMA_R,
            CustomIllum::FlatWhite,
            Some(ref_peak),
        );
        // Solved with ideal edge_um=0 (what the app does), evaluated on real disc with edge_um
        let m = run_colorchecker_eval(
            &pts_3h,
            &poses_3h_2eye,
            &poses_3h_2eye,
            &resp_base,
            &resp_e,
            0.6,
            PICTURE_CHROMA,
            PLAIN_LEAK,
            SolverKind::TurntableChromaSplit,
        );
        let mtf = |f: f64| (-(std::f64::consts::TAU * f * edge_um).powi(2)).exp();
        println!(
            "| {:.2} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:.2} | {:.3} |",
            edge_um, mtf(0.469), mtf(0.703), mtf(0.938), mtf(1.172), mtf(1.250), m.white_y, m.mean_de_rel, m.chroma_ratio
        );
    }

    // =========================================================================
    // S1: Exposure x Chroma Weight Sweep (3 o'clock, Far Lamp [0, 150, 400], 2 eyes)
    // =========================================================================
    println!("\n======================================================================");
    println!("S1: EXPOSURE x CHROMA WEIGHT SWEEP (3 o'clock, lamp=[0,150,400], 2 eyes, PLAIN_LEAK=0.153)");
    println!("======================================================================");
    println!("| solver | exp | chroma | white_Y | mean_Y | rgb_Y | black_Y | contrast | dE_abs | dE_rel | dH_deg | chroma_rat | neut_C* |");
    println!("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|");
    for &exp in &[0.3, 0.6, 0.9, 1.0, 1.2, 1.6, 2.0] {
        for &cw in &[0.0, 0.5, 1.0, 3.0, 9.0, 20.0] {
            let m = run_colorchecker_eval(
                &pts_3h,
                &poses_3h_2eye,
                &poses_3h_2eye,
                resp,
                resp,
                exp,
                cw,
                PLAIN_LEAK,
                SolverKind::TurntableChromaSplit,
            );
            println!(
                "| Split(prod) | {:.1} | {:4.1} | {:.3} | {:.3} | {:.3} | {:.4} | {:6.1} | {:5.2} | {:5.2} | {:5.1} | {:.3} | {:5.2} |",
                exp, cw, m.white_y, m.mean_y, m.rgb_y, m.black_y, m.contrast, m.mean_de_abs, m.mean_de_rel, m.mean_dh_deg, m.chroma_ratio, m.neutral_c
            );
        }
    }
    println!("\n### S1b: DirectRGB solver vs TurntableChromaSplit, and PLAIN_LEAK = 0 vs 0.153");
    println!("| variant | exp | chroma | leak | white_Y | mean_Y | rgb_Y | black_Y | contrast | dE_abs | dE_rel | dH_deg | chroma_rat | neut_C* |");
    println!("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|");
    for &(label, kind, exp, cw, leak) in &[
        ("Prod default", SolverKind::TurntableChromaSplit, 0.6, 9.0, PLAIN_LEAK),
        ("Prod exp=1.2 cw=3", SolverKind::TurntableChromaSplit, 1.2, 3.0, PLAIN_LEAK),
        ("Prod exp=1.2 cw=9", SolverKind::TurntableChromaSplit, 1.2, 9.0, PLAIN_LEAK),
        ("Prod exp=1.6 cw=9", SolverKind::TurntableChromaSplit, 1.6, 9.0, PLAIN_LEAK),
        ("DirectRGB exp=0.6 cw=1", SolverKind::DirectRgb, 0.6, 1.0, PLAIN_LEAK),
        ("DirectRGB exp=0.6 cw=9", SolverKind::DirectRgb, 0.6, 9.0, PLAIN_LEAK),
        ("DirectRGB exp=1.2 cw=3", SolverKind::DirectRgb, 1.2, 3.0, PLAIN_LEAK),
        ("DirectRGB exp=1.2 cw=9", SolverKind::DirectRgb, 1.2, 9.0, PLAIN_LEAK),
        ("NoLeak exp=0.6 cw=9", SolverKind::TurntableChromaSplit, 0.6, 9.0, 0.0),
        ("NoLeak exp=1.2 cw=9", SolverKind::TurntableChromaSplit, 1.2, 9.0, 0.0),
    ] {
        let m = run_colorchecker_eval(&pts_3h, &poses_3h_2eye, &poses_3h_2eye, resp, resp, exp, cw, leak, kind);
        println!(
            "| {} | {:.1} | {:4.1} | {:.3} | {:.3} | {:.3} | {:.3} | {:.4} | {:6.1} | {:5.2} | {:5.2} | {:5.1} | {:.3} | {:5.2} |",
            label, exp, cw, leak, m.white_y, m.mean_y, m.rgb_y, m.black_y, m.contrast, m.mean_de_abs, m.mean_de_rel, m.mean_dh_deg, m.chroma_ratio, m.neutral_c
        );
    }

    // =========================================================================
    // S2: Lamp Presets, Lamp Distance/Height, Eye Distance, Eye Span (2-eye vs 1-eye)
    // =========================================================================
    println!("\n======================================================================");
    println!("S2: LAMP PRESETS, LAMP RADIUS/HEIGHT, EYE DISTANCE & EYE SPAN");
    println!("======================================================================");
    println!("### S2a: UI Lamp Presets & Wedge Positions (exp=0.6 and exp=1.2, cw=9.0)");
    println!("| setup | lamp_mm | wedge | eye_span | mean|gt| | mean|gr| | eye_dgt | white_Y(0.6) | white_Y(1.2) | rgb_Y(1.2) | dE_rel(0.6) | dE_rel(1.2) | dH_deg(1.2) | chroma(1.2) |");
    println!("|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|");
    let pts_12h = wedge_points(0.0);
    let pts_1h30 = wedge_points(45.0);
    let s2a_cases: Vec<(&str, [f64; 3], &str, &[(f64, f64)], f64, usize)> = vec![
        ("held(right) @12h 2-eye", [150.0, 0.0, 400.0], "12h", &pts_12h, EYE_HALF_MM, 5),
        ("held(right) @12h 1-eye", [150.0, 0.0, 400.0], "12h", &pts_12h, 0.0, 1),
        ("held(right) @3h 2-eye", [150.0, 0.0, 400.0], "3h", &pts_3h, EYE_HALF_MM, 5),
        ("far(above) @3h 2-eye", [0.0, 150.0, 400.0], "3h", &pts_3h, EYE_HALF_MM, 5),
        ("far(above) @3h 1-eye", [0.0, 150.0, 400.0], "3h", &pts_3h, 0.0, 1),
        ("far(above) @12h 2-eye", [0.0, 150.0, 400.0], "12h", &pts_12h, EYE_HALF_MM, 5),
        ("farRight @3h 2-eye", [106.1, 106.1, 400.0], "3h", &pts_3h, EYE_HALF_MM, 5),
        ("farRight @12h 2-eye", [106.1, 106.1, 400.0], "12h", &pts_12h, EYE_HALF_MM, 5),
        ("farRight @1:30 2-eye", [106.1, 106.1, 400.0], "1:30", &pts_1h30, EYE_HALF_MM, 5),
        ("diag[210,210,400] @3h", [210.0, 210.0, 400.0], "3h", &pts_3h, EYE_HALF_MM, 5),
        ("far[0,250,400] @3h", [0.0, 250.0, 400.0], "3h", &pts_3h, EYE_HALF_MM, 5),
        ("far[0,180,300] @3h", [0.0, 180.0, 300.0], "3h", &pts_3h, EYE_HALF_MM, 5),
    ];
    for (label, lamp, wname, pts, half_mm, nv) in s2a_cases {
        let poses = poses_for(350.0, lamp, half_mm, nv, 0.0);
        let m06 = run_colorchecker_eval(pts, &poses, &poses, resp, resp, 0.6, PICTURE_CHROMA, PLAIN_LEAK, SolverKind::TurntableChromaSplit);
        let m12 = run_colorchecker_eval(pts, &poses, &poses, resp, resp, 1.2, PICTURE_CHROMA, PLAIN_LEAK, SolverKind::TurntableChromaSplit);
        println!(
            "| {} | [{:.0},{:.0},{:.0}] | {} | {:.0} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:5.2} | {:5.2} | {:5.1} | {:.3} |",
            label, lamp[0], lamp[1], lamp[2], wname, half_mm, m06.mean_gt, m06.mean_gr, m06.eye_dgt,
            m06.white_y, m12.white_y, m12.rgb_y, m06.mean_de_rel, m12.mean_de_rel, m12.mean_dh_deg, m12.chroma_ratio
        );
    }

    println!("\n### S2b: Lamp Radial Offset & Height Sweep (far lamp [0, r_lamp, z_lamp] @ 3h, 2 eyes, exp=1.2, cw=9.0)");
    println!("| r_lamp | z_lamp | angle_deg | mean|gt| | mean|gr| | white_Y | mean_Y | rgb_Y | contrast | dE_abs | dE_rel | dH_deg | chroma_rat |");
    println!("|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|");
    for &z_lamp in &[200.0_f64, 300.0, 400.0, 600.0, 800.0] {
        for &r_lamp in &[100.0_f64, 150.0, 200.0, 250.0, 300.0, 400.0] {
            let ang = (r_lamp / z_lamp).atan().to_degrees();
            if !(14.0..=55.0).contains(&ang) {
                continue;
            }
            let poses = poses_for(350.0, [0.0, r_lamp, z_lamp], EYE_HALF_MM, COLOUR_VIEWS, 0.0);
            let m = run_colorchecker_eval(&pts_3h, &poses, &poses, resp, resp, 1.2, PICTURE_CHROMA, PLAIN_LEAK, SolverKind::TurntableChromaSplit);
            println!(
                "| {:4.0} | {:4.0} | {:5.1} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:6.1} | {:5.2} | {:5.2} | {:5.1} | {:.3} |",
                r_lamp, z_lamp, ang, m.mean_gt, m.mean_gr, m.white_y, m.mean_y, m.rgb_y, m.contrast, m.mean_de_abs, m.mean_de_rel, m.mean_dh_deg, m.chroma_ratio
            );
        }
    }

    println!("\n### S2c: Eye Distance & Eye Span Sweep (far lamp [0, 150, 400] @ 3h vs held [150, 0, 400] @ 12h, exp=1.2, cw=9.0)");
    println!("| region | d_eye_mm | half_span_mm | n_views | mean|gt| | mean|gr| | eye_dgt | white_Y | rgb_Y | dE_rel | dH_deg | chroma_rat |");
    println!("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|");
    for &d_eye in &[200.0, 300.0, 350.0, 500.0, 800.0] {
        let poses = poses_for(d_eye, far_lamp, EYE_HALF_MM, COLOUR_VIEWS, 0.0);
        let m = run_colorchecker_eval(&pts_3h, &poses, &poses, resp, resp, 1.2, PICTURE_CHROMA, PLAIN_LEAK, SolverKind::TurntableChromaSplit);
        println!(
            "| 3h far | {:4.0} | 32 | 5 | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:5.2} | {:5.1} | {:.3} |",
            d_eye, m.mean_gt, m.mean_gr, m.eye_dgt, m.white_y, m.rgb_y, m.mean_de_rel, m.mean_dh_deg, m.chroma_ratio
        );
    }
    for &(region, lamp, pts) in &[("3h far", far_lamp, &pts_3h[..]), ("12h held", [150.0, 0.0, 400.0], &pts_12h[..])] {
        for &(half, nv) in &[(0.0, 1), (16.0, 3), (32.0, 5), (60.0, 7)] {
            let poses = poses_for(350.0, lamp, half, nv, 0.0);
            let m = run_colorchecker_eval(pts, &poses, &poses, resp, resp, 1.2, PICTURE_CHROMA, PLAIN_LEAK, SolverKind::TurntableChromaSplit);
            println!(
                "| {} | 350 | {:2.0} | {} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:5.2} | {:5.1} | {:.3} |",
                region, half, nv, m.mean_gt, m.mean_gr, m.eye_dgt, m.white_y, m.rgb_y, m.mean_de_rel, m.mean_dh_deg, m.chroma_ratio
            );
        }
    }

    // =========================================================================
    // S3: Light Source Angular Size (source_blur) & Illuminant Spectrum
    // =========================================================================
    println!("\n======================================================================");
    println!("S3: LIGHT SOURCE SIZE (source_blur) & ILLUMINANT SPECTRUM (fixed physical scale)");
    println!("======================================================================");
    println!("### S3a: Source Angular Size (solved for default 0.030 vs matched solve, 3h far, exp=1.2, cw=9.0)");
    println!("| sigma_f (/um) | approx_deg | mode | white_Y | mean_Y | rgb_Y | contrast | dE_abs | dE_rel | dH_deg | chroma_rat | neut_C* |");
    println!("|---:|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|");
    for &sb in &[0.005_f64, 0.015, 0.030, 0.060, 0.120, 0.250] {
        // At 550nm, delta_g = sigma_f * 0.55; 1-sigma angle ~= asin(delta_g) deg (half-angle)
        let deg_approx = (sb * 0.55).min(1.0).asin().to_degrees();
        let (resp_sb, _) = build_responses_from_specs(
            &base_specs,
            n_swatch,
            sb,
            DEFAULT_SIGMA_R,
            CustomIllum::FlatWhite,
            Some(ref_peak),
        );
        // Solved with default 0.030, viewed under sb
        let m_mis = run_colorchecker_eval(&pts_3h, &poses_3h_2eye, &poses_3h_2eye, &resp_base, &resp_sb, 1.2, PICTURE_CHROMA, PLAIN_LEAK, SolverKind::TurntableChromaSplit);
        // Solved matched to sb
        let m_mat = run_colorchecker_eval(&pts_3h, &poses_3h_2eye, &poses_3h_2eye, &resp_sb, &resp_sb, 1.2, PICTURE_CHROMA, PLAIN_LEAK, SolverKind::TurntableChromaSplit);
        println!(
            "| {:.3} | {:.2} | solve=0.03 | {:.3} | {:.3} | {:.3} | {:6.1} | {:5.2} | {:5.2} | {:5.1} | {:.3} | {:5.2} |",
            sb, deg_approx, m_mis.white_y, m_mis.mean_y, m_mis.rgb_y, m_mis.contrast, m_mis.mean_de_abs, m_mis.mean_de_rel, m_mis.mean_dh_deg, m_mis.chroma_ratio, m_mis.neutral_c
        );
        println!(
            "| {:.3} | {:.2} | matched    | {:.3} | {:.3} | {:.3} | {:6.1} | {:5.2} | {:5.2} | {:5.1} | {:.3} | {:5.2} |",
            sb, deg_approx, m_mat.white_y, m_mat.mean_y, m_mat.rgb_y, m_mat.contrast, m_mat.mean_de_abs, m_mat.mean_de_rel, m_mat.mean_dh_deg, m_mat.chroma_ratio, m_mat.neutral_c
        );
    }

    println!("\n### S3b: Illuminant Spectrum (solved assuming FlatWhite vs matched illuminant, 3h far, exp=1.2, cw=9.0)");
    println!("| illuminant | mode | white_Y | mean_Y | rgb_Y | dE_rel | dH_deg | chroma_rat | neut_C* |");
    println!("|---|---|---:|---:|---:|---:|---:|---:|---:|");
    for illum in [
        CustomIllum::FlatWhite,
        CustomIllum::D65Sunlight,
        CustomIllum::HighCriLed,
        CustomIllum::PhoneLed,
        CustomIllum::WarmLed3000K,
    ] {
        let (resp_i, _) = build_responses_from_specs(
            &base_specs,
            n_swatch,
            DEFAULT_SOURCE_BLUR,
            DEFAULT_SIGMA_R,
            illum,
            Some(ref_peak),
        );
        let m_mis = run_colorchecker_eval(&pts_3h, &poses_3h_2eye, &poses_3h_2eye, &resp_base, &resp_i, 1.2, PICTURE_CHROMA, PLAIN_LEAK, SolverKind::TurntableChromaSplit);
        let m_mat = run_colorchecker_eval(&pts_3h, &poses_3h_2eye, &poses_3h_2eye, &resp_i, &resp_i, 1.2, PICTURE_CHROMA, PLAIN_LEAK, SolverKind::TurntableChromaSplit);
        println!(
            "| {} | solve=Flat | {:.3} | {:.3} | {:.3} | {:5.2} | {:5.1} | {:.3} | {:5.2} |",
            illum.label(), m_mis.white_y, m_mis.mean_y, m_mis.rgb_y, m_mis.mean_de_rel, m_mis.mean_dh_deg, m_mis.chroma_ratio, m_mis.neutral_c
        );
        println!(
            "| {} | matched    | {:.3} | {:.3} | {:.3} | {:5.2} | {:5.1} | {:.3} | {:5.2} |",
            illum.label(), m_mat.white_y, m_mat.mean_y, m_mat.rgb_y, m_mat.mean_de_rel, m_mat.mean_dh_deg, m_mat.chroma_ratio, m_mat.neutral_c
        );
    }

    // =========================================================================
    // S4: Codebook Comparison (SA 12 vs Periodic 15 vs Current 27 vs Dense EFM+ vs Ideal RLL 3T..11T)
    // =========================================================================
    println!("\n======================================================================");
    println!("S4: CODEBOOK LIMITS (FIXED PHYSICAL SCALE ref_peak = {:.6})", ref_peak);
    println!("======================================================================");
    let dense_efm_cb = build_dense_efm_codebook(bit_um);
    let mut dense_plus_cb = cb.clone();
    dense_plus_cb.entries.extend(dense_efm_cb.entries.clone());

    let sa_only_specs: Vec<Spectrum> = base_specs[..n_swatch]
        .iter()
        .cloned()
        .chain(std::iter::once(base_specs[cb.entries.len()].clone()))
        .collect();
    let per_only_specs: Vec<Spectrum> = base_specs[n_swatch..cb.entries.len()]
        .iter()
        .cloned()
        .chain(std::iter::once(base_specs[cb.entries.len()].clone()))
        .collect();
    let dense_efm_specs = codebook_specs(&dense_efm_cb, bit_um, 0.0);
    let dense_plus_specs = codebook_specs(&dense_plus_cb, bit_um, 0.0);
    let ideal_rll_specs = build_ideal_rll_spectra(bit_um, 0.0);

    let cb_configs: Vec<(&str, &[Spectrum])> = vec![
        ("12 SA (swatch only)", &sa_only_specs),
        ("15 Periodic only", &per_only_specs),
        ("27 Current (12 SA + 15 Per)", &base_specs),
        ("Dense 1..3B Choice-Free EFM+", &dense_efm_specs),
        ("Current + Dense EFM+", &dense_plus_specs),
        ("Ideal RLL(2,10) 3T..11T bound", &ideal_rll_specs),
    ];

    println!("\n| codebook | opts | lamp | exp | white_Y | mean_Y | rgb_Y | contrast | dE_abs | dE_rel | dH_deg | chroma_rat | neut_C* |");
    println!("|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|");
    let poses_3h_opt = poses_for(350.0, [0.0, 200.0, 400.0], EYE_HALF_MM, COLOUR_VIEWS, 0.0);
    for (name, specs) in cb_configs {
        let (r_cb, _) = build_responses_from_specs(
            specs,
            n_swatch,
            DEFAULT_SOURCE_BLUR,
            DEFAULT_SIGMA_R,
            CustomIllum::FlatWhite,
            Some(ref_peak),
        );
        for &(lamp_lbl, poses, exp) in &[
            ("far[0,150,400]", &poses_3h_2eye, 0.6),
            ("far[0,150,400]", &poses_3h_2eye, 1.0),
            ("far[0,150,400]", &poses_3h_2eye, 1.2),
            ("far[0,200,400]", &poses_3h_opt, 1.0),
            ("far[0,200,400]", &poses_3h_opt, 1.2),
        ] {
            let m = run_colorchecker_eval(&pts_3h, poses, poses, &r_cb, &r_cb, exp, PICTURE_CHROMA, PLAIN_LEAK, SolverKind::TurntableChromaSplit);
            println!(
                "| {} | {:3} | {} | {:.1} | {:.3} | {:.3} | {:.3} | {:6.1} | {:5.2} | {:5.2} | {:5.1} | {:.3} | {:5.2} |",
                name, specs.len(), lamp_lbl, exp, m.white_y, m.mean_y, m.rgb_y, m.contrast, m.mean_de_abs, m.mean_de_rel, m.mean_dh_deg, m.chroma_ratio, m.neutral_c
            );
        }
    }

    // =========================================================================
    // S5: Spatial Resolution / Sharpness & Spiral Sync-Frame Multiplexing
    // =========================================================================
    println!("\n======================================================================");
    println!("S5: GRID SIZE vs SYNC-FRAME LENGTH vs SPATIAL SHARPNESS & COLOUR NOISE");
    println!("======================================================================");
    let spiral = Spiral::new(preset.spiral_params()).unwrap();
    let ro = preset.outer_radius_mm;
    let across = 2.0 * ro;
    println!(
        "Disc diameter = {:.2} mm, sync frame = {:.4} mm, radial track pitch = {:.4} um.",
        across, sync_frame_mm, preset.base_pitch_um
    );
    println!("\n### S5a: Cell Geometry vs Grid Size");
    println!("| grid | cell_mm | tracks/cell (radial) | sync_frames/cell (along) | total_slots/cell | 3-entry mix std_err |");
    println!("|---:|---:|---:|---:|---:|---:|");
    for &grid in &[128usize, 256, 512, 1024] {
        let cell_mm = across / grid as f64;
        let tracks_per_cell = cell_mm / (preset.base_pitch_um * 1e-3);
        let frames_along = cell_mm / avg_slot_spacing_mm;
        let total_slots = tracks_per_cell * frames_along;
        // Binomial std err for p=1/3 over N independent slots
        let se = ((1.0 / 3.0) * (2.0 / 3.0) / total_slots).sqrt();
        println!(
            "| {:4} | {:.4} | {:6.1} | {:.2} | {:7.1} | {:.2}% |",
            grid, cell_mm, tracks_per_cell, frames_along, total_slots, se * 100.0
        );
    }

    // Simulate real spiral sync-frame placement around 3 o'clock patch: x in [39, 43] mm, y in [-2, +2] mm.
    // Measure actual MTF for radial stripes (varying along x, perpendicular to vertical tracks at 3h)
    // and tangential stripes (varying along y, parallel to vertical tracks at 3h).
    let lba_lo = spiral.lba_at_radius(38.5);
    let lba_hi = spiral.lba_at_radius(43.5);
    let mut patch_slots: Vec<(u64, f64, f64, f64, f64)> = Vec::new(); // (id, x0, y0, x1, y1)
    for lba in lba_lo..lba_hi {
        for (si, sl) in slots.iter().enumerate() {
            let b0 = lba as f64 * SECTOR_CHANNEL_BITS as f64 + main_byte_bit(sl.first) as f64;
            let b1 = b0 + sl.len as f64 * 16.0;
            let bm = 0.5 * (b0 + b1);
            let (rm, thm) = spiral.locate(bm);
            let (xm, ym) = (rm * thm.cos(), rm * thm.sin());
            if (39.0..=43.0).contains(&xm) && (-2.0..=2.0).contains(&ym) {
                let (r0, t0) = spiral.locate(b0);
                let (r1, t1) = spiral.locate(b1);
                patch_slots.push((
                    lba as u64 * 32 + si as u64,
                    r0 * t0.cos(),
                    r0 * t0.sin(),
                    r1 * t1.cos(),
                    r1 * t1.sin(),
                ));
            }
        }
    }
    println!(
        "\n### S5b: Real-Spiral Stripe MTF at 3 o'clock (4x4 mm patch, {} actual sync frames)",
        patch_slots.len()
    );
    println!("| grid | period_mm | radial_MTF (across track) | tangential_MTF (along track) | note |");
    println!("|---:|---:|---:|---:|---|");
    // Evaluate stripe modulation by rasterizing each actual sync frame (finite length along track) onto a 20 um grid!
    const FINE_STEP: f64 = 0.02; // 20 um
    const FINE_N: usize = 200;   // 4 mm / 0.02 mm
    for &grid in &[128usize, 256, 512, 1024] {
        let cell_mm = across / grid as f64;
        for &period_mm in &[0.25_f64, 0.50, 1.00, 2.00] {
            let eval_dir = |tangential: bool| -> f64 {
                let mut sum_val = vec![0.0f64; FINE_N];
                let mut cnt_val = vec![0.0f64; FINE_N];
                for &(_id, x0, y0, x1, y1) in &patch_slots {
                    let xm = 0.5 * (x0 + x1);
                    let ym = 0.5 * (y0 + y1);
                    // Quantize midpoint to solve grid cell center (exactly as Solved::cell does)
                    let cx = (((xm / across + 0.5) * grid as f64).floor() + 0.5) / grid as f64 * across - ro;
                    let cy = (((ym / across + 0.5) * grid as f64).floor() + 0.5) / grid as f64 * across - ro;
                    let coord = if tangential { cy } else { cx };
                    // Square wave stripe pattern: +1 / 0
                    let target = if (coord / period_mm).rem_euclid(1.0) < 0.5 { 1.0 } else { 0.0 };
                    // Deposit constant value along the actual physical sync-frame segment [p0, p1]
                    const SEG_STEPS: usize = 10;
                    for s in 0..SEG_STEPS {
                        let t = (s as f64 + 0.5) / SEG_STEPS as f64;
                        let px = x0 + (x1 - x0) * t;
                        let py = y0 + (y1 - y0) * t;
                        let pcoord = if tangential { py + 2.0 } else { px - 39.0 };
                        let bin = (pcoord / FINE_STEP) as isize;
                        if bin >= 0 && (bin as usize) < FINE_N {
                            sum_val[bin as usize] += target;
                            cnt_val[bin as usize] += 1.0;
                        }
                    }
                }
                // Compute fundamental cosine correlation (MTF of square wave normalized to ideal 2/pi -> 1.0)
                let (mut c_sum, mut s_sum, mut n_ok) = (0.0_f64, 0.0_f64, 0.0_f64);
                for i in 20..(FINE_N - 20) {
                    if cnt_val[i] > 0.0 {
                        let v = sum_val[i] / cnt_val[i];
                        let pos = (i as f64 + 0.5) * FINE_STEP + if tangential { -2.0 } else { 39.0 };
                        let ph = std::f64::consts::TAU * pos / period_mm;
                        c_sum += v * ph.cos();
                        s_sum += v * ph.sin();
                        n_ok += 1.0;
                    }
                }
                // Ideal 0/1 square wave has fundamental amplitude 2/pi -> (2/n) * sqrt(c^2+s^2) / (2/pi) = pi/n * sqrt(...)
                let amp = (2.0 / n_ok.max(1.0)) * c_sum.hypot(s_sum);
                (amp / (2.0 / std::f64::consts::PI)).min(1.0)
            };
            let mtf_r = eval_dir(false);
            let mtf_t = eval_dir(true);
            let note = if period_mm < 2.0 * cell_mm {
                "below Nyquist"
            } else if period_mm < 2.0 * sync_frame_mm {
                "sync-frame limited"
            } else {
                "resolved"
            };
            println!("| {:4} | {:.2} | {:.3} | {:.3} | {} |", grid, period_mm, mtf_r, mtf_t, note);
        }
    }

    // =========================================================================
    // S6: Pose Misalignment Sensitivity (what happens when holding a real disc)
    // =========================================================================
    println!("\n======================================================================");
    println!("S6: REAL-WORLD VIEWING SENSITIVITY (3h far [0,150,400], exp=1.2, cw=9.0)");
    println!("======================================================================");
    println!("| perturbation | mean|gt| | mean|gr| | white_Y | rgb_Y | dE_abs | dE_rel | dH_deg | chroma_rat |");
    println!("|---|---:|---:|---:|---:|---:|---:|---:|---:|");
    let pert_cases: Vec<(&str, Vec<([f64; 3], [f64; 3])>)> = vec![
        ("Nominal (0 deg, lamp [0,150,400])", poses_for(350.0, far_lamp, EYE_HALF_MM, 5, 0.0)),
        ("Disc rotated +5 deg", poses_for(350.0, far_lamp, EYE_HALF_MM, 5, 5.0)),
        ("Disc rotated +10 deg", poses_for(350.0, far_lamp, EYE_HALF_MM, 5, 10.0)),
        ("Disc rotated +15 deg", poses_for(350.0, far_lamp, EYE_HALF_MM, 5, 15.0)),
        ("Lamp y=100 (-50 mm closer to center)", poses_for(350.0, [0.0, 100.0, 400.0], EYE_HALF_MM, 5, 0.0)),
        ("Lamp y=200 (+50 mm further up)", poses_for(350.0, [0.0, 200.0, 400.0], EYE_HALF_MM, 5, 0.0)),
        ("Lamp z=300 (-100 mm lower)", poses_for(350.0, [0.0, 150.0, 300.0], EYE_HALF_MM, 5, 0.0)),
        ("Lamp z=550 (+150 mm higher)", poses_for(350.0, [0.0, 150.0, 550.0], EYE_HALF_MM, 5, 0.0)),
        ("Lamp sideways drift x=+80 mm", poses_for(350.0, [80.0, 150.0, 400.0], EYE_HALF_MM, 5, 0.0)),
        ("Eye vertical shift hy=+50 mm", {
            let lamp_d = scene_to_disc(far_lamp);
            vec![([-32.0, -50.0, 350.0], lamp_d), ([0.0, -50.0, 350.0], lamp_d), ([32.0, -50.0, 350.0], lamp_d)]
        }),
        ("Eye vertical shift hy=-50 mm", {
            let lamp_d = scene_to_disc(far_lamp);
            vec![([-32.0, 50.0, 350.0], lamp_d), ([0.0, 50.0, 350.0], lamp_d), ([32.0, 50.0, 350.0], lamp_d)]
        }),
        ("Disc tilted 5 deg toward viewer (pitch)", {
            let a = 5.0_f64.to_radians();
            let (s, c) = a.sin_cos();
            let pitch = |p: [f64; 3]| [p[0], p[1] * c - p[2] * s, p[1] * s + p[2] * c];
            let lamp_d = pitch(scene_to_disc(far_lamp));
            [-32.0, 0.0, 32.0].into_iter().map(|hx| (pitch([hx, 0.0, 350.0]), lamp_d)).collect()
        }),
    ];
    for (label, eval_p) in pert_cases {
        let m = run_colorchecker_eval(&pts_3h, &poses_3h_2eye, &eval_p, resp, resp, 1.2, PICTURE_CHROMA, PLAIN_LEAK, SolverKind::TurntableChromaSplit);
        println!(
            "| {} | {:.3} | {:.3} | {:.3} | {:.3} | {:5.2} | {:5.2} | {:5.1} | {:.3} |",
            label, m.mean_gt, m.mean_gr, m.white_y, m.rgb_y, m.mean_de_abs, m.mean_de_rel, m.mean_dh_deg, m.chroma_ratio
        );
    }
    // S0c: Physical diffraction efficiency & groove-vs-marks solid-angle dilution estimate
    println!("\n### S0c: Physical Diffraction Efficiency Audit (Parseval / 1D vs 2D Grating)");
    // For a 0/1 square wave of duty 0.5, total AC variance is 0.25; +1 order carries 1/pi^2 = 0.10132 of incident power (for |Delta r|=1).
    // Check integral_0^F_MAX 2 * S(f) df for [0x83] (idx 12, 8T+8T) and Plain (idx 27).
    for &(idx, lbl) in &[(12usize, "[0x83] 8T+8T (0.469/um)"), (16, "[0xFD] 6T-5T-5T (0.703/um)"), (20, "[0x6F] (0.938/um)"), (24, "[0xA7] (1.172/um)"), (27, "Plain data")] {
        let sp = &base_specs[idx];
        let total_ac_2sided: f64 = sp.s.iter().map(|&v| v as f64).sum::<f64>() * sp.df * 2.0;
        let peak_f = sp.s.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(k, _)| k as f64 * sp.df).unwrap_or(0.0);
        // Integral inside peak +- 0.04 /um (one side, i.e., +1 order only)
        let order1: f64 = sp
            .s
            .iter()
            .enumerate()
            .filter(|(k, _)| (*k as f64 * sp.df - peak_f).abs() <= 0.04)
            .map(|(_, &v)| v as f64)
            .sum::<f64>()
            * sp.df;
        println!(
            "  {:28}: peak_f={:.3}/um, +1_order_power={:.4} (of ideal 0.25 AC = {:.1}%), total_AC_2sided={:.4}",
            lbl, peak_f, order1, order1 / 0.25 * 100.0, total_ac_2sided
        );
    }
    // Solid-angle dilution ratio: groove radial Gaussian width sigma_g_groove = GROOVE_SOURCE = 0.017 (in g_r)
    // vs incoherent marks radial Gaussian width sigma_g_marks = sigma_r * lam = 1.0 * 0.55 = 0.55 (in g_r)!
    let ratio_gr = (DEFAULT_SIGMA_R * 0.55) / super::design::GROOVE_SOURCE;
    println!(
        "  Radial solid-angle spread ratio (marks incoherent vs groove coherent at 550nm): sigma_r*lam / GROOVE_SOURCE = {:.3} / {:.3} = {:.1}x",
        DEFAULT_SIGMA_R * 0.55,
        super::design::GROOVE_SOURCE,
        ratio_gr
    );

    // S1c: Per-patch breakdown for key colours (Red, Green, Blue, Yellow, Cyan, Magenta, White, Black)
    println!("\n### S1c: Per-Patch Achieved RGB & Luminance (3h, 2-eye, cw=9.0, PLAIN_LEAK=0.153)");
    println!("| patch | setup | exp | ach_R | ach_G | ach_B | ach_Y | tgt_Y | dE_abs | dH_deg |");
    println!("|---|---|---:|---:|---:|---:|---:|---:|---:|---:|");
    let key_patches = [14usize, 13, 12, 15, 17, 16, 18, 23]; // Red, Green, Blue, Yellow, Cyan, Magenta, White, Black 2
    let pt_mid = (41.0_f64, 0.0_f64);
    for &(setup_lbl, lamp, exp) in &[
        ("far[0,150,400]", [0.0, 150.0, 400.0], 0.6),
        ("far[0,150,400]", [0.0, 150.0, 400.0], 1.2),
        ("farRight[106,106,400]", [106.1, 106.1, 400.0], 1.2),
        ("far[0,200,400]", [0.0, 200.0, 400.0], 1.2),
    ] {
        let poses = poses_for(350.0, lamp, EYE_HALF_MM, COLOUR_VIEWS, 0.0);
        for &p in &key_patches {
            let w = solve_colour_cell_sim(pt_mid.0, pt_mid.1, PATCHES[p].srgb, exp, PICTURE_CHROMA, PLAIN_LEAK, &poses, resp, SolverKind::TurntableChromaSplit);
            let (e_mid, l_mid) = poses[poses.len() / 2];
            let ach = eval_cell(pt_mid.0, pt_mid.1, &w, PLAIN_LEAK, e_mid, l_mid, resp);
            let s = PATCHES[p].srgb;
            let tlin = [srgb_to_linear(s[0]) * exp, srgb_to_linear(s[1]) * exp, srgb_to_linear(s[2]) * exp];
            let lab_a = linear_srgb_to_lab(ach, exp);
            let lab_t = linear_srgb_to_lab(tlin, exp);
            println!(
                "| {:10} | {:21} | {:.1} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:5.2} | {:5.1} |",
                PATCHES[p].name, setup_lbl, exp, ach[0], ach[1], ach[2], luma_f64(ach), luma_f64(tlin),
                delta_e76(lab_a, lab_t), hue_error_deg(lab_a, lab_t)
            );
        }
    }

    let _ = turn([0.0, 0.0, 0.0], 0.0);
}

// =============================================================================
// Part A: Viewing Tolerance Map (A1), Alignment Marker (A2), Robust Solve (A3)
// Run with: `cargo test -p disc-core --release study_a -- --ignored --nocapture`
// =============================================================================

/// Pitch a disc-frame point about the horizontal X axis by `tilt_deg` (positive = top of disc
/// tilts toward the viewer, increasing |g_t| at 3 o'clock under top light).
fn pitch_disc(p: [f64; 3], tilt_deg: f64) -> [f64; 3] {
    let (s, c) = tilt_deg.to_radians().sin_cos();
    [p[0], p[1] * c - p[2] * s, p[1] * s + p[2] * c]
}

fn perturbed_poses(
    d_eye_mm: f64,
    lamp_scene: [f64; 3],
    eye_half_mm: f64,
    n_views: usize,
    tilt_deg: f64,
    eye_dy_mm: f64,
) -> Vec<([f64; 3], [f64; 3])> {
    let lamp_d = pitch_disc(scene_to_disc(lamp_scene), tilt_deg);
    if n_views <= 1 || eye_half_mm <= 0.0 {
        // Scene +y up maps to disc -y (since disc y is down).
        let eye_d = pitch_disc([0.0, -eye_dy_mm, d_eye_mm], tilt_deg);
        return vec![(eye_d, lamp_d)];
    }
    (0..n_views)
        .map(|i| {
            let hx = eye_half_mm * (2.0 * i as f64 / (n_views - 1) as f64 - 1.0);
            let eye_d = pitch_disc([hx, -eye_dy_mm, d_eye_mm], tilt_deg);
            (eye_d, lamp_d)
        })
        .collect()
}

/// Solve weights once per (point, patch) for 24 ColorChecker patches + black, then evaluate at any
/// pose set without re-solving.
struct SolvedChart {
    pts: Vec<(f64, f64)>,
    weights: Vec<Vec<f64>>, // [pt_idx * 25 + patch_idx]
    exposure: f64,
}

impl SolvedChart {
    fn solve(
        pts: &[(f64, f64)],
        solve_poses: &[([f64; 3], [f64; 3])],
        resp: &Responses,
        exposure: f64,
        chroma: f64,
    ) -> Self {
        let weights: Vec<Vec<f64>> = pts
            .par_iter()
            .flat_map_iter(|&(x, y)| {
                let mut out = Vec::with_capacity(25);
                for p in 0..24 {
                    out.push(solve_colour_cell_sim(
                        x,
                        y,
                        PATCHES[p].srgb,
                        exposure,
                        chroma,
                        PLAIN_LEAK,
                        solve_poses,
                        resp,
                        SolverKind::TurntableChromaSplit,
                    ));
                }
                out.push(solve_colour_cell_sim(
                    x,
                    y,
                    [0, 0, 0],
                    exposure,
                    chroma,
                    PLAIN_LEAK,
                    solve_poses,
                    resp,
                    SolverKind::TurntableChromaSplit,
                ));
                out
            })
            .collect();
        SolvedChart { pts: pts.to_vec(), weights, exposure }
    }

    fn eval(&self, eval_poses: &[([f64; 3], [f64; 3])], resp: &Responses) -> Metrics {
        let patch_lin: [[f64; 3]; 24] = std::array::from_fn(|p| {
            let s = PATCHES[p].srgb;
            [srgb_to_linear(s[0]), srgb_to_linear(s[1]), srgb_to_linear(s[2])]
        });
        let mut sum_gt = 0.0_f64;
        let mut sum_gr = 0.0_f64;
        for &(x, y) in &self.pts {
            let (e_mid, l_mid) = eval_poses[eval_poses.len() / 2];
            let (gt, gr) = g_at(&Scene { light_mm: l_mid, camera_mm: e_mid, ..Default::default() }, x, y);
            sum_gt += gt.abs();
            sum_gr += gr.abs();
        }
        let mut sum_y = 0.0_f64;
        let mut cnt_24 = 0.0_f64;
        let mut white_y_sum = 0.0_f64;
        let mut white_cnt = 0.0_f64;
        let mut rgb_y_sum = 0.0_f64;
        let mut rgb_cnt = 0.0_f64;
        let mut black_y_sum = 0.0_f64;
        let mut black_cnt = 0.0_f64;
        let mut achs: Vec<([f64; 3], usize)> = Vec::with_capacity(self.pts.len() * 24 * eval_poses.len());

        for (pi, &(x, y)) in self.pts.iter().enumerate() {
            for p in 0..25 {
                let w = &self.weights[pi * 25 + p];
                for &(eye, lamp) in eval_poses {
                    let ach = eval_cell(x, y, w, PLAIN_LEAK, eye, lamp, resp);
                    let yv = luma_f64(ach);
                    if p < 24 {
                        sum_y += yv;
                        cnt_24 += 1.0;
                        achs.push((ach, p));
                    }
                    if p == 18 {
                        white_y_sum += yv;
                        white_cnt += 1.0;
                    }
                    if p == 12 || p == 13 || p == 14 {
                        rgb_y_sum += yv;
                        rgb_cnt += 1.0;
                    }
                    if p == 24 {
                        black_y_sum += yv;
                        black_cnt += 1.0;
                    }
                }
            }
        }
        let white_y = white_y_sum / white_cnt.max(1.0);
        let black_y = black_y_sum / black_cnt.max(1.0);
        let white_tgt_y = luma_f64(patch_lin[18]);
        let adapt_ref = (white_y / white_tgt_y).max(1e-6);

        let mut de_abs_sum = 0.0_f64;
        let mut de_rel_sum = 0.0_f64;
        let mut dh_sum = 0.0_f64;
        let mut dh_cnt = 0.0_f64;
        let mut c_ach_sum = 0.0_f64;
        let mut c_tgt_sum = 0.0_f64;
        let mut neut_c_sum = 0.0_f64;
        let mut neut_cnt = 0.0_f64;

        for (ach, p) in achs {
            let tu = patch_lin[p];
            let tgt_exp = [tu[0] * self.exposure, tu[1] * self.exposure, tu[2] * self.exposure];
            let lab_tgt = linear_srgb_to_lab(tgt_exp, self.exposure);
            let lab_abs = linear_srgb_to_lab(ach, self.exposure);
            let lab_rel = linear_srgb_to_lab(ach, adapt_ref);
            de_abs_sum += delta_e76(lab_abs, lab_tgt);
            de_rel_sum += delta_e76(lab_rel, lab_tgt);
            if p < 18 {
                dh_sum += hue_error_deg(lab_rel, lab_tgt);
                dh_cnt += 1.0;
                c_ach_sum += lab_rel[1].hypot(lab_rel[2]);
                c_tgt_sum += lab_tgt[1].hypot(lab_tgt[2]);
            } else {
                neut_c_sum += lab_rel[1].hypot(lab_rel[2]);
                neut_cnt += 1.0;
            }
        }

        Metrics {
            mean_y: sum_y / cnt_24.max(1.0),
            white_y,
            rgb_y: rgb_y_sum / rgb_cnt.max(1.0),
            black_y,
            contrast: white_y / black_y.max(1e-6),
            mean_de_abs: de_abs_sum / cnt_24.max(1.0),
            mean_de_rel: de_rel_sum / cnt_24.max(1.0),
            mean_dh_deg: dh_sum / dh_cnt.max(1.0),
            chroma_ratio: c_ach_sum / c_tgt_sum.max(1e-6),
            neutral_c: neut_c_sum / neut_cnt.max(1.0),
            mean_gt: sum_gt / self.pts.len() as f64,
            mean_gr: sum_gr / self.pts.len() as f64,
            eye_dgt: 0.0,
        }
    }
}

/// Find contiguous passing `[lo, hi]` range around 0 from `(coord, passes)` samples sorted by coord.
fn pass_range(samples: &[(f64, bool)]) -> (f64, f64, f64) {
    let mid = samples
        .iter()
        .enumerate()
        .min_by(|a, b| a.1 .0.abs().total_cmp(&b.1 .0.abs()))
        .map(|(i, _)| i)
        .unwrap_or(0);
    if !samples[mid].1 {
        return (0.0, 0.0, 0.0);
    }
    let mut lo = mid;
    while lo > 0 && samples[lo - 1].1 {
        lo -= 1;
    }
    let mut hi = mid;
    while hi + 1 < samples.len() && samples[hi + 1].1 {
        hi += 1;
    }
    let a = samples[lo].0;
    let b = samples[hi].0;
    (a, b, b - a)
}

#[test]
#[ignore]
fn study_a1_tolerance_map() {
    let preset = reference_preset();
    let bit_um = preset.channel_bit_length_nm * 1e-3;
    let shared = shared_codebook(bit_um);
    let resp = &shared.1;
    let pts = wedge_points(90.0);
    let far_lamp = [0.0_f64, 150.0, 400.0];
    let exp = super::turntable::DEFAULT_PICTURE_EXPOSURE;

    println!("\n======================================================================");
    println!("A1: FINE TOLERANCE MAP (far [0,150,400], 3h, exp={:.1}, chroma={:.1}, 2 eyes)", exp, PICTURE_CHROMA);
    println!("======================================================================");

    // Detailed fine sweeps at d_eye = 350 mm
    let nom_poses = perturbed_poses(350.0, far_lamp, EYE_HALF_MM, COLOUR_VIEWS, 0.0, 0.0);
    let chart = SolvedChart::solve(&pts, &nom_poses, resp, exp, PICTURE_CHROMA);
    let nom = chart.eval(&nom_poses, resp);
    let y_thr = 0.5 * nom.white_y;
    println!("Nominal (d_eye=350mm): white_Y={:.3} (50% thr={:.3}), mean_Y={:.3}, rgb_Y={:.3}, dE_abs={:.2}, dH={:.2} deg",
        nom.white_y, y_thr, nom.mean_y, nom.rgb_y, nom.mean_de_abs, nom.mean_dh_deg);

    println!("\n### A1.1 Disc Tilt Toward/Away (0.5 deg steps, d_eye=350 mm)");
    println!("| tilt_deg | mean|gt| | white_Y | Y/nom | dE_abs | dH_deg | Y>=50% | dH<10 | both |");
    println!("|---:|---:|---:|---:|---:|---:|---|---|---|");
    for k in -12..=12 {
        let deg = k as f64 * 0.5;
        let ep = perturbed_poses(350.0, far_lamp, EYE_HALF_MM, COLOUR_VIEWS, deg, 0.0);
        let m = chart.eval(&ep, resp);
        let ok_y = m.white_y >= y_thr;
        let ok_h = m.mean_dh_deg < 10.0;
        println!("| {:+5.1} | {:.3} | {:.3} | {:5.1}% | {:5.2} | {:5.1} | {} | {} | {} |",
            deg, m.mean_gt, m.white_y, m.white_y / nom.white_y * 100.0, m.mean_de_abs, m.mean_dh_deg,
            if ok_y { "Y" } else { "-" }, if ok_h { "Y" } else { "-" }, if ok_y && ok_h { "PASS" } else { "-" });
    }

    println!("\n### A1.2 Eye Up/Down (0.5 cm steps, d_eye=350 mm)");
    println!("| eye_dy_cm | mean|gt| | white_Y | Y/nom | dE_abs | dH_deg | Y>=50% | dH<10 | both |");
    println!("|---:|---:|---:|---:|---:|---:|---|---|---|");
    for k in -12..=12 {
        let cm = k as f64 * 0.5;
        let ep = perturbed_poses(350.0, far_lamp, EYE_HALF_MM, COLOUR_VIEWS, 0.0, cm * 10.0);
        let m = chart.eval(&ep, resp);
        let ok_y = m.white_y >= y_thr;
        let ok_h = m.mean_dh_deg < 10.0;
        println!("| {:+5.1} | {:.3} | {:.3} | {:5.1}% | {:5.2} | {:5.1} | {} | {} | {} |",
            cm, m.mean_gt, m.white_y, m.white_y / nom.white_y * 100.0, m.mean_de_abs, m.mean_dh_deg,
            if ok_y { "Y" } else { "-" }, if ok_h { "Y" } else { "-" }, if ok_y && ok_h { "PASS" } else { "-" });
    }

    println!("\n### A1.3 Lamp Height dz (1 cm steps around z=40 cm, d_eye=350 mm)");
    println!("| dz_cm | lamp_z_cm | mean|gt| | white_Y | Y/nom | dE_abs | dH_deg | Y>=50% | dH<10 | both |");
    println!("|---:|---:|---:|---:|---:|---:|---:|---|---|---|");
    for k in -8..=8 {
        let dz_cm = k as f64;
        let ep = perturbed_poses(350.0, [0.0, 150.0, 400.0 + dz_cm * 10.0], EYE_HALF_MM, COLOUR_VIEWS, 0.0, 0.0);
        let m = chart.eval(&ep, resp);
        let ok_y = m.white_y >= y_thr;
        let ok_h = m.mean_dh_deg < 10.0;
        println!("| {:+4.0} | {:4.0} | {:.3} | {:.3} | {:5.1}% | {:5.2} | {:5.1} | {} | {} | {} |",
            dz_cm, 40.0 + dz_cm, m.mean_gt, m.white_y, m.white_y / nom.white_y * 100.0, m.mean_de_abs, m.mean_dh_deg,
            if ok_y { "Y" } else { "-" }, if ok_h { "Y" } else { "-" }, if ok_y && ok_h { "PASS" } else { "-" });
    }

    println!("\n### A1.4 Lamp Offset dy (1 cm steps around y=15 cm, d_eye=350 mm)");
    println!("| dy_cm | lamp_y_cm | mean|gt| | white_Y | Y/nom | dE_abs | dH_deg | Y>=50% | dH<10 | both |");
    println!("|---:|---:|---:|---:|---:|---:|---:|---|---|---|");
    for k in -8..=8 {
        let dy_cm = k as f64;
        let ep = perturbed_poses(350.0, [0.0, 150.0 + dy_cm * 10.0, 400.0], EYE_HALF_MM, COLOUR_VIEWS, 0.0, 0.0);
        let m = chart.eval(&ep, resp);
        let ok_y = m.white_y >= y_thr;
        let ok_h = m.mean_dh_deg < 10.0;
        println!("| {:+4.0} | {:4.0} | {:.3} | {:.3} | {:5.1}% | {:5.2} | {:5.1} | {} | {} | {} |",
            dy_cm, 15.0 + dy_cm, m.mean_gt, m.white_y, m.white_y / nom.white_y * 100.0, m.mean_de_abs, m.mean_dh_deg,
            if ok_y { "Y" } else { "-" }, if ok_h { "Y" } else { "-" }, if ok_y && ok_h { "PASS" } else { "-" });
    }

    println!("\n### A1.5 Tolerance Summary Across Eye Distances (250 / 350 / 500 / 800 mm)");
    println!("| d_eye_mm | nom white_Y | nom dH | tilt (deg) [lo..hi] (span) | eye dy (cm) [lo..hi] (span) | lamp z (cm) [lo..hi] (span) | lamp y (cm) [lo..hi] (span) |");
    println!("|---:|---:|---:|---|---|---|---|");
    for &d_eye in &[250.0_f64, 350.0, 500.0, 800.0] {
        let np = perturbed_poses(d_eye, far_lamp, EYE_HALF_MM, COLOUR_VIEWS, 0.0, 0.0);
        let ch = SolvedChart::solve(&pts, &np, resp, exp, PICTURE_CHROMA);
        let nm = ch.eval(&np, resp);
        let yt = 0.5 * nm.white_y;
        let pass = |m: &Metrics| m.white_y >= yt && m.mean_dh_deg < 10.0;

        // Fine grid (0.25 deg / 0.25 cm / 0.5 cm) for clean range edges
        let r_tilt = pass_range(&(-24..=24).map(|k| {
            let v = k as f64 * 0.25;
            (v, pass(&ch.eval(&perturbed_poses(d_eye, far_lamp, EYE_HALF_MM, COLOUR_VIEWS, v, 0.0), resp)))
        }).collect::<Vec<_>>());
        let r_eyey = pass_range(&(-24..=24).map(|k| {
            let v = k as f64 * 0.25;
            (v, pass(&ch.eval(&perturbed_poses(d_eye, far_lamp, EYE_HALF_MM, COLOUR_VIEWS, 0.0, v * 10.0), resp)))
        }).collect::<Vec<_>>());
        let r_lz = pass_range(&(-16..=16).map(|k| {
            let v = k as f64 * 0.5;
            (v, pass(&ch.eval(&perturbed_poses(d_eye, [0.0, 150.0, 400.0 + v * 10.0], EYE_HALF_MM, COLOUR_VIEWS, 0.0, 0.0), resp)))
        }).collect::<Vec<_>>());
        let r_ly = pass_range(&(-16..=16).map(|k| {
            let v = k as f64 * 0.5;
            (v, pass(&ch.eval(&perturbed_poses(d_eye, [0.0, 150.0 + v * 10.0, 400.0], EYE_HALF_MM, COLOUR_VIEWS, 0.0, 0.0), resp)))
        }).collect::<Vec<_>>());

        println!(
            "| {:4.0} | {:.3} | {:.2} | [{:+.2}..{:+.2}] ({:.2}) | [{:+.2}..{:+.2}] ({:.2}) | [{:+.1}..{:+.1}] ({:.1}) | [{:+.1}..{:+.1}] ({:.1}) |",
            d_eye, nm.white_y, nm.mean_dh_deg,
            r_tilt.0, r_tilt.1, r_tilt.2,
            r_eyey.0, r_eyey.1, r_eyey.2,
            r_lz.0, r_lz.1, r_lz.2,
            r_ly.0, r_ly.1, r_ly.2,
        );
    }
}

#[test]
#[ignore]
fn study_a2_alignment_marker() {
    let preset = reference_preset();
    let bit_um = preset.channel_bit_length_nm * 1e-3;
    let shared = shared_codebook(bit_um);
    let resp = &shared.1;
    let far_lamp = [0.0_f64, 150.0, 400.0];
    let exp = super::turntable::DEFAULT_PICTURE_EXPOSURE;

    println!("\n======================================================================");
    println!("A2: ALIGNMENT MARKER STUDY (~8 mm outer-ring patch at 3 o'clock, exp={:.1}, chroma={:.1})", exp, PICTURE_CHROMA);
    println!("======================================================================");

    // Small 8x8 mm marker region on outer ring at 3 o'clock: x in [50, 56] mm, y in [-3.5, +3.5] mm
    let mut patch_pts = Vec::new();
    for &x in &[50.0_f64, 53.0, 56.0] {
        for &y in &[-3.5_f64, 0.0, 3.5] {
            patch_pts.push((x, y));
        }
    }
    let upper_pts: Vec<(f64, f64)> = [50.0_f64, 53.0, 56.0].iter().flat_map(|&x| [-3.5_f64, -1.5].iter().map(move |&y| (x, y))).collect();
    let lower_pts: Vec<(f64, f64)> = [50.0_f64, 53.0, 56.0].iter().flat_map(|&x| [1.5_f64, 3.5].iter().map(move |&y| (x, y))).collect();

    let nom_poses = perturbed_poses(350.0, far_lamp, EYE_HALF_MM, COLOUR_VIEWS, 0.0, 0.0);

    // Helper: average RGB across points and views
    let mean_rgb = |pts: &[(f64, f64)], ws: &[Vec<f64>], poses: &[([f64; 3], [f64; 3])]| -> ([f64; 3], f64) {
        let mut sum = [0.0_f64; 3];
        let mut n = 0.0_f64;
        let mut per_pt = Vec::with_capacity(pts.len());
        for (&(x, y), w) in pts.iter().zip(ws.iter()) {
            let mut ps = [0.0_f64; 3];
            for &(eye, lamp) in poses {
                let c = eval_cell(x, y, w, PLAIN_LEAK, eye, lamp, resp);
                for ch in 0..3 {
                    ps[ch] += c[ch];
                    sum[ch] += c[ch];
                }
                n += 1.0;
            }
            let pn = poses.len() as f64;
            per_pt.push([ps[0] / pn, ps[1] / pn, ps[2] / pn]);
        }
        let avg = [sum[0] / n, sum[1] / n, sum[2] / n];
        let avg_lab = linear_srgb_to_lab(avg, exp);
        let max_spatial_de = per_pt.iter().map(|c| delta_e76(linear_srgb_to_lab(*c, exp), avg_lab)).fold(0.0_f64, f64::max);
        (avg, max_spatial_de)
    };

    // Part 1: Single-colour markers (White, Green, Magenta)
    println!("\n### A2.1 Single-Colour Alignment Markers (solved at design pose 0 deg)");
    println!("| marker | nom RGB | nom Y | spatial_max_dE | tilt dE>15 (neg / pos) | tilt dE>25 (neg / pos) | eye_dy dE>15 (neg / pos) | hue shift (-2 -> 0 -> +2 deg) |");
    println!("|---|---|---:|---:|---|---|---|---|");

    for &(label, srgb) in &[("White [255,255,255]", [255u8, 255, 255]), ("Green [0,220,0]", [0, 220, 0]), ("Magenta [220,0,220]", [220, 0, 220])] {
        let ws: Vec<Vec<f64>> = patch_pts
            .iter()
            .map(|&(x, y)| solve_colour_cell_sim(x, y, srgb, exp, PICTURE_CHROMA, PLAIN_LEAK, &nom_poses, resp, SolverKind::TurntableChromaSplit))
            .collect();
        let (nom_rgb, sp_de) = mean_rgb(&patch_pts, &ws, &nom_poses);
        let nom_lab = linear_srgb_to_lab(nom_rgb, exp);

        let first_exceed = |step: f64, max_k: i32, dir: i32, thr: f64, is_eye: bool| -> String {
            for k in 1..=max_k {
                let v = dir as f64 * k as f64 * step;
                let ep = if is_eye {
                    perturbed_poses(350.0, far_lamp, EYE_HALF_MM, COLOUR_VIEWS, 0.0, v * 10.0)
                } else {
                    perturbed_poses(350.0, far_lamp, EYE_HALF_MM, COLOUR_VIEWS, v, 0.0)
                };
                let (rgb, _) = mean_rgb(&patch_pts, &ws, &ep);
                let de = delta_e76(linear_srgb_to_lab(rgb, exp), nom_lab);
                if de >= thr {
                    return format!("{:+.2}", v);
                }
            }
            ">max".to_string()
        };

        let t15_n = first_exceed(0.25, 24, -1, 15.0, false);
        let t15_p = first_exceed(0.25, 24, 1, 15.0, false);
        let t25_n = first_exceed(0.25, 24, -1, 25.0, false);
        let t25_p = first_exceed(0.25, 24, 1, 25.0, false);
        let e15_n = first_exceed(0.25, 24, -1, 15.0, true);
        let e15_p = first_exceed(0.25, 24, 1, 15.0, true);

        let rgb_m2 = mean_rgb(&patch_pts, &ws, &perturbed_poses(350.0, far_lamp, EYE_HALF_MM, COLOUR_VIEWS, -2.0, 0.0)).0;
        let rgb_p2 = mean_rgb(&patch_pts, &ws, &perturbed_poses(350.0, far_lamp, EYE_HALF_MM, COLOUR_VIEWS, 2.0, 0.0)).0;
        let hue_name = |c: [f64; 3]| -> String {
            let lab = linear_srgb_to_lab(c, exp);
            let ch = lab[1].hypot(lab[2]);
            if ch < 8.0 {
                return format!("neutral(Y={:.2})", luma_f64(c));
            }
            let h = lab[2].atan2(lab[1]).to_degrees().rem_euclid(360.0);
            let name = match h as u32 {
                0..=35 | 335..=360 => "red/pink",
                36..=75 => "orange/yel",
                76..=115 => "yellow",
                116..=165 => "green",
                166..=225 => "cyan",
                226..=285 => "blue",
                _ => "magenta",
            };
            format!("{}(Y={:.2})", name, luma_f64(c))
        };

        println!(
            "| {} | [{:.2},{:.2},{:.2}] | {:.3} | {:.2} | {} / {} | {} / {} | {} / {} | {} -> {} -> {} |",
            label, nom_rgb[0], nom_rgb[1], nom_rgb[2], luma_f64(nom_rgb), sp_de,
            t15_n, t15_p, t25_n, t25_p, e15_n, e15_p,
            hue_name(rgb_m2), hue_name(nom_rgb), hue_name(rgb_p2)
        );
    }

    // Part 2: Two-part directional markers
    // Variant 2a: Upper half solved for White at tilt +2 deg, lower half for White at tilt -2 deg (single-pose solve).
    // Variant 2b: Multi-pose contrast indicator: upper half solved for [Black@-2, Black@0, White@+2], lower half for [White@-2, Black@0, Black@+2].
    // Variant 2c: Split-Green opposing marker: upper half solved for Green at +2 deg, lower half for Green at -2 deg.
    let poses_m2 = perturbed_poses(350.0, far_lamp, EYE_HALF_MM, COLOUR_VIEWS, -2.0, 0.0);
    let poses_p2 = perturbed_poses(350.0, far_lamp, EYE_HALF_MM, COLOUR_VIEWS, 2.0, 0.0);

    // Multi-pose binary indicator solver (luma-only with PLAIN_LEAK across 3 tilt targets)
    let solve_luma_multi = |x: f64, y: f64, pose_targets: &[(&[([f64; 3], [f64; 3])], f64)]| -> Vec<f64> {
        let k = resp.options;
        let plain = k - 1;
        let (mut g, mut h) = (vec![0.0f64; k * k], vec![0.0f64; k]);
        let mut row = vec![0.0f64; k];
        for &(ps, tgt_y) in pose_targets {
            for &(eye, lamp) in ps {
                let (gt, gr) = g_at(&Scene { light_mm: lamp, camera_mm: eye, ..Default::default() }, x, y);
                let plain_y = luma_f32(resp.at(plain, gt, gr));
                for j in 0..k {
                    row[j] = (1.0 - PLAIN_LEAK) * luma_f32(resp.at(j, gt, gr));
                }
                let b = (tgt_y - PLAIN_LEAK * plain_y).max(0.0);
                for p in 0..k {
                    h[p] += row[p] * b;
                    for q in p..k {
                        g[p * k + q] += row[p] * row[q];
                    }
                }
            }
        }
        for p in 0..k {
            for q in 0..p {
                g[p * k + q] = g[q * k + p];
            }
        }
        solve_simplex_qp(&g, &h, k)
    };

    let w2a_up: Vec<Vec<f64>> = upper_pts.iter().map(|&(x, y)| solve_colour_cell_sim(x, y, [255, 255, 255], exp, PICTURE_CHROMA, PLAIN_LEAK, &poses_p2, resp, SolverKind::TurntableChromaSplit)).collect();
    let w2a_lo: Vec<Vec<f64>> = lower_pts.iter().map(|&(x, y)| solve_colour_cell_sim(x, y, [255, 255, 255], exp, PICTURE_CHROMA, PLAIN_LEAK, &poses_m2, resp, SolverKind::TurntableChromaSplit)).collect();

    let w2b_up: Vec<Vec<f64>> = upper_pts.iter().map(|&(x, y)| solve_luma_multi(x, y, &[(&poses_m2, 0.0), (&nom_poses, 0.0), (&poses_p2, 0.9)])).collect();
    let w2b_lo: Vec<Vec<f64>> = lower_pts.iter().map(|&(x, y)| solve_luma_multi(x, y, &[(&poses_m2, 0.9), (&nom_poses, 0.0), (&poses_p2, 0.0)])).collect();

    let w2c_up: Vec<Vec<f64>> = upper_pts.iter().map(|&(x, y)| solve_colour_cell_sim(x, y, [0, 220, 0], exp, PICTURE_CHROMA, PLAIN_LEAK, &poses_p2, resp, SolverKind::TurntableChromaSplit)).collect();
    let w2c_lo: Vec<Vec<f64>> = lower_pts.iter().map(|&(x, y)| solve_colour_cell_sim(x, y, [0, 220, 0], exp, PICTURE_CHROMA, PLAIN_LEAK, &poses_m2, resp, SolverKind::TurntableChromaSplit)).collect();

    println!("\n### A2.2 Two-Part Directional Markers Across Tilt (-4..+4 deg)");
    println!("| tilt_deg | 2a White(+2/-2) Y_up / Y_lo (dE_halves) | 2b OnOff(+2/-2) Y_up / Y_lo (ratio) | 2c Green(+2/-2) Y_up / Y_lo (dE_halves) |");
    println!("|---:|---|---|---|");
    for k in -8..=8 {
        let deg = k as f64 * 0.5;
        let ep = perturbed_poses(350.0, far_lamp, EYE_HALF_MM, COLOUR_VIEWS, deg, 0.0);
        let (a_u, _) = mean_rgb(&upper_pts, &w2a_up, &ep);
        let (a_l, _) = mean_rgb(&lower_pts, &w2a_lo, &ep);
        let de_a = delta_e76(linear_srgb_to_lab(a_u, exp), linear_srgb_to_lab(a_l, exp));

        let (b_u, _) = mean_rgb(&upper_pts, &w2b_up, &ep);
        let (b_l, _) = mean_rgb(&lower_pts, &w2b_lo, &ep);
        let (by_u, by_l) = (luma_f64(b_u), luma_f64(b_l));

        let (c_u, _) = mean_rgb(&upper_pts, &w2c_up, &ep);
        let (c_l, _) = mean_rgb(&lower_pts, &w2c_lo, &ep);
        let de_c = delta_e76(linear_srgb_to_lab(c_u, exp), linear_srgb_to_lab(c_l, exp));

        println!(
            "| {:+5.1} | {:.3} / {:.3} (dE {:4.1}) | {:.3} / {:.3} ({:4.2}x) | {:.3} / {:.3} (dE {:4.1}) |",
            deg, luma_f64(a_u), luma_f64(a_l), de_a,
            by_u, by_l, by_u / by_l.max(1e-6),
            luma_f64(c_u), luma_f64(c_l), de_c
        );
    }
}

#[test]
#[ignore]
fn study_a3_robust_solve() {
    let preset = reference_preset();
    let bit_um = preset.channel_bit_length_nm * 1e-3;
    let shared = shared_codebook(bit_um);
    let resp = &shared.1;
    let pts = wedge_points(90.0);
    let far_lamp = [0.0_f64, 150.0, 400.0];
    let exp = super::turntable::DEFAULT_PICTURE_EXPOSURE;

    println!("\n======================================================================");
    println!("A3: ROBUST SOLVE TRADE-OFF (3h, far [0,150,400], exp={:.1}, chroma={:.1})", exp, PICTURE_CHROMA);
    println!("======================================================================");

    let eval_nom_2eye = perturbed_poses(350.0, far_lamp, EYE_HALF_MM, COLOUR_VIEWS, 0.0, 0.0);
    let base_chart = SolvedChart::solve(&pts, &eval_nom_2eye, resp, exp, PICTURE_CHROMA);
    let base_nom = base_chart.eval(&eval_nom_2eye, resp);
    let abs_y_thr = 0.5 * base_nom.white_y; // Fixed absolute brightness bar = 50% of baseline nominal white_Y

    let make_tilt_set = |tilts: &[f64], eye_half: f64, n_hx: usize| -> Vec<([f64; 3], [f64; 3])> {
        tilts
            .iter()
            .flat_map(|&t| perturbed_poses(350.0, far_lamp, eye_half, n_hx, t, 0.0))
            .collect()
    };
    let make_hy_set = |hys_cm: &[f64], eye_half: f64, n_hx: usize| -> Vec<([f64; 3], [f64; 3])> {
        hys_cm
            .iter()
            .flat_map(|&hy| perturbed_poses(350.0, far_lamp, eye_half, n_hx, 0.0, hy * 10.0))
            .collect()
    };

    let configs: Vec<(&str, Vec<([f64; 3], [f64; 3])>, bool)> = vec![
        ("Baseline (2-eye, 0 deg)", eval_nom_2eye.clone(), false),
        ("2-eye + tilt +-0.5 deg", make_tilt_set(&[-0.5, 0.0, 0.5], EYE_HALF_MM, 3), false),
        ("2-eye + tilt +-1.0 deg", make_tilt_set(&[-1.0, 0.0, 1.0], EYE_HALF_MM, 3), false),
        ("2-eye + tilt +-1.5 deg", make_tilt_set(&[-1.5, -0.75, 0.0, 0.75, 1.5], EYE_HALF_MM, 3), false),
        ("2-eye + tilt +-2.0 deg", make_tilt_set(&[-2.0, -1.0, 0.0, 1.0, 2.0], EYE_HALF_MM, 3), false),
        ("2-eye + tilt +-3.0 deg", make_tilt_set(&[-3.0, -1.5, 0.0, 1.5, 3.0], EYE_HALF_MM, 3), false),
        ("2-eye + tilt +-5.0 deg", make_tilt_set(&[-5.0, -2.5, 0.0, 2.5, 5.0], EYE_HALF_MM, 3), false),
        ("2-eye + eye_dy +-1 cm", make_hy_set(&[-1.0, 0.0, 1.0], EYE_HALF_MM, 3), false),
        ("2-eye + eye_dy +-2 cm", make_hy_set(&[-2.0, -1.0, 0.0, 1.0, 2.0], EYE_HALF_MM, 3), false),
        ("2-eye + eye_dy +-3 cm", make_hy_set(&[-3.0, -1.5, 0.0, 1.5, 3.0], EYE_HALF_MM, 3), false),
        ("1-eye (0 deg)", make_tilt_set(&[0.0], 0.0, 1), true),
        ("1-eye + tilt +-1.0 deg", make_tilt_set(&[-1.0, 0.0, 1.0], 0.0, 1), true),
        ("1-eye + tilt +-2.0 deg", make_tilt_set(&[-2.0, -1.0, 0.0, 1.0, 2.0], 0.0, 1), true),
    ];

    println!("Fixed absolute brightness floor = 50% of 2-eye nominal white_Y ({:.3}); rel = 50% of own nominal white_Y.", abs_y_thr);
    println!("| solve config | nom white_Y | nom mean_Y | nom dE_abs | nom dH | tilt span rel (deg) | tilt span abs (deg) | eye_dy rel (cm) | lamp_z rel (cm) | lamp_y rel (cm) |");
    println!("|---|---:|---:|---:|---:|---|---|---|---|---|");

    for (label, solve_p, is_one_eye) in configs {
        let ch = SolvedChart::solve(&pts, &solve_p, resp, exp, PICTURE_CHROMA);
        let (eh, nv) = if is_one_eye { (0.0, 1) } else { (EYE_HALF_MM, COLOUR_VIEWS) };
        let eval_nom = perturbed_poses(350.0, far_lamp, eh, nv, 0.0, 0.0);
        let nm = ch.eval(&eval_nom, resp);
        let rel_thr = 0.5 * nm.white_y;
        let pass_rel = |m: &Metrics| m.white_y >= rel_thr && m.mean_dh_deg < 10.0;
        let pass_abs = |m: &Metrics| m.white_y >= abs_y_thr && m.mean_dh_deg < 10.0;

        let tilt_evals: Vec<(f64, Metrics)> = (-24..=24)
            .map(|k| {
                let v = k as f64 * 0.25;
                (v, ch.eval(&perturbed_poses(350.0, far_lamp, eh, nv, v, 0.0), resp))
            })
            .collect();
        let r_tilt_rel = pass_range(&tilt_evals.iter().map(|(v, m)| (*v, pass_rel(m))).collect::<Vec<_>>());
        let r_tilt_abs = pass_range(&tilt_evals.iter().map(|(v, m)| (*v, pass_abs(m))).collect::<Vec<_>>());

        let r_eyey = pass_range(&(-24..=24).map(|k| {
            let v = k as f64 * 0.25;
            (v, pass_rel(&ch.eval(&perturbed_poses(350.0, far_lamp, eh, nv, 0.0, v * 10.0), resp)))
        }).collect::<Vec<_>>());
        let r_lz = pass_range(&(-16..=16).map(|k| {
            let v = k as f64 * 0.5;
            (v, pass_rel(&ch.eval(&perturbed_poses(350.0, [0.0, 150.0, 400.0 + v * 10.0], eh, nv, 0.0, 0.0), resp)))
        }).collect::<Vec<_>>());
        let r_ly = pass_range(&(-16..=16).map(|k| {
            let v = k as f64 * 0.5;
            (v, pass_rel(&ch.eval(&perturbed_poses(350.0, [0.0, 150.0 + v * 10.0, 400.0], eh, nv, 0.0, 0.0), resp)))
        }).collect::<Vec<_>>());

        println!(
            "| {} | {:.3} | {:.3} | {:5.2} | {:4.1} | [{:+.2}..{:+.2}] ({:.2}) | [{:+.2}..{:+.2}] ({:.2}) | [{:+.2}..{:+.2}] ({:.2}) | [{:+.1}..{:+.1}] ({:.1}) | [{:+.1}..{:+.1}] ({:.1}) |",
            label, nm.white_y, nm.mean_y, nm.mean_de_abs, nm.mean_dh_deg,
            r_tilt_rel.0, r_tilt_rel.1, r_tilt_rel.2,
            r_tilt_abs.0, r_tilt_abs.1, r_tilt_abs.2,
            r_eyey.0, r_eyey.1, r_eyey.2,
            r_lz.0, r_lz.1, r_lz.2,
            r_ly.0, r_ly.1, r_ly.2,
        );
    }
}

/// What Fourier optics adds to the far-field tables, each switchable so its share shows alone.
#[derive(Clone, Copy)]
struct Physics {
    /// Power per solid angle goes as `lambda^-power`: 2 from `df_t df_r = cos(theta) dOmega /
    /// lambda^2` alone, 4 for shallow phase marks (their phase is itself `~ 1 / lambda`).
    power: i32,
    /// The lamp's angular size blurs `g` (an angle), so in frequency it is `sigma_g / lambda`.
    angular_blur: bool,
    /// The eye adapts to the lamp: Bradford from the flat spectrum's white to D65.
    adapted: bool,
}

fn build_responses_physics(specs: &[Spectrum], ref_count: usize, sigma_r: f64, ph: Physics) -> Responses {
    let lams: Vec<f64> = (0..NM_N).map(|i| (NM0 + i as f64 * NM_DX) * 1e-3).collect();
    let mut cmf: Vec<[f64; 3]> = (0..NM_N).map(|i| optics::cie_xyz(NM0 + i as f64 * NM_DX)).collect();
    let y_sum: f64 = cmf.iter().map(|c| c[1]).sum();
    cmf.iter_mut().for_each(|c| c.iter_mut().for_each(|v| *v /= y_sum));
    let white = [cmf.iter().map(|c| c[0]).sum::<f64>(), 1.0, cmf.iter().map(|c| c[2]).sum::<f64>()];
    // The default blur is 0.03 /um at 550 nm: the same lamp as an angle.
    let sigma_g = DEFAULT_SOURCE_BLUR * 0.55;
    let lam_w: Vec<f64> = lams.iter().map(|&l| (0.55 / l).powi(ph.power)).collect();
    let inv_2s2 = 1.0 / (2.0 * sigma_r * sigma_r);
    let env: Vec<Vec<f64>> = (0..GR_BINS)
        .map(|ir| {
            let gr = ir as f64 / (GR_BINS - 1) as f64 * G_MAX;
            lams.iter().map(|&lam| (-(gr / lam).powi(2) * inv_2s2).exp()).collect()
        })
        .collect();
    let raw: Vec<Vec<[f64; 3]>> = specs
        .par_iter()
        .map(|s| {
            let per_lam: Vec<Spectrum> = if ph.angular_blur {
                lams.iter().map(|&l| s.blurred(sigma_g / l)).collect()
            } else {
                vec![s.blurred(DEFAULT_SOURCE_BLUR)]
            };
            let mut table = Vec::with_capacity(G_BINS * GR_BINS);
            let mut p_lam = vec![0.0f64; NM_N];
            for it in 0..G_BINS {
                let gt = it as f64 / (G_BINS - 1) as f64 * G_MAX;
                for (il, &lam) in lams.iter().enumerate() {
                    let sp = &per_lam[if ph.angular_blur { il } else { 0 }];
                    p_lam[il] = sp.at(gt / lam) as f64 * lam_w[il];
                }
                for e_row in &env {
                    let mut xyz = [0.0f64; 3];
                    for (il, c) in cmf.iter().enumerate() {
                        let p = p_lam[il] * e_row[il];
                        (0..3).for_each(|k| xyz[k] += p * c[k]);
                    }
                    table.push(if ph.adapted { optics::seen_rgb(xyz, white) } else { optics::xyz_to_linear_srgb(xyz) });
                }
            }
            table
        })
        .collect();
    let plain_idx = specs.len() - 1;
    let peak = raw[..ref_count.min(plain_idx)]
        .iter()
        .chain(std::iter::once(&raw[plain_idx]))
        .flatten()
        .map(|c| luma_f64(*c))
        .fold(1e-12, f64::max);
    let rgb = raw
        .into_iter()
        .map(|v| v.into_iter().map(|c| c.map(|x| (x / peak).max(0.0) as f32)).collect())
        .collect();
    Responses { options: specs.len(), gt_bins: G_BINS, gr_bins: GR_BINS, rgb }
}

/// Same weights seen through two models: how far the preview (`a`) is from `b`, per patch,
/// each in Lab against its own white patch.
fn preview_gap(pts: &[(f64, f64)], poses: &[([f64; 3], [f64; 3])], solve: &Responses, a: &Responses, b: &Responses, exposure: f64) -> (f64, f64, f64) {
    let rows: Vec<([f64; 3], [f64; 3], usize)> = pts
        .par_iter()
        .flat_map_iter(|&(x, y)| {
            let mut out = vec![];
            for p in 0..24 {
                let w = solve_colour_cell_sim(x, y, PATCHES[p].srgb, exposure, PICTURE_CHROMA, PLAIN_LEAK, poses, solve, SolverKind::TurntableChromaSplit);
                let (eye, lamp) = poses[poses.len() / 2];
                out.push((eval_cell(x, y, &w, PLAIN_LEAK, eye, lamp, a), eval_cell(x, y, &w, PLAIN_LEAK, eye, lamp, b), p));
            }
            out
        })
        .collect();
    let white = |k: usize| {
        let ys: Vec<f64> = rows.iter().filter(|r| r.2 == 18).map(|r| luma_f64(if k == 0 { r.0 } else { r.1 })).collect();
        (ys.iter().sum::<f64>() / ys.len() as f64 / 0.896).max(1e-6)
    };
    let (wa, wb) = (white(0), white(1));
    let (mut de, mut dh, mut nc, mut n, mut nh, mut nn) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for (ca, cb, p) in &rows {
        let (la, lb) = (linear_srgb_to_lab(*ca, wa), linear_srgb_to_lab(*cb, wb));
        de += delta_e76(la, lb);
        n += 1.0;
        if *p < 18 {
            dh += hue_error_deg(la, lb);
            nh += 1.0;
        } else {
            nc += lb[1].hypot(lb[2]);
            nn += 1.0;
        }
    }
    (de / n, dh / nh, nc / nn)
}

#[test]
#[ignore]
fn study_fourier_optics() {
    let preset = reference_preset();
    let bit_um = preset.channel_bit_length_nm * 1e-3;
    let shared = shared_codebook(bit_um);
    let n_swatch = swatch_codebook(bit_um).entries.len();
    let specs = codebook_specs(&shared.0, bit_um, 0.0);
    let none = Physics { power: 0, angular_blur: false, adapted: false };
    // `none` is the far-field model before Fourier optics; production now is "Fourier".
    let base = build_responses_physics(&specs, n_swatch, DEFAULT_SIGMA_R, none);
    let variants = [
        ("angular blur", Physics { angular_blur: true, ..none }),
        ("1/lambda^2 + angular blur", Physics { power: 2, angular_blur: true, ..none }),
        ("adapted", Physics { adapted: true, ..none }),
        ("Fourier: 1/lambda^2 + blur + adapted", Physics { power: 2, angular_blur: true, adapted: true }),
        ("phase marks: 1/lambda^4 + blur + adapted", Physics { power: 4, angular_blur: true, adapted: true }),
    ];
    for (where_, lamp, axis) in [("far(above) @3h", [0.0, 150.0, 400.0], 90.0)] {
        let pts = wedge_points(axis);
        let poses = poses_for(350.0, lamp, EYE_HALF_MM, 5, 0.0);
        println!("\n### {where_}: solved on the old tables (no 1/lambda^2, blur fixed in f, unadapted), seen through each physics (exp 1.0, cw 9)");
        println!("| physics | preview-vs-real dE | hue dH | real grey C* | matched solve: dE_rel | dH | grey C* | chroma |");
        println!("|---|---:|---:|---:|---:|---:|---:|---:|");
        for (label, ph) in variants {
            let truth = build_responses_physics(&specs, n_swatch, DEFAULT_SIGMA_R, ph);
            let (de, dh, nc) = preview_gap(&pts, &poses, &base, &base, &truth, 1.0);
            let m = run_colorchecker_eval(&pts, &poses, &poses, &truth, &truth, 1.0, PICTURE_CHROMA, PLAIN_LEAK, SolverKind::TurntableChromaSplit);
            println!("| {label} | {de:5.2} | {dh:5.1} | {nc:5.2} | {:5.2} | {:5.1} | {:5.2} | {:.3} |", m.mean_de_rel, m.mean_dh_deg, m.neutral_c, m.chroma_ratio);
        }
        let m = run_colorchecker_eval(&pts, &poses, &poses, &base, &base, 1.0, PICTURE_CHROMA, PLAIN_LEAK, SolverKind::TurntableChromaSplit);
        println!("| old (self) | 0 | 0 | {:5.2} | {:5.2} | {:5.1} | {:5.2} | {:.3} |", m.neutral_c, m.mean_de_rel, m.mean_dh_deg, m.neutral_c, m.chroma_ratio);
    }
}

/// From which |g_t| some option is red-dominant (R above G and B, and R at least 0.05),
/// before and after Fourier optics, at a few g_r.
#[test]
#[ignore]
fn study_red_reach() {
    let preset = reference_preset();
    let bit_um = preset.channel_bit_length_nm * 1e-3;
    let shared = shared_codebook(bit_um);
    let n_swatch = swatch_codebook(bit_um).entries.len();
    let specs = codebook_specs(&shared.0, bit_um, 0.0);
    let old = build_responses_physics(&specs, n_swatch, DEFAULT_SIGMA_R, Physics { power: 0, angular_blur: false, adapted: false });
    let new = &shared.1;
    for gr in [0.0, 0.2, 0.4] {
        let first = |r: &Responses| {
            (0..=600).map(|i| i as f64 * 0.001).find(|&gt| {
                (0..r.options - 1).any(|k| {
                    let c = r.at(k, gt + 0.2, gr);
                    c[0] > 0.05 && c[0] > 1.15 * c[1] && c[0] > 1.15 * c[2]
                })
            }).map(|g| g + 0.2)
        };
        let last_blue = |r: &Responses| {
            (0..=800).rev().map(|i| i as f64 * 0.001).find(|&gt| {
                (0..r.options - 1).any(|k| {
                    let c = r.at(k, gt, gr);
                    c[2] > 0.05 && c[2] > 1.15 * c[0] && c[2] > 1.15 * c[1]
                })
            })
        };
        println!("gr {gr}: red-dominant from |g_t| = old {:?}, new {:?}; blue-dominant up to old {:?}, new {:?}", first(&old), first(new), last_blue(&old), last_blue(new));
    }
}
