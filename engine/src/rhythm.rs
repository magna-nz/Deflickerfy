//! Finding the bands: their speed (fa, cycles per frame) and spacing (k, cycles per picture height), then the lamp's on/off pattern.
use crate::{
    flow::Flows,
    gpu::{f, Buf, K},
    prep::*,
};
use std::f64::consts::TAU;

pub const BINS: usize = 24;
pub const RB: usize = 90;
pub const CB: usize = 32;
const SPAN75: usize = 75;
/// run f(0..n) on every core (one after another in a browser), results in order
pub fn par<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let c = if cfg!(target_arch = "wasm32") {
        1
    } else {
        std::thread::available_parallelism().map_or(1, |c| c.get().saturating_sub(2).max(1)).min(n.max(1))
    };
    if c < 2 {
        return (0..n).map(f).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut v: Vec<(usize, T)> = std::thread::scope(|s| {
        let t: Vec<_> = (0..c)
            .map(|_| {
                s.spawn(|| {
                    let mut o = vec![];
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= n {
                            return o;
                        }
                        o.push((i, f(i)));
                    }
                })
            })
            .collect();
        t.into_iter().flat_map(|t| t.join().unwrap()).collect()
    });
    v.sort_by_key(|q| q.0);
    v.into_iter().map(|q| q.1).collect()
}
pub fn median(v: &mut [f32]) -> f32 {
    let n = v.len();
    if n == 0 {
        return 0.;
    }
    let (_, m, _) = v.select_nth_unstable_by(n / 2, f32::total_cmp);
    let m = *m;
    if n % 2 == 1 {
        m
    } else {
        let lo = v[..n / 2].iter().copied().fold(f32::MIN, f32::max);
        (lo + m) / 2.
    }
}

