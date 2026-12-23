//! The fine correction (the same spot averaged over neighbouring frames), and the steps that keep corrections honest.
use crate::{
    first::{LEVEL, TOP},
    flow::Flows,
    gpu::{f, half, Buf, K},
    pipeline::Work,
    prep::*,
    rhythm::{median, par, Lamp},
};
use std::f64::consts::TAU;

// ---------- what moves on its own ----------
const CAM: K = K("m_cam", "S:r2 F:ru Q:rv H:wa", "", "let q = Q[z]; if (S[q.x * N + i].y > 0.5) { let v = vec2u(clamp((fl(F[q.z * N + i]) + 128.0) * 32.0, vec2f(0.0), vec2f(8191.0))); atomicAdd(&H[z * 16384u + v.x], 1u); atomicAdd(&H[z * 16384u + 8192u + v.y], 1u); }");
const CAM_MED: K = K("m_med", "H:ru O:w1", "", "let o = (z * 1u + y) * 16384u + x * 8192u; var t = 0u; for (var b = 0u; b < 8192u; b++) { t += H[o + b]; } var c = 0u; var r = 0.0; if (t > 300u) { for (var b = 0u; b < 8192u; b++) { let e = H[o + b]; if (2u * (c + e) >= t) { r = (f32(b) + (0.5 * f32(t) - f32(c)) / f32(max(e, 1u))) / 32.0 - 128.0; break; } c += e; } } O[y * 2u + x] = r;");
/// how badly the pictures match with the tracked motion (x) and with the camera's motion (y)
const MIS: K = K("m_mis", "S:r2 F:ru Q:rv C:r2 O:w2", "", "let q = Q[z]; let here = vec2f(f32(x), f32(y)); let a = S[q.x * N + i]; let o = q.y * N; let t = tap(here + fl(F[q.z * N + i]), p.w, p.h); let u = tap(here + C[z], p.w, p.h); let v = $S(o, t); let w = $S(o, u); O[z * N + i] = vec2f(abs(v.x - a.x) * min(a.y, v.y), abs(w.x - a.x) * min(a.y, w.y));");
const CAM_FIX: K =
    K("m_fix", "A:r1 O:w2", "", "let v = vec2f(A[2u * x], A[2u * x + 1u]); O[x] = select(v, vec2f(0.0), max(abs(v.x), abs(v.y)) < 0.3);");
