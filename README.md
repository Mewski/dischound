# Dischound

A desktop app that maps your Discord friends: who among them know each other, how they cluster, and which servers you share. Built in Rust with [GPUI](https://www.gpui.rs) through [GPUI Kit](https://gpui-kit.com).

Data comes from a small [Vesktop plugin](plugin/README.md) that reads your friends through Discord's own client and streams them to the app on this computer. Your token is never read.

## Run

Requires a recent stable Rust toolchain.

```sh
cargo run --release
```

Then install the plugin and click **Collect friend graph** in its settings. The graph fills in live while friends are collected. The last collection is saved and reopened on the next launch.

## Using the graph

- **Clusters** groups friends by who knows whom (Louvain community detection). Clusters are named after their best-connected member. Larger avatars are friends whose mutual friends span several clusters.
- **Servers** groups each friend under the shared server they have in common with the most of your friends.
- Click a cluster in the legend to hide or show it.
- Click a friend to see their mutual friends and shared servers. Click someone in that list to jump to them.
- Drag to pan, scroll to zoom, and drag a friend to move them. **Fit everyone in view** brings the whole graph back.
- <kbd>Ctrl</kbd>+<kbd>F</kbd> searches by name. <kbd>Enter</kbd> and <kbd>Shift</kbd>+<kbd>Enter</kbd> step through the matches. <kbd>Esc</kbd> clears the selection, then the search.

## Details

- The app listens on `127.0.0.1:7331`. To use another port, set `DISCHOUND_PORT` before starting the app, and set the same port in the plugin.
- Saved data lives in your data directory under `Dischound/state.json` (for example `%APPDATA%\Dischound` on Windows).

## License

The app is licensed under the MIT License. See [LICENSE](LICENSE). The plugin in `plugin/` is built into Vencord and carries Vencord's GPL-3.0-or-later header.
