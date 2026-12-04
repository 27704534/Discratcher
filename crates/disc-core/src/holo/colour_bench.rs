//! Benchmark harness and baseline measurements for DVD diffraction colour solvers.
//!
//! Run with:
//! `cargo test -p disc-core --release colour_bench -- --ignored --nocapture`
//!
//! Contact sheets and target PNGs are written to `$COLOUR_BENCH_OUT`
//! (default: `<crate>/target/colour-bench`).

use super::colour_quality_study::EYE_HALF_MM;
use super::design::{self, Responses};
use super::flat;
use super::scene;
use super::testchart::{
    self, linear_srgb_to_oklab, linear_to_srgb_u8, save_png, srgb_u8_to_linear,
};
use super::turntable::{
    colour_poses, eye_and_lamp, legacy_responses, solve_colour_cell,
    solve_colour_cell_legacy_padded, tilted_eye_and_lamp, Options, DEFAULT_PICTURE_EXPOSURE,
    LAMP_MM, LEGACY_CODEBOOK_ENTRIES, PICTURE_HOLD, PLAIN_LEAK,
};
use crate::preset::reference_preset;
use image::{Rgba, RgbaImage};
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::time::Instant;

type V3 = [f64; 3];
type Pose = (V3, V3);

/// Cell grid per chart placement (64 x 64 = 4096 cells). Keeps full release bench
/// runtime to a few seconds while preserving fine lines/dots in contact sheets.
const CELL_GRID: usize = 64;

/// Nearest-neighbour upscale factor for contact-sheet tiles (64 * 2 = 128 px).
const TILE_SCALE: u32 = 2;

/// Border padding in pixels around and between contact-sheet tiles.
const TILE_PAD: u32 = 2;

/// Mid-radius of the DVD data ring (`reference_preset`: 24.17..57.88 mm).
const CHART_RING_RADIUS_MM: f64 = 41.0;

/// Physical square edge length of each placed chart on the disc, mm.
/// At 45 deg (1:30 o'clock), corners reach r in [26.86, 55.14] mm, staying strictly
/// inside `flat::on_ring` ([24.17, 57.88] mm).
const CHART_SIZE_MM: f64 = 20.0;

/// Disc tilt sweep in degrees (-3.0 to +3.0 in 0.5 deg steps; index 6 is 0.0 deg).
const TILT_DEGS: [f64; 13] = [-3.0, -2.5, -2.0, -1.5, -1.0, -0.5, 0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0];

/// Index of the 0.0 deg (design) tilt in `TILT_DEGS`.
const DESIGN_TILT_IDX: usize = 6;

/// Vertical head-shift perturbation in mm (+-2 cm, matching `colour_quality_study`).
const HEAD_SHIFT_MM: f64 = 20.0;

/// Strict 90th-percentile Oklab deltaE threshold for "usable tilt width".
/// In Oklab (Ottosson 2020), L spans [0, 1] (~1/100 of CIELAB L*), so 1 JND is
/// roughly 0.02 Oklab units. 0.10 Oklab units (~5 JND, ~10 CIELAB deltaE) is a
/// strict threshold for colour reproduction on diffractive media.
const USABLE_P90_THRESHOLD: f64 = 0.10;

/// Looser 90th-percentile Oklab deltaE threshold (0.15 Oklab units, ~7.5 JND) so
/// tilt-stability differences show up cleanly on charts where 0.10 gives 0 deg.
const USABLE_P90_THRESHOLD_LOOSE: f64 = 0.15;

/// Relative luminance threshold for selecting white pixels in a chart (IEC 61966-2-1
/// linear luma; ColorChecker White 9.5 has Y = 0.896, pure white has Y = 1.0).
const WHITE_LUMA_MIN: f64 = 0.85;

/// A colour cell solver evaluated by the benchmark harness.
pub trait ColourMethod: Sync {
    fn name(&self) -> &str;

    /// Optional method-specific `Responses` table (for evaluating alternate codebooks on
    /// the same luminance scale). When `None`, the shared production `Responses` is used.
    fn custom_responses(&self) -> Option<&Responses> {
        None
    }

    /// Given cell position `(x_mm, y_mm)` in disc coordinates (+x right, +y down),
    /// target sRGB in `0.0..=255.0`, target brightness scale `exposure`, the design
    /// viewing pose `(eye_mm, lamp_mm)` in disc coordinates, and precomputed codebook
    /// `Responses`, return non-negative codebook weights summing to 1.
    fn solve_cell(
        &self,
        x_mm: f64,
        y_mm: f64,
        target_srgb: [f32; 3],
        exposure: f64,
        design_pose: Pose,
        resp: &Responses,
    ) -> Vec<f32>;
}

/// Pre-rewrite baseline: `turntable::solve_colour_cell_legacy` restricted to the codebook
/// entries that existed before this branch (12 swatch + periodic motifs + plain, zero weight on
/// the new low-frequency carriers and dark entries).
pub struct ProductionBaseline {
    legacy_resp: Responses,
}

impl ProductionBaseline {
    pub fn new(shared_resp: &Responses) -> Self {
        Self { legacy_resp: legacy_responses(shared_resp) }
    }
}

impl ColourMethod for ProductionBaseline {
    fn name(&self) -> &str {
        "legacy"
    }

    fn solve_cell(
        &self,
        x_mm: f64,
        y_mm: f64,
        target_srgb: [f32; 3],
        exposure: f64,
        design_pose: Pose,
        resp: &Responses,
    ) -> Vec<f32> {
        solve_colour_cell_legacy_padded(
            x_mm,
            y_mm,
            target_srgb,
            exposure,
            PICTURE_HOLD,
            design_pose,
            &self.legacy_resp,
            resp.options,
        )
    }
}

/// New production method: robust multi-pose Oklab Gauss-Newton solver on the production codebook.
pub struct RobustOklab {
    name: String,
    poses: [(Pose, f64); 5],
    resp: Option<Responses>,
}

impl RobustOklab {
    pub fn new(opts: &Options, lamp_mm: V3) -> Self {
        Self { name: "new".to_string(), poses: colour_poses(opts, lamp_mm, 0.0), resp: None }
    }

    pub fn with_responses(name: impl Into<String>, opts: &Options, lamp_mm: V3, resp: Responses) -> Self {
        Self { name: name.into(), poses: colour_poses(opts, lamp_mm, 0.0), resp: Some(resp) }
    }
}

impl ColourMethod for RobustOklab {
    fn name(&self) -> &str {
        &self.name
    }

    fn custom_responses(&self) -> Option<&Responses> {
        self.resp.as_ref()
    }

    fn solve_cell(
        &self,
        x_mm: f64,
        y_mm: f64,
        target_srgb: [f32; 3],
        exposure: f64,
        _design_pose: Pose,
        resp: &Responses,
    ) -> Vec<f32> {
        solve_colour_cell(x_mm, y_mm, target_srgb, exposure, &self.poses, resp)
    }
}

#[derive(Clone, Copy)]
struct DiscPlacement {
    label: &'static str,
    /// Clockwise angle from 12 o'clock, degrees.
    clock_deg: f64,
}

impl DiscPlacement {
    fn centre_mm(self) -> (f64, f64) {
        let a = self.clock_deg.to_radians();
        // Disc frame has +x right, +y down, so 12 o'clock is (0, -r) and 3 o'clock is (+r, 0).
        (CHART_RING_RADIUS_MM * a.sin(), -CHART_RING_RADIUS_MM * a.cos())
    }
}

