//! Rounded outlines drawn around groups of people.

use crate::layout::Vec2;

/// Points around one node and its name label, so a group outline encloses both.
pub fn node_outline_points(center: Vec2, radius: f32, label_chars: usize, out: &mut Vec<Vec2>) {
    const PADDING: f32 = 10.;
    let r = radius + PADDING;
    let label_bottom = radius + 22. + PADDING;
    let label_half_width = r.max(label_chars as f32 * 2.7 + PADDING);
    for step in 0..8 {
        let angle = step as f32 * std::f32::consts::FRAC_PI_4;
        let y = center.y + angle.sin() * r;
        // The lower half stretches down to cover the label.
        let y = if angle > 0. && angle < std::f32::consts::PI {
            y.max(center.y + label_bottom)
        } else {
            y
        };
        out.push(Vec2::new(center.x + angle.cos() * r, y));
    }
    out.push(Vec2::new(
        center.x - label_half_width,
        center.y + label_bottom,
    ));
    out.push(Vec2::new(
        center.x + label_half_width,
        center.y + label_bottom,
    ));
}

/// Convex hull by Andrew's monotone chain, counter-clockwise. Sorts `points`.
pub fn convex_hull(points: &mut [Vec2]) -> Vec<Vec2> {
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    if points.len() < 3 {
        return points.to_vec();
    }
    let cross = |o: Vec2, a: Vec2, b: Vec2| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
    let mut hull: Vec<Vec2> = Vec::with_capacity(points.len() * 2);
    for &p in points.iter() {
        while hull.len() >= 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0. {
            hull.pop();
        }
        hull.push(p);
    }
    let lower_len = hull.len() + 1;
    for &p in points.iter().rev().skip(1) {
        while hull.len() >= lower_len && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.
        {
            hull.pop();
        }
        hull.push(p);
    }
    hull.pop();
    hull
}

/// One cubic Bézier segment of a closed curve: control points, then the end.
pub type Segment = (Vec2, Vec2, Vec2);

/// Smooths a closed polygon into cubic segments with a centripetal
/// Catmull–Rom spline, which passes through every point without loops or
/// cusps. The curve starts at `points[0]`.
pub fn smooth_closed(points: &[Vec2]) -> Vec<Segment> {
    let n = points.len();
    if n < 3 {
        return Vec::new();
    }
    (0..n)
        .map(|i| {
            let p0 = points[(i + n - 1) % n];
            let p1 = points[i];
            let p2 = points[(i + 1) % n];
            let p3 = points[(i + 2) % n];
            let (c1, c2) = catmull_rom_controls(p0, p1, p2, p3);
            (c1, c2, p2)
        })
        .collect()
}

/// Control points for the segment p1→p2, with alpha = 0.5.
fn catmull_rom_controls(p0: Vec2, p1: Vec2, p2: Vec2, p3: Vec2) -> (Vec2, Vec2) {
    let dist = |a: Vec2, b: Vec2| ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt();
    // With alpha = 0.5: l_2a = |d|, l_a = sqrt|d|.
    let (l01_2a, l12_2a, l23_2a) = (dist(p0, p1), dist(p1, p2), dist(p2, p3));
    let (l01_a, l12_a, l23_a) = (l01_2a.sqrt(), l12_2a.sqrt(), l23_2a.sqrt());
    const EPSILON: f32 = 1e-6;

    let c1 = if l01_a > EPSILON {
        let a = 2. * l01_2a + 3. * l01_a * l12_a + l12_2a;
        let n = 3. * l01_a * (l01_a + l12_a);
        Vec2::new(
            (p1.x * a - p0.x * l12_2a + p2.x * l01_2a) / n,
            (p1.y * a - p0.y * l12_2a + p2.y * l01_2a) / n,
        )
    } else {
        p1
    };
    let c2 = if l23_a > EPSILON {
        let b = 2. * l23_2a + 3. * l23_a * l12_a + l12_2a;
        let m = 3. * l23_a * (l23_a + l12_a);
        Vec2::new(
            (p2.x * b + p1.x * l23_2a - p3.x * l12_2a) / m,
            (p2.y * b + p1.y * l23_2a - p3.y * l12_2a) / m,
        )
    } else {
        p2
    };
    (c1, c2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hull_drops_interior_points() {
        let mut points = vec![
            Vec2::new(0., 0.),
            Vec2::new(10., 0.),
            Vec2::new(5., 5.),
            Vec2::new(10., 10.),
            Vec2::new(0., 10.),
            Vec2::new(5., 0.),
        ];
        let hull = convex_hull(&mut points);
        assert_eq!(hull.len(), 4);
        assert!(!hull.contains(&Vec2::new(5., 5.)));
        assert!(!hull.contains(&Vec2::new(5., 0.)));
    }

    #[test]
    fn smoothed_curve_passes_through_every_corner() {
        let square = [
            Vec2::new(0., 0.),
            Vec2::new(10., 0.),
            Vec2::new(10., 10.),
            Vec2::new(0., 10.),
        ];
        let segments = smooth_closed(&square);
        assert_eq!(segments.len(), 4);
        for (i, (_, _, end)) in segments.iter().enumerate() {
            assert_eq!(*end, square[(i + 1) % 4]);
        }
    }
}
