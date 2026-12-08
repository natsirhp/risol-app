//! Connector routing: straight lines and orthogonal (elbow) lines.

use crate::geometry::{Point, Rect, Vec2};
use crate::model::Routing;

/// Length of the straight "stub" an elbow line keeps when leaving a shape.
pub const STUB: f32 = 20.0;

/// Compute the polyline between `start` and `end`.
///
/// `start_dir` / `end_dir` are the outward directions of the connection points
/// the ends are glued to (None for free ends).
pub fn route(start: Point, start_dir: Option<Vec2>, end: Point, end_dir: Option<Vec2>, routing: Routing) -> Vec<Point> {
    match routing {
        Routing::Straight => vec![start, end],
        // Without obstacle information a dynamic connector is an elbow.
        Routing::Orthogonal | Routing::Dynamic => orthogonal(start, start_dir, end, end_dir),
    }
}

/// Snap a direction to the nearest axis.
fn axis(d: Vec2) -> Vec2 {
    if d.x.abs() >= d.y.abs() {
        Point::new(if d.x >= 0.0 { 1.0 } else { -1.0 }, 0.0)
    } else {
        Point::new(0.0, if d.y >= 0.0 { 1.0 } else { -1.0 })
    }
}

fn orthogonal(start: Point, start_dir: Option<Vec2>, end: Point, end_dir: Option<Vec2>) -> Vec<Point> {
    let delta = end - start;
    if delta.length() < 0.01 {
        return vec![start, end];
    }
    let d0 = axis(start_dir.unwrap_or(delta));
    let d1 = axis(end_dir.unwrap_or(-delta));
    // Free ends need no stub.
    let s0 = if start_dir.is_some() { STUB } else { 0.0 };
    let s1 = if end_dir.is_some() { STUB } else { 0.0 };
    let a = start + d0 * s0;
    let b = end + d1 * s1;

    let h0 = d0.x != 0.0;
    let h1 = d1.x != 0.0;
    let mut pts = vec![start, a];
    match (h0, h1) {
        (true, true) => {
            // Both leave horizontally. If the gap lies ahead of the start, use a
            // vertical middle segment; otherwise detour through the middle height.
            if d0.x * (b.x - a.x) >= 0.0 || (a.y - b.y).abs() < 0.01 {
                let mx = (a.x + b.x) * 0.5;
                pts.push(Point::new(mx, a.y));
                pts.push(Point::new(mx, b.y));
            } else {
                let my = (a.y + b.y) * 0.5;
                pts.push(Point::new(a.x, my));
                pts.push(Point::new(b.x, my));
            }
        }
        (false, false) => {
            if d0.y * (b.y - a.y) >= 0.0 || (a.x - b.x).abs() < 0.01 {
                let my = (a.y + b.y) * 0.5;
                pts.push(Point::new(a.x, my));
                pts.push(Point::new(b.x, my));
            } else {
                let mx = (a.x + b.x) * 0.5;
                pts.push(Point::new(mx, a.y));
                pts.push(Point::new(mx, b.y));
            }
        }
        (true, false) => {
            if d0.x * (b.x - a.x) >= 0.0 && d1.y * (a.y - b.y) >= 0.0 {
                pts.push(Point::new(b.x, a.y));
            } else if d0.x * (b.x - a.x) < 0.0 && d1.y * (a.y - b.y) >= 0.0 {
                pts.push(Point::new(a.x, b.y));
            } else if d0.x * (b.x - a.x) < 0.0 {
                let my = (a.y + b.y) * 0.5;
                pts.push(Point::new(a.x, my));
                pts.push(Point::new(b.x, my));
            } else {
                let mx = (a.x + b.x) * 0.5;
                pts.push(Point::new(mx, a.y));
                pts.push(Point::new(mx, b.y));
            }
        }
        (false, true) => {
            if d0.y * (b.y - a.y) >= 0.0 && d1.x * (a.x - b.x) >= 0.0 {
                pts.push(Point::new(a.x, b.y));
            } else if d0.y * (b.y - a.y) < 0.0 && d1.x * (a.x - b.x) >= 0.0 {
                pts.push(Point::new(b.x, a.y));
            } else if d0.y * (b.y - a.y) < 0.0 {
                let mx = (a.x + b.x) * 0.5;
                pts.push(Point::new(mx, a.y));
                pts.push(Point::new(mx, b.y));
            } else {
                let my = (a.y + b.y) * 0.5;
                pts.push(Point::new(a.x, my));
                pts.push(Point::new(b.x, my));
            }
        }
    }
    pts.push(b);
    pts.push(end);
    simplify(pts)
}