const PLACEMENTS: [DiscPlacement; 3] = [
    DiscPlacement { label: "12h", clock_deg: 0.0 },
    DiscPlacement { label: "1h30", clock_deg: 45.0 },
    DiscPlacement { label: "3h", clock_deg: 90.0 },
];

/// Relative luminance from linear sRGB (Rec. 709 / IEC 61966-2-1).
#[inline]
fn linear_luma(rgb: [f64; 3]) -> f64 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// Euclidean colour difference in Oklab.
#[inline]
fn oklab_delta_e(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dl = a[0] - b[0];
    let da = a[1] - b[1];
    let db = a[2] - b[2];
    (dl * dl + da * da + db * db).sqrt()
}

/// Forward optical evaluation of one cell at `(eye, lamp)`, matching `turntable.rs`.
fn eval_cell_linear(x: f64, y: f64, weights: &[f32], (eye, lamp): Pose, resp: &Responses) -> [f64; 3] {
    let plain = resp.options - 1;
    let (gt, gr) = scene::g_at(
        &scene::Scene { light_mm: lamp, camera_mm: eye, ..Default::default() },
        x,
        y,
    );
    let pl = resp.at(plain, gt, gr);
    let mut rgb = [0.0f64; 3];
    for (j, &wj) in weights.iter().enumerate() {
        if wj > 0.0 {
            let c = resp.at(j, gt, gr);
            let w = wj as f64;
            rgb[0] += w * c[0] as f64;
            rgb[1] += w * c[1] as f64;
            rgb[2] += w * c[2] as f64;
        }
    }
    for ch in 0..3 {
        rgb[ch] = (1.0 - PLAIN_LEAK) * rgb[ch] + PLAIN_LEAK * pl[ch] as f64;
    }
    rgb
}

/// Sample a square `RgbaImage` onto a `CELL_GRID x CELL_GRID` grid using box-area
/// averaging in sRGB u8 (exact nearest-pixel for uniform patches, antialiases thin
/// features onto the cell grid).
fn sample_chart_grid(img: &RgbaImage, grid: usize) -> Vec<[u8; 3]> {
    let (w, h) = img.dimensions();
    let mut out = Vec::with_capacity(grid * grid);
    for gy in 0..grid {
        let y0 = (gy as u32 * h) / grid as u32;
        let y1 = (((gy + 1) as u32 * h) / grid as u32).max(y0 + 1).min(h);
        for gx in 0..grid {
            let x0 = (gx as u32 * w) / grid as u32;
            let x1 = (((gx + 1) as u32 * w) / grid as u32).max(x0 + 1).min(w);
            let mut sum = [0u64; 3];
            let mut cnt = 0u64;
            for py in y0..y1 {
                for px in x0..x1 {
                    let p = img.get_pixel(px, py);
                    sum[0] += p[0] as u64;
                    sum[1] += p[1] as u64;
                    sum[2] += p[2] as u64;
                    cnt += 1;
                }
            }
            let c = cnt.max(1);
            out.push([
                ((sum[0] + c / 2) / c) as u8,
                ((sum[1] + c / 2) / c) as u8,
                ((sum[2] + c / 2) / c) as u8,
            ]);
        }
    }
    out
}

