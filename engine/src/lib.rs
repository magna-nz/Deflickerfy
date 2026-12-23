//! Removes LED flicker and rolling bands from video, on the graphics chip.
//!
//! [`Long`] takes frames one at a time and gives corrected ones back; [`fix`] does a whole clip held in memory.
//! How it works: <https://magna-nz.github.io/Deflickerfy/how-it-works.html>
#![allow(clippy::needless_range_loop, clippy::too_many_arguments, clippy::type_complexity)]
pub mod fine;
pub mod first;
pub mod flow;
pub mod gpu;
pub mod long;
pub mod pipeline;
pub mod prep;
pub mod rhythm;
pub mod slow;
pub use long::Long;

/// The smallest and largest width or height that can be worked on.
pub const SIDES: std::ops::RangeInclusive<usize> = 64..=8192;

/// Three bytes a pixel to one u32 a pixel, as [`Long`] wants them.
pub fn pack(rgb: &[u8]) -> Vec<u32> {
    rgb.chunks_exact(3).map(|c| c[0] as u32 | (c[1] as u32) << 8 | (c[2] as u32) << 16).collect()
}

/// The reverse of [`pack`], added to the end of `to`.
pub fn unpack(v: &[u32], to: &mut Vec<u8>) {
    to.extend(v.iter().flat_map(|v| [*v as u8, (v >> 8) as u8, (v >> 16) as u8]));
}

/// What was found in a clip.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub frames: usize,
    /// frames that came back different
    pub changed: usize,
    /// first frame of every new scene
    pub cuts: Vec<usize>,
}

/// Corrects a clip held in memory: frames of w x h pixels, three bytes each, one after another.
pub fn fix(rgb: &[u8], w: usize, h: usize) -> Result<(Vec<u8>, Report), String> {
    let one = 3 * w * h;
    if !SIDES.contains(&w) || !SIDES.contains(&h) {
        return Err(format!("frames of {w}x{h} are not supported (each side must be {} to {})", SIDES.start(), SIDES.end()));
    }
    if !rgb.len().is_multiple_of(one) {
        return Err(format!("{} bytes is not a whole number of {w}x{h} frames", rgb.len()));
    }
    let n = rgb.len() / one;
    let get = |i: usize| pack(&rgb[i * one..(i + 1) * one]);
    pollster::block_on(async {
        let mut l = Long::new(w, h).await?;
        let (mut out, mut report) = (Vec::with_capacity(rgb.len()), Report { frames: n, ..Default::default() });
        for i in 0..=n {
            if i < n {
                l.look(&get(i)).await
            } else {
                l.end().await
            }
            loop {
                while finished(&out, one) < l.ready().min(n) {
                    let k = finished(&out, one);
                    unpack(&l.make(k, get).await, &mut out);
                    report.changed += (out[k * one..] != rgb[k * one..(k + 1) * one]) as usize;
                }
                if !l.step().await {
                    break;
                }
            }
        }
        report.cuts = l.cuts().to_vec();
        Ok((out, report))
    })
}

fn finished(out: &[u8], one: usize) -> usize {
    out.len() / one
}
