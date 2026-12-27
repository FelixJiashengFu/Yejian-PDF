//! Index a book once in PDF points. Zoom and rotation select a scale and an axis;
//! fixed screen-space gaps never become part of the scaled page height.
use std::ops::Range;

const GAP: f64 = 18.0;
const OVERSCAN: f32 = 200.0;

pub(crate) struct PageIndex {
    // Cumulative widths and heights before each page, with a final sentinel.
    // f64 avoids accumulating visible drift near the end of large books.
    sums: Vec<[f64; 2]>,
    max: [f64; 2],
}

impl PageIndex {
    pub fn new(sizes: impl ExactSizeIterator<Item = [f32; 2]>) -> Self {
        let mut sums = Vec::with_capacity(sizes.len() + 1);
        let mut sum = [0.0; 2];
        let mut max = [1.0_f64; 2];
        sums.push(sum);
        for mut size in sizes {
            if size.iter().any(|x| !x.is_finite() || *x <= 0.0) {
                size = [595.0, 842.0];
            }
            for axis in 0..2 {
                let value = f64::from(size[axis]);
                max[axis] = max[axis].max(value);
                sum[axis] += value;
            }
            sums.push(sum);
        }
        Self { sums, max }
    }

    pub fn column(&self, swapped: bool, width: f32, pad: f32) -> Column<'_> {
        let x = usize::from(swapped);
        Column {
            sums: &self.sums,
            y: 1 - x,
            pad: f64::from(pad),
            scale: f64::from(width) / self.max[x],
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Column<'a> {
    sums: &'a [[f64; 2]],
    y: usize,
    pad: f64,
    scale: f64,
}

impl Column<'_> {
    fn len(self) -> usize {
        self.sums.len() - 1
    }

    fn top(self, i: usize) -> f64 {
        self.pad + GAP * i as f64 + self.sums[i][self.y] * self.scale
    }

    fn middle(self, i: usize) -> f64 {
        (self.top(i) + self.top(i + 1) - GAP) * 0.5
    }

    pub fn height(self) -> f32 {
        self.top(self.len()) as f32 + 96.0
    }

    /// Center short pages instead of putting the next page at the viewing midpoint.
    pub fn jump_offset(self, page: u32, viewport_height: f32) -> f32 {
        if self.len() == 0 {
            return 0.;
        }
        let i = (page.saturating_sub(1) as usize).min(self.len() - 1);
        let top = self.top(i) - self.pad;
        top.min(self.middle(i) - f64::from(viewport_height) * 0.5)
            .max(0.) as f32
    }

    /// The page's top, width, and height in logical pixels.
    pub fn page(self, i: usize) -> (f32, f32, f32) {
        let size =
            |axis: usize| ((self.sums[i + 1][axis] - self.sums[i][axis]) * self.scale) as f32;
        (self.top(i) as f32, size(1 - self.y), size(self.y))
    }

    /// First index for which the monotone predicate becomes false.
    fn boundary(self, mut before: impl FnMut(usize) -> bool) -> usize {
        let (mut lo, mut hi) = (0, self.len());
        while lo < hi {
            let i = lo + (hi - lo) / 2;
            if before(i) {
                lo = i + 1;
            } else {
                hi = i;
            }
        }
        lo
    }

    pub fn visible(self, top: f32, bottom: f32) -> Range<usize> {
        let lo = self.boundary(|i| self.top(i + 1) - GAP < f64::from(top - OVERSCAN));
        let hi = self.boundary(|i| self.top(i) <= f64::from(bottom + OVERSCAN));
        lo..hi.max(lo)
    }

    pub fn nearest(self, mid: f32) -> Option<u32> {
        if self.len() == 0 {
            return None;
        }
        let mid = f64::from(mid);
        let next = self.boundary(|i| self.middle(i) < mid);
        let i = if next == self.len()
            || (next > 0 && mid - self.middle(next - 1) <= self.middle(next) - mid)
        {
            next - 1
        } else {
            next
        };
        Some(i as u32 + 1)
    }

