// Motion search. Small patches are matched from coarse to fine, borrowing good answers from their neighbours; blank areas borrow nearby motion.
// Many pairs are searched at once: the z of every dispatch is the pair (or the frame, for `shrink`).
struct P { w: u32, h: u32, lw: u32, lh: u32, off: u32, size: u32, cw: u32, ch: u32, gw: u32, gh: u32, src: u32, first: u32 };
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> S: array<vec2f>;          // picture, confidence
@group(0) @binding(2) var<storage, read> Q: array<vec2u>;          // from, to
@group(0) @binding(3) var<storage, read_write> Y: array<vec2f>;    // smaller copies of S
@group(0) @binding(4) var<storage, read_write> D: array<vec2f>;    // motion at the current size
@group(0) @binding(5) var<storage, read_write> U: array<vec4f>;    // motion of every patch, its cost; two copies
@group(0) @binding(6) var<storage, read_write> T: array<vec4f>;
@group(0) @binding(7) var<storage, read_write> M: array<atomic<u32>>;
@group(0) @binding(8) var<storage, read_write> O: array<vec2f>;
const SZ = 8; const STEP = 4; const BLUR = 0.85; const DAMP = 1000.0; const FAR = 1.5; const FREE = 3.0; const REFINE = 4; const POOR = 0.7; const GOOD = 0.9; const GAIN = 0.8; const WORSE = 1.1; const CELLS = 3600u; const GRID = 256u; const BATCH = 64u; const BINS = 2048;   // FAR, FREE: how far a patch may move from the coarser answer, and at the coarsest size. DAMP: caution where there is little detail. CELLS: replaced by the host for other sizes

@compute @workgroup_size(8, 8) fn shrink(@builtin(global_invocation_id) g: vec3u) {
  if (g.x >= p.lw || g.y >= p.lh) { return; }
  let r = vec2f(f32(p.w) / f32(p.lw), f32(p.h) / f32(p.lh)); let a = vec2f(g.xy) * r; let b = a + r; var s = vec2f(0.0);
  for (var y = u32(a.y); y < min(p.h, u32(ceil(b.y - 1e-3))); y++) { for (var x = u32(a.x); x < min(p.w, u32(ceil(b.x - 1e-3))); x++) {
    let c = min(b, vec2f(f32(x), f32(y)) + 1.0) - max(a, vec2f(f32(x), f32(y))); s += S[(g.z * p.h + y) * p.w + x] * max(c.x, 0.0) * max(c.y, 0.0);
  } }
  // the picture is blurred a little on the way down: too sharp a picture cannot be read between pixels, and small movements get lost
  let m = (a + b) * 0.5; let sd = BLUR * r; let from_ = vec2i(floor(m - 2.5 * sd)); let to = vec2i(ceil(m + 2.5 * sd)); var v = 0.0; var n = 0.0; let hi = vec2i(i32(p.w), i32(p.h)) - 1;
  for (var y = from_.y; y < to.y; y++) { for (var x = from_.x; x < to.x; x++) { let q = (vec2f(f32(x), f32(y)) + 0.5 - m) / sd; let k = exp(-0.5 * dot(q, q)); let c = vec2u(clamp(vec2i(x, y), vec2i(0), hi)); v += k * S[(g.z * p.h + c.y) * p.w + c.x].x; n += k; } }
  Y[g.z * p.size + p.off + g.y * p.lw + g.x] = vec2f(v / n, s.y / (r.x * r.y));
}

