//! Two fits that work on small tables, on the processor: slow rolling bands (ours.py) and bands without one common lamp (v2.bands).
use crate::rhythm::{median, par, Pairs, CB, RB};
use std::f64::consts::TAU;

/// solve A x = b for q unknowns and 3 right-hand sides, in place
fn solve(a: &mut [f64], b: &mut [[f64; 3]], q: usize) {
    for i in 0..q {
        let p = (i..q).max_by(|&u, &v| a[u * q + i].abs().total_cmp(&a[v * q + i].abs())).unwrap();
        if p != i {
            for j in 0..q {
                a.swap(i * q + j, p * q + j);
            }
            b.swap(i, p);
        }
        for r in i + 1..q {
            let f = a[r * q + i] / a[i * q + i];
            if f != 0. {
                for j in i..q {
                    a[r * q + j] -= f * a[i * q + j];
                }
                for z in 0..3 {
                    b[r][z] -= f * b[i][z];
                }
            }
        }
    }
    for i in (0..q).rev() {
        for z in 0..3 {
            let mut v = b[i][z];
            for j in i + 1..q {
                v -= a[i * q + j] * b[j][z];
            }
            b[i][z] = v / a[i * q + i];
        }
    }
}
/// scipy's gaussian_filter over the first two axes, repeating the edge
fn spread(v: &[f64], (h, w, c): (usize, usize, usize), sg: (f64, f64)) -> Vec<f64> {
    let k = |s: f64| {
        let r = (4. * s + 0.5) as i64;
        let g: Vec<f64> = (-r..=r).map(|i| (-(i * i) as f64 / (2. * s * s)).exp()).collect();
        let t: f64 = g.iter().sum();
        (r, g.into_iter().map(|v| v / t).collect::<Vec<_>>())
    };
    let mut a = v.to_vec();
    for (ax, s) in [(0, sg.0), (1, sg.1)] {
        let (r, g) = k(s);
        let mut o = vec![0.; a.len()];
        for y in 0..h {
            for x in 0..w {
                for (i, e) in g.iter().enumerate() {
                    let d = i as i64 - r;
                    let (yy, xx) = if ax == 0 {
                        ((y as i64 + d).clamp(0, h as i64 - 1) as usize, x)
                    } else {
                        (y, (x as i64 + d).clamp(0, w as i64 - 1) as usize)
                    };
                    for j in 0..c {
                        o[(y * w + x) * c + j] += e * a[(yy * w + xx) * c + j];
                    }
                }
            }
        }
        a = o;
    }
    a
}
fn waves<const Q: usize>(t: f64) -> [f64; Q] {
    let mut o = [0.; Q];
    let (s, c) = (t * TAU).sin_cos();
    let (mut a, mut b) = (c, s);
    for i in 0..Q / 2 {
        o[2 * i] = a;
        o[2 * i + 1] = b;
        (a, b) = (a * c - b * s, a * s + b * c);
    }
    o
}