/// Compute mean and 90th-percentile of a slice of non-negative values.
fn mean_and_p90(values: &[f64]) -> (f64, f64) {
    if values.is_empty() {
        return (0.0, 0.0);
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let idx = ((sorted.len() as f64 * 0.90).ceil() as usize).saturating_sub(1).min(sorted.len() - 1);
    (mean, sorted[idx])
}

/// Contiguous tilt range around 0.0 deg where `p90 <= threshold`, in degrees.
fn usable_tilt_width_deg(tilt_p90: &[f64], threshold: f64) -> f64 {
    if tilt_p90[DESIGN_TILT_IDX] > threshold {
        return 0.0;
    }
    let mut lo = DESIGN_TILT_IDX;
    while lo > 0 && tilt_p90[lo - 1] <= threshold {
        lo -= 1;
    }
    let mut hi = DESIGN_TILT_IDX;
    while hi + 1 < TILT_DEGS.len() && tilt_p90[hi + 1] <= threshold {
        hi += 1;
    }
    TILT_DEGS[hi] - TILT_DEGS[lo]
}

struct BenchRow {
    method: String,
    chart: &'static str,
    pos: &'static str,
    design_mean_de: f64,
    design_p90_de: f64,
    sweep_mean_de: f64,
    sweep_p90_de: f64,
    usable_tilt_deg_10: f64,
    usable_tilt_deg_15: f64,
    white_rel_bright: f64,
    /// Simulated sRGB tiles for each of `TILT_DEGS` (length = `CELL_GRID * CELL_GRID`).
    tilt_tiles: Vec<Vec<[u8; 3]>>,
    /// Wall-clock time spent solving cells for this chart/placement, seconds.
    solve_secs: f64,
}

/// Build the 17-pose sweep for the production default viewing setup:
/// 13 disc tilts (-3..+3 deg in 0.5 deg steps) + 2 binocular eyes (+-EYE_HALF_MM)
/// + 2 vertical head shifts (+-HEAD_SHIFT_MM).
fn build_pose_sweep(opts: &Options, lamp_scene: V3) -> (Pose, Vec<Pose>) {
    let design_pose = eye_and_lamp(opts, lamp_scene, 0.0, 0.0);
    let mut poses = Vec::with_capacity(TILT_DEGS.len() + 4);
    for &deg in &TILT_DEGS {
        poses.push(tilted_eye_and_lamp(opts, lamp_scene, deg.to_radians(), 0.0));
    }
    // Left and right eye at half interpupillary distance.
    poses.push(eye_and_lamp(opts, lamp_scene, -EYE_HALF_MM, 0.0));
    poses.push(eye_and_lamp(opts, lamp_scene, EYE_HALF_MM, 0.0));
    // Small vertical head shift (+-20 mm; disc +y is down).
    let lamp_disc = design_pose.1;
    poses.push(([0.0, -HEAD_SHIFT_MM, opts.distance_mm], lamp_disc));
    poses.push(([0.0, HEAD_SHIFT_MM, opts.distance_mm], lamp_disc));
    (design_pose, poses)
}

/// Evaluate one `ColourMethod` on one chart at one disc placement.
fn eval_method_on_chart(
    method: &dyn ColourMethod,
    chart_name: &'static str,
    target_grid: &[[u8; 3]],
    placement: DiscPlacement,
    exposure: f64,
    design_pose: Pose,
    sweep_poses: &[Pose],
    resp: &Responses,
) -> BenchRow {
    let resp = method.custom_responses().unwrap_or(resp);
    let preset = reference_preset();
    let (cx, cy) = placement.centre_mm();
    let n = CELL_GRID;
    let inv_exp = 1.0 / exposure.max(1e-9);

    let coords: Vec<(f64, f64)> = (0..n * n)
        .map(|idx| {
            let gx = idx % n;
            let gy = idx / n;
            let x = cx + ((gx as f64 + 0.5) / n as f64 - 0.5) * CHART_SIZE_MM;
            let y = cy + ((gy as f64 + 0.5) / n as f64 - 0.5) * CHART_SIZE_MM;
            debug_assert!(
                flat::on_ring(x, y, &preset),
                "cell ({x:.2}, {y:.2}) at {} outside DVD data ring",
                placement.label
            );
            (x, y)
        })
        .collect();

    let target_lin: Vec<[f64; 3]> = target_grid
        .iter()
        .map(|p| [srgb_u8_to_linear(p[0]), srgb_u8_to_linear(p[1]), srgb_u8_to_linear(p[2])])
        .collect();
    let target_oklab: Vec<[f64; 3]> = target_lin.iter().map(|&c| linear_srgb_to_oklab(c)).collect();

    // Solve all cells in parallel.
    let t_solve = Instant::now();
    let weights: Vec<Vec<f32>> = (0..n * n)
        .into_par_iter()
        .map(|idx| {
            let (x, y) = coords[idx];
            let p = target_grid[idx];
            method.solve_cell(x, y, [p[0] as f32, p[1] as f32, p[2] as f32], exposure, design_pose, resp)
        })
        .collect();
    let solve_secs = t_solve.elapsed().as_secs_f64();

    // Evaluate all sweep poses in parallel.
    let pose_results: Vec<(f64, f64, Option<Vec<[u8; 3]>>)> = sweep_poses
        .par_iter()
        .enumerate()
        .map(|(pi, &pose)| {
            let mut des = Vec::with_capacity(n * n);
            let mut tile = if pi < TILT_DEGS.len() { Some(Vec::with_capacity(n * n)) } else { None };
            for idx in 0..n * n {
                let (x, y) = coords[idx];
                let seen = eval_cell_linear(x, y, &weights[idx], pose, resp);
                let norm = [seen[0] * inv_exp, seen[1] * inv_exp, seen[2] * inv_exp];
                let de = oklab_delta_e(linear_srgb_to_oklab(norm), target_oklab[idx]);
                des.push(de);
                if let Some(ref mut t) = tile {
                    t.push([
                        linear_to_srgb_u8(norm[0]),
                        linear_to_srgb_u8(norm[1]),
                        linear_to_srgb_u8(norm[2]),
                    ]);
                }
            }
            let (mean, p90) = mean_and_p90(&des);
            (mean, p90, tile)
        })
        .collect();

    let design_mean_de = pose_results[DESIGN_TILT_IDX].0;
    let design_p90_de = pose_results[DESIGN_TILT_IDX].1;
    let sweep_mean_de = pose_results.iter().map(|r| r.0).sum::<f64>() / pose_results.len() as f64;
    let sweep_p90_de = pose_results.iter().map(|r| r.1).sum::<f64>() / pose_results.len() as f64;

    let mut tilt_p90 = [0.0f64; TILT_DEGS.len()];
    let mut tilt_tiles = Vec::with_capacity(TILT_DEGS.len());
    for (i, res) in pose_results.into_iter().take(TILT_DEGS.len()).enumerate() {
        tilt_p90[i] = res.1;
        tilt_tiles.push(res.2.expect("tilt tile"));
    }
    let usable_tilt_deg_10 = usable_tilt_width_deg(&tilt_p90, USABLE_P90_THRESHOLD);
    let usable_tilt_deg_15 = usable_tilt_width_deg(&tilt_p90, USABLE_P90_THRESHOLD_LOOSE);

    // Mean relative brightness of white at design pose: average over chart pixels with
    // target linear luma >= WHITE_LUMA_MIN, falling back to a single white cell at centre.
    let mut white_sum = 0.0f64;
    let mut white_cnt = 0usize;
    for idx in 0..n * n {
        let ty = linear_luma(target_lin[idx]);
        if ty >= WHITE_LUMA_MIN {
            let (x, y) = coords[idx];
            let seen = eval_cell_linear(x, y, &weights[idx], design_pose, resp);
            white_sum += linear_luma(seen) / (ty * exposure.max(1e-9));
            white_cnt += 1;
        }
    }
    let white_rel_bright = if white_cnt > 0 {
        white_sum / white_cnt as f64
    } else {
        let w = method.solve_cell(cx, cy, [255.0, 255.0, 255.0], exposure, design_pose, resp);
        let seen = eval_cell_linear(cx, cy, &w, design_pose, resp);
        linear_luma(seen) / exposure.max(1e-9)
    };

    BenchRow {
        method: method.name().to_string(),
        chart: chart_name,
        pos: placement.label,
        design_mean_de,
        design_p90_de,
        sweep_mean_de,
        sweep_p90_de,
        usable_tilt_deg_10,
        usable_tilt_deg_15,
        white_rel_bright,
        tilt_tiles,
        solve_secs,
    }
}

/// Blit one `CELL_GRID x CELL_GRID` tile onto `sheet` at `(ox, oy)` with `TILE_SCALE`.
fn blit_tile(sheet: &mut RgbaImage, tile: &[[u8; 3]], ox: u32, oy: u32) {
    let n = CELL_GRID as u32;
    for gy in 0..n {
        for gx in 0..n {
            let c = tile[(gy * n + gx) as usize];
            let px = Rgba([c[0], c[1], c[2], 255]);
            for sy in 0..TILE_SCALE {
                for sx in 0..TILE_SCALE {
                    sheet.put_pixel(ox + gx * TILE_SCALE + sx, oy + gy * TILE_SCALE + sy, px);
                }
            }
        }
    }
}

/// Render a contact sheet: one row per method, first column = target, remaining columns
/// = simulated appearance across `TILT_DEGS` (-3.0 to +3.0 deg in 0.5 deg steps).
fn build_contact_sheet(target_grid: &[[u8; 3]], rows: &[&BenchRow]) -> RgbaImage {
    let cols = 1 + TILT_DEGS.len() as u32;
    let n_rows = rows.len() as u32;
    let tile_px = CELL_GRID as u32 * TILE_SCALE;
    let w = cols * tile_px + (cols + 1) * TILE_PAD;
    let h = n_rows * tile_px + (n_rows + 1) * TILE_PAD;
    let mut sheet = RgbaImage::from_pixel(w, h, Rgba([32, 32, 32, 255]));
    for (ri, row) in rows.iter().enumerate() {
        let oy = TILE_PAD + ri as u32 * (tile_px + TILE_PAD);
        blit_tile(&mut sheet, target_grid, TILE_PAD, oy);
        for (ti, tile) in row.tilt_tiles.iter().enumerate() {
            let ox = TILE_PAD + (ti as u32 + 1) * (tile_px + TILE_PAD);
            blit_tile(&mut sheet, tile, ox, oy);
        }
    }
    sheet
}

fn bench_output_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("COLOUR_BENCH_OUT") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("colour-bench")
}