fn pic(f: u32, c: vec2i) -> f32 { let q = clamp(c, vec2i(0), vec2i(i32(p.lw), i32(p.lh)) - 1); return Y[f * p.size + p.off + u32(q.y) * p.lw + u32(q.x)].x; }
fn look(f: u32, x: vec2f) -> f32 { let b = floor(x); let t = x - b; let c = vec2i(b); return mix(mix(pic(f, c), pic(f, c + vec2i(1, 0)), t.x), mix(pic(f, c + vec2i(0, 1)), pic(f, c + 1), t.x), t.y); }
fn dense(z: u32, x: vec2f, n: vec2u) -> vec2f {
  let q = clamp(x, vec2f(0.0), vec2f(n) - 1.0); let b = floor(q); let t = q - b; let c = vec2u(b); let e = min(c + 1u, n - 1u); let o = z * CELLS;
  return mix(mix(D[o + c.y * n.x + c.x], D[o + c.y * n.x + e.x], t.x), mix(D[o + e.y * n.x + c.x], D[o + e.y * n.x + e.x], t.x), t.y);
}
fn corner(i: vec2u) -> vec2i { return min(vec2i(i) * STEP, vec2i(i32(p.lw), i32(p.lh)) - SZ); }

var<private> A: array<vec3f, 64>;                                  // the patch: picture, slope across, slope down
var<private> E: array<f32, 64>;
fn cost(f: u32, o: vec2i, u: vec2f) -> f32 {
  var m = 0.0; for (var i = 0; i < 64; i++) { let v = look(f, vec2f(o + vec2i(i % 8, i / 8)) + u) - A[i].x; E[i] = v; m += v; }
  m /= 64.0; var s = 0.0; for (var i = 0; i < 64; i++) { E[i] -= m; s += E[i] * E[i]; } return s;
}

// one round: take the best of the own and the neighbours' motion, then refine it
@compute @workgroup_size(4, 4) fn patches(@builtin(global_invocation_id) g: vec3u) {
  if (g.x >= p.gw || g.y >= p.gh) { return; }
  let o = corner(g.xy); let q = Q[g.z]; var m = vec3f(0.0);
  for (var i = 0; i < 64; i++) { let c = o + vec2i(i % 8, i / 8); A[i] = vec3f(pic(q.x, c), (pic(q.x, c + vec2i(1, 0)) - pic(q.x, c - vec2i(1, 0))) * 0.5, (pic(q.x, c + vec2i(0, 1)) - pic(q.x, c - vec2i(0, 1))) * 0.5); m += A[i]; }
  m /= 64.0; var h = vec3f(0.0); for (var i = 0; i < 64; i++) { A[i] -= m; let s = A[i].yz; h += vec3f(s.x * s.x, s.x * s.y, s.y * s.y); }
  h += vec3f(1.0, 0.0, 1.0) * DAMP; let det = h.x * h.z - h.y * h.y;
  var u = vec2f(0.0); var low = 0.0; let from_ = p.src * GRID + g.z * GRID * 2u;
  let far = select(FAR, FREE, p.cw == 0u); var home = vec2f(0.0);                                           // what the coarser size said; no round may wander further than FAR from it
    if (p.cw > 0u) { let k = vec2f(f32(p.lw) / f32(p.cw), f32(p.lh) / f32(p.ch)); home = dense(g.z, (vec2f(o) + 4.0) / k - 0.5, vec2u(p.cw, p.ch)) * k; }
  if (p.first == 1u) {
    u = home; low = cost(q.y, o, u); let z = cost(q.y, o, vec2f(0.0)); if (z < low) { low = z; u = vec2f(0.0); }
  } else {
    let me = U[from_ + g.y * p.gw + g.x]; u = me.xy; low = me.z;
    for (var i = 0; i < 4; i++) {
      let c = vec2i(g.xy) + array<vec2i, 4>(vec2i(-1, 0), vec2i(1, 0), vec2i(0, -1), vec2i(0, 1))[i]; if (c.x < 0 || c.y < 0 || c.x >= i32(p.gw) || c.y >= i32(p.gh)) { continue; }
      let v = U[from_ + u32(c.y) * p.gw + u32(c.x)].xy; if (distance(v, home) > far && dot(v, v) > 0.0) { continue; } let e = cost(q.y, o, v); if (e < low) { low = e; u = v; }
    }
  }
  // Steps are taken without asking whether the match got better: reading between pixels blurs a little, so that test would favour whole pixels.
  let start = u; let was = cost(q.y, o, u);
  for (var k = 0; k < REFINE; k++) {
    var b = vec2f(0.0); for (var i = 0; i < 64; i++) { b += A[i].yz * E[i]; }
    u -= GAIN * vec2f(h.z * b.x - h.y * b.y, h.x * b.y - h.y * b.x) / det; low = cost(q.y, o, u);
  }
  if (low > was * WORSE || (distance(u, home) > far && distance(u, start) > 0.0)) { u = start; low = was; }
  if (p.first == 2u) {                                             // last round: a patch that found no real match (a black band, something new) keeps the coarser answer
    low = cost(q.y, o, u); var a = 0.0; var b = 0.0; for (var i = 0; i < 64; i++) { a += A[i].x * A[i].x; let v = E[i] + A[i].x; b += v * v; }
    // a real movement either matches well, or at least far better than the coarser answer (someone walking never matches perfectly)
    u = mix(home, u, max(smoothstep(POOR, GOOD, 1.0 - low / (a + b + 64.0)), smoothstep(0.35, 0.6, 1.0 - low / (cost(q.y, o, home) + 64.0))));
  }
  U[(1u - p.src) * GRID + g.z * GRID * 2u + g.y * p.gw + g.x] = vec4f(u, low, 0.0);
}

