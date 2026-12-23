//! Motion search on the graphics chip.
use crate::gpu::{Buf, Gpu, K};
use std::{cell::RefCell, collections::HashMap};
use wgpu::{util::DeviceExt, BufferUsages as U};

pub const BATCH: usize = 64;
const PASSES: [&str; 11] = ["shrink", "patches", "spread", "tally", "median", "blur_h", "blur_v", "finish", "bend_a", "bend_b", "bend_c"];
const ROUNDS: u32 = 3;
const BEND: (u32, u32) = (5, 5);

/// The parameter blocks and the order of work: (pass, block, size of the grid). The browser page uses the same order.
pub fn plan(w: u32, h: u32) -> (Vec<u32>, Vec<(usize, u32, [u32; 2])>, u32) {
    let lv: Vec<(u32, u32)> = [4u32, 8, 16].iter().map(|k| (w / k, h / k)).filter(|l| l.0 >= 8 && l.1 >= 8).collect();
    let size: u32 = lv.iter().map(|l| l.0 * l.1).sum();
    let (mut par, mut st) = (vec![], vec![]);
    let add = |par: &mut Vec<u32>, b: [u32; 12]| {
        par.extend(b);
        par.resize(par.len().next_multiple_of(64), 0);
        (par.len() / 64 - 1) as u32
    };
    let off: Vec<u32> = lv
        .iter()
        .scan(0, |a, l| {
            let o = *a;
            *a += l.0 * l.1;
            Some(o)
        })
        .collect();
    for (i, l) in lv.iter().enumerate() {
        let b = add(&mut par, [w, h, l.0, l.1, off[i], size, 0, 0, 0, 0, 0, 0]);
        st.push((0, b, [l.0.div_ceil(8), l.1.div_ceil(8)]));
    }
    let mut last = (0, 0);
    for (i, l) in lv.iter().enumerate().rev() {
        let g = ((l.0 - 8).div_ceil(4) + 1, (l.1 - 8).div_ceil(4) + 1);
        assert!(g.0 * g.1 <= 256);
        for r in 0..ROUNDS {
            let b = add(
                &mut par,
                [
                    w,
                    h,
                    l.0,
                    l.1,
                    off[i],
                    size,
                    last.0,
                    last.1,
                    g.0,
                    g.1,
                    r % 2,
                    if r == 0 {
                        1
                    } else if r == ROUNDS - 1 {
                        2
                    } else {
                        0
                    },
                ],
            );
            st.push((1, b, [g.0.div_ceil(4), g.1.div_ceil(4)]));
        }
        let b = add(&mut par, [w, h, l.0, l.1, off[i], size, 0, 0, g.0, g.1, ROUNDS % 2, 0]);
        st.push((2, b, [l.0.div_ceil(8), l.1.div_ceil(8)]));
        last = *l;
        let odd = add(&mut par, [w, h, l.0, l.1, off[i], size, 0, 0, g.0, g.1, ROUNDS % 2, 1]);
        let g8 = [l.0.div_ceil(8), l.1.div_ceil(8)];
        if BEND.0 > 0 {
            st.push((8, b, g8));
        }
        for _ in 0..BEND.0 {
            st.push((9, b, g8));
            for _ in 0..BEND.1 {
                st.push((10, b, g8));
                st.push((10, odd, g8));
            }
        }
        if i == 0 {
            for k in 3..8 {
                st.push((
                    k,
                    b,
                    if k == 4 {
                        [1, 1]
                    } else if k == 7 {
                        [w.div_ceil(16), h.div_ceil(8)]
                    } else {
                        [l.0.div_ceil(8), l.1.div_ceil(8)]
                    },
                ));
            }
        }
    }
    (par, st, size)
}

/// Motion of many pairs, packed to 1/128 pixel
pub struct Flows {
    pub buf: Buf,
    pub at: HashMap<(u32, u32), u32>,
}
pub struct Flow {
    pipe: Vec<wgpu::ComputePipeline>,
    bl: wgpu::BindGroupLayout,
    par: wgpu::Buffer,
    tmp: Vec<Buf>,
    steps: Vec<(usize, u32, [u32; 2])>,
    size: usize,
    w: usize,
    h: usize,
    levels: RefCell<Option<(usize, Buf)>>,
}
const PACK: K = K("pack", "F:r2 O:wu", "at", "let q = vec2i(round(clamp(F[z * N + i], vec2f(-250.0), vec2f(250.0)) * 128.0)); O[(p.at + z) * N + i] = (u32(q.x) & 0xffffu) | (u32(q.y) << 16u);");