/// Run the benchmark for a list of methods, write PNGs, and print the markdown report.
pub fn run_bench(methods: &[&dyn ColourMethod]) {
    let t0 = Instant::now();
    let preset = reference_preset();
    let bit_um = preset.channel_bit_length_nm * 1e-3;
    let shared = design::shared_codebook(bit_um);
    let resp = &shared.1;

    let opts = Options::default();
    let exposure = DEFAULT_PICTURE_EXPOSURE;
    let (design_pose, sweep_poses) = build_pose_sweep(&opts, LAMP_MM);

    let out_dir = bench_output_dir();
    std::fs::create_dir_all(&out_dir).expect("create colour-bench output dir");

    let charts = testchart::all();
    let mut all_rows: Vec<BenchRow> = Vec::new();
    let mut saved_paths: Vec<PathBuf> = Vec::new();

    for (chart_name, img) in &charts {
        let target_path = out_dir.join(format!("target_{chart_name}.png"));
        save_png(img, &target_path).expect("save target PNG");
        saved_paths.push(target_path);

        let target_grid = sample_chart_grid(img, CELL_GRID);
        for &placement in &PLACEMENTS {
            let start_idx = all_rows.len();
            for &method in methods {
                let row = eval_method_on_chart(
                    method,
                    chart_name,
                    &target_grid,
                    placement,
                    exposure,
                    design_pose,
                    &sweep_poses,
                    resp,
                );
                all_rows.push(row);
            }
            let sheet_rows: Vec<&BenchRow> = all_rows[start_idx..].iter().collect();
            let sheet = build_contact_sheet(&target_grid, &sheet_rows);
            let sheet_path = out_dir.join(format!("sheet_{chart_name}_{}.png", placement.label));
            save_png(&sheet, &sheet_path).expect("save contact sheet PNG");
            saved_paths.push(sheet_path);
        }
    }

    let elapsed = t0.elapsed().as_secs_f64();
    println!();
    println!(
        "Colour benchmark: grid={}x{}, chart={}mm at r={}mm, lamp={:?}, dist={}mm, exp={}, p90_thr={:.2}/{:.2} Oklab, poses={} ({} tilts -3..+3 deg, +-{}mm eyes, +-{}mm head shift)",
        CELL_GRID,
        CELL_GRID,
        CHART_SIZE_MM,
        CHART_RING_RADIUS_MM,
        LAMP_MM,
        opts.distance_mm,
        exposure,
        USABLE_P90_THRESHOLD,
        USABLE_P90_THRESHOLD_LOOSE,
        sweep_poses.len(),
        TILT_DEGS.len(),
        EYE_HALF_MM,
        HEAD_SHIFT_MM,
    );
    println!();
    println!("| Method | Chart | Pos | Design mean dE | Design p90 dE | Sweep mean dE | Sweep p90 dE | Usable @0.10 (deg) | Usable @0.15 (deg) | White rel Y |");
    println!("| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |");
    for r in &all_rows {
        println!(
            "| {} | {} | {} | {:.4} | {:.4} | {:.4} | {:.4} | {:.1} | {:.1} | {:.3} |",
            r.method,
            r.chart,
            r.pos,
            r.design_mean_de,
            r.design_p90_de,
            r.sweep_mean_de,
            r.sweep_p90_de,
            r.usable_tilt_deg_10,
            r.usable_tilt_deg_15,
            r.white_rel_bright,
        );
    }

    println!();
    println!("Position averages (across all {} charts):", charts.len());
    println!();
    println!("| Method | Pos | Design mean dE | Design p90 dE | Sweep mean dE | Sweep p90 dE | Usable @0.10 (deg) | Usable @0.15 (deg) | White rel Y |");
    println!("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |");
    for &method in methods {
        for &placement in &PLACEMENTS {
            let matching: Vec<&BenchRow> = all_rows
                .iter()
                .filter(|r| r.method == method.name() && r.pos == placement.label)
                .collect();
            let m = matching.len() as f64;
            let avg = |f: fn(&BenchRow) -> f64| matching.iter().map(|r| f(r)).sum::<f64>() / m;
            println!(
                "| {} | {} | {:.4} | {:.4} | {:.4} | {:.4} | {:.1} | {:.1} | {:.3} |",
                method.name(),
                placement.label,
                avg(|r| r.design_mean_de),
                avg(|r| r.design_p90_de),
                avg(|r| r.sweep_mean_de),
                avg(|r| r.sweep_p90_de),
                avg(|r| r.usable_tilt_deg_10),
                avg(|r| r.usable_tilt_deg_15),
                avg(|r| r.white_rel_bright),
            );
        }
    }

    println!();
    println!("Solve timing (across {} cells per method, parallel):", charts.len() * PLACEMENTS.len() * CELL_GRID * CELL_GRID);
    println!();
    println!("| Method | Total solve (s) | Wall us/cell |");
    println!("| --- | ---: | ---: |");
    let cells_per_method = (charts.len() * PLACEMENTS.len() * CELL_GRID * CELL_GRID) as f64;
    for &method in methods {
        let total_s: f64 = all_rows.iter().filter(|r| r.method == method.name()).map(|r| r.solve_secs).sum();
        println!("| {} | {:.3} | {:.2} |", method.name(), total_s, (total_s * 1e6) / cells_per_method);
    }

    println!();
    println!("Output directory: {} ({} PNGs written in {:.2}s)", out_dir.display(), saved_paths.len(), elapsed);
}

#[test]
#[ignore]
fn colour_bench() {
    let preset = reference_preset();
    let bit_um = preset.channel_bit_length_nm * 1e-3;
    let shared = design::shared_codebook(bit_um);
    let (cb, resp) = (&shared.0, &shared.1);

    println!(
        "Codebook entries: legacy={} (+plain = {}), new={} (+plain = {})",
        LEGACY_CODEBOOK_ENTRIES,
        LEGACY_CODEBOOK_ENTRIES + 1,
        cb.entries.len(),
        resp.options,
    );

    let opts = Options::default();
    let legacy = ProductionBaseline::new(resp);
    let new = RobustOklab::new(&opts, LAMP_MM);
    run_bench(&[&legacy, &new]);
}

/// Output directory for `colour_ab_disc` (`$COLOUR_AB_OUT`, default `<crate>/target/colour-ab`).
fn ab_output_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("COLOUR_AB_OUT") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("colour-ab")
}

/// Load a user calibration preset from `$COLOUR_AB_PRESET`, or fall back to `reference_preset()`.
///
/// Accepts either Discratcher's `presets.json` array (the preset named by `$COLOUR_AB_PRESET_ID`,
/// else the first DVD preset), a single exported `DiscGeometryPreset` JSON file, or a
/// `disc-presets.json` file.
fn load_ab_preset() -> (crate::preset::DiscGeometryPreset, bool) {
    if let Ok(path) = std::env::var("COLOUR_AB_PRESET") {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            let text = std::fs::read_to_string(trimmed)
                .unwrap_or_else(|e| panic!("failed to read COLOUR_AB_PRESET '{trimmed}': {e}"));
            if let Ok(list) = serde_json::from_str::<Vec<crate::preset::DiscGeometryPreset>>(&text) {
                let want = std::env::var("COLOUR_AB_PRESET_ID").ok();
                let dvd = list
                    .into_iter()
                    .find(|p| p.media == crate::media::Media::Dvd && want.as_deref().is_none_or(|id| p.id == id))
                    .unwrap_or_else(|| panic!("COLOUR_AB_PRESET '{trimmed}' contains no DVD preset"));
                let preset = crate::preset::complete(dvd)
                    .unwrap_or_else(|e| panic!("invalid DVD preset in '{trimmed}': {e}"));
                return (preset, true);
            }
            let imported = crate::preset::parse_imported(&text)
                .unwrap_or_else(|e| panic!("failed to parse COLOUR_AB_PRESET '{trimmed}': {e}"));
            let preset = imported
                .into_iter()
                .map(|i| i.preset)
                .find(|p| p.media == crate::media::Media::Dvd)
                .unwrap_or_else(|| panic!("COLOUR_AB_PRESET '{trimmed}' contains no DVD preset"));
            return (preset, true);
        }
    }
    (reference_preset(), false)
}

