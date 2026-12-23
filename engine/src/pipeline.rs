//! The whole method for one stretch of video: from small copies to small maps that say how to correct the full-size frames.
use crate::{
    first::Borrow,
    gpu::Buf,
    prep::*,
    rhythm::{Info, Rhythm},
};
fn sideways(up: &Rhythm, side: &Rhythm, before: bool) -> bool {
    let (a, b) = (up.agree, side.agree);
    let much = side.power > 1.5 * up.power;
    let sure = side.power >= 0.01 && b >= 0.8 && b > a + 0.1 || b >= 0.8 && side.power >= 0.03 && side.power > 3. * up.power;
    let strong = side.power >= 0.1 && much && b >= 0.7 && b > a + 0.3;
    // over many frames less agreement is proof enough, and a camera is seldom turned halfway through a video
    let long = side.n >= 45 && side.power >= 0.05 && much && (b >= 0.5 && b > a + 0.25 || before && b > a);
    sure || strong || long
}
/// how to correct n frames.  first: brightness map to take off, its size, and whether to spare blown-out spots; then strips borrowed from neighbours; then two more maps to add
/// skip: how many frames have been dropped from the start of the maps
#[derive(Default)]
pub struct Recipe {
    pub n: usize,
    pub skip: usize,
    pub side: bool,
    pub first: Option<(Buf, (usize, usize), bool)>,
    pub borrow: Option<Borrow>,
    pub small: Option<Buf>,
    pub fine: Option<Buf>,
}
impl Recipe {
    /// forget everything before frame k (borrowing needs the 8 frames before it too)
    pub fn drop_before(&mut self, e: &Eng, k: usize) {
        let k = if self.borrow.is_some() { k.saturating_sub(RAD) } else { k };
        let c = k.saturating_sub(self.skip);
        if c == 0 || k >= self.n {
            return;
        }
        let n = self.n - k;
        let cut = |b: &Buf, px: usize| e.g.piece(b, c * px * 8, n * px * 8);
        if let Some((b, (w, h), _)) = &mut self.first {
            *b = cut(b, *w * *h);
        }
        if let Some(b) = &mut self.small {
            *b = cut(b, e.px());
        }
        if let Some(b) = &mut self.fine {
            *b = cut(b, 4 * e.px());
        }
        self.skip = k;
    }
}
/// x: the small copies as filmed; o: as corrected so far
pub struct Work<'a> {
    pub e: &'a Eng,
    pub n: usize,
    pub x: Buf,
    pub o: Buf,
    pub r: Recipe,
}
impl Work<'_> {
    /// nothing corrected yet
    pub fn start(&mut self) {
        self.o = self.e.copy(&self.x, self.n * self.e.one() / 4);
    }
    /// apply a further brightness change (tracking size) and note it down
    pub fn push(&mut self, gain: &Buf, sign: f32, which: &[u32]) {
        if which.is_empty() {
            return;
        }
        let d = self.e.d;
        self.e.apply(&self.o, gain, (d.w, d.h), sign, false, which);
        let t = self.r.small.get_or_insert_with(|| self.e.g.zeros(self.n * d.w * d.h * 2));
        self.e.add(t, gain, (d.w, d.h), sign, which, 0);
    }
}
impl Eng {
    async fn upright(&self, x: Buf, mut r: Rhythm, table: &[[f32; 4]], protect: bool) -> (Option<Recipe>, Info) {
        let n = r.n;
        let mut w = Work { e: self, n, o: self.g.buf(16), x, r: Recipe { n, ..Default::default() } };
        let (mut i, lamp) = self.first(&mut w, &mut r, table).await;
        self.g.mark("first");
        let (agree, power) = (r.agree, r.power);
        if w.r.first.is_none() && w.r.borrow.is_none() {
            return (None, i);
        }
        let slow = (i.fa - i.fa.round_ties_even()).abs();
        if i.agree >= 0.8 && slow * (n as f64) < 0.5 && power < 0.01 {
            i.left_alone = true;
            return (None, i);
        } // very faint bands that hardly move: nothing to learn them from
        let lamp = lamp.map(|(s, l)| {
            self.lift(&mut w, &s, &l);
            l
        });
        let steady = i.agree >= 0.8 || i.route != "v2";
        i.fine = if steady { "steady" } else { "even" };
        // where the bands are well understood, moving things are corrected well already
        let protect = protect && i.agree < 0.8;
        i.judged = !(steady && slow <= 0.1);
        if i.judged {
            for _ in 0..2 {
                self.helpful(&mut w, false).await;
            }
        }
        self.g.mark("helpful");
        self.fine(&mut w, steady.then_some(i.fa), steady, lamp.as_ref());
        self.g.mark("fine");
        i.doubt = if steady { 0. } else { ((0.8 - agree) / 0.1).clamp(0., 1.) };
        if i.doubt > 0. {
            self.calm(&mut w, i.doubt).await;
            if !self.drifting(&w.x, &w.o, n).await {
                self.tripod(&mut w);
                i.tripod = true;
            }
        }
        if i.judged {
            self.helpful(&mut w, !protect).await;
        }
        if protect {
            self.within(&mut w).await;
        }
        (Some(w.r), i)
    }
}
/// protect: correct moving things no more than still things on the same line.  get: the small copies of the stretch.  Learns from the frames as they are and flipped, and corrects them the way that shows bands best
pub async fn study(
    e: &Eng,
    flipped: &Eng,
    n: usize,
    mut get: impl FnMut() -> Buf,
    tables: [&[[f32; 4]]; 2],
    before: bool,
    protect: bool,
) -> (Option<Recipe>, Info) {
    let up = e.rhythm(&get(), n).await;
    e.g.mark("rhythm");
    let side = flipped.rhythm(&e.flip(&get(), n), n).await;
    e.g.mark("rhythm 2");
    if std::env::var("DEFLICKERFY_DEBUG").is_ok() {
        for r in [&up, &side] {
            eprintln!("rhythm {} fa {:.4} k {:.2} power {:.4} agree {:.3}", r.n, r.fa, r.k, r.power, r.agree);
        }
    }
    if sideways(&up, &side, before) {
        drop(up);
        let (o, i) = flipped.upright(e.flip(&get(), n), side, tables[1], protect).await;
        (o.map(|r| Recipe { side: true, ..r }), Info { side: true, ..i })
    } else {
        drop(side);
        e.upright(get(), up, tables[0], protect).await
    }
}
