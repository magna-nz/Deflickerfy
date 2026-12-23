//! Thin layer over the graphics chip: pooled buffers, and kernels written as "one body per pixel".
use std::{cell::RefCell, collections::HashMap, ops::Deref, rc::Rc};
use wgpu::{util::DeviceExt, BufferUsages as U};

/// name, buffers ("L:r4 O:w4"; r = read, w = write; 1 float, 2, 4, u = u32, v = vec4u, a = atomic), parameters ("n s:f"), body (optional functions, then "---", then the body)
pub struct K(pub &'static str, pub &'static str, pub &'static str, pub &'static str);
/// freed scratch space, oldest first; only so much is kept.  gone: given up, but queued work may still need it
#[derive(Default)]
struct Spare {
    free: std::collections::VecDeque<wgpu::Buffer>,
    gone: Vec<wgpu::Buffer>,
    waiting: u64,
    held: u64,
    live: u64,
    peak: u64,
}
impl Spare {
    fn give_up(&mut self, b: wgpu::Buffer) {
        self.waiting += b.size();
        self.gone.push(b);
    }
}
type Pool = Rc<RefCell<Spare>>;
const KEEP: u64 = 80 << 20;
const WAITING: u64 = 48 << 20;
/// functions that read half-float pictures: `Xh(j)` one pixel, `Xt(o, t)` at the four corners of a Tap
macro_rules! half {
    ($b:literal) => {
        concat!(
            "fn ",
            $b,
            "h(j: u32) -> vec3f { return vec3f(unpack2x16float(",
            $b,
            "[2u * j]), unpack2x16float(",
            $b,
            "[2u * j + 1u]).x); }\nfn ",
            $b,
            "t(o: u32, t: Tap) -> vec3f { return ",
            $b,
            "h(o + t.i.x) * t.w.x + ",
            $b,
            "h(o + t.i.y) * t.w.y + ",
            $b,
            "h(o + t.i.z) * t.w.z + ",
            $b,
            "h(o + t.i.w) * t.w.w; }\n"
        )
    };
}
pub(crate) use half;
pub struct Inner {
    b: Option<wgpu::Buffer>,
    pool: Pool,
    once: bool,
}
impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(b) = self.b.take() {
            let mut p = self.pool.borrow_mut();
            if self.once {
                p.live -= b.size();
                p.give_up(b);
                return;
            }
            p.held += b.size();
            p.free.push_back(b);
            while p.held > KEEP {
                let o = p.free.pop_front().unwrap();
                p.held -= o.size();
                p.live -= o.size();
                p.give_up(o);
            }
        }
    }
}
#[derive(Clone)]
pub struct Buf(Rc<Inner>);
impl Deref for Buf {
    type Target = wgpu::Buffer;
    fn deref(&self) -> &wgpu::Buffer {
        self.0.b.as_ref().unwrap()
    }
}
struct Rec {
    pass: wgpu::ComputePass<'static>,
    enc: wgpu::CommandEncoder,
    n: usize,
}
pub struct Gpu {
    pub dev: wgpu::Device,
    pub q: wgpu::Queue,
    pipes: RefCell<HashMap<&'static str, Rc<wgpu::ComputePipeline>>>,
    rec: RefCell<Option<Rec>>,
    uni: wgpu::Buffer,
    slot: RefCell<Vec<u32>>,
    pool: Pool,
    sig: RefCell<HashMap<u32, (Buf, u32)>>,
    clock: RefCell<f64>,
    /// seconds spent on getting the kernels ready
    built: RefCell<f64>,
}
const SLOTS: usize = 512;
/// the largest piece of graphics memory that can be used at once, in bytes.  For checking: DEFLICKERFY_MOST_MB makes it less
fn most(l: &wgpu::Limits) -> u64 {
    let set = std::env::var("DEFLICKERFY_MOST_MB").ok().and_then(|v| v.parse::<u64>().ok()).map_or(u64::MAX, |v| v << 20);
    l.max_storage_buffer_binding_size.min(l.max_buffer_size).min(set)
}
pub fn f(v: f32) -> u32 {
    v.to_bits()
}

