//! GNOME-style overview layout. Pure: no Win32.
//!
//! Windows are split into rows. Every window gets the same scale factor, so the
//! relative sizes stay intact. The number of rows that gives the largest common
//! scale wins. Windows are never scaled up.

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w * 0.5, self.y + self.h * 0.5)
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.right() && py >= self.y && py < self.bottom()
    }
    pub fn intersects(&self, o: &Rect) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }
    pub fn offset(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.w, self.h)
    }
    pub fn inset(&self, d: f32) -> Rect {
        Rect::new(
            self.x + d,
            self.y + d,
            (self.w - 2.0 * d).max(0.0),
            (self.h - 2.0 * d).max(0.0),
        )
    }
    /// Scales the rect around its center.
    pub fn scale_centered(&self, s: f32) -> Rect {
        let (cx, cy) = self.center();
        let (w, h) = (self.w * s, self.h * s);
        Rect::new(cx - w * 0.5, cy - h * 0.5, w, h)
    }
    /// Largest rect with the aspect ratio `aspect` (w/h) centered inside `self`.
    pub fn fit_aspect(&self, aspect: f32) -> Rect {
        if aspect <= 0.0 || self.h <= 0.0 {
            return *self;
        }
        let (w, h) = if self.w / self.h > aspect {
            (self.h * aspect, self.h)
        } else {
            (self.w, self.w / aspect)
        };
        let (cx, cy) = self.center();
        Rect::new(cx - w * 0.5, cy - h * 0.5, w, h)
    }
}

/// Result of a layout pass: target rects in input order plus the shared scale.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub rects: Vec<Rect>,
    pub scale: f32,
}

/// Computes target rects for `windows` inside `area`. `spacing` is the gap between
/// windows and between rows (pixels, not scaled).
#[cfg(test)]
pub fn layout(windows: &[Rect], area: Rect, spacing: f32) -> Layout {
    layout_with_gaps(windows, area, spacing, spacing)
}

/// Like [`layout`] with separate horizontal (`gap_x`) and vertical (`gap_y`) gaps.
pub fn layout_with_gaps(windows: &[Rect], area: Rect, gap_x: f32, gap_y: f32) -> Layout {
    let n = windows.len();
    if n == 0 || area.w <= 0.0 || area.h <= 0.0 {
        return Layout {
            rects: windows.to_vec(),
            scale: 1.0,
        };
    }
    // Guard against degenerate sizes.
    let sizes: Vec<(f32, f32)> = windows
        .iter()
        .map(|r| (r.w.max(1.0), r.h.max(1.0)))
        .collect();

    // Order by current position: first y, then x, so windows travel roughly toward
    // where they already are.
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| {
        let (ax, ay) = windows[a].center();
        let (bx, by) = windows[b].center();
        ay.total_cmp(&by).then(ax.total_cmp(&bx))
    });

    let mut best: Option<(f32, Vec<Vec<usize>>)> = None;
    for row_count in 1..=n {
        let Some(rows) = split_rows(&order, &sizes, windows, row_count, area, gap_x, gap_y) else {
            continue;
        };
        let scale = rows_scale(&rows, &sizes, area, gap_x, gap_y);
        // Prefer fewer rows on (near) ties: calmer layout.
        if best.as_ref().is_none_or(|(s, _)| scale > *s + 1e-4) {
            best = Some((scale, rows));
        }
        // Once all windows are at their natural size, more rows cannot help.
        if scale >= 1.0 {
            break;
        }
    }
    let (scale, rows) = best.expect("n > 0 yields at least one layout");

    let mut rects = vec![Rect::default(); n];
    let row_heights: Vec<f32> = rows
        .iter()
        .map(|row| row.iter().map(|&i| sizes[i].1).fold(0.0, f32::max) * scale)
        .collect();
    let total_h = row_heights.iter().sum::<f32>() + gap_y * (rows.len() as f32 - 1.0);
    let mut y = area.y + (area.h - total_h) * 0.5;
    for (row, row_h) in rows.iter().zip(&row_heights) {
        let row_w =
            row.iter().map(|&i| sizes[i].0 * scale).sum::<f32>() + gap_x * (row.len() as f32 - 1.0);
        let mut x = area.x + (area.w - row_w) * 0.5;
        for &i in row {
            let (w, h) = (sizes[i].0 * scale, sizes[i].1 * scale);
            rects[i] = Rect::new(x, y + (row_h - h) * 0.5, w, h);
            x += w + gap_x;
        }
        y += row_h + gap_y;
    }
    Layout { rects, scale }
}

