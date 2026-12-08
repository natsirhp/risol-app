//! Small, GUI-independent 2D geometry helpers used by the document model.

use serde::{Deserialize, Serialize};
use std::ops::{Add, AddAssign, Mul, Neg, Sub, SubAssign};

/// A point (or vector) in page coordinates. One unit is one pixel at 100 % zoom.
#[derive(Clone, Copy, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

/// Vectors and points share the same type.
pub type Vec2 = Point;

impl Point {
    pub const ZERO: Point = Point { x: 0.0, y: 0.0 };

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn length(self) -> f32 {
        (self.x * self.x + self.y * self.y).sqrt()
    }

    pub fn distance(self, other: Point) -> f32 {
        (self - other).length()
    }

    pub fn dot(self, other: Point) -> f32 {
        self.x * other.x + self.y * other.y
    }

    pub fn normalized(self) -> Point {
        let l = self.length();
        if l <= f32::EPSILON {
            Point::ZERO
        } else {
            Point::new(self.x / l, self.y / l)
        }
    }

    /// Rotate around the origin by `radians` (clockwise on screen, as y points down).
    pub fn rotate(self, radians: f32) -> Point {
        if radians == 0.0 {
            return self;
        }
        let (s, c) = radians.sin_cos();
        Point::new(self.x * c - self.y * s, self.x * s + self.y * c)
    }

    pub fn min(self, o: Point) -> Point {
        Point::new(self.x.min(o.x), self.y.min(o.y))
    }

    pub fn max(self, o: Point) -> Point {
        Point::new(self.x.max(o.x), self.y.max(o.y))
    }

    pub fn approx_eq(self, o: Point, eps: f32) -> bool {
        (self.x - o.x).abs() <= eps && (self.y - o.y).abs() <= eps
    }
}

impl Add for Point {
    type Output = Point;
    fn add(self, o: Point) -> Point {
        Point::new(self.x + o.x, self.y + o.y)
    }
}
impl AddAssign for Point {
    fn add_assign(&mut self, o: Point) {
        self.x += o.x;
        self.y += o.y;
    }
}
impl Sub for Point {
    type Output = Point;
    fn sub(self, o: Point) -> Point {
        Point::new(self.x - o.x, self.y - o.y)
    }
}
impl SubAssign for Point {
    fn sub_assign(&mut self, o: Point) {
        self.x -= o.x;
        self.y -= o.y;
    }
}
impl Mul<f32> for Point {
    type Output = Point;
    fn mul(self, k: f32) -> Point {
        Point::new(self.x * k, self.y * k)
    }
}
impl Neg for Point {
    type Output = Point;
    fn neg(self) -> Point {
        Point::new(-self.x, -self.y)
    }
}

/// Axis-aligned rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub min: Point,
    pub max: Point,
}

impl Rect {
    pub fn from_min_max(a: Point, b: Point) -> Rect {
        Rect { min: a.min(b), max: a.max(b) }
    }

    pub fn from_center_size(c: Point, size: Vec2) -> Rect {
        let h = size * 0.5;
        Rect { min: c - h, max: c + h }
    }

    /// Bounding box of a set of points; `None` when empty.
    pub fn from_points<I: IntoIterator<Item = Point>>(pts: I) -> Option<Rect> {
        let mut it = pts.into_iter();
        let first = it.next()?;
        let mut r = Rect { min: first, max: first };
        for p in it {
            r.min = r.min.min(p);
            r.max = r.max.max(p);
        }
        Some(r)
    }

    pub fn width(&self) -> f32 {
        self.max.x - self.min.x
    }
    pub fn height(&self) -> f32 {
        self.max.y - self.min.y
    }
    pub fn size(&self) -> Vec2 {
        self.max - self.min
    }
    pub fn center(&self) -> Point {
        (self.min + self.max) * 0.5
    }

    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.min.x && p.x <= self.max.x && p.y >= self.min.y && p.y <= self.max.y
    }

    pub fn contains_rect(&self, o: &Rect) -> bool {
        self.contains(o.min) && self.contains(o.max)
    }

    pub fn intersects(&self, o: &Rect) -> bool {
        self.min.x <= o.max.x && o.min.x <= self.max.x && self.min.y <= o.max.y && o.min.y <= self.max.y
    }

    pub fn union(&self, o: &Rect) -> Rect {
        Rect { min: self.min.min(o.min), max: self.max.max(o.max) }
    }

    pub fn expand(&self, by: f32) -> Rect {
        Rect { min: self.min - Point::new(by, by), max: self.max + Point::new(by, by) }
    }
}

