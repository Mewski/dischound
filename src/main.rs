//! Dischound: see how your Discord friends know each other.

mod collect;
mod graph;
mod graph_view;
mod hull;
mod ingest;
mod layout;
mod scene;
mod storage;
mod workspace;

use std::sync::Arc;

use gpui_kit::{
    component::{Theme, ThemeMode, TitleBar},
    *,
};

use crate::workspace::{ClearSelection, FocusSearch, Workspace};

fn main() {
    let saved = storage::load();
    let (tx, rx) = async_channel::unbounded();
    let listener = ingest::listen(tx).map_err(SharedString::from);

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            // Avatars and server icons load from Discord's CDN.
            cx.set_http_client(Arc::new(
                reqwest_client::ReqwestClient::user_agent(concat!(
                    "Dischound/",
                    env!("CARGO_PKG_VERSION")
                ))
                .expect("user agent is valid"),
            ));
            cx.bind_keys([
                KeyBinding::new("escape", ClearSelection, Some("Workspace")),
                KeyBinding::new(
                    if cfg!(target_os = "macos") {
                        "cmd-f"
                    } else {
                        "ctrl-f"
                    },
                    FocusSearch,
                    Some("Workspace"),
                ),
            ]);
            match saved.dark {
                Some(dark) => {
                    let mode = if dark {
                        ThemeMode::Dark
                    } else {
                        ThemeMode::Light
                    };
                    Theme::change(mode, None, cx);
                }
                None => Theme::sync_system_appearance(None, cx),
            }

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1280.), px(800.)),
                    cx,
                ))),
                window_min_size: Some(size(px(720.), px(480.))),
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| Workspace::new(saved, listener, rx, window, cx))
            })
            .expect("failed to open window");
        });
}