/// Splits the position-ordered windows into `row_count` contiguous rows: first by
/// roughly equal total width, then refined by moving windows across row borders as
/// long as that increases the common scale. Each row is then ordered by x. `None`
/// if a row would be empty.
fn split_rows(
    order: &[usize],
    sizes: &[(f32, f32)],
    windows: &[Rect],
    row_count: usize,
    area: Rect,
    gap_x: f32,
    gap_y: f32,
) -> Option<Vec<Vec<usize>>> {
    let total: f32 = order.iter().map(|&i| sizes[i].0).sum();
    let mut counts = vec![0usize; row_count];
    let mut acc = 0.0;
    for &i in order {
        let mid = acc + sizes[i].0 * 0.5;
        let r = ((mid / total) * row_count as f32).floor() as usize;
        counts[r.min(row_count - 1)] += 1;
        acc += sizes[i].0;
    }
    if counts.contains(&0) {
        return None;
    }
    let build = |counts: &[usize]| -> Vec<Vec<usize>> {
        let mut start = 0;
        counts
            .iter()
            .map(|&c| {
                let row = order[start..start + c].to_vec();
                start += c;
                row
            })
            .collect()
    };
    let mut best = rows_scale(&build(&counts), sizes, area, gap_x, gap_y);
    // Hill-climb on the row borders; bounded, n is small.
    for _ in 0..64 {
        let mut improved = false;
        for b in 0..row_count - 1 {
            for (from, to) in [(b, b + 1), (b + 1, b)] {
                if counts[from] <= 1 {
                    continue;
                }
                counts[from] -= 1;
                counts[to] += 1;
                let s = rows_scale(&build(&counts), sizes, area, gap_x, gap_y);
                if s > best + 1e-5 {
                    best = s;
                    improved = true;
                } else {
                    counts[from] += 1;
                    counts[to] -= 1;
                }
            }
        }
        if !improved {
            break;
        }
    }
    let mut rows = build(&counts);
    for row in &mut rows {
        row.sort_by(|&a, &b| windows[a].center().0.total_cmp(&windows[b].center().0));
    }
    Some(rows)
}