const PRE: &str = r#"
fn refl(i: i32, n: i32) -> i32 { if (n == 1) { return 0; } var j = i; for (var t = 0; t < 8; t++) { if (j < 0) { j = -j; } else if (j >= n) { j = 2 * (n - 1) - j; } else { break; } } return j; }
struct Tap { i: vec4u, w: vec4f };
fn corners(b: vec2f, t: vec2f, w: u32, h: u32) -> Tap {
  let hi = vec2i(i32(w) - 1, i32(h) - 1); let c = vec2i(b); let a0 = vec2u(clamp(c, vec2i(0), hi)); let a1 = vec2u(clamp(c + 1, vec2i(0), hi));
  return Tap(vec4u(a0.y * w + a0.x, a0.y * w + a1.x, a1.y * w + a0.x, a1.y * w + a1.x), vec4f((1.0 - t.x) * (1.0 - t.y), t.x * (1.0 - t.y), (1.0 - t.x) * t.y, t.x * t.y)); }
fn tap(q0: vec2f, w: u32, h: u32) -> Tap { let q = floor(clamp(q0, vec2f(-9e3), vec2f(9e3)) * 32.0 + 0.5) / 32.0; let b = floor(q); return corners(b, q - b, w, h); }   // OpenCV rounds positions to 1/32 pixel
fn upt(x: u32, y: u32, W: u32, H: u32, w: u32, h: u32) -> Tap { let q = (vec2f(f32(x), f32(y)) + 0.5) * vec2f(f32(w) / f32(W), f32(h) / f32(H)) - 0.5; let b = floor(q); return corners(b, q - b, w, h); }
fn insd(q: vec2f, w: u32, h: u32) -> f32 { return f32(q.x >= 0.0 && q.x < f32(w) && q.y >= 0.0 && q.y < f32(h)); }
fn fl(v: u32) -> vec2f { return vec2f(f32(bitcast<i32>(v << 16u) >> 16u), f32(bitcast<i32>(v) >> 16u)) / 128.0; }
fn lin1(v: f32) -> f32 { return select(pow((v + 0.099) / 1.099, 1.0 / 0.45), v / 4.5, v < 0.081); }
fn enc1(l: f32) -> f32 { return select(1.099 * pow(max(l, 0.018), 0.45) - 0.099, l * 4.5, l < 0.018); }
fn raw3(v: u32) -> vec3f { return vec3f(f32(v & 255u), f32((v >> 8u) & 255u), f32((v >> 16u) & 255u)); }
fn lin3(v: u32) -> vec3f { let c = raw3(v) / 255.0; return vec3f(lin1(c.x), lin1(c.y), lin1(c.z)); }
fn put3(l: vec3f) -> u32 { let c = vec3u(clamp(round(vec3f(enc1(min(l.x, 1.0)), enc1(min(l.y, 1.0)), enc1(min(l.z, 1.0))) * 255.0), vec3f(0.0), vec3f(255.0))); return c.x | (c.y << 8u) | (c.z << 16u); }
fn ramp(a: f32, lo: f32, hi: f32) -> f32 { return clamp((a - lo) / (hi - lo), 0.0, 1.0); }
fn max3(v: vec3f) -> f32 { return max(v.x, max(v.y, v.z)); }
fn avg3(v: vec3f) -> f32 { return (v.x + v.y + v.z) / 3.0; }
fn bin(r: f32) -> u32 { return u32(clamp((log2(max(r, 1e-6)) + 20.0) * 80.0, 0.0, 2047.0)); }
"#;

/// `$L(o,t)` reads L at the four corners of a Tap; `~F(o,t)` the same for packed motion
fn expand(s: &str) -> String {
    let mut o = String::new();
    let mut r = s;
    while let Some(i) = r.find(['$', '~']) {
        let packed = r.as_bytes()[i] == b'~';
        o += &r[..i];
        let t = &r[i + 1..];
        let a = t.find('(').unwrap();
        let e = t.find(')').unwrap();
        let (n, (off, tp)) = (&t[..a], t[a + 1..e].split_once(',').unwrap());
        let tp = tp.trim();
        o += "(";
        for (j, c) in ["x", "y", "z", "w"].iter().enumerate() {
            if j > 0 {
                o += "+";
            }
            o += &if packed { format!("fl({n}[{off}+{tp}.i.{c}])*{tp}.w.{c}") } else { format!("{n}[{off}+{tp}.i.{c}]*{tp}.w.{c}") };
        }
        o += ")";
        r = &t[e + 1..];
    }
    o + r
}