/// weighted fit of Q wave amplitudes per cell (rows of cells x CB); obs: for every row of the picture, a list of (column, place in the tables); d: change and weight; w: waves
fn fit<const Q: usize>(
    rows: &[Vec<(u32, u32)>],
    d: &[[f32; 4]],
    w: &[[f32; Q]],
    cell: usize,
    iters: usize,
    sg: (f64, f64),
    med: f64,
    only: f32,
    scale: f64,
    extra: f64,
) -> Vec<[[f64; 3]; Q]> {
    let rc = rows.len() / cell;
    let mut x = vec![[[0f64; 3]; Q]; rc * CB];
    let pred = |x: &[[[f64; 3]; Q]], r: usize, o: &(u32, u32)| {
        let c = &x[(r / cell) * CB + o.0 as usize];
        let mut v = 0.;
        for q in 0..Q {
            v += c[q][1] * w[o.1 as usize][q] as f64;
        }
        (d[o.1 as usize][1] as f64 - v).abs()
    };
    for it in 0..iters {
        // the scale is found separately for every gap between frames where the caller put them in separate lists of rows
        let mut all: Vec<f32> =
            par(rows.len(), |r| rows[r].iter().filter(|o| d[o.1 as usize][3] > only).map(|o| pred(&x, r, o) as f32).collect::<Vec<_>>())
                .concat();
        let s = (med * median(&mut all) as f64).max(0.004) * if it == 0 { 4. } else { 2. };
        let part = par(rc, |i| {
            let mut o = vec![0f64; CB * (Q * Q + 3 * Q)];
            for r in i * cell..(i + 1) * cell {
                for e in &rows[r] {
                    let v = pred(&x, r, e) / s;
                    let (g, y) = (&w[e.1 as usize], &d[e.1 as usize]);
                    let w = y[3] as f64 / (1. + v * v).powi(2);
                    let o = &mut o[e.0 as usize * (Q * Q + 3 * Q)..];
                    for a in 0..Q {
                        let u = w * g[a] as f64;
                        for b in a..Q {
                            o[a * Q + b] += u * g[b] as f64;
                        }
                        for z in 0..3 {
                            o[Q * Q + 3 * a + z] += u * y[z] as f64;
                        }
                    }
                }
            }
            o
        })
        .concat();
        let mut m = spread(&part, (rc, CB, Q * Q + 3 * Q), sg);
        for v in &mut m {
            *v *= scale;
        }
        let tr = m.chunks(Q * Q + 3 * Q).map(|c| (0..Q).map(|i| c[i * Q + i]).sum::<f64>()).sum::<f64>() / (rc * CB) as f64;
        let lean = (tr / Q as f64).max(1e-6);
        x = m
            .chunks(Q * Q + 3 * Q)
            .map(|c| {
                let mut a = c[..Q * Q].to_vec();
                for i in 0..Q {
                    for j in 0..i {
                        a[i * Q + j] = a[j * Q + i];
                    }
                    let h = (i / 2 + 1) as f64;
                    a[i * Q + i] += (h * h * 0.02 + extra) * lean;
                }
                let mut b = [[0f64; 3]; Q];
                for i in 0..Q {
                    for z in 0..3 {
                        b[i][z] = c[Q * Q + 3 * i + z];
                    }
                }
                solve(&mut a, &mut b, Q);
                b
            })
            .collect();
    }
    x
}

