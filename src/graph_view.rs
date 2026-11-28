use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use gpui_kit::{
    AnyElement, App, BorderStyle, Bounds, Context, DispatchPhase, EventEmitter, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement as _, PathBuilder, Pixels, Point, Render, ScrollEvent,
    StatefulInteractiveElement as _, Styled, Task, Window, anchored, canvas,
    component::{
        ActiveTheme as _, IconName, Sizable as _, Size, StyledExt,
        button::{Button, ButtonVariants as _},
        h_flex, v_flex,
    },
    deferred, div, point,
    prelude::FluentBuilder as _,
    px, quad, relative, size, transparent_black,
};

use crate::{
    graph::Grouping,
    hull,
    layout::{Layout, Vec2},
    scene::{Scene, avatar},
};

const MIN_ZOOM: f32 = 0.1;
const MAX_ZOOM: f32 = 6.;
const MAX_FIT_ZOOM: f32 = 1.5;
const MIN_FOCUS_ZOOM: f32 = 1.2;
const DRAG_THRESHOLD_PIXELS: f32 = 3.;
const MIN_READABLE_LABEL_SIZE: f32 = 7.;
const DIMMED_OPACITY: f32 = 0.22;
const CAMERA_EASING_PER_FRAME: f32 = 0.16;
const LEGEND_WIDTH_WITH_OFFSET_REMS: f32 = 17.;
const FRAME_INTERVAL: Duration = Duration::from_millis(16);
const FIT_MARGIN: f32 = 56.;
const LABEL_ALLOWANCE_BELOW_PERSON: f32 = 16.;

pub enum GraphEvent {
    Select(Option<usize>),
}

impl EventEmitter<GraphEvent> for GraphView {}

