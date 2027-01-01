//! Pulls points and furniture into alignment while drawing and dragging.

use crate::geom::{self, Pt, pt};
use crate::{Floor, Layout};

pub struct SnapOptions {
    /// How close is close enough, in plan millimetres.
    pub reach: f64,
    /// Grid size; 0 turns the grid off.
    pub grid: f64,
    /// Start of the line being drawn: enables straight and 45° lines.
    pub from: Option<Pt>,
    /// Wall ends to ignore because they are being moved.
    pub ignore: Vec<Pt>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Snapped {
    pub at: Pt,
    /// Alignment lines worth showing, from the reference to the point.
    pub guides: Vec<(Pt, Pt)>,
    /// It sits exactly on the end of an existing wall.
    pub on_corner: bool,
}

/// Best place for a wall end near `p`.
pub fn snap_point(floor: &Floor, p: Pt, o: &SnapOptions) -> Snapped {
    let moving = |q: Pt| o.ignore.iter().any(|i| i.near(q));
    let walls: Vec<_> = floor.walls.iter().filter(|w| !moving(w.a) && !moving(w.b)).collect();
    let ends: Vec<Pt> =
        floor.walls.iter().flat_map(|w| [w.a, w.b]).filter(|q| !moving(*q)).collect();

    let corner = ends.iter().min_by(|a, b| a.dist(p).total_cmp(&b.dist(p)));
    if let Some(&at) = corner.filter(|c| c.dist(p) <= o.reach) {
        return Snapped { at, guides: Vec::new(), on_corner: true };
    }

    // Lines up with a wall end, or the start of this line, on each axis.
    let nearest = |axis: fn(Pt) -> f64| {
        o.from
            .iter()
            .chain(&ends)
            .map(|q| (*q, (axis(*q) - axis(p)).abs()))
            .filter(|(_, d)| *d <= o.reach)
            .min_by(|a, b| (a.1, a.0.dist(p)).partial_cmp(&(b.1, b.0.dist(p))).expect("finite"))
            .map(|(q, _)| q)
    };
    let (vertical, horizontal) = (nearest(|q| q.x), nearest(|q| q.y));
    let grid = |v: f64| if o.grid > 0.0 { (v / o.grid).round() * o.grid } else { v };

    // On a wall: stay on its centre line, aligned or on the grid along it.
    let wall = walls
        .iter()
        .map(|w| (w, geom::closest_on_segment(p, w.a, w.b)))
        .min_by(|a, b| a.1.dist(p).total_cmp(&b.1.dist(p)));
    if let Some((w, on)) = wall.filter(|(w, on)| on.dist(p) <= o.reach.max(w.thickness / 2.0)) {
        let d = w.dir();
        let aligned = match (vertical, horizontal) {
            (Some(q), _) if d.x.abs() > 0.1 => Some((q, (q.x - w.a.x) / d.x)),
            (_, Some(q)) if d.y.abs() > 0.1 => Some((q, (q.y - w.a.y) / d.y)),
            _ => None,
        };
        if let Some((q, t)) = aligned.filter(|(_, t)| (0.0..=w.len()).contains(t)) {
            let at = w.at(t);
            return Snapped { at, guides: vec![(q, at)], on_corner: false };
        }
        let t = grid((on - w.a).dot(d)).clamp(0.0, w.len());
        return Snapped { at: w.at(t), guides: Vec::new(), on_corner: false };
    }

    if let (Some(from), None, None) = (o.from, vertical, horizontal) {
        let v = p - from;
        let diagonal = pt(v.x.signum(), v.y.signum()).unit();
        let along = v.dot(diagonal);
        if v.cross(diagonal).abs() <= o.reach && along > o.reach {
            let side = grid(along * diagonal.x.abs());
            let at = from + pt(v.x.signum() * side, v.y.signum() * side);
            return Snapped { at, guides: vec![(from, at)], on_corner: false };
        }
    }

    // Distances along the line being drawn come out round, not positions.
    let base = o.from.unwrap_or_default();
    let free = |v: f64, b: f64| b + grid(v - b);
    let at = pt(
        vertical.map_or_else(|| free(p.x, base.x), |q| q.x),
        horizontal.map_or_else(|| free(p.y, base.y), |q| q.y),
    );
    let guides =
        [vertical, horizontal].into_iter().flatten().filter(|q| !q.near(at)).map(|q| (q, at));
    Snapped { at, guides: guides.collect(), on_corner: false }
}

/// Puts furniture against walls. With `turn` its back is turned to the wall.
/// Returns the centre of the footprint and the rotation.
pub fn snap_item(
    layout: &Layout,
    at: Pt,
    size: [f64; 3],
    rotation: f64,
    reach: f64,
    turn: bool,
) -> (Pt, f64) {
    // Each candidate: wall surface point, normal into the room, distance.
    let faces = |at: Pt| {
        let mut list: Vec<(Pt, Pt, f64)> = layout
            .pieces
            .iter()
            .flat_map(|p| {
                let n = (p.left.b - p.left.a).unit().perp();
                [(p.left, n), (p.right, -n)]
            })
            .filter_map(|(f, n)| {
                let along = geom::closest_on_segment(at, f.a, f.b);
                let d = (at - f.a).dot(n);
                // In front of this stretch of wall, not beyond its end.
                (d > 0.0 && (at - along - n * d).len() < 1.0).then_some((along, n, d))
            })
            .collect();
        list.sort_by(|a, b| a.2.total_cmp(&b.2));
        list
    };
    let half = |n: Pt, rotation: f64| {
        let (x, y) = (pt(1.0, 0.0).rotated(rotation), pt(0.0, 1.0).rotated(rotation));
        x.dot(n).abs() * size[0] / 2.0 + y.dot(n).abs() * size[1] / 2.0
    };
    let (mut at, mut rotation) = (at, rotation);
    let mut turned = false;
    if turn
        && let Some((_, n, d)) = faces(at).first()
        && *d < size[1] / 2.0 + reach
    {
        turned = true;
        // At rotation 0 the back is at the top, so the front looks along +y.
        rotation = (-n.x).atan2(n.y).to_degrees().rem_euclid(360.0);
    }
    let mut first: Option<Pt> = None;
    for (surface, n, d) in faces(at) {
        let wanted = half(n, rotation);
        let independent = first.is_none_or(|f| f.dot(n).abs() < 0.5);
        if (d - wanted).abs() <= reach.max(if turned && first.is_none() { wanted } else { 0.0 })
            && independent
        {
            at = at + n * (wanted - (at - surface).dot(n));
            if first.is_some() {
                break;
            }
            first = Some(n);
        }
    }
    (at.tidy(), geom::tidy(rotation))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, Project};

