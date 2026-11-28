//! The interactive graph: a pannable, zoomable canvas of people.
//!
//! Group outlines, links and node rims are painted on a canvas; people are
//! elements on top so avatars load through the standard image pipeline and
//! each person gets hover and drag handling. Everything here is world
//! geometry scaled by the zoom level, which is why it works in raw pixels
//! rather than the rem scale used by the rest of the interface.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use gpui_kit::{
    component::{
        ActiveTheme as _, IconName, Sizable as _, Size, StyledExt as _,
        button::{Button, ButtonVariants as _},
        h_flex, v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};

use crate::{
    graph::Grouping,
    hull,
    layout::{Layout, Vec2},
    scene::{Scene, avatar},
};

const MIN_ZOOM: f32 = 0.1;
const MAX_ZOOM: f32 = 6.;
/// Zoom used when centering on one person, unless already closer.
const FOCUS_ZOOM: f32 = 1.2;
/// Pointer travel, in pixels, that turns a press into a drag.
const DRAG_THRESHOLD: f32 = 3.;
/// Names smaller than this on screen are unreadable, so they are hidden.
const MIN_LABEL_SIZE: f32 = 7.;
const DIMMED_OPACITY: f32 = 0.22;
/// Share of the remaining distance the camera covers each frame.
const CAMERA_EASING: f32 = 0.16;
/// Width of the workspace's floating legend, including its offset.
const LEGEND_WIDTH_REMS: f32 = 17.;

pub enum GraphEvent {
    /// A person was clicked (`Some`) or empty space was clicked (`None`).
    Select(Option<usize>),
}

impl EventEmitter<GraphEvent> for GraphView {}

/// What the owner wants highlighted. The graph only reads it.
#[derive(Clone, Default)]
pub struct Highlight {
    pub selected: Option<usize>,
    /// Search matches; `None` when not searching.
    pub matches: Option<Rc<HashSet<usize>>>,
    /// Hidden groups; `None` stands for people without a group.
    pub hidden: Rc<HashSet<Option<usize>>>,
}

/// What the camera does on its own between user gestures.
#[derive(Clone, Copy, PartialEq)]
enum Camera {
    /// Keep everyone in view as the graph grows and settles.
    Follow,
    /// Stay where the user put it.
    Free,
    /// Track one person.
    Focus { ix: usize, zoom: f32 },
}

pub struct GraphView {
    scene: Option<Scene>,
    layout: Option<Layout>,
    highlight: Highlight,
    /// Mutual friends of the selected person.
    selected_mutuals: HashSet<usize>,
    /// World origin offset from the canvas center, in pixels.
    pan: Point<Pixels>,
    zoom: f32,
    camera: Camera,
    /// Canvas bounds in window coordinates, from the last prepaint.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// The window's rem size from the last render, for rem-based insets.
    rem_size: Cell<Pixels>,
    hovered: Option<usize>,
    drag: Option<Drag>,
    _ticker: Task<()>,
}

#[derive(Clone, Copy)]
enum Drag {
    Pan {
        start: Point<Pixels>,
        last: Point<Pixels>,
        moved: bool,
    },
    Person {
        ix: usize,
        start: Point<Pixels>,
        moved: bool,
    },
}

