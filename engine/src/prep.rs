//! Small copies of the frames. Everything is worked out on these; the full-size video is only touched when it is read and when the result is made.
use crate::{
    flow::{Flow, Flows},
    gpu::{f, half, Buf, Gpu, K},
};

pub const RAD: usize = 8;
pub const SPAN: usize = 2 * RAD + 1;
/// size of the small copies that everything is worked out on: 320 x 180
const POINTS: usize = 320 * 180;
/// graphics memory they need in one piece, in bytes, and the least that still gives good results
const ROOM: u64 = 320 << 20;
const LEAST: usize = 128 << 20;
/// w, h: size used for tracking; w2, h2: twice that, the size of the small copies; fw, fh: the video
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dim {
    pub w: usize,
    pub h: usize,
    pub w2: usize,
    pub h2: usize,
    pub fw: usize,
    pub fh: usize,
}
impl Dim {
    /// about that many points in the video's own shape, whatever its size
    pub fn of(fw: usize, fh: usize, points: usize) -> Self {
        let s = (points as f64 / (fw * fh) as f64).sqrt();
        let r = |v: f64| ((v / 4.).round() as usize * 4).max(32);
        let (mut w, mut h) = (r(fw as f64 * s), r(fh as f64 * s));
        while w * h > points && w.max(h) > 36 {
            if w > h {
                w -= 4
            } else {
                h -= 4
            }
        }
        Self { w, h, w2: 2 * w, h2: 2 * h, fw, fh }
    }
}
pub struct Eng {
    pub g: std::rc::Rc<Gpu>,
    pub d: Dim,
    pub flow: Flow,
}

