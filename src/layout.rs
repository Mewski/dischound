use std::collections::HashMap;

use gpui_kit::SharedString;

use crate::graph::{FriendGraph, Grouping, Groups};

const ALPHA_MIN: f32 = 0.001;
const ALPHA_DECAY_PER_TICK: f32 = 0.022_76;
const VELOCITY_DECAY_PER_TICK: f32 = 0.4;
const CHARGE: f32 = -200.;
const CHARGE_RANGE: f32 = 400.;
const CENTER_PULL: f32 = 0.02;
const LABEL_COLLIDE_PADDING: f32 = 14.;
const PHYLLOTAXIS_RADIUS: f32 = 10.;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Clone, Debug)]
pub struct Body {
    pub pos: Vec2,
    vel: Vec2,
    pub radius: f32,
    group: Option<usize>,
    pinned: Option<Vec2>,
}

struct Link {
    source: usize,
    target: usize,
    distance: f32,
    strength: f32,
    source_share: f32,
}

pub struct Layout {
    bodies: Vec<Body>,
    links: Vec<Link>,
    alpha: f32,
    alpha_target: f32,
    cluster_pull: f32,
    centroid_sums: Vec<(f32, f32, f32)>,
}

impl Layout {
    pub fn new(
        graph: &FriendGraph,
        groups: &Groups,
        previous: &HashMap<SharedString, Vec2>,
    ) -> Self {
        let radius = |ix: usize| node_radius(groups, ix);
        let mut bodies: Vec<Body> = graph
            .people
            .iter()
            .enumerate()
            .map(|(ix, person)| Body {
                pos: previous.get(&person.id).copied().unwrap_or_default(),
                vel: Vec2::default(),
                radius: radius(ix),
                group: groups.of_person[ix],
                pinned: None,
            })
            .collect();

        let placed: Vec<bool> = graph
            .people
            .iter()
            .map(|person| previous.contains_key(&person.id))
            .collect();
        let kept = placed.iter().filter(|is_placed| **is_placed).count();
        for (ix, person) in graph.people.iter().enumerate() {
            if placed[ix] {
                continue;
            }
            let (sum, count) = person
                .mutuals
                .iter()
                .filter(|&&mutual| placed[mutual])
                .fold((Vec2::default(), 0.), |(sum, count), &mutual| {
                    let pos = bodies[mutual].pos;
                    (Vec2::new(sum.x + pos.x, sum.y + pos.y), count + 1.)
                });
            let spiral = phyllotaxis(ix);
            bodies[ix].pos = if count > 0. {
                let jitter = 0.25;
                Vec2::new(
                    sum.x / count + spiral.x * jitter,
                    sum.y / count + spiral.y * jitter,
                )
            } else {
                spiral
            };
        }

        let mut links = Vec::new();
        if groups.grouping == Grouping::MutualFriends {
            let degree: Vec<f32> = graph
                .people
                .iter()
                .map(|person| person.mutuals.len().max(1) as f32)
                .collect();
            for &(source, target) in &graph.links {
                let same_group = bodies[source].group == bodies[target].group;
                links.push(Link {
                    source,
                    target,
                    distance: if same_group { 90. } else { 200. },
                    strength: if same_group { 0.3 } else { 0.02 },
                    source_share: degree[source] / (degree[source] + degree[target]),
                });
            }
        }

        let mostly_new = bodies.is_empty() || kept * 2 < bodies.len();
        let alpha = if mostly_new { 1. } else { 0.5 };

        Self {
            bodies,
            links,
            alpha,
            alpha_target: 0.,
            cluster_pull: match groups.grouping {
                Grouping::MutualFriends => 0.04,
                Grouping::Servers => 0.15,
            },
            centroid_sums: Vec::new(),
        }
    }

    pub fn bodies(&self) -> &[Body] {
        &self.bodies
    }

    pub fn positions_by_id(&self, graph: &FriendGraph) -> HashMap<SharedString, Vec2> {
        graph
            .people
            .iter()
            .zip(&self.bodies)
            .map(|(person, body)| (person.id.clone(), body.pos))
            .collect()
    }

    pub fn is_settled(&self) -> bool {
        self.alpha < ALPHA_MIN && self.alpha_target < ALPHA_MIN
    }

    pub fn pin(&mut self, ix: usize, pos: Vec2) {
        self.bodies[ix].pinned = Some(pos);
        self.alpha_target = 0.3;
        self.alpha = self.alpha.max(0.3);
    }

    pub fn unpin(&mut self, ix: usize) {
        self.bodies[ix].pinned = None;
        self.alpha_target = 0.;
    }