impl GraphView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let ticker = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                if this.update(cx, |this, cx| this.step(cx)).is_err() {
                    break;
                }
            }
        });
        Self {
            scene: None,
            layout: None,
            highlight: Highlight::default(),
            selected_mutuals: HashSet::new(),
            pan: Point::default(),
            zoom: 1.,
            camera: Camera::Follow,
            bounds: Rc::new(Cell::new(Bounds::default())),
            rem_size: Cell::new(px(16.)),
            hovered: None,
            drag: None,
            _ticker: ticker,
        }
    }

    /// Shows `scene`, keeping everyone already on screen where they are.
    pub fn set_scene(&mut self, scene: Option<Scene>, cx: &mut Context<Self>) {
        let previous = match (&self.scene, &self.layout) {
            (Some(old), Some(layout)) => layout.positions_by_id(&old.graph),
            _ => HashMap::new(),
        };
        self.layout = scene
            .as_ref()
            .map(|scene| Layout::new(&scene.graph, &scene.groups, &previous));
        self.scene = scene;
        self.hovered = None;
        self.drag = None;
        // Person indices are per scene.
        if matches!(self.camera, Camera::Focus { .. }) {
            self.camera = Camera::Free;
        }
        self.update_selected_mutuals();
        cx.notify();
    }

    pub fn set_highlight(&mut self, highlight: Highlight, cx: &mut Context<Self>) {
        self.highlight = highlight;
        self.update_selected_mutuals();
        cx.notify();
    }

    /// Glides the camera to a person and keeps them centered.
    pub fn focus(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.camera = Camera::Focus {
            ix,
            zoom: self.zoom.max(FOCUS_ZOOM),
        };
        cx.notify();
    }

    fn update_selected_mutuals(&mut self) {
        self.selected_mutuals = match (&self.scene, self.highlight.selected) {
            (Some(scene), Some(ix)) => scene.graph.people[ix].mutuals.iter().copied().collect(),
            _ => HashSet::new(),
        };
    }

    fn step(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        if let Some(layout) = &mut self.layout
            && !layout.is_settled()
        {
            layout.tick();
            changed = true;
        }
        if let Some((zoom, pan)) = self.camera_target() {
            let (dz, dp) = (zoom - self.zoom, pan - self.pan);
            if dz.abs() > 1e-3 || dp.x.abs() > px(0.5) || dp.y.abs() > px(0.5) {
                self.zoom += dz * CAMERA_EASING;
                self.pan += dp * CAMERA_EASING;
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    fn camera_target(&self) -> Option<(f32, Point<Pixels>)> {
        match self.camera {
            Camera::Free => None,
            Camera::Follow => self.fit_target(),
            Camera::Focus { ix, zoom } => {
                let pos = self.layout.as_ref()?.bodies().get(ix)?.pos;
                Some((zoom, point(px(-pos.x * zoom), px(-pos.y * zoom))))
            }
        }
    }

    /// Zoom and pan that center every visible person, names included.
    fn fit_target(&self) -> Option<(f32, Point<Pixels>)> {
        let (scene, layout) = (self.scene.as_ref()?, self.layout.as_ref()?);
        let size = self.bounds.get().size;
        if size.width <= px(0.) || size.height <= px(0.) {
            return None;
        }
        let mut min = Vec2::new(f32::MAX, f32::MAX);
        let mut max = Vec2::new(f32::MIN, f32::MIN);
        for (ix, body) in layout.bodies().iter().enumerate() {
            if self.is_visible(scene, ix) {
                let r = body.radius;
                min = Vec2::new(min.x.min(body.pos.x - r), min.y.min(body.pos.y - r));
                max = Vec2::new(max.x.max(body.pos.x + r), max.y.max(body.pos.y + r + 16.));
            }
        }
        if min.x > max.x {
            return None;
        }
        let margin = 56.;
        // The legend floats over the leading edge; keep the fit clear of it
        // when there is room.
        let legend = LEGEND_WIDTH_REMS * self.rem_size.get().as_f32();
        let inset = if size.width.as_f32() > legend * 3. {
            legend
        } else {
            0.
        };
        let zoom = ((size.width.as_f32() - inset - margin * 2.) / (max.x - min.x).max(1.))
            .min((size.height.as_f32() - margin * 2.) / (max.y - min.y).max(1.))
            .clamp(MIN_ZOOM, 1.5);
        let pan = point(
            px(-(min.x + max.x) / 2. * zoom + inset / 2.),
            px(-(min.y + max.y) / 2. * zoom),
        );
        Some((zoom, pan))
    }

    fn is_visible(&self, scene: &Scene, ix: usize) -> bool {
        !self.highlight.hidden.contains(&scene.groups.of_person[ix])
    }

    /// Whether a person stands out given the current search or selection.
    fn is_emphasized(&self, ix: usize) -> bool {
        if let Some(matches) = &self.highlight.matches {
            return matches.contains(&ix);
        }
        match self.highlight.selected {
            Some(selected) => ix == selected || self.selected_mutuals.contains(&ix),
            None => true,
        }
    }

    fn is_ringed(&self, ix: usize) -> bool {
        self.highlight.selected == Some(ix)
            || self
                .highlight
                .matches
                .as_ref()
                .is_some_and(|m| m.contains(&ix))
    }

    fn to_world(&self, position: Point<Pixels>) -> Vec2 {
        let center = self.bounds.get().center();
        Vec2::new(
            (position.x - center.x - self.pan.x).as_f32() / self.zoom,
            (position.y - center.y - self.pan.y).as_f32() / self.zoom,
        )
    }

    /// Zooms by `factor`, keeping `anchor` (relative to the canvas center)
    /// fixed on screen.
    fn zoom_around(&mut self, factor: f32, anchor: Point<Pixels>, cx: &mut Context<Self>) {
        let zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.pan = anchor - (anchor - self.pan) * (zoom / self.zoom);
        self.zoom = zoom;
        self.camera = Camera::Free;
        cx.notify();
    }

    fn on_wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(px(20.)).y.as_f32();
        let anchor = event.position - self.bounds.get().center();
        self.zoom_around(2f32.powf(delta * 0.002), anchor, cx);
    }

    fn on_background_down(
        &mut self,
        event: &MouseDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drag = Some(Drag::Pan {
            start: event.position,
            last: event.position,
            moved: false,
        });
        cx.notify();
    }

    fn on_person_down(&mut self, ix: usize, event: &MouseDownEvent, cx: &mut Context<Self>) {
        self.drag = Some(Drag::Person {
            ix,
            start: event.position,
            moved: false,
        });
        cx.stop_propagation();
    }

    fn on_pointer_move(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = &mut self.drag else { return };
        let past_threshold = |start: Point<Pixels>| {
            let d = position - start;
            (d.x.as_f32().powi(2) + d.y.as_f32().powi(2)).sqrt() > DRAG_THRESHOLD
        };
        match drag {
            Drag::Pan { start, last, moved } => {
                *moved |= past_threshold(*start);
                if *moved {
                    self.pan += position - *last;
                    *last = position;
                    self.camera = Camera::Free;
                    cx.notify();
                }
            }
            Drag::Person { ix, start, moved } => {
                *moved |= past_threshold(*start);
                if *moved {
                    let ix = *ix;
                    self.camera = Camera::Free;
                    let world = self.to_world(position);
                    if let Some(layout) = &mut self.layout {
                        layout.pin(ix, world);
                    }
                    cx.notify();
                }
            }
        }
    }

    fn on_pointer_up(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else { return };
        match drag {
            Drag::Pan { moved: false, .. } => cx.emit(GraphEvent::Select(None)),
            Drag::Person {
                ix, moved: false, ..
            } => {
                let next = (self.highlight.selected != Some(ix)).then_some(ix);
                cx.emit(GraphEvent::Select(next));
            }
            Drag::Person { ix, .. } => {
                if let Some(layout) = &mut self.layout {
                    layout.unpin(ix);
                }
            }
            Drag::Pan { .. } => {}
        }
        cx.notify();
    }

    fn on_person_hover(&mut self, ix: usize, hovered: bool, cx: &mut Context<Self>) {
        if hovered {
            self.hovered = Some(ix);
        } else if self.hovered == Some(ix) {
            self.hovered = None;
        }
        cx.notify();
    }

    /// Group outlines, links and node rims, in world coordinates.
    fn paint_data(&self, scene: &Scene, layout: &Layout, cx: &App) -> PaintData {
        let graph = &scene.graph;
        let groups = &scene.groups;
        let bodies = layout.bodies();

        let mut outlines = Vec::new();
        let mut points = Vec::new();
        for group in 0..groups.groups.len() {
            if self.highlight.hidden.contains(&Some(group)) {
                continue;
            }
            points.clear();
            for &ix in &groups.groups[group].members {
                hull::node_outline_points(
                    bodies[ix].pos,
                    bodies[ix].radius,
                    graph.people[ix].display_name.chars().count(),
                    &mut points,
                );
            }
            let corners = hull::convex_hull(&mut points);
            if let Some(&start) = corners.first() {
                outlines.push(Outline {
                    color: scene.group_color(Some(group), cx),
                    start,
                    segments: hull::smooth_closed(&corners),
                });
            }
        }

        // Grouped by mutual friends, the links are the structure being shown.
        // Grouped by servers they would bury it, so only the selected
        // person's links appear.
        let all_links = scene.grouping() == Grouping::MutualFriends;
        let mut links = Vec::new();
        for &(a, b) in &graph.links {
            if !self.is_visible(scene, a) || !self.is_visible(scene, b) {
                continue;
            }
            let touches_selected = self
                .highlight
                .selected
                .is_some_and(|selected| a == selected || b == selected);
            if all_links || touches_selected {
                let strong = self.highlight.selected.is_none() || touches_selected;
                links.push((bodies[a].pos, bodies[b].pos, strong));
            }
        }

        let discs = (0..bodies.len())
            .filter(|&ix| self.is_visible(scene, ix))
            .map(|ix| Disc {
                center: bodies[ix].pos,
                radius: bodies[ix].radius,
                color: scene.group_color(groups.of_person[ix], cx),
                dimmed: !self.is_emphasized(ix),
                ringed: self.is_ringed(ix),
            })
            .collect();

        PaintData {
            outlines,
            links,
            discs,
            link_color: cx.theme().muted_foreground,
            selected_link_color: cx.theme().foreground,
            has_selection: self.highlight.selected.is_some(),
            pan: self.pan,
            zoom: self.zoom,
        }
    }

    fn render_person(
        &self,
        scene: &Scene,
        layout: &Layout,
        ix: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let person = &scene.graph.people[ix];
        let body = &layout.bodies()[ix];
        let zoom = self.zoom;
        let x = body.pos.x * zoom + self.pan.x.as_f32();
        let y = body.pos.y * zoom + self.pan.y.as_f32();
        let r = body.radius * zoom;

        // Skip people well outside the canvas.
        let half = self.bounds.get().size.map(|s| s.as_f32() / 2.);
        if half.width > 0. && (x.abs() > half.width + r + 80. || y.abs() > half.height + r + 40.) {
            return None;
        }

        let label_size = 10. * zoom;
        let label_width = 128. * zoom;
        Some(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .size_0()
                .when(!self.is_emphasized(ix), |this| this.opacity(DIMMED_OPACITY))
                .child(
                    div()
                        .id(person.id.clone())
                        .absolute()
                        .left(px(-r))
                        .top(px(-r))
                        .size(px(r * 2.))
                        .rounded_full()
                        .child(
                            avatar(&person.display_name, person.avatar.as_ref())
                                .with_size(Size::Size(px(r * 2.))),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event, _, cx| {
                                this.on_person_down(ix, event, cx)
                            }),
                        )
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            this.on_person_hover(ix, *hovered, cx)
                        })),
                )
                .when(label_size >= MIN_LABEL_SIZE, |this| {
                    this.child(
                        div()
                            .absolute()
                            .top(px(r + 4. * zoom))
                            .left(px(-label_width / 2.))
                            .w(px(label_width))
                            .text_center()
                            .text_size(px(label_size))
                            .line_height(px(label_size * 1.3))
                            .when(self.is_ringed(ix), |this| this.font_semibold())
                            .text_color(cx.theme().foreground)
                            .truncate()
                            .child(person.display_name.clone()),
                    )
                })
                .into_any_element(),
        )
    }

    fn render_hover_card(&self, scene: &Scene, layout: &Layout, cx: &App) -> Option<AnyElement> {
        let ix = self.hovered?;
        if self.drag.is_some() {
            return None;
        }
        let person = &scene.graph.people[ix];
        let body = &layout.bodies()[ix];
        let center = self.bounds.get().center();
        let anchor = point(
            center.x + self.pan.x + px((body.pos.x + body.radius) * self.zoom + 10.),
            center.y + self.pan.y + px((body.pos.y - body.radius) * self.zoom),
        );
        let group = scene.groups.of_person[ix];
        let theme = cx.theme();

        let card = v_flex()
            .min_w_48()
            .max_w_72()
            .px_3()
            .py_2()
            .gap_1()
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .rounded(theme.radius_lg)
            .shadow_lg()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .truncate()
                            .child(person.display_name.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(format!("@{}", person.username)),
                    ),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(
                        div()
                            .flex_none()
                            .size_2()
                            .rounded_full()
                            .bg(scene.group_color(group, cx)),
                    )
                    .child(div().truncate().child(scene.group_label(group)))
                    .child("·")
                    .child(
                        div()
                            .flex_none()
                            .child(count_label(person.mutuals.len(), "mutual friend")),
                    ),
            );

        Some(
            deferred(
                anchored()
                    .position(anchor)
                    .snap_to_window_with_margin(px(8.))
                    .child(card),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    fn render_zoom_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let surface = cx.theme().popover;
        let border = cx.theme().border;
        v_flex()
            .absolute()
            .bottom_4()
            .right_4()
            .p_0p5()
            .gap_0p5()
            .bg(surface)
            .border_1()
            .border_color(border)
            .rounded(cx.theme().radius_lg)
            .shadow_sm()
            // Presses here must not start a pan.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                Button::new("zoom-in")
                    .ghost()
                    .small()
                    .icon(IconName::Plus)
                    .tooltip("Zoom in")
                    .on_click(
                        cx.listener(|this, _, _, cx| this.zoom_around(1.25, Point::default(), cx)),
                    ),
            )
            .child(
                Button::new("zoom-out")
                    .ghost()
                    .small()
                    .icon(IconName::Minus)
                    .tooltip("Zoom out")
                    .on_click(
                        cx.listener(|this, _, _, cx| this.zoom_around(0.8, Point::default(), cx)),
                    ),
            )
            .child(
                Button::new("fit")
                    .ghost()
                    .small()
                    .icon(IconName::Maximize)
                    .tooltip("Fit everyone in view")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.camera = Camera::Follow;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}

/// "1 mutual friend", "3 mutual friends".
pub fn count_label(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

struct Outline {
    color: Hsla,
    start: Vec2,
    segments: Vec<hull::Segment>,
}

struct Disc {
    center: Vec2,
    radius: f32,
    color: Hsla,
    dimmed: bool,
    ringed: bool,
}

struct PaintData {
    outlines: Vec<Outline>,
    /// Link endpoints, and whether the link is emphasized.
    links: Vec<(Vec2, Vec2, bool)>,
    discs: Vec<Disc>,
    link_color: Hsla,
    selected_link_color: Hsla,
    has_selection: bool,
    pan: Point<Pixels>,
    zoom: f32,
}

impl PaintData {
    fn paint(self, bounds: Bounds<Pixels>, window: &mut Window) {
        let origin = bounds.center() + self.pan;
        let zoom = self.zoom;
        let screen = |p: Vec2| point(origin.x + px(p.x * zoom), origin.y + px(p.y * zoom));

        for outline in &self.outlines {
            let mut fill = PathBuilder::fill();
            let mut stroke = PathBuilder::stroke(px(1.));
            for builder in [&mut fill, &mut stroke] {
                builder.move_to(screen(outline.start));
                for &(c1, c2, to) in &outline.segments {
                    builder.cubic_bezier_to(screen(to), screen(c1), screen(c2));
                }
                builder.close();
            }
            if let Ok(path) = fill.build() {
                window.paint_path(path, outline.color.opacity(0.07));
            }
            if let Ok(path) = stroke.build() {
                window.paint_path(path, outline.color.opacity(0.35));
            }
        }

        let link_width = px((0.9 * zoom).clamp(0.6, 2.));
        for strong in [false, true] {
            let mut builder = PathBuilder::stroke(if strong && self.has_selection {
                link_width * 1.5
            } else {
                link_width
            });
            let mut any = false;
            for &(a, b, is_strong) in &self.links {
                if is_strong == strong {
                    builder.move_to(screen(a));
                    builder.line_to(screen(b));
                    any = true;
                }
            }
            if any && let Ok(path) = builder.build() {
                let color = match (strong, self.has_selection) {
                    (true, true) => self.selected_link_color.opacity(0.6),
                    (true, false) => self.link_color.opacity(0.35),
                    (false, _) => self.link_color.opacity(0.08),
                };
                window.paint_path(path, color);
            }
        }

        for disc in &self.discs {
            let center = screen(disc.center);
            let alpha = if disc.dimmed { DIMMED_OPACITY } else { 1. };
            if disc.ringed {
                let r = px(disc.radius * zoom + 5.);
                window.paint_quad(quad(
                    Bounds::centered_at(center, size(r * 2., r * 2.)),
                    r,
                    disc.color.opacity(0.18),
                    px(2.),
                    disc.color,
                    BorderStyle::Solid,
                ));
            }
            // A colored rim behind the avatar shows the person's group.
            let r = px(disc.radius * zoom + 2.);
            window.paint_quad(quad(
                Bounds::centered_at(center, size(r * 2., r * 2.)),
                r,
                disc.color.opacity(alpha),
                px(0.),
                transparent_black(),
                BorderStyle::Solid,
            ));
        }
    }
}

impl Render for GraphView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.rem_size.set(window.rem_size());
        let root = div()
            .id("graph")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(cx.theme().background);
        let (Some(scene), Some(layout)) = (&self.scene, &self.layout) else {
            return root;
        };

        let paint_data = self.paint_data(scene, layout, cx);
        let people: Vec<AnyElement> = (0..scene.graph.people.len())
            .filter(|&ix| self.is_visible(scene, ix))
            .filter_map(|ix| self.render_person(scene, layout, ix, cx))
            .collect();
        let hover_card = self.render_hover_card(scene, layout, cx);
        let zoom_controls = self.render_zoom_controls(cx);
        let bounds = self.bounds.clone();
        let view = cx.entity().downgrade();
        let dragging = self.drag.is_some_and(|drag| match drag {
            Drag::Pan { moved, .. } | Drag::Person { moved, .. } => moved,
        });

        root.when(dragging, |this| this.cursor_grabbing())
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_background_down))
            .on_scroll(cx.listener(Self::on_wheel))
            .child(
                canvas(
                    move |canvas_bounds, _, _| bounds.set(canvas_bounds),
                    move |canvas_bounds, (), window, _| {
                        paint_data.paint(canvas_bounds, window);
                        // Drags continue outside the canvas, so listen window-wide.
                        let move_view = view.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble {
                                move_view
                                    .update(cx, |this, cx| this.on_pointer_move(event.position, cx))
                                    .ok();
                            }
                        });
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                                view.update(cx, |this, cx| this.on_pointer_up(cx)).ok();
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(0.5))
                    .top(relative(0.5))
                    .size_0()
                    .children(people),
            )
            .children(hover_card)
            .child(zoom_controls)
    }
}