/// Clearance kept between dynamic connectors and the shapes they avoid.
pub const CLEARANCE: f32 = 10.0;

/// Orthogonal route from `start` to `end` that goes around `obstacles`
/// (shape bounding boxes). Uses A* over a sparse grid built from the
/// obstacle edges, with a penalty per bend so routes stay simple. Falls back
/// to a plain elbow route when no path exists.
pub fn route_avoiding(start: Point, start_dir: Option<Vec2>, end: Point, end_dir: Option<Vec2>, obstacles: &[Rect]) -> Vec<Point> {
    let delta = end - start;
    if delta.length() < 0.01 {
        return vec![start, end];
    }
    let d0 = axis(start_dir.unwrap_or(delta));
    let d1 = axis(end_dir.unwrap_or(-delta));
    let s0 = if start_dir.is_some() { STUB } else { 0.0 };
    let s1 = if end_dir.is_some() { STUB } else { 0.0 };
    let a = start + d0 * s0;
    let b = end + d1 * s1;

    // Only obstacles near the two ends matter.
    let area = Rect::from_min_max(a, b).expand(260.0);
    let obs: Vec<Rect> = obstacles
        .iter()
        .map(|r| r.expand(CLEARANCE))
        .filter(|r| r.intersects(&area))
        // An end sitting inside an obstacle (its own shape) must stay reachable.
        .filter(|r| !strictly_inside(a, r) && !strictly_inside(b, r))
        .collect();
    let direct = orthogonal(start, start_dir, end, end_dir);
    if obs.is_empty() || !path_hits(&direct, &obs) {
        return direct;
    }

    let mut xs = vec![a.x, b.x, (a.x + b.x) * 0.5];
    let mut ys = vec![a.y, b.y, (a.y + b.y) * 0.5];
    for r in &obs {
        xs.extend([r.min.x, r.max.x]);
        ys.extend([r.min.y, r.max.y]);
    }
    let dedup = |v: &mut Vec<f32>| {
        v.sort_by(f32::total_cmp);
        v.dedup_by(|p, q| (*p - *q).abs() < 0.5);
    };
    dedup(&mut xs);
    dedup(&mut ys);
    let (nx, ny) = (xs.len(), ys.len());
    let idx = |v: &[f32], x: f32| v.iter().position(|p| (p - x).abs() < 0.5);
    let (Some(ax), Some(ay), Some(bx), Some(by)) = (idx(&xs, a.x), idx(&ys, a.y), idx(&xs, b.x), idx(&ys, b.y)) else {
        return direct;
    };
    let node_ok = |i: usize, j: usize| {
        let p = Point::new(xs[i], ys[j]);
        !obs.iter().any(|r| strictly_inside(p, r))
    };
    let edge_ok = |p: Point, q: Point| {
        let m = (p + q) * 0.5;
        !obs.iter().any(|r| strictly_inside(m, r))
    };

    // A* over (node, direction). Directions: 0 +x, 1 -x, 2 +y, 3 -y.
    const DIRS: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
    let dir_of = |d: Vec2| -> usize {
        if d.x > 0.5 {
            0
        } else if d.x < -0.5 {
            1
        } else if d.y > 0.5 {
            2
        } else {
            3
        }
    };
    let bend = 40.0f32;
    let n_states = nx * ny * 4;
    let mut cost = vec![f32::INFINITY; n_states];
    let mut prev = vec![usize::MAX; n_states];
    let state = |i: usize, j: usize, d: usize| (j * nx + i) * 4 + d;
    let h = |i: usize, j: usize| (xs[i] - b.x).abs() + (ys[j] - b.y).abs();
    let mut open = std::collections::BinaryHeap::new();
    let s = state(ax, ay, dir_of(d0));
    cost[s] = 0.0;
    open.push(Node { f: h(ax, ay), state: s });
    let goal_dir_in = dir_of(-d1);
    let mut best_goal: Option<usize> = None;
    while let Some(Node { state: st, .. }) = open.pop() {
        let d = st % 4;
        let cell = st / 4;
        let (i, j) = (cell % nx, cell / nx);
        if i == bx && j == by {
            best_goal = Some(st);
            if d == goal_dir_in || end_dir.is_none() {
                break;
            }
        }
        for (nd, (dx, dy)) in DIRS.iter().enumerate() {
            // No U-turns.
            if (nd ^ 1) == d && nd / 2 == d / 2 {
                continue;
            }
            let ni = i as i32 + dx;
            let nj = j as i32 + dy;
            if ni < 0 || nj < 0 || ni >= nx as i32 || nj >= ny as i32 {
                continue;
            }
            let (ni, nj) = (ni as usize, nj as usize);
            if !node_ok(ni, nj) && !(ni == bx && nj == by) {
                continue;
            }
            let p = Point::new(xs[i], ys[j]);
            let q = Point::new(xs[ni], ys[nj]);
            if !edge_ok(p, q) {
                continue;
            }
            let mut c = cost[st] + p.distance(q) + if nd != d { bend } else { 0.0 };
            if ni == bx && nj == by && end_dir.is_some() && nd != goal_dir_in {
                c += bend;
            }
            let ns = state(ni, nj, nd);
            if c < cost[ns] {
                cost[ns] = c;
                prev[ns] = st;
                open.push(Node { f: c + h(ni, nj), state: ns });
            }
        }
    }
    let Some(goal) = (0..4).map(|d| state(bx, by, d)).min_by(|p, q| cost[*p].total_cmp(&cost[*q])).filter(|g| cost[*g].is_finite()).or(best_goal) else {
        return direct;
    };
    let mut cells = Vec::new();
    let mut st = goal;
    while st != usize::MAX {
        let cell = st / 4;
        cells.push(Point::new(xs[cell % nx], ys[cell / nx]));
        st = prev[st];
    }
    cells.reverse();
    let mut pts = vec![start];
    pts.extend(cells);
    pts.push(end);
    simplify(pts)
}