/// Round `v` to the nearest multiple of `grid`.
pub fn snap(v: f32, grid: f32) -> f32 {
    if grid <= 0.0 {
        v
    } else {
        (v / grid).round() * grid
    }
}

pub fn snap_point(p: Point, grid: f32) -> Point {
    Point::new(snap(p.x, grid), snap(p.y, grid))
}

/// Shortest distance from `p` to the segment `a`-`b`.
pub fn distance_to_segment(p: Point, a: Point, b: Point) -> f32 {
    let ab = b - a;
    let len2 = ab.dot(ab);
    if len2 <= f32::EPSILON {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// Shortest distance from `p` to an open polyline.
pub fn distance_to_polyline(p: Point, pts: &[Point]) -> f32 {
    match pts.len() {
        0 => f32::INFINITY,
        1 => p.distance(pts[0]),
        _ => pts
            .windows(2)
            .map(|w| distance_to_segment(p, w[0], w[1]))
            .fold(f32::INFINITY, f32::min),
    }
}

pub fn polyline_length(pts: &[Point]) -> f32 {
    pts.windows(2).map(|w| w[0].distance(w[1])).sum()
}

/// The point halfway along a polyline (by length).
pub fn polyline_midpoint(pts: &[Point]) -> Point {
    if pts.is_empty() {
        return Point::ZERO;
    }
    let half = polyline_length(pts) * 0.5;
    let mut acc = 0.0;
    for w in pts.windows(2) {
        let l = w[0].distance(w[1]);
        if acc + l >= half && l > 0.0 {
            let t = (half - acc) / l;
            return w[0] + (w[1] - w[0]) * t;
        }
        acc += l;
    }
    pts[pts.len() - 1]
}

/// Even-odd point-in-polygon test.
pub fn point_in_polygon(p: Point, poly: &[Point]) -> bool {
    let mut inside = false;
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a.y > p.y) != (b.y > p.y) {
            let x = a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x);
            if p.x < x {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

/// Points of an arrowhead whose tip is at `tip`, pointing along `dir`.
/// Returns `[left, tip, right]`.
pub fn arrow_points(tip: Point, dir: Vec2, size: f32) -> [Point; 3] {
    let d = dir.normalized();
    let n = Point::new(-d.y, d.x);
    let base = tip - d * size;
    [base + n * (size * 0.5), tip, base - n * (size * 0.5)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotate_quarter_turn() {
        let p = Point::new(1.0, 0.0).rotate(std::f32::consts::FRAC_PI_2);
        assert!(p.approx_eq(Point::new(0.0, 1.0), 1e-5));
    }

    #[test]
    fn snapping() {
        assert_eq!(snap(14.0, 10.0), 10.0);
        assert_eq!(snap(16.0, 10.0), 20.0);
        assert_eq!(snap(16.0, 0.0), 16.0);
    }

    #[test]
    fn segment_distance() {
        let d = distance_to_segment(Point::new(5.0, 5.0), Point::new(0.0, 0.0), Point::new(10.0, 0.0));
        assert!((d - 5.0).abs() < 1e-5);
        let d = distance_to_segment(Point::new(-3.0, 4.0), Point::new(0.0, 0.0), Point::new(10.0, 0.0));
        assert!((d - 5.0).abs() < 1e-5);
    }

    #[test]
    fn midpoint_of_polyline() {
        let pts = [Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0)];
        assert!(polyline_midpoint(&pts).approx_eq(Point::new(10.0, 0.0), 1e-4));
    }

    #[test]
    fn polygon_contains() {
        let tri = [Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(0.0, 10.0)];
        assert!(point_in_polygon(Point::new(2.0, 2.0), &tri));
        assert!(!point_in_polygon(Point::new(8.0, 8.0), &tri));
    }
}