impl Gpu {
    /// need: the largest piece of graphics memory that will be used at once, in bytes
    pub async fn new(need: u64) -> Result<Self, String> {
        let inst = wgpu::Instance::default();
        let ad = inst
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            })
            .await
            .map_err(|e| format!("no usable graphics chip was found ({e})"))?;
        let have = ad.limits();
        let most = most(&have);
        if most < need {
            return Err(format!(
                "the graphics chip ({}) cannot handle a video of this size: {} MB of memory in one piece are needed, and it allows {} MB",
                ad.get_info().name,
                need >> 20,
                most >> 20
            ));
        }
        let lim = wgpu::Limits { max_buffer_size: have.max_buffer_size, max_storage_buffer_binding_size: most, ..Default::default() };
        let (dev, q) = ad
            .request_device(&wgpu::DeviceDescriptor { required_limits: lim, ..Default::default() })
            .await
            .map_err(|e| format!("the graphics chip could not be opened ({e})"))?;
        let uni = dev.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: SLOTS as u64 * 256,
            usage: U::UNIFORM | U::COPY_DST,
            mapped_at_creation: false,
        });
        Ok(Self {
            dev,
            q,
            pipes: Default::default(),
            rec: Default::default(),
            uni,
            slot: Default::default(),
            pool: Default::default(),
            sig: Default::default(),
            clock: Default::default(),
            built: Default::default(),
        })
    }
    pub fn most(&self) -> u64 {
        most(&self.dev.limits())
    }
    /// scratch or result space; contents are whatever was there before
    pub fn buf(&self, bytes: usize) -> Buf {
        let s = (bytes as u64).max(16);
        let s = s.next_multiple_of((s.next_power_of_two() / 16).clamp(16, 16 << 20));
        let old = {
            let mut p = self.pool.borrow_mut();
            let i = p.free.iter().rposition(|b| b.size() == s);
            i.map(|i| {
                p.held -= s;
                p.free.remove(i).unwrap()
            })
        };
        if old.is_none() && self.pool.borrow().waiting > WAITING {
            self.settle();
        }
        if old.is_none() {
            let mut p = self.pool.borrow_mut();
            p.live += s;
            if p.live > p.peak {
                p.peak = p.live;
            }
        }
        let b = old.unwrap_or_else(|| {
            self.dev.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: s,
                usage: U::STORAGE | U::COPY_SRC | U::COPY_DST,
                mapped_at_creation: false,
            })
        });
        Buf(Rc::new(Inner { b: Some(b), pool: self.pool.clone(), once: false }))
    }
    pub fn load<T: bytemuck::NoUninit>(&self, d: &[T]) -> Buf {
        let d = bytemuck::cast_slice::<T, u8>(d);
        let mut v = vec![];
        let v = if d.len() >= 16 && d.len().is_multiple_of(16) {
            d
        } else {
            v.extend(d);
            v.resize(d.len().max(16).next_multiple_of(16), 0);
            &v[..]
        };
        if self.pool.borrow().waiting > WAITING {
            self.settle();
        }
        self.pool.borrow_mut().live += v.len() as u64;
        Buf(Rc::new(Inner {
            b: Some(self.dev.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: v,
                usage: U::STORAGE | U::COPY_SRC,
            })),
            pool: self.pool.clone(),
            once: true,
        }))
    }
    /// finish queued work, so that what was given up is really freed
    pub fn settle(&self) {
        self.wait();
        let mut p = self.pool.borrow_mut();
        for b in p.gone.drain(..) {
            b.destroy();
        }
        p.waiting = 0;
        drop(p);
        let _ = self.dev.poll(wgpu::PollType::Poll);
    }
    /// give unused scratch space back to the system
    pub fn trim(&self) {
        let mut p = self.pool.borrow_mut();
        p.live -= p.held;
        p.held = 0;
        while let Some(b) = p.free.pop_front() {
            p.give_up(b);
        }
        drop(p);
        self.settle();
    }
    /// between stages: free what was given up, and have the system take back freed ordinary memory
    fn tidy(&self) {
        self.settle();
        #[cfg(target_os = "macos")]
        {
            extern "C" {
                fn malloc_zone_pressure_relief(zone: *mut u8, goal: usize) -> usize;
            }
            unsafe {
                malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
            }
        }
    }
    /// end of a stage.  For checking: print the peak since the last one
    pub fn mark(&self, name: &str) {
        self.tidy();
        if std::env::var("DEFLICKERFY_DEBUG").is_ok() {
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
            let d = t - self.clock.replace(t);
            let p = self.peak();
            let l = self.pool.borrow();
            eprintln!(
                "   {name:10} {d:6.2} s ({:.2} s for building kernels), peak {:5} MB, in use after {:5} MB | process {}",
                self.built.replace(0.),
                p >> 20,
                (l.live - l.held) >> 20,
                process()
            );
        }
    }
    /// most graphics memory asked for since the last call, in bytes
    pub fn peak(&self) -> u64 {
        let mut p = self.pool.borrow_mut();
        std::mem::replace(&mut p.peak, 0).max(p.live)
    }
    fn pipe(&self, k: &K) -> Rc<wgpu::ComputePipeline> {
        if let Some(p) = self.pipes.borrow().get(k.0) {
            return p.clone();
        }
        #[cfg(not(target_arch = "wasm32"))]
        let began = std::time::Instant::now();
        let mut s = String::from("struct P { w: u32, h: u32, d: u32, _z: u32");
        for n in k.2.split_whitespace() {
            s += &match n.split_once(':') {
                Some((n, _)) => format!(", {n}: f32"),
                None => format!(", {n}: u32"),
            };
        }
        s += " };\n@group(0) @binding(0) var<uniform> p: P;\n";
        for (i, b) in k.1.split_whitespace().enumerate() {
            let (n, t) = b.split_once(':').unwrap();
            let ty = match &t[1..] {
                "1" => "f32",
                "2" => "vec2f",
                "4" => "vec4f",
                "u" => "u32",
                "v" => "vec4u",
                "a" => "atomic<u32>",
                x => panic!("{x}"),
            };
            s += &format!(
                "@group(0) @binding({}) var<storage, {}> {n}: array<{ty}>;\n",
                i + 1,
                if t.starts_with('r') { "read" } else { "read_write" }
            );
        }
        let (pre, body) = k.3.split_once("---").unwrap_or(("", k.3));
        s += PRE;
        s += &expand(pre);
        s += &format!("@compute @workgroup_size(8, 8) fn main(@builtin(global_invocation_id) gid: vec3u) {{ let x = gid.x; let y = gid.y; let z = gid.z; if (x >= p.w || y >= p.h || z >= p.d) {{ return; }} let i = y * p.w + x; let N = p.w * p.h;\n{}\n}}", expand(body));
        let sc = self.dev.push_error_scope(wgpu::ErrorFilter::Validation);
        let m = self
            .dev
            .create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(k.0), source: wgpu::ShaderSource::Wgsl(s.clone().into()) });
        let ent: Vec<_> = std::iter::once(wgpu::BufferBindingType::Uniform)
            .chain(k.1.split_whitespace().map(|b| wgpu::BufferBindingType::Storage { read_only: b.contains(":r") }))
            .enumerate()
            .map(|(i, ty)| wgpu::BindGroupLayoutEntry {
                binding: i as u32,
                visibility: wgpu::ShaderStages::COMPUTE,
                count: None,
                ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
            })
            .collect();
        let bl = self.dev.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(k.0), entries: &ent });
        let pl = self.dev.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&bl)],
            ..Default::default()
        });
        let p = Rc::new(self.dev.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(k.0),
            layout: Some(&pl),
            module: &m,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        }));
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(e) = pollster::block_on(sc.pop()) {
            let i = pollster::block_on(m.get_compilation_info());
            for q in i.messages.iter() {
                let l = q.location.map_or(0, |l| l.line_number);
                eprintln!("{}: {} | {}", k.0, q.message, s.lines().nth((l as usize).max(1) - 1).unwrap_or(""));
            }
            panic!("kernel {} is broken: {}", k.0, e.to_string().chars().take(900).collect::<String>());
        }
        #[cfg(target_arch = "wasm32")]
        drop(sc);
        #[cfg(not(target_arch = "wasm32"))]
        {
            *self.built.borrow_mut() += began.elapsed().as_secs_f64();
        }
        self.pipes.borrow_mut().insert(k.0, p.clone());
        p
    }
    /// record work into the open batch
    pub fn pass(&self, n: usize, go: impl FnOnce(&mut wgpu::ComputePass<'static>)) {
        let mut r = self.rec.borrow_mut();
        let r = r.get_or_insert_with(|| {
            let mut enc = self.dev.create_command_encoder(&Default::default());
            let pass = enc.begin_compute_pass(&Default::default()).forget_lifetime();
            Rec { pass, enc, n: 0 }
        });
        go(&mut r.pass);
        r.n += n;
    }
    pub fn run(&self, k: &K, grid: [usize; 3], bufs: &[&Buf], par: &[u32]) {
        if grid.contains(&0) {
            return;
        }
        assert_eq!(par.len(), k.2.split_whitespace().count(), "{}", k.0);
        assert_eq!(bufs.len(), k.1.split_whitespace().count(), "{}", k.0);
        let p = self.pipe(k);
        if self.slot.borrow().len() >= SLOTS * 64 {
            self.flush();
        }
        let off = {
            let mut s = self.slot.borrow_mut();
            let o = s.len() as u64 * 4;
            s.extend([grid[0] as u32, grid[1] as u32, grid[2] as u32, 0]);
            s.extend(par);
            let l = s.len().next_multiple_of(64);
            s.resize(l, 0);
            o
        };
        let mut e = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &self.uni,
                offset: off,
                size: std::num::NonZeroU64::new(256),
            }),
        }];
        for (i, b) in bufs.iter().enumerate() {
            e.push(wgpu::BindGroupEntry { binding: i as u32 + 1, resource: b.as_entire_binding() });
        }
        let bg =
            self.dev.create_bind_group(&wgpu::BindGroupDescriptor { label: Some(k.0), layout: &p.get_bind_group_layout(0), entries: &e });
        self.pass(1, |q| {
            q.set_pipeline(&p);
            q.set_bind_group(0, &bg, &[]);
            q.dispatch_workgroups(grid[0].div_ceil(8) as u32, grid[1].div_ceil(8) as u32, grid[2] as u32);
        });
    }
    pub fn flush(&self) {
        let mut s = self.slot.borrow_mut();
        if !s.is_empty() {
            self.q.write_buffer(&self.uni, 0, bytemuck::cast_slice(&s));
            s.clear();
        }
        if let Some(r) = self.rec.borrow_mut().take() {
            drop(r.pass);
            self.q.submit([r.enc.finish()]);
            let _ = self.dev.poll(wgpu::PollType::Poll);
        }
    }
    pub fn wait(&self) {
        self.flush();
        self.dev.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    }
    pub async fn read<T: bytemuck::AnyBitPattern + bytemuck::NoUninit>(&self, b: &Buf, n: usize) -> Vec<T> {
        self.flush();
        let bytes = (n * size_of::<T>()) as u64;
        let back = self.dev.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes.next_multiple_of(4),
            usage: U::MAP_READ | U::COPY_DST,
            mapped_at_creation: false,
        });
        let mut e = self.dev.create_command_encoder(&Default::default());
        e.copy_buffer_to_buffer(b, 0, &back, 0, bytes);
        self.q.submit([e.finish()]);
        back.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        self.dev.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let v = bytemuck::cast_slice(&back.slice(..).get_mapped_range().unwrap()).to_vec();
        back.destroy();
        v
    }
    /// half of OpenCV's gaussian for float pictures, and its reach
    fn gauss(&self, s: f32) -> (Buf, u32) {
        self.sig
            .borrow_mut()
            .entry(s.to_bits())
            .or_insert_with(|| {
                let r = (((s as f64 * 8. + 1.).round_ties_even() as i64) | 1) as usize / 2;
                let g = |i: usize| (-((i * i) as f64) / (2. * s as f64 * s as f64)).exp();
                let t = 1. + 2. * (1..=r).map(g).sum::<f64>();
                (self.load(&(0..=r).map(|i| (g(i) / t) as f32).collect::<Vec<_>>()), r as u32)
            })
            .clone()
    }
    /// blur of pictures with `ch` numbers a pixel (1, 2 or 4)
    pub fn blur_n(&self, src: &Buf, [w, h, d]: [usize; 3], sx: f32, sy: f32, ch: usize) -> Buf {
        let z = w * h * d * 4 * ch;
        let k = match ch {
            1 => &BLUR1,
            2 => &BLUR2,
            _ => &BLUR4,
        };
        let mut a = src.clone();
        for (ax, s) in [(0, sx), (1, sy)] {
            if s > 0. {
                let (t, r) = self.gauss(s);
                let o = self.buf(z);
                self.run(k, [w, h, d], &[&a, &o, &t], &[ax, r]);
                a = o;
            }
        }
        a
    }
    pub fn blur_xy(&self, src: &Buf, g: [usize; 3], sx: f32, sy: f32, one: bool) -> Buf {
        self.blur_n(src, g, sx, sy, if one { 1 } else { 4 })
    }
    pub fn blur2(&self, src: &Buf, g: [usize; 3], s: f32) -> Buf {
        self.blur_n(src, g, s, s, 2)
    }
    pub fn blur(&self, src: &Buf, g: [usize; 3], s: f32) -> Buf {
        self.blur_xy(src, g, s, s, false)
    }
    pub fn blur1(&self, src: &Buf, g: [usize; 3], s: f32) -> Buf {
        self.blur_xy(src, g, s, s, true)
    }
    /// a piece of a buffer, on its own
    pub fn piece(&self, b: &Buf, at: usize, bytes: usize) -> Buf {
        self.flush();
        let o = self.buf(bytes);
        let mut e = self.dev.create_command_encoder(&Default::default());
        e.copy_buffer_to_buffer(b, at as u64, &o, 0, bytes as u64);
        self.q.submit([e.finish()]);
        o
    }
    /// several buffers of the same size one after another
    pub fn gather(&self, from: &[&Buf], to: &Buf, each: usize) {
        self.flush();
        let mut e = self.dev.create_command_encoder(&Default::default());
        for (i, b) in from.iter().enumerate() {
            e.copy_buffer_to_buffer(b, 0, to, (i * each) as u64, each as u64);
        }
        self.q.submit([e.finish()]);
    }
    pub fn zeros(&self, n: usize) -> Buf {
        let b = self.buf(n * 4);
        self.run(&ZERO, [n.min(1 << 18), n.div_ceil(1 << 18), 1], &[&b], &[n as u32]);
        b
    }
    /// medians of the histograms made with bin(); one per item
    pub fn medians(&self, h: &Buf, n: usize) -> Buf {
        let o = self.buf(n * 4);
        self.run(&MED, [n, 1, 1], &[h, &o], &[]);
        o
    }
}
macro_rules! blur { ($n:literal, $b:literal, $z:literal) => { K($n, $b, "ax r", concat!("var a = ", $z, "; let o = z * N; let v = p.ax == 1u; let e = i32(select(p.w, p.h, v)); let c = i32(select(x, y, v)); let r = i32(p.r);
  for (var k = -r; k <= r; k++) { let j = u32(refl(c + k, e)); a += S[o + select(y * p.w + j, j * p.w + x, v)] * T[abs(k)]; } O[o + i] = a;")) } }
const BLUR4: K = blur!("blur4", "S:r4 O:w4 T:r1", "vec4f(0.0)");
const BLUR2: K = blur!("blur2", "S:r2 O:w2 T:r1", "vec2f(0.0)");
const BLUR1: K = blur!("blur1", "S:r1 O:w1 T:r1", "0.0");
pub const ZERO: K = K("zero", "A:wu", "n", "if (i < p.n) { A[i] = 0u; }");
const MED: K = K("med", "H:ru O:w1", "", "var t = 0u; for (var b = 0u; b < 2048u; b++) { t += H[x * 2048u + b]; } var c = 0u; O[x] = 1.0; if (t == 0u) { return; }
  for (var b = 0u; b < 2048u; b++) { let e = H[x * 2048u + b]; if (2u * (c + e) >= t) { O[x] = exp2((f32(b) + (0.5 * f32(t) - f32(c)) / f32(max(e, 1u))) / 80.0 - 20.0); return; } c += e; }");

/// for checking: memory of the whole process, now and at most (MB)
fn process() -> String {
    #[cfg(target_os = "macos")]
    {
        extern "C" {
            fn proc_pid_rusage(pid: i32, kind: i32, to: *mut u64) -> i32;
        }
        let mut b = [0u64; 64];
        unsafe {
            proc_pid_rusage(std::process::id() as i32, 4, b.as_mut_ptr());
        }
        format!("{} MB, most {} MB", b[9] >> 20, b[30] >> 20)
    }
    #[cfg(not(target_os = "macos"))]
    String::new()
}
