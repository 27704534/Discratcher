//! Regression check outside colour pictures: compares pre-branch behaviour (codebook without
//! `DARK_MOTIFS` / `LOW_CARRIER_MOTIFS` and with `[0xA7]` as background) against this branch
//! at each feature's own design setup, scores the new background run against `[0xA7]` under
//! every feature's lamp/eye setup, and times full production `turntable::solve` at the app's
//! actual grid sizes (`GRID = 512`, `LOOK_STRIDES = [8, 4, 2, 1]`).
//!
//! Run with:
//! `cargo test -p disc-core --release holo_regression -- --ignored --nocapture`

use super::codebook::Codebook;
use super::design::{self, DesignInput, Responses, Solved, ViewSpec, DEFAULT_DISTANCE_MM, HELD_FLASHLIGHT_MM};
use super::flat;
use super::ink;
use super::lightfield::{self, Pose as LfPose, Sweep as LfSweep};
use super::model3d::{self, Item, Mode, Motion, Position, Scene, SceneImage, SceneObject};
use super::scene;
use super::testchart::{self, save_png};
use super::testscene;
use super::turntable::{
    self, eye_and_lamp, legacy_responses, solve_with_background, solve_with_legacy_pictures,
    tilted_eye_and_lamp, Options, DEFAULT_TRANSFORM_TILT_DEG, HEAD_HALF_SPAN_MM, LAMP_MM,
    LEGACY_CODEBOOK_ENTRIES, PLAIN_LEAK, TRANSFORM_VIEWS, VIEWS,
};
use crate::artwork::Layer;
use crate::preset::{reference_preset, DiscGeometryPreset};
use image::{Rgba, RgbaImage};
use std::path::PathBuf;
use std::time::Instant;

type V3 = [f64; 3];

fn luma(p: [f32; 3]) -> f64 {
    0.2126 * p[0] as f64 + 0.7152 * p[1] as f64 + 0.0722 * p[2] as f64
}

fn eval_ring_stats(
    solved: &Solved,
    resp: &Responses,
    preset: &DiscGeometryPreset,
    eye: V3,
    lamp: V3,
    subject_mask: &[bool],
) -> (f64, f64, f64) {
    let n = solved.grid;
    assert_eq!(subject_mask.len(), n * n);
    let px = lightfield::render_float(solved, resp, preset, eye, lamp, n, true);
    let ro = preset.outer_radius_mm;
    let (mut subj_sum, mut subj_n) = (0.0f64, 0usize);
    let (mut bg_sum, mut bg_n) = (0.0f64, 0usize);
    for i in 0..n * n {
        let x = (((i % n) as f64 + 0.5) / n as f64 - 0.5) * 2.0 * ro;
        let y = (((i / n) as f64 + 0.5) / n as f64 - 0.5) * 2.0 * ro;
        if !flat::on_ring(x, y, preset) {
            continue;
        }
        let y_val = luma(px[i]);
        if subject_mask[i] {
            subj_sum += y_val;
            subj_n += 1;
        } else {
            bg_sum += y_val;
            bg_n += 1;
        }
    }
    let subj = subj_sum / subj_n.max(1) as f64;
    let bg = bg_sum / bg_n.max(1) as f64;
    let contrast = subj / bg.max(1e-9);
    (subj, bg, contrast)
}

fn apply_uniform_bg_mask(solved: &mut Solved, bg_entry: usize, is_bg: &[bool]) {
    let k = solved.options;
    for (i, &empty) in is_bg.iter().enumerate() {
        if empty {
            let w = &mut solved.weights[i * k..(i + 1) * k];
            w.fill(0.0);
            w[bg_entry] = 1.0;
        }
    }
}

