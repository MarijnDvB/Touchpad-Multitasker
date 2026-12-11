//! Swipe gesture state machine: fingers -> progress (0..1) + velocity -> open or
//! close. Pure: no Win32.

use crate::input::hid::Contact;
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GestureConfig {
    /// Exact number of fingers.
    pub fingers: usize,
    /// Vertical travel (pad heights) for a full 0 -> 1.
    pub distance: f64,
    /// Travel (pad heights) before the gesture starts.
    pub threshold: f64,
    /// Release speed (progress/s) that counts as a flick.
    pub flick_velocity: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GestureEvent {
    /// The right number of fingers touched down: get ready (windows, captures).
    FingersDown,
    /// Vertical movement passed the threshold; progress starts at `base`.
    Begin {
        base: f64,
    },
    Update {
        progress: f64,
    },
    /// Fingers lifted: animate to `open` from `progress` with `velocity`.
    End {
        progress: f64,
        velocity: f64,
        open: bool,
    },
    /// The touch was not our gesture (other finger count, sideways, wrong way).
    Cancel,
}

#[derive(Debug, Clone, PartialEq)]
enum State {
    Idle,
    /// N fingers down, waiting for movement past the threshold.
    Pending {
        x: f64,
        y: f64,
    },
    Tracking {
        anchor_y: f64,
        base: f64,
    },
    /// Not ours; wait until the finger count changes.
    Ignored,
}

/// Progress samples kept for the release velocity.
const VELOCITY_WINDOW: f64 = 0.08;

pub struct Gesture {
    cfg: GestureConfig,
    state: State,
    history: VecDeque<(f64, f64)>,
    last_count: usize,
}

fn centroid(c: &[Contact]) -> (f64, f64) {
    let n = c.len().max(1) as f64;
    let (sx, sy) = c.iter().fold((0.0, 0.0), |(x, y), k| (x + k.x, y + k.y));
    (sx / n, sy / n)
}

impl Gesture {
    pub fn new(cfg: GestureConfig) -> Self {
        Self {
            cfg,
            state: State::Idle,
            history: VecDeque::new(),
            last_count: 0,
        }
    }

    pub fn set_config(&mut self, cfg: GestureConfig) {
        self.cfg = cfg;
    }

    #[cfg(test)]
    pub fn is_tracking(&self) -> bool {
        matches!(self.state, State::Tracking { .. })
    }

    pub fn state_name(&self) -> &'static str {
        match self.state {
            State::Idle => "idle",
            State::Pending { .. } => "pending",
            State::Tracking { .. } => "tracking",
            State::Ignored => "ignored",
        }
    }

    /// Feeds a frame of touching contacts at time `t` (seconds). `is_open` says
    /// whether the overview is currently open (then the gesture closes it).
    pub fn on_frame(
        &mut self,
        contacts: &[Contact],
        t: f64,
        is_open: bool,
    ) -> Option<GestureEvent> {
        let n = contacts.len();
        let right_count = n == self.cfg.fingers;
        let count_changed = n != std::mem::replace(&mut self.last_count, n);
        match self.state.clone() {
            State::Idle => {
                if right_count {
                    let (x, y) = centroid(contacts);
                    self.state = State::Pending { x, y };
                    return Some(GestureEvent::FingersDown);
                }
                if n > 0 {
                    self.state = State::Ignored;
                }
                None
            }
            State::Ignored => {
                if n == 0 {
                    self.state = State::Idle;
                } else if right_count && count_changed {
                    // E.g. a fourth finger lifted: treat as a fresh start.
                    let (x, y) = centroid(contacts);
                    self.state = State::Pending { x, y };
                    return Some(GestureEvent::FingersDown);
                }
                None
            }
            State::Pending { x, y } => {
                if !right_count {
                    self.state = if n == 0 { State::Idle } else { State::Ignored };
                    return Some(GestureEvent::Cancel);
                }
                let (cx, cy) = centroid(contacts);
                let (dx, dy) = (cx - x, cy - y);
                if dx.abs() > self.cfg.threshold && dx.abs() > dy.abs() {
                    self.state = State::Ignored;
                    return Some(GestureEvent::Cancel);
                }
                if dy.abs() > self.cfg.threshold && dy.abs() >= dx.abs() {
                    let up = dy < 0.0;
                    // Up opens, down closes; the other direction has nothing to do.
                    if up == is_open {
                        self.state = State::Ignored;
                        return Some(GestureEvent::Cancel);
                    }
                    let base = if is_open { 1.0 } else { 0.0 };
                    // Anchor at the current position: no jump at the start.
                    self.state = State::Tracking { anchor_y: cy, base };
                    self.history.clear();
                    self.history.push_back((t, base));
                    return Some(GestureEvent::Begin { base });
                }
                None
            }
            State::Tracking { anchor_y, base } => {
                if !right_count {
                    self.state = if n == 0 { State::Idle } else { State::Ignored };
                    return Some(self.release(t));
                }
                let (_, cy) = centroid(contacts);
                let progress = (base + (anchor_y - cy) / self.cfg.distance).clamp(0.0, 1.0);
                self.history.push_back((t, progress));
                while self.history.len() > 2
                    && self
                        .history
                        .front()
                        .is_some_and(|&(t0, _)| t - t0 > VELOCITY_WINDOW)
                {
                    self.history.pop_front();
                }
                Some(GestureEvent::Update { progress })
            }
        }
    }

    fn release(&mut self, t: f64) -> GestureEvent {
        let progress = self.history.back().map_or(0.0, |&(_, p)| p);
        let velocity = match (self.history.front(), self.history.back()) {
            (Some(&(t0, p0)), Some(&(t1, p1))) if t1 - t0 > 1e-3 && t - t1 < 0.1 => {
                (p1 - p0) / (t1 - t0)
            }
            _ => 0.0,
        };
        let open = if velocity > self.cfg.flick_velocity {
            true
        } else if velocity < -self.cfg.flick_velocity {
            false
        } else {
            progress > 0.5
        };
        self.history.clear();
        GestureEvent::End {
            progress,
            velocity,
            open,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CFG: GestureConfig = GestureConfig {
        fingers: 3,
        distance: 0.35,
        threshold: 0.025,
        flick_velocity: 1.6,
    };

    fn fingers(n: usize, y: f64) -> Vec<Contact> {
        (0..n)
            .map(|i| Contact {
                id: i as u32,
                x: 0.5 + i as f64 * 0.1,
                y,
            })
            .collect()
    }

    /// Runs a vertical swipe from y0 to y1 in `steps` frames of 8 ms, then lifts.
    fn swipe(g: &mut Gesture, y0: f64, y1: f64, steps: usize, open: bool) -> Vec<GestureEvent> {
        let mut ev = Vec::new();
        let mut t = 0.0;
        for i in 0..=steps {
            let y = y0 + (y1 - y0) * i as f64 / steps as f64;
            ev.extend(g.on_frame(&fingers(3, y), t, open));
            t += 0.008;
        }
        ev.extend(g.on_frame(&[], t, open));
        ev
    }

    #[test]
    fn slow_long_swipe_up_opens() {
        let mut g = Gesture::new(CFG);
        let ev = swipe(&mut g, 0.8, 0.3, 120, false);
        assert_eq!(ev[0], GestureEvent::FingersDown);
        assert!(matches!(ev[1], GestureEvent::Begin { base } if base == 0.0));
        match ev.last().unwrap() {
            GestureEvent::End { open, progress, .. } => {
                assert!(*open);
                assert!(*progress > 0.9);
            }
            e => panic!("unexpected {e:?}"),
        }
    }

    #[test]
    fn progress_follows_fingers_linearly() {
        let mut g = Gesture::new(CFG);
        g.on_frame(&fingers(3, 0.8), 0.0, false);
        g.on_frame(&fingers(3, 0.77), 0.01, false); // passes threshold, anchors here
        let e = g.on_frame(&fingers(3, 0.77 - 0.35 / 2.0), 0.02, false);
        match e {
            Some(GestureEvent::Update { progress }) => assert!((progress - 0.5).abs() < 1e-6),
            e => panic!("unexpected {e:?}"),
        }
    }

    #[test]
    fn short_slow_swipe_falls_back_closed() {
        let mut g = Gesture::new(CFG);
        // About 30% of the distance, slowly (over a second).
        let ev = swipe(&mut g, 0.8, 0.67, 125, false);
        assert!(matches!(
            ev.last(),
            Some(GestureEvent::End { open: false, .. })
        ));
    }

    #[test]
    fn short_fast_flick_opens() {
        let mut g = Gesture::new(CFG);
        // 30% of the distance in ~50 ms.
        let ev = swipe(&mut g, 0.8, 0.67, 6, false);
        match ev.last() {
            Some(GestureEvent::End { open, velocity, .. }) => {
                assert!(*open, "velocity {velocity}");
                assert!(*velocity > CFG.flick_velocity);
            }
            e => panic!("unexpected {e:?}"),
        }
    }

    #[test]
    fn swipe_down_closes_when_open() {
        let mut g = Gesture::new(CFG);
        let ev = swipe(&mut g, 0.3, 0.8, 60, true);
        assert!(matches!(ev[1], GestureEvent::Begin { base } if base == 1.0));
        assert!(matches!(
            ev.last(),
            Some(GestureEvent::End { open: false, .. })
        ));
    }

    #[test]
    fn swipe_down_when_closed_is_ignored() {
        let mut g = Gesture::new(CFG);
        let ev = swipe(&mut g, 0.3, 0.8, 60, false);
        assert_eq!(ev, vec![GestureEvent::FingersDown, GestureEvent::Cancel]);
    }

    #[test]
    fn two_or_four_fingers_do_nothing() {
        for n in [2, 4] {
            let mut g = Gesture::new(CFG);
            let mut ev = Vec::new();
            for i in 0..50 {
                ev.extend(g.on_frame(&fingers(n, 0.8 - i as f64 * 0.01), i as f64 * 0.01, false));
            }
            assert!(ev.is_empty(), "{n} fingers: {ev:?}");
        }
    }

    #[test]
    fn horizontal_swipe_cancels() {
        let mut g = Gesture::new(CFG);
        g.on_frame(&fingers(3, 0.5), 0.0, false);
        let moved: Vec<Contact> = fingers(3, 0.5)
            .into_iter()
            .map(|mut c| {
                c.x += 0.1;
                c
            })
            .collect();
        assert_eq!(g.on_frame(&moved, 0.01, false), Some(GestureEvent::Cancel));
        assert!(!g.is_tracking());
    }

    #[test]
    fn small_jitter_does_not_start() {
        let mut g = Gesture::new(CFG);
        g.on_frame(&fingers(3, 0.5), 0.0, false);
        assert_eq!(g.on_frame(&fingers(3, 0.49), 0.01, false), None);
        assert_eq!(g.state_name(), "pending");
    }

    #[test]
    fn progress_is_clamped() {
        let mut g = Gesture::new(CFG);
        let ev = swipe(&mut g, 0.95, 0.0, 50, false);
        for e in ev {
            if let GestureEvent::Update { progress } = e {
                assert!((0.0..=1.0).contains(&progress));
            }
        }
    }
}
