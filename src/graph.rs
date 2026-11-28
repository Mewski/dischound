//! The friend graph: what the Vesktop plugin sends, and the groupings and
//! scores derived from it. Pure data; nothing here touches the UI.

use std::collections::{HashMap, HashSet};

use gpui_kit::SharedString;
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization as _;

/// One payload from the plugin. The plugin resends the whole accumulated
/// snapshot as it goes, so the latest one always replaces the previous.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Snapshot {
    pub nodes: Vec<SnapshotFriend>,
    #[serde(default)]
    pub servers: HashMap<String, SnapshotServer>,
    #[serde(default)]
    pub progress: Option<Progress>,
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
    /// The run ended before every friend was collected.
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
    /// Indices of friends this person is also friends with.
    pub mutuals: Vec<usize>,
    /// Indices into [`FriendGraph::servers`] of servers shared with you.
    pub servers: Vec<usize>,
    /// Username and display name folded for search.
    search_key: String,
}

pub struct Server {
    pub name: SharedString,
    pub icon: Option<SharedString>,
    /// Friends who are in this server, in friend order.
    pub members: Vec<usize>,
}

/// Your friends, the friendships between them, and the servers you share.
pub struct FriendGraph {
    pub people: Vec<Person>,
    /// Shared servers, most members first.
    pub servers: Vec<Server>,
    /// Each friendship between two of your friends, once.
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

        // Servers in order of first appearance, then stably by member count, so
        // ties keep a deterministic order.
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
                    name: info
                        .map(|server| SharedString::from(server.name.clone()))
                        .unwrap_or_else(|| "Unknown server".into()),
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

        // Friendship is mutual: if either side lists the other, both count it.
        let mut seen = HashSet::new();
        let mut links = Vec::new();
        for (a, person) in people.iter().enumerate() {
            for &b in &person.mutuals {
                if a != b && seen.insert((a.min(b), a.max(b))) {
                    links.push((a, b));
                }
            }
        }
        for person in &mut people {
            person.mutuals.clear();
        }
        for &(a, b) in &links {
            people[a].mutuals.push(b);
            people[b].mutuals.push(a);
        }

        Self {
            people,
            servers,
            links,
        }
    }

    /// People whose username or display name contains `query`, ignoring case
    /// and accents. `None` when the query is blank.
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

