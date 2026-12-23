//! The first correction: a smooth brightness map for every frame, then strips too dark to brighten borrowed from neighbouring frames.
use crate::{
    fine::PICK_G,
    gpu::{f, half, Buf, K},
    pipeline::Work,
    prep::*,
    rhythm::{median, par, Deep, Info, Lamp, Rhythm, CB},
    slow,
};
pub const LEVEL: f64 = 0.2;

const SMALL: K = K("small", "X:ru L:w4", "W H", concat!(half!("X"), "---let x0 = x * p.W / p.w; let y0 = min(y * p.H / p.h, p.H - 1u); let x1 = max((x + 1u) * p.W / p.w, x0 + 1u); let y1 = min(max((y + 1u) * p.H / p.h, y0 + 1u), p.H); var a = vec3f(0.0); var o = 0.0; for (var v = y0; v < y1; v++) { for (var u = x0; u < x1; u++) { let j = z * p.W * p.H + v * p.W + u; a += Xh(j); o += 1.0 - floor(unpack2x16float(X[2u * j + 1u]).y / 32.0) / 30.0; } }
  let n = f32((x1 - x0) * (y1 - y0)); L[z * N + i] = vec4f(log(max(a / n, vec3f(1e-3))), clamp(1.0 - 2.0 * o / n, 0.0, 1.0));"));
const MINUS: K = K("minus", "A:r4 B:r4 O:w4", "", "let j = z * N + i; O[j] = vec4f(A[j].xyz - B[j].xyz, A[j].w);");
const PLUS: K = K("plus", "A:r4 B:r4 O:w4", "", "let j = z * N + i; O[j] = vec4f(A[j].xyz + B[j].xyz, A[j].w);");
// ---------- local: compare with neighbouring frames ----------
// S: brightness error found so far
const L_DIFF: K = K("l_diff", "L:r4 S:ru F:ru Q:rv O:w4", "", concat!(half!("S"), "---let q = Q[z]; let at = vec2f(f32(x), f32(y)) + fl(F[q.z * N + i]); let t = tap(at, p.w, p.h); let o = q.y * N; let v = $L(o, t); let a = L[q.x * N + i]; O[z * N + i] = vec4f(v.xyz - St(o, t) - a.xyz + Sh(q.x * N + i), a.w * insd(at, p.w, p.h) * f32(v.w > 0.9));"));
// M is smooth across the picture, so it is kept at a quarter of the width (p.f) and read between its points
const L_HIST: K = K("l_hist", "D:r4 M:r4 H:wa", "f", "let j = z * N + i; if (D[j].w > 0.0) { let c = p.w / p.f; let u = upt(x, y, p.w, p.h, c, p.h); let o = z * c * p.h; let m = $M(o, u); let e = abs(D[j].xyz - m.xyz / (m.w + 1e-3)); atomicAdd(&H[z * 2048u + bin(max3(e))], 1u); }");
const L_WEIGH: K = K("l_weigh", "D:r4 M:r4 E:r1 O:w4", "first f", "var a = vec4f(0.0); let W = p.w * p.f; for (var k = 0u; k < p.f; k++) { let j = z * W * p.h + y * W + x * p.f + k; var w = D[j].w; if (p.first == 0u && w > 0.0) { let u = upt(x * p.f + k, y, W, p.h, p.w, p.h); let o = z * N; let m = $M(o, u); let r = max3(abs(D[j].xyz - m.xyz / (m.w + 1e-3))) / max(2.0 * E[z], 0.01); w /= (1.0 + r * r) * (1.0 + r * r); } a += vec4f(D[j].xyz * w, w); } O[z * N + i] = a / f32(p.f);");
const L_SUM: K = K("l_sum", "M:r4 Q:rv J:rv W:r1 O:wu", "f", "let q = J[z]; let c = p.w / p.f; let u = upt(x, y, p.w, p.h, c, p.h); var a = vec3f(0.0); var t = 1.0; for (var s = q.x; s < q.x + q.y; s++) { let o = s * c * p.h; let m = $M(o, u); a -= W[s] * m.xyz / (m.w + 1e-3); t += W[s]; } a /= t; let e = 2u * (q.z * N + i); O[e] = pack2x16float(a.xy); O[e + 1u] = pack2x16float(vec2f(a.z, 0.0));");
/// back from half floats
const L_OPEN: K = K("l_open", "S:ru O:w4", "", concat!(half!("S"), "---O[z * N + i] = vec4f(Sh(z * N + i), 0.0);"));
// ---------- borrow ----------
const LUM: K = K("b_lum", "L:r4 O:w1", "", "O[z * N + i] = avg3(L[z * N + i].xyz);");
const B_REF: K = K("b_ref", "Y:r1 L:r1 F:ru Q:rv J:rv O:w4", "", "let q = J[z]; var v: array<f32, 16>; for (var s = 0u; s < q.y; s++) { let e = Q[q.x + s]; let o = e.y * N; let t = tap(vec2f(f32(x), f32(y)) + fl(F[e.z * N + i]), p.w, p.h); let a = $Y(o, t); var k = s; while (k > 0u && v[k - 1u] > a) { v[k] = v[k - 1u]; k--; } v[k] = a; }
  let c = 0.7 * f32(q.y - 1u); let l = u32(c); let r = mix(v[l], v[min(l + 1u, q.y - 1u)], fract(c)); let miss = r - L[q.z * N + i]; let b = f32(r > log(0.012)); O[q.z * N + i] = vec4f(r, miss, b, b * f32(miss > log(3.0)));");
const B_ROW: K = K("b_row", "A:r4 O:w1", "sw", "var t = 0.0; var b = 0.0; for (var u = 0u; u < p.sw; u++) { let v = A[(z * p.h + y) * p.sw + u]; t += v.w; b += v.z; } O[z * p.h + y] = t / (b + 8.0);");
const B_MASK: K = K(
    "b_mask",
    "A:r4 R:r1 O:w1",
    "",
    "let v = A[z * N + i]; O[z * N + i] = ramp(v.y, log(3.0), log(5.0)) * v.z * ramp(R[z * p.h + y], 0.3, 0.5);",
);
pub const TOP: K = K(
    "top",
    "A:r1 O:w1",
    "sw",
    "var t = 0.0; for (var u = 0u; u < p.sw; u++) { t = max(t, A[(z * p.h + y) * p.sw + u]); } O[z * p.h + y] = t;",
);
const AIM: K = K("b_aim", "A:r4 O:w1", "", "O[z * N + i] = A[z * N + i].x;");
const B_WEIGH: K = K("b_weigh", "Y:r1 A:r1 F:ru Q:rv W:r1 O:w1", "", "let e = Q[z]; let at = vec2f(f32(x), f32(y)) + fl(F[e.z * N + i]); let t = tap(at, p.w, p.h); let o = e.y * N; let v = $Y(o, t); O[z * N + i] = ramp(v - A[e.x * N + i], -0.5, -0.15) * insd(at, p.w, p.h) * W[z];");
const B_MIX2: K = K("b_mix2", "X:ru F:ru W:r1 M:r1 Q:rv J:rv O:wu", "sw sh job", concat!(half!("X"), "---let q = J[p.job]; let n = p.sw * p.sh; let u = upt(x, y, p.w, p.h, p.sw, p.sh); let o = q.z * n; let need = $M(o, u); var a = vec3f(0.0); var d = 1e-6; let here = vec2f(f32(x), f32(y)); let at = q.z * N + i;
  for (var s = q.x; s < q.x + q.y; s++) { let k = s * n; let w = $W(k, u); if (w <= 0.0) { continue; } let m = ~F(k, u) * (f32(p.w) / f32(p.sw)); a += w * Xt(Q[s].y * N, tap(here + m, p.w, p.h)); d += w; }
  let k = need * ramp(d, 0.02, 0.1); let v = Xh(at) * (1.0 - k) + k * a / d; O[2u * at] = pack2x16float(v.xy); O[2u * at + 1u] = pack2x16float(vec2f(v.z, k));"));
/// the same at full size. R: a ring of corrected frames; J: first pair, pairs, place in the ring, frame; V: place in the ring of every pair's other frame
pub const B_MIX: K = K("b_mix", "R:ru F:ru W:r1 M:r1 V:ru O:wu", "sw sh first count slot frame", "let n = p.sw * p.sh; let u = upt(x, y, p.w, p.h, p.sw, p.sh); let o = p.frame * n; let need = $M(o, u); var a = vec3f(0.0); var d = 1e-6; let here = vec2f(f32(x), f32(y)); let mine = R[p.slot * N + i];
  for (var s = p.first; s < p.first + p.count; s++) { let k = s * n; let w = $W(k, u); if (w <= 0.0) { continue; } let m = ~F(k, u) * vec2f(f32(p.w) / f32(p.sw), f32(p.h) / f32(p.sh)); let t = tap(here + m, p.w, p.h); let b = V[s] * N; a += w * (lin3(R[b + t.i.x]) * t.w.x + lin3(R[b + t.i.y]) * t.w.y + lin3(R[b + t.i.z]) * t.w.z + lin3(R[b + t.i.w]) * t.w.w); d += w; }
  let k = need * ramp(d, 0.02, 0.1); O[i] = put3(lin3(mine) * (1.0 - k) + k * a / d);");
const B_SHARE: K = K("b_share", "R:ru J:rv O:w1", "W", "var t = 0.0; let o = (J[z].z * p.h + y) * p.W; for (var u = 0u; u < p.W; u++) { t += unpack2x16float(R[2u * (o + u) + 1u]).y; } O[z * p.h + y] = t;");
const LIFT: K =
    K("lift", "S:ru O:w4", "up:f", concat!(half!("S"), "---O[z * N + i] = vec4f(log(1.0 + p.up * min(Sh(z * N + i), vec3f(3.0))), 0.0);"));

/// what is needed to borrow strips again at full size: tracking pictures, light, the light to aim for and where strips are needed
pub struct Borrow {
    pub n: usize,
    pub s: Buf,
    pub y: Buf,
    pub aim: Buf,
    pub need: Buf,
    pub pick: Vec<usize>,
}
/// for the given frames: pairs with their neighbours (frame, neighbour, place), jobs (first pair, pairs, frame), weights
pub fn pairs_of(frames: &[usize], n: usize) -> (Vec<[u32; 4]>, Vec<[u32; 4]>, Vec<f32>) {
    let (mut q, mut w) = (vec![], vec![]);
    let j = frames
        .iter()
        .map(|&a| {
            let o = q.len();
            for m in a.saturating_sub(RAD)..n.min(a + RAD + 1) {
                if m != a {
                    q.push([a as u32, m as u32, q.len() as u32, 0]);
                    w.push(win(m as i64 - a as i64).powi(4) as f32);
                }
            }
            [o as u32, (q.len() - o) as u32, a as u32, 0]
        })
        .collect();
    (q, j, w)
}
fn win(k: i64) -> f64 {
    (std::f64::consts::PI * k as f64 / (2 * RAD + 2) as f64).cos()
}

impl Eng {
    fn sum4(&self, k: &K, a: &Buf, b: &Buf, n: usize) -> Buf {
        let o = self.g.buf(n * self.px() * 16);
        self.g.run(k, self.sm(n), &[a, b, &o], &[]);
        o
    }
    fn open(&self, a: &Buf, n: usize) -> Buf {
        let o = self.g.buf(n * self.px() * 16);
        self.g.run(&L_OPEN, self.sm(n), &[a, &o], &[]);
        o
    }
    /// log brightness error of every frame, from the smooth part of its difference with its neighbours.  l: light and "usable"
    pub fn local(&self, l: &Buf, pic: &Buf, n: usize) -> Buf {
        let g = &self.g;
        let px = self.px();
        let total = g.zeros(n * px * 2);
        const F: usize = 4;
        let small = |np: usize| [self.d.w / F, self.d.h, np];
        // the motion of half the frames at a time; the order turns round each time, so that the half at hand is used twice
        let mid = n;
        let motion = |k: usize| {
            let fs: Vec<_> = if k == 0 { 0..mid } else { mid..n }.collect();
            let q: Vec<_> = pairs_of(&fs, n).0.iter().map(|p| (p[0], p[1])).collect();
            (k, self.flows(pic, n, &q))
        };
        let mut have = None;
        for (turn, (sy, sx)) in [(5., 16.), (3., 10.), (2., 5.)].into_iter().enumerate() {
            let new = g.buf(n * px * 8);
            for k in [turn % 2, 1 - turn % 2] {
                let (from, to) = if k == 0 { (0, mid) } else { (mid, n) };
                if from == to {
                    continue;
                }
                if have.as_ref().is_none_or(|h: &(usize, crate::flow::Flows)| h.0 != k) {
                    drop(have.take());
                    g.settle();
                    have = Some(motion(k));
                }
                let fl = &have.as_ref().unwrap().1;
                for a in (from..to).step_by(4) {
                    let (mut q, j, w) = pairs_of(&(a..to.min(a + 4)).collect::<Vec<_>>(), n);
                    let w: Vec<f32> = w.iter().map(|v| v.sqrt()).collect();
                    for p in &mut q {
                        p[2] = fl.at[&(p[0], p[1])];
                    }
                    let (np, s) = (q.len(), self.sm(q.len()));
                    if np == 0 {
                        continue;
                    }
                    let q = g.load(&q);
                    let d = g.buf(np * px * 16);
                    g.run(&L_DIFF, s, &[l, &total, &fl.buf, &q, &d], &[]);
                    let mut m = g.buf(16);
                    let mut med = g.buf(np * 4);
                    for it in 0..3 {
                        if it > 0 {
                            let h = g.zeros(np * 2048);
                            g.run(&L_HIST, s, &[&d, &m, &h], &[F as u32]);
                            med = g.medians(&h, np);
                        }
                        let c = small(np);
                        let o = g.buf(np * px * 16 / F);
                        g.run(&L_WEIGH, c, &[&d, &m, &med, &o], &[(it == 0) as u32, F as u32]);
                        m = g.blur_xy(&o, c, sx / F as f32, sy, false);
                    }
                    g.run(&L_SUM, self.sm(j.len()), &[&m, &q, &g.load(&j), &g.load(&w), &new], &[F as u32]);
                    g.flush();
                }
            }
            self.both(&total, &new, self.sm(n));
        }
        drop(have);
        self.open(&total, n)
    }
    fn soft_lum(&self, l: &Buf, n: usize) -> Buf {
        let o = self.g.buf(n * self.px() * 4);
        self.g.run(&LUM, self.sm(n), &[l, &o], &[]);
        self.g.blur1(&o, self.sm(n), 1.)
    }
    /// where a band is so dark that brightening it would be mostly noise: that strip from neighbouring frames, moved into place.  Returns what is needed to do the same at full size
    pub async fn borrow(&self, x: &Buf, out: &mut Buf, n: usize) -> (Option<Borrow>, f64) {
        let g = &self.g;
        let (px, s, h) = (self.px(), self.sm(n), self.d.h);
        if n < 2 {
            return (None, 0.);
        }
        let l = self.soft_lum(&self.shrink(x, n), n);
        let (y, s2) = {
            let lo = self.shrink(out, n);
            (self.soft_lum(&lo, n), self.flats(&lo, None, n))
        };
        let a = g.buf(n * px * 16);
        for c in (0..n).step_by(16) {
            let m: Vec<usize> = (c..n.min(c + 16)).collect();
            let (q, j, _) = pairs_of(&m, n);
            let fl = g.buf(q.len() * px * 4);
            self.flow.put(g, &s2, n, &q.iter().map(|p| (p[0], p[1])).collect::<Vec<_>>(), &fl, 0, c == 0);
            g.run(&B_REF, self.sm(m.len()), &[&y, &l, &fl, &g.load(&q), &g.load(&j), &a], &[]);
            g.flush();
        }
        self.dump("y", &y, n * px).await;
        self.dump("l", &l, n * px).await;
        self.dump("a", &a, n * px * 4).await;
        drop(l);
        let r = g.buf(n * h * 4);
        g.run(&B_ROW, [1, h, n], &[&a, &r], &[self.d.w as u32]);
        let r = g.blur_xy(&r, [1, h, n], 0., 1.5, true);
        let m = g.buf(n * px * 4);
        g.run(&B_MASK, s, &[&a, &r, &m], &[]);
        let m = g.blur1(&m, s, 1.2);
        let t = g.buf(n * h * 4);
        g.run(&TOP, [1, h, n], &[&m, &t], &[self.d.w as u32]);
        let t = g.read::<f32>(&t, n * h).await;
        let pick: Vec<usize> = (0..n).filter(|&i| t[i * h..(i + 1) * h].iter().any(|&v| v >= 0.05)).collect();
        if pick.is_empty() {
            return (None, 0.);
        }
        let aim = g.buf(n * px * 4);
        g.run(&AIM, s, &[&a, &aim], &[]);
        drop(a);
        let b = Borrow { n, s: s2, y, aim, need: m, pick: pick.clone() };
        let (w2, h2) = (self.d.w2, self.d.h2);
        let res = self.copy(out, n * self.one() / 4);
        let mut share = 0.;
        for (i, c) in pick.chunks(4).enumerate() {
            let mv = self.moves(&b, c, i == 0);
            let j = g.load(&mv.2);
            for z in 0..c.len() {
                g.run(&B_MIX2, [w2, h2, 1], &[out, &mv.0, &mv.3, &b.need, &mv.1, &j, &res], &[self.d.w as u32, h as u32, z as u32]);
            }
            g.flush();
        }
        let o = g.buf(pick.len() * h2 * 4);
        g.run(
            &B_SHARE,
            [1, h2, pick.len()],
            &[&res, &g.load(&pick.iter().map(|&i| [0, 0, i as u32, 0]).collect::<Vec<_>>()), &o],
            &[w2 as u32],
        );
        for v in g.read::<f32>(&o, pick.len() * h2).await {
            share += v as f64;
        }
        share /= (w2 * h2 * n) as f64;
        self.dump("need", &b.need, n * px).await;
        self.dump("borrow", &res, n * self.one() / 4).await;
        if share > 0.002 {
            *out = res;
            (Some(b), share)
        } else {
            (None, 0.)
        }
    }
    /// motion towards the neighbours of the given frames, the pairs, the jobs, and how much of each neighbour to use
    pub fn moves(&self, b: &Borrow, c: &[usize], new: bool) -> (Buf, Buf, Vec<[u32; 4]>, Buf) {
        let g = &self.g;
        let (q, j, w) = pairs_of(c, b.n);
        let np = q.len();
        let fl = g.buf(np * self.px() * 4);
        self.flow.put(g, &b.s, b.n, &q.iter().map(|p| (p[0], p[1])).collect::<Vec<_>>(), &fl, 0, new);
        let (q, w) = (g.load(&q), g.load(&w));
        let o = g.buf(np * self.px() * 4);
        g.run(&B_WEIGH, self.sm(np), &[&b.y, &b.aim, &fl, &q, &w, &o], &[]);
        (fl, q, j, o)
    }
    /// light of every frame in 180 x 32 areas, for the fit of slow bands
    pub async fn table(&self, x: &Buf, n: usize) -> Vec<[f32; 4]> {
        let o = self.g.buf(n * slow::R * CB * 16);
        self.g.run(&SMALL, [CB, slow::R, n], &[x, &o], &[self.d.w2 as u32, self.d.h2 as u32]);
        self.g.read(&o, n * slow::R * CB).await
    }
    /// table: see above, for these frames and as many before them as there are
    pub async fn first(&self, w: &mut Work<'_>, r: &mut Rhythm, table: &[[f32; 4]]) -> (Info, Option<(Buf, Lamp)>) {
        let g = &self.g;
        let n = r.n;
        let px = self.px();
        let mut e = self.deep(&r.l, n);
        let (roll, mut info) = self.rolling(r, &mut e).await;
        let mut done = false;
        g.mark("rolling");
        let Deep { kept, .. } = e;
        let mut kept = roll.is_none().then_some(kept);
        let (mut gain, mut lamp) = match roll {
            Some((a, b, l)) => (Some(a), Some((b, l))),
            None => (None, None),
        };
        if gain.is_some() && info.fa.abs() <= 0.05 && info.hot <= 0.02 {
            w.start();
            let m = table.len() / (slow::R * CB);
            if let Some(t) = slow::ours(
                slow::Small { n: m, d: table.iter().map(|v| [v[0], v[1], v[2]]).collect(), ok: table.iter().map(|v| v[3]).collect() },
                [0.25, if m > n { slow::LATER } else { 0.25 }],
            )
            .map(|t| slow::local(t, table, n))
            {
                let t = g.load(&t);
                self.apply(&w.o, &t, (CB, slow::R), -1., false, &all(n));
                w.r.first = Some((self.keep(&t, (CB, slow::R), n), (CB, slow::R), false));
                info.route = "v1";
                lamp = None;
                done = true;
            }
        }
        if !done {
            let plain = gain.is_none();
            if plain {
                let nm = Self::lags(n);
                let p = self.pairs(&r.l, kept.as_ref().unwrap(), &nm, false).await;
                kept = None;
                let b = slow::bands(p, n, self.d.w, self.d.h);
                g.mark("bands");
                if !b.is_empty() {
                    let o = g.buf(n * px * 16);
                    g.flush();
                    let (fw, fh) = (self.d.w, self.d.h);
                    for a in (0..n).step_by(8) {
                        for (i, v) in par(8.min(n - a), |i| slow::field(&b, a + i, fw, fh)).iter().enumerate() {
                            g.q.write_buffer(&o, ((a + i) * px * 16) as u64, bytemuck::cast_slice(v));
                        }
                        g.q.submit([]);
                    }
                    gain = Some(o);
                }
            }
            drop(kept);
            let base = gain.as_ref().map_or(r.l.clone(), |q| self.sum4(&MINUS, &r.l, q, n));
            r.l = base.clone();
            let sz = (self.d.w, self.d.h);
            let packed = gain.take().map(|q| self.keep(&q, sz, n));
            let b = self.local(&base, &self.flats(&base, None, n), n);
            drop(base);
            r.l = g.buf(16);
            g.mark("local");
            gain = packed.map(|q| self.open(&q, n));
            let use_it = !plain || {
                let o = g.buf(n * px * 4);
                g.run(&PICK_G, self.sm(n), &[&b, &o], &[]);
                let mut v = g.read::<f32>(&o, n * px).await;
                for q in &mut v {
                    *q = q.abs();
                }
                median(&mut v) > 0.004
            };
            if use_it {
                gain = Some(gain.map_or(b.clone(), |q| self.sum4(&PLUS, &q, &b, n)));
            }
            w.start();
            if let Some(q) = &gain {
                self.apply(&w.o, q, sz, -1., true, &all(n));
                w.r.first = Some((self.keep(q, sz, n), sz, true));
            }
        }
        self.dump("apply", &w.o, n * self.one() / 4).await;
        let (b, s) = self.borrow(&w.x, &mut w.o, n).await;
        w.r.borrow = b;
        info.borrowed = (s * 1e4).round() / 1e4;
        (info, lamp)
    }
    /// a brightness map as half floats
    fn keep(&self, a: &Buf, (w, h): (usize, usize), n: usize) -> Buf {
        let t = self.g.zeros(n * w * h * 2);
        self.add(&t, a, (w, h), 1., &all(n), 0);
        t
    }
    /// from the lamp's average light towards "lamp on", by each spot's own share of lamp light
    pub fn lift(&self, w: &mut Work, share: &Buf, l: &Lamp) {
        if l.mean < 1. {
            let o = self.g.buf(w.n * self.px() * 16);
            self.g.run(&LIFT, self.sm(w.n), &[share, &o], &[f((LEVEL * (1. - l.mean)) as f32)]);
            w.push(&o, 1., &all(w.n));
        }
    }
}