/// brightness change of 90 x 32 blocks along the motion, for pairs of frames
pub struct Pairs {
    pub nm: Vec<(u32, u32)>,
    pub d: Vec<[f32; 4]>,
    pub dy: Vec<f32>,
}
const PAIRS: K = K("pairs", "L:r4 F:ru Q:rv O:w4 Y:w1", "sw sh full", "let q = Q[z]; let x0 = x * p.sw / p.w; let y0 = y * p.sh / p.h; let bx = max((x + 1u) * p.sw / p.w, x0 + 1u) - x0; let by = max((y + 1u) * p.sh / p.h, y0 + 1u) - y0; let M = p.sw * p.sh; var b = 0.0; var d = vec3f(0.0); var s = 0.0;
  for (var j = 0u; j < by; j++) { for (var k = 0u; k < bx; k++) { let u = x0 + k; let v = min(y0 + j, p.sh - 1u); let c = v * p.sw + u; let m = fl(F[q.z * M + c]); let at = vec2f(f32(u), f32(v)) + m; let a = L[q.x * M + c]; let tp = tap(at, p.sw, p.sh); let e = q.y * M; let t = $L(e, tp);
    var w = insd(at, p.sw, p.sh); if (p.full == 0u) { w *= a.w * f32(t.w > 0.9); } b += w; d += (t.xyz - a.xyz) * w; s += m.y; } }
  let n = f32(bx * by); b /= n; O[z * N + i] = vec4f(d / n / max(b, 0.01), f32(b > 0.5)); Y[z * N + i] = s / n / f32(p.sh);");

#[derive(Clone, Copy, Default)]
struct C(f64, f64);
fn cis(t: f64) -> C {
    let (s, c) = ((t - t.floor()) * TAU).sin_cos();
    C(c, s)
}
fn mul(a: C, b: C) -> C {
    C(a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}

/// the (fa, k) that best explains the changes; the same score as v2.search, summed per frame first, which is far quicker
pub fn search(p: &Pairs, n: usize) -> (f64, f64) {
    let bl = RB * CB;
    let np = p.nm.len();
    let mut step = (np * bl).div_ceil(260_000).max(1);
    if step.is_multiple_of(2) {
        step += 1;
    }
    let g: Vec<Vec<f32>> = par(np, |i| {
        let d = &p.d[i * bl..][..bl];
        let mut v: Vec<f32> = d.iter().filter(|q| q[3] > 0.).map(|q| q[1]).collect();
        let m = median(&mut v);
        d.iter().map(|q| (q[1] - m).clamp(-0.4, 0.4) * q[3]).collect()
    });
    let best = |fas: &[f64], ks: &[f64]| -> (f64, f64) {
        let nk = ks.len();
        let (k0, dk) = (ks[0], ks[1] - ks[0]);
        // for every pair and spacing: sums at the later frame, at the earlier frame, and of the weights
        let sums = par(np, |i| {
            let mut o = vec![C::default(); 3 * nk];
            let mut wt = 0.;
            let mut j = (step - (i * bl) % step) % step;
            while j < bl {
                let (q, w, y, dy) =
                    (g[i][j] as f64, p.d[i * bl + j][3] as f64, ((j / CB) as f64 + 0.5) / RB as f64, p.dy[i * bl + j] as f64);
                if w > 0. {
                    wt += w;
                    for (s, (v, t)) in [(q, y + dy), (q, y), (w, dy)].into_iter().enumerate() {
                        let mut e = cis(-k0 * t);
                        let r = cis(-dk * t);
                        for a in &mut o[s * nk..(s + 1) * nk] {
                            a.0 += v * e.0;
                            a.1 += v * e.1;
                            e = mul(e, r);
                        }
                    }
                }
                j += step;
            }
            (o, wt)
        });
        let wt: f64 = sums.iter().map(|s| s.1).sum();
        let rows =
            par(fas.len(), |a| {
                let mut num = vec![C::default(); nk];
                let mut den = vec![0f64; nk];
                for (i, (o, _)) in sums.iter().enumerate() {
                    let (n, m) = (p.nm[i].0 as f64, p.nm[i].1 as f64);
                    let (em, en, el) = (cis(-fas[a] * m), cis(-fas[a] * n), cis(-fas[a] * (m - n)));
                    for k in 0..nk {
                        let (u, v, w) = (mul(em, o[k]), mul(en, o[nk + k]), mul(el, o[2 * nk + k]));
                        num[k].0 += u.0 - v.0;
                        num[k].1 += u.1 - v.1;
                        den[k] += w.0;
                    }
                }
                (0..nk)
                    .map(|k| ((num[k].0.powi(2) + num[k].1.powi(2)) / (2.05 * wt - 2. * den[k] + 1e-12), k))
                    .fold((f64::MIN, 0), |a, b| if b.0 > a.0 { b } else { a })
            });
        let (a, r) = rows.iter().enumerate().fold((0, (f64::MIN, 0)), |a, b| if b.1 .0 > a.1 .0 { (b.0, *b.1) } else { a });
        (fas[a], ks[r.1])
    };
    let df = 1. / (3 * n) as f64;
    let (mut a, mut b) =
        best(&(0..3 * n).map(|i| -0.5 + i as f64 * df).collect::<Vec<_>>(), &(0..76).map(|i| 0.7 + i as f64 * 0.15).collect::<Vec<_>>());
    for z in [1., 0.3, 0.1] {
        let l = |m: f64, s: f64| (0..13).map(|i| m + (i as f64 / 6. - 1.) * z * s).collect::<Vec<_>>();
        (a, b) = best(&l(a, df), &l(b, 0.15));
    }
    (a, b)
}

/// scene points followed from a few frames to all others: light (rgb) and "still in the picture" (w), and the height they were seen at
pub struct Chain {
    pub c: Buf,
    pub y: Buf,
    pub at: Vec<(u32, u32)>,
    pub ms: Vec<f32>,
}
const STEP: K = K("chain", "L:r4 F:ru Q:rv A:w4 C:w4 Y:w1", "first", "let q = Q[z]; let j = q.z * N + i; var a = A[j]; if (p.first == 1u) { a = vec4f(0.0, 0.0, 1.0, 0.0); }
  let here = vec2f(f32(x), f32(y)); let t = tap(here + a.xy, p.w, p.h); let m = a.xy + ~F(q.x * N, t); a = vec4f(m, a.z * insd(here + m, p.w, p.h), 0.0); A[j] = a;
  if (q.w != 0xffffffffu) { let u = tap(here + m, p.w, p.h); let o = q.y * N; let l = exp(L[o + u.i.x].xyz) * u.w.x + exp(L[o + u.i.y].xyz) * u.w.y + exp(L[o + u.i.z].xyz) * u.w.z + exp(L[o + u.i.w].xyz) * u.w.w; C[q.w * N + i] = vec4f(l, a.z); Y[q.w * N + i] = (here.y + m.y) / f32(p.h); }");
const START: K = K(
    "chain0",
    "L:r4 Q:rv C:w4 Y:w1",
    "",
    "let q = Q[z]; C[q.w * N + i] = vec4f(exp(L[q.y * N + i].xyz), 1.0); Y[q.w * N + i] = f32(y) / f32(p.h);",
);
const SHARED: K = K("shared", "C:r4 Y:r1 M:r1 Q:ru A:r2 O:w4", "sw sh sub", "let q = vec2u(Q[2u * z], Q[2u * z + 1u]); let c = A[x]; let R = p.sw * p.sh; let few = min(12.0, 0.55 * f32(q.y)); var tot = vec2f(0.0); var size = 0.0;
  for (var u = 0u; u < p.sw; u += p.sub) { let at = y * p.sub * p.sw + u; let g0 = avg3(log(C[q.x * R + at].xyz)); var n = 0.0; var sg = 0.0; var sz = vec2f(0.0); var gz = vec2f(0.0);
    for (var s = q.x; s < q.x + q.y; s++) { let v = C[s * R + at]; if (v.w == 0.0) { continue; } let g = avg3(log(v.xyz)) - g0; let t = fract(c.x * M[s] + c.y * Y[s * R + at]) * 6.28318530718; let e = vec2f(cos(t), sin(t)) * v.w; n += v.w; sg += g * v.w; sz += e; gz += g * e; }
    let m = n + 1e-3; let mg = sg / m; let mz = sz / m; let cov = (gz - mg * sz - mz * sg + mg * mz * n) / m; let va = (n - 2.0 * dot(mz, sz) + dot(mz, mz) * n) / m;
    if (m > few && va > 0.15) { let a = cov / sqrt(va + 0.05); tot += a; size += length(a); } }
  O[z * N + i] = vec4f(tot, size, 0.0);");

// ---------- room + lamp * pattern, for every scene point ----------
/// st: base, room, lamp (three layers a job); the light used to weigh sightings is that of the round before
pub struct Split {
    pub now: Buf,
    was: Buf,
    med: Buf,
    jobs: Buf,
    t: Buf,
    n: usize,
}
macro_rules! seen {
    ($n:literal, $b:literal, $p:literal, $pre:literal, $body:literal) => {
        K(
            $n,
            $b,
            $p,
            concat!(
                "fn look(ph: f32) -> f32 { let q = fract(ph) * 24.0; let i = u32(q) % 24u; return mix(T[i], T[(i + 1u) % 24u], fract(q)); }
fn phase(z: u32, s: u32, y: f32) -> f32 { let j = J[2u * z]; return j.x * T[24u + s] + j.y * y + j.z; }
fn span(z: u32) -> vec2u { return bitcast<vec2u>(J[2u * z + 1u].xy); }
",
                $pre,
                "---",
                $body
            ),
        )
    };
}
macro_rules! trust { () => { "fn trust(o: u32, N: u32, li: vec4f, sv: f32, c: f32) -> f32 { let r = avg3(abs(li.xyz / W[o].xyz - W[o + N].xyz - W[o + 2u * N].xyz * sv)) / c; return li.w / ((1.0 + r * r) * (1.0 + r * r)); }" } }
macro_rules! seen_q {
    ($n:literal, $b:literal, $p:literal, $body:literal) => {
        K(
            $n,
            $b,
            $p,
            concat!(
                "fn look(ph: f32) -> f32 { let q = fract(ph) * 24.0; let i = u32(q) % 24u; return mix(T[i], T[(i + 1u) % 24u], fract(q)); }
fn phase(z: u32, s: u32, y: f32) -> f32 { let j = J[2u * z]; return j.x * T[24u + s] + j.y * y + j.z; }
fn span(z: u32) -> vec2u { return bitcast<vec2u>(J[2u * z + 1u].xy); }
",
                trust!(),
                "---",
                $body
            ),
        )
    };
}
const BASE: K = seen!("s_base", "C:r4 T:r1 J:r4 W:w4", "", "", "let q = span(z); var a = vec3f(0.0); var n = 1e-3; for (var s = q.x; s < q.x + q.y; s++) { let v = C[s * N + i]; a += v.xyz * v.w; n += v.w; } W[3u * z * N + i] = vec4f(a / n + 1e-4, 0.0); W[(3u * z + 1u) * N + i] = vec4f(1.0); W[(3u * z + 2u) * N + i] = vec4f(0.0);");
const ACC: K = seen_q!("s_acc", "C:r4 Y:r1 T:r1 J:r4 W:r4 E:r1 A:w4", "first", "let q = span(z); let o = 3u * z * N + i; var b = W[o].xyz; if (p.first == 0u) { b *= W[o + N].xyz + 0.5 * W[o + 2u * N].xyz; } var m = vec3f(0.0); var u = vec3f(0.0); var v = vec3f(0.0);
  for (var s = q.x; s < q.x + q.y; s++) { let l = C[s * N + i]; if (l.w == 0.0) { continue; } let sv = look(phase(z, s, Y[s * N + i])); var w = l.w; if (p.first == 0u) { w = trust(o, N, l, sv, 2.0 * E[z] + 1e-3); } let e = l.xyz / b * w; m += w * vec3f(1.0, sv, sv * sv); u += e; v += e * sv; }
  A[o] = vec4f(m, 0.0); A[o + N] = vec4f(u, 0.0); A[o + 2u * N] = vec4f(v, 0.0);");
const SOLVE: K = K("s_solve", "A:r4 B:r4 D:r4 W:r4 O:w4", "first", "let o = 3u * z * N + i; let m = A[o].xyz + 0.25 * B[o].xyz + 0.03 * D[o].xyz; let u = A[o + N].xyz + 0.25 * B[o + N].xyz + 0.03 * D[o + N].xyz; let v = A[o + 2u * N].xyz + 0.25 * B[o + 2u * N].xyz + 0.03 * D[o + 2u * N].xyz;
  var b = W[o].xyz; if (p.first == 0u) { b *= W[o + N].xyz + 0.5 * W[o + 2u * N].xyz; } let det = m.x * (m.z + 0.02 * m.x + 1e-3) - m.y * m.y; let lamp = max((m.x * v - m.y * u) / det, vec3f(0.0)); O[o] = vec4f(b, 0.0); O[o + N] = vec4f(max((u - m.y * lamp) / m.x, vec3f(0.02)), 0.0); O[o + 2u * N] = vec4f(lamp, 0.0);");
const RESID: K = seen!("s_hist", "C:r4 Y:r1 T:r1 J:r4 W:r4 H:wa", "", "", "let q = span(z); let o = 3u * z * N + i; for (var s = q.x; s < q.x + q.y; s++) { let l = C[s * N + i]; if (l.w > 0.0) { atomicAdd(&H[z * 2048u + bin(avg3(abs(l.xyz / W[o].xyz - W[o + N].xyz - W[o + 2u * N].xyz * look(phase(z, s, Y[s * N + i])))))], 1u); } }");
// one invocation per row of the picture; sums are finished on the processor
const WAVE: K = seen_q!("s_wave", "C:r4 Y:r1 T:r1 J:r4 W:r4 E:r1 X:r4 O:w2", "sw", "let q = span(z); let R = p.sw * p.h; var h: array<vec2f, 24>;
  for (var u = 0u; u < p.sw; u++) { let c = y * p.sw + u; let o = 3u * z * R + c; let A = X[o].xyz * X[o + R].xyz; let B = X[o].xyz * X[o + 2u * R].xyz; let t = A + 0.5 * B; let b = B / t;
    for (var s = q.x; s < q.x + q.y; s++) { let l = C[s * R + c]; if (l.w == 0.0) { continue; } let ph = phase(z, s, Y[s * R + c]); let w = trust(o, R, l, look(ph), 2.0 * E[z] + 1e-3); let k = u32(round(fract(ph) * 24.0)) % 24u; h[k] += w * vec2f(dot((l.xyz - A) / t, b), dot(b, b)); } }
  for (var k = 0u; k < 24u; k++) { O[(z * p.h + y) * 24u + k] = h[k]; }");
const LOSS: K = seen!("s_loss", "C:r4 Y:r1 T:r1 J:r4 X:r4 O:w1", "sw", "", "let q = span(z); let R = p.sw * p.h; var e = 0.0;
  for (var u = 0u; u < p.sw; u++) { let c = y * p.sw + u; let o = 3u * z * R + c; let A = X[o].xyz * X[o + R].xyz; let B = X[o].xyz * X[o + 2u * R].xyz; let t = A + 0.5 * B;
    for (var s = q.x; s < q.x + q.y; s++) { let l = C[s * R + c]; if (l.w > 0.0) { e += avg3(min(abs(l.xyz - A - B * look(phase(z, s, Y[s * R + c]))) / t, vec3f(0.5))); } } } O[z * p.h + y] = e;");
const LIT: K = K("s_lit", "X:r4 O:w1", "sw", "let R = p.sw * p.h; var e = 0.0; for (var u = 0u; u < p.sw; u++) { let o = 3u * z * R + y * p.sw + u; let a = max3(X[o].xyz * X[o + R].xyz); let b = max3(X[o].xyz * X[o + 2u * R].xyz); e += f32(a + b > 0.93 && b > 0.3 * a); } O[z * p.h + y] = e;");
const ROLL: K = seen!("s_roll", "T:r1 J:r4 X:r4 G:w4 S:wu", "at mean:f", "", "let o = 3u * z * N + i; let A = X[o].xyz * X[o + N].xyz; let B = X[o].xyz * X[o + 2u * N].xyz; let j = J[2u * z]; let n = p.at + z; let m = A + B * p.mean;
  G[n * N + i] = vec4f(log((A + B * look(j.x * f32(n) + j.y * f32(y) / f32(p.h))) / m), 0.0); let e = 2u * (n * N + i); let v = B / m; S[e] = pack2x16float(v.xy); S[e + 1u] = pack2x16float(vec2f(v.z, 0.0));");

pub fn look(s: &[f64], ph: f64) -> f64 {
    let p = (ph - ph.floor()) * BINS as f64;
    let i = p as usize % BINS;
    s[i] * (1. - p.fract()) + s[(i + 1) % BINS] * p.fract()
}
#[derive(Clone, Debug)]
pub struct Lamp {
    pub s: Vec<f64>,
    pub fa: f64,
    pub k: f64,
    pub mean: f64,
}
#[derive(Clone, Debug, Default)]
pub struct Info {
    pub fa: f64,
    pub k: f64,
    pub agree: f64,
    pub depth: f64,
    pub hot: f64,
    pub route: &'static str,
    pub borrowed: f64,
    pub fine: &'static str,
    pub tripod: bool,
    pub doubt: f64,
    pub judged: bool,
    pub left_alone: bool,
    pub side: bool,
}
/// motion between frames, and scene points followed along it
pub struct Deep {
    pub fb: Flows,
    pub kept: Flows,
    pub cache: Chain,
}
pub struct Rhythm {
    pub n: usize,
    pub l: Buf,
    pub fa: f64,
    pub k: f64,
    pub power: f64,
    pub agree: f64,
    pub ph: f64,
}
fn round(v: f64, d: i32) -> f64 {
    let p = 10f64.powi(d);
    (v * p).round_ties_even() / p
}

impl Eng {
    pub fn lags(n: usize) -> Vec<(u32, u32)> {
        [1usize, 2, 3, 7, 16, 32, 50]
            .iter()
            .filter(|&&l| (l as f64) < n as f64 * 0.7)
            .flat_map(|&l| (0..n - l).step_by(if l < 4 { 1 } else { 2 }).map(move |a| (a as u32, (a + l) as u32)))
            .collect()
    }
    pub async fn pairs(&self, l: &Buf, fl: &Flows, nm: &[(u32, u32)], full: bool) -> Pairs {
        let g = &self.g;
        let (np, b) = (nm.len(), RB * CB);
        let q = g.load(&nm.iter().map(|p| [p.0, p.1, fl.at[p], 0]).collect::<Vec<_>>());
        let (o, y) = (g.buf(np * b * 16), g.buf(np * b * 4));
        g.run(&PAIRS, [CB, RB, np], &[l, &fl.buf, &q, &o, &y], &[self.d.w as u32, self.d.h as u32, full as u32]);
        Pairs { nm: nm.to_vec(), d: g.read(&o, np * b).await, dy: g.read(&y, np * b).await }
    }
    pub fn chain(&self, l: &Buf, fb: &Flows, refs: &[usize], step: usize, n: usize) -> Chain {
        let g = &self.g;
        let (mut at, mut ms, mut plan, mut zero) = (vec![], vec![], vec![vec![vec![]; SPAN75]; 2], vec![]);
        for (i, &r) in refs.iter().enumerate() {
            let o = ms.len();
            zero.push([0, r as u32, i as u32, o as u32]);
            ms.push(r as f32);
            for (s, p) in plan.iter_mut().enumerate() {
                for d in 1..=SPAN75 {
                    let m = if s == 0 {
                        r + d
                    } else if r >= d {
                        r - d
                    } else {
                        break;
                    };
                    if m >= n {
                        break;
                    }
                    let from = if s == 0 { m - 1 } else { m + 1 };
                    let keep = if d % step == 0 {
                        ms.push(m as f32);
                        ms.len() as u32 - 1
                    } else {
                        u32::MAX
                    };
                    p[d - 1].push([fb.at[&(from as u32, m as u32)], m as u32, i as u32, keep]);
                }
            }
            at.push((o as u32, (ms.len() - o) as u32));
        }
        let px = self.px();
        let (c, y, a) = (g.buf(ms.len() * px * 16), g.buf(ms.len() * px * 4), g.buf(refs.len() * px * 16));
        g.run(&START, self.sm(refs.len()), &[l, &g.load(&zero), &c, &y], &[]);
        for p in &plan {
            for (d, q) in p.iter().enumerate() {
                if !q.is_empty() {
                    g.run(&STEP, self.sm(q.len()), &[l, &fb.buf, &g.load(q), &a, &c, &y], &[(d == 0) as u32]);
                }
            }
        }
        Chain { c, y, at, ms }
    }
    /// how strongly, and how consistently, scene points follow one common wave: (strength, agreement, phase) for each (fa, k)
    pub async fn shared(&self, c: &Chain, q: &[(f64, f64)], sub: usize) -> Vec<(f64, f64, f64)> {
        let g = &self.g;
        let (rows, cols, nr) = (self.d.h.div_ceil(sub), self.d.w.div_ceil(sub), c.at.len());
        let o = g.buf(q.len() * rows * nr * 16);
        g.run(
            &SHARED,
            [q.len(), rows, nr],
            &[
                &c.c,
                &c.y,
                &g.load(&c.ms),
                &g.load(&c.at.iter().map(|a| [a.0, a.1]).collect::<Vec<_>>()),
                &g.load(&q.iter().map(|a| [a.0 as f32, a.1 as f32]).collect::<Vec<_>>()),
                &o,
            ],
            &[self.d.w as u32, self.d.h as u32, sub as u32],
        );
        let v = g.read::<[f32; 4]>(&o, q.len() * rows * nr).await;
        (0..q.len())
            .map(|i| {
                let mut t = [0f64; 3];
                for r in v.iter().skip(i).step_by(q.len()) {
                    for j in 0..3 {
                        t[j] += r[j] as f64;
                    }
                }
                let a = t[0].hypot(t[1]);
                (a / (rows * cols * nr) as f64, a / t[2].max(1e-6), t[1].atan2(t[0]))
            })
            .collect()
    }
    async fn tune(&self, c: &Chain, mut fa: f64, mut k: f64) -> (f64, f64) {
        for d in [1., 0.3, 0.1] {
            let l = |m: f64, s: f64| (0..7).map(move |i| m + (i as f64 / 3. - 1.) * s * d);
            let q: Vec<_> = l(fa, 0.004).flat_map(|a| l(k, 0.3).map(move |b| (a, b))).collect();
            let r = self.shared(c, &q, 6).await;
            let b = (0..q.len()).max_by(|&a, &b| r[a].0.total_cmp(&r[b].0)).unwrap();
            (fa, k) = q[b];
        }
        (fa, k)
    }
    pub fn deep(&self, l: &Buf, n: usize) -> Deep {
        let s = self.flats(l, None, n);
        let fb = self.flows(&s, n, &(1..n as u32).flat_map(|i| [(i - 1, i), (i, i - 1)]).collect::<Vec<_>>());
        let kept = self.flows(&s, n, &Self::lags(n));
        let refs: Vec<usize> = (4.min(n / 3)..n).step_by((n / 7).max(1)).collect();
        let cache = self.chain(
            l,
            &fb,
            &refs,
            if n > 60 {
                3
            } else if n > 40 {
                2
            } else {
                1
            },
            n,
        );
        Deep { fb, kept, cache }
    }
    /// what is learnt first about one direction of a clip.  x: small copies
    pub async fn rhythm(&self, x: &Buf, n: usize) -> Rhythm {
        let l = self.shrink(x, n);
        let Deep { kept, cache, .. } = self.deep(&l, n);
        let (fa, k) = search(&self.pairs(&l, &kept, &Self::lags(n), true).await, n);
        let (fa, k) = self.tune(&cache, fa, k).await;
        let (power, agree, ph) = self.shared(&cache, &[(fa, k)], 4).await[0];
        Rhythm { n, l, fa, k, power, agree, ph }
    }
    /// room and lamp light of each scene point, for each job (reference, fa, k, phase shift)
    fn split(&self, c: &Chain, s: &[f64], jobs: &[(usize, f64, f64, f64)], rounds: usize) -> Split {
        let g = &self.g;
        let n = jobs.len();
        let (one, three) = (self.sm(n), self.sm(3 * n));
        let px = self.px() * 48 * n;
        let t = g.load(&s.iter().map(|&v| v as f32).chain(c.ms.iter().copied()).collect::<Vec<_>>());
        let j = g.load(
            &jobs
                .iter()
                .flat_map(|q| {
                    [[q.1 as f32, q.2 as f32, q.3 as f32, 0.], [f32::from_bits(c.at[q.0].0), f32::from_bits(c.at[q.0].1), 0., 0.]]
                })
                .collect::<Vec<_>>(),
        );
        let (mut was, mut now, mut med) = (g.buf(px), g.buf(px), g.buf(n * 4));
        g.run(&BASE, one, &[&c.c, &t, &j, &now], &[]);
        for i in 0..rounds {
            if i > 0 {
                let h = g.zeros(n * 2048);
                g.run(&RESID, one, &[&c.c, &c.y, &t, &j, &now, &h], &[]);
                med = g.medians(&h, n);
            }
            let a = g.buf(px);
            g.run(&ACC, one, &[&c.c, &c.y, &t, &j, &now, &med, &a], &[(i == 0) as u32]);
            let (b, d) = (g.blur(&a, three, 2.), g.blur(&a, three, 8.));
            let new = g.buf(px);
            g.run(&SOLVE, one, &[&a, &b, &d, &now, &new], &[(i == 0) as u32]);
            was = std::mem::replace(&mut now, new);
        }
        Split { now, was, med, jobs: j, t, n }
    }
    async fn wave(&self, c: &Chain, fa: f64, k: f64, mut s: Vec<f64>, rounds: usize) -> Vec<f64> {
        let g = &self.g;
        let jobs: Vec<_> = (0..c.at.len()).map(|r| (r, fa, k, 0.)).collect();
        let h = self.d.h;
        for _ in 0..rounds {
            let q = self.split(c, &s, &jobs, 3);
            let o = g.buf(q.n * h * BINS * 8);
            g.run(&WAVE, [1, h, q.n], &[&c.c, &c.y, &q.t, &q.jobs, &q.was, &q.med, &q.now, &o], &[self.d.w as u32]);
            let mut t = [[0f64, 1e-6]; BINS];
            for (i, v) in g.read::<[f32; 2]>(&o, q.n * h * BINS).await.iter().enumerate() {
                t[i % BINS][0] += v[0] as f64;
                t[i % BINS][1] += v[1] as f64;
            }
            let r: Vec<f64> = t.iter().map(|t| t[0] / t[1]).collect();
            s = (0..BINS).map(|i| (r[(i + BINS - 1) % BINS] + 2. * r[i] + r[(i + 1) % BINS]) / 4.).collect();
            let (lo, hi) = s.iter().fold((f64::MAX, f64::MIN), |a, &v| (a.0.min(v), a.1.max(v)));
            for v in &mut s {
                *v = (*v - lo) / (hi - lo).max(1e-6);
            }
        }
        s
    }
    /// re-time the bands against the pattern itself, which is far sharper than the plain wave used to find them
    async fn refine(&self, c: &Chain, mut fa: f64, mut k: f64, mut s: Vec<f64>) -> (f64, f64, Vec<f64>) {
        let g = &self.g;
        let h = self.d.h;
        let mid =
            c.at.iter().map(|a| c.ms[a.0 as usize..][..a.1 as usize].iter().map(|&v| v as f64).sum::<f64>() / a.1 as f64).sum::<f64>()
                / c.at.len() as f64;
        for d in [1., 0.35] {
            let l = |m: f64, s: f64| (0..5).map(move |i| m + (i as f64 / 2. - 1.) * s * d);
            let q: Vec<_> = l(fa, 0.0016).flat_map(|a| l(k, 0.12).map(move |b| (a, b))).collect();
            let ph = |a: f64, b: f64| (fa - a) * mid + (k - b) * 0.5;
            let half: Vec<_> = (1..c.at.len()).step_by(2).collect();
            let jobs: Vec<_> = q.iter().flat_map(|&(a, b)| half.iter().map(move |&r| (r, a, b, ph(a, b)))).collect();
            let mut loss = vec![];
            for j in jobs.chunks(15) {
                let e = self.split(c, &s, j, 2);
                let o = g.buf(e.n * h * 4);
                g.run(&LOSS, [1, h, e.n], &[&c.c, &c.y, &e.t, &e.jobs, &e.now, &o], &[self.d.w as u32]);
                g.flush();
                loss.push((o, e.n));
            }
            let mut v = vec![];
            for (o, n) in &loss {
                v.extend(g.read::<f32>(o, n * h).await.chunks(h).map(|r| r.iter().map(|&v| v as f64).sum::<f64>()));
            }
            let t: Vec<f64> = v.chunks(half.len().max(1)).map(|r| r.iter().sum()).collect();
            let b = (0..t.len()).min_by(|&a, &b| t[a].total_cmp(&t[b])).unwrap_or(12);
            let (a, b) = q[b];
            let sh = ph(a, b);
            s = (0..BINS).map(|i| look(&s, i as f64 / BINS as f64 + sh)).collect();
            (fa, k) = (a, b);
        }
        (fa, k, s)
    }
    /// log brightness error caused by one lamp's bands and each spot's share of lamp light, or None when there is no such lamp
    pub async fn rolling(&self, r: &Rhythm, e: &mut Deep) -> (Option<(Buf, Buf, Lamp)>, Info) {
        let g = &self.g;
        let (n, h, c) = (r.n, self.d.h, &e.cache);
        let nm = Self::lags(n);
        let (fa, k) = search(&self.pairs(&r.l, &e.kept, &nm, false).await, n);
        let (fa, k) = self.tune(c, fa, k).await;
        let (power, agree, ph) = self.shared(c, &[(fa, k)], 4).await[0];
        let mut info =
            Info { fa: round(fa, 4), k: round(k, 2), agree: round(agree, 2), depth: round(power, 3), route: "v2", ..Default::default() };
        if agree < 0.5 || power < if agree >= 0.8 { 0.02 } else { 0.06 } {
            return (None, info);
        }
        let s = self.wave(c, fa, k, (0..BINS).map(|i| 0.5 + 0.5 * (TAU * i as f64 / BINS as f64 - ph).cos()).collect(), 5).await;
        let (fa, k, s) = self.refine(c, fa, k, s).await;
        let s = self.wave(c, fa, k, s, 3).await;
        let mut mean = s.iter().sum::<f64>() / BINS as f64;
        let jobs: Vec<_> = (0..c.at.len()).map(|r| (r, fa, k, 0.)).collect();
        let q = self.split(c, &s, &jobs, 3);
        let o = g.buf(q.n * h * 4);
        g.run(&LIT, [1, h, q.n], &[&q.now, &o], &[self.d.w as u32]);
        let hot = g.read::<f32>(&o, q.n * h).await.iter().map(|&v| v as f64).sum::<f64>() / (q.n * self.px()) as f64;
        drop(q);
        if hot > 0.02 {
            mean = 1.;
        }
        let no = || g.buf(16);
        e.cache = Chain { c: no(), y: no(), at: vec![], ms: vec![] };
        e.kept = Flows { buf: no(), at: Default::default() };
        info = Info { fa: round(fa, 4), k: round(k, 2), route: "v3", hot: round(hot, 3), ..info };
        let (gain, share) = (g.buf(n * self.px() * 16), g.buf(n * self.px() * 8));
        for a in (0..n).step_by(8) {
            let refs: Vec<usize> = (a..n.min(a + 8)).collect();
            let c = self.chain(
                &r.l,
                &e.fb,
                &refs,
                if n > 60 {
                    5
                } else if n > 40 {
                    3
                } else {
                    1
                },
                n,
            );
            let jobs: Vec<_> = (0..refs.len()).map(|r| (r, fa, k, 0.)).collect();
            let q = self.split(&c, &s, &jobs, 3);
            g.run(&ROLL, self.sm(q.n), &[&q.t, &q.jobs, &q.now, &gain, &share], &[a as u32, f(mean as f32)]);
            g.flush();
        }
        (Some((gain, share, Lamp { s, fa, k, mean })), info)
    }
}