    pub fn tick(&mut self) {
        self.alpha += (self.alpha_target - self.alpha) * ALPHA_DECAY_PER_TICK;
        let alpha = self.alpha;

        self.apply_links(alpha);
        self.apply_charge(alpha);
        self.apply_center(alpha);
        self.apply_clusters(alpha);
        self.apply_collision();

        for body in &mut self.bodies {
            if let Some(pos) = body.pinned {
                body.pos = pos;
                body.vel = Vec2::default();
            } else {
                body.vel.x *= 1. - VELOCITY_DECAY_PER_TICK;
                body.vel.y *= 1. - VELOCITY_DECAY_PER_TICK;
                body.pos.x += body.vel.x;
                body.pos.y += body.vel.y;
            }
        }
    }

    fn apply_links(&mut self, alpha: f32) {
        for link in &self.links {
            let source = &self.bodies[link.source];
            let target = &self.bodies[link.target];
            let mut dx = target.pos.x + target.vel.x - source.pos.x - source.vel.x;
            let mut dy = target.pos.y + target.vel.y - source.pos.y - source.vel.y;
            if dx == 0. && dy == 0. {
                dx = jiggle(link.source);
                dy = jiggle(link.target);
            }
            let length = (dx * dx + dy * dy).sqrt();
            let correction = (length - link.distance) / length * alpha * link.strength;
            dx *= correction;
            dy *= correction;
            let target = &mut self.bodies[link.target];
            target.vel.x -= dx * link.source_share;
            target.vel.y -= dy * link.source_share;
            let source = &mut self.bodies[link.source];
            source.vel.x += dx * (1. - link.source_share);
            source.vel.y += dy * (1. - link.source_share);
        }
    }

    fn apply_charge(&mut self, alpha: f32) {
        let n = self.bodies.len();
        for i in 0..n {
            for j in (i + 1)..n {
                let first = self.bodies[i].pos;
                let second = self.bodies[j].pos;
                let mut dx = second.x - first.x;
                let mut dy = second.y - first.y;
                let mut distance_squared = dx * dx + dy * dy;
                if distance_squared >= CHARGE_RANGE * CHARGE_RANGE {
                    continue;
                }
                if distance_squared == 0. {
                    dx = jiggle(i + j);
                    dy = jiggle(i * 31 + j);
                    distance_squared = dx * dx + dy * dy;
                }
                let softened_distance_squared = distance_squared.max(1.);
                let force = CHARGE * alpha / softened_distance_squared;
                self.bodies[i].vel.x += dx * force;
                self.bodies[i].vel.y += dy * force;
                self.bodies[j].vel.x -= dx * force;
                self.bodies[j].vel.y -= dy * force;
            }
        }
    }

    fn apply_center(&mut self, alpha: f32) {
        for body in &mut self.bodies {
            body.vel.x -= body.pos.x * CENTER_PULL * alpha;
            body.vel.y -= body.pos.y * CENTER_PULL * alpha;
        }
    }

    fn apply_clusters(&mut self, alpha: f32) {
        self.centroid_sums.clear();
        for body in &self.bodies {
            let Some(group) = body.group else { continue };
            if self.centroid_sums.len() <= group {
                self.centroid_sums.resize(group + 1, (0., 0., 0.));
            }
            let centroid = &mut self.centroid_sums[group];
            centroid.0 += body.pos.x;
            centroid.1 += body.pos.y;
            centroid.2 += 1.;
        }
        for centroid in &mut self.centroid_sums {
            if centroid.2 > 0. {
                centroid.0 /= centroid.2;
                centroid.1 /= centroid.2;
            }
        }

        for body in &mut self.bodies {
            let Some(group) = body.group else { continue };
            let (cx, cy, _) = self.centroid_sums[group];
            body.vel.x += (cx - body.pos.x) * alpha * self.cluster_pull;
            body.vel.y += (cy - body.pos.y) * alpha * self.cluster_pull;
            for (other, &(ox, oy, count)) in self.centroid_sums.iter().enumerate() {
                if other == group || count == 0. {
                    continue;
                }
                let dx = body.pos.x - ox;
                let dy = body.pos.y - oy;
                let distance = (dx * dx + dy * dy).sqrt().max(1.);
                let push = count * alpha * 3. / distance;
                body.vel.x += dx / distance * push;
                body.vel.y += dy / distance * push;
            }
        }
    }

    fn apply_collision(&mut self) {
        let n = self.bodies.len();
        for i in 0..n {
            for j in (i + 1)..n {
                let first = &self.bodies[i];
                let second = &self.bodies[j];
                let radius_a = first.radius + LABEL_COLLIDE_PADDING;
                let radius_b = second.radius + LABEL_COLLIDE_PADDING;
                let min_distance = radius_a + radius_b;
                let mut dx = (first.pos.x + first.vel.x) - (second.pos.x + second.vel.x);
                let mut dy = (first.pos.y + first.vel.y) - (second.pos.y + second.vel.y);
                let mut distance_squared = dx * dx + dy * dy;
                if distance_squared >= min_distance * min_distance {
                    continue;
                }
                if distance_squared == 0. {
                    dx = jiggle(i + j);
                    dy = jiggle(i * 17 + j);
                    distance_squared = dx * dx + dy * dy;
                }
                let distance = distance_squared.sqrt();
                let overlap = (min_distance - distance) / distance;
                dx *= overlap;
                dy *= overlap;
                let smaller_moves_more_share =
                    radius_b * radius_b / (radius_a * radius_a + radius_b * radius_b);
                self.bodies[i].vel.x += dx * smaller_moves_more_share;
                self.bodies[i].vel.y += dy * smaller_moves_more_share;
                self.bodies[j].vel.x -= dx * (1. - smaller_moves_more_share);
                self.bodies[j].vel.y -= dy * (1. - smaller_moves_more_share);
            }
        }
    }
}

