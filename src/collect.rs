//! How to collect a friend graph, and where collection stands.

use std::net::SocketAddr;

use gpui_kit::{
    component::{ActiveTheme as _, StyledExt as _, h_flex, link::Link, progress::Progress, v_flex},
    *,
};

use crate::graph;

const PLUGIN_URL: &str = "https://github.com/Mewski/dischound/tree/main/plugin";

/// Whether the app can receive data, and how far a collection has got.
#[derive(Clone)]
pub struct CollectStatus {
    /// Where the app listens, or why it could not start listening.
    pub listener: Result<SocketAddr, SharedString>,
    pub progress: Option<graph::Progress>,
}

impl CollectStatus {
    /// Whether the status needs attention over the usual "collected" note.
    pub fn is_notable(&self) -> bool {
        self.listener.is_err() || self.progress.is_some_and(|p| p.stopped || !p.is_finished())
    }
}

/// Setup steps followed by the live status. Retained so an open dialog
/// follows progress as snapshots arrive.
pub struct CollectView {
    status: CollectStatus,
}

impl CollectView {
    pub fn new(status: CollectStatus) -> Self {
        Self { status }
    }

    pub fn set_status(&mut self, status: CollectStatus, cx: &mut Context<Self>) {
        self.status = status;
        cx.notify();
    }
}

impl Render for CollectView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let step = |n: usize, body: AnyElement| {
            h_flex()
                .items_start()
                .gap_3()
                .child(
                    div()
                        .flex_none()
                        .size_5()
                        .rounded_full()
                        .bg(theme.muted)
                        .text_xs()
                        .font_medium()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(n.to_string()),
                )
                .child(div().flex_1().min_w_0().child(body))
        };

        v_flex()
            .gap_3()
            .text_sm()
            .child(step(
                1,
                v_flex()
                    .gap_1()
                    .items_start()
                    .child("Install the Dischound plugin in Vesktop.")
                    .child(
                        Link::new("plugin-guide")
                            .href(PLUGIN_URL)
                            .child("Plugin setup guide"),
                    )
                    .into_any_element(),
            ))
            .child(step(
                2,
                "Keep Dischound open while collecting.".into_any_element(),
            ))
            .child(step(
                3,
                v_flex()
                    .gap_1()
                    .child(
                        "In Vesktop, open the Dischound plugin settings and click Collect friend graph.",
                    )
                    .child(div().text_xs().text_color(theme.muted_foreground).child(
                        "Profiles load about one per second, so large friend lists take a few \
                         minutes. The graph fills in as they arrive.",
                    ))
                    .into_any_element(),
            ))
            .child(CollectStatusLine::new(self.status.clone()))
    }
}

/// One line: listener error, progress, a stopped run, or readiness.
#[derive(IntoElement)]
pub struct CollectStatusLine {
    status: CollectStatus,
}

impl CollectStatusLine {
    pub fn new(status: CollectStatus) -> Self {
        Self { status }
    }
}

impl RenderOnce for CollectStatusLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let line = h_flex().gap_2().text_xs();
        let addr = match self.status.listener {
            Ok(addr) => addr,
            Err(error) => return line.text_color(theme.danger).child(error),
        };
        match self.status.progress {
            Some(progress) if progress.stopped => {
                line.text_color(theme.muted_foreground).child(format!(
                    "Stopped after {} of {} friends",
                    progress.done, progress.total
                ))
            }
            Some(progress) if !progress.is_finished() => line
                .child(div().text_color(theme.muted_foreground).child(format!(
                    "Collecting… {} of {} friends",
                    progress.done, progress.total
                )))
                .child(
                    Progress::new("collect-progress")
                        .w_24()
                        .value(progress.done as f32 / progress.total.max(1) as f32 * 100.)
                        .accessibility_label("Collection progress"),
                ),
            _ => line
                .text_color(theme.muted_foreground)
                .child(format!("Ready to receive on {addr}")),
        }
    }
}