fn score_bg_entry(
    resp: &Responses,
    entry: usize,
    preset: &DiscGeometryPreset,
    poses: &[(V3, V3)],
    grid: usize,
) -> (f64, f64) {
    let ro = preset.outer_radius_mm;
    let mut ring_pts = Vec::new();
    for iy in 0..grid {
        for ix in 0..grid {
            let x = ((ix as f64 + 0.5) / grid as f64 - 0.5) * 2.0 * ro;
            let y = ((iy as f64 + 0.5) / grid as f64 - 0.5) * 2.0 * ro;
            if flat::on_ring(x, y, preset) {
                ring_pts.push((x, y));
            }
        }
    }
    let mut sum = 0.0f64;
    let mut worst = 0.0f64;
    let mut count = 0usize;
    for &(eye, lamp) in poses {
        let sc = scene::Scene { light_mm: lamp, camera_mm: eye, ..Default::default() };
        for &(x, y) in &ring_pts {
            let (gt, gr) = scene::g_at(&sc, x, y);
            let y_val = luma(resp.at(entry, gt, gr));
            sum += y_val;
            if y_val > worst {
                worst = y_val;
            }
            count += 1;
        }
    }
    (sum / count.max(1) as f64, worst)
}

fn make_temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("holo-regression-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn builtin_star(mode: Mode) -> SceneObject {
    SceneObject {
        id: "star".into(),
        path: model3d::BUILTIN_SAMPLE_PATH.into(),
        name: "star".into(),
        visible: true,
        position_mm: [0.0, 41.0, 6.0],
        rotation_deg: [0.0; 3],
        scale_mm: [22.0; 3],
        style: ink::Style::default(),
        motion: Motion::default(),
        mode,
        parallax: 2.0,
        tilt_deg: if mode == Mode::Transform { DEFAULT_TRANSFORM_TILT_DEG } else { 0.0 },
    }
}

