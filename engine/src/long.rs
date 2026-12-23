//! Videos of any length: frames go in one at a time as small copies, are worked on in overlapping stretches that never cross a scene cut, and come out one at a time at full size.
use crate::{
    first::B_MIX,
    gpu::{f, half, Buf, K},
    pipeline::{study, Recipe},
    prep::*,
    rhythm::Info,
};
use std::collections::{HashMap, VecDeque};

/// frames worked on together, how many of them are shared with the next stretch, and how many shared ones are left out before and after the crossfade
pub const LEN: usize = 90;
pub const OVER: usize = 18;
const EDGE: usize = 4;
const LEAST: usize = 4;
/// slow bands are learnt from this many frames, where the scene is long enough
const PAST: usize = 480;
const AREAS: usize = crate::slow::R * crate::rhythm::CB;
const FINE: f32 = 3000.;
/// the last stretch of a scene has at least this many frames, where the scene does
const REACH: usize = 45;
/// a cut: a frame matches the one before badly even after motion search, and much worse than the frames around it do; or hopelessly
const CUT: (f32, f32, f32) = (13., 5., 33.);
const AROUND: usize = 6;

const MISS: K = K("cut_miss", "S:r2 F:ru Q:rv O:w4", "sw", "let q = Q[z]; let M = p.sw * p.h; var t = vec4f(0.0); for (var u = 0u; u < p.sw; u++) { let c = y * p.sw + u; let a = S[q.x * M + c]; let at = vec2f(f32(u), f32(y)) + fl(F[q.z * M + c]); let k = tap(at, p.sw, p.h); let o = q.y * M; let b = $S(o, k); let w = min(a.y, b.y) * insd(at, p.sw, p.h); let e = abs(a.x - b.x); t += vec4f(e, 1.0, f32(e > 25.0), 0.0) * w; } O[z * p.h + y] = t;");
/// the correction at full size.  one: the first map still has to be taken off (when nothing is borrowed, both steps are done at once, without rounding in between)
const RENDER: K = K("render", "R:ru A:ru S:ru F:ru O:wu", "aw ah keep one sw sh fw fh at slot last", concat!(half!("A"), half!("S"), half!("F"), "---let v = R[select(0u, p.slot * N, p.one == 0u) + i]; var l = lin3(v);
  if (p.one == 1u) { let u = upt(x, y, p.w, p.h, p.aw, p.ah); var g = -At(p.at * p.aw * p.ah * u32(p.aw > 1u), u); if (p.keep == 1u) { let k = clamp((255.0 - max3(raw3(v))) / 12.0, 0.0, 1.0); g = select(g, g * k, g < vec3f(0.0)); } l = min(l * exp(g), vec3f(1.0)); }
  if (p.last == 1u) { let s = upt(x, y, p.w, p.h, p.sw, p.sh); let e = upt(x, y, p.w, p.h, p.fw, p.fh); l *= exp(St(p.at * p.sw * p.sh * u32(p.sw > 1u), s) + Ft(p.at * p.fw * p.fh * u32(p.fw > 1u), e)); }
  O[select(0u, p.slot * N, p.last == 0u) + i] = put3(l);"));
const FADE: K = K("fade", "A:ru B:ru O:wu", "t:f", "O[i] = put3(mix(lin3(A[i]), lin3(B[i]), p.t));");

/// start: the first frame this stretch is used for (it may have learnt from earlier ones)
struct Part {
    from: usize,
    start: usize,
    to: usize,
    fresh: bool,
    recipe: Option<Recipe>,
    ring: Option<(Buf, HashMap<usize, usize>)>,
}
pub struct Long {
    pub e: Eng,
    side: Eng,
    held: VecDeque<Buf>,
    base: usize,
    tables: [VecDeque<[i16; 4]>; 2],
    tfrom: usize,
    seen: usize,
    tried: usize,
    known: usize,
    cuts: Vec<usize>,
    start: usize,
    scene: usize,
    fresh: bool,
    ended: bool,
    parts: VecDeque<Part>,
    made: usize,
    none: Buf,
    pub info: Vec<(usize, usize, Info)>,
    pub miss: Vec<[f32; 2]>,
    pub only_cuts: bool,
    /// correct things that move on their own no more than still things on the same line: less smearing, but shade may stay on them
    pub protect: bool,
}

impl Long {
    pub async fn new(w: usize, h: usize) -> Result<Self, String> {
        let e = Eng::new(w, h).await?;
        let none = e.g.zeros(4);
        let side = e.flipped();
        Ok(Self {
            e,
            side,
            held: Default::default(),
            base: 0,
            tables: Default::default(),
            tfrom: 0,
            seen: 0,
            tried: 0,
            known: 1,
            cuts: vec![],
            start: 0,
            scene: 0,
            fresh: true,
            ended: false,
            parts: Default::default(),
            made: 0,
            none,
            info: vec![],
            miss: vec![],
            only_cuts: false,
            protect: false,
        })
    }
    /// the next frame, one u32 a pixel
    pub async fn look(&mut self, raw: &[u32]) {
        let e = &self.e;
        let g = &e.g;
        let r = g.load(raw);
        let x = e.take(&r);
        g.flush();
        self.held.push_back(x);
        self.seen += 1;
        if self.seen - self.tried >= 8 {
            self.scan().await;
        }
    }
    /// no more frames will come
    pub async fn end(&mut self) {
        self.ended = true;
        self.scan().await;
    }
    /// frames that can be made now: 0..ready()
    pub fn ready(&self) -> usize {
        if self.fresh {
            self.start
        } else {
            self.start + EDGE
        }
    }
    pub fn cuts(&self) -> &[usize] {
        &self.cuts
    }
    /// look for scene cuts among the new frames
    async fn scan(&mut self) {
        let from = self.tried.saturating_sub(1).max(self.base);
        let n = self.seen - from;
        if n >= 2 {
            let e = &self.e;
            let s = e.flats(&e.shrink(&join(e, &self.held, self.base, from, self.seen), n), None, n);
            let q: Vec<_> = (1..n as u32).map(|i| (i, i - 1)).collect();
            let fl = e.flows(&s, n, &q);
            let o = e.g.buf(q.len() * e.d.h * 16);
            e.g.run(
                &MISS,
                [1, e.d.h, q.len()],
                &[&s, &fl.buf, &e.g.load(&q.iter().enumerate().map(|(i, p)| [p.0, p.1, i as u32, 0]).collect::<Vec<_>>()), &o],
                &[e.d.w as u32],
            );
            let v = e.g.read::<[f32; 4]>(&o, q.len() * e.d.h).await;
            for c in v.chunks(e.d.h) {
                let t = c.iter().fold([0f32; 3], |a, b| [a[0] + b[0], a[1] + b[1], a[2] + b[2]]);
                let m = t[0] / t[1].max(1e-3);
                self.miss.push([m, t[2] / t[1].max(1e-3)]);
            }
        }
        if self.seen > self.tried && !self.only_cuts {
            let n = self.seen - self.tried;
            let x = join(&self.e, &self.held, self.base, self.tried, self.seen);
            let a = self.e.table(&x, n).await;
            let b = self.side.table(&self.e.flip(&x, n), n).await;
            for (t, v) in self.tables.iter_mut().zip([a, b]) {
                t.extend(v.iter().map(|v| v.map(|v| (v * FINE).round() as i16)));
            }
        }
        self.tried = self.seen;
        let end = if self.ended { self.seen } else { self.seen.saturating_sub(AROUND) };
        // miss[j - 1] belongs to frame j.  A flash gives two bad matches in a row, a cut only one, so the last two frames are never taken for a new scene
        while self.known < end {
            let i = self.known;
            let m = |j: usize| self.miss[j - 1][0];
            let worst = (i.saturating_sub(AROUND).max(1)..(i + AROUND + 1).min(self.seen)).filter(|&j| j != i).map(m).fold(0., f32::max);
            if (m(i) > CUT.0 && m(i) > worst + CUT.1 || m(i) > CUT.2) && !(self.ended && i + 2 >= self.seen) {
                self.cuts.push(i);
            }
            self.known += 1;
        }
    }
    /// work out the next stretch, if enough frames are there: true when it did.  Make the frames that are ready before asking again, which saves memory
    pub async fn step(&mut self) -> bool {
        if self.only_cuts {
            self.start = self.tried.saturating_sub(1);
            while self.base < self.start {
                self.held.pop_front();
                self.base += 1;
            }
            return false;
        }
        let s = self.start;
        if s >= self.seen && self.ended {
            return false;
        }
        let cut = self.cuts.iter().copied().find(|&c| c > s).or(self.ended.then_some(self.seen));
        // the next stretch: up to the cut when that is near, reaching back far enough to be full length; frames given up already are not needed for that
        let (from, to, next, fresh) = match cut {
            Some(c) if c - s <= LEN => (s.min((c.saturating_sub(LEN)).max(self.scene)).max(self.base), c, c, true),
            _ if self.known >= s + LEN => (s, s + LEN, s + LEN - OVER, false),
            _ => return false,
        };
        let made = self.made;
        if let Some(p) = self.parts.back_mut() {
            if made > p.from && made < p.to {
                if let Some(r) = &mut p.recipe {
                    r.drop_before(&self.e, made - p.from);
                }
            }
        }
        while self.parts.front().is_some_and(|p| p.to <= made) {
            self.parts.pop_front();
        }
        let n = to - from;
        self.e.g.mark("frames");
        let (recipe, info) = if n < LEAST {
            (None, Info::default())
        } else {
            let old = if fresh { to } else { from.max((next + OVER + 1).saturating_sub(REACH)) };
            let (e, held, base) = (&self.e, &mut self.held, &mut self.base);
            let mut asked = 0;
            let want = to.saturating_sub(PAST).max(self.scene).max(self.tfrom);
            let cut = |t: &VecDeque<[i16; 4]>| -> Vec<[f32; 4]> {
                t.range((want - self.tfrom) * AREAS..(to - self.tfrom) * AREAS).map(|v| v.map(|v| v as f32 / FINE)).collect()
            };
            let (a, b) = (cut(&self.tables[0]), cut(&self.tables[1])); // asked for three times, after which the frames that no later stretch needs can go
            study(
                e,
                &self.side,
                n,
                || {
                    let x = join(e, held, *base, from, to);
                    asked += 1;
                    if asked == 3 {
                        while *base < old {
                            held.pop_front();
                            *base += 1;
                        }
                    }
                    x
                },
                [&a, &b],
                self.info.iter().rev().find(|i| i.1 - i.0 >= 45).is_some_and(|i| i.2.side),
                self.protect,
            )
            .await
        };
        self.info.push((from, to, info));
        self.parts.push_back(Part { from, to, start: s, fresh: self.fresh, recipe, ring: None });
        if fresh {
            self.scene = to;
        }
        while self.base < if fresh { to } else { from } && !self.held.is_empty() {
            self.held.pop_front();
            self.base += 1;
        }
        let keep = (next + LEN).saturating_sub(PAST).min(next);
        let keep = if fresh { to } else { keep };
        while self.tfrom < keep {
            for t in &mut self.tables {
                t.drain(..AREAS);
            }
            self.tfrom += 1;
        }
        self.e.g.mark("last");
        (self.start, self.fresh) = (next, fresh);
        self.e.g.trim();
        true
    }
    /// frame i at full size; frames must be asked for in order.  get: the original frame with a given number (at most 8 before or after i)
    pub async fn make(&mut self, i: usize, mut get: impl FnMut(usize) -> Vec<u32>) -> Vec<u32> {
        while self.parts.front().is_some_and(|p| p.to <= i) {
            self.parts.pop_front();
        }
        self.made = i + 1;
        let e = &self.e;
        let g = &e.g;
        let raw = get(i);
        if self.parts.iter().filter(|p| p.start <= i).all(|p| p.recipe.is_none()) {
            return raw;
        }
        // weight of the later of two stretches that share this frame
        let late = self
            .parts
            .get(1)
            .filter(|p| p.start <= i && !p.fresh)
            .map_or(0., |p| ((i as f32 - (p.start + EDGE) as f32 + 1.) / (OVER - 2 * EDGE + 1) as f32).clamp(0., 1.));
        let r = g.load(&raw);
        let mut o: Option<Buf> = None;
        for (k, w) in [(0, 1. - late), (1, late)] {
            if w <= 0. {
                continue;
            }
            let Some(p) = self.parts.get_mut(k) else { continue };
            let v = render(e, &self.side, p, i, &r, &self.none, &mut get);
            o = Some(match o {
                None => v,
                Some(a) => {
                    let t = g.buf(raw.len() * 4);
                    g.run(&FADE, [e.d.fw, e.d.fh, 1], &[&a, &v, &t], &[f(late)]);
                    t
                }
            });
        }
        g.read::<u32>(&o.unwrap(), raw.len()).await
    }
}
fn join(e: &Eng, held: &VecDeque<Buf>, base: usize, from: usize, to: usize) -> Buf {
    let o = e.g.buf((to - from) * e.one());
    let b: Vec<_> = (from..to).map(|i| &held[i - base]).collect();
    e.g.gather(&b, &o, e.one());
    o
}
fn render(e: &Eng, flipped: &Eng, p: &mut Part, i: usize, raw: &Buf, none: &Buf, get: &mut impl FnMut(usize) -> Vec<u32>) -> Buf {
    let Some(r) = &p.recipe else { return raw.clone() };
    let turned = |b: &Buf| if r.side { e.flip_full(b) } else { b.clone() };
    let e = if r.side { flipped } else { e };
    let g = &e.g;
    let d = e.d;
    let px = d.fw * d.fh;
    let full = [d.fw, d.fh, 1];
    let a = i - p.from;
    let src = turned(raw);
    let (m1, z1, keep) = r.first.as_ref().map_or((none, (1, 1), false), |q| (&q.0, q.1, q.2));
    let (m2, z2) = r.small.as_ref().map_or((none, (1, 1)), |q| (q, (d.w, d.h)));
    let (m3, z3) = r.fine.as_ref().map_or((none, (1, 1)), |q| (q, (d.w2, d.h2)));
    let go = |from: &Buf, to: &Buf, n: usize, one: bool, slot: usize, last: bool| {
        g.run(
            &RENDER,
            full,
            &[from, m1, m2, m3, to],
            &[
                z1.0 as u32,
                z1.1 as u32,
                keep as u32,
                one as u32,
                z2.0 as u32,
                z2.1 as u32,
                z3.0 as u32,
                z3.1 as u32,
                (n - r.skip) as u32,
                slot as u32,
                last as u32,
            ],
        )
    };
    let out = g.buf(px * 4);
    match r.borrow.as_ref().filter(|b| b.pick.contains(&a)) {
        None => go(&src, &out, a, true, 0, true),
        Some(b) => {
            let (ring, at) = p.ring.get_or_insert_with(|| (g.buf(SPAN * px * 4), HashMap::new()));
            let (lo, hi) = (a.saturating_sub(RAD), r.n.min(a + RAD + 1));
            for m in lo..hi {
                let s = m % SPAN;
                if at.get(&s) != Some(&m) {
                    let q = if m == a { src.clone() } else { turned(&g.load(&get(p.from + m))) };
                    go(&q, ring, m, true, s, false);
                    at.insert(s, m);
                }
            }
            let (mv, q, j, w) = e.moves(b, &[a], true);
            drop(q);
            let slots: Vec<u32> = (lo..hi).filter(|&m| m != a).map(|m| (m % SPAN) as u32).collect();
            let mix = g.buf(px * 4);
            g.run(
                &B_MIX,
                full,
                &[ring, &mv, &w, &b.need, &g.load(&slots), &mix],
                &[d.w as u32, d.h as u32, j[0][0], j[0][1], (a % SPAN) as u32, a as u32],
            );
            go(&mix, &out, a, false, 0, true);
        }
    }
    if r.side {
        flipped.flip_full(&out)
    } else {
        out
    }
}