/// Build the 2x2 square composite test picture for the A/B comparison disc:
/// top-left = `colorchecker_24`, top-right = `skin_tone_ramp`,
/// bottom-left = `hue_wheel`, bottom-right = `grey_ramp`, separated by thin black gutters,
/// plus a top black gutter band whose top-left corner holds `marker_blocks` (1 = old/legacy,
/// 2 = new) plain-white square orientation blocks large enough (~2.4 mm) to read by eye on a
/// burned disc.
fn build_ab_composite(size: u32, marker_blocks: u32) -> RgbaImage {
    let gutter: u32 = (size / 64).max(4);
    let block: u32 = (size * 52 / 512).max(8);
    let block_gap: u32 = (size * 28 / 512).max(4);
    let band_gap: u32 = gutter * 2;
    let top_band: u32 = gutter + block + band_gap;
    let quad = (size - top_band - 2 * gutter) / 2;
    let side = (size - (2 * quad + gutter)) / 2;

    let tl = testchart::colorchecker_24(quad);
    let tr = testchart::skin_tone_ramp(quad);
    let bl = testchart::hue_wheel(quad);
    let br = testchart::grey_ramp(quad);

    let mut out = RgbaImage::from_pixel(size, size, Rgba([0, 0, 0, 255]));
    let placements = [
        (&tl, side, top_band),
        (&tr, side + quad + gutter, top_band),
        (&bl, side, top_band + quad + gutter),
        (&br, side + quad + gutter, top_band + quad + gutter),
    ];
    for (src, ox, oy) in placements {
        for y in 0..quad {
            for x in 0..quad {
                out.put_pixel(ox + x, oy + y, *src.get_pixel(x, y));
            }
        }
    }

    // Plain white orientation blocks in the top-left gutter corner (1 = old, 2 = new).
    let white = Rgba([255, 255, 255, 255]);
    for b in 0..marker_blocks {
        let bx = side + b * (block + block_gap);
        let by = gutter;
        for y in by..(by + block).min(size) {
            for x in bx..(bx + block).min(size) {
                out.put_pixel(x, y, white);
            }
        }
    }
    out
}

/// Render a simulated preview tile of one A/B picture directly from `solved` weights at `tilt_deg`.
/// `phi_rad` is the turntable angle of that position (0 for Position A, pi for Position B).
/// Samples in the viewer's upright frame so both positions render upright and directly comparable.
fn render_ab_tile(
    solved: &design::Solved,
    resp: &Responses,
    opts: &Options,
    preset: &crate::preset::DiscGeometryPreset,
    ring_mid_mm: f64,
    pic_size_mm: f64,
    phi_rad: f64,
    tilt_deg: f64,
    exposure: f64,
    grid: usize,
) -> (Vec<[u8; 3]>, Vec<[f64; 3]>) {
    let pose = tilted_eye_and_lamp(opts, LAMP_MM, tilt_deg.to_radians(), phi_rad);
    let inv_exp = 1.0 / exposure.max(1e-9);
    let ro2 = 2.0 * preset.outer_radius_mm;
    let (s_phi, c_phi) = phi_rad.sin_cos();

    let pixels: Vec<([u8; 3], [f64; 3])> = (0..grid * grid)
        .into_par_iter()
        .map(|idx| {
            let gx = idx % grid;
            let gy = idx / grid;
            // Upright viewer coordinates in the position's own frame (centred at 12 o'clock).
            let lx = ((gx as f64 + 0.5) / grid as f64 - 0.5) * pic_size_mm;
            let ly = -ring_mid_mm + ((gy as f64 + 0.5) / grid as f64 - 0.5) * pic_size_mm;
            // Map to disc coordinates by rotating by +phi_rad (inverse of flat::Picture's -phi_rad).
            let x = lx * c_phi - ly * s_phi;
            let y = lx * s_phi + ly * c_phi;
            let (u, v) = (0.5 + x / ro2, 0.5 + y / ro2);
            let w = solved.cell(u, v).expect("AB picture sample must lie inside solve grid");
            let seen = eval_cell_linear(x, y, w, pose, resp);
            let norm = [seen[0] * inv_exp, seen[1] * inv_exp, seen[2] * inv_exp];
            let srgb = [
                linear_to_srgb_u8(norm[0]),
                linear_to_srgb_u8(norm[1]),
                linear_to_srgb_u8(norm[2]),
            ];
            (srgb, norm)
        })
        .collect();

    let mut srgb = Vec::with_capacity(grid * grid);
    let mut lin = Vec::with_capacity(grid * grid);
    for (c, l) in pixels {
        srgb.push(c);
        lin.push(l);
    }
    (srgb, lin)
}

/// Blit an arbitrary `grid x grid` RGB tile onto `sheet` at `(ox, oy)` with nearest-neighbour `scale`.
fn blit_square_tile(sheet: &mut RgbaImage, tile: &[[u8; 3]], grid: u32, scale: u32, ox: u32, oy: u32) {
    for gy in 0..grid {
        for gx in 0..grid {
            let c = tile[(gy * grid + gx) as usize];
            let px = Rgba([c[0], c[1], c[2], 255]);
            for sy in 0..scale {
                for sx in 0..scale {
                    sheet.put_pixel(ox + gx * scale + sx, oy + gy * scale + sy, px);
                }
            }
        }
    }
}

