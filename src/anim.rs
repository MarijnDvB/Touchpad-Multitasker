//! Spring physics, interpolation and easing. Pure: no Win32.

use crate::layout::Rect;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringParams {
    pub stiffness: f64,
    pub damping: f64,
}

/// A 1D damped spring: position + velocity, driven toward a target.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Spring {
    pub x: f64,
    pub v: f64,
}

/// Largest integration step; smaller steps keep stiff springs stable.
const MAX_STEP: f64 = 1.0 / 480.0;

impl Spring {
    pub fn new(x: f64, v: f64) -> Self {
        Self { x, v }
    }

    /// Advances the spring by `dt` seconds toward `target` (semi-implicit Euler with
    /// fixed sub-steps, so the result does not depend on the frame rate).
    pub fn step(&mut self, target: f64, p: SpringParams, dt: f64) {
        let mut left = dt.clamp(0.0, 0.25);
        while left > 0.0 {
            let h = left.min(MAX_STEP);
            let a = -p.stiffness * (self.x - target) - p.damping * self.v;
            self.v += a * h;
            self.x += self.v * h;
            left -= h;
        }
    }

    /// True when the spring is visually at rest at `target`.
    pub fn settled(&self, target: f64) -> bool {
        (self.x - target).abs() < 5e-4 && self.v.abs() < 5e-3
    }
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn lerp_rect(a: Rect, b: Rect, t: f32) -> Rect {
    Rect::new(
        lerp(a.x, b.x, t),
        lerp(a.y, b.y, t),
        lerp(a.w, b.w, t),
        lerp(a.h, b.h, t),
    )
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Frame-rate independent exponential approach of `current` toward `target`;
/// `rate` is in 1/seconds (higher is faster).
pub fn approach(current: f32, target: f32, rate: f32, dt: f32) -> f32 {
    let k = 1.0 - (-rate * dt.max(0.0)).exp();
    let next = current + (target - current) * k;
    if (next - target).abs() < 1e-3 {
        target
    } else {
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: SpringParams = SpringParams {
        stiffness: 420.0,
        damping: 41.0,
    };

    fn run(mut s: Spring, target: f64, secs: f64, fps: f64) -> Spring {
        let dt = 1.0 / fps;
        let mut t = 0.0;
        while t < secs {
            s.step(target, P, dt);
            t += dt;
        }
        s
    }

    #[test]
    fn spring_settles_at_target() {
        let s = run(Spring::new(0.0, 0.0), 1.0, 1.5, 60.0);
        assert!(s.settled(1.0), "{s:?}");
    }

    #[test]
    fn spring_is_frame_rate_independent() {
        let a = run(Spring::new(0.2, 0.0), 1.0, 0.1, 60.0);
        let b = run(Spring::new(0.2, 0.0), 1.0, 0.1, 240.0);
        assert!((a.x - b.x).abs() < 0.01, "{} vs {}", a.x, b.x);
    }

    #[test]
    fn spring_keeps_initial_velocity() {
        // A fast flick upward continues upward before being pulled back to 0.
        let mut s = Spring::new(0.4, 5.0);
        s.step(0.0, P, 1.0 / 120.0);
        assert!(s.x > 0.4);
    }

    #[test]
    fn near_critical_damping_barely_overshoots() {
        let mut s = Spring::new(0.0, 0.0);
        let mut max: f64 = 0.0;
        for _ in 0..300 {
            s.step(1.0, P, 1.0 / 120.0);
            max = max.max(s.x);
        }
        assert!(max < 1.01, "overshoot {max}");
    }

    #[test]
    fn lerp_rect_endpoints() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(100.0, 50.0, 20.0, 40.0);
        assert_eq!(lerp_rect(a, b, 0.0), a);
        assert_eq!(lerp_rect(a, b, 1.0), b);
        assert_eq!(lerp_rect(a, b, 0.5), Rect::new(50.0, 25.0, 15.0, 25.0));
    }

    #[test]
    fn easing_bounds() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert_eq!(smoothstep(0.0, 1.0, -1.0), 0.0);
        assert_eq!(smoothstep(0.0, 1.0, 2.0), 1.0);
    }

    #[test]
    fn approach_converges() {
        let mut v = 0.0;
        for _ in 0..120 {
            v = approach(v, 1.0, 20.0, 1.0 / 60.0);
        }
        assert_eq!(v, 1.0);
    }
}