/// one frame to its small copy: linear light as half floats, and in the fourth two shares of pixels neither black nor blown out (in 30ths: strict + 32 * loose)
const TAKE: K = K("take", "R:ru O:wu", "W H", "let r = vec2f(f32(p.W) / f32(p.w), f32(p.H) / f32(p.h)); let a = vec2f(f32(x), f32(y)) * r; let b = a + r; var s = vec3f(0.0); var o = 0.0; var q2 = 0.0; var n = 0.0;
  for (var v = u32(a.y); v < min(p.H, u32(ceil(b.y - 1e-3))); v++) { for (var u = u32(a.x); u < min(p.W, u32(ceil(b.x - 1e-3))); u++) { let q = vec2f(f32(u), f32(v)); let c = max(min(b, q + 1.0) - max(a, q), vec2f(0.0)); let k = c.x * c.y; let e = R[v * p.W + u]; let m = max3(raw3(e)); s += k * lin3(e); o += k * f32(m < 250.0 && m > 14.0); q2 += k * f32(m <= 250.0 && m >= 12.0); n += k; } }
  s /= n; O[2u * i] = pack2x16float(s.xy); O[2u * i + 1u] = pack2x16float(vec2f(s.z, round(o / n * 30.0) + 32.0 * round(q2 / n * 30.0)));");
const FLIP: K = K("flip", "R:ru O:wu", "", "O[i] = R[x * p.h + y];");
const FLIP2: K =
    K("flip2", "R:ru O:wu", "", "let a = 2u * (z * N + i); let b = 2u * (z * N + x * p.h + y); O[a] = R[b]; O[a + 1u] = R[b + 1u];");
const SHRINK: K = K("shrink", "X:ru L:w4", "", concat!(half!("X"), "---var a = vec3f(0.0); var o = 0.0; for (var j = 0u; j < 2u; j++) { for (var k = 0u; k < 2u; k++) { let q = z * N * 4u + (2u * y + j) * 2u * p.w + 2u * x + k; a += Xh(q); o += unpack2x16float(X[2u * q + 1u]).y % 32.0 / 30.0; } }
  L[z * N + i] = vec4f(log(a / 4.0 + 2e-3), f32(o / 4.0 > 0.9));"));
const GREEN: K = K("green", "L:r4 G:r4 O:w1", "", "O[z * N + i] = L[z * N + i].y - G[z * N + i].y;");
const GREEN0: K = K("green0", "L:r4 O:w1", "", "O[z * N + i] = L[z * N + i].y;");
const DETAIL: K = K("flat_d", "G:r1 B:r1 D:w1 E:w1", "", "let j = z * N + i; let d = G[j] - B[j]; D[j] = d; E[j] = d * d;");
const FLAT: K = K("flat", "D:r1 E:r1 S:w2", "", "let j = z * N + i; let e = max(E[j], 0.0); S[j] = vec2f(floor(clamp(128.0 + 45.0 * D[j] / sqrt(e + 0.003), 0.0, 255.0)), e / (e + 0.002) + 1e-3);");
/// brightness change (log, small) onto the listed small copies, in place.  keep: what is nearly blown out is not darkened
const APPLY: K = K("apply", "X:wu G:r4 F:ru", "gw gh sign:f keep", concat!(half!("X"), "---let n = F[z]; let j = n * N + i; let t = upt(x, y, p.w, p.h, p.gw, p.gh); let b = n * p.gw * p.gh; var g = $G(b, t).xyz * p.sign; let v = Xh(j);
  if (p.keep == 1u) { let k = clamp((1.0 - enc1(min(max3(v), 1.0))) * 255.0 / 12.0, 0.0, 1.0); g = select(g, g * k, g < vec3f(0.0)); } let r = min(v * exp(g), vec3f(1.0)); X[2u * j] = pack2x16float(r.xy); X[2u * j + 1u] = pack2x16float(vec2f(r.z, 0.0));"));
/// add a brightness change to the running total (half floats)
const ADD: K = K("add", "T:wu G:r4 F:ru", "sign:f start", concat!(half!("T"), "---let j = F[z] * N + i; let r = Th(j) + p.sign * G[(F[z] - p.start) * N + i].xyz; T[2u * j] = pack2x16float(r.xy); T[2u * j + 1u] = pack2x16float(vec2f(r.z, 0.0));"));
const GAIN: K = K("gain", "X:wu T:ru", "", concat!(half!("X"), half!("T"), "---let j = z * N + i; let r = min(Xh(j) * exp(Th(j)), vec3f(1.0)); X[2u * j] = pack2x16float(r.xy); X[2u * j + 1u] = pack2x16float(vec2f(r.z, 0.0));"));
const BOTH: K = K(
    "both",
    "A:wu B:ru",
    "",
    concat!(
        half!("A"),
        half!("B"),
        "---let j = z * N + i; let v = Ah(j) + Bh(j); A[2u * j] = pack2x16float(v.xy); A[2u * j + 1u] = pack2x16float(vec2f(v.z, 0.0));"
    ),
);
const COPY: K = K("copy", "A:ru B:wu", "n", "if (i < p.n) { B[i] = A[i]; }");

impl Eng {
    pub async fn new(fw: usize, fh: usize) -> Result<Self, String> {
        // the full-size neighbours that very dark bands are filled from cannot be made smaller
        let g = Gpu::new((SPAN * fw * fh * 4).max(LEAST) as u64).await?;
        // the notes on a stretch of small copies can: a chip that allows less memory in one piece gets smaller copies
        let points = (POINTS as u64).min(POINTS as u64 * g.most() / ROOM) as usize;
        let d = Dim::of(fw, fh, points);
        let flow = Flow::new(&g, d.w, d.h);
        Ok(Self { g: g.into(), d, flow })
    }
    /// the same for frames flipped over their diagonal (bands that run up and down then run across)
    pub fn flipped(&self) -> Self {
        let d = self.d;
        let d = Dim { w: d.h, h: d.w, w2: d.h2, h2: d.w2, fw: d.fh, fh: d.fw };
        Self { g: self.g.clone(), d, flow: self.flow.flipped(&self.g) }
    }
    /// small copies of the flipped frames
    pub fn flip(&self, x: &Buf, n: usize) -> Buf {
        let o = self.g.buf(n * self.one());
        self.g.run(&FLIP2, [self.d.h2, self.d.w2, n], &[x, &o], &[]);
        o
    }
    /// one full-size frame, flipped
    pub fn flip_full(&self, x: &Buf) -> Buf {
        let o = self.g.buf(self.d.fw * self.d.fh * 4);
        self.g.run(&FLIP, [self.d.fh, self.d.fw, 1], &[x, &o], &[]);
        o
    }
    /// for checking: save a buffer to the folder named in DUMP
    pub async fn dump(&self, name: &str, b: &Buf, words: usize) {
        if let Ok(d) = std::env::var("DUMP") {
            let v = self.g.read::<u32>(b, words).await;
            std::fs::write(format!("{d}/{name}.bin"), bytemuck::cast_slice::<u32, u8>(&v)).unwrap();
        }
    }
    pub fn sm(&self, n: usize) -> [usize; 3] {
        [self.d.w, self.d.h, n]
    }
    pub fn px(&self) -> usize {
        self.d.w * self.d.h
    }
    /// bytes of one small copy
    pub fn one(&self) -> usize {
        self.d.w2 * self.d.h2 * 8
    }
    pub fn take(&self, raw: &Buf) -> Buf {
        let o = self.g.buf(self.one());
        self.g.run(&TAKE, [self.d.w2, self.d.h2, 1], &[raw, &o], &[self.d.fw as u32, self.d.fh as u32]);
        o
    }
    /// log light (rgb) and "neither black nor blown out" (w)
    pub fn shrink(&self, x: &Buf, n: usize) -> Buf {
        let o = self.g.buf(n * self.px() * 16);
        self.g.run(&SHRINK, self.sm(n), &[x, &o], &[]);
        o
    }
    /// tracking pictures of l (minus g)
    pub fn flats(&self, l: &Buf, sub: Option<&Buf>, n: usize) -> Buf {
        let (g, s) = (&self.g, self.sm(n));
        let one = n * self.px() * 4;
        let a = g.buf(one);
        if let Some(q) = sub {
            g.run(&GREEN, s, &[l, q, &a], &[]);
        } else {
            g.run(&GREEN0, s, &[l, &a], &[]);
        }
        let b = g.blur_xy(&a, s, 7., 0.6, true);
        let (d, e) = (g.buf(one), g.buf(one));
        g.run(&DETAIL, s, &[&a, &b, &d, &e], &[]);
        drop((a, b));
        let e = g.blur1(&e, s, 6.);
        let o = g.buf(2 * one);
        g.run(&FLAT, s, &[&d, &e, &o], &[]);
        o
    }
    pub fn flows(&self, s: &Buf, n: usize, q: &[(u32, u32)]) -> Flows {
        self.flow.run(&self.g, s, n, q)
    }
    /// multiply the listed small copies by exp(sign * gain)
    pub fn apply(&self, x: &Buf, gain: &Buf, (gw, gh): (usize, usize), sign: f32, keep: bool, which: &[u32]) {
        if !which.is_empty() {
            self.g.run(
                &APPLY,
                [self.d.w2, self.d.h2, which.len()],
                &[x, gain, &self.g.load(which)],
                &[gw as u32, gh as u32, f(sign), keep as u32],
            );
        }
    }
    /// total += sign * gain for the listed frames; the gain's first frame is `from`
    pub fn add(&self, total: &Buf, gain: &Buf, (w, h): (usize, usize), sign: f32, which: &[u32], from: usize) {
        if !which.is_empty() {
            self.g.run(&ADD, [w, h, which.len()], &[total, gain, &self.g.load(which)], &[f(sign), from as u32]);
        }
    }
    /// multiply all small copies by exp(total), both at the same size
    pub fn gain(&self, x: &Buf, total: &Buf, n: usize) {
        self.g.run(&GAIN, [self.d.w2, self.d.h2, n], &[x, total], &[]);
    }
    /// a += b, half floats
    pub fn both(&self, a: &Buf, b: &Buf, grid: [usize; 3]) {
        self.g.run(&BOTH, grid, &[a, b], &[]);
    }
    pub fn copy(&self, a: &Buf, words: usize) -> Buf {
        let b = self.g.buf(words * 4);
        self.g.run(&COPY, [1 << 12, words.div_ceil(1 << 12), 1], &[a, &b], &[words as u32]);
        b
    }
}
/// 0..n as a list
pub fn all(n: usize) -> Vec<u32> {
    (0..n as u32).collect()
}
/// frames compared with frame n
pub fn near(n: usize, len: usize) -> std::ops::Range<usize> {
    (n.saturating_sub(RAD)).min(len.saturating_sub(SPAN))..len.min((n + RAD + 1).max(SPAN))
}
