# dischound

A desktop app that maps your Discord friends: who among them know each other, how they cluster,
and which servers you share. Written in Rust on [GPUI](https://www.gpui.rs) through
[GPUI Kit](https://gpui-kit.com). A small [Vesktop plugin](plugin/README.md) collects the data
through Discord's own client and streams it to the app; your token is never read.

## Features

- Force-directed graph of your friends that fills in live while they are collected.
- Clusters found from mutual friends (Louvain), named after their best-connected member, or
  groups by the server each friend shares with the most of your friends.
- Inspector for any friend: their cluster, mutual friends and shared servers.
- Search with step-through matches, hide and show groups, pan, zoom and drag.
- Light and dark themes; the last collection is saved and reopened on launch.

## Quick start

Requirements: [rustup](https://rustup.rs). The toolchain pinned in `rust-toolchain.toml` installs
on first use.

```sh
cargo run --release
```

With Nix: `nix run github:Mewski/dischound`, or `nix develop` for a shell with the toolchain, the
libraries and the plugin's tools.

Then [install the plugin](plugin/README.md) in Vesktop and click **Collect friend graph** in its
settings. The app listens on `127.0.0.1:7331`; set `DISCHOUND_PORT` to use another port and set the
same port in the plugin.

| Key | Does |
| --- | --- |
| <kbd>Ctrl</kbd>+<kbd>F</kbd> | search friends |
| <kbd>Enter</kbd> / <kbd>Shift</kbd>+<kbd>Enter</kbd> | next / previous match |
| <kbd>Esc</kbd> | clear the selection, then the search |

## Development

[AGENTS.md](AGENTS.md) holds the rules of the tree, the commands and the checks.

## License

This project is licensed under the MIT License. See [LICENSE](LICENSE) for details. The plugin in
`plugin/` is built into Vencord and carries Vencord's GPL-3.0-or-later header.
