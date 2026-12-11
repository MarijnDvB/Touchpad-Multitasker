//! Precision touchpad contacts: assembling frames from HID reports and
//! normalising coordinates. Pure: no Win32.
//!
//! The raw field values are read with `HidP_*` (see `touchpad.rs`); this module
//! turns per-report slot values into complete frames. In hybrid mode a device
//! sends one frame as several reports: the first carries the total
//! `Contact Count`, the following ones carry 0.

/// One contact slot as read from a report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawContact {
    pub id: u32,
    /// Finger touches the surface.
    pub tip: bool,
    pub x: i32,
    pub y: i32,
}

/// Logical range of an axis (from the HID value caps).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AxisRange {
    pub min: i32,
    pub max: i32,
}

impl AxisRange {
    fn span(&self) -> f64 {
        (self.max - self.min).max(1) as f64
    }
}

/// A finger on the touchpad. Both coordinates are in units of the pad height
/// (y in 0..1, x in 0..width/height), so distances are the same in both
/// directions whatever the pad's aspect ratio or resolution.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Contact {
    pub id: u32,
    pub x: f64,
    pub y: f64,
}

pub fn normalize(c: &RawContact, x: AxisRange, y: AxisRange) -> Contact {
    // Logical units are (nearly always) the same size on both axes, so scaling
    // both by the y span keeps the geometry isotropic.
    Contact {
        id: c.id,
        x: (c.x - x.min) as f64 / y.span(),
        y: (c.y - y.min) as f64 / y.span(),
    }
}

/// Collects report slots into complete frames.
#[derive(Debug, Default)]
pub struct FrameAssembler {
    expected: usize,
    pending: Vec<RawContact>,
}

impl FrameAssembler {
    /// Feeds one report: `slots` are all contact slots in the report (valid or
    /// not), `contact_count` the report's Contact Count. Returns a frame when one
    /// is complete (all contacts, including lifted ones with `tip == false`).
    pub fn push(&mut self, slots: &[RawContact], contact_count: u32) -> Option<Vec<RawContact>> {
        if contact_count > 0 {
            // First report of a new frame; drop an unfinished one.
            self.expected = contact_count as usize;
            self.pending.clear();
        } else if self.expected == 0 {
            // No frame in progress and nothing announced: an empty frame.
            return Some(Vec::new());
        }
        let remaining = self.expected - self.pending.len();
        self.pending
            .extend(slots.iter().take(remaining.min(slots.len())).copied());
        if self.pending.len() >= self.expected {
            self.expected = 0;
            return Some(std::mem::take(&mut self.pending));
        }
        None
    }
}

/// Contacts that touch the surface, normalised.
pub fn touching(frame: &[RawContact], x: AxisRange, y: AxisRange) -> Vec<Contact> {
    frame
        .iter()
        .filter(|c| c.tip)
        .map(|c| normalize(c, x, y))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(id: u32, tip: bool, x: i32, y: i32) -> RawContact {
        RawContact { id, tip, x, y }
    }

    /// A pad that reports 5 slots per report; garbage in unused slots.
    fn report(valid: &[RawContact]) -> Vec<RawContact> {
        let mut v = valid.to_vec();
        while v.len() < 5 {
            v.push(c(99, true, 7777, 7777));
        }
        v
    }

    #[test]
    fn parallel_mode_single_report() {
        let mut a = FrameAssembler::default();
        let f = a
            .push(
                &report(&[c(0, true, 10, 20), c(1, true, 30, 40), c(2, true, 50, 60)]),
                3,
            )
            .unwrap();
        assert_eq!(f.len(), 3);
        assert!(f.iter().all(|x| x.id != 99), "unused slots must be ignored");
    }

    #[test]
    fn hybrid_mode_combines_reports() {
        // 3 contacts, device sends 2 slots per report.
        let mut a = FrameAssembler::default();
        assert_eq!(a.push(&[c(0, true, 1, 1), c(1, true, 2, 2)], 3), None);
        let f = a.push(&[c(2, true, 3, 3), c(9, false, 0, 0)], 0).unwrap();
        assert_eq!(f.iter().map(|x| x.id).collect::<Vec<_>>(), vec![0, 1, 2]);
    }

    #[test]
    fn incomplete_frame_is_dropped_by_next_frame() {
        let mut a = FrameAssembler::default();
        assert_eq!(a.push(&[c(0, true, 1, 1)], 3), None);
        // New frame starts before the old one completed.
        let f = a
            .push(&report(&[c(5, true, 1, 1), c(6, true, 2, 2)]), 2)
            .unwrap();
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].id, 5);
    }

    #[test]
    fn lifted_contacts_are_not_touching() {
        let r = AxisRange { min: 0, max: 1000 };
        let frame = [c(0, true, 500, 500), c(1, false, 600, 600)];
        let t = touching(&frame, r, r);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].id, 0);
    }

    #[test]
    fn normalization_is_isotropic() {
        let x = AxisRange { min: 0, max: 1600 };
        let y = AxisRange { min: 0, max: 1000 };
        let n = normalize(&c(0, true, 1600, 1000), x, y);
        assert!((n.y - 1.0).abs() < 1e-9);
        assert!((n.x - 1.6).abs() < 1e-9);
        // Same physical distance in x and y gives the same normalized distance.
        let a = normalize(&c(0, true, 100, 100), x, y);
        let b = normalize(&c(0, true, 200, 200), x, y);
        assert!(((b.x - a.x) - (b.y - a.y)).abs() < 1e-9);
    }

    #[test]
    fn empty_report_without_frame_is_empty_frame() {
        let mut a = FrameAssembler::default();
        assert_eq!(a.push(&report(&[]), 0), Some(Vec::new()));
    }
}