    fn room() -> Floor {
        let mut p = Project::new("Test");
        let points = vec![pt(0., 0.), pt(4000., 0.), pt(4000., 3000.), pt(0., 3000.)];
        p.apply(&[Command::AddRoom {
            floor: None,
            points,
            inside: true,
            name: None,
            thickness: Some(100.0),
        }])
        .unwrap();
        p.floors.remove(0)
    }

    fn opts(from: Option<Pt>) -> SnapOptions {
        SnapOptions { reach: 80.0, grid: 100.0, from, ignore: vec![] }
    }

    #[test]
    fn corners_win_then_walls_then_grid() {
        let f = room();
        let s = snap_point(&f, pt(-20., -90.), &opts(None));
        assert!(s.on_corner && s.at == pt(-50., -50.));
        // On the top wall, 1100 from its start.
        assert_eq!(snap_point(&f, pt(1030., 10.), &opts(None)).at, pt(1050., -50.));
        assert_eq!(snap_point(&f, pt(1030., 1260.), &opts(None)).at, pt(1000., 1300.));
    }

    #[test]
    fn lines_run_straight_or_diagonal_in_round_lengths() {
        let f = room();
        let from = Some(pt(1030., 1030.));
        let s = snap_point(&f, pt(2111., 1060.), &opts(from));
        assert_eq!(s.at, pt(2130., 1030.));
        assert_eq!(s.guides.len(), 1);
        assert_eq!(snap_point(&f, pt(2040., 2070.), &opts(from)).at, pt(2030., 2030.));
    }

    #[test]
    fn a_moving_corner_does_not_hold_itself() {
        let f = room();
        let o = SnapOptions { ignore: vec![pt(-50., -50.)], ..opts(None) };
        assert!(!snap_point(&f, pt(-20., -20.), &o).on_corner);
    }

    #[test]
    fn furniture_backs_up_against_walls_and_into_corners() {
        let l = Layout::of(&room());
        let size = [2000., 900., 800.];
        assert_eq!(snap_item(&l, pt(2000., 400.), size, 0., 80., true), (pt(2000., 450.), 0.));
        // Right wall: front looks left.
        assert_eq!(snap_item(&l, pt(3700., 1500.), size, 0., 80., true), (pt(3550., 1500.), 90.));
        assert_eq!(snap_item(&l, pt(2000., 2700.), size, 0., 80., true), (pt(2000., 2550.), 180.));
        // Kept rotation, corner: both sides touch.
        assert_eq!(snap_item(&l, pt(1050., 500.), size, 0., 80., false), (pt(1000., 450.), 0.));
        // Far from walls nothing happens.
        assert_eq!(snap_item(&l, pt(2000., 1500.), size, 30., 80., true), (pt(2000., 1500.), 30.));
    }
}
