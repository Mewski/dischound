use crate::layout::Vec2;

const CONTROL_POINT_EPSILON: f32 = 1e-6;

pub fn node_outline_points(center: Vec2, radius: f32, label_chars: usize, out: &mut Vec<Vec2>) {
    const PADDING: f32 = 10.;
    let padded_radius = radius + PADDING;
    let label_bottom = radius + 22. + PADDING;
    let label_half_width = padded_radius.max(label_chars as f32 * 2.7 + PADDING);
    for step in 0..8 {
        let angle = step as f32 * std::f32::consts::FRAC_PI_4;
        let circle_y = center.y + angle.sin() * padded_radius;
        let is_lower_half = angle > 0. && angle < std::f32::consts::PI;
        let y = if is_lower_half {
            circle_y.max(center.y + label_bottom)
        } else {
            circle_y
        };
        out.push(Vec2::new(center.x + angle.cos() * padded_radius, y));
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

pub fn convex_hull(points: &mut [Vec2]) -> Vec<Vec2> {
    points.sort_by(|left, right| left.x.total_cmp(&right.x).then(left.y.total_cmp(&right.y)));
    if points.len() < 3 {
        return points.to_vec();
    }
    let cross = |origin: Vec2, first: Vec2, second: Vec2| {
        (first.x - origin.x) * (second.y - origin.y) - (first.y - origin.y) * (second.x - origin.x)
    };
    let mut hull: Vec<Vec2> = Vec::with_capacity(points.len() * 2);
    for &point in points.iter() {
        while hull.len() >= 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], point) <= 0. {
            hull.pop();
        }
        hull.push(point);
    }
    let lower_len = hull.len() + 1;
    for &point in points.iter().rev().skip(1) {
        while hull.len() >= lower_len
            && cross(hull[hull.len() - 2], hull[hull.len() - 1], point) <= 0.
        {
            hull.pop();
        }
        hull.push(point);
    }
    hull.pop();
    hull
}

pub type Segment = (Vec2, Vec2, Vec2);

pub fn smooth_closed(points: &[Vec2]) -> Vec<Segment> {
    let n = points.len();
    if n < 3 {
        return Vec::new();
    }
    (0..n)
        .map(|i| {
            let before = points[(i + n - 1) % n];
            let start = points[i];
            let end = points[(i + 1) % n];
            let after = points[(i + 2) % n];
            let (start_control, end_control) =
                centripetal_catmull_rom_controls(before, start, end, after);
            (start_control, end_control, end)
        })
        .collect()
}

fn centripetal_catmull_rom_controls(
    before: Vec2,
    start: Vec2,
    end: Vec2,
    after: Vec2,
) -> (Vec2, Vec2) {
    let distance =
        |from: Vec2, to: Vec2| ((from.x - to.x).powi(2) + (from.y - to.y).powi(2)).sqrt();
    let before_length = distance(before, start);
    let middle_length = distance(start, end);
    let after_length = distance(end, after);
    let before_root = before_length.sqrt();
    let middle_root = middle_length.sqrt();
    let after_root = after_length.sqrt();

    let start_control = if before_root > CONTROL_POINT_EPSILON {
        let weight = 2. * before_length + 3. * before_root * middle_root + middle_length;
        let divisor = 3. * before_root * (before_root + middle_root);
        Vec2::new(
            (start.x * weight - before.x * middle_length + end.x * before_length) / divisor,
            (start.y * weight - before.y * middle_length + end.y * before_length) / divisor,
        )
    } else {
        start
    };
    let end_control = if after_root > CONTROL_POINT_EPSILON {
        let weight = 2. * after_length + 3. * after_root * middle_root + middle_length;
        let divisor = 3. * after_root * (after_root + middle_root);
        Vec2::new(
            (end.x * weight + start.x * after_length - after.x * middle_length) / divisor,
            (end.y * weight + start.y * after_length - after.y * middle_length) / divisor,
        )
    } else {
        end
    };
    (start_control, end_control)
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
