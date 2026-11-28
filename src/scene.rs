//! The graph as currently shown: data plus the active grouping, with the
//! names and colors groups are presented with.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

use gpui_kit::{
    App, Hsla, SharedString,
    component::{ActiveTheme as _, avatar::Avatar},
};

use crate::graph::{FriendGraph, Grouping, Groups};

#[derive(Clone)]
pub struct Scene {
    pub graph: Rc<FriendGraph>,
    pub groups: Rc<Groups>,
    labels: Rc<Vec<SharedString>>,
    /// Palette slot of each group. Kept stable across updates so a cluster
    /// does not change color every time more friends stream in.
    color_slots: Rc<Vec<usize>>,
}

impl Scene {
    /// Groups `graph`. With a `previous` scene of the same grouping, each
    /// group keeps the color of the earlier group it shares most people with.
    pub fn new(graph: Rc<FriendGraph>, grouping: Grouping, previous: Option<&Scene>) -> Self {
        let groups = Groups::new(&graph, grouping);
        let color_slots = color_slots(&graph, &groups, previous);
        let labels = groups
            .groups
            .iter()
            .enumerate()
            .map(|(ix, group)| match group.server {
                Some(server) => graph.servers[server].name.clone(),
                None => {
                    // Clusters are named after the member who knows the most
                    // people inside it.
                    let hub = group.members.iter().copied().max_by_key(|&person| {
                        let inside = graph.people[person]
                            .mutuals
                            .iter()
                            .filter(|&&m| groups.of_person[m] == Some(ix))
                            .count();
                        // Earliest member wins ties.
                        (inside, std::cmp::Reverse(person))
                    });
                    match hub {
                        Some(hub) => format!("{}’s cluster", graph.people[hub].display_name).into(),
                        None => "Empty cluster".into(),
                    }
                }
            })
            .collect();
        Self {
            graph,
            groups: Rc::new(groups),
            labels: Rc::new(labels),
            color_slots: Rc::new(color_slots),
        }
    }

    /// The categorical color of a group; people without a group are muted.
    pub fn group_color(&self, group: Option<usize>, cx: &App) -> Hsla {
        match group {
            Some(group) => palette_color(self.color_slots[group], cx),
            None => cx.theme().muted_foreground,
        }
    }

    pub fn grouping(&self) -> Grouping {
        self.groups.grouping
    }

    pub fn group_label(&self, group: Option<usize>) -> SharedString {
        match (group, self.grouping()) {
            (Some(group), _) => self.labels[group].clone(),
            (None, Grouping::MutualFriends) => "No mutual friends".into(),
            (None, Grouping::Servers) => "No shared servers".into(),
        }
    }

    /// How many clusters other than their own a person's mutual friends are
    /// in. Only meaningful when grouping by mutual friends.
    pub fn clusters_linked(&self, person: usize) -> usize {
        let own = self.groups.of_person[person];
        let mut seen: Vec<usize> = self.graph.people[person]
            .mutuals
            .iter()
            .filter_map(|&m| self.groups.of_person[m])
            .filter(|&group| Some(group) != own)
            .collect();
        seen.sort_unstable();
        seen.dedup();
        seen.len()
    }
}

fn color_slots(graph: &FriendGraph, groups: &Groups, previous: Option<&Scene>) -> Vec<usize> {
    let Some(previous) = previous.filter(|p| p.grouping() == groups.grouping) else {
        return (0..groups.groups.len()).collect();
    };
    let previous_slot: HashMap<&SharedString, usize> = previous
        .graph
        .people
        .iter()
        .zip(&previous.groups.of_person)
        .filter_map(|(person, group)| Some((&person.id, previous.color_slots[(*group)?])))
        .collect();

    let mut taken: HashSet<usize> = HashSet::new();
    let mut slots = vec![None; groups.groups.len()];
    // Largest groups claim their previous color first.
    for (ix, group) in groups.groups.iter().enumerate() {
        let mut votes: HashMap<usize, usize> = HashMap::new();
        for &person in &group.members {
            if let Some(&slot) = previous_slot.get(&graph.people[person].id) {
                *votes.entry(slot).or_default() += 1;
            }
        }
        let best = votes
            .into_iter()
            .filter(|(slot, _)| !taken.contains(slot))
            .max_by_key(|&(slot, count)| (count, std::cmp::Reverse(slot)));
        if let Some((slot, _)) = best {
            taken.insert(slot);
            slots[ix] = Some(slot);
        }
    }
    slots
        .into_iter()
        .map(|slot| {
            slot.unwrap_or_else(|| {
                let free = (0..)
                    .find(|s| !taken.contains(s))
                    .expect("slots are unbounded");
                taken.insert(free);
                free
            })
        })
        .collect()
}

/// Categorical colors from the theme's base hues, so both light and dark
/// themes keep them legible.
fn palette_color(slot: usize, cx: &App) -> Hsla {
    let theme = cx.theme();
    let palette = [
        theme.blue,
        theme.red,
        theme.green,
        theme.yellow,
        theme.magenta,
        theme.cyan,
        theme.blue_light,
        theme.red_light,
        theme.green_light,
        theme.yellow_light,
        theme.magenta_light,
        theme.cyan_light,
    ];
    palette[slot % palette.len()]
}

/// An avatar for a person or server, showing initials until (or unless) the
/// image loads.
pub fn avatar(name: &SharedString, image_url: Option<&SharedString>) -> Avatar {
    let avatar = Avatar::new().name(name.clone());
    match image_url {
        Some(url) => avatar.src(url.clone()),
        None => avatar,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{Snapshot, SnapshotFriend};

    fn graph(edges: &[(&str, &[&str])]) -> Rc<FriendGraph> {
        Rc::new(FriendGraph::from_snapshot(&Snapshot {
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
        }))
    }

    #[test]
    fn clusters_keep_their_color_when_ranks_change() {
        // A large triangle and a small pair.
        let before = Scene::new(
            graph(&[
                ("a", &["b", "c"]),
                ("b", &["a", "c"]),
                ("c", &["a", "b"]),
                ("x", &["y"]),
                ("y", &["x"]),
            ]),
            Grouping::MutualFriends,
            None,
        );
        let triangle_slot = before.color_slots[before.groups.of_person[0].unwrap()];
        let pair_slot = before.color_slots[before.groups.of_person[3].unwrap()];

        // The pair grows past the triangle, so the group order flips.
        let after = Scene::new(
            graph(&[
                ("a", &["b", "c"]),
                ("b", &["a", "c"]),
                ("c", &["a", "b"]),
                ("x", &["y", "z", "w"]),
                ("y", &["x", "z", "w"]),
                ("z", &["x", "y", "w"]),
                ("w", &["x", "y", "z"]),
            ]),
            Grouping::MutualFriends,
            Some(&before),
        );
        assert_eq!(after.groups.of_person[3], Some(0));
        assert_eq!(
            after.color_slots[after.groups.of_person[0].unwrap()],
            triangle_slot
        );
        assert_eq!(
            after.color_slots[after.groups.of_person[3].unwrap()],
            pair_slot
        );
    }
}