// ---------- slow, ordinary rolling bands ----------
pub const R: usize = 180;
const HARM: usize = 12;
const CELL: usize = 10;
pub struct Small {
    pub n: usize,
    pub d: Vec<[f32; 3]>,
    pub ok: Vec<f32>,
} // n x 180 x 32
fn yy(y: usize) -> f64 {
    (y as f64 + 0.5) / R as f64
}
fn changes(s: &Small, l: usize) -> Vec<f64> {
    if s.n <= l {
        return vec![];
    }
    par(s.n - l, |i| {
        (0..R)
            .map(|y| {
                let mut v: Vec<f32> = (0..CB)
                    .filter_map(|c| {
                        let (a, b) = ((i * R + y) * CB + c, ((i + l) * R + y) * CB + c);
                        (s.ok[a] > 0.5 && s.ok[b] > 0.5).then(|| s.d[b][1] - s.d[a][1])
                    })
                    .collect();
                median(&mut v) as f64
            })
            .collect::<Vec<_>>()
    })
    .concat()
}
fn gaps(fa: f64, n: usize) -> Vec<usize> {
    let m: Vec<f64> = (1..n * 2 / 3).map(|l| 2. * (std::f64::consts::PI * fa * l as f64).sin().abs()).collect();
    let top = m.iter().copied().fold(0., f64::max);
    let g: Vec<usize> = (0..m.len()).filter(|&i| m[i] >= 0.7 * top).map(|i| i + 1).collect();
    let mut o: Vec<usize> = g.iter().take(3).copied().chain([g[g.len() / 2]]).collect();
    o.sort();
    o.dedup();
    o
}
fn find(s: &Small) -> (f64, f64) {
    let n = s.n;
    let p: Vec<(usize, Vec<f64>)> =
        [1, 2, 3, 7, 19, 41].iter().map(|&l| (l, changes(s, l).iter().map(|v| v.clamp(-0.5, 0.5)).collect())).collect();
    let best = |fas: &[f64], ks: &[f64]| {
        let nk = ks.len();
        let rows: Vec<Vec<Vec<(f64, f64)>>> = p
            .iter()
            .map(|(_, v)| {
                par(v.len() / R, |i| {
                    ks.iter()
                        .map(|k| {
                            (0..R).fold((0., 0.), |a, y| {
                                let (s, c) = (-TAU * k * yy(y)).sin_cos();
                                let q = v[i * R + y];
                                (a.0 + q * c, a.1 + q * s)
                            })
                        })
                        .collect()
                })
            })
            .collect();
        let t = par(fas.len(), |f| {
            let mut o = vec![0f64; nk];
            for ((l, v), r) in p.iter().zip(&rows) {
                if 2. * (std::f64::consts::PI * fas[f] * *l as f64).sin().abs() <= 0.15 {
                    continue;
                }
                let mut z = vec![(0f64, 0f64); nk];
                for (i, q) in r.iter().enumerate() {
                    let (s, c) = (-TAU * fas[f] * (i + l) as f64).sin_cos();
                    for k in 0..nk {
                        z[k].0 += q[k].0 * c - q[k].1 * s;
                        z[k].1 += q[k].0 * s + q[k].1 * c;
                    }
                }
                for k in 0..nk {
                    o[k] += 2. * (z[k].0.powi(2) + z[k].1.powi(2)) / (v.len() as f64).powi(2);
                }
            }
            (0..nk).fold((f64::MIN, 0), |a, k| if o[k] > a.0 { (o[k], k) } else { a })
        });
        let (a, r) = t.iter().enumerate().fold((0, (f64::MIN, 0)), |a, b| if b.1 .0 > a.1 .0 { (b.0, *b.1) } else { a });
        (fas[a], ks[r.1])
    };
    let df = 0.25 / n as f64;
    let (mut fa, mut k) =
        best(&(0..4 * n).map(|i| -0.5 + i as f64 * df).collect::<Vec<_>>(), &(1..140).map(|i| i as f64 * 0.1).collect::<Vec<_>>());
    for w in [1., 0.3, 0.1] {
        let l = |i: usize| (i as f64 / 10. - 1.) * w;
        (fa, k) =
            best(&(0..21).map(|i| fa + l(i) * df).collect::<Vec<_>>(), &(0..21).map(|i| (k + l(i) * 0.1).max(0.02)).collect::<Vec<_>>());
    }
    (fa, k)
}
/// once a slow lamp is known, what remains needs less proof
pub const LATER: f64 = 0.08;
/// t: what `ours` found for all frames of the table.  For the last n of them alone: the same, touched up by a second fit to what is left in just these frames
pub fn local(t: Vec<[f32; 4]>, table: &[[f32; 4]], n: usize) -> Vec<[f32; 4]> {
    let a = t.len() - n * R * CB;
    let mut o = t[a..].to_vec();
    if a == 0 {
        return o;
    }
    let v = &table[a..];
    if let Some(e) = ours(
        Small {
            n,
            d: v.iter().zip(&o).map(|(v, g)| [v[0] - g[0], v[1] - g[1], v[2] - g[2]]).collect(),
            ok: v.iter().map(|v| v[3]).collect(),
        },
        [LATER; 2],
    ) {
        for (o, e) in o.iter_mut().zip(&e) {
            for z in 0..3 {
                o[z] += e[z];
            }
        }
    }
    o
}
/// log gain, n x 180 x 32, or None when the fit does not calm the picture
/// least: how much calmer the first and later rounds must make the picture
pub fn ours(mut s: Small, least: [f64; 2]) -> Option<Vec<[f32; 4]>> {
    let n = s.n;
    if n <= 42 {
        return None;
    }
    let mut total = vec![[0f32; 4]; n * R * CB];
    let mut used = false;
    for round in 0..2 {
        let (fa, k) = find(&s);
        let ls = gaps(fa, n);
        let b: Vec<[f64; HARM]> = (0..n * R).map(|i| waves(fa * (i / R) as f64 + k * yy(i % R))).collect();
        let x = fit_gaps(&s, &ls, &b);
        // spread the cells over the rows, then make the average light over a cycle 1
        let rc = R / CELL;
        let xr: Vec<[[f64; 3]; HARM]> = (0..R * CB)
            .map(|i| {
                let q = (((i / CB) as f64 - CELL as f64 / 2. + 0.5) / CELL as f64).clamp(0., (rc - 1) as f64);
                let (a, t) = (q as usize, q.fract());
                let c = (a + 1).min(rc - 1);
                let (u, v) = (&x[a * CB + i % CB], &x[c * CB + i % CB]);
                std::array::from_fn(|h| std::array::from_fn(|z| u[h][z] * (1. - t) + v[h][z] * t))
            })
            .collect();
        let cyc: Vec<[f64; HARM]> = (0..48).map(|p| waves(p as f64 / 48.)).collect();
        let dot = |w: &[f64; HARM], c: &[[f64; 3]; HARM], z: usize| (0..HARM).map(|h| w[h] * c[h][z]).sum::<f64>();
        let mean: Vec<[f64; 3]> =
            xr.iter().map(|c| std::array::from_fn(|z| (cyc.iter().map(|w| dot(w, c, z).exp()).sum::<f64>() / 48.).ln())).collect();
        let g: Vec<[f32; 3]> = par(n, |f| {
            (0..R * CB).map(|i| std::array::from_fn(|z| (dot(&b[f * R + i / CB], &xr[i], z) - mean[i][z]) as f32)).collect::<Vec<_>>()
        })
        .concat();
        let calm = |s: &Small| {
            ls.iter()
                .map(|&l| {
                    let c = changes(s, l);
                    c.iter().map(|v| v.abs()).sum::<f64>() / c.len() as f64
                })
                .sum::<f64>()
                / ls.len() as f64
        };
        let new = Small { n, d: s.d.iter().zip(&g).map(|(a, b)| std::array::from_fn(|z| a[z] - b[z])).collect(), ok: s.ok.clone() };
        let m = g.iter().flatten().map(|&v| v as f64).sum::<f64>() / (3 * g.len()) as f64;
        let sd = (g.iter().flatten().map(|&v| (v as f64 - m).powi(2)).sum::<f64>() / (3 * g.len()) as f64).sqrt();
        if 1. - calm(&new) / calm(&s) < least[round] || sd < 0.004 {
            break;
        }
        used = true;
        for (t, g) in total.iter_mut().zip(&g) {
            for z in 0..3 {
                t[z] += g[z];
            }
        }
        s = new;
    }
    used.then_some(total)
}
fn fit_gaps(s: &Small, ls: &[usize], b: &[[f64; HARM]]) -> Vec<[[f64; 3]; HARM]> {
    const Q: usize = HARM;
    const M: usize = Q * Q + 3 * Q;
    let n = s.n;
    let rc = R / CELL;
    let mut x = vec![[[0f64; 3]; Q]; rc * CB];
    let scale = 1. / (ls.len() * n * CELL) as f64;
    for it in 0..6 {
        let mut sum = vec![0f64; rc * CB * M];
        for &l in ls {
            let r: Vec<Vec<f32>> = par(n - l, |i| {
                (0..R * CB)
                    .map(|j| {
                        let (y, c) = (j / CB, j % CB);
                        let (a, e) = (&b[i * R + y], &b[(i + l) * R + y]);
                        let q = &x[(y / CELL) * CB + c];
                        let mut v = (s.d[(i + l) * R * CB + j][1] - s.d[i * R * CB + j][1]) as f64;
                        for h in 0..Q {
                            v -= (e[h] - a[h]) * q[h][1];
                        }
                        v.abs() as f32
                    })
                    .collect()
            });
            let mut m: Vec<f32> = r
                .iter()
                .enumerate()
                .flat_map(|(i, r)| {
                    r.iter().enumerate().filter(move |(j, _)| s.ok[(i + l) * R * CB + j] * s.ok[i * R * CB + j] > 0.5).map(|v| *v.1)
                })
                .collect();
            let sc = (if m.is_empty() { 1. } else { 1.5 * median(&mut m) as f64 }).max(0.004) * if it == 0 { 4. } else { 2. };
            for (o, p) in sum.chunks_mut(CB * M).zip(par(rc, |cell| {
                let mut o = vec![0f64; CB * M];
                for i in 0..n - l {
                    for y in cell * CELL..(cell + 1) * CELL {
                        let w: [f64; Q] = std::array::from_fn(|h| b[(i + l) * R + y][h] - b[i * R + y][h]);
                        for c in 0..CB {
                            let j = y * CB + c;
                            let (u, v) = (i * R * CB + j, (i + l) * R * CB + j);
                            let ok = (s.ok[u] * s.ok[v]) as f64;
                            if ok == 0. {
                                continue;
                            }
                            let t = r[i][j] as f64 / sc;
                            let k = ok / (1. + t * t).powi(2);
                            let o = &mut o[c * M..(c + 1) * M];
                            for a in 0..Q {
                                let e = k * w[a];
                                for d in a..Q {
                                    o[a * Q + d] += e * w[d];
                                }
                                for z in 0..3 {
                                    o[Q * Q + 3 * a + z] += e * (s.d[v][z] - s.d[u][z]) as f64;
                                }
                            }
                        }
                    }
                }
                o
            })) {
                for (a, b) in o.iter_mut().zip(p) {
                    *a += b;
                }
            }
        }
        x = settle::<Q>(&sum, rc, (1.5, 2.5), scale, 0.);
    }
    x
}
/// share the sums with neighbouring cells, then solve each cell
fn settle<const Q: usize>(sum: &[f64], rc: usize, sg: (f64, f64), scale: f64, extra: f64) -> Vec<[[f64; 3]; Q]> {
    let k = Q * Q + 3 * Q;
    let mut m = spread(sum, (rc, CB, k), sg);
    for v in &mut m {
        *v *= scale;
    }
    let tr = m.chunks(k).map(|c| (0..Q).map(|i| c[i * Q + i]).sum::<f64>()).sum::<f64>() / (rc * CB) as f64;
    let lean = (tr / Q as f64).max(1e-6);
    m.chunks(k)
        .map(|c| {
            let mut a = c[..Q * Q].to_vec();
            for i in 0..Q {
                for j in 0..i {
                    a[i * Q + j] = a[j * Q + i];
                }
                let h = (i / 2 + 1) as f64;
                a[i * Q + i] += (h * h * 0.02 + extra) * lean;
            }
            let mut b: [[f64; 3]; Q] = std::array::from_fn(|i| std::array::from_fn(|z| c[Q * Q + 3 * i + z]));
            solve(&mut a, &mut b, Q);
            b
        })
        .collect()
}

