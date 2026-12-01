//! Motion: everything that appears does so with a little overshoot, and the ring
//! spirals out. Animations run once per id, so each opening bumps a counter.

use std::time::Duration;

use gpui_kit::{Animation, ElementId};

/// Overshoots a little, then settles.
pub fn out_back(t: f32) -> f32 {
    let (c1, c3) = (1.45_f32, 2.45_f32);
    1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
}

pub fn out_quint(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(5)
}

pub fn ms(n: u64, easing: impl Fn(f32) -> f32 + 'static) -> Animation {
    Animation::new(Duration::from_millis(n)).with_easing(easing)
}

pub fn id(name: &str, n: u32) -> ElementId {
    ElementId::Name(format!("{name}-{n}").into())
}

#[cfg(test)]
mod tests {
    use super::{out_back, out_quint};

    #[test]
    fn easings_land() {
        assert!(out_back(0.0).abs() < 1e-5 && (out_back(1.0) - 1.0).abs() < 1e-5);
        assert!((0..100).map(|i| out_back(i as f32 / 100.0)).any(|v| v > 1.0), "it overshoots");
        assert!(out_quint(0.0) == 0.0 && out_quint(1.0) == 1.0);
    }
}