    /// Map a point in the previous column to the new zoom. Book margins and page
    /// gaps are not scaled. Anchoring on the final page works just like page one.
    pub fn zoomed_y(self, old_y: f32, ratio: f32) -> f32 {
        let old = Self {
            scale: self.scale / f64::from(ratio),
            ..self
        };
        let old_y = f64::from(old_y);
        let i = old.boundary(|i| old.top(i + 1) <= old_y);
        let offset = old_y - old.top(i);
        let next = if i == self.len() || offset < 0.0 {
            self.top(i) + offset
        } else {
            let page_height = old.top(i + 1) - GAP - old.top(i);
            self.top(i)
                + offset.min(page_height) * f64::from(ratio)
                + (offset - page_height).max(0.0)
        };
        next as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sizes(n: usize) -> impl ExactSizeIterator<Item = [f32; 2]> {
        (0..n).map(|i| [[612., 792.], [400., 210.], [854., 480.], [410., 1000.]][i % 4])
    }

    #[test]
    fn indexed_windows_match_full_scan_for_mixed_sizes_and_both_axes() {
        for n in [0, 1, 3, 1000] {
            let index = PageIndex::new(sizes(n));
            for swapped in [false, true] {
                for width in [193., 768., 3750.] {
                    let col = index.column(swapped, width, 64.);
                    let x = usize::from(swapped);
                    let scale =
                        f64::from(width) / sizes(n).map(|s| f64::from(s[x])).fold(1., f64::max);
                    let mut top = 64.;
                    let mut centers = Vec::new();
                    let mut bounds = Vec::new();
                    for (i, s) in sizes(n).enumerate() {
                        let height = f64::from(s[1 - x]) * scale;
                        let (y, w, h) = col.page(i);
                        assert!((f64::from(y) - top).abs() < 0.25);
                        assert!((f64::from(w) - f64::from(s[x]) * scale).abs() < 0.001);
                        assert!((f64::from(h) - height).abs() < 0.001);
                        centers.push(top + height * 0.5);
                        bounds.push((top, top + height));
                        top += height + GAP;
                    }
                    for step in -2..=102 {
                        let start = col.height() * step as f32 / 100. - 400.;
                        let end = start + 800.;
                        let mid = start + 400.;
                        let expected: Vec<_> = bounds
                            .iter()
                            .enumerate()
                            .filter(|(_, (t, b))| {
                                *b >= f64::from(start - OVERSCAN) && *t <= f64::from(end + OVERSCAN)
                            })
                            .map(|(i, _)| i)
                            .collect();
                        assert_eq!(col.visible(start, end).collect::<Vec<_>>(), expected);
                        let nearest = centers
                            .iter()
                            .enumerate()
                            .min_by(|(_, a), (_, b)| {
                                (*a - f64::from(mid))
                                    .abs()
                                    .total_cmp(&(*b - f64::from(mid)).abs())
                            })
                            .map(|(i, _)| i as u32 + 1);
                        assert_eq!(col.nearest(mid), nearest);
                    }
                }
            }
        }
    }

    #[test]
    fn zoom_preserves_pointer_with_fixed_gaps_near_the_end() {
        let index = PageIndex::new(sizes(10_000));
        let old = index.column(false, 500., 64.);
        let new = index.column(false, 750., 64.);
        for page in [0, 1, 5555, 9999] {
            let (y, _, h) = old.page(page);
            let (ny, _, nh) = new.page(page);
            assert!((new.zoomed_y(y + h * 0.7, 1.5) - (ny + nh * 0.7)).abs() <= 1.0);
            assert!((new.zoomed_y(y + h + 8., 1.5) - (ny + nh + 8.)).abs() <= 1.0);
        }
        assert_eq!(new.zoomed_y(27., 1.5), 27.);
        assert_eq!(new.jump_offset(0, 800.), 0.);
        assert_eq!(
            new.jump_offset(u32::MAX, 800.),
            new.jump_offset(10_000, 800.)
        );
    }

    #[test]
    fn rotated_book_keeps_the_reading_line_across_tablet_phone_tablet() {
        let index = PageIndex::new((0..153).map(|_| [595., 842.]));
        let tablet = index.column(true, 952., 64.);
        let phone = index.column(true, 362., 64.);
        for number in [4, 65, 152] {
            let anchor = tablet.jump_offset(number, 768.) + 384.;
            let small = phone.zoomed_y(anchor, 362. / 952.);
            assert_eq!(phone.nearest(small), Some(number));
            assert_eq!(
                phone.nearest(phone.jump_offset(number, 844.) + 422.),
                Some(number)
            );
            assert!((tablet.zoomed_y(small, 952. / 362.) - anchor).abs() < 0.05);
        }
    }

    #[test]
    fn zero_pages_and_invalid_sizes_do_not_break_the_column() {
        let empty = PageIndex::new(std::iter::empty());
        let col = empty.column(false, 400., 64.);
        assert_eq!(col.jump_offset(1, 800.), 0.);
        assert!(col.visible(0., 100.).is_empty());
        assert!(col.nearest(50.).is_none());
        let index = PageIndex::new([[f32::NAN, 0.], [-1., 5.]].into_iter());
        let col = index.column(false, 595., 64.);
        assert_eq!(col.page(1), (924., 595., 842.));
        assert_eq!(col.nearest(915.), Some(1));
    }
}
