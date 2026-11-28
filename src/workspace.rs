use std::{
    collections::HashSet,
    net::SocketAddr,
    rc::Rc,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, Window, actions,
    component::{
        ActiveTheme as _, Icon, IconName, Sizable as _, Size, StyledExt as _, Theme, ThemeMode,
        TitleBar, WindowExt as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{Input, InputEvent, InputState},
        list::ListItem,
        scroll::ScrollableElement as _,
        status_bar::StatusBar,
        tab::{Tab, TabBar},
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, relative,
};

use crate::{
    collect::{CollectStatus, CollectStatusLine, CollectView},
    graph::{FriendGraph, Grouping, Snapshot},
    graph_view::{GraphEvent, GraphView, Highlight, count_label},
    scene::{Scene, avatar},
    storage::{Saved, SavedRef},
};

actions!(workspace, [ClearSelection, FocusSearch]);

const SECONDS_PER_MINUTE: u64 = 60;
const SECONDS_PER_HOUR: u64 = 3600;
const SECONDS_PER_DAY: u64 = 86_400;

pub struct Workspace {
    focus_handle: FocusHandle,
    snapshot: Option<Arc<Snapshot>>,
    collected_at: Option<u64>,
    scene: Option<Scene>,
    grouping: Grouping,
    selected: Option<usize>,
    matches: Option<Rc<HashSet<usize>>>,
    matches_by_name: Vec<usize>,
    match_cursor: Option<usize>,
    hidden: Rc<HashSet<Option<usize>>>,
    dark: Option<bool>,
    status: CollectStatus,
    search: Entity<InputState>,
    graph_view: Entity<GraphView>,
    collect_view: Entity<CollectView>,
    _subscriptions: Vec<Subscription>,
    _ingest: Task<()>,
    pending_save: Option<Task<()>>,
}

impl Workspace {
    pub fn new(
        saved: Saved,
        listener: Result<SocketAddr, SharedString>,
        snapshots: async_channel::Receiver<Snapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find a friend"));
        let graph_view = cx.new(GraphView::new);
        let status = CollectStatus {
            listener,
            progress: None,
        };
        let collect_view = cx.new(|_| CollectView::new(status.clone()));

        let subscriptions = vec![
            cx.subscribe(&search, |this, _, event, cx| match event {
                InputEvent::Change => this.update_matches(cx),
                InputEvent::PressEnter { shift, .. } => this.step_match(!*shift, cx),
                _ => {}
            }),
            cx.subscribe(&graph_view, |this, _, event, cx| match event {
                GraphEvent::Select(ix) => this.select(*ix, cx),
            }),
        ];

        let ingest_task = cx.spawn(async move |this, cx| {
            while let Ok(snapshot) = snapshots.recv().await {
                if this
                    .update(cx, |this, cx| this.receive(snapshot, cx))
                    .is_err()
                {
                    break;
                }
            }
        });

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let mut this = Self {
            focus_handle,
            snapshot: None,
            collected_at: saved.collected_at,
            scene: None,
            grouping: saved.grouping,
            selected: None,
            matches: None,
            matches_by_name: Vec::new(),
            match_cursor: None,
            hidden: Rc::default(),
            dark: saved.dark,
            status,
            search,
            graph_view,
            collect_view,
            _subscriptions: subscriptions,
            _ingest: ingest_task,
            pending_save: None,
        };
        if let Some(snapshot) = saved.snapshot {
            this.show_snapshot(Arc::new(snapshot), cx);
        }
        this
    }

    fn receive(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        self.status.progress = snapshot.progress;
        self.collect_view
            .update(cx, |view, cx| view.set_status(self.status.clone(), cx));
        let has_friends = !snapshot.nodes.is_empty();
        if has_friends {
            self.collected_at = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .map(|elapsed| elapsed.as_secs());
            self.show_snapshot(Arc::new(snapshot), cx);
            self.save(cx);
        }
        cx.notify();
    }

    fn show_snapshot(&mut self, snapshot: Arc<Snapshot>, cx: &mut Context<Self>) {
        let selected_id = self.selected_person_id();
        let graph = Rc::new(FriendGraph::from_snapshot(&snapshot));
        self.snapshot = Some(snapshot);
        let scene = Scene::new(graph, self.grouping, self.scene.as_ref());
        self.set_scene(scene, selected_id, cx);
    }

    fn selected_person_id(&self) -> Option<SharedString> {
        let scene = self.scene.as_ref()?;
        Some(scene.graph.people[self.selected?].id.clone())
    }

    fn set_scene(
        &mut self,
        scene: Scene,
        selected_id: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.selected =
            selected_id.and_then(|id| scene.graph.people.iter().position(|person| person.id == id));
        self.hidden = Rc::default();
        self.scene = Some(scene.clone());
        self.graph_view
            .update(cx, |view, cx| view.set_scene(Some(scene), cx));
        self.update_matches(cx);
    }

    fn set_grouping(&mut self, grouping: Grouping, cx: &mut Context<Self>) {
        if grouping == self.grouping {
            return;
        }
        self.grouping = grouping;
        if let Some(scene) = &self.scene {
            let selected_id = self.selected_person_id();
            let scene = Scene::new(scene.graph.clone(), grouping, None);
            self.set_scene(scene, selected_id, cx);
        }
        self.save(cx);
    }

    fn select(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        self.selected = ix;
        self.push_highlight(cx);
    }

    fn reveal(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.select(Some(ix), cx);
        self.graph_view.update(cx, |view, cx| view.focus(ix, cx));
    }

    fn toggle_group(&mut self, group: Option<usize>, cx: &mut Context<Self>) {
        let mut hidden = (*self.hidden).clone();
        if !hidden.remove(&group) {
            hidden.insert(group);
        }
        self.hidden = Rc::new(hidden);
        self.push_highlight(cx);
    }

    fn update_matches(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value();
        let matches = self
            .scene
            .as_ref()
            .and_then(|scene| scene.graph.search(&query));
        self.matches_by_name = match (&matches, &self.scene) {
            (Some(matches), Some(scene)) => {
                let mut order: Vec<usize> = matches.iter().copied().collect();
                order.sort_by_cached_key(|&ix| scene.graph.people[ix].display_name.to_lowercase());
                order
            }
            _ => Vec::new(),
        };
        self.match_cursor = None;
        self.matches = matches.map(Rc::new);
        self.push_highlight(cx);
    }

    fn step_match(&mut self, forward: bool, cx: &mut Context<Self>) {
        let len = self.matches_by_name.len();
        if len == 0 {
            return;
        }
        let cursor = match (self.match_cursor, forward) {
            (None, true) => 0,
            (None, false) => len - 1,
            (Some(cursor), true) => (cursor + 1) % len,
            (Some(cursor), false) => (cursor + len - 1) % len,
        };
        self.match_cursor = Some(cursor);
        self.reveal(self.matches_by_name[cursor], cx);
    }

    fn push_highlight(&mut self, cx: &mut Context<Self>) {
        let highlight = Highlight {
            selected: self.selected,
            matches: self.matches.clone(),
            hidden: self.hidden.clone(),
        };
        self.graph_view
            .update(cx, |view, cx| view.set_highlight(highlight, cx));
        cx.notify();
    }

    fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dark = !cx.theme().is_dark();
        let mode = if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        Theme::change(mode, Some(window), cx);
        self.dark = Some(dark);
        self.save(cx);
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let snapshot = self.snapshot.clone();
        let (collected_at, grouping, dark) = (self.collected_at, self.grouping, self.dark);
        let previous = self.pending_save.take();
        self.pending_save = Some(cx.background_spawn(async move {
            if let Some(previous) = previous {
                previous.await;
            }
            let saved = SavedRef::new(snapshot.as_deref(), collected_at, grouping, dark);
            if let Err(error) = saved.store() {
                eprintln!("dischound: could not save state: {error:#}");
            }
        }));
    }

    fn clear_selection(&mut self, _: &ClearSelection, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_some() {
            self.select(None, cx);
        } else if self.matches.is_some() {
            self.search
                .update(cx, |search, cx| search.set_value("", window, cx));
        }
    }

    fn focus_search(&mut self, _: &FocusSearch, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |search, cx| search.focus(window, cx));
    }

    fn open_collect_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.collect_view.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title("Collect friend graph")
                .w(px(440.))
                .child(view.clone())
        });
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scene = self.scene.clone();
        let body = match &scene {
            Some(scene) => h_flex()
                .flex_1()
                .min_h_0()
                .items_stretch()
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .child(self.graph_view.clone())
                        .child(self.render_legend(scene, cx)),
                )
                .when_some(self.selected, |this, ix| {
                    this.child(Self::render_inspector(scene, ix, cx))
                })
                .into_any_element(),
            None => self.render_empty_state(cx).into_any_element(),
        };

        v_flex()
            .size_full()
            .track_focus(&self.focus_handle)
            .key_context("Workspace")
            .on_action(cx.listener(Self::clear_selection))
            .on_action(cx.listener(Self::focus_search))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.render_title_bar(cx))
            .child(body)
            .when_some(scene, |this, scene| {
                this.child(self.render_status_bar(&scene))
            })
    }
}