pub fn node_radius(groups: &Groups, ix: usize) -> f32 {
    match groups.grouping {
        Grouping::MutualFriends => 12. + groups.bridge[ix] * 10.,
        Grouping::Servers => 12.,
    }
}

fn phyllotaxis(ix: usize) -> Vec2 {
    let golden_angle = std::f32::consts::PI * (3. - 5f32.sqrt());
    let radius = PHYLLOTAXIS_RADIUS * (0.5 + ix as f32).sqrt();
    let angle = ix as f32 * golden_angle;
    Vec2::new(radius * angle.cos(), radius * angle.sin())
}

fn jiggle(seed: usize) -> f32 {
    ((seed as f32 * 12.9898).sin() * 43_758.547).fract() * 1e-3 + 1e-4
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{Snapshot, SnapshotFriend};

    fn snapshot(edges: &[(&str, &[&str])]) -> Snapshot {
        Snapshot {
            nodes: edges
                .iter()
                .map(|(id, mutuals)| SnapshotFriend {
                    id: id.to_string(),
                    username: id.to_string(),
                    display_name: None,
                    avatar: None,
                    mutuals: mutuals.iter().map(ToString::to_string).collect(),
                    guilds: Vec::new(),
                })
                .collect(),
            ..Default::default()
        }
    }

    fn settle(layout: &mut Layout) -> usize {
        let mut ticks = 0;
        while !layout.is_settled() {
            layout.tick();
            ticks += 1;
            assert!(ticks < 1000, "layout never settled");
        }
        ticks
    }

    fn distance(from: Vec2, to: Vec2) -> f32 {
        ((from.x - to.x).powi(2) + (from.y - to.y).powi(2)).sqrt()
    }

    #[test]
    fn settles_without_overlaps() {
        let graph = FriendGraph::from_snapshot(&snapshot(&[
            ("a", &["b", "c"]),
            ("b", &["a", "c"]),
            ("c", &["a", "b"]),
            ("d", &[]),
            ("e", &[]),
        ]));
        let groups = Groups::new(&graph, Grouping::MutualFriends);
        let mut layout = Layout::new(&graph, &groups, &HashMap::new());
        settle(&mut layout);

        let bodies = layout.bodies();
        for (i, first) in bodies.iter().enumerate() {
            assert!(first.pos.x.is_finite() && first.pos.y.is_finite());
            for second in &bodies[i + 1..] {
                let gap = distance(first.pos, second.pos);
                assert!(
                    gap > first.radius + second.radius,
                    "nodes overlap at distance {gap}"
                );
            }
        }
    }

    #[test]
    fn streamed_updates_keep_people_in_place() {
        let first = FriendGraph::from_snapshot(&snapshot(&[("a", &["b"]), ("b", &["a"])]));
        let groups = Groups::new(&first, Grouping::MutualFriends);
        let mut layout = Layout::new(&first, &groups, &HashMap::new());
        settle(&mut layout);
        let before = layout.positions_by_id(&first);

        let second = FriendGraph::from_snapshot(&snapshot(&[
            ("a", &["b", "c"]),
            ("b", &["a"]),
            ("c", &["a"]),
            ("d", &[]),
        ]));
        let groups = Groups::new(&second, Grouping::MutualFriends);
        let layout = Layout::new(&second, &groups, &before);

        assert_eq!(layout.bodies()[0].pos, before[&SharedString::from("a")]);
        assert_eq!(layout.bodies()[1].pos, before[&SharedString::from("b")]);
        let placed_friend = layout.bodies()[0].pos;
        let newcomer = layout.bodies()[2].pos;
        assert!(distance(placed_friend, newcomer) < 20.);
        assert_eq!(layout.alpha, 0.5);
    }

    #[test]
    fn pinned_people_stay_put() {
        let graph = FriendGraph::from_snapshot(&snapshot(&[("a", &["b"]), ("b", &["a"])]));
        let groups = Groups::new(&graph, Grouping::MutualFriends);
        let mut layout = Layout::new(&graph, &groups, &HashMap::new());
        layout.pin(0, Vec2::new(500., -300.));
        for _ in 0..50 {
            layout.tick();
        }
        assert_eq!(layout.bodies()[0].pos, Vec2::new(500., -300.));
        assert!(!layout.is_settled());
        layout.unpin(0);
        settle(&mut layout);
    }
}