const MOVE: K = K("m_move", "F:ru Q:rv J:rv C:r2 B:r2 O:w1", "", "let q = J[z]; var m = 0.0; for (var s = q.x; s < q.x + q.y; s++) { let v = length(fl(F[Q[s].z * N + i]) - C[s]); let d = B[s * N + i].x; let d0 = B[s * N + i].y; m = max(m, max(ramp(v * f32(d0 > d * 1.15 + 2.0), 0.5, 1.0), max(ramp(v, 1.5, 3.0), ramp(min(d0, d), 20.0, 40.0) * clamp(v * 2.0, 0.0, 1.0)))); } O[q.z * N + i] = m;");
const MOVE_END: K = K("m_end", "A:r1 O:w1", "", "O[z * N + i] = clamp(A[z * N + i] * 2.5, 0.0, 1.0);");
// ---------- does the correction help? ----------
const SUB: K = K("sub", "A:r4 B:r4 O:w4", "", "let j = z * N + i; O[j] = vec4f(A[j].xyz - B[j].xyz, 0.0);");
const H_LINE0: K = K("h_line0", "G:r4 M:r1 O:w4", "", "let j = z * N + i; let w = 1.0 - M[j]; O[j] = vec4f(G[j].xyz * w, w);");
const H_LINE: K = K("h_line", "B:r4 G:r4 O:w4", "", "let j = z * N + i; let b = B[j]; let c = clamp(b.w / 0.1, 0.0, 1.0); O[j] = vec4f(c * b.xyz / (b.w + 1e-3) + (1.0 - c) * G[j].xyz, 0.0);");
const H_DIFF: K = K("h_diff", "L:r4 G:r4 C:r4 S:r2 F:ru Q:rv O:w4 E:w1", "", "let q = Q[z]; let t = tap(vec2f(f32(x), f32(y)) + fl(F[q.z * N + i]), p.w, p.h); let o = q.y * N; let n = q.x * N + i; let j = 3u * z * N + i; let a = $L(o, t); let b = $G(o, t); let c = $C(o, t); let s = $S(o, t);
  O[j] = vec4f(a.xyz - L[n].xyz, 0.0); O[j + N] = vec4f(b.xyz - G[n].xyz, 0.0); O[j + 2u * N] = vec4f(c.xyz - C[n].xyz, 0.0); E[z * N + i] = abs(s.x - S[n].x);");
const H_SUM: K = K("h_sum", "T:r4 E:r1 F:ru Q:rv J:rv G:r4 O:w4", "", "let q = J[z]; var u = vec4f(0.0); var v = vec4f(0.0); let g = G[q.z * N + i].xyz; for (var s = q.x; s < q.x + q.y; s++) { let j = 3u * s * N + i; let a = T[j].xyz; let b = T[j + N].xyz; let c = T[j + 2u * N].xyz; let m = E[s * N + i] / 30.0;
    let w = insd(vec2f(f32(x), f32(y)) + fl(F[Q[s].z * N + i]), p.w, p.h) * exp(-m * m) * bitcast<f32>(Q[s].w) * min(1.0, 0.25 / (max3(abs(a + 0.5 * b)) + 1e-3)); u += w * vec4f(dot(b, b), dot(c, c), dot(b, c), dot(a, b)); v += w * vec4f(dot(a, c), 1.0, 0.0, 0.0); }
  O[2u * z * N + i] = u; O[(2u * z + 1u) * N + i] = v + vec4f(0.0, 0.0, dot(g, g), 0.0);");
const H_PICK: K = K("h_pick", "A:r4 O:w4", "", "let a = A[2u * z * N + i]; let b = A[(2u * z + 1u) * N + i]; let keep = 0.001 + 0.03 * b.y * b.z; var low = 1e30; var best = vec2f(0.0);
  for (var j = 0; j < 6; j++) { for (var k = 0; k < 6 - j; k++) { let u = f32(j) / 5.0; let v = f32(k) / 5.0; let e = u * u * a.x + v * v * a.y + 2.0 * u * v * a.z + 2.0 * u * a.w + 2.0 * v * b.x + keep * ((1.0 - u) * (1.0 - u) + v * v); if (e < low) { low = e; best = vec2f(u, v); } } } O[z * N + i] = vec4f(best, 0.0, 0.0);");
const H_MIX: K = K("h_mix", "A:r4 G:r4 C:r4 O:w4 D:w1", "at", "let j = (z + p.at) * N + i; let a = A[z * N + i]; let d = a.x * G[j].xyz + a.y * C[j].xyz - G[j].xyz; O[j] = vec4f(d, 0.0); D[j] = max3(abs(d));");
const CALM: K =
    K("calm", "G:r4 M:r1 O:w4 D:w1", "s:f", "let j = z * N + i; let m = M[j] * p.s; O[j] = vec4f(-m * G[j].xyz, 0.0); D[j] = m;");
pub const PICK_G: K = K("pick_g", "A:r4 O:w1", "", "O[z * N + i] = A[z * N + i].y;");
const SAMPLE: K = K("sample", "A:r1 O:w1", "sw sh step", "O[z * N + i] = A[(z * p.sh + y * p.step) * p.sw + x * p.step];");

// ---------- fine step ----------
const OPEN: K = K("f_open", "X:ru O:w4", "at", concat!(half!("X"), "---O[z * N + i] = vec4f(Xh((z + p.at) * N + i), 0.0);"));
const LOG: K = K("f_log", "A:r4 O:wu", "at", "let v = log(A[z * N + i].xyz + 8e-3); let j = 2u * ((z + p.at) * N + i); O[j] = pack2x16float(v.xy); O[j + 1u] = pack2x16float(vec2f(v.z, 0.0));");
const LOGMEAN: K = K("f_logm", "X:ru O:w1", "at", concat!(half!("X"), "---O[z * N + i] = log(avg3(Xh((z + p.at) * N + i)) + 4e-3);"));
const SUB1: K = K("sub1", "A:r1 B:r1 O:w1", "", "let j = z * N + i; O[j] = A[j] - B[j];");
const SQ: K = K("sq", "A:r1 O:w1", "", "let v = A[z * N + i]; O[z * N + i] = v * v;");
const ZIP: K = K("zip", "A:r1 B:r1 O:wu", "at", "let j = z * N + i; O[j + p.at * N] = pack2x16float(vec2f(A[j], B[j]));");
// what is about to be blurred widely is first averaged over 2 x 2 points
const T_MUL: K = K("t_mul", "T:ru Q:rv O:w1", "", "var s = 0.0; for (var k = 0u; k < 4u; k++) { let j = (2u * y + k / 2u) * 2u * p.w + 2u * x + k % 2u; s += unpack2x16float(T[Q[z].x * N * 4u + j]).x * unpack2x16float(T[Q[z].y * N * 4u + j]).x; } O[z * N + i] = s / 4.0;");
const HALF2: K = K("half2", "A:r2 O:w2", "", "var s = vec2f(0.0); for (var k = 0u; k < 4u; k++) { s += A[z * N * 4u + (2u * y + k / 2u) * 2u * p.w + 2u * x + k % 2u]; } O[z * N + i] = s / 4.0;");
const T_SEEN: K = K("t_seen", "T:ru Q:rv C:r1 O:w2", "lo:f", "fn avgy(j: u32, w: u32) -> f32 { return 0.25 * (unpack2x16float(T[j]).y + unpack2x16float(T[j + 1u]).y + unpack2x16float(T[j + w]).y + unpack2x16float(T[j + w + 1u]).y); }
---let a = avgy(Q[z].x * N * 4u + 2u * y * 2u * p.w + 2u * x, 2u * p.w); let b = avgy(Q[z].y * N * 4u + 2u * y * 2u * p.w + 2u * x, 2u * p.w); let c = C[z * N + i] / sqrt(a * b + 1e-12); let m = max(a, b); let e = m / (m + 3e-4); O[z * N + i] = vec2f(e, e * clamp((c - p.lo) / 0.3, 0.0, 1.0));");
const T_SAME: K =
    K("t_same", "A:r2 O:w1", "at", "let a = A[z * N + i]; O[(z + p.at) * N + i] = a.y / (a.x + 1e-3) * clamp(a.x / 0.1, 0.0, 1.0);");
const EASE: K = K("f_ease", "H:r1 O:w1", "at n", "var v: array<f32, 16>; for (var s = 0u; s < p.n; s++) { let a = H[(p.at + s) * N + i]; var k = s; while (k > 0u && v[k - 1u] > a) { v[k] = v[k - 1u]; k--; } v[k] = a; } let c = 0.6 * f32(p.n - 1u); let l = u32(c); O[i] = 0.3 * clamp((mix(v[l], v[min(l + 1u, p.n - 1u)], fract(c)) - 0.5) / 0.3, 0.0, 1.0);");
/// where each spot was in the other frame (xy), how far to believe it (z), and whether that is inside the picture (w)
const WHERE: K = K("f_where", "S:r2 F:ru Q:rv C:r2 B:r2 O:w4", "", "let q = Q[z]; let here = vec2f(f32(x), f32(y)); let m = fl(F[q.z * N + i]); let t = tap(here + m, p.w, p.h); let o = q.y * N; let c0 = min(S[q.x * N + i].y, ($S(o, t)).y); var bk = vec2f(0.0); if (q.w != 0xffffffffu) { let e = q.w * N; bk = m + ~F(e, t); }
  let d = B[z * N + i].x; let d0 = B[z * N + i].y; let still = d0 <= d * 1.15 + 2.0; let v = select(m, C[z], still); let r = select(d, d0, still) / 40.0; let ins = insd(here + v, p.w, p.h); O[z * N + i] = vec4f(v, select(1.0 - c0 * (1.0 - exp(-dot(bk, bk) / 0.5)), 1.0, still) * ins * exp(-r * r), ins);");
const LOOKUP: K = K("f_look", "W:r4 G:ru T:ru Q:rv K:w4 O:w2", "sw sh", concat!(half!("G"), "---let q = Q[z]; let u = upt(x, y, p.w, p.h, p.sw, p.sh); let o = z * p.sw * p.sh; let w = $W(o, u); let t = tap(vec2f(f32(x), f32(y)) + w.xy * (f32(p.w) / f32(p.sw)), p.w, p.h); let b = q.y * N; K[z * N + i] = vec4f(Gt(b, t) - Gh(q.x * N + i), w.z); let h = dot(vec4f(unpack2x16float(T[b + t.i.x]).x, unpack2x16float(T[b + t.i.y]).x, unpack2x16float(T[b + t.i.z]).x, unpack2x16float(T[b + t.i.w]).x), t.w); O[z * N + i] = vec2f(h * h, unpack2x16float(T[q.x * N + i]).x * h);"));
const ROWMED: K = K("f_med", "K:r4 O:w4", "sw", "let st = max(p.sw / 160u, 1u); let n = min(p.sw / st, 160u); var o = vec4f(0.0); let r = (z * p.h + y) * p.sw; var v: array<f32, 160>; var gaps = array<u32, 5>(57u, 23u, 10u, 4u, 1u);
  for (var c = 0; c < 3; c++) { for (var k = 0u; k < n; k++) { v[k] = K[r + k * st][c]; } for (var e = 0; e < 5; e++) { let d = gaps[e]; for (var k = d; k < n; k++) { let a = v[k]; var j = k; while (j >= d && v[j - d] > a) { v[j] = v[j - d]; j -= d; } v[j] = a; } } o[c] = 0.5 * (v[n / 2u] + v[(n - 1u) / 2u]); } O[z * p.h + y] = o;");
const TEX: K = K("f_tex", "A:r2 T:ru Q:rv E:r1 O:w2 V:w1", "", "fn avgy(j: u32, w: u32) -> f32 { return 0.25 * (unpack2x16float(T[j]).y + unpack2x16float(T[j + 1u]).y + unpack2x16float(T[j + w]).y + unpack2x16float(T[j + w + 1u]).y); }
---let j = z * N + i; let a = avgy(Q[z].x * N * 4u + 2u * y * 2u * p.w + 2u * x, 2u * p.w); let b = A[j].x; let c = A[j].y / sqrt(a * b + 1e-12); let m = max(a, b); let e = m / (m + 3e-4); let l = min(a, b); O[j] = vec2f(e, e * clamp((c - 0.4 + E[i]) / 0.3, 0.0, 1.0)); V[j] = l / (l + 3e-4) * clamp((0.35 - c) / 0.3, 0.0, 1.0);");
const TRUST: K = K("f_trust", "K:r4 M:r4 A:r2 V:r1 W:r4 Q:rv T:r1 O:w1", "sw sh fa:f k:f lamp", "fn look(ph: f32) -> f32 { let q = fract(ph) * 24.0; let i = u32(q) % 24u; return mix(T[i], T[(i + 1u) % 24u], fract(q)); }
---let q = Q[z]; let j = z * N + i; let raw = avg3(K[j].xyz); let u = upt(x, y, p.w, p.h, p.sw, p.sh); let o = z * p.sw * p.sh; let w = $W(o, u); var veto = 5.0 * $V(o, u);
  if (p.lamp == 1u) { let b = p.k / f32(p.h); let d = look(p.fa * f32(q.y) + b * (f32(y) + w.y * (f32(p.w) / f32(p.sw)) + 0.5)) - look(p.fa * f32(q.x) + b * (f32(y) + 0.5)); veto *= 1.0 - clamp(d * sign(raw) / 0.15, 0.0, 1.0) * clamp(abs(raw) / 0.3, 0.0, 1.0); }
  let e = $A(o, u); let s = e.y / (e.x + 1e-3) * clamp(e.x / 0.1, 0.0, 1.0) * exp(-veto * veto); let k = K[j].xyz - M[z * p.h + y].xyz; let l = avg3(k); let t = max3(abs(k - l)); O[j] = max(K[j].w * exp(-pow(abs(l) / 0.6, 4.0) - pow(t / 0.25, 4.0)), s * w.w);");
/// average light of every spot: fit of  room + lamp rhythm  to the moments it was really seen, leaning towards the earlier answer; w = trust
const FIT: K = K("f_fit", "X:ru A:ru W:r4 C:r1 Q:rv B:r1 O:w4 P2:w4", "sw sh me n nk", concat!(half!("X"), half!("A"), "fn up(v: vec3f, e: f32) -> vec3f { return pow(max(v, vec3f(1e-5)), vec3f(e)); }
---let nk = p.nk; let was = Ah(p.me * N + i); let mine = Xh(p.me * N + i); let pw = select(1.0, 0.6, nk > 0u); var S: array<array<f32, 5>, 5>; var b: array<vec3f, 5>; var tr = 0.0; let len = f32(p.n + 1u); var avg = mine / len; let base = up(was, 0.6);
  for (var s = 0u; s <= p.n; s++) { var v = mine; var c = 1.0; if (s < p.n) { c = C[s * N + i]; let u = upt(x, y, p.w, p.h, p.sw, p.sh); let o = s * p.sw * p.sh; let m = $W(o, u); v = Xt(Q[s].y * N, tap(vec2f(f32(x), f32(y)) + m.xy * (f32(p.w) / f32(p.sw)), p.w, p.h)); tr += c; avg += (c * v + (1.0 - c) * was) / len; }
    if (nk > 0u && c > 0.0) { let e = up(v, 0.6) * c; for (var a = 0u; a < nk; a++) { let r = B[s * 5u + a]; b[a] += e * r; for (var d = 0u; d <= a; d++) { S[a][d] += c * r * B[s * 5u + d]; } } } }
  tr /= max(f32(p.n), 1.0); var top = vec3f(0.0);
  if (nk == 0u) { O[i] = vec4f(avg, tr); } else { b[0] += 0.5 * base; for (var a = 0u; a < nk; a++) { S[a][a] += select(0.1, 0.5, a == 0u); }
    for (var a = 0u; a < nk; a++) { for (var d = 0u; d <= a; d++) { var v = S[a][d]; for (var k = 0u; k < d; k++) { v -= S[a][k] * S[d][k]; } if (a == d) { S[a][a] = sqrt(max(v, 1e-9)); } else { S[a][d] = v / S[d][d]; } } }
    for (var a = 0u; a < nk; a++) { var v = b[a]; for (var k = 0u; k < a; k++) { v -= S[a][k] * b[k]; } b[a] = v / S[a][a]; }
    for (var q = nk; q > 0u; q--) { let a = q - 1u; var v = b[a]; for (var k = a + 1u; k < nk; k++) { v -= S[k][a] * b[k]; } b[a] = v / S[a][a]; }
    if (nk > 1u) { top = vec3f(-1e9); for (var h = 0u; h < 12u; h++) { var v = vec3f(0.0); for (var a = 1u; a < nk; a++) { v += B[(p.n + 1u + h) * 5u + a] * b[a]; } top = max(top, v); } } O[i] = vec4f(b[0], tr); } P2[i] = vec4f(top, 0.0);"));
const FGAIN: K = K("f_gain", "A:r4 T:r4 X:ru O:w4", "me nk lift:f", concat!(half!("X"), "---let a = A[i]; var v = a.xyz; if (p.nk > 0u) { v = pow(max(v + p.lift * T[i].xyz, vec3f(1e-9)), vec3f(1.0 / 0.6)); } O[i] = vec4f((log(Xh(p.me * N + i) + 3e-3) - log(max(v, vec3f(0.0)) + 3e-3)) * clamp((a.w - 0.15) / 0.3, 0.0, 1.0), 0.0);"));
// ---------- still spots of clips without a rhythm ----------
const P_MIX: K = K("p_mix", "X:ru A:ru C:r1 Q:rv O:w4", "me n", concat!(half!("X"), half!("A"), "---if (z == p.n) { O[z * N + i] = vec4f(Xh(p.me * N + i), 0.0); return; } let u = upt(x, y, p.w, p.h, p.w / 2u, p.h / 2u); let o = z * N / 4u; let s = $C(o, u); O[z * N + i] = vec4f(s * Xh(Q[z].y * N + i) + (1.0 - s) * Ah(p.me * N + i), s);"));
const P_TOP: K = K("p_top", "V:r4 B:r4 O:w4 T:w4", "n", "var a = vec4f(0.0); var v: array<vec3f, 3>; for (var k = 0; k < 3; k++) { v[k] = vec3f(-1e9); } let m = max((p.n + 1u) / 5u, 1u); for (var s = 0u; s <= p.n; s++) { a += V[s * N + i]; var b = B[s * N + i].xyz; for (var k = 0u; k < min(m, 3u); k++) { let h = max(v[k], b); b = min(v[k], b); v[k] = h; } } var t = vec3f(0.0); for (var k = 0u; k < min(m, 3u); k++) { t += v[k] / f32(min(m, 3u)); }
  O[i] = vec4f(a.xyz / f32(p.n + 1u), a.w / f32(p.n)); T[i] = vec4f(t, 0.0);");
const P_GAIN: K = K("p_gain", "A:r4 T:r4 B:r4 X:ru O:w4", "me", concat!(half!("X"), "---let a = A[i]; let v = a.xyz + 0.15 * max(T[i].xyz - B[i].xyz, vec3f(0.0)); O[i] = vec4f((log(v + 3e-3) - log(Xh(p.me * N + i) + 3e-3)) * clamp((a.w - 0.3) / 0.3, 0.0, 1.0), 0.0);"));
/// motion from every frame to its neighbours and back, kept only around the frame being worked on
struct Ring {
    buf: Buf,
    at: std::collections::HashMap<(u32, u32), u32>,
    by: Vec<Vec<(u32, u32)>>,
    each: usize,
    next: usize,
}
const GROUP: usize = 8;
const GROUPS: usize = 4;
impl Ring {
    fn new(g: &crate::gpu::Gpu, pairs: &[(u32, u32)], px: usize) -> Self {
        let n = pairs.last().map_or(0, |p| p.0 as usize + 1);
        let mut by = vec![vec![]; n.div_ceil(GROUP)];
        for &p in pairs {
            by[p.0 as usize / GROUP].push(p);
        }
        let each = by.iter().map(|b| b.len()).max().unwrap_or(0);
        Self { buf: g.buf(each * GROUPS.min(by.len()) * px * 4), at: Default::default(), by, each, next: 0 }
    }
    /// make sure frame a and everything it is compared with are there
    fn reach(&mut self, e: &Eng, s: &Buf, n: usize, a: usize) {
        let to = (near(a, n).end - 1) / GROUP;
        while self.next <= to {
            let base = self.next % GROUPS * self.each;
            if self.next >= GROUPS {
                for p in &self.by[self.next - GROUPS] {
                    self.at.remove(p);
                }
            }
            e.flow.put(&e.g, s, n, &self.by[self.next], &self.buf, base, self.next == 0);
            for (i, &p) in self.by[self.next].iter().enumerate() {
                self.at.insert(p, (base + i) as u32);
            }
            self.next += 1;
        }
    }
}
/// is a lamp this fast averaged out over `len` frames?
fn far(h: f64, fa: f64, len: usize) -> bool {
    let v = h * fa;
    (v - v.round_ties_even()).abs() > 0.8 / len as f64
}

/// still things are looked for this many lines up and down, and a moving thing may differ from them by this much (logarithm of light)
const STILL: usize = 2;
const ROOM: f32 = 0.05;

impl Eng {
    /// for each pair: how well the tracked motion and the camera's motion match; also the camera's motion
    fn matches(&self, s: &Buf, fl: &Buf, q: &Buf, np: usize) -> (Buf, Buf) {
        let g = &self.g;
        let z = self.sm(np);
        let h = g.zeros(np * 16384);
        g.run(&CAM, z, &[s, fl, q, &h], &[]);
        let m = g.buf(np * 8);
        g.run(&CAM_MED, [2, np, 1], &[&h, &m], &[]);
        let c = g.buf(np * 8);
        g.run(&CAM_FIX, [np, 1, 1], &[&m, &c], &[]);
        let b = g.buf(np * self.px() * 8);
        g.run(&MIS, z, &[s, fl, q, &c, &b], &[]);
        (g.blur2(&b, z, 2.5), c)
    }
    /// 0..1: moves on its own (not with the camera), or could not be tracked
    fn moving(&self, s: &Buf, n: usize, fl: &Flows) -> Buf {
        let g = &self.g;
        let o = g.buf(n * self.px() * 4);
        for a in (0..n).step_by(16) {
            let (mut q, mut j) = (vec![], vec![]);
            for b in a..n.min(a + 16) {
                let at = q.len();
                for m in [b as i64 - 1, b as i64 + 1] {
                    if m >= 0 && m < n as i64 {
                        q.push([b as u32, m as u32, fl.at[&(b as u32, m as u32)], 0]);
                    }
                }
                j.push([at as u32, (q.len() - at) as u32, b as u32, 0]);
            }
            if q.is_empty() {
                continue;
            }
            let np = q.len();
            let q = g.load(&q);
            let (b, c) = self.matches(s, &fl.buf, &q, np);
            g.run(&MOVE, self.sm(j.len()), &[&fl.buf, &q, &g.load(&j), &c, &b, &o], &[]);
            g.flush();
        }
        let b = g.blur1(&o, self.sm(n), 4.);
        let o = g.buf(n * self.px() * 4);
        g.run(&MOVE_END, self.sm(n), &[&b, &o], &[]);
        o
    }
    fn steps(n: usize, lags: &[i64]) -> Vec<(u32, u32)> {
        (0..n as i64)
            .flat_map(|a| {
                lags.iter().flat_map(move |k| [a - k, a + k]).filter(move |&m| m >= 0 && m < n as i64).map(move |m| (a as u32, m as u32))
            })
            .collect()
    }
    /// largest value in each frame
    async fn tops(&self, b: &Buf, n: usize) -> Vec<f32> {
        let h = self.d.h;
        let t = self.g.buf(n * h * 4);
        self.g.run(&TOP, [1, h, n], &[b, &t], &[self.d.w as u32]);
        self.g.read::<f32>(&t, n * h).await.chunks(h).map(|c| c.iter().copied().fold(0., f32::max)).collect()
    }

    /// for every area, the mix of its own correction, that of still things on the same line, and none, that keeps the picture steadiest
    pub async fn helpful(&self, k: &mut Work<'_>, last: bool) {
        let g = &self.g;
        let n = k.n;
        let l = &self.shrink(&k.x, n);
        if last {
            k.x = g.buf(16);
        }
        let (px, all) = (self.px(), self.sm(n));
        let lo = self.shrink(&k.o, n);
        let own = g.buf(n * px * 16);
        g.run(&SUB, all, &[&lo, l, &own], &[]);
        let s = self.flats(&lo, None, n);
        drop(lo);
        let pairs = Self::steps(n, &[1, 2, 3]);
        let fl = self.flows(&s, n, &pairs);
        let m = self.moving(&s, n, &fl);
        let t = g.buf(n * px * 16);
        g.run(&H_LINE0, all, &[&own, &m, &t], &[]);
        let b = g.blur_xy(&t, all, 40., 1.5, false);
        drop((t, m));
        let line = g.buf(n * px * 16);
        g.run(&H_LINE, all, &[&b, &own, &line], &[]);
        drop(b);
        let (d, top) = (g.buf(n * px * 16), g.buf(n * px * 4));
        for a in (0..n).step_by(4) {
            let e = n.min(a + 4);
            let (mut q, mut j) = (vec![], vec![]);
            for b in a..e {
                let at = q.len();
                for p in pairs.iter().filter(|p| p.0 as usize == b) {
                    q.push([p.0, p.1, fl.at[p], f(1. / (p.0.abs_diff(p.1) as f32).sqrt())]);
                }
                j.push([at as u32, (q.len() - at) as u32, b as u32, 0]);
            }
            let (np, nj) = (q.len(), j.len());
            let (q, j) = (g.load(&q), g.load(&j));
            let (t, miss) = (g.buf(np * px * 48), g.buf(np * px * 4));
            g.run(&H_DIFF, self.sm(np), &[l, &own, &line, &s, &fl.buf, &q, &t, &miss], &[]);
            let (t, miss) = (g.blur(&t, self.sm(3 * np), 1.), g.blur1(&miss, self.sm(np), 1.5));
            let u = g.buf(nj * px * 32);
            g.run(&H_SUM, self.sm(nj), &[&t, &miss, &fl.buf, &q, &j, &own, &u], &[]);
            let u = g.blur(&u, self.sm(2 * nj), 4.);
            let v = g.buf(nj * px * 16);
            g.run(&H_PICK, self.sm(nj), &[&u, &v], &[]);
            let v = g.blur(&v, self.sm(nj), 2.);
            g.run(&H_MIX, self.sm(nj), &[&v, &own, &line, &d, &top], &[a as u32]);
            g.flush();
        }
        let w: Vec<u32> = self.tops(&top, n).await.iter().enumerate().filter(|v| *v.1 >= 0.01).map(|v| v.0 as u32).collect();
        k.push(&d, 1., &w);
    }
    /// a thing that moves on its own is corrected no more, and no less, than still things on the same line
    pub async fn within(&self, k: &mut Work<'_>) {
        let g = &self.g;
        let n = k.n;
        let (w, h, px, all) = (self.d.w, self.d.h, self.px(), self.sm(n));
        let l = self.shrink(&k.x, n);
        let lo = self.shrink(&k.o, n);
        let own = g.buf(n * px * 16);
        g.run(&SUB, all, &[&lo, &l, &own], &[]);
        let s = self.flats(&lo, None, n);
        drop(lo);
        let fl = self.flows(&s, n, &Self::steps(n, &[1]));
        let m = self.moving(&s, n, &fl);
        let (own, l, m) = (g.read::<[f32; 4]>(&own, n * px).await, g.read::<[f32; 4]>(&l, n * px).await, g.read::<f32>(&m, n * px).await);
        let dark = 0.01f32.ln();
        let changes = par(n, |f| {
            let (own, l, m) = (&own[f * px..][..px], &l[f * px..][..px], &m[f * px..][..px]);
            if m.iter().all(|&v| v < 0.05) {
                return None;
            }
            let wide = |v: &[f32], x: usize, y: usize| {
                let mut t = 0f32;
                for b in y.saturating_sub(2)..(y + 3).min(h) {
                    for a in x.saturating_sub(2)..(x + 3).min(w) {
                        t = t.max(v[b * w + a]);
                    }
                }
                t
            };
            let light = |i: usize| (l[i][0] + l[i][1] + l[i][2]) / 3.;
            let still: Vec<bool> = (0..px).map(|i| light(i) > dark && wide(m, i % w, i / w) < 0.1).collect();
            // the range of corrections of still things around every line, where enough of them can be seen
            let mut seen: Vec<(usize, [[f32; 2]; 3])> = vec![];
            for y in 0..h {
                let (a, b) = (y.saturating_sub(STILL) * w, (y + STILL + 1).min(h) * w);
                let at: Vec<usize> = (a..b).filter(|&i| still[i]).collect();
                if at.len() * 100 > 8 * w * (2 * STILL + 1) {
                    seen.push((
                        y,
                        [0, 1, 2].map(|c| {
                            let mut v: Vec<f32> = at.iter().map(|&i| own[i][c]).collect();
                            [0.03, 0.97].map(|q| {
                                let i = (q * (v.len() - 1) as f64).round() as usize;
                                *v.select_nth_unstable_by(i, f32::total_cmp).1
                            })
                        }),
                    ));
                }
            }
            if seen.is_empty() {
                return None;
            }
            let line = |y: usize| {
                let i = seen.partition_point(|s| s.0 < y);
                let (a, b) = (&seen[i.saturating_sub(1)], &seen[i.min(seen.len() - 1)]);
                let t = if b.0 > a.0 { (y.clamp(a.0, b.0) - a.0) as f32 / (b.0 - a.0) as f32 } else { 0. };
                [0, 1, 2].map(|c| [0, 1].map(|e| a.1[c][e] * (1. - t) + b.1[c][e] * t))
            };
            let lines: Vec<_> = (0..h).map(line).collect();
            let soft: Vec<_> = (0..h)
                .map(|y| {
                    let near = |d: i64| &lines[(y as i64 + d).clamp(0, h as i64 - 1) as usize];
                    [0, 1, 2].map(|c| [0, 1].map(|e| 0.25 * near(-1)[c][e] + 0.5 * near(0)[c][e] + 0.25 * near(1)[c][e]))
                })
                .collect();
            let d: Vec<[f32; 4]> = (0..px)
                .map(|i| {
                    let t = if light(i) > dark { (2. * m[i]).clamp(0., 1.) } else { 0. };
                    let c = |c: usize| (own[i][c].clamp(soft[i / w][c][0] - ROOM, soft[i / w][c][1] + ROOM) - own[i][c]) * t;
                    [c(0), c(1), c(2), 0.]
                })
                .collect();
            d.iter().any(|v| v[..3].iter().any(|v| v.abs() >= 0.02)).then_some(d)
        });
        let which: Vec<u32> = (0..n).filter(|&i| changes[i].is_some()).map(|i| i as u32).collect();
        if which.is_empty() {
            return;
        }
        let d: Vec<[f32; 4]> = changes.into_iter().flat_map(|c| c.unwrap_or_else(|| vec![[0.; 4]; px])).collect();
        k.push(&g.blur(&g.load(&d), all, 0.8), 1., &which);
    }
    /// take the correction back where things move on their own
    pub async fn calm(&self, k: &mut Work<'_>, strength: f64) {
        let g = &self.g;
        let n = k.n;
        let l = &self.shrink(&k.x, n);
        let (px, all) = (self.px(), self.sm(n));
        let lo = self.shrink(&k.o, n);
        let own = g.buf(n * px * 16);
        g.run(&SUB, all, &[&lo, l, &own], &[]);
        let s = self.flats(&lo, None, n);
        let fl = self.flows(&s, n, &Self::steps(n, &[1]));
        let m = self.moving(&s, n, &fl);
        let (d, top) = (g.buf(n * px * 16), g.buf(n * px * 4));
        g.run(&CALM, all, &[&own, &m, &d, &top], &[f(strength as f32)]);
        let w: Vec<u32> = self.tops(&top, n).await.iter().enumerate().filter(|v| *v.1 >= 0.02).map(|v| v.0 as u32).collect();
        k.push(&d, 1., &w);
    }
    /// does the correction, averaged over the fine step's window, change through the clip?  Then a slow band is present
    pub async fn drifting(&self, x: &Buf, out: &Buf, n: usize) -> bool {
        if n <= SPAN {
            return false;
        }
        let g = &self.g;
        let all = self.sm(n);
        let (lo, l) = (self.shrink(out, n), self.shrink(x, n));
        let t = g.buf(n * self.px() * 16);
        g.run(&SUB, all, &[&lo, &l, &t], &[]);
        drop((lo, l));
        let a = g.buf(n * self.px() * 4);
        g.run(&PICK_G, all, &[&t, &a], &[]);
        let a = g.blur1(&a, all, 4.);
        let (w, h) = (self.d.w.div_ceil(6), self.d.h.div_ceil(6));
        let o = g.buf(n * w * h * 4);
        g.run(&SAMPLE, [w, h, n], &[&a, &o], &[self.d.w as u32, self.d.h as u32, 6]);
        let v = g.read::<f32>(&o, n * w * h).await;
        let mut sd: Vec<f32> = (0..w * h)
            .map(|i| {
                let mut s: f64 = (0..SPAN).map(|k| v[k * w * h + i] as f64).sum();
                let mut m = vec![s];
                for k in SPAN..n {
                    s += v[k * w * h + i] as f64 - v[(k - SPAN) * w * h + i] as f64;
                    m.push(s);
                }
                let a = m.iter().sum::<f64>() / m.len() as f64;
                ((m.iter().map(|v| (v - a).powi(2)).sum::<f64>() / m.len() as f64).sqrt() / SPAN as f64) as f32
            })
            .collect();
        median(&mut sd) > 0.01
    }
    /// fine texture of every frame, and how much of it there is
    fn texture(&self, x: &Buf, n: usize) -> Buf {
        let g = &self.g;
        let one = self.d.w2 * self.d.h2;
        let o = g.buf(n * one * 4);
        for a in (0..n).step_by(8) {
            let s = [self.d.w2, self.d.h2, 8.min(n - a)];
            let z = g.buf(s[2] * one * 4);
            g.run(&LOGMEAN, s, &[x, &z], &[a as u32]);
            let b = g.blur1(&z, s, 2.);
            let d = g.buf(s[2] * one * 4);
            g.run(&SUB1, s, &[&z, &b, &d], &[]);
            let d = g.blur1(&d, s, 0.7);
            let e = g.buf(s[2] * one * 4);
            g.run(&SQ, s, &[&d, &e], &[]);
            let e = g.blur1(&e, s, 4.);
            g.run(&ZIP, s, &[&d, &e, &o], &[a as u32]);
            g.flush();
        }
        o
    }
    /// 0..1: the same fine texture in the same place in both frames
    fn same(&self, tex: &Buf, q: &Buf, np: usize, out: &Buf, at: usize) {
        let g = &self.g;
        let s = self.sm(np);
        let one = self.px();
        let c = g.buf(np * one * 4);
        g.run(&T_MUL, s, &[tex, q, &c], &[]);
        let c = g.blur1(&c, s, 2.);
        let e = g.buf(np * one * 8);
        g.run(&T_SEEN, s, &[tex, q, &c, &e], &[f(0.4)]);
        let e = g.blur2(&e, s, 3.);
        g.run(&T_SAME, s, &[&e, out], &[at as u32]);
    }
    /// fa: the lamp's speed, None when there is no steady rhythm; raw: average the untreated light
    pub fn fine(&self, wk: &mut Work, fa: Option<f64>, raw: bool, lamp: Option<&Lamp>) {
        let g = &self.g;
        let (d, n) = (self.d, wk.n);
        let (xr, q) = (&wk.x, &wk.o);
        let one = d.w2 * d.h2;
        let px = self.px();
        let len = near(0, n).len();
        if n < 2 || fa.is_some_and(|v| !far(1., v, len)) {
            return;
        }
        let s = self.flats(&self.shrink(q, n), None, n);
        let x = if raw { xr } else { q };
        let logs = g.buf(n * one * 8);
        for a in (0..n).step_by(4) {
            let z = [d.w2, d.h2, 4.min(n - a)];
            let t = g.buf(z[2] * one * 16);
            g.run(&OPEN, z, &[q, &t], &[a as u32]);
            let t = g.blur(&t, z, 1.5);
            g.run(&LOG, z, &[&t, &logs], &[a as u32]);
            g.flush();
        }
        let tex = self.texture(xr, n);
        let held = g.buf((n - 1) * px * 4);
        for a in (0..n - 1).step_by(8) {
            let c = 8.min(n - 1 - a);
            self.same(&tex, &g.load(&(a..a + c).map(|i| [i as u32, i as u32 + 1, 0, 0]).collect::<Vec<_>>()), c, &held, a);
            g.flush();
        }
        let pairs: Vec<(u32, u32)> = (0..n).flat_map(|a| near(a, n).filter(move |&m| m != a).map(move |m| (a as u32, m as u32))).collect();
        let mut fl = Ring::new(g, &pairs, px);
        let waves: Vec<f64> = fa.map_or(vec![], |v| [1., 2.].into_iter().filter(|&h| far(h, v, len)).collect());
        let nk = if fa.is_some() { 1 + 2 * waves.len() } else { 0 };
        let row = |t: f64| -> [f32; 5] {
            let mut r = [1f32, 0., 0., 0., 0.];
            for (i, h) in waves.iter().enumerate() {
                r[1 + 2 * i] = (TAU * h * t).cos() as f32;
                r[2 + 2 * i] = (TAU * h * t).sin() as f32;
            }
            r
        };
        let table = g.load(&lamp.map_or(vec![0f32; 24], |l| l.s.iter().map(|&v| v as f32).collect()));
        let res = g.zeros(n * one * 2);
        let ease = g.buf(px * 4);
        for a in 0..n {
            fl.reach(self, &s, n, a);
            let ms: Vec<usize> = near(a, n).collect();
            let other: Vec<usize> = ms.iter().copied().filter(|&m| m != a).collect();
            let np = other.len();
            let (sm, big) = (self.sm(np), [d.w2, d.h2, np]);
            let flat = [d.w2, d.h2, 1];
            let qb = g.load(
                &other
                    .iter()
                    .map(|&m| {
                        [a as u32, m as u32, fl.at[&(a as u32, m as u32)], fl.at.get(&(m as u32, a as u32)).copied().unwrap_or(u32::MAX)]
                    })
                    .collect::<Vec<_>>(),
            );
            let (b, c) = self.matches(&s, &fl.buf, &qb, np);
            let w = g.buf(np * px * 16);
            g.run(&WHERE, sm, &[&s, &fl.buf, &qb, &c, &b, &w], &[]);
            g.run(&EASE, self.sm(1), &[&held, &ease], &[ms[0] as u32, ms.len() as u32 - 1]);
            let sz = [d.w as u32, d.h as u32];
            let (k, t) = (g.buf(np * one * 16), g.buf(np * one * 8));
            g.run(&LOOKUP, big, &[&w, &logs, &tex, &qb, &k, &t], &sz);
            let h = g.buf(np * px * 8);
            g.run(&HALF2, sm, &[&t, &h], &[]);
            let t = g.blur2(&h, sm, 2.);
            drop(h);
            let med = g.buf(np * d.h2 * 16);
            g.run(&ROWMED, [1, d.h2, np], &[&k, &med], &[d.w2 as u32]);
            let (e, v) = (g.buf(np * px * 8), g.buf(np * px * 4));
            g.run(&TEX, sm, &[&t, &tex, &qb, &ease, &e, &v], &[]);
            drop(t);
            let (e, v) = (g.blur2(&e, sm, 3.), g.blur1(&v, sm, 2.5));
            let c = g.buf(np * one * 4);
            let (lf, lk) = lamp.map_or((0., 0.), |l| (l.fa, l.k));
            g.run(
                &TRUST,
                big,
                &[&k, &med, &e, &v, &w, &qb, &table, &c],
                &[sz[0], sz[1], f(lf as f32), f(lk as f32), lamp.is_some() as u32],
            );
            drop((k, med, e, v));
            let mut basis: Vec<[f32; 5]> = other.iter().map(|&m| row(fa.unwrap_or(0.) * (m as f64 - a as f64))).collect();
            basis.push(row(0.));
            for h in 0..12 {
                basis.push(row(h as f64 / 12.));
            }
            let (o, t) = (g.buf(one * 16), g.buf(one * 16));
            g.run(&FIT, flat, &[x, q, &w, &c, &qb, &g.load(&basis), &o, &t], &[sz[0], sz[1], a as u32, np as u32, nk as u32]);
            let t = if nk > 1 { g.blur(&t, flat, 2.) } else { t };
            let gn = g.buf(one * 16);
            g.run(&FGAIN, flat, &[&o, &t, q, &gn], &[a as u32, nk as u32, f(LEVEL as f32)]);
            let gn = g.blur(&gn, flat, 1.);
            self.add(&res, &gn, (d.w2, d.h2), -1., &[a as u32], a);
            if a % 4 == 3 {
                g.flush();
            }
        }
        self.gain(q, &res, n);
        wk.r.fine = Some(res);
    }
    /// where fine texture shows that a spot has not moved, use its plain average light, a little towards its brightest moments
    pub fn tripod(&self, wk: &mut Work) {
        let g = &self.g;
        let (d, n) = (self.d, wk.n);
        if n < 2 {
            return;
        }
        let one = d.w2 * d.h2;
        let (x, q) = (&wk.x, &wk.o);
        let tex = self.texture(x, n);
        let res = g.zeros(n * one * 2);
        for a in 0..n {
            let other: Vec<usize> = near(a, n).filter(|&m| m != a).collect();
            let np = other.len();
            let flat = [d.w2, d.h2, 1];
            let qb = g.load(&other.iter().map(|&m| [a as u32, m as u32, 0, 0]).collect::<Vec<_>>());
            let c = g.buf(np * self.px() * 4);
            self.same(&tex, &qb, np, &c, 0);
            let all = [d.w2, d.h2, np + 1];
            let v = g.buf((np + 1) * one * 16);
            g.run(&P_MIX, all, &[x, q, &c, &qb, &v], &[a as u32, np as u32]);
            let b = g.blur(&v, all, 2.);
            let (o, t) = (g.buf(one * 16), g.buf(one * 16));
            g.run(&P_TOP, flat, &[&v, &b, &o, &t], &[np as u32]);
            let b = g.blur(&o, flat, 2.);
            let gn = g.buf(one * 16);
            g.run(&P_GAIN, flat, &[&o, &t, &b, q, &gn], &[a as u32]);
            let gn = g.blur(&gn, flat, 1.);
            self.add(&res, &gn, (d.w2, d.h2), 1., &[a as u32], a);
            if a % 4 == 3 {
                g.flush();
            }
        }
        self.gain(q, &res, n);
        wk.r.fine = Some(match wk.r.fine.take() {
            None => res,
            Some(t) => {
                self.both(&t, &res, [d.w2, d.h2, n]);
                t
            }
        });
    }
}
