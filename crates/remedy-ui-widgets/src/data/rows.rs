//! Fixed-height virtual rows: only the rows near the viewport exist, rows still in view are
//! kept as the view moves, and only rows entering or leaving are built or dropped.

use std::collections::BTreeMap;
use std::rc::Rc;

use remedy_ui_core::layout::Length;
use remedy_ui_engine::view::{El, Ui};

/// How far beyond the viewport tall rows (poster cards) stay built on each side.
const OVERSCAN_PX: f32 = 400.0;

/// Speculative rows on either side when the requested viewport cannot reuse a mounted row.
const JUMP_OVERSCAN_ROWS: usize = 2;

/// Builds the element for row `i`.
pub(crate) type RowBuilder = Rc<dyn Fn(usize) -> El>;

pub(crate) struct Rows {
    /// The column of rows inside a scroll container.
    content: El,
    top: El,
    bottom: El,
    row_height: f32,
    count: usize,
    build: RowBuilder,
    mounted: BTreeMap<usize, El>,
    spacer_heights: Option<(f32, f32)>,
    /// Rows beyond the viewport kept built on each side, so a flick does not show gaps (fewer
    /// for tall rows: about [`OVERSCAN_PX`] of them).
    overscan: usize,
}

impl Rows {
    pub(crate) fn new(ui: &Ui, row_height: f32, build: RowBuilder) -> (Rows, El) {
        let top = ui.el("virtual_space").layout(|l| l.shrink = 0.0);
        let bottom = ui.el("virtual_space").layout(|l| l.shrink = 0.0);
        let content = ui.el("virtual_rows").column().layout(|l| l.shrink = 0.0);
        let column = ui
            .el("virtual_body")
            .column()
            .layout(|l| l.shrink = 0.0)
            .child(top.clone())
            .child(content.clone())
            .child(bottom.clone());
        (
            Rows {
                content,
                top,
                bottom,
                // As `set_row_height` keeps it: a height of zero would build every row at once.
                row_height: row_height.max(1.0),
                count: 0,
                build,
                mounted: BTreeMap::new(),
                spacer_heights: None,
                overscan: 8,
            },
            column,
        )
    }

    /// The number of rows; every built row is dropped when `rebuild` (the data changed).
    pub(crate) fn set_count(&mut self, n: usize, rebuild: bool) {
        self.count = n;
        if rebuild {
            for (_, el) in std::mem::take(&mut self.mounted) {
                el.remove();
            }
        }
    }

    /// Changes the row height (rows are rebuilt by the next `set_count` with `rebuild`).
    pub(crate) fn set_row_height(&mut self, h: f32) {
        self.row_height = h.max(1.0);
    }

    /// The row index at a content y.
    pub(crate) fn index_at(&self, y: f32) -> usize {
        (y.max(0.0) / self.row_height) as usize
    }

    /// Builds the rows a viewport at `offset_y` of `viewport_h` shows, keeping the ones
    /// already built.
    pub(crate) fn show(&mut self, offset_y: f32, viewport_h: f32) {
        let over = self.overscan.min(((OVERSCAN_PX / self.row_height).ceil() as usize).max(1));
        let visible_first = self.index_at(offset_y);
        let visible_last = self.index_at(offset_y + viewport_h.max(self.row_height)).saturating_add(1);
        let jumped = self.mounted.first_key_value().zip(self.mounted.last_key_value()).is_some_and(
            |((&old_first, _), (&old_last, _))| visible_last <= old_first || visible_first > old_last,
        );
        // All visible rows are new after a jump. Build them and a smaller buffer
        // now, then use normal overscan again once scrolling stays nearby.
        let over = if jumped { over.min(JUMP_OVERSCAN_ROWS) } else { over };
        let first = visible_first.saturating_sub(over);
        let last = visible_last.saturating_add(over).min(self.count);
        let first = first.min(last);
        self.mounted.retain(|&i, el| {
            let keep = (first..last).contains(&i);
            if !keep {
                el.remove();
            }
            keep
        });
        // New rows go in at their place among the kept ones.
        for (at, i) in (first..last).enumerate() {
            if self.mounted.contains_key(&i) {
                continue;
            }
            let el = (self.build)(i).layout(|l| {
                l.shrink = 0.0;
            });
            if at == self.mounted.len() {
                let _ = self.content.clone().child(el.clone());
            } else {
                self.content.insert_child(at, &el);
            }
            self.mounted.insert(i, el);
        }
        let h = self.row_height;
        let above = first as f32 * h;
        let below = self.count.saturating_sub(last) as f32 * h;
        if self.spacer_heights != Some((above, below)) {
            let _ = self.top.clone().layout(move |l| l.height = Length::Px(above));
            let _ = self.bottom.clone().layout(move |l| l.height = Length::Px(below));
            self.spacer_heights = Some((above, below));
        }
    }
}
