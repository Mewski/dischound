//! Force-directed layout for the friend graph.
//!
//! Follows d3-force's model (velocity Verlet with an exponentially cooling
//! `alpha`) with forces tuned for friend networks: links between mutual
//! friends, repulsion between everyone, collision by node radius, a weak pull
//! to the origin, and a pull toward each group's centroid with a push away
//! from other groups so clusters separate.
//!
//! The layout is rebuilt whenever new data streams in. People who were already
//! placed keep their position, and newcomers start next to the mutual friends
//! they have on screen, so the picture grows in place instead of resetting.

use std::collections::HashMap;

use gpui_kit::SharedString;

use crate::graph::{FriendGraph, Grouping, Groups};

const ALPHA_MIN: f32 = 0.001;
/// Cools from 1 to `ALPHA_MIN` in 300 ticks, as d3 does.
const ALPHA_DECAY: f32 = 0.022_76;
/// Fraction of velocity lost per tick.
const VELOCITY_DECAY: f32 = 0.4;
const CHARGE: f32 = -200.;
const CHARGE_RANGE: f32 = 400.;
const CENTER_PULL: f32 = 0.02;
/// Extra space kept around each node so labels do not collide.
const COLLIDE_PADDING: f32 = 14.;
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
    /// Share of the correction applied to the source, from relative degree.
    bias: f32,
}

pub struct Layout {
    bodies: Vec<Body>,
    links: Vec<Link>,
    alpha: f32,
    alpha_target: f32,
    cluster_pull: f32,
    /// Reused per tick: (sum x, sum y, count) per group.
    centroids: Vec<(f32, f32, f32)>,
}

impl Layout {
    /// Lays out `graph`, keeping positions from `previous` (by person id).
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

        // Newcomers go next to their placed mutual friends; with none placed,
        // on a sunflower spiral around the origin, which spreads them evenly
        // and deterministically.
        let placed: Vec<bool> = graph
            .people
            .iter()
            .map(|person| previous.contains_key(&person.id))
            .collect();
        let kept = placed.iter().filter(|p| **p).count();
        for (ix, person) in graph.people.iter().enumerate() {
            if placed[ix] {
                continue;
            }
            let (sum, count) = person.mutuals.iter().filter(|&&m| placed[m]).fold(
                (Vec2::default(), 0.),
                |(sum, count), &m| {
                    let pos = bodies[m].pos;
                    (Vec2::new(sum.x + pos.x, sum.y + pos.y), count + 1.)
                },
            );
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
                .map(|p| p.mutuals.len().max(1) as f32)
                .collect();
            for &(source, target) in &graph.links {
                let same_group = bodies[source].group == bodies[target].group;
                links.push(Link {
                    source,
                    target,
                    distance: if same_group { 90. } else { 200. },
                    strength: if same_group { 0.3 } else { 0.02 },
                    bias: degree[source] / (degree[source] + degree[target]),
                });
            }
        }

        // A mostly known layout only needs to settle the changes.
        let alpha = if bodies.is_empty() || kept * 2 < bodies.len() {
            1.
        } else {
            0.5
        };

        Self {
            bodies,
            links,
            alpha,
            alpha_target: 0.,
            cluster_pull: match groups.grouping {
                Grouping::MutualFriends => 0.04,
                Grouping::Servers => 0.15,
            },
            centroids: Vec::new(),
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

    /// Whether the layout has cooled down and stopped moving.
    pub fn is_settled(&self) -> bool {
        self.alpha < ALPHA_MIN && self.alpha_target < ALPHA_MIN
    }

    /// Holds a person at `pos` (while dragged) and keeps the layout warm so
    /// neighbours follow.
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
        self.alpha += (self.alpha_target - self.alpha) * ALPHA_DECAY;
        let alpha = self.alpha;

        self.apply_links(alpha);
        self.apply_charge(alpha);
        self.apply_center(alpha);
        self.apply_clusters(alpha);
        self.apply_collision();

        for body in &mut self.bodies {
            match body.pinned {
                Some(pos) => {
                    body.pos = pos;
                    body.vel = Vec2::default();
                }
                None => {
                    body.vel.x *= 1. - VELOCITY_DECAY;
                    body.vel.y *= 1. - VELOCITY_DECAY;
                    body.pos.x += body.vel.x;
                    body.pos.y += body.vel.y;
                }
            }
        }
    }

    fn apply_links(&mut self, alpha: f32) {
        for link in &self.links {
            let (s, t) = (&self.bodies[link.source], &self.bodies[link.target]);
            let mut dx = t.pos.x + t.vel.x - s.pos.x - s.vel.x;
            let mut dy = t.pos.y + t.vel.y - s.pos.y - s.vel.y;
            if dx == 0. && dy == 0. {
                dx = jiggle(link.source);
                dy = jiggle(link.target);
            }
            let len = (dx * dx + dy * dy).sqrt();
            let k = (len - link.distance) / len * alpha * link.strength;
            dx *= k;
            dy *= k;
            let t = &mut self.bodies[link.target];
            t.vel.x -= dx * link.bias;
            t.vel.y -= dy * link.bias;
            let s = &mut self.bodies[link.source];
            s.vel.x += dx * (1. - link.bias);
            s.vel.y += dy * (1. - link.bias);
        }
    }

