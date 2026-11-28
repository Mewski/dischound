use gpui_kit::{
    App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window,
    component::{ActiveTheme as _, h_flex, progress::Progress},
    div,
};

use crate::graph;

pub const PLUGIN_GUIDE_URL: &str = "https://github.com/Mewski/dischound/tree/main/plugin";

#[derive(Clone)]
pub struct CollectStatus {
    pub listener_error: Option<SharedString>,
    pub progress: Option<graph::Progress>,
}

impl CollectStatus {
    pub fn is_notable(&self) -> bool {
        self.listener_error.is_some()
            || self
                .progress
                .is_some_and(|progress| progress.stopped || !progress.is_finished())
    }
}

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
        let line = h_flex()
            .gap_2()
            .text_xs()
            .text_color(theme.muted_foreground);
        if let Some(error) = self.status.listener_error {
            return line.text_color(theme.danger).child(error);
        }
        match self.status.progress {
            Some(progress) if progress.stopped => line.child(format!(
                "Stopped after {} of {} friends",
                progress.done, progress.total
            )),
            Some(progress) if !progress.is_finished() => line
                .child(div().child(format!(
                    "Collecting… {} of {} friends",
                    progress.done, progress.total
                )))
                .child(
                    Progress::new("collect-progress")
                        .w_24()
                        .value(progress.done as f32 / progress.total.max(1) as f32 * 100.)
                        .accessibility_label("Collection progress"),
                ),
            _ => line,
        }
    }
}
