//! The document as one column of pages in pixels: each page fitted to one width (the view's, times the zoom), a gap
//! between pages.

pub struct Layout {
    pub width: u32,
    pub scales: Vec<f32>,
    pub heights: Vec<i64>,
    pub tops: Vec<i64>,
    pub total: i64,
}

impl Layout {
    pub fn new(sizes: &[(f32, f32)], width: u32, gap: i64) -> Self {
        let (mut scales, mut heights, mut tops) = (vec![], vec![], vec![]);
        let mut y = 0;
        for &(w, h) in sizes {
            let k = width as f32 / w;
            let ph = (h * k).round() as i64;
            scales.push(k);
            heights.push(ph);
            tops.push(y);
            y += ph + gap;
        }
        Layout { width, scales, heights, tops, total: (y - gap).max(0) }
    }

    pub fn max_offset(&self, view_h: i64) -> i64 {
        (self.total - view_h).max(0)
    }

    /// A height on page `p`, in its points from the top, as the column's pixel row.
    pub fn y_of(&self, p: usize, points: f64) -> i64 { self.tops[p] + (points * self.scales[p] as f64) as i64 }

    pub fn page_at(&self, y: i64) -> usize {
        self.tops.iter().rposition(|&t| t <= y).unwrap_or(0)
    }
}