#[derive(PartialEq)]
struct Node {
    f: f32,
    state: usize,
}
impl Eq for Node {}
impl PartialOrd for Node {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Node {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        // Min-heap on f.
        other.f.total_cmp(&self.f).then_with(|| other.state.cmp(&self.state))
    }
}

fn strictly_inside(p: Point, r: &Rect) -> bool {
    p.x > r.min.x + 0.01 && p.x < r.max.x - 0.01 && p.y > r.min.y + 0.01 && p.y < r.max.y - 0.01
}

/// Whether a polyline passes through the interior of any rectangle.
pub fn path_hits(path: &[Point], obstacles: &[Rect]) -> bool {
    path.windows(2).any(|w| {
        let steps = ((w[1] - w[0]).length() / 4.0).ceil().max(1.0) as usize;
        (1..steps).any(|k| {
            let p = w[0] + (w[1] - w[0]) * (k as f32 / steps as f32);
            obstacles.iter().any(|r| strictly_inside(p, r))
        })
    })
}

/// Remove duplicate points and middle points of straight runs.
pub fn simplify(pts: Vec<Point>) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::with_capacity(pts.len());
    for p in pts {
        if let Some(last) = out.last() {
            if last.approx_eq(p, 0.01) {
                continue;
            }
        }
        if out.len() >= 2 {
            let a = out[out.len() - 2];
            let b = out[out.len() - 1];
            let cross = (b.x - a.x) * (p.y - b.y) - (b.y - a.y) * (p.x - b.x);
            let same_way = (b - a).dot(p - b) > 0.0;
            if cross.abs() < 0.01 && same_way {
                out.pop();
            }
        }
        out.push(p);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_orthogonal(pts: &[Point]) -> bool {
        pts.windows(2).all(|w| (w[0].x - w[1].x).abs() < 0.01 || (w[0].y - w[1].y).abs() < 0.01)
    }

    #[test]
    fn straight_is_two_points() {
        let r = route(Point::new(0.0, 0.0), None, Point::new(10.0, 5.0), None, Routing::Straight);
        assert_eq!(r.len(), 2);
    }

    #[test]
    fn elbow_between_facing_shapes() {
        let a = Point::new(0.0, 0.0);
        let b = Point::new(200.0, 100.0);
        let r = route(a, Some(Point::new(1.0, 0.0)), b, Some(Point::new(-1.0, 0.0)), Routing::Orthogonal);
        assert!(is_orthogonal(&r));
        assert_eq!(r[0], a);
        assert_eq!(*r.last().unwrap(), b);
        assert_eq!(r.len(), 4); // start, mid-top, mid-bottom, end (stubs merged)
    }

    #[test]
    fn elbow_mixed_directions_has_one_corner() {
        let r = route(
            Point::new(0.0, 0.0),
            Some(Point::new(1.0, 0.0)),
            Point::new(200.0, 200.0),
            Some(Point::new(0.0, -1.0)),
            Routing::Orthogonal,
        );
        assert!(is_orthogonal(&r));
        assert_eq!(r, vec![Point::new(0.0, 0.0), Point::new(200.0, 0.0), Point::new(200.0, 200.0)]);
    }

    #[test]
    fn elbow_backwards_is_still_orthogonal() {
        let r = route(
            Point::new(300.0, 0.0),
            Some(Point::new(1.0, 0.0)),
            Point::new(0.0, 200.0),
            Some(Point::new(-1.0, 0.0)),
            Routing::Orthogonal,
        );
        assert!(is_orthogonal(&r));
    }

    #[test]
    fn dynamic_route_goes_around_a_shape() {
        let block = Rect::from_min_max(Point::new(80.0, -40.0), Point::new(120.0, 40.0));
        let r = route_avoiding(
            Point::new(0.0, 0.0),
            Some(Point::new(1.0, 0.0)),
            Point::new(200.0, 0.0),
            Some(Point::new(-1.0, 0.0)),
            &[block],
        );
        assert!(is_orthogonal(&r), "{r:?}");
        assert!(!path_hits(&r, &[block]), "route crosses the shape: {r:?}");
        assert_eq!(r[0], Point::new(0.0, 0.0));
        assert_eq!(*r.last().unwrap(), Point::new(200.0, 0.0));
        // With nothing in the way it is the plain elbow route.
        let free = route_avoiding(Point::new(0.0, 0.0), None, Point::new(50.0, 50.0), None, &[block]);
        assert!(is_orthogonal(&free) && free.len() <= 4);
    }

    #[test]
    fn simplify_merges_collinear() {
        let pts = vec![Point::new(0.0, 0.0), Point::new(5.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 0.0)];
        assert_eq!(simplify(pts), vec![Point::new(0.0, 0.0), Point::new(10.0, 0.0)]);
    }

    #[test]
    fn column_overhead_goes_up_and_right_and_bottoms_goes_down_and_right() {
        let top = route(
            Point::new(520.0, 110.0),
            Some(Point::new(0.0, -1.0)),
            Point::new(800.0, 150.0),
            Some(Point::new(-1.0, 0.0)),
            Routing::Orthogonal,
        );
        assert!(is_orthogonal(&top));
        assert!(top[1].y < top[0].y && top[1].x == top[0].x, "overhead must leave upward first: {top:?}");
        assert!(top[2].x > top[1].x && top[2].y == top[1].y, "overhead must turn right above column: {top:?}");

        let bot = route(
            Point::new(520.0, 550.0),
            Some(Point::new(0.0, 1.0)),
            Point::new(800.0, 520.0),
            Some(Point::new(-1.0, 0.0)),
            Routing::Orthogonal,
        );
        assert!(is_orthogonal(&bot));
        assert!(bot[1].y > bot[0].y && bot[1].x == bot[0].x, "bottoms must leave downward first: {bot:?}");
        assert!(bot[2].x > bot[1].x && bot[2].y == bot[1].y, "bottoms must turn right below column: {bot:?}");
    }
}
