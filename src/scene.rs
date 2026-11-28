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
    color_slots: Rc<Vec<usize>>,
}

impl Scene {
    pub fn new(graph: Rc<FriendGraph>, grouping: Grouping, previous: Option<&Scene>) -> Self {
        let groups = Groups::new(&graph, grouping);
        let color_slots = color_slots(&graph, &groups, previous);
        let labels = groups
            .all
            .iter()
            .enumerate()
            .map(|(ix, group)| {
                if let Some(server) = group.server {
                    graph.servers[server].name.clone()
                } else {
                    cluster_label(&graph, &groups, ix, &group.members)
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

    pub fn clusters_linked(&self, person: usize) -> usize {
        let own = self.groups.of_person[person];
        let mut seen: Vec<usize> = self.graph.people[person]
            .mutuals
            .iter()
            .filter_map(|&mutual| self.groups.of_person[mutual])
            .filter(|&group| Some(group) != own)
            .collect();
        seen.sort_unstable();
        seen.dedup();
        seen.len()
    }
}

fn cluster_label(
    graph: &FriendGraph,
    groups: &Groups,
    group: usize,
    members: &[usize],
) -> SharedString {
    let hub = members.iter().copied().max_by_key(|&person| {
        let mutuals_inside = graph.people[person]
            .mutuals
            .iter()
            .filter(|&&mutual| groups.of_person[mutual] == Some(group))
            .count();
        let earliest_first = std::cmp::Reverse(person);
        (mutuals_inside, earliest_first)
    });
    match hub {
        Some(hub) => format!("{}’s cluster", graph.people[hub].display_name).into(),
        None => "Empty cluster".into(),
    }
}

fn color_slots(graph: &FriendGraph, groups: &Groups, previous: Option<&Scene>) -> Vec<usize> {
    let Some(previous) = previous.filter(|previous| previous.grouping() == groups.grouping) else {
        return (0..groups.all.len()).collect();
    };
    let previous_slot: HashMap<&SharedString, usize> = previous
        .graph
        .people
        .iter()
        .zip(&previous.groups.of_person)
        .filter_map(|(person, group)| Some((&person.id, previous.color_slots[(*group)?])))
        .collect();

    let mut taken: HashSet<usize> = HashSet::new();
    let mut slots = vec![None; groups.all.len()];
    for (ix, group) in groups.all.iter().enumerate() {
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
                let free = (0..=taken.len())
                    .find(|slot| !taken.contains(slot))
                    .unwrap_or(taken.len());
                taken.insert(free);
                free
            })
        })
        .collect()
}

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
                    mutuals: mutuals.iter().map(ToString::to_string).collect(),
                    guilds: Vec::new(),
                })
                .collect(),
            ..Default::default()
        }))
    }

    #[test]
    fn clusters_keep_their_color_when_ranks_change() {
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
