//! Real footage with a known clean version.  Get it with samples/fetch.sh; without it these tests say so and pass,
//! unless DEFLICKERFY_SAMPLES is set to "required", as it is when the tests run on GitHub.
use deflickerfy::{clean, find_ffmpeg, Options};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

const W: usize = 1280;
const H: usize = 720;

fn sample(name: &str) -> Option<PathBuf> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/data").join(name);
    if p.exists() {
        return Some(p);
    }
    assert!(std::env::var("DEFLICKERFY_SAMPLES").as_deref() != Ok("required"), "{} is missing; run samples/fetch.sh", p.display());
    eprintln!("skipped: {} is missing; run samples/fetch.sh", p.display());
    None
}

/// average light in patches of 40 x 8 pixels, for every colour
fn patches(of: &Path) -> Vec<f64> {
    let o = Command::new(find_ffmpeg(None).unwrap())
        .args(["-v", "error", "-i"])
        .arg(of)
        .args([
            "-vf",
            "scale=in_color_matrix=bt709:out_range=full:flags=accurate_rnd+full_chroma_int",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ])
        .output()
        .unwrap();
    assert!(o.status.success() && !o.stdout.is_empty());
    let light: Vec<f64> =
        (0..256).map(|v| v as f64 / 255.).map(|v| if v < 0.081 { v / 4.5 } else { ((v + 0.099) / 1.099).powf(1. / 0.45) }).collect();
    let mut s = vec![0.; o.stdout.len() / (W * H * 3) * (H / 8) * (W / 40) * 3];
    for (i, p) in o.stdout.chunks_exact(3).enumerate() {
        let (f, y, x) = (i / (W * H), i / W % H, i % W);
        for c in 0..3 {
            s[((f * (H / 8) + y / 8) * (W / 40) + x / 40) * 3 + c] += light[p[c] as usize] / 320.;
        }
    }
    s
}

/// difference in light from the clean version, in percent; the overall brightness of each colour is matched first
fn error(a: &[f64], b: &[f64]) -> f64 {
    assert_eq!(a.len(), b.len());
    let (mut sum, mut n) = (0., 0);
    for c in 0..3 {
        let mut r: Vec<f64> =
            (c..a.len()).step_by(3).filter(|&i| b[i] > 0.01 && b[i] < 0.9).map(|i| (a[i].max(1e-4) / b[i]).ln()).collect();
        r.sort_by(f64::total_cmp);
        let mid = r[r.len() / 2];
        sum += r.iter().map(|v| (v - mid).powi(2)).sum::<f64>();
        n += r.len();
    }
    100. * (sum / n as f64).sqrt()
}

/// limit: the most error that is allowed.  Chosen a little above what the engine reaches today
fn check(name: &str, limit: f64) {
    let (Some(bad), Some(good)) = (sample(&format!("{name}.mp4")), sample(&format!("{name}.clean.mp4"))) else { return };
    let out = std::env::temp_dir().join(format!("deflickerfy-{}-{name}.mp4", std::process::id()));
    let done = clean(&bad, &Options { output: Some(out.clone()), overwrite: true, ..Default::default() }, |_, _| ()).unwrap();
    let truth = patches(&good);
    let (was, is) = (error(&patches(&bad), &truth), error(&patches(&out), &truth));
    let _ = std::fs::remove_file(&out);
    println!("{name}: {was:.1} before, {is:.1} after (limit {limit})");
    assert!(done.changed == done.frames && is <= limit, "{name}: {was:.1} before, {is:.1} after, limit {limit}");
}

#[test]
fn hallway() {
    check("hallway", 10.);
}

#[test]
fn door_with_upright_bands() {
    check("door", 5.5);
}

#[test]
fn cafe() {
    check("cafe", 8.);
}

#[test]
fn counter() {
    check("counter", 9.);
}

#[test]
fn moving_camera() {
    check("pan", 4.);
}

#[test]
fn clean_video_is_left_alone() {
    let Some(good) = sample("pan.clean.mp4") else { return };
    let out = std::env::temp_dir().join(format!("deflickerfy-{}-clean.mp4", std::process::id()));
    let done = clean(&good, &Options { output: Some(out.clone()), overwrite: true, ..Default::default() }, |_, _| ()).unwrap();
    let _ = std::fs::remove_file(&out);
    assert_eq!((done.frames, done.changed), (75, 0));
}