// every pixel averages the patches lying over it, trusting those that match it best
@compute @workgroup_size(8, 8) fn spread(@builtin(global_invocation_id) g: vec3u) {
  if (g.x >= p.lw || g.y >= p.lh) { return; }
  let q = Q[g.z]; let c = vec2i(g.xy); let me = pic(q.x, c); var s = vec3f(0.0); let hi = vec2i(i32(p.gw), i32(p.gh)) - 1;
  for (var y = max(0, c.y / STEP - 1); y <= hi.y; y++) { let oy = corner(vec2u(0u, u32(y))).y; if (oy > c.y) { break; } if (oy + SZ <= c.y) { continue; }
    for (var x = max(0, c.x / STEP - 1); x <= hi.x; x++) { let ox = corner(vec2u(u32(x), 0u)).x; if (ox > c.x) { break; } if (ox + SZ <= c.x) { continue; }
      let u = U[p.src * GRID + g.z * GRID * 2u + u32(y) * p.gw + u32(x)].xy; let w = 1.0 / max(1.0, abs(look(q.y, vec2f(c) + u) - me)); s += vec3f(u, 1.0) * w; } }
  D[g.z * CELLS + g.y * p.lw + g.x] = s.xy / s.z;
}

// ---- settling: bend the motion so that brightness and slopes match, while staying smooth except at real edges (Brox et al., as in OpenCV)
const COLOR = 5.0; const SLOPE = 10.0; const SMOOTH = 20.0;
fn cell(z: u32, c: vec2i) -> u32 { let q = clamp(c, vec2i(0), vec2i(i32(p.lw), i32(p.lh)) - 1); return z * CELLS + u32(q.y) * p.lw + u32(q.x); }
@compute @workgroup_size(8, 8) fn bend_a(@builtin(global_invocation_id) g: vec3u) {          // the other picture, moved; and where we started
  if (g.x >= p.lw || g.y >= p.lh) { return; }
  let q = Q[g.z]; let c = vec2i(g.xy); let i = cell(g.z, c); let f = D[i]; let a = pic(q.x, c); let b = look(q.y, vec2f(c) + f); T[i] = vec4f((a + b) * 0.5, b - a, f);
}
fn t(z: u32, c: vec2i) -> vec2f { return T[cell(z, c)].xy; }
@compute @workgroup_size(8, 8) fn bend_b(@builtin(global_invocation_id) g: vec3u) {          // the equations for the present motion
  if (g.x >= p.lw || g.y >= p.lh) { return; }
  let c = vec2i(g.xy); let z = g.z; let i = cell(z, c); let X = vec2i(1, 0); let Y_ = vec2i(0, 1); let me = T[i]; let d = D[i] - me.zw;
  let l = t(z, c - X); let r = t(z, c + X); let u = t(z, c - Y_); let w = t(z, c + Y_);
  let ix = (r.x - l.x) * 0.5; let iy = (w.x - u.x) * 0.5; let zx = (r.y - l.y) * 0.5; let zy = (w.y - u.y) * 0.5; let iz = me.y;
  let xx = (t(z, c + 2 * X).x - 2.0 * me.x + t(z, c - 2 * X).x) * 0.25; let yy = (t(z, c + 2 * Y_).x - 2.0 * me.x + t(z, c - 2 * Y_).x) * 0.25;
  let xy = (t(z, c + X + Y_).x - t(z, c + X - Y_).x - t(z, c - X + Y_).x + t(z, c - X - Y_).x) * 0.25;
  let n = ix * ix + iy * iy + 0.01; let e = iz + ix * d.x + iy * d.y; let k = COLOR / sqrt(e * e / n + 1e-6) / n;
  var A_ = k * vec3f(ix * ix, ix * iy, iy * iy); var b = -k * iz * vec2f(ix, iy);
  let nx = xx * xx + xy * xy + 0.01; let ny = yy * yy + xy * xy + 0.01; let ex = zx + xx * d.x + xy * d.y; let ey = zy + xy * d.x + yy * d.y; let q = SLOPE / sqrt(ex * ex / nx + ey * ey / ny + 1e-6);
  A_ += q * vec3f(xx * xx / nx + xy * xy / ny, xx * xy / nx + xy * yy / ny, xy * xy / nx + yy * yy / ny); b -= q * vec2f(zx * xx / nx + zy * xy / ny, zx * xy / nx + zy * yy / ny);
  let gx = D[cell(z, c + X)] - D[i]; let gy = D[cell(z, c + Y_)] - D[i];
  T[BATCH * CELLS + i] = vec4f(A_, SMOOTH / sqrt(dot(gx, gx) + dot(gy, gy) + 1e-6)); T[2u * BATCH * CELLS + i] = vec4f(b, 0.0, 0.0);
}
@compute @workgroup_size(8, 8) fn bend_c(@builtin(global_invocation_id) g: vec3u) {          // solve: every other pixel in turn, taken a bit further than asked
  if (g.x >= p.lw || g.y >= p.lh || ((g.x + g.y) & 1u) != p.first) { return; }
  let c = vec2i(g.xy); let z = g.z; let i = cell(z, c); let E_ = T[BATCH * CELLS + i]; let W_ = T[i].zw; var s = vec2f(0.0); var n = 0.0;
  for (var k = 0; k < 4; k++) { let o = c + array<vec2i, 4>(vec2i(-1, 0), vec2i(1, 0), vec2i(0, -1), vec2i(0, 1))[k]; if (o.x < 0 || o.y < 0 || o.x >= i32(p.lw) || o.y >= i32(p.lh)) { continue; }
    let j = cell(z, o); let w = 0.5 * (E_.w + T[BATCH * CELLS + j].w); s += w * D[j]; n += w; }
  let b = T[2u * BATCH * CELLS + i].xy; var u = D[i];
  u.x += 1.6 * ((E_.x * W_.x + E_.y * (W_.y - u.y) + b.x + s.x) / (E_.x + n) - u.x); u.y += 1.6 * ((E_.z * W_.y + E_.y * (W_.x - u.x) + b.y + s.y) / (E_.z + n) - u.y); D[i] = u;
}