/// Build a burnable A/B comparison DVD-R ISO plus target and simulated preview PNGs.
///
/// Places the 2x2 composite test picture twice, 180 degrees apart on the disc, with a
/// plain-white orientation marker in the top-left gutter corner so the two halves can be told
/// apart in the hand (one white block = old, two = new):
/// - Position A (turn 0 deg, 12 o'clock on the disc, one white block): legacy single-pose
///   linear-RGB solver restricted to the pre-rewrite codebook (swatch + periodic motifs + plain).
/// - Position B (turn 180 deg, 6 o'clock on the disc, two white blocks): production multi-pose
///   Oklab solver with the full production codebook (including low-frequency carriers and dark entries).
///
/// Run with:
/// `cargo test -p disc-core --release colour_ab_disc -- --ignored --nocapture`
///
/// Environment variables:
/// - `COLOUR_AB_OUT`: output directory (default: `<crate>/target/colour-ab`).
/// - `COLOUR_AB_PRESET`: path to a DVD calibration preset JSON file. On macOS, Discratcher
///   saves user calibrations at:
///   `~/Library/Application Support/dev.popcornboom.discratcher/presets.json`
///   You can point `COLOUR_AB_PRESET` directly at that file (the first DVD preset is used)
///   or at a single preset exported from the app. If unset, `reference_preset()` is used with
///   a loud warning (never burn a real disc with the reference preset).
#[test]
#[ignore]
fn colour_ab_disc() {
    use super::codebook;
    use super::frame::{frame_slots, main_byte_bit};
    use super::model3d::{Item, Position, Scene, SceneImage};
    use super::turntable::solve_with_legacy_pictures;
    use crate::artwork::Layer;
    use crate::ecma267::{build_scrambler_lut, seed_index, xor_sector, SECTOR_BYTES, SECTOR_CHANNEL_BITS};
    use crate::spiral::Spiral;
    use std::sync::atomic::AtomicBool;

    let t_total = Instant::now();
    let out_dir = ab_output_dir();
    std::fs::create_dir_all(&out_dir).expect("create colour-ab output dir");

    let (preset, from_env) = load_ab_preset();
    if !from_env {
        println!();
        println!("=========================================================================");
        println!("WARNING: COLOUR_AB_PRESET is not set; using reference_preset()!");
        println!("A real DVD-R burn MUST use your own drive/media calibration preset.");
        println!("On macOS, Discratcher saves calibrations at:");
        println!("  ~/Library/Application Support/dev.popcornboom.discratcher/presets.json");
        println!("Re-run with COLOUR_AB_PRESET=/path/to/preset.json before burning.");
        println!("=========================================================================");
        println!();
    } else {
        println!(
            "Loaded calibration preset: id='{}', drive='{}', media='{}', stamper='{}', r=[{:.2}, {:.2}] mm, sectors={}",
            preset.id,
            preset.drive_model,
            preset.media_id,
            preset.stamper_code,
            preset.inner_radius_mm,
            preset.outer_radius_mm,
            preset.total_sectors,
        );
    }

    // 1. Build and save the two composite target PNGs (512 x 512 px):
    // one white block in the top-left gutter corner = old (legacy), two = new.
    let target_legacy = build_ab_composite(testchart::DEFAULT_SIZE, 1);
    let target_new = build_ab_composite(testchart::DEFAULT_SIZE, 2);
    let target_legacy_path = out_dir.join("ab_target_legacy.png");
    let target_new_path = out_dir.join("ab_target_new.png");
    save_png(&target_legacy, &target_legacy_path).expect("save ab_target_legacy.png");
    save_png(&target_new, &target_new_path).expect("save ab_target_new.png");

    // 2. Choose picture size and radial placement inside the 12 o'clock sweet spot.
    // The DVD data ring spans [inner_radius_mm, outer_radius_mm] (~[24.17, 57.88] mm, width 33.7 mm).
    // Centring a 24 mm square at mid-ring (~41.0 mm) keeps:
    // - inner edge at ~29.0 mm (> 4.8 mm inside inner_radius_mm),
    // - top corners at hypot(12, 53) = ~54.4 mm (> 3.5 mm inside outer_radius_mm),
    // - every pixel within +-22.5 deg of 12 o'clock (where tangential g_t is strongest),
    // - large enough for comfortable naked-eye comparison of all 4 sub-charts on a 120 mm disc,
    // - wide 58 mm hub gap between Position A (12 o'clock) and Position B (6 o'clock).
    let ring_mid_mm = 0.5 * (preset.inner_radius_mm + preset.outer_radius_mm);
    let ring_span_mm = preset.outer_radius_mm - preset.inner_radius_mm;
    let pic_size_mm = 24.0_f64.min((ring_span_mm - 8.0).max(16.0));
    let half = 0.5 * pic_size_mm;
    let inner_edge_mm = ring_mid_mm - half;
    let outer_corner_mm = half.hypot(ring_mid_mm + half);
    let max_clock_deg = half.atan2(inner_edge_mm).to_degrees();

    for phi_deg in [0.0f64, 180.0] {
        let (s, c) = phi_deg.to_radians().sin_cos();
        for dx in [-half, half] {
            for dy in [-half, half] {
                let lx = dx;
                let ly = -ring_mid_mm + dy;
                let x = lx * c - ly * s;
                let y = lx * s + ly * c;
                assert!(
                    flat::on_ring(x, y, &preset),
                    "corner ({x:.2}, {y:.2}) at phi={phi_deg} deg outside data ring"
                );
            }
        }
    }

    // 3. Construct a real model3d::Scene with two positions 180 deg apart.
    let across = 2.0 * preset.outer_radius_mm;
    let make_pic = |id: &str, name: &str, img: &RgbaImage, path: &Path| {
        let layer = Layer {
            path: path.to_string_lossy().into_owned(),
            x: 0.0,
            y: -ring_mid_mm / across,
            size: pic_size_mm / across,
            ..Layer::plain()
        };
        Item::Picture(SceneImage {
            id: id.into(),
            name: name.into(),
            width: img.width(),
            height: img.height(),
            colour: true,
            exposure: None,
            layer,
        })
    };
    let pos_a = Position {
        id: "pos-a-legacy".into(),
        name: "Position A (legacy, turn 0)".into(),
        phi_deg: 0.0,
        crops: vec![],
        neutral: None,
        spin: false,
        items: vec![make_pic("ab-legacy", "Legacy A/B composite", &target_legacy, &target_legacy_path)],
    };
    let pos_b = Position {
        id: "pos-b-new".into(),
        name: "Position B (new, turn 180)".into(),
        phi_deg: 180.0,
        crops: vec![],
        neutral: None,
        spin: false,
        items: vec![make_pic("ab-new", "New A/B composite", &target_new, &target_new_path)],
    };
    let scene = Scene::of(vec![pos_a, pos_b]);

    // 4. Solve with the real turntable::solve pipeline (legacy hook on Position A only).
    let t_solve = Instant::now();
    let bit_um = preset.channel_bit_length_nm * 1e-3;
    let shared = design::shared_codebook(bit_um);
    let (cb, resp) = (&shared.0, &shared.1);
    let opts = Options::default();
    let solution = solve_with_legacy_pictures(&scene, &opts, cb, resp, &preset, &["ab-legacy"])
        .expect("solve A/B comparison scene");
    let solve_secs = t_solve.elapsed().as_secs_f64();

    // 5. Render side-by-side simulated previews at tilts -2, 0, +2 deg (legacy row, new row).
    let t_preview = Instant::now();
    let preview_tilts = [-2.0f64, 0.0, 2.0];
    let preview_grid: usize = 128;
    let preview_scale: u32 = 2;
    let preview_pad: u32 = 4;
    let rows_spec: [(&str, f64, &RgbaImage); 2] = [
        ("legacy (Pos A, turn 0,   1 block)", 0.0f64, &target_legacy),
        ("new    (Pos B, turn 180, 2 blocks)", 180.0f64, &target_new),
    ];
    let tile_px = preview_grid as u32 * preview_scale;
    let cols = 1 + preview_tilts.len() as u32;
    let sheet_w = cols * tile_px + (cols + 1) * preview_pad;
    let sheet_h = rows_spec.len() as u32 * tile_px + (rows_spec.len() as u32 + 1) * preview_pad;
    let mut preview_sheet = RgbaImage::from_pixel(sheet_w, sheet_h, Rgba([32, 32, 32, 255]));

    println!("Simulated A/B preview Oklab dE (mean / p90) at tilts -2, 0, +2 deg:");
    for (ri, (label, phi_deg, target_img)) in rows_spec.iter().enumerate() {
        let target_grid = sample_chart_grid(target_img, preview_grid);
        let target_oklab: Vec<[f64; 3]> = target_grid
            .iter()
            .map(|p| {
                linear_srgb_to_oklab([
                    srgb_u8_to_linear(p[0]),
                    srgb_u8_to_linear(p[1]),
                    srgb_u8_to_linear(p[2]),
                ])
            })
            .collect();
        let oy = preview_pad + ri as u32 * (tile_px + preview_pad);
        blit_square_tile(&mut preview_sheet, &target_grid, preview_grid as u32, preview_scale, preview_pad, oy);
        let mut metrics = Vec::with_capacity(preview_tilts.len());
        for (ti, &tilt) in preview_tilts.iter().enumerate() {
            let (tile_srgb, tile_lin) = render_ab_tile(
                &solution.solved,
                resp,
                &opts,
                &preset,
                ring_mid_mm,
                pic_size_mm,
                phi_deg.to_radians(),
                tilt,
                DEFAULT_PICTURE_EXPOSURE,
                preview_grid,
            );
            let ox = preview_pad + (ti as u32 + 1) * (tile_px + preview_pad);
            blit_square_tile(&mut preview_sheet, &tile_srgb, preview_grid as u32, preview_scale, ox, oy);
            let des: Vec<f64> = tile_lin
                .iter()
                .zip(&target_oklab)
                .map(|(&seen, &tgt)| oklab_delta_e(linear_srgb_to_oklab(seen), tgt))
                .collect();
            let (mean, p90) = mean_and_p90(&des);
            metrics.push(format!("{tilt:+.0}deg={mean:.4}/{p90:.4}"));
        }
        println!("  {label}: {}", metrics.join(", "));
    }
    let preview_path = out_dir.join("ab_preview.png");
    save_png(&preview_sheet, &preview_path).expect("save ab_preview.png");
    let preview_secs = t_preview.elapsed().as_secs_f64();

    // 6. Build the burnable DVD-R ISO through the real design::build_iso path.
    let t_iso = Instant::now();
    let iso_path = out_dir.join("colour_ab.iso");
    let iso_str = iso_path.to_str().expect("UTF-8 ISO path");
    let sum = design::build_iso(
        &preset,
        cb,
        &solution.solved,
        None,
        None,
        iso_str,
        &AtomicBool::new(false),
        &|_| {},
    )
    .expect("build A/B comparison ISO");
    let iso_secs = t_iso.elapsed().as_secs_f64();
    assert_eq!(sum.total_sectors, preset.total_sectors);

    // 7. Verify the written ISO (system area plain + choice-free re-encode of picture frames).
    let t_verify = Instant::now();
    let iso_file = std::fs::File::open(&iso_path).expect("open written ISO");
    let iso_size = iso_file.metadata().expect("ISO metadata").len();
    assert_eq!(iso_size, preset.total_sectors as u64 * SECTOR_BYTES as u64);
    let mmap = unsafe { memmap2::Mmap::map(&iso_file).expect("mmap written ISO") };
    crate::iso9660::tests::assert_system_area(&mmap, crate::iso9660::HOLO_VOLUME, preset.total_sectors);

    let lut = build_scrambler_lut();
    let slots = frame_slots();
    let spiral = Spiral::new(preset.spiral_params()).expect("spiral");
    // Inset by one solve-grid cell (~0.23 mm) so boundary slots that quantise to an adjacent
    // disc-background cell (which uses the production dark background entry) are not misattributed
    // to Position A's picture solver.
    let interior_half = half - across / opts.grid as f64;
    let in_pos_a = |x: f64, y: f64| x.abs() <= half && (y + ring_mid_mm).abs() <= half;
    let in_pos_b = |x: f64, y: f64| x.abs() <= half && (y - ring_mid_mm).abs() <= half;
    let in_pos_a_interior = |x: f64, y: f64| x.abs() <= interior_half && (y + ring_mid_mm).abs() <= interior_half;
    let in_pos_b_interior = |x: f64, y: f64| x.abs() <= interior_half && (y - ring_mid_mm).abs() <= interior_half;

    // Sample across the full disc (~2,300 sectors) and verify every frame slot inside both
    // pictures re-encodes choice-free, and that Position A's interior never uses post-rewrite entries.
    let step = (preset.total_sectors / 2300).max(1);
    let mut checked_a = 0usize;
    let mut checked_b = 0usize;
    let mut new_entries_used_in_b = 0usize;
    let mut sec = vec![0u8; SECTOR_BYTES];
    let mut lba = crate::iso9660::SYSTEM_HEAD_SECTORS as u32;
    let last_lba = preset.total_sectors.saturating_sub(crate::iso9660::SYSTEM_TAIL_SECTORS as u32);
    while lba < last_lba {
        let off = lba as usize * SECTOR_BYTES;
        sec.copy_from_slice(&mmap[off..off + SECTOR_BYTES]);
        xor_sector(&lut, lba, &mut sec);
        let key = &lut[seed_index(lba)];
        for slot in &slots {
            let mid = lba as f64 * SECTOR_CHANNEL_BITS as f64
                + main_byte_bit(slot.first) as f64
                + slot.len as f64 * 8.0;
            let (r, th) = spiral.locate(mid);
            let (x, y) = (r * th.cos(), r * th.sin());
            let is_a = in_pos_a(x, y);
            let is_b = in_pos_b(x, y);
            if !is_a && !is_b {
                continue;
            }
            let bytes = &sec[slot.first..slot.first + slot.len];
            let is_plain = bytes == &key[slot.first..slot.first + slot.len];
            if !is_plain {
                assert!(
                    codebook::choice_free(bytes),
                    "non-choice-free picture frame at lba={lba}, slot={}, pos={}",
                    slot.first,
                    if is_a { "A" } else { "B" }
                );
                if in_pos_a_interior(x, y) {
                    let is_new_entry = cb.entries[LEGACY_CODEBOOK_ENTRIES..]
                        .iter()
                        .any(|e| &e.bytes[..slot.len] == bytes);
                    assert!(
                        !is_new_entry,
                        "Position A (legacy) must not use post-rewrite codebook entries (lba={lba})"
                    );
                } else if in_pos_b_interior(x, y)
                    && cb.entries[LEGACY_CODEBOOK_ENTRIES..]
                        .iter()
                        .any(|e| &e.bytes[..slot.len] == bytes)
                {
                    new_entries_used_in_b += 1;
                }
            }
            if is_a {
                checked_a += 1;
            } else {
                checked_b += 1;
            }
        }
        lba += step;
    }
    assert!(checked_a > 0, "expected sampled picture frames inside Position A");
    assert!(checked_b > 0, "expected sampled picture frames inside Position B");
    let verify_secs = t_verify.elapsed().as_secs_f64();
    let total_secs = t_total.elapsed().as_secs_f64();

    let marker_block_mm = pic_size_mm * 52.0 / 512.0;
    let marker_gap_mm = pic_size_mm * 28.0 / 512.0;
    println!();
    println!("A/B comparison disc ready:");
    println!("  ISO:     {} ({} bytes, {:.2} GiB)", iso_path.display(), iso_size, iso_size as f64 / (1024.0 * 1024.0 * 1024.0));
    println!("  Targets: {} (old, 1 block), {} (new, 2 blocks)", target_legacy_path.display(), target_new_path.display());
    println!("  Preview: {} (rows: top=legacy Pos A [1 block], bottom=new Pos B [2 blocks]; cols: target, -2, 0, +2 deg)", preview_path.display());
    println!(
        "  Picture: {:.1} x {:.1} mm square centred at r={:.2} mm (inner edge {:.2} mm, outer corner {:.2} mm, max clock angle +-{:.1} deg)",
        pic_size_mm, pic_size_mm, ring_mid_mm, inner_edge_mm, outer_corner_mm, max_clock_deg
    );
    println!(
        "  Marker:  top-left gutter corner, {:.2} x {:.2} mm plain-white block(s) ({:.2} mm gap); one white block = old, two = new",
        marker_block_mm, marker_block_mm, marker_gap_mm
    );
    println!("  Halves (one white block = old, two = new):");
    println!("    Position A (turn   0 deg, 12 o'clock on disc, 1 white block)  = LEGACY (old single-pose linear-RGB solver + pre-rewrite codebook)");
    println!("    Position B (turn 180 deg,  6 o'clock on disc, 2 white blocks) = NEW    (robust multi-pose Oklab solver + production codebook)");
    println!("  How to view:");
    println!(
        "    Place a point lamp at {:?} mm (15 cm right, 40 cm above disc centre) and look from [0, 0, {:.0}] mm.",
        LAMP_MM, opts.distance_mm
    );
    println!("    Tell the halves apart by the top-left gutter corner: one white block = old, two = new.");
    println!("    Inspect one half upright at 12 o'clock (try gentle +-2 deg left/right tilts),");
    println!("    then rotate the disc 180 degrees to bring the other half to 12 o'clock under the exact same lamp/eye setup and compare.");
    println!(
        "  Verified: ISO 9660 system area plain & readable; choice-free re-encode OK on {} Pos A frames (0 new entries) and {} Pos B frames ({} new-entry frames).",
        checked_a, checked_b, new_entries_used_in_b
    );
    println!(
        "  Timing: solve={solve_secs:.2}s, preview={preview_secs:.2}s, build_iso={iso_secs:.2}s, verify={verify_secs:.2}s, total={total_secs:.2}s"
    );
}