fn fold_for_search(text: &str) -> String {
    text.nfd()
        .filter(|c| !('\u{0300}'..='\u{036f}').contains(c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// How people are grouped into colored clusters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Grouping {
    /// Communities found from who is friends with whom.
    #[default]
    MutualFriends,
    /// Each person goes with the most popular server they share with you.
    Servers,
}

pub struct Group {
    pub members: Vec<usize>,
    /// The server that defines this group, for [`Grouping::Servers`].
    pub server: Option<usize>,
}

/// A grouping applied to a [`FriendGraph`]. Group indices are ordered by size,
/// largest first.
pub struct Groups {
    pub grouping: Grouping,
    pub groups: Vec<Group>,
    /// The group of each person; `None` when nothing places them in one.
    pub of_person: Vec<Option<usize>>,
    /// Bridge score of each person, from 0 to 1. See [`bridge_scores`].
    pub bridge: Vec<f32>,
    /// People without a group.
    pub ungrouped: Vec<usize>,
}

impl Groups {
    pub fn new(graph: &FriendGraph, grouping: Grouping) -> Self {
        let of_person = match grouping {
            Grouping::MutualFriends => cluster_by_mutual_friends(graph),
            Grouping::Servers => cluster_by_servers(graph),
        };

        let group_count = of_person.iter().flatten().map(|g| g + 1).max().unwrap_or(0);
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

        // Server groups keep the server's rank so the color and index follow
        // the server; drop servers nobody picked as their main one.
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
            .map(|group| group.and_then(|g| remap[g]))
            .collect();

        let bridge = bridge_scores(graph, &of_person);
        Self {
            grouping,
            groups: kept,
            of_person,
            bridge,
            ungrouped,
        }
    }
}

/// Communities found by the Louvain method: people are moved between
/// clusters while that raises modularity (more links inside clusters than
/// chance would give), then clusters are merged into single nodes and the
/// process repeats until nothing improves. Friends are visited in order, so
/// the result is deterministic. People without mutual friends get no cluster.
fn cluster_by_mutual_friends(graph: &FriendGraph) -> Vec<Option<usize>> {
    let n = graph.people.len();
    // Each level is a weighted graph; level 0 is the friend graph itself.
    let mut adjacency: Vec<Vec<(usize, f64)>> = graph
        .people
        .iter()
        .map(|person| person.mutuals.iter().map(|&m| (m, 1.)).collect())
        .collect();
    let mut self_loops = vec![0.; n];
    // Community of each original person.
    let mut membership: Vec<usize> = (0..n).collect();

    loop {
        let community = louvain_pass(&adjacency, &self_loops);
        let count = community.iter().max().map_or(0, |c| c + 1);
        if count == adjacency.len() {
            break;
        }
        for c in &mut membership {
            *c = community[*c];
        }
        let mut next_adjacency: Vec<HashMap<usize, f64>> = vec![HashMap::new(); count];
        let mut next_loops = vec![0.; count];
        for (node, edges) in adjacency.iter().enumerate() {
            let c = community[node];
            next_loops[c] += self_loops[node];
            for &(other, weight) in edges {
                let d = community[other];
                if c == d {
                    // Seen from both ends.
                    next_loops[c] += weight / 2.;
                } else {
                    *next_adjacency[c].entry(d).or_default() += weight;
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

    // Number clusters by size, largest first, among people with mutuals.
    let mut sizes: Vec<(usize, usize)> = Vec::new();
    for (ix, &c) in membership.iter().enumerate() {
        if graph.people[ix].mutuals.is_empty() {
            continue;
        }
        match sizes.iter_mut().find(|(community, _)| *community == c) {
            Some((_, size)) => *size += 1,
            None => sizes.push((c, 1)),
        }
    }
    sizes.sort_by_key(|&(_, size)| std::cmp::Reverse(size));
    let cluster_of: HashMap<usize, usize> = sizes
        .iter()
        .enumerate()
        .map(|(cluster, &(c, _))| (c, cluster))
        .collect();

    membership
        .iter()
        .enumerate()
        .map(|(ix, c)| {
            if graph.people[ix].mutuals.is_empty() {
                None
            } else {
                cluster_of.get(c).copied()
            }
        })
        .collect()
}

/// One Louvain level: greedily moves each node to the neighboring community
/// with the best modularity gain until no move helps. Returns compact
/// community indices in order of first appearance.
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

    // Each sweep strictly raises modularity, so this terminates; the cap
    // only bounds pathological floating-point cycles.
    for _ in 0..100 {
        let mut moved = false;
        for node in 0..n {
            let own = community[node];
            total[own] -= degree[node];

            links_to.clear();
            order.clear();
            for &(other, weight) in &adjacency[node] {
                let c = community[other];
                let entry = links_to.entry(c).or_insert_with(|| {
                    order.push(c);
                    0.
                });
                *entry += weight;
            }
            let gain = |c: usize, links: f64| links - total[c] * degree[node] / two_m;

            let mut best = (own, gain(own, links_to.get(&own).copied().unwrap_or(0.)));
            for &c in &order {
                let g = gain(c, links_to[&c]);
                if g > best.1 + 1e-12 {
                    best = (c, g);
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
        .map(|c| {
            let next = renumber.len();
            *renumber.entry(*c).or_insert(next)
        })
        .collect()
}

/// Each person joins the group of their most popular shared server (the
/// first listed wins ties). Servers are already ranked by popularity.
fn cluster_by_servers(graph: &FriendGraph) -> Vec<Option<usize>> {
    graph
        .people
        .iter()
        .map(|person| {
            let mut best: Option<usize> = None;
            for &server in &person.servers {
                let members = graph.servers[server].members.len();
                if best.is_none_or(|b| members > graph.servers[b].members.len()) {
                    best = Some(server);
                }
            }
            best
        })
        .collect()
}

/// How much a person links separate groups: the share of their mutual friends
/// who are in a different group, weighted by `log2(mutual friends + 1)` so
/// well-connected people rank above someone with a single outside friend.
/// Scaled so the highest score is 1.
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
            mutuals: mutuals.iter().map(|m| m.to_string()).collect(),
            guilds: guilds
                .iter()
                .map(|g| SnapshotGuild {
                    id: g.to_string(),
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

    /// Two triangles joined by one link, plus a friend with no mutuals.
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
        let of = &groups.of_person;
        assert_eq!(of[0], of[1]);
        assert_eq!(of[1], of[2]);
        assert_eq!(of[3], of[4]);
        assert_eq!(of[4], of[5]);
        assert_ne!(of[0], of[3]);
        assert_eq!(of[6], None);
        assert_eq!(groups.groups.len(), 2);
        assert_eq!(groups.ungrouped, vec![6]);
    }

    #[test]
    fn bridge_scores_peak_at_the_link_between_clusters() {
        let graph = two_triangles();
        let groups = Groups::new(&graph, Grouping::MutualFriends);
        let top = (0..graph.people.len())
            .max_by(|&a, &b| groups.bridge[a].total_cmp(&groups.bridge[b]))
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
        // s1 and s2 each have three members; s1 appears first, so it ranks first.
        assert_eq!(graph.servers[0].members, vec![0, 1, 2]);
        assert_eq!(groups.of_person[2], Some(0));
        assert_eq!(groups.of_person[3], groups.of_person[4]);
        assert_eq!(groups.of_person[5], None);
        assert_eq!(groups.of_person[6], Some(2));
        assert_eq!(groups.groups[0].members, vec![0, 1, 2]);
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