// ---- blank areas borrow nearby motion (done at the finest patch size, where it is smooth anyway)
fn refl(i: i32, n: i32) -> i32 { var j = abs(i); if (j >= n) { j = 2 * (n - 1) - j; } return j; }
@compute @workgroup_size(8, 8) fn tally(@builtin(global_invocation_id) g: vec3u) {
  if (g.x >= p.lw || g.y >= p.lh) { return; }
  let i = g.y * p.lw + g.x; let c = Y[Q[g.z].x * p.size + p.off + i].y; let f = D[g.z * CELLS + i]; T[g.z * CELLS * 2u + i] = vec4f(f * c, c, 0.0);
  if (c > 0.5) { let b = clamp(vec2i(floor(f * 32.0)) + BINS / 2, vec2i(0), vec2i(BINS - 1)); let o = g.z * u32(BINS) * 2u; atomicAdd(&M[o + u32(b.x)], 1u); atomicAdd(&M[o + u32(BINS + b.y)], 1u); }
}
fn answer(z: u32) -> u32 { return BATCH * u32(BINS) * 2u + z * 2u; }      // kept apart from the counts, which must be all zero for the next search
fn middle(o: u32) -> vec2f {                                       // median from the counts (motion in 1/32 of a small pixel), and how many were counted
  var n = 0u; for (var i = 0u; i < u32(BINS); i++) { n += atomicLoad(&M[o + i]); }
  var s = 0u; for (var i = 0u; i < u32(BINS); i++) { let k = atomicLoad(&M[o + i]); if (k > 0u && 2u * (s + k) >= n) { return vec2f((f32(i) - f32(BINS / 2) + (f32(n) * 0.5 - f32(s)) / f32(k)) / 32.0, f32(n)); } s += k; }
  return vec2f(0.0);
}
@compute @workgroup_size(1) fn median(@builtin(global_invocation_id) g: vec3u) {
  let o = g.z * u32(BINS) * 2u; let a = middle(o); let b = middle(o + u32(BINS)); let ok = a.y > 31.0;
  for (var i = 0u; i < u32(BINS) * 2u; i++) { atomicStore(&M[o + i], 0u); }
  let m = answer(g.z); atomicStore(&M[m], bitcast<u32>(select(0.0, a.x, ok))); atomicStore(&M[m + 1u], bitcast<u32>(select(0.0, b.x, ok)));
}
@compute @workgroup_size(8, 8) fn blur_h(@builtin(global_invocation_id) g: vec3u) {
  if (g.x >= p.lw || g.y >= p.lh) { return; }
  let o = g.z * CELLS * 2u; var a = vec4f(0.0); var n = 0.0; for (var k = -12; k <= 12; k++) { let w = exp(-f32(k * k) / 18.0); n += w; a += T[o + g.y * p.lw + u32(refl(i32(g.x) + k, i32(p.lw)))] * w; }
  T[o + CELLS + g.y * p.lw + g.x] = a / n;
}
@compute @workgroup_size(8, 8) fn blur_v(@builtin(global_invocation_id) g: vec3u) {
  if (g.x >= p.lw || g.y >= p.lh) { return; }
  let o = g.z * CELLS * 2u; var a = vec4f(0.0); var n = 0.0; for (var k = -12; k <= 12; k++) { let w = exp(-f32(k * k) / 18.0); n += w; a += T[o + CELLS + u32(refl(i32(g.y) + k, i32(p.lh))) * p.lw + g.x] * w; }
  a /= n; let m = answer(g.z); let big = vec2f(bitcast<f32>(atomicLoad(&M[m])), bitcast<f32>(atomicLoad(&M[m + 1u])));
  T[o + g.y * p.lw + g.x] = vec4f((a.xy + 0.02 * big) / (a.z + 0.02), 0.0, 0.0);
}
@compute @workgroup_size(16, 8) fn finish(@builtin(global_invocation_id) g: vec3u) {
  if (g.x >= p.w || g.y >= p.h) { return; }
  let k = vec2f(f32(p.w) / f32(p.lw), f32(p.h) / f32(p.lh)); let n = vec2u(p.lw, p.lh); let x = clamp((vec2f(g.xy) + 0.5) / k - 0.5, vec2f(0.0), vec2f(n) - 1.0);
  let b = vec2u(floor(x)); let t = x - floor(x); let e = min(b + 1u, n - 1u); let o = g.z * CELLS * 2u;
  let s = mix(mix(T[o + b.y * n.x + b.x].xy, T[o + b.y * n.x + e.x].xy, t.x), mix(T[o + e.y * n.x + b.x].xy, T[o + e.y * n.x + e.x].xy, t.x), t.y); let i = g.y * p.w + g.x;
  let c = S[Q[g.z].x * p.w * p.h + i].y; O[g.z * p.w * p.h + i] = (c * dense(g.z, x, n) + (1.0 - c) * s) * k;
}