// ---------- bands that repeat but do not follow one lamp ----------
const HB: usize = 10;
fn table(p: &Pairs, fa: f64, k: f64) -> Vec<[f32; HB]> {
    par(p.nm.len(), |i| {
        (0..RB * CB)
            .map(|j| {
                let y = ((j / CB) as f64 + 0.5) / RB as f64;
                let (a, b) = (
                    waves::<HB>(fa * p.nm[i].1 as f64 + k * (y + p.dy[i * RB * CB + j] as f64)),
                    waves::<HB>(fa * p.nm[i].0 as f64 + k * y),
                );
                std::array::from_fn(|h| (a[h] - b[h]) as f32)
            })
            .collect::<Vec<_>>()
    })
    .concat()
}
fn learn(p: &Pairs, x: &[[f32; HB]], pick: &[usize]) -> Vec<[[f64; 3]; HB]> {
    let bl = RB * CB;
    let rows: Vec<Vec<(u32, u32)>> = par(RB, |y| {
        pick.iter()
            .flat_map(|&i| {
                (0..CB).filter_map(move |c| {
                    let j = i * bl + y * CB + c;
                    (p.d[j][3] > 0.).then_some((c as u32, j as u32))
                })
            })
            .collect()
    });
    fit(&rows, &p.d, x, 10, 5, (1.2, 2.5), 1., 0., 1., 1e-6)
}
fn predicts(p: &Pairs, x: &[[f32; HB]], c: &[[[f64; 3]; HB]], pick: &[usize]) -> f64 {
    let bl = RB * CB;
    let v = par(pick.len(), |q| {
        let mut s = (0., 0.);
        for j in 0..bl {
            let i = pick[q] * bl + j;
            let d = p.d[i];
            let e = &c[(j / CB / 10) * CB + j % CB];
            let mut r = d[1] as f64;
            let w = d[3] as f64;
            s.0 += r.abs().min(0.5) * w;
            for h in 0..HB {
                r -= x[i][h] as f64 * e[h][1];
            }
            s.1 += r.abs().min(0.5) * w;
        }
        s
    });
    let (a, b) = v.iter().fold((0., 0.), |a, b| (a.0 + b.0, a.1 + b.1));
    1. - b / a
}
/// one learnt pattern: its waves at every point of the picture, their average, speed and spacing
pub struct Field {
    xf: Vec<([[f64; 3]; HB], [f64; 3])>,
    fa: f64,
    k: f64,
}
/// the band field of one frame (w x h): all patterns together
pub fn field(f: &[Field], i: usize, w: usize, h: usize) -> Vec<[f32; 4]> {
    let mut o = vec![[0f32; 4]; w * h];
    for Field { xf, fa, k } in f {
        for y in 0..h {
            let v = waves::<HB>(fa * i as f64 + k * (y as f64 + 0.5) / h as f64);
            for x in 0..w {
                let (f, m) = &xf[y * w + x];
                for z in 0..3 {
                    o[y * w + x][z] += ((0..HB).map(|q| v[q] * f[q][z]).sum::<f64>() - m[z]) as f32;
                }
            }
        }
    }
    o
}
/// patterns of bands that repeat, or none when it does not predict unseen frames better than a wrong pattern
pub fn bands(mut p: Pairs, n: usize, w: usize, h: usize) -> Vec<Field> {
    let mut total = vec![];
    let half: [Vec<usize>; 2] = [0, 1].map(|s| (0..p.nm.len()).filter(|&i| (p.nm[i].0 / 6 % 2) as usize == s).collect());
    if half.iter().any(|h| h.is_empty()) {
        return total;
    }
    for _ in 0..2 {
        let (fa, k) = crate::rhythm::search(&p, n);
        let test = |a: f64, b: f64| {
            let x = table(&p, a, b);
            [(0, 1), (1, 0)].iter().map(|&(u, v)| predicts(&p, &x, &learn(&p, &x, &half[u]), &half[v])).sum::<f64>() / 2.
        };
        let real = test(fa, k);
        let wrong = [(0.13, 1.), (-0.21, 1.3), (0.07, 0.75)].iter().map(|q| test(fa + q.0, k * q.1)).fold(f64::MIN, f64::max);
        if real.is_nan() || real < 0.05 || real < wrong + 0.05 {
            break;
        }
        let x = table(&p, fa, k);
        let c = learn(&p, &x, &(0..p.nm.len()).collect::<Vec<_>>());
        let at = |v: usize, n: usize, m: usize| {
            let q = ((v as f64 + 0.5) * m as f64 / n as f64 - 0.5).clamp(0., (m - 1) as f64);
            (q as usize, (q as usize + 1).min(m - 1), q.fract())
        };
        let cyc: Vec<[f64; HB]> = (0..32).map(|p| waves(p as f64 / 32.)).collect();
        let xf: Vec<([[f64; 3]; HB], [f64; 3])> = par(h, |y| {
            (0..w)
                .map(|x| {
                    let (a, b, t) = at(y, h, RB / 10);
                    let (d, e, s) = at(x, w, CB);
                    let f: [[f64; 3]; HB] = std::array::from_fn(|q| {
                        std::array::from_fn(|z| {
                            (c[a * CB + d][q][z] * (1. - s) + c[a * CB + e][q][z] * s) * (1. - t)
                                + (c[b * CB + d][q][z] * (1. - s) + c[b * CB + e][q][z] * s) * t
                        })
                    });
                    let m = std::array::from_fn(|z| {
                        (cyc.iter().map(|w| (0..HB).map(|q| w[q] * f[q][z]).sum::<f64>().exp()).sum::<f64>() / 32.).ln()
                    });
                    (f, m)
                })
                .collect::<Vec<_>>()
        })
        .concat();
        total.push(Field { xf, fa, k });
        for (i, d) in p.d.iter_mut().enumerate() {
            let j = i % (RB * CB);
            let e = &c[(j / CB / 10) * CB + j % CB];
            for z in 0..3 {
                d[z] -= (0..HB).map(|q| x[i][q] as f64 * e[q][z]).sum::<f64>() as f32;
            }
        }
    }
    total
}
