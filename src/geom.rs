//! Rectangles in the two units the reader uses: a page's points, and pixels.

/// A rectangle in a page's points, the origin at its top left.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// A rectangle in pixels, from its top left corner to its bottom right one (exclusive).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Px {
    pub x0: i64,
    pub y0: i64,
    pub x1: i64,
    pub y1: i64,
}

impl Px {
    pub fn w(&self) -> i64 { self.x1 - self.x0 }
    pub fn h(&self) -> i64 { self.y1 - self.y0 }
    /// Grown by `dx` on the left and right, `dy` above and below.
    pub fn grown(&self, dx: i64, dy: i64) -> Px { Px { x0: self.x0 - dx, y0: self.y0 - dy, x1: self.x1 + dx, y1: self.y1 + dy } }
}