#[test]
#[ignore]
fn holo_regression() {
    let preset = reference_preset();
    let bit_um = preset.channel_bit_length_nm * 1e-3;
    let shared = design::shared_codebook(bit_um);
    let (cb, resp) = (&shared.0, &shared.1);

    let legacy_cb = Codebook {
        bit_um: cb.bit_um,
        entries: cb.entries[..LEGACY_CODEBOOK_ENTRIES].to_vec(),
    };
    let legacy_resp = legacy_responses(resp);
    let old_bg = legacy_cb
        .entries
        .iter()
        .position(|e| !e.bytes.is_empty() && e.bytes.iter().all(|&b| b == 0xA7))
        .expect("old [0xA7] background entry must exist in pre-branch codebook");
    let new_bg = design::background_entry(cb).expect("new background entry must exist in branch codebook");

    println!();
    println!("=============================================================================");
    println!("HOLO REGRESSION CHECK (pre-branch vs branch)");
    println!(
        "  Codebook: pre-branch {} entries + plain (bg idx {old_bg} = [0xA7]) vs branch {} entries + plain (bg idx {new_bg} = {:02X?})",
        legacy_cb.entries.len(),
        cb.entries.len(),
        design::BACKGROUND_MOTIF
    );
    println!("=============================================================================");

    let tmp = make_temp_dir("all");

    // -------------------------------------------------------------------------
    // 1. Grey (non-colour) picture design via design::solve + uniform_background
    //    at design / testscene's own setup (HELD_FLASHLIGHT_MM, 350 mm, 20 deg).
    // -------------------------------------------------------------------------
    {
        let grid = 128usize;
        let img_size = 256u32;
        let ro = preset.outer_radius_mm;
        // Neutral grey disc picture: a 28 x 28 mm grey ramp square centred at 12 o'clock (r = 41 mm)
        // on a black background, using design::HELD_FLASHLIGHT_MM and tilt = 20 deg.
        let mut grey_img = RgbaImage::from_pixel(img_size, img_size, Rgba([0, 0, 0, 255]));
        let ramp = testchart::grey_ramp(128);
        let half_mm = 14.0f64;
        let ring_mid = 41.0f64;
        for py in 0..img_size {
            for px in 0..img_size {
                let x = ((px as f64 + 0.5) / img_size as f64 - 0.5) * 2.0 * ro;
                let y = ((py as f64 + 0.5) / img_size as f64 - 0.5) * 2.0 * ro;
                if x.abs() <= half_mm && (y + ring_mid).abs() <= half_mm {
                    let u = (((x + half_mm) / (2.0 * half_mm)) * 127.0).round() as u32;
                    let v = (((y + ring_mid + half_mm) / (2.0 * half_mm)) * 127.0).round() as u32;
                    grey_img.put_pixel(px, py, *ramp.get_pixel(u.min(127), v.min(127)));
                }
            }
        }
        let grey_path = tmp.join("grey_picture.png");
        save_png(&grey_img, &grey_path).expect("save grey_picture.png");

        let eye0 = design::head_eye_mm(DEFAULT_DISTANCE_MM, 20.0, -90.0, 0.0);
        let view = ViewSpec::lamp(grey_path.to_string_lossy().as_ref(), eye0, HELD_FLASHLIGHT_MM);
        let input = DesignInput {
            views: vec![view],
            chroma_weight: 0.3,
            exposure: 0.6,
            grid,
        };

        let mut sol_old = design::solve(&input, &legacy_resp, &preset).expect("old grey solve");
        let mut sol_new = design::solve(&input, resp, &preset).expect("new grey solve");

        let mut is_bg = vec![false; grid * grid];
        let mut subject_mask = vec![false; grid * grid];
        for i in 0..grid * grid {
            let x = (((i % grid) as f64 + 0.5) / grid as f64 - 0.5) * 2.0 * ro;
            let y = (((i / grid) as f64 + 0.5) / grid as f64 - 0.5) * 2.0 * ro;
            let in_pic = x.abs() <= half_mm && (y + ring_mid).abs() <= half_mm;
            // Right 14/16 steps of grey_ramp are visibly lit (exclude leftmost pure black step).
            let lit = in_pic && x > -half_mm + (2.0 * half_mm) / 16.0;
            subject_mask[i] = lit;
            is_bg[i] = !in_pic;
        }
        apply_uniform_bg_mask(&mut sol_old, old_bg, &is_bg);
        design::uniform_background(&mut sol_new, &input, cb).expect("new uniform_background");

        let poses = [
            ("design (head=0, tilt=20)", eye0, HELD_FLASHLIGHT_MM),
            ("head=-40mm, tilt=20", design::head_eye_mm(DEFAULT_DISTANCE_MM, 20.0, -90.0, -40.0), HELD_FLASHLIGHT_MM),
            ("head=+40mm, tilt=20", design::head_eye_mm(DEFAULT_DISTANCE_MM, 20.0, -90.0, 40.0), HELD_FLASHLIGHT_MM),
            ("head=0, tilt=17deg", design::head_eye_mm(DEFAULT_DISTANCE_MM, 17.0, -90.0, 0.0), HELD_FLASHLIGHT_MM),
            ("head=0, tilt=23deg", design::head_eye_mm(DEFAULT_DISTANCE_MM, 23.0, -90.0, 0.0), HELD_FLASHLIGHT_MM),
        ];

        println!();
        println!("1. Grey picture design (design::solve + uniform_background, HELD_FLASHLIGHT_MM, grid={grid}):");
        println!(
            "| {:<25} | {:>9} | {:>9} | {:>9} | {:>9} | {:>8} | {:>8} |",
            "Pose", "Old Subj", "New Subj", "Old Bg", "New Bg", "Old Cnt", "New Cnt"
        );
        println!("| --- | ---: | ---: | ---: | ---: | ---: | ---: |");
        for (label, eye, lamp) in poses {
            let (so, bo, co) = eval_ring_stats(&sol_old, &legacy_resp, &preset, eye, lamp, &subject_mask);
            let (sn, bn, cn) = eval_ring_stats(&sol_new, resp, &preset, eye, lamp, &subject_mask);
            println!(
                "| {label:<25} | {so:9.5} | {sn:9.5} | {bo:9.5} | {bn:9.5} | {co:7.2}x | {cn:7.2}x |"
            );
        }
    }

    // -------------------------------------------------------------------------
    // 2. Built-in 3D model designs:
    //    (a) Turntable Real parallax (builtin:star at [0, 41, 6], LAMP_MM, grid=128)
    //    (b) Turntable Transform tilt (builtin:star at [0, 41, 6], LAMP_MM, grid=128)
    //    (c) Multi-view 3D spheres (testscene::write_test3d_views, HELD_FLASHLIGHT_MM, grid=96)
    // -------------------------------------------------------------------------
    {
        let grid = 128usize;
        let opts = Options { grid, ..Default::default() };

        for (mode_label, mode) in [("Turntable 3D Real (builtin:star)", Mode::Real), ("Turntable 3D Transform (builtin:star)", Mode::Transform)] {
            let obj = builtin_star(mode);
            let pos = Position {
                id: "0".into(),
                name: "0".into(),
                phi_deg: 0.0,
                crops: vec![],
                neutral: None,
                spin: false,
                items: vec![Item::Model(obj)],
            };
            let sc = Scene::of(vec![pos]);
            let sol_old = solve_with_background(&sc, &opts, &legacy_cb, &legacy_resp, &preset, old_bg)
                .expect("old turntable 3D solve");
            let sol_new = turntable::solve(&sc, &opts, cb, resp, &preset)
                .expect("new turntable 3D solve");

            // Subject mask: cells that are not pure background in the pre-branch solve.
            let k_old = legacy_resp.options;
            let subject_mask: Vec<bool> = (0..grid * grid)
                .map(|i| {
                    let w = &sol_old.solved.weights[i * k_old..(i + 1) * k_old];
                    (w[old_bg] - 1.0).abs() > 1e-4
                })
                .collect();

            let poses: Vec<(&str, V3, V3)> = match mode {
                Mode::Real => {
                    let p0 = eye_and_lamp(&opts, LAMP_MM, 0.0, 0.0);
                    let pm = eye_and_lamp(&opts, LAMP_MM, -32.0, 0.0);
                    let pp = eye_and_lamp(&opts, LAMP_MM, 32.0, 0.0);
                    let tm = tilted_eye_and_lamp(&opts, LAMP_MM, (-2.0f64).to_radians(), 0.0);
                    let tp = tilted_eye_and_lamp(&opts, LAMP_MM, (2.0f64).to_radians(), 0.0);
                    vec![
                        ("design (head=0)", p0.0, p0.1),
                        ("head=-32mm", pm.0, pm.1),
                        ("head=+32mm", pp.0, pp.1),
                        ("tilt=-2deg", tm.0, tm.1),
                        ("tilt=+2deg", tp.0, tp.1),
                    ]
                }
                Mode::Transform => {
                    let p0 = tilted_eye_and_lamp(&opts, LAMP_MM, 0.0, 0.0);
                    let t1 = tilted_eye_and_lamp(&opts, LAMP_MM, (-2.0f64).to_radians(), 0.0);
                    let t2 = tilted_eye_and_lamp(&opts, LAMP_MM, (2.0f64).to_radians(), 0.0);
                    let t3 = tilted_eye_and_lamp(&opts, LAMP_MM, (-3.5f64).to_radians(), 0.0);
                    let t4 = tilted_eye_and_lamp(&opts, LAMP_MM, (3.5f64).to_radians(), 0.0);
                    vec![
                        ("design (tilt=0)", p0.0, p0.1),
                        ("tilt=-2.0deg", t1.0, t1.1),
                        ("tilt=+2.0deg", t2.0, t2.1),
                        ("tilt=-3.5deg", t3.0, t3.1),
                        ("tilt=+3.5deg", t4.0, t4.1),
                    ]
                }
            };

            println!();
            println!("2. {mode_label} (LAMP_MM={LAMP_MM:?}, grid={grid}):");
            println!(
                "| {:<25} | {:>9} | {:>9} | {:>9} | {:>9} | {:>8} | {:>8} |",
                "Pose", "Old Subj", "New Subj", "Old Bg", "New Bg", "Old Cnt", "New Cnt"
            );
            println!("| --- | ---: | ---: | ---: | ---: | ---: | ---: |");
            for (label, eye, lamp) in poses {
                let (so, bo, co) = eval_ring_stats(&sol_old.solved, &legacy_resp, &preset, eye, lamp, &subject_mask);
                let (sn, bn, cn) = eval_ring_stats(&sol_new.solved, resp, &preset, eye, lamp, &subject_mask);
                println!(
                    "| {label:<25} | {so:9.5} | {sn:9.5} | {bo:9.5} | {bn:9.5} | {co:7.2}x | {cn:7.2}x |"
                );
            }
        }
    }

    // 2c. Multi-view 3D testscene (testscene::write_test3d_views)
    {
        let grid = 96usize;
        let t3d_dir = tmp.join("test3d");
        std::fs::create_dir_all(&t3d_dir).expect("create test3d dir");
        let views = testscene::write_test3d_views(&t3d_dir, &preset).expect("write_test3d_views");
        let input = DesignInput {
            views: views.clone(),
            chroma_weight: 0.3,
            exposure: 0.6,
            grid,
        };
        let mut sol_old = design::solve(&input, &legacy_resp, &preset).expect("old test3d solve");
        let mut sol_new = design::solve(&input, resp, &preset).expect("new test3d solve");

        // Build background mask matching uniform_background (< 0.004 in all views).
        let targets: Vec<image::RgbaImage> = views
            .iter()
            .map(|v| image::open(&v.image_path).expect("open view").to_rgba8())
            .collect();
        let (w_img, h_img) = (targets[0].width(), targets[0].height());
        let mut is_bg = vec![true; grid * grid];
        for i in 0..grid * grid {
            let px = ((i % grid) as u32 * w_img / grid as u32).min(w_img - 1);
            let py = ((i / grid) as u32 * h_img / grid as u32).min(h_img - 1);
            for img in &targets {
                let p = img.get_pixel(px, py);
                if p[0] > 1 || p[1] > 1 || p[2] > 1 {
                    is_bg[i] = false;
                    break;
                }
            }
        }
        let subject_mask: Vec<bool> = is_bg.iter().map(|&b| !b).collect();
        apply_uniform_bg_mask(&mut sol_old, old_bg, &is_bg);
        design::uniform_background(&mut sol_new, &input, cb).expect("new test3d uniform_background");

        let poses = [
            ("design (head=0, tilt=20)", design::head_eye_mm(DEFAULT_DISTANCE_MM, 20.0, -90.0, 0.0), HELD_FLASHLIGHT_MM),
            ("head=-40mm, tilt=20", design::head_eye_mm(DEFAULT_DISTANCE_MM, 20.0, -90.0, -40.0), HELD_FLASHLIGHT_MM),
            ("head=+40mm, tilt=20", design::head_eye_mm(DEFAULT_DISTANCE_MM, 20.0, -90.0, 40.0), HELD_FLASHLIGHT_MM),
            ("head=-80mm, tilt=20", design::head_eye_mm(DEFAULT_DISTANCE_MM, 20.0, -90.0, -80.0), HELD_FLASHLIGHT_MM),
            ("head=+80mm, tilt=20", design::head_eye_mm(DEFAULT_DISTANCE_MM, 20.0, -90.0, 80.0), HELD_FLASHLIGHT_MM),
        ];
        println!();
        println!("2c. Built-in 3D spheres (testscene::write_test3d_views, HELD_FLASHLIGHT_MM, grid={grid}):");
        println!(
            "| {:<25} | {:>9} | {:>9} | {:>9} | {:>9} | {:>8} | {:>8} |",
            "Pose", "Old Subj", "New Subj", "Old Bg", "New Bg", "Old Cnt", "New Cnt"
        );
        println!("| --- | ---: | ---: | ---: | ---: | ---: | ---: |");
        for (label, eye, lamp) in poses {
            let (so, bo, co) = eval_ring_stats(&sol_old, &legacy_resp, &preset, eye, lamp, &subject_mask);
            let (sn, bn, cn) = eval_ring_stats(&sol_new, resp, &preset, eye, lamp, &subject_mask);
            println!(
                "| {label:<25} | {so:9.5} | {sn:9.5} | {bo:9.5} | {bn:9.5} | {co:7.2}x | {cn:7.2}x |"
            );
        }
    }

    // -------------------------------------------------------------------------
    // 3. Score new background run (DARK_MOTIFS[0]) vs old background ([0xA7])
    //    under every feature's own lamp/eye setup (mean and worst luminance).
    // -------------------------------------------------------------------------
    {
        let opts = Options::default();
        let tt_real_poses: Vec<(V3, V3)> = (0..VIEWS)
            .map(|i| {
                let h = HEAD_HALF_SPAN_MM * (2.0 * i as f64 / (VIEWS - 1) as f64 - 1.0);
                eye_and_lamp(&opts, LAMP_MM, h, 0.0)
            })
            .collect();
        let mut tt_wide_poses = tt_real_poses.clone();
        for &w in &[-170.0, -120.0, -85.0, -60.0, 60.0, 85.0, 120.0, 170.0] {
            tt_wide_poses.push(eye_and_lamp(&opts, LAMP_MM, w, 0.0));
        }
        let tt_xform_poses: Vec<(V3, V3)> = (0..TRANSFORM_VIEWS)
            .map(|i| {
                let t = DEFAULT_TRANSFORM_TILT_DEG * (2.0 * i as f64 / (TRANSFORM_VIEWS - 1) as f64 - 1.0);
                tilted_eye_and_lamp(&opts, LAMP_MM, t.to_radians(), 0.0)
            })
            .collect();
        let lf_pose = LfPose::default();
        let lf_sway = LfSweep::Sway { half_span_mm: 80.0 };
        let lf_sway_poses: Vec<(V3, V3)> = (0..16).map(|i| lf_pose.at(lf_sway, lf_sway.coord(i, 16))).collect();
        let lf_roll = LfSweep::Roll { half_deg: 10.0 };
        let lf_roll_poses: Vec<(V3, V3)> = (0..11).map(|i| lf_pose.at(lf_roll, lf_roll.coord(i, 11))).collect();
        let sc_def = scene::Scene::default();
        let scene_default_poses = vec![(sc_def.camera_mm, sc_def.light_mm)];

        let setups: Vec<(&str, &[(V3, V3)])> = vec![
            ("Turntable Real ([-40,+40]mm)", &tt_real_poses),
            ("Turntable Real + wide ([-170,+170]mm)", &tt_wide_poses),
            ("Turntable Transform ([-3.5,+3.5]deg)", &tt_xform_poses),
            ("Lightfield / model3d Sway ([-80,+80]mm)", &lf_sway_poses),
            ("Lightfield Roll ([-10,+10]deg)", &lf_roll_poses),
            ("scene::Scene::default (overhead lamp)", &scene_default_poses),
        ];

        println!();
        println!("3. Background entry luminance across full DVD ring (pure entry response, no PLAIN_LEAK={PLAIN_LEAK}):");
        println!(
            "| {:<40} | {:>9} | {:>9} | {:>7} | {:>9} | {:>9} | {:>7} |",
            "Feature setup", "Old Mean", "New Mean", "Ratio", "Old Max", "New Max", "Ratio"
        );
        println!("| --- | ---: | ---: | ---: | ---: | ---: | ---: |");
        for (label, poses) in setups {
            let (om, ow) = score_bg_entry(resp, old_bg, &preset, poses, 64);
            let (nm, nw) = score_bg_entry(resp, new_bg, &preset, poses, 64);
            println!(
                "| {label:<40} | {om:9.5} | {nm:9.5} | {:6.2}x | {ow:9.5} | {nw:9.5} | {:6.2}x |",
                nm / om.max(1e-12),
                nw / ow.max(1e-12),
            );
        }
    }

    // -------------------------------------------------------------------------
    // 4. Full production turntable::solve timing on a realistic scene
    //    (one colour picture + one grey picture) at the app's grid sizes:
    //    HoloView.vue uses GRID = 512, LOOK_STRIDES = [8, 4, 2, 1]
    //    (coarse 64 -> 128 -> 256 -> final 512).
    // -------------------------------------------------------------------------
    {
        let across = 2.0 * preset.outer_radius_mm;
        let ring_mid = 0.5 * (preset.inner_radius_mm + preset.outer_radius_mm);
        let pic_size_mm = 28.0f64;

        let colour_img = testchart::colorchecker_24(testchart::DEFAULT_SIZE);
        let grey_img = testchart::grey_ramp(testchart::DEFAULT_SIZE);

        let make_scene = |tag: &str| -> Scene {
            // Fresh file paths per timing series so colour_cells cache starts cold.
            let c_path = tmp.join(format!("bench_colour_{tag}.png"));
            let g_path = tmp.join(format!("bench_grey_{tag}.png"));
            save_png(&colour_img, &c_path).expect("save bench colour png");
            save_png(&grey_img, &g_path).expect("save bench grey png");

            let pic_colour = Item::Picture(SceneImage {
                id: "pic-colour".into(),
                name: "Colour picture".into(),
                width: colour_img.width(),
                height: colour_img.height(),
                colour: true,
                exposure: None,
                layer: Layer {
                    path: c_path.to_string_lossy().into_owned(),
                    x: 0.0,
                    y: -ring_mid / across,
                    size: pic_size_mm / across,
                    ..Layer::plain()
                },
            });
            let pic_grey = Item::Picture(SceneImage {
                id: "pic-grey".into(),
                name: "Grey picture".into(),
                width: grey_img.width(),
                height: grey_img.height(),
                colour: false,
                exposure: None,
                layer: Layer {
                    path: g_path.to_string_lossy().into_owned(),
                    x: 0.0,
                    y: ring_mid / across,
                    size: pic_size_mm / across,
                    ..Layer::plain()
                },
            });
            Scene::of(vec![Position {
                id: "pos-0".into(),
                name: "Pos 0".into(),
                phi_deg: 0.0,
                crops: vec![],
                neutral: None,
                spin: false,
                items: vec![pic_colour, pic_grey],
            }])
        };

        let strides = [8usize, 4, 2, 1];
        println!();
        println!(
            "4. Production turntable::solve timing (1 colour {pic_size_mm:.0}x{pic_size_mm:.0}mm + 1 grey {pic_size_mm:.0}x{pic_size_mm:.0}mm, HoloView GRID=512):"
        );
        println!(
            "| {:<28} | {:>10} | {:>10} | {:>8} |",
            "Pass (grid / stride)", "Legacy (s)", "Branch (s)", "Ratio"
        );
        println!("| --- | ---: | ---: | ---: |");

        // (a) Cold single-shot timing at each stride (independent cache).
        for &stride in &strides {
            let eff = 512 / stride;
            let opts = Options { grid: 512, stride, ..Default::default() };
            let sc_leg = make_scene(&format!("cold_leg_{stride}"));
            let t0 = Instant::now();
            let _ = solve_with_legacy_pictures(&sc_leg, &opts, cb, resp, &preset, &["pic-colour"])
                .expect("legacy solve");
            let leg_s = t0.elapsed().as_secs_f64();

            let sc_new = make_scene(&format!("cold_new_{stride}"));
            let t1 = Instant::now();
            let _ = turntable::solve(&sc_new, &opts, cb, resp, &preset).expect("branch solve");
            let new_s = t1.elapsed().as_secs_f64();

            println!(
                "| {:<28} | {:10.4} | {:10.4} | {:7.2}x |",
                format!("cold {eff}x{eff} (stride={stride})"),
                leg_s,
                new_s,
                new_s / leg_s.max(1e-9),
            );
        }

        // (b) Progressive HoloView loop (strides 8 -> 4 -> 2 -> 1 sharing colour_cells cache).
        let sc_prog_leg = make_scene("prog_leg");
        let sc_prog_new = make_scene("prog_new");
        let (mut tot_leg, mut tot_new) = (0.0f64, 0.0f64);
        for &stride in &strides {
            let eff = 512 / stride;
            let opts = Options { grid: 512, stride, ..Default::default() };
            let t0 = Instant::now();
            let _ = solve_with_legacy_pictures(&sc_prog_leg, &opts, cb, resp, &preset, &["pic-colour"])
                .expect("legacy progressive solve");
            let leg_s = t0.elapsed().as_secs_f64();
            tot_leg += leg_s;

            let t1 = Instant::now();
            let _ = turntable::solve(&sc_prog_new, &opts, cb, resp, &preset).expect("branch progressive solve");
            let new_s = t1.elapsed().as_secs_f64();
            tot_new += new_s;

            println!(
                "| {:<28} | {:10.4} | {:10.4} | {:7.2}x |",
                format!("prog {eff}x{eff} (stride={stride})"),
                leg_s,
                new_s,
                new_s / leg_s.max(1e-9),
            );
        }
        println!(
            "| {:<28} | {:10.4} | {:10.4} | {:7.2}x |",
            "prog TOTAL (8->4->2->1)",
            tot_leg,
            tot_new,
            tot_new / tot_leg.max(1e-9),
        );
    }

    let _ = std::fs::remove_dir_all(&tmp);
}