impl Workspace {
    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = cx.theme().is_dark();
        let has_data = self.scene.is_some();
        TitleBar::new()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Icon::new(IconName::Network)
                            .small()
                            .text_color(cx.theme().primary),
                    )
                    .child(div().text_sm().font_semibold().child("Dischound")),
            )
            .when(has_data, |this| this.child(self.render_search(cx)))
            .child(
                h_flex()
                    .gap_1()
                    .pr_2()
                    .occlude()
                    .when(has_data, |this| {
                        this.child(
                            Button::new("collect")
                                .ghost()
                                .small()
                                .icon(IconName::RefreshCw)
                                .label("Collect…")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_collect_dialog(window, cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("toggle-theme")
                            .ghost()
                            .small()
                            .icon(if dark { IconName::Sun } else { IconName::Moon })
                            .tooltip(if dark {
                                "Use light theme"
                            } else {
                                "Use dark theme"
                            })
                            .on_click(
                                cx.listener(|this, _, window, cx| this.toggle_theme(window, cx)),
                            ),
                    ),
            )
    }

    fn render_search(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let counter = self.matches.as_ref().map(|matches| {
            let text = match (matches.len(), self.match_cursor) {
                (0, _) => "No matches".to_string(),
                (n, Some(cursor)) => format!("{} of {n}", cursor + 1),
                (n, None) => count_label(n, "match"),
            };
            div().flex_none().text_xs().text_color(muted).child(text)
        });
        div().w_80().occlude().child(
            Input::new(&self.search)
                .small()
                .cleanable(true)
                .prefix(Icon::new(IconName::Search).small().text_color(muted))
                .when_some(counter, Input::suffix),
        )
    }

    fn render_empty_state(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .p_8()
            .child(
                v_flex()
                    .w_96()
                    .gap_6()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(div().text_xl().font_semibold().child("See how your friends know each other"))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Dischound maps your Discord friends, who they know among each other, and the servers you share."),
                            ),
                    )
                    .child(self.collect_view.clone()),
            )
    }

    fn render_legend(&self, scene: &Scene, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let groups = &scene.groups;
        let entries: Vec<(Option<usize>, usize)> = groups
            .all
            .iter()
            .enumerate()
            .map(|(ix, group)| (Some(ix), group.members.len()))
            .chain((!groups.ungrouped.is_empty()).then_some((None, groups.ungrouped.len())))
            .collect();

        v_flex()
            .absolute()
            .top_3()
            .left_3()
            .w_64()
            .max_h(relative(0.7))
            .p_1()
            .gap_1()
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .rounded(theme.radius_lg)
            .shadow_sm()
            .occlude()
            .child(Self::render_grouping_tabs(scene, cx))
            .child(
                div().flex_1().min_h_0().child(
                    v_flex()
                        .id("legend")
                        .size_full()
                        .overflow_y_scrollbar()
                        .children(entries.into_iter().map(|(group, count)| {
                            self.render_legend_entry(scene, group, count, cx)
                        })),
                ),
            )
            .child(
                div()
                    .px_2()
                    .pb_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(match scene.grouping() {
                        Grouping::MutualFriends => {
                            "Click to hide a cluster. Bigger avatars link more clusters."
                        }
                        Grouping::Servers => {
                            "Each friend sits with the server they share with the most of your friends."
                        }
                    }),
            )
    }

    fn render_grouping_tabs(scene: &Scene, cx: &Context<Self>) -> impl IntoElement {
        let grouping_ix = match scene.grouping() {
            Grouping::MutualFriends => 0,
            Grouping::Servers => 1,
        };
        TabBar::new("grouping")
            .segmented()
            .xsmall()
            .selected_index(grouping_ix)
            .child(Tab::new().label("Clusters").flex_1())
            .child(Tab::new().label("Servers").flex_1())
            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                let grouping = if *ix == 0 {
                    Grouping::MutualFriends
                } else {
                    Grouping::Servers
                };
                this.set_grouping(grouping, cx);
            }))
    }

    fn render_legend_entry(
        &self,
        scene: &Scene,
        group: Option<usize>,
        count: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let hidden = self.hidden.contains(&group);
        let muted = cx.theme().muted_foreground;
        let color = scene.group_color(group, cx);
        let id = match group {
            Some(group) => SharedString::from(format!("legend-{group}")),
            None => "legend-none".into(),
        };
        ListItem::new(id)
            .py_1()
            .px_2()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_group(group, cx);
            }))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .text_sm()
                    .child(div().flex_none().size_2p5().rounded_full().map(|this| {
                        if hidden {
                            this.border_1().border_color(color)
                        } else {
                            this.bg(color)
                        }
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(hidden, |this| this.text_color(muted).line_through())
                            .child(scene.group_label(group)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(muted)
                            .child(count.to_string()),
                    ),
            )
    }

    fn render_inspector(scene: &Scene, ix: usize, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let graph = &scene.graph;
        let person = &graph.people[ix];

        let mut mutuals = person.mutuals.clone();
        mutuals.sort_by_cached_key(|&mutual| {
            (
                scene.groups.of_person[mutual].is_none(),
                scene.groups.of_person[mutual],
                graph.people[mutual].display_name.to_lowercase(),
            )
        });

        v_flex()
            .w_80()
            .flex_none()
            .h_full()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .border_l_1()
            .border_color(theme.sidebar_border)
            .child(Self::render_inspector_header(scene, ix, cx))
            .child(
                div().flex_1().min_h_0().child(
                    v_flex()
                        .id("inspector")
                        .size_full()
                        .overflow_y_scrollbar()
                        .pb_4()
                        .child(section_title(
                            "Mutual friends",
                            mutuals.len(),
                            theme.muted_foreground,
                        ))
                        .when(mutuals.is_empty(), |this| {
                            this.child(
                                div()
                                    .px_4()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child("None of your other friends."),
                            )
                        })
                        .child(
                            v_flex().px_2().children(
                                mutuals
                                    .into_iter()
                                    .map(|mutual| Self::render_mutual(scene, mutual, cx)),
                            ),
                        )
                        .when(!person.servers.is_empty(), |this| {
                            this.child(section_title(
                                "Shared servers",
                                person.servers.len(),
                                theme.muted_foreground,
                            ))
                            .child(
                                v_flex().px_4().gap_2().children(
                                    person
                                        .servers
                                        .iter()
                                        .map(|&server| render_shared_server(graph, server, cx)),
                                ),
                            )
                        }),
                ),
            )
    }

    fn render_inspector_header(scene: &Scene, ix: usize, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let person = &scene.graph.people[ix];
        let group = scene.groups.of_person[ix];
        let linked = scene.clusters_linked(ix);

        v_flex()
            .p_4()
            .gap_3()
            .border_b_1()
            .border_color(theme.sidebar_border)
            .child(
                h_flex()
                    .items_start()
                    .gap_3()
                    .child(
                        avatar(&person.display_name, person.avatar.as_ref())
                            .with_size(Size::Medium),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .pt_1()
                            .child(
                                div()
                                    .text_lg()
                                    .font_semibold()
                                    .truncate()
                                    .child(person.display_name.clone()),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .truncate()
                                    .child(format!("@{}", person.username)),
                            ),
                    )
                    .child(
                        Button::new("clear-selection")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .tooltip_with_action("Close", &ClearSelection, Some("Workspace"))
                            .on_click(cx.listener(|this, _, _, cx| this.select(None, cx))),
                    ),
            )
            .child(
                v_flex()
                    .gap_1()
                    .text_sm()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .flex_none()
                                    .size_2p5()
                                    .rounded_full()
                                    .bg(scene.group_color(group, cx)),
                            )
                            .child(div().truncate().child(scene.group_label(group))),
                    )
                    .when(
                        scene.grouping() == Grouping::MutualFriends && linked > 0,
                        |this| {
                            this.child(div().text_color(theme.muted_foreground).child(format!(
                                "Knows people in {}",
                                count_label(linked, "other cluster")
                            )))
                        },
                    ),
            )
    }

    fn render_mutual(scene: &Scene, mutual: usize, cx: &Context<Self>) -> impl IntoElement {
        let friend = &scene.graph.people[mutual];
        ListItem::new(SharedString::from(format!("mutual-{}", friend.id)))
            .on_click(cx.listener(move |this, _, _, cx| this.reveal(mutual, cx)))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .text_sm()
                    .child(avatar(&friend.display_name, friend.avatar.as_ref()).small())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(friend.display_name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .size_2()
                            .rounded_full()
                            .bg(scene.group_color(scene.groups.of_person[mutual], cx)),
                    ),
            )
    }

    fn render_status_bar(&self, scene: &Scene) -> impl IntoElement {
        let graph = &scene.graph;
        let mut summary = vec![
            count_label(graph.people.len(), "friend"),
            count_label(graph.links.len(), "connection"),
        ];
        if scene.grouping() == Grouping::MutualFriends {
            summary.push(count_label(scene.groups.all.len(), "cluster"));
        } else {
            summary.push(count_label(graph.servers.len(), "shared server"));
        }

        StatusBar::new()
            .px_3()
            .left(summary.join(" · "))
            .right(if self.status.is_notable() {
                CollectStatusLine::new(self.status.clone()).into_any_element()
            } else {
                collected_label(self.collected_at).into_any_element()
            })
    }
}