impl Flow {
    pub fn new(g: &Gpu, w: usize, h: usize) -> Self {
        let dev = &g.dev;
        let cells = (w / 4) * (h / 4);
        let src = include_str!("flow.wgsl").replace("CELLS = 3600u", &format!("CELLS = {cells}u"));
        let sh = dev.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(src.into()) });
        let ent: Vec<_> = (0..9u32)
            .map(|b| wgpu::BindGroupLayoutEntry {
                binding: b,
                visibility: wgpu::ShaderStages::COMPUTE,
                count: None,
                ty: wgpu::BindingType::Buffer {
                    ty: if b == 0 { wgpu::BufferBindingType::Uniform } else { wgpu::BufferBindingType::Storage { read_only: b < 3 } },
                    has_dynamic_offset: b == 0,
                    min_binding_size: None,
                },
            })
            .collect();
        let bl = dev.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &ent });
        let pl = dev.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&bl)],
            ..Default::default()
        });
        let pipe = PASSES
            .iter()
            .map(|e| {
                dev.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(e),
                    layout: Some(&pl),
                    module: &sh,
                    entry_point: Some(e),
                    compilation_options: Default::default(),
                    cache: None,
                })
            })
            .collect();
        let (par, steps, size) = plan(w as u32, h as u32);
        let par = dev.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&par),
            usage: U::UNIFORM,
        });
        let tmp = [BATCH * cells * 8, BATCH * 512 * 16, BATCH * cells * 48, BATCH * 4098 * 4, BATCH * w * h * 8]
            .iter()
            .map(|&s| g.buf(s))
            .collect::<Vec<_>>();
        g.run(&crate::gpu::ZERO, [1 << 18, 2, 1], &[&tmp[3]], &[(BATCH * 4098) as u32]);
        Self { pipe, bl, par, tmp, steps, size: size as usize, w, h, levels: Default::default() }
    }
    /// for pictures with width and height swapped; shares its working space with this one
    pub fn flipped(&self, g: &Gpu) -> Self {
        let (w, h) = (self.h, self.w);
        let (par, steps, size) = plan(w as u32, h as u32);
        let par = g.dev.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&par),
            usage: U::UNIFORM,
        });
        Self {
            pipe: self.pipe.clone(),
            bl: self.bl.clone(),
            par,
            tmp: self.tmp.clone(),
            steps,
            size: size as usize,
            w,
            h,
            levels: Default::default(),
        }
    }
    /// s: picture and confidence of every frame, interleaved
    pub fn run(&self, g: &Gpu, s: &Buf, nf: usize, pairs: &[(u32, u32)]) -> Flows {
        let out = g.buf(pairs.len().max(1) * self.w * self.h * 4);
        self.put(g, s, nf, pairs, &out, 0, true);
        Flows { buf: out, at: pairs.iter().enumerate().map(|(i, &p)| (p, i as u32)).collect() }
    }
    /// the same into place `base` of a larger buffer.  new: s has changed since the last call
    pub fn put(&self, g: &Gpu, s: &Buf, nf: usize, pairs: &[(u32, u32)], out: &Buf, base: usize, new: bool) {
        let mut lv = self.levels.borrow_mut();
        if lv.as_ref().is_none_or(|l| l.0 != nf) {
            assert!(new);
            *lv = Some((nf, g.buf(nf * self.size * 8)));
        }
        let lv = &lv.as_ref().unwrap().1;
        for (i, c) in pairs.chunks(BATCH).enumerate() {
            let q = g.load(&c.iter().map(|p| [p.0, p.1]).collect::<Vec<_>>());
            let t = &self.tmp;
            let bufs = [s, &q, lv, &t[0], &t[1], &t[2], &t[3], &t[4]];
            let mut be = vec![wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &self.par,
                    offset: 0,
                    size: std::num::NonZeroU64::new(48),
                }),
            }];
            for (i, b) in bufs.iter().enumerate() {
                be.push(wgpu::BindGroupEntry { binding: i as u32 + 1, resource: b.as_entire_binding() });
            }
            let bg = g.dev.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.bl, entries: &be });
            g.pass(self.steps.len(), |p| {
                for &(k, b, d) in &self.steps {
                    if k == 0 && (i > 0 || !new) {
                        continue;
                    }
                    p.set_pipeline(&self.pipe[k]);
                    p.set_bind_group(0, &bg, &[b * 256]);
                    p.dispatch_workgroups(d[0], d[1], if k == 0 { nf } else { c.len() } as u32);
                }
            });
            g.run(&PACK, [self.w, self.h, c.len()], &[&t[4], out], &[(base + i * BATCH) as u32]);
            if i % 4 == 3 {
                g.flush();
            }
        }
    }
}
