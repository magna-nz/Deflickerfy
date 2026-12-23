//! The engine for the Mac app: a few C functions, declared in ../bridge.h.  One engine belongs to one thread at a time.
use deflickerfy::{hdr::ToStandard, Light};
use deflickerfy_engine::Long;
use pollster::block_on;
use std::{ffi::c_void, slice};

pub struct Engine {
    long: Long,
    w: usize,
    h: usize,
}
type Get = extern "C" fn(*mut c_void, usize, *mut usize) -> *const u8;

/// rows of blue, green, red, unused, with a gap after each row
/// # Safety
/// p must point to h rows of `stride` bytes, of which the first 4 w are read.
unsafe fn load(p: *const u8, stride: usize, w: usize, h: usize) -> Vec<u32> {
    let mut o = Vec::with_capacity(w * h);
    for y in 0..h {
        let row = slice::from_raw_parts(p.add(y * stride), 4 * w);
        o.extend((0..w).map(|x| row[4 * x + 2] as u32 | (row[4 * x + 1] as u32) << 8 | (row[4 * x] as u32) << 16));
    }
    o
}

/// # Safety
/// error must hold `room` bytes.
#[no_mangle]
pub unsafe extern "C" fn df_new(w: usize, h: usize, protect: bool, error: *mut u8, room: usize) -> *mut Engine {
    match block_on(Long::new(w, h)) {
        Ok(mut long) => {
            long.protect = protect;
            Box::into_raw(Box::new(Engine { long, w, h }))
        }
        Err(why) => {
            let n = why.len().min(room.saturating_sub(1));
            if room > 0 {
                slice::from_raw_parts_mut(error, n).copy_from_slice(&why.as_bytes()[..n]);
                *error.add(n) = 0;
            }
            std::ptr::null_mut()
        }
    }
}
/// # Safety
/// e must come from df_new and must not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn df_free(e: *mut Engine) {
    drop(Box::from_raw(e));
}
/// # Safety
/// e must come from df_new; bgra must hold a whole frame.
#[no_mangle]
pub unsafe extern "C" fn df_look(e: *mut Engine, bgra: *const u8, stride: usize) {
    let e = &mut *e;
    block_on(e.long.look(&load(bgra, stride, e.w, e.h)));
}
/// # Safety
/// e must come from df_new.
#[no_mangle]
pub unsafe extern "C" fn df_end(e: *mut Engine) {
    block_on((*e).long.end());
}
/// # Safety
/// e must come from df_new.
#[no_mangle]
pub unsafe extern "C" fn df_ready(e: *const Engine) -> usize {
    (*e).long.ready()
}
/// # Safety
/// e must come from df_new.
#[no_mangle]
pub unsafe extern "C" fn df_step(e: *mut Engine) -> bool {
    block_on((*e).long.step())
}
/// # Safety
/// e must come from df_new; get must return whole frames that stay in place until this returns; out must hold a whole frame.
#[no_mangle]
pub unsafe extern "C" fn df_make(e: *mut Engine, i: usize, get: Get, context: *mut c_void, out: *mut u8, stride: usize) -> bool {
    let e = &mut *e;
    let (w, h) = (e.w, e.h);
    let mut was = vec![];
    let made = block_on(e.long.make(i, |k| {
        let mut gap = 0;
        let p = get(context, k, &mut gap);
        let v = load(p, gap, w, h);
        if k == i {
            was = v.clone();
        }
        v
    }));
    for y in 0..h {
        let row = slice::from_raw_parts_mut(out.add(y * stride), 4 * w);
        for (c, v) in row.chunks_mut(4).zip(&made[y * w..]) {
            c.copy_from_slice(&[(v >> 16) as u8, (v >> 8) as u8, *v as u8, 255]);
        }
    }
    let colour = |v: &u32| v & 0xff_ffff;
    !was.iter().map(colour).eq(made.iter().map(colour))
}

/// for HDR video; pq: the PQ kind, not HLG
#[no_mangle]
pub extern "C" fn df_hdr_new(pq: bool) -> *mut ToStandard {
    Box::into_raw(Box::new(ToStandard::new(if pq { Light::Pq } else { Light::Hlg })))
}
/// # Safety
/// t must come from df_hdr_new and must not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn df_hdr_free(t: *mut ToStandard) {
    drop(Box::from_raw(t));
}
/// # Safety
/// t must come from df_hdr_new; both frames must be w x h, the first with 8 bytes a pixel, the second with 4.
#[no_mangle]
pub unsafe extern "C" fn df_hdr_frame(t: *const ToStandard, wide: *const u8, gap: usize, out: *mut u8, stride: usize, w: usize, h: usize) {
    let mut row = Vec::with_capacity(6 * w);
    for y in 0..h {
        row.clear();
        for p in slice::from_raw_parts(wide.add(y * gap), 8 * w).chunks(8) {
            row.extend(&p[..6]);
        }
        for (o, c) in slice::from_raw_parts_mut(out.add(y * stride), 4 * w).chunks_mut(4).zip((*t).frame(&row).chunks(3)) {
            o.copy_from_slice(&[c[2], c[1], c[0], 255]);
        }
    }
}