#[test]
#[ignore]
fn carrier_family_sweep() {
    use super::codebook::{
        self, build_narrow_carrier_family, log_spaced_centres, reachable_cycle_band,
        search_periodic_carriers, Codebook, DSV_SOFT, HALF_BAND,
    };
    use super::design::{DEFAULT_SIGMA_R, DEFAULT_SOURCE_BLUR};

    let preset = reference_preset();
    let bit_um = preset.channel_bit_length_nm * 1e-3;

    let (cyc_lo, cyc_hi) = reachable_cycle_band(bit_um);
    println!("Karp cycle bounds at bit_um={bit_um:.4}: [{cyc_lo:.4}, {cyc_hi:.4}] /um");

    // Check periodic-carrier reachability across 0.22..1.25 /um (24 log-spaced targets).
    let targets24 = log_spaced_centres(0.22, 1.25, 24);
    let per24 = search_periodic_carriers(&targets24, bit_um, HALF_BAND, DSV_SOFT);
    println!("1-3B periodic carrier reachability (24 log targets 0.22..1.25 /um):");
    for (f0, ent) in targets24.iter().zip(&per24) {
        match ent {
            Some(e) => println!("  f0={f0:.3} -> purity={:.3}, dsv={}, head={:02X?}", e.purity, e.dsv_peak, &e.bytes[..3]),
            None => println!("  f0={f0:.3} -> none"),
        }
    }

    let swatch = design::swatch_codebook(bit_um);
    let base_cb = codebook::designer_extend(&swatch);
    let swatch_len = swatch.entries.len();
    let opts = Options::default();
    let exposure = DEFAULT_PICTURE_EXPOSURE;
    let (design_pose, sweep_poses) = build_pose_sweep(&opts, LAMP_MM);
    let charts = testchart::all();
    let grids: Vec<(&'static str, Vec<[u8; 3]>)> =
        charts.iter().map(|(name, img)| (*name, sample_chart_grid(img, CELL_GRID))).collect();

    let eval_cb = |label: &str, extra: &[codebook::Entry]| {
        let mut entries = base_cb.entries.clone();
        entries.extend_from_slice(extra);
        let n_entries = entries.len();
        let cb = Codebook { bit_um, entries };
        let resp = design::responses_with_ref_peak(
            &cb,
            swatch_len,
            bit_um,
            DEFAULT_SOURCE_BLUR,
            DEFAULT_SIGMA_R,
        );
        let method = RobustOklab::with_responses(label, &opts, LAMP_MM, resp);
        let dummy = &design::shared_codebook(bit_um).1;
        let mut rows = Vec::new();
        for (name, grid) in &grids {
            for &pl in &[PLACEMENTS[0], PLACEMENTS[1]] {
                rows.push(eval_method_on_chart(
                    &method,
                    name,
                    grid,
                    pl,
                    exposure,
                    design_pose,
                    &sweep_poses,
                    dummy,
                ));
            }
        }
        let total_solve: f64 = rows.iter().map(|r| r.solve_secs).sum();
        let us_per_cell = total_solve * 1e6 / (rows.len() * CELL_GRID * CELL_GRID) as f64;
        for &pos in &["12h", "1h30"] {
            let m: Vec<&BenchRow> = rows.iter().filter(|r| r.pos == pos).collect();
            let k = m.len() as f64;
            let avg = |f: fn(&BenchRow) -> f64| m.iter().map(|r| f(r)).sum::<f64>() / k;
            println!(
                "| {:<26} | {:>3} | {:>4} | {:.4} | {:.4} | {:.4} | {:.4} | {:.1} | {:.1} | {:.3} | {:>6.1} |",
                label,
                n_entries,
                pos,
                avg(|r| r.design_mean_de),
                avg(|r| r.design_p90_de),
                avg(|r| r.sweep_mean_de),
                avg(|r| r.sweep_p90_de),
                avg(|r| r.usable_tilt_deg_10),
                avg(|r| r.usable_tilt_deg_15),
                avg(|r| r.white_rel_bright),
                us_per_cell,
            );
        }
    };

    let f_lo = 0.28;
    let f_hi = 1.25;
    let iters = 20_000;

    println!();
    println!("| Variant                    | Ent |  Pos | Des dE | Des90  | Swp dE | Swp90  | U.10 | U.15 | Wht Y | us/cel |");
    println!("| ---                        | --: | ---: | -----: | -----: | -----: | -----: | ---: | ---: | ----: | -----: |");
    eval_cb("current (30)", &[]);

    let low_per: Vec<codebook::Entry> = [
        &[0x83u8, 0x91, 0x79][..],
        &[0x9A, 0x79][..],
        &[0xE6, 0xA1, 0x79][..],
    ]
    .iter()
    .map(|m| {
        let bytes: Vec<u8> = (0..codebook::ENTRY_BYTES).map(|i| m[i % m.len()]).collect();
        codebook::Entry { bytes, f0: 0.0, purity: 0.0, dsv_peak: 0 }
    })
    .collect();
    eval_cb("low_periodic_3 (33)", &low_per);

    let nar9_raw = build_narrow_carrier_family(0.30, 1.25, 24, bit_um, HALF_BAND, 20_000, 0xAA20_0019);
    let nar9 = codebook::filter_distinct_spectra(&base_cb.entries, nar9_raw, bit_um, 0.98);
    eval_cb("narrow_dedup_9 (39)", &nar9);

    let _ = (f_lo, f_hi, iters);
}

#[test]
fn placements_stay_inside_dvd_data_ring() {
    let preset = reference_preset();
    let half = CHART_SIZE_MM * 0.5;
    for p in PLACEMENTS {
        let (cx, cy) = p.centre_mm();
        for dx in [-half, half] {
            for dy in [-half, half] {
                assert!(
                    flat::on_ring(cx + dx, cy + dy, &preset),
                    "corner ({:.2}, {:.2}) of {} outside ring",
                    cx + dx,
                    cy + dy,
                    p.label
                );
            }
        }
    }
}