fn section_title(title: &'static str, count: usize, color: Hsla) -> impl IntoElement {
    h_flex()
        .px_4()
        .pt_4()
        .pb_1()
        .gap_2()
        .text_xs()
        .font_medium()
        .text_color(color)
        .child(title)
        .child(count.to_string())
}

fn render_shared_server(graph: &FriendGraph, server: usize, cx: &App) -> impl IntoElement {
    let server = &graph.servers[server];
    h_flex()
        .gap_2()
        .text_sm()
        .child(avatar(&server.name, server.icon.as_ref()).small())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(server.name.clone()),
        )
        .child(
            div()
                .flex_none()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(count_label(server.members.len(), "friend")),
        )
}

fn collected_label(collected_at: Option<u64>) -> String {
    let Some(collected_at) = collected_at else {
        return "Collected earlier".into();
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(collected_at, |elapsed| elapsed.as_secs());
    let age = now.saturating_sub(collected_at);
    let (n, unit) = match age {
        0..SECONDS_PER_MINUTE => return "Collected just now".into(),
        SECONDS_PER_MINUTE..SECONDS_PER_HOUR => (age / SECONDS_PER_MINUTE, "minute"),
        SECONDS_PER_HOUR..SECONDS_PER_DAY => (age / SECONDS_PER_HOUR, "hour"),
        _ => (age / SECONDS_PER_DAY, "day"),
    };
    format!("Collected {} ago", count_label(n as usize, unit))
}