    /// Pairwise repulsion within `CHARGE_RANGE`. Friend lists are capped at
    /// 1000 by Discord, which keeps the quadratic loop cheap.
    fn apply_charge(&mut self, alpha: f32) {
        let n = self.bodies.len();
        for i in 0..n {
            for j in (i + 1)..n {
                let (a, b) = (self.bodies[i].pos, self.bodies[j].pos);
                let mut dx = b.x - a.x;
                let mut dy = b.y - a.y;
                let mut d2 = dx * dx + dy * dy;
                if d2 >= CHARGE_RANGE * CHARGE_RANGE {
                    continue;
                }
                if d2 == 0. {
                    dx = jiggle(i + j);
                    dy = jiggle(i * 31 + j);
                    d2 = dx * dx + dy * dy;
                }
                // Avoid huge kicks between nearly overlapping nodes.
                let d2 = d2.max(1.);
                let w = CHARGE * alpha / d2;
                self.bodies[i].vel.x += dx * w;
                self.bodies[i].vel.y += dy * w;
                self.bodies[j].vel.x -= dx * w;
                self.bodies[j].vel.y -= dy * w;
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
        self.centroids.clear();
        for body in &self.bodies {
            let Some(group) = body.group else { continue };
            if self.centroids.len() <= group {
                self.centroids.resize(group + 1, (0., 0., 0.));
            }
            let c = &mut self.centroids[group];
            c.0 += body.pos.x;
            c.1 += body.pos.y;
            c.2 += 1.;
        }
        for c in &mut self.centroids {
            if c.2 > 0. {
                c.0 /= c.2;
                c.1 /= c.2;
            }
        }

        for body in &mut self.bodies {
            let Some(group) = body.group else { continue };
            let (cx, cy, _) = self.centroids[group];
            body.vel.x += (cx - body.pos.x) * alpha * self.cluster_pull;
            body.vel.y += (cy - body.pos.y) * alpha * self.cluster_pull;
            for (other, &(ox, oy, count)) in self.centroids.iter().enumerate() {
                if other == group || count == 0. {
                    continue;
                }
                let dx = body.pos.x - ox;
                let dy = body.pos.y - oy;
                let dist = (dx * dx + dy * dy).sqrt().max(1.);
                let push = count * alpha * 3. / dist;
                body.vel.x += dx / dist * push;
                body.vel.y += dy / dist * push;
            }
        }
    }

    /// Separates overlapping nodes, using next-tick positions as d3 does.
    fn apply_collision(&mut self) {
        let n = self.bodies.len();
        for i in 0..n {
            for j in (i + 1)..n {
                let (a, b) = (&self.bodies[i], &self.bodies[j]);
                let ra = a.radius + COLLIDE_PADDING;
                let rb = b.radius + COLLIDE_PADDING;
                let r = ra + rb;
                let mut dx = (a.pos.x + a.vel.x) - (b.pos.x + b.vel.x);
                let mut dy = (a.pos.y + a.vel.y) - (b.pos.y + b.vel.y);
                let mut d2 = dx * dx + dy * dy;
                if d2 >= r * r {
                    continue;
                }
                if d2 == 0. {
                    dx = jiggle(i + j);
                    dy = jiggle(i * 17 + j);
                    d2 = dx * dx + dy * dy;
                }
                let d = d2.sqrt();
                let k = (r - d) / d;
                dx *= k;
                dy *= k;
                // The smaller node moves more.
                let share = rb * rb / (ra * ra + rb * rb);
                self.bodies[i].vel.x += dx * share;
                self.bodies[i].vel.y += dy * share;
                self.bodies[j].vel.x -= dx * (1. - share);
                self.bodies[j].vel.y -= dy * (1. - share);
            }
        }
    }
}

/// World-space radius of a person's node: larger for strong bridges when
/// grouping by mutual friends.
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

/// A tiny deterministic offset to separate coincident points.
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
                    mutuals: mutuals.iter().map(|m| m.to_string()).collect(),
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
        for (i, a) in bodies.iter().enumerate() {
            assert!(a.pos.x.is_finite() && a.pos.y.is_finite());
            for b in &bodies[i + 1..] {
                let d = ((a.pos.x - b.pos.x).powi(2) + (a.pos.y - b.pos.y).powi(2)).sqrt();
                assert!(d > a.radius + b.radius, "nodes overlap at distance {d}");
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
        // The newcomer starts next to its one placed mutual friend.
        let a = layout.bodies()[0].pos;
        let c = layout.bodies()[2].pos;
        assert!(((a.x - c.x).powi(2) + (a.y - c.y).powi(2)).sqrt() < 20.);
        // Mostly known layouts only reheat partway.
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