fn rows_scale(
    rows: &[Vec<usize>],
    sizes: &[(f32, f32)],
    area: Rect,
    gap_x: f32,
    gap_y: f32,
) -> f32 {
    let mut scale: f32 = 1.0;
    let mut total_h = 0.0;
    for row in rows {
        let w: f32 = row.iter().map(|&i| sizes[i].0).sum();
        let avail = (area.w - gap_x * (row.len() as f32 - 1.0)).max(1.0);
        scale = scale.min(avail / w);
        total_h += row.iter().map(|&i| sizes[i].1).fold(0.0, f32::max);
    }
    let avail_h = (area.h - gap_y * (rows.len() as f32 - 1.0)).max(1.0);
    scale.min(avail_h / total_h)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(50.0, 40.0, 1820.0, 960.0);
    const EPS: f32 = 0.01;

    fn check_invariants(input: &[Rect], out: &Layout, area: Rect) {
        assert_eq!(out.rects.len(), input.len());
        assert!(out.scale <= 1.0 + EPS, "scale {} > 1", out.scale);
        assert!(out.scale > 0.0);
        for (i, r) in out.rects.iter().enumerate() {
            assert!(
                r.x >= area.x - EPS && r.y >= area.y - EPS,
                "{i} outside: {r:?}"
            );
            assert!(r.right() <= area.right() + EPS, "{i} outside: {r:?}");
            assert!(r.bottom() <= area.bottom() + EPS, "{i} outside: {r:?}");
            // Same scale for everyone: relative sizes intact.
            assert!((r.w - input[i].w * out.scale).abs() < 0.05, "{i} width");
            assert!((r.h - input[i].h * out.scale).abs() < 0.05, "{i} height");
            for (j, o) in out.rects.iter().enumerate().skip(i + 1) {
                assert!(!r.inset(EPS).intersects(&o.inset(EPS)), "{i} overlaps {j}");
            }
        }
    }

    #[test]
    fn empty() {
        assert!(layout(&[], AREA, 32.0).rects.is_empty());
    }

    #[test]
    fn single_window_is_centered_and_not_upscaled() {
        let input = [Rect::new(100.0, 100.0, 800.0, 600.0)];
        let out = layout(&input, AREA, 32.0);
        check_invariants(&input, &out, AREA);
        assert_eq!(out.scale, 1.0);
        let (cx, cy) = out.rects[0].center();
        let (ax, ay) = AREA.center();
        assert!((cx - ax).abs() < EPS && (cy - ay).abs() < EPS);
    }

    #[test]
    fn single_maximized_window_is_scaled_down() {
        let input = [Rect::new(0.0, 0.0, 1920.0, 1032.0)];
        let out = layout(&input, AREA, 32.0);
        check_invariants(&input, &out, AREA);
        assert!(out.scale < 1.0);
    }

    #[test]
    fn many_windows() {
        let input: Vec<Rect> = (0..23)
            .map(|i| {
                let f = i as f32;
                Rect::new(
                    (f * 137.0) % 1500.0,
                    (f * 71.0) % 700.0,
                    400.0 + (f * 53.0) % 900.0,
                    300.0 + (f * 31.0) % 600.0,
                )
            })
            .collect();
        let out = layout(&input, AREA, 32.0);
        check_invariants(&input, &out, AREA);
        // More than one row is needed for this many windows.
        let rows: std::collections::BTreeSet<i32> =
            out.rects.iter().map(|r| r.center().1 as i32 / 10).collect();
        assert!(rows.len() > 1);
    }

    #[test]
    fn extreme_wide_and_tall_windows() {
        let input = [
            Rect::new(0.0, 0.0, 5000.0, 80.0),
            Rect::new(10.0, 10.0, 60.0, 3000.0),
            Rect::new(300.0, 200.0, 800.0, 600.0),
            Rect::new(900.0, 400.0, 1.0, 1.0),
        ];
        let out = layout(&input, AREA, 32.0);
        check_invariants(&input, &out, AREA);
    }

    #[test]
    fn identical_positions_do_not_overlap() {
        let input = vec![Rect::new(0.0, 0.0, 1920.0, 1032.0); 7];
        let out = layout(&input, AREA, 24.0);
        check_invariants(&input, &out, AREA);
    }

    #[test]
    fn order_follows_current_position() {
        // Left window stays left, right window stays right.
        let input = [
            Rect::new(1000.0, 100.0, 700.0, 500.0),
            Rect::new(0.0, 120.0, 700.0, 500.0),
        ];
        let out = layout(&input, AREA, 32.0);
        check_invariants(&input, &out, AREA);
        assert!(out.rects[1].x < out.rects[0].x);
    }

    #[test]
    fn fit_aspect_keeps_ratio() {
        let r = Rect::new(0.0, 0.0, 400.0, 100.0).fit_aspect(2.0);
        assert!((r.w / r.h - 2.0).abs() < EPS);
        assert!((r.h - 100.0).abs() < EPS);
    }
}
