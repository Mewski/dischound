#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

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
    AppContext as _, Bounds, KeyBinding, SharedString, WindowBounds, WindowOptions, application,
    assets::Assets,
    component::{Theme, ThemeMode, TitleBar},
    init, open_window, px, size,
};
use reqwest_client::ReqwestClient;

use crate::workspace::{ClearSelection, FocusSearch, Workspace};

const USER_AGENT: &str = concat!("Dischound/", env!("CARGO_PKG_VERSION"));

fn main() {
    let saved = storage::load();
    let (snapshot_sender, snapshot_receiver) = async_channel::unbounded();
    let listener_error = ingest::listen(saved.snapshot.as_ref(), snapshot_sender)
        .err()
        .map(SharedString::from);

    application().with_assets(Assets).run(move |cx| {
        init(cx);
        match ReqwestClient::user_agent(USER_AGENT) {
            Ok(client) => cx.set_http_client(Arc::new(client)),
            Err(error) => eprintln!("dischound: could not create the http client: {error:#}"),
        }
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
        let opened = open_window(options, cx, move |window, cx| {
            cx.new(|cx| Workspace::new(saved, listener_error, snapshot_receiver, window, cx))
        });
        if let Err(error) = opened {
            eprintln!("dischound: could not open the window: {error:#}");
            cx.quit();
        }
    });
}