#[derive(Clone, Default)]
pub struct Highlight {
    pub selected: Option<usize>,
    pub matches: Option<Rc<HashSet<usize>>>,
    pub hidden: Rc<HashSet<Option<usize>>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Camera {
    FollowEveryone,
    Free,
    Focus { ix: usize, zoom: f32 },
}

pub struct GraphView {
    scene: Option<Scene>,
    layout: Option<Layout>,
    highlight: Highlight,
    selected_mutuals: HashSet<usize>,
    pan_from_center: Point<Pixels>,
    zoom: f32,
    camera: Camera,
    window_bounds: Rc<Cell<Bounds<Pixels>>>,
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
                cx.background_executor().timer(FRAME_INTERVAL).await;
                if this.update(cx, Self::step).is_err() {
                    break;
                }
            }
        });
        Self {
            scene: None,
            layout: None,
            highlight: Highlight::default(),
            selected_mutuals: HashSet::new(),
            pan_from_center: Point::default(),
            zoom: 1.,
            camera: Camera::FollowEveryone,
            window_bounds: Rc::new(Cell::new(Bounds::default())),
            rem_size: Cell::new(px(16.)),
            hovered: None,
            drag: None,
            _ticker: ticker,
        }
    }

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
        let person_indices_changed = matches!(self.camera, Camera::Focus { .. });
        if person_indices_changed {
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

    pub fn focus(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.camera = Camera::Focus {
            ix,
            zoom: self.zoom.max(MIN_FOCUS_ZOOM),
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
            let (zoom_delta, pan_delta) = (zoom - self.zoom, pan - self.pan_from_center);
            if zoom_delta.abs() > 1e-3 || pan_delta.x.abs() > px(0.5) || pan_delta.y.abs() > px(0.5)
            {
                self.zoom += zoom_delta * CAMERA_EASING_PER_FRAME;
                self.pan_from_center += pan_delta * CAMERA_EASING_PER_FRAME;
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
            Camera::FollowEveryone => self.fit_target(),
            Camera::Focus { ix, zoom } => {
                let position = self.layout.as_ref()?.bodies().get(ix)?.pos;
                Some((zoom, point(px(-position.x * zoom), px(-position.y * zoom))))
            }
        }
    }

    fn fit_target(&self) -> Option<(f32, Point<Pixels>)> {
        let (scene, layout) = (self.scene.as_ref()?, self.layout.as_ref()?);
        let canvas_size = self.window_bounds.get().size;
        if canvas_size.width <= px(0.) || canvas_size.height <= px(0.) {
            return None;
        }
        let mut min = Vec2::new(f32::MAX, f32::MAX);
        let mut max = Vec2::new(f32::MIN, f32::MIN);
        for (ix, body) in layout.bodies().iter().enumerate() {
            if self.is_visible(scene, ix) {
                let radius = body.radius;
                min = Vec2::new(
                    min.x.min(body.pos.x - radius),
                    min.y.min(body.pos.y - radius),
                );
                max = Vec2::new(
                    max.x.max(body.pos.x + radius),
                    max.y
                        .max(body.pos.y + radius + LABEL_ALLOWANCE_BELOW_PERSON),
                );
            }
        }
        if min.x > max.x {
            return None;
        }
        let legend_width = LEGEND_WIDTH_WITH_OFFSET_REMS * self.rem_size.get().as_f32();
        let legend_inset = if canvas_size.width.as_f32() > legend_width * 3. {
            legend_width
        } else {
            0.
        };
        let zoom = ((canvas_size.width.as_f32() - legend_inset - FIT_MARGIN * 2.)
            / (max.x - min.x).max(1.))
        .min((canvas_size.height.as_f32() - FIT_MARGIN * 2.) / (max.y - min.y).max(1.))
        .clamp(MIN_ZOOM, MAX_FIT_ZOOM);
        let pan = point(
            px(-(min.x + max.x) / 2. * zoom + legend_inset / 2.),
            px(-(min.y + max.y) / 2. * zoom),
        );
        Some((zoom, pan))
    }

    fn is_visible(&self, scene: &Scene, ix: usize) -> bool {
        !self.highlight.hidden.contains(&scene.groups.of_person[ix])
    }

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
                .is_some_and(|matches| matches.contains(&ix))
    }

    fn to_world(&self, position: Point<Pixels>) -> Vec2 {
        let center = self.window_bounds.get().center();
        Vec2::new(
            (position.x - center.x - self.pan_from_center.x).as_f32() / self.zoom,
            (position.y - center.y - self.pan_from_center.y).as_f32() / self.zoom,
        )
    }

    fn zoom_around(
        &mut self,
        factor: f32,
        anchor_from_center: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.pan_from_center =
            anchor_from_center - (anchor_from_center - self.pan_from_center) * (zoom / self.zoom);
        self.zoom = zoom;
        self.camera = Camera::Free;
        cx.notify();
    }

    fn on_wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(px(20.)).y.as_f32();
        let anchor = event.position - self.window_bounds.get().center();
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
            let offset = position - start;
            (offset.x.as_f32().powi(2) + offset.y.as_f32().powi(2)).sqrt() > DRAG_THRESHOLD_PIXELS
        };
        match drag {
            Drag::Pan { start, last, moved } => {
                *moved |= past_threshold(*start);
                if *moved {
                    self.pan_from_center += position - *last;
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

    fn paint_data(&self, scene: &Scene, layout: &Layout, cx: &App) -> PaintData {
        let bodies = layout.bodies();
        let discs = (0..bodies.len())
            .filter(|&ix| self.is_visible(scene, ix))
            .map(|ix| Disc {
                center: bodies[ix].pos,
                radius: bodies[ix].radius,
                color: scene.group_color(scene.groups.of_person[ix], cx),
                dimmed: !self.is_emphasized(ix),
                ringed: self.is_ringed(ix),
            })
            .collect();

        PaintData {
            outlines: self.group_outlines(scene, layout, cx),
            links: self.visible_links(scene, layout),
            discs,
            link_color: cx.theme().muted_foreground,
            selected_link_color: cx.theme().foreground,
            has_selection: self.highlight.selected.is_some(),
            pan_from_center: self.pan_from_center,
            zoom: self.zoom,
        }
    }

    fn group_outlines(&self, scene: &Scene, layout: &Layout, cx: &App) -> Vec<Outline> {
        let bodies = layout.bodies();
        let mut outlines = Vec::new();
        let mut points = Vec::new();
        for (group, group_entry) in scene.groups.all.iter().enumerate() {
            if self.highlight.hidden.contains(&Some(group)) {
                continue;
            }
            points.clear();
            for &ix in &group_entry.members {
                hull::node_outline_points(
                    bodies[ix].pos,
                    bodies[ix].radius,
                    scene.graph.people[ix].display_name.chars().count(),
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
        outlines
    }

    fn visible_links(&self, scene: &Scene, layout: &Layout) -> Vec<Link> {
        let bodies = layout.bodies();
        let links_are_the_structure = scene.grouping() == Grouping::MutualFriends;
        let mut links = Vec::new();
        for &(source, target) in &scene.graph.links {
            if !self.is_visible(scene, source) || !self.is_visible(scene, target) {
                continue;
            }
            let touches_selected = self
                .highlight
                .selected
                .is_some_and(|selected| source == selected || target == selected);
            if links_are_the_structure || touches_selected {
                links.push(Link {
                    from: bodies[source].pos,
                    to: bodies[target].pos,
                    emphasized: self.highlight.selected.is_none() || touches_selected,
                });
            }
        }
        links
    }

    fn render_person(
        &self,
        scene: &Scene,
        layout: &Layout,
        ix: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        const OFFSCREEN_MARGIN_X: f32 = 80.;
        const OFFSCREEN_MARGIN_Y: f32 = 40.;

        let person = &scene.graph.people[ix];
        let body = &layout.bodies()[ix];
        let zoom = self.zoom;
        let x = body.pos.x * zoom + self.pan_from_center.x.as_f32();
        let y = body.pos.y * zoom + self.pan_from_center.y.as_f32();
        let radius = body.radius * zoom;

        let half = self
            .window_bounds
            .get()
            .size
            .map(|length| length.as_f32() / 2.);
        if half.width > 0.
            && (x.abs() > half.width + radius + OFFSCREEN_MARGIN_X
                || y.abs() > half.height + radius + OFFSCREEN_MARGIN_Y)
        {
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
                        .left(px(-radius))
                        .top(px(-radius))
                        .size(px(radius * 2.))
                        .rounded_full()
                        .child(
                            avatar(&person.display_name, person.avatar.as_ref())
                                .with_size(Size::Size(px(radius * 2.))),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event, _, cx| {
                                this.on_person_down(ix, event, cx);
                            }),
                        )
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            this.on_person_hover(ix, *hovered, cx);
                        })),
                )
                .when(label_size >= MIN_READABLE_LABEL_SIZE, |this| {
                    this.child(
                        div()
                            .absolute()
                            .top(px(radius + 4. * zoom))
                            .left(px(-label_width / 2.))
                            .w(px(label_width))
                            .text_center()
                            .text_size(px(label_size))
                            .line_height(px(label_size * 1.3))
                            .when(self.is_ringed(ix), StyledExt::font_semibold)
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
        let body = &layout.bodies()[ix];
        let center = self.window_bounds.get().center();
        let anchor = point(
            center.x + self.pan_from_center.x + px((body.pos.x + body.radius) * self.zoom + 10.),
            center.y + self.pan_from_center.y + px((body.pos.y - body.radius) * self.zoom),
        );

        Some(
            deferred(
                anchored()
                    .position(anchor)
                    .snap_to_window_with_margin(px(8.))
                    .child(render_hover_card_content(scene, ix, cx)),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    fn render_zoom_controls(cx: &mut Context<Self>) -> AnyElement {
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
                        this.camera = Camera::FollowEveryone;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}

fn render_hover_card_content(scene: &Scene, ix: usize, cx: &App) -> impl IntoElement {
    let person = &scene.graph.people[ix];
    let group = scene.groups.of_person[ix];
    let theme = cx.theme();
    v_flex()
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
        )
}

pub fn count_label(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

struct Outline {
    color: Hsla,
    start: Vec2,
    segments: Vec<hull::Segment>,
}

struct Link {
    from: Vec2,
    to: Vec2,
    emphasized: bool,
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
    links: Vec<Link>,
    discs: Vec<Disc>,
    link_color: Hsla,
    selected_link_color: Hsla,
    has_selection: bool,
    pan_from_center: Point<Pixels>,
    zoom: f32,
}

impl PaintData {
    fn paint(self, bounds: Bounds<Pixels>, window: &mut Window) {
        let origin = bounds.center() + self.pan_from_center;
        let zoom = self.zoom;
        let screen =
            |world: Vec2| point(origin.x + px(world.x * zoom), origin.y + px(world.y * zoom));
        self.paint_outlines(&screen, window);
        self.paint_links(&screen, window);
        self.paint_discs(&screen, window);
    }

    fn paint_outlines(&self, screen: &impl Fn(Vec2) -> Point<Pixels>, window: &mut Window) {
        for outline in &self.outlines {
            let mut fill = PathBuilder::fill();
            let mut stroke = PathBuilder::stroke(px(1.));
            for builder in [&mut fill, &mut stroke] {
                builder.move_to(screen(outline.start));
                for &(first_control, second_control, to) in &outline.segments {
                    builder.cubic_bezier_to(
                        screen(to),
                        screen(first_control),
                        screen(second_control),
                    );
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
    }

    fn paint_links(&self, screen: &impl Fn(Vec2) -> Point<Pixels>, window: &mut Window) {
        let link_width = px((0.9 * self.zoom).clamp(0.6, 2.));
        for emphasized in [false, true] {
            let mut builder = PathBuilder::stroke(if emphasized && self.has_selection {
                link_width * 1.5
            } else {
                link_width
            });
            let mut any = false;
            for link in &self.links {
                if link.emphasized == emphasized {
                    builder.move_to(screen(link.from));
                    builder.line_to(screen(link.to));
                    any = true;
                }
            }
            if any && let Ok(path) = builder.build() {
                let color = match (emphasized, self.has_selection) {
                    (true, true) => self.selected_link_color.opacity(0.6),
                    (true, false) => self.link_color.opacity(0.35),
                    (false, _) => self.link_color.opacity(0.08),
                };
                window.paint_path(path, color);
            }
        }
    }

    fn paint_discs(&self, screen: &impl Fn(Vec2) -> Point<Pixels>, window: &mut Window) {
        for disc in &self.discs {
            let center = screen(disc.center);
            let alpha = if disc.dimmed { DIMMED_OPACITY } else { 1. };
            if disc.ringed {
                let ring_radius = px(disc.radius * self.zoom + 5.);
                window.paint_quad(quad(
                    Bounds::centered_at(center, size(ring_radius * 2., ring_radius * 2.)),
                    ring_radius,
                    disc.color.opacity(0.18),
                    px(2.),
                    disc.color,
                    BorderStyle::Solid,
                ));
            }
            let group_rim_radius = px(disc.radius * self.zoom + 2.);
            window.paint_quad(quad(
                Bounds::centered_at(center, size(group_rim_radius * 2., group_rim_radius * 2.)),
                group_rim_radius,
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
        let zoom_controls = Self::render_zoom_controls(cx);
        let window_bounds = self.window_bounds.clone();
        let view = cx.entity().downgrade();
        let dragging = self.drag.is_some_and(|drag| match drag {
            Drag::Pan { moved, .. } | Drag::Person { moved, .. } => moved,
        });

        root.when(dragging, Styled::cursor_grabbing)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_background_down))
            .on_scroll(cx.listener(Self::on_wheel))
            .child(
                canvas(
                    move |canvas_bounds, _, _| window_bounds.set(canvas_bounds),
                    move |canvas_bounds, (), window, _| {
                        paint_data.paint(canvas_bounds, window);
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
                                view.update(cx, Self::on_pointer_up).ok();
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
