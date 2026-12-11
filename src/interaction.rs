//! Hit-testing in the overview, using the same geometry the scene draws.

use crate::render::scene::{close_button_center, search_rect};
use crate::view::View;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    /// Close button of the window with this HWND key.
    Close(isize),
    /// The window itself.
    Window(isize),
    Search,
    Empty,
}

/// What is under screen point (`x`, `y`) on `view` at progress `p`. The close
/// button only counts for the hovered window (it is only visible there).
pub fn hit_test(view: &View, p: f32, x: f32, y: f32, hovered: Option<isize>) -> Hit {
    // Close button of the hovered window first: it sticks out of the window.
    if let Some(key) = hovered {
        if let Some(i) = view
            .items
            .iter()
            .position(|it| it.info.hwnd.0 as isize == key)
        {
            let (r, _) = view.item_rect(i, p);
            let (cx, cy) = close_button_center(r, &view.mx);
            let rad = view.mx.close_r * 1.15;
            if (x - cx).powi(2) + (y - cy).powi(2) <= rad * rad {
                return Hit::Close(key);
            }
        }
    }
    // Topmost first (items are in z-order).
    for (i, it) in view.items.iter().enumerate() {
        if it.presence < 0.5 || it.filtered {
            continue;
        }
        let (r, opacity) = view.item_rect(i, p);
        if opacity > 0.5 && r.contains(x, y) {
            return Hit::Window(it.info.hwnd.0 as isize);
        }
    }
    if view.mx.search_h > 0.0 {
        let o = view.rect();
        let s = search_rect(o.w, &view.mx).offset(o.x, o.y);
        if s.contains(x, y) {
            return Hit::Search;
        }
    }
    Hit::Empty
}
