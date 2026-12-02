//! When a page's windows present everything again.
//!
//! RemedyUI draws on demand, and a window drawn on the CPU puts only the changed rectangles
//! on its canvas. A browser can still lose what the canvas shows while the page does nothing:
//! Firefox and Chrome re-create the compositor layer when the window moves to another monitor
//! or a tab is dragged into another window, and a GPU reset throws away an accelerated 2D
//! canvas (`contextlost`, `contextrestored`). Nothing in the page changes, so nothing is
//! damaged and the canvas stays blank until something in the app does change.
//!
//! This is the decision, free of the browser so it is tested on any machine: [`Repaint`] is
//! fed disturbances (a focus, a page shown again, a canvas restored) and a periodic reading of
//! where the browser window is ([`Placement`]; a window that moves fires no event), and says
//! when to present everything again. The page's side (`web::repaint`) supplies the events and
//! the readings and does the presenting.

/// How often the browser window's place and pixel ratio are read; a move is seen within it.
pub(crate) const WATCH_EVERY_MS: i32 = 400;

/// How many readings after something happened (once it settled) present everything again:
/// once just after, and once more for a compositor that finishes switching late.
pub(crate) const REPAINTS_AFTER_CHANGE: u8 = 2;

/// Where the browser window is and how it draws. A change means it moved, was resized, or went
/// to a screen with another pixel ratio.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placement {
    /// `window.screenX`.
    pub(crate) x: i32,
    /// `window.screenY`.
    pub(crate) y: i32,
    /// `window.innerWidth`.
    pub(crate) width: i32,
    /// `window.innerHeight`.
    pub(crate) height: i32,
    /// `window.devicePixelRatio`.
    pub(crate) ratio: f64,
}

/// Decides when every window presents all of itself again.
#[derive(Debug, Default)]
pub(crate) struct Repaint {
    last: Option<Placement>,
    owed: u8,
}

impl Repaint {
    /// Something happened that can have cost a canvas its picture. Several in a burst (a tab
    /// shown and focused and restored) owe the same two repaints, not more.
    pub(crate) fn disturbed(&mut self) {
        self.owed = REPAINTS_AFTER_CHANGE;
    }

    /// One reading, with the window's placement (`None` while the page is hidden, when
    /// nothing is read and nothing is presented): whether to present everything again now.
    ///
    /// While the window keeps moving nothing is presented; the repaints come once it stops. A
    /// quiet window with nothing owed costs only the reading.
    pub(crate) fn tick(&mut self, now: Option<Placement>) -> bool {
        let Some(now) = now else { return false };
        let moved = self.last.is_some_and(|last| last != now);
        self.last = Some(now);
        if moved {
            self.disturbed();
            return false;
        }
        if self.owed == 0 {
            return false;
        }
        self.owed -= 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(x: i32, ratio: f64) -> Placement {
        Placement { x, y: 0, width: 1200, height: 800, ratio }
    }

    fn at(x: i32, ratio: f64) -> Option<Placement> {
        Some(place(x, ratio))
    }

    #[test]
    fn a_still_window_is_left_alone() {
        let mut r = Repaint::default();
        assert!((0..50).all(|_| !r.tick(at(0, 1.0))));
    }

    #[test]
    fn a_moved_window_presents_twice_once_it_stops() {
        let mut r = Repaint::default();
        assert!(!r.tick(at(0, 1.0)));
        // Dragging: nothing while it moves.
        assert!(!r.tick(at(40, 1.0)));
        assert!(!r.tick(at(900, 1.0)));
        // Stopped: twice, then quiet again.
        assert!(r.tick(at(900, 1.0)));
        assert!(r.tick(at(900, 1.0)));
        assert!(!r.tick(at(900, 1.0)));
    }

    #[test]
    fn a_vertical_move_counts() {
        let mut r = Repaint::default();
        r.tick(at(0, 1.0));
        let mut moved = place(0, 1.0);
        moved.y = 300;
        assert!(!r.tick(Some(moved)));
        assert!(r.tick(Some(moved)));
    }

    #[test]
    fn a_resize_counts_as_a_move() {
        let mut r = Repaint::default();
        r.tick(at(0, 1.0));
        let mut wider = place(0, 1.0);
        wider.width += 200;
        assert!(!r.tick(Some(wider)));
        assert!(r.tick(Some(wider)));
        assert!(r.tick(Some(wider)));
        assert!(!r.tick(Some(wider)));
    }

    #[test]
    fn a_new_pixel_ratio_counts_as_a_move() {
        let mut r = Repaint::default();
        r.tick(at(0, 1.0));
        assert!(!r.tick(at(0, 1.5)));
        assert!(r.tick(at(0, 1.5)));
        assert!(r.tick(at(0, 1.5)));
        assert!(!r.tick(at(0, 1.5)));
    }

    #[test]
    fn a_restored_canvas_or_focus_presents_twice() {
        let mut r = Repaint::default();
        r.tick(at(0, 1.0));
        r.disturbed();
        assert!(r.tick(at(0, 1.0)));
        assert!(r.tick(at(0, 1.0)));
        assert!(!r.tick(at(0, 1.0)));
    }

    #[test]
    fn a_burst_of_disturbances_owes_no_more_than_one() {
        let mut r = Repaint::default();
        r.tick(at(0, 1.0));
        for _ in 0..5 {
            r.disturbed();
        }
        let shown = (0..10).filter(|_| r.tick(at(0, 1.0))).count();
        assert_eq!(shown, usize::from(REPAINTS_AFTER_CHANGE));
    }

    #[test]
    fn a_disturbance_during_a_repaint_starts_the_count_again() {
        let mut r = Repaint::default();
        r.tick(at(0, 1.0));
        r.disturbed();
        assert!(r.tick(at(0, 1.0)));
        r.disturbed();
        assert!(r.tick(at(0, 1.0)));
        assert!(r.tick(at(0, 1.0)));
        assert!(!r.tick(at(0, 1.0)));
    }

    #[test]
    fn a_hidden_page_keeps_what_is_owed_until_it_is_shown() {
        let mut r = Repaint::default();
        r.tick(at(0, 1.0));
        r.disturbed();
        assert!(!r.tick(None));
        assert!(!r.tick(None));
        assert!(r.tick(at(0, 1.0)));
        assert!(r.tick(at(0, 1.0)));
        assert!(!r.tick(at(0, 1.0)));
    }

    #[test]
    fn a_window_moved_while_hidden_presents_when_shown() {
        let mut r = Repaint::default();
        r.tick(at(0, 1.0));
        assert!(!r.tick(None));
        // The first reading after: it moved meanwhile, so it settles, then presents.
        assert!(!r.tick(at(700, 1.0)));
        assert!(r.tick(at(700, 1.0)));
    }

    #[test]
    fn the_first_reading_is_not_a_move() {
        let mut r = Repaint::default();
        assert!(!r.tick(at(0, 2.0)));
        assert!(!r.tick(at(0, 2.0)));
    }
}
