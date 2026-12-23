//! HDR footage to ordinary video: the engine works on 8-bit ordinary light, and most screens show that too.
use crate::probe::Light;

/// Turns 16-bit pixels with wide colours into ordinary 8-bit ones.
pub struct ToStandard {
    /// light for every 1024th stored value; ordinary white is 1
    light: Vec<f32>,
    /// stored value for light from 0 to 1
    store: Vec<u8>,
}

const STEPS: usize = 4096;
/// everything brighter than this is squeezed into what is left up to white
const KNEE: f32 = 0.8;

impl ToStandard {
    pub fn new(kind: Light) -> Self {
        let light = (0..1024).map(|i| stored_to_light(kind, i as f64 / 1023.) as f32).collect();
        let store = (0..=STEPS)
            .map(|i| {
                let l = i as f64 / STEPS as f64;
                let v = if l < 0.018 { 4.5 * l } else { 1.099 * l.powf(0.45) - 0.099 };
                (v * 255.).round() as u8
            })
            .collect();
        Self { light, store }
    }

    /// two bytes a channel in, one byte a channel out
    pub fn frame(&self, wide: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(wide.len() / 2);
        for p in wide.chunks_exact(6) {
            let [r, g, b] = [0, 2, 4].map(|i| self.light[(u16::from_le_bytes([p[i], p[i + 1]]) >> 6) as usize]);
            let to = [1.6605 * r - 0.5876 * g - 0.0728 * b, -0.1246 * r + 1.1329 * g - 0.0083 * b, -0.0182 * r - 0.1006 * g + 1.1187 * b];
            out.extend(to.map(|l| {
                let l = if l > KNEE { KNEE + (1. - KNEE) * (1. - (-(l - KNEE) / (1. - KNEE)).exp()) } else { l.max(0.) };
                self.store[(l * STEPS as f32).round() as usize]
            }));
        }
        out
    }
}

fn stored_to_light(kind: Light, v: f64) -> f64 {
    match kind {
        Light::Standard => v,
        Light::Hlg => {
            let (a, b, c) = (0.17883277, 0.28466892, 0.55991073);
            let l = if v <= 0.5 { v * v / 3. } else { (((v - c) / a).exp() + b) / 12. };
            l / 0.2650 // 75% of the scale is ordinary white
        }
        Light::Pq => {
            let (m1, m2, c1, c2, c3) = (0.1593017578125, 78.84375, 0.8359375, 18.8515625, 18.6875);
            let p = v.powf(1. / m2);
            10000. * ((p - c1).max(0.) / (c2 - c3 * p)).powf(1. / m1) / 203.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grey(kind: Light, v: f64) -> u8 {
        let p = ((v * 65535.) as u16).to_le_bytes();
        let o = ToStandard::new(kind).frame(&[p[0], p[1], p[0], p[1], p[0], p[1]]);
        assert!(o[0].abs_diff(o[1]) <= 1 && o[1].abs_diff(o[2]) <= 1, "grey stays grey: {o:?}");
        o[1]
    }

    #[test]
    fn black_white_and_order() {
        for (kind, white) in [(Light::Hlg, 0.75), (Light::Pq, 0.5807)] {
            assert_eq!(grey(kind, 0.), 0);
            assert!((225..=250).contains(&grey(kind, white)), "{kind:?} {}", grey(kind, white));
            assert!(grey(kind, 1.) >= 250);
            let v: Vec<_> = (0..=20).map(|i| grey(kind, i as f64 / 20.)).collect();
            assert!(v.windows(2).all(|p| p[0] <= p[1]), "{v:?}");
        }
    }
}
