//! The whole engine on made-up scenes with a known answer.  They need a graphics chip; a software one will do.
use deflickerfy_engine::fix;

const W: usize = 320;
const H: usize = 180;

/// a small, repeatable source of chance
struct Dice(u64);
impl Dice {
    fn roll(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// A textured scene seen by a camera that drifts, with a little noise.  light(frame, x, y) is how bright the lamp is there.
fn film(seed: u64, n: usize, (w, h): (usize, usize), drift: f64, light: impl Fn(usize, f64, f64) -> f64) -> Vec<u8> {
    let mut dice = Dice(seed);
    let cells: Vec<f64> = (0..64 * 64 * 3).map(|_| 0.06 + 0.5 * dice.roll()).collect();
    let mut noise = Dice(seed + 99);
    let mut o = Vec::with_capacity(n * w * h * 3);
    for f in 0..n {
        for y in 0..h {
            for x in 0..w {
                let (u, v) = (
                    (x as f64 / w as f64 * 320. + drift * f as f64) / 17.,
                    y as f64 / h as f64 * 180. / 15. + 0.3 * drift * f as f64 / 15.,
                );
                let (a, b, s, t) = (u as usize, v as usize, u.fract(), v.fract());
                let soft = |t: f64| (t * 6. - 2.5).clamp(0., 1.); // flat patches with slightly soft edges
                let (s, t, l) = (soft(s), soft(t), light(f, x as f64 / w as f64, y as f64 / h as f64));
                for c in 0..3 {
                    let at = |i: usize, j: usize| cells[((j % 64) * 64 + i % 64) * 3 + c];
                    let flat = (at(a, b) * (1. - s) + at(a + 1, b) * s) * (1. - t) + (at(a, b + 1) * (1. - s) + at(a + 1, b + 1) * s) * t;
                    let v = (flat * l).max(0.);
                    let v = if v < 0.018 { v * 4.5 } else { 1.099 * v.powf(0.45) - 0.099 };
                    o.push((v * 255. + 2.5 * (noise.roll() - 0.5) + 0.5).clamp(0., 255.) as u8);
                }
            }
        }
    }
    o
}

/// Difference in light between two clips, in percent, over patches of about a twentieth of the picture.  Overall brightness is matched first.
fn error(a: &[u8], b: &[u8], (w, h): (usize, usize)) -> f64 {
    assert_eq!(a.len(), b.len());
    let light = |v: u8| ((v as f64 / 255. + 0.099) / 1.099).powf(1. / 0.45);
    let (ph, pw) = (h.div_ceil(45), w.div_ceil(20));
    let sums = |v: &[u8]| {
        let mut s = vec![0.; v.len() / (3 * w * h) * 45 * 20];
        for (i, p) in v.chunks_exact(3).enumerate() {
            let (f, y, x) = (i / (w * h), i / w % h, i % w);
            s[(f * 45 + y / ph) * 20 + x / pw] += p.iter().map(|&c| light(c)).sum::<f64>();
        }
        s
    };
    let r: Vec<f64> = sums(a).iter().zip(sums(b)).filter(|(_, b)| *b > 0.).map(|(a, b)| (a / b).ln()).collect();
    let mut o = r.clone();
    o.sort_by(f64::total_cmp);
    let mid = o[o.len() / 2];
    100. * (r.iter().map(|v| (v - mid).powi(2)).sum::<f64>() / r.len() as f64).sqrt()
}

/// a dimmed LED: on and off, seen through a camera that reads its rows one after another
fn band(speed: f64, across: f64, depth: f64) -> impl Fn(usize, f64) -> f64 {
    move |f, at| {
        let p = (speed * f as f64 + across * at).rem_euclid(1.);
        1. - depth * (0.5 - 0.5 * ((p - 0.5).abs() * 4. - 1.).clamp(-1., 1.))
    }
}

#[track_caller]
fn better(name: &str, bad: &[u8], clean: &[u8], size: (usize, usize), times: f64) {
    let (out, r) = fix(bad, size.0, size.1).unwrap();
    let (was, is) = (error(bad, clean, size), error(&out, clean, size));
    println!("{name}: {was:.1} before, {is:.1} after, {} of {} frames changed", r.changed, r.frames);
    assert!(r.changed == r.frames && is < was / times, "{name}: {was:.1} before, {is:.1} after");
}

#[test]
fn rolling_bands_go() {
    let l = band(0.37, 2.3, 0.6);
    let clean = film(1, 30, (W, H), 0.8, |_, _, _| 1.);
    better("rolling", &film(1, 30, (W, H), 0.8, |f, _, y| l(f, y)), &clean, (W, H), 5.);
}

#[test]
fn upright_bands_go() {
    let l = band(-0.29, 1.9, 0.6);
    let clean = film(2, 30, (H, W), 0.8, |_, _, _| 1.);
    better("upright", &film(2, 30, (H, W), 0.8, |f, x, _| l(f, x)), &clean, (H, W), 5.);
}

#[test]
fn a_whole_picture_that_blinks_is_steadied() {
    let l = band(0.31, 0.05, 0.4);
    let clean = film(3, 30, (W, H), 0.8, |_, _, _| 1.);
    better("blinking", &film(3, 30, (W, H), 0.8, |f, _, y| l(f, y)), &clean, (W, H), 4.);
}

#[test]
fn odd_sizes_work() {
    let size = (333, 217);
    let l = band(0.37, 2.3, 0.6);
    better("odd size", &film(4, 24, size, 0.8, |f, _, y| l(f, y)), &film(4, 24, size, 0.8, |_, _, _| 1.), size, 5.);
}

#[test]
fn steady_video_is_left_alone() {
    let clean = film(5, 30, (W, H), 1.5, |_, _, _| 1.);
    let (out, r) = fix(&clean, W, H).unwrap();
    assert_eq!((r.frames, r.changed), (30, 0));
    assert!(out == clean);
}

#[test]
fn scenes_are_kept_apart_and_long_clips_have_no_seams() {
    let (a, b) = (band(0.37, 2.3, 0.6), band(0.21, 1.4, 0.5));
    let join = |x: Vec<u8>, y: Vec<u8>| [x, y].concat();
    let bad = join(film(6, 120, (W, H), 0.5, |f, _, y| a(f, y)), film(7, 24, (W, H), 0.5, |f, _, y| b(f, y)));
    let clean = join(film(6, 120, (W, H), 0.5, |_, _, _| 1.), film(7, 24, (W, H), 0.5, |_, _, _| 1.));
    let (out, r) = fix(&bad, W, H).unwrap();
    assert_eq!(r.cuts, [120]);
    let one = 3 * W * H;
    for (name, part) in [("first stretch", 0..70), ("where stretches meet", 70..92), ("last stretch", 92..120), ("after the cut", 120..144)]
    {
        let cut = |v: &[u8]| v[part.start * one..part.end * one].to_vec();
        let (was, is) = (error(&cut(&bad), &cut(&clean), (W, H)), error(&cut(&out), &cut(&clean), (W, H)));
        println!("{name}: {was:.1} before, {is:.1} after");
        assert!(is < was / 4., "{name}: {was:.1} before, {is:.1} after");
    }
}

#[test]
fn very_short_clips_do_not_fail() {
    for n in 0..5 {
        let v = film(8, n, (W, H), 0.5, |_, _, _| 1.);
        assert_eq!(fix(&v, W, H).unwrap().0.len(), v.len());
    }
}

#[test]
fn impossible_sizes_are_refused() {
    assert!(fix(&[0; 3 * 10 * 10], 10, 10).is_err());
    assert!(fix(&[0; 100], W, H).is_err());
}
