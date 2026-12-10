use std::collections::{HashMap, HashSet};

use gpui_kit::SharedString;
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization as _;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Snapshot {
    pub nodes: Vec<SnapshotFriend>,
    #[serde(default)]
    pub servers: HashMap<String, SnapshotServer>,
    #[serde(default)]
    pub progress: Option<Progress>,
}

impl Snapshot {
    pub fn has_friends(&self) -> bool {
        !self.nodes.is_empty()
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SnapshotFriend {
    pub id: String,
    pub username: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub mutuals: Vec<String>,
    #[serde(default)]
    pub guilds: Vec<SnapshotGuild>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SnapshotGuild {
    pub id: String,
    #[serde(default)]
    pub nick: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SnapshotServer {
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Progress {
    pub done: u32,
    pub total: u32,
    #[serde(default)]
    pub stopped: bool,
}

impl Progress {
    pub fn is_finished(&self) -> bool {
        self.stopped || self.done >= self.total
    }
}

pub struct Person {
    pub id: SharedString,
    pub username: SharedString,
    pub display_name: SharedString,
    pub avatar: Option<SharedString>,
    pub mutuals: Vec<usize>,
    pub servers: Vec<usize>,
    search_key: String,
}

pub struct Server {
    pub name: SharedString,
    pub icon: Option<SharedString>,
    pub members: Vec<usize>,
}

pub struct FriendGraph {
    pub people: Vec<Person>,
    pub servers: Vec<Server>,
    pub links: Vec<(usize, usize)>,
}

impl FriendGraph {
    pub fn from_snapshot(snapshot: &Snapshot) -> Self {
        let index: HashMap<&str, usize> = snapshot
            .nodes
            .iter()
            .enumerate()
            .map(|(ix, friend)| (friend.id.as_str(), ix))
            .collect();

        let mut server_ix: HashMap<&str, usize> = HashMap::new();
        let mut server_ids: Vec<&str> = Vec::new();
        let mut members: Vec<Vec<usize>> = Vec::new();
        for (person, friend) in snapshot.nodes.iter().enumerate() {
            for guild in &friend.guilds {
                let ix = *server_ix.entry(guild.id.as_str()).or_insert_with(|| {
                    server_ids.push(guild.id.as_str());
                    members.push(Vec::new());
                    server_ids.len() - 1
                });
                if members[ix].last() != Some(&person) {
                    members[ix].push(person);
                }
            }
        }
        let mut order: Vec<usize> = (0..server_ids.len()).collect();
        order.sort_by_key(|&ix| std::cmp::Reverse(members[ix].len()));
        let mut rank = vec![0; order.len()];
        for (new_ix, &old_ix) in order.iter().enumerate() {
            rank[old_ix] = new_ix;
        }
        let servers = order
            .iter()
            .map(|&ix| {
                let info = snapshot.servers.get(server_ids[ix]);
                Server {
                    name: info.map_or_else(
                        || "Unknown server".into(),
                        |server| SharedString::from(server.name.clone()),
                    ),
                    icon: info.and_then(|server| server.icon.clone().map(Into::into)),
                    members: std::mem::take(&mut members[ix]),
                }
            })
            .collect();

        let mut people = snapshot
            .nodes
            .iter()
            .map(|friend| {
                let display_name = friend
                    .display_name
                    .clone()
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| friend.username.clone());
                let mutuals: Vec<usize> = friend
                    .mutuals
                    .iter()
                    .filter_map(|id| index.get(id.as_str()).copied())
                    .collect();
                let mut servers: Vec<usize> = friend
                    .guilds
                    .iter()
                    .map(|guild| rank[server_ix[guild.id.as_str()]])
                    .collect();
                dedup_in_order(&mut servers);
                Person {
                    id: friend.id.clone().into(),
                    search_key: format!(
                        "{}\n{}",
                        fold_for_search(&friend.username),
                        fold_for_search(&display_name)
                    ),
                    username: friend.username.clone().into(),
                    display_name: display_name.into(),
                    avatar: friend.avatar.clone().map(Into::into),
                    mutuals,
                    servers,
                }
            })
            .collect::<Vec<_>>();

        let mut seen = HashSet::new();
        let mut links = Vec::new();
        for (person_ix, person) in people.iter().enumerate() {
            for &friend_ix in &person.mutuals {
                let pair = (person_ix.min(friend_ix), person_ix.max(friend_ix));
                if person_ix != friend_ix && seen.insert(pair) {
                    links.push((person_ix, friend_ix));
                }
            }
        }
        for person in &mut people {
            person.mutuals.clear();
        }
        for &(source, target) in &links {
            people[source].mutuals.push(target);
            people[target].mutuals.push(source);
        }

        Self {
            people,
            servers,
            links,
        }
    }

    pub fn search(&self, query: &str) -> Option<HashSet<usize>> {
        let query = fold_for_search(query.trim());
        if query.is_empty() {
            return None;
        }
        Some(
            self.people
                .iter()
                .enumerate()
                .filter(|(_, person)| person.search_key.contains(&query))
                .map(|(ix, _)| ix)
                .collect(),
        )
    }
}

fn dedup_in_order(values: &mut Vec<usize>) {
    let mut seen = HashSet::new();
    values.retain(|value| seen.insert(*value));
}

const COMBINING_DIACRITICS: std::ops::RangeInclusive<char> = '\u{0300}'..='\u{036f}';

fn fold_for_search(text: &str) -> String {
    text.nfd()
        .filter(|character| !COMBINING_DIACRITICS.contains(character))
        .flat_map(char::to_lowercase)
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Grouping {
    #[default]
    MutualFriends,
    Servers,
}

pub struct Group {
    pub members: Vec<usize>,
    pub server: Option<usize>,
}

pub struct Groups {
    pub grouping: Grouping,
    pub all: Vec<Group>,
    pub of_person: Vec<Option<usize>>,
    pub bridge: Vec<f32>,
    pub ungrouped: Vec<usize>,
}

impl Groups {
    pub fn new(graph: &FriendGraph, grouping: Grouping) -> Self {
        let of_person = match grouping {
            Grouping::MutualFriends => cluster_by_mutual_friends(graph),
            Grouping::Servers => cluster_by_servers(graph),
        };

        let group_count = of_person
            .iter()
            .flatten()
            .map(|group| group + 1)
            .max()
            .unwrap_or(0);
        let mut groups: Vec<Group> = (0..group_count)
            .map(|ix| Group {
                members: Vec::new(),
                server: (grouping == Grouping::Servers).then_some(ix),
            })
            .collect();
        let mut ungrouped = Vec::new();
        for (person, group) in of_person.iter().enumerate() {
            match group {
                Some(group) => groups[*group].members.push(person),
                None => ungrouped.push(person),
            }
        }

        let mut remap = vec![None; groups.len()];
        let mut kept = Vec::new();
        for (old_ix, group) in groups.into_iter().enumerate() {
            if !group.members.is_empty() {
                remap[old_ix] = Some(kept.len());
                kept.push(group);
            }
        }
        let of_person: Vec<Option<usize>> = of_person
            .into_iter()
            .map(|group| group.and_then(|old_ix| remap[old_ix]))
            .collect();

        let bridge = bridge_scores(graph, &of_person);
        Self {
            grouping,
            all: kept,
            of_person,
            bridge,
            ungrouped,
        }
    }
}

fn cluster_by_mutual_friends(graph: &FriendGraph) -> Vec<Option<usize>> {
    let n = graph.people.len();
    let mut adjacency: Vec<Vec<(usize, f64)>> = graph
        .people
        .iter()
        .map(|person| person.mutuals.iter().map(|&mutual| (mutual, 1.)).collect())
        .collect();
    let mut self_loops = vec![0.; n];
    let mut membership: Vec<usize> = (0..n).collect();

    loop {
        let community = louvain_pass(&adjacency, &self_loops);
        let count = community.iter().max().map_or(0, |last| last + 1);
        if count == adjacency.len() {
            break;
        }
        for member_community in &mut membership {
            *member_community = community[*member_community];
        }
        let mut next_adjacency: Vec<HashMap<usize, f64>> = vec![HashMap::new(); count];
        let mut next_loops = vec![0.; count];
        for (node, edges) in adjacency.iter().enumerate() {
            let own = community[node];
            next_loops[own] += self_loops[node];
            for &(other, weight) in edges {
                let neighbor = community[other];
                if own == neighbor {
                    let counted_from_both_ends = weight / 2.;
                    next_loops[own] += counted_from_both_ends;
                } else {
                    *next_adjacency[own].entry(neighbor).or_default() += weight;
                }
            }
        }
        adjacency = next_adjacency
            .into_iter()
            .map(|edges| {
                let mut edges: Vec<_> = edges.into_iter().collect();
                edges.sort_by_key(|&(other, _)| other);
                edges
            })
            .collect();
        self_loops = next_loops;
    }

    let mut sizes: Vec<(usize, usize)> = Vec::new();
    for (ix, &member_community) in membership.iter().enumerate() {
        if graph.people[ix].mutuals.is_empty() {
            continue;
        }
        match sizes
            .iter_mut()
            .find(|(community, _)| *community == member_community)
        {
            Some((_, size)) => *size += 1,
            None => sizes.push((member_community, 1)),
        }
    }
    sizes.sort_by_key(|&(_, size)| std::cmp::Reverse(size));
    let cluster_of: HashMap<usize, usize> = sizes
        .iter()
        .enumerate()
        .map(|(cluster, &(community, _))| (community, cluster))
        .collect();

    membership
        .iter()
        .enumerate()
        .map(|(ix, community)| {
            if graph.people[ix].mutuals.is_empty() {
                None
            } else {
                cluster_of.get(community).copied()
            }
        })
        .collect()
}

const MIN_MODULARITY_GAIN: f64 = 1e-12;
const MAX_LOUVAIN_SWEEPS: usize = 100;

fn louvain_pass(adjacency: &[Vec<(usize, f64)>], self_loops: &[f64]) -> Vec<usize> {
    let n = adjacency.len();
    let degree: Vec<f64> = (0..n)
        .map(|i| adjacency[i].iter().map(|&(_, w)| w).sum::<f64>() + 2. * self_loops[i])
        .collect();
    let two_m: f64 = degree.iter().sum();
    let mut community: Vec<usize> = (0..n).collect();
    if two_m == 0. {
        return community;
    }
    let mut total: Vec<f64> = degree.clone();
    let mut links_to: HashMap<usize, f64> = HashMap::new();
    let mut order: Vec<usize> = Vec::new();

    for _ in 0..MAX_LOUVAIN_SWEEPS {
        let mut moved = false;
        for node in 0..n {
            let own = community[node];
            total[own] -= degree[node];

            links_to.clear();
            order.clear();
            for &(other, weight) in &adjacency[node] {
                let neighbor = community[other];
                let entry = links_to.entry(neighbor).or_insert_with(|| {
                    order.push(neighbor);
                    0.
                });
                *entry += weight;
            }
            let gain = |target: usize, links: f64| links - total[target] * degree[node] / two_m;

            let mut best = (own, gain(own, links_to.get(&own).copied().unwrap_or(0.)));
            for &candidate in &order {
                let candidate_gain = gain(candidate, links_to[&candidate]);
                if candidate_gain > best.1 + MIN_MODULARITY_GAIN {
                    best = (candidate, candidate_gain);
                }
            }
            total[best.0] += degree[node];
            if best.0 != own {
                community[node] = best.0;
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }

    let mut renumber: HashMap<usize, usize> = HashMap::new();
    community
        .iter()
        .map(|own| {
            let next = renumber.len();
            *renumber.entry(*own).or_insert(next)
        })
        .collect()
}

fn cluster_by_servers(graph: &FriendGraph) -> Vec<Option<usize>> {
    graph
        .people
        .iter()
        .map(|person| {
            let mut best: Option<usize> = None;
            for &server in &person.servers {
                let members = graph.servers[server].members.len();
                if best.is_none_or(|current| members > graph.servers[current].members.len()) {
                    best = Some(server);
                }
            }
            best
        })
        .collect()
}

fn bridge_scores(graph: &FriendGraph, of_person: &[Option<usize>]) -> Vec<f32> {
    let mut scores: Vec<f32> = graph
        .people
        .iter()
        .enumerate()
        .map(|(ix, person)| {
            if person.mutuals.is_empty() {
                return 0.;
            }
            let outside = person
                .mutuals
                .iter()
                .filter(|&&friend| of_person[friend] != of_person[ix])
                .count();
            let total = person.mutuals.len() as f32;
            outside as f32 / total * (total + 1.).log2()
        })
        .collect();
    let max = scores.iter().copied().fold(0., f32::max);
    if max > 0. {
        for score in &mut scores {
            *score /= max;
        }
    }
    scores
}

#[cfg(test)]
mod tests {
    use super::*;

    fn friend(id: &str, mutuals: &[&str], guilds: &[&str]) -> SnapshotFriend {
        SnapshotFriend {
            id: id.into(),
            username: id.into(),
            display_name: None,
            avatar: None,
            mutuals: mutuals.iter().map(ToString::to_string).collect(),
            guilds: guilds
                .iter()
                .map(|guild| SnapshotGuild {
                    id: (*guild).to_string(),
                    nick: None,
                })
                .collect(),
        }
    }

    fn graph(nodes: Vec<SnapshotFriend>) -> FriendGraph {
        FriendGraph::from_snapshot(&Snapshot {
            nodes,
            ..Default::default()
        })
    }

    fn two_triangles() -> FriendGraph {
        graph(vec![
            friend("a", &["b", "c"], &["s1"]),
            friend("b", &["a", "c"], &["s1"]),
            friend("c", &["a", "b", "d"], &["s1", "s2"]),
            friend("d", &["c", "e", "f"], &["s2"]),
            friend("e", &["d", "f"], &["s2"]),
            friend("f", &["d", "e"], &[]),
            friend("g", &[], &["s3"]),
        ])
    }

    #[test]
    fn links_are_unique_and_ignore_unknown_friends() {
        let graph = graph(vec![
            friend("a", &["b", "stranger", "b"], &[]),
            friend("b", &["a"], &[]),
        ]);
        assert_eq!(graph.links, vec![(0, 1)]);
        assert_eq!(graph.people[0].mutuals, vec![1]);
    }

    #[test]
    fn mutual_friend_clusters_split_the_triangles() {
        let graph = two_triangles();
        let groups = Groups::new(&graph, Grouping::MutualFriends);
        let of_person = &groups.of_person;
        assert_eq!(of_person[0], of_person[1]);
        assert_eq!(of_person[1], of_person[2]);
        assert_eq!(of_person[3], of_person[4]);
        assert_eq!(of_person[4], of_person[5]);
        assert_ne!(of_person[0], of_person[3]);
        assert_eq!(of_person[6], None);
        assert_eq!(groups.all.len(), 2);
        assert_eq!(groups.ungrouped, vec![6]);
    }

    #[test]
    fn bridge_scores_peak_at_the_link_between_clusters() {
        let graph = two_triangles();
        let groups = Groups::new(&graph, Grouping::MutualFriends);
        let top = (0..graph.people.len())
            .max_by(|&first, &second| groups.bridge[first].total_cmp(&groups.bridge[second]))
            .unwrap();
        assert!(top == 2 || top == 3);
        assert_eq!(groups.bridge[top], 1.);
        assert_eq!(groups.bridge[0], 0.);
        assert_eq!(groups.bridge[6], 0.);
    }

    #[test]
    fn server_grouping_picks_the_most_shared_server() {
        let graph = two_triangles();
        let groups = Groups::new(&graph, Grouping::Servers);
        assert_eq!(graph.servers[0].members, vec![0, 1, 2]);
        assert_eq!(groups.of_person[2], Some(0));
        assert_eq!(groups.of_person[3], groups.of_person[4]);
        assert_eq!(groups.of_person[5], None);
        assert_eq!(groups.of_person[6], Some(2));
        assert_eq!(groups.all[0].members, vec![0, 1, 2]);
    }

    #[test]
    fn search_ignores_case_and_accents() {
        let mut nodes = vec![friend("1", &[], &[]), friend("2", &[], &[])];
        nodes[0].username = "zoe".into();
        nodes[1].display_name = Some("Zoë Smith".into());
        let graph = graph(nodes);
        assert_eq!(graph.search("ZOË"), Some(HashSet::from([0, 1])));
        assert_eq!(graph.search("  "), None);
        assert_eq!(graph.search("smith"), Some(HashSet::from([1])));
    }
}
