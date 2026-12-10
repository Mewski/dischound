# dischound: notes for coding agents

A desktop app that maps a person's Discord friends: who among them know each other, how they cluster, and which servers they share. Rust on GPUI through `gpui-kit`, with a Vencord user plugin for Vesktop that collects the data and streams it to the app on `127.0.0.1`.

## Layout

| Path | Holds |
| --- | --- |
| `src/main.rs` | start-up: saved state, the ingest listener, theme, key bindings, the window |
| `src/graph.rs` | the snapshot format the plugin sends, `FriendGraph`, groupings (Louvain clusters, main server) and bridge scores; pure data, no UI |
| `src/layout.rs` | the force simulation; keeps known people in place when new data streams in |
| `src/hull.rs` | convex hulls and the smoothed outlines drawn around groups |
| `src/scene.rs` | a graph plus its active grouping: group names, stable group colors, avatars |
| `src/graph_view.rs` | the canvas: painting, camera, pan, zoom, drag, hover card |
| `src/workspace.rs` | the window: title bar search, legend, inspector, status bar; owns selection, search and hidden groups |
| `src/collect.rs` | collection progress and listener errors, shown in the status bar and the empty state |
| `src/ingest.rs` | the local HTTP endpoint the plugin posts to |
| `src/storage.rs` | the saved snapshot and preferences |
| `plugin/dischound/` | the Vencord user plugin (`index.tsx` in the renderer, `native.ts` in the main process) |
| `plugin/scripts/check.ts` | lints, typechecks and builds the plugin inside a Vencord checkout (`plugin/.vencord/`) |
| `flake.nix` | the Nix packages (`dischound`, `vencord` with the plugin built in, `vesktop` using it) and a development shell (`nix develop`) |
| `.github/workflows/release.yml` | builds the app for each platform and the Vencord build with the plugin; publishes a GitHub release for a `v*` tag |

## Commands

| Command | Does |
| --- | --- |
| `cargo run --release` | runs the app |
| `cargo fmt` | formats Rust (`rustfmt.toml`) |
| `cargo clippy --all-targets -- --deny warnings` | lints Rust (`[lints]` in `Cargo.toml`, `clippy.toml`) |
| `cargo test` | unit tests |
| `bun run check` in `plugin/` | Vencord's own `oxlint` rules, `tsc` and build for the plugin; needs Node.js and pnpm, as Vencord does |
| `bun run fix` in `plugin/` | the same, applying `oxlint --fix` back to `plugin/dischound/` |
| `nix build` | builds the app the way Nix users get it; run after changing dependencies or native libraries |

Before every commit: `cargo fmt`, clippy with no warnings, `cargo test`, and `bun run check` when the plugin changed. CI (`.github/workflows/ci.yml`) runs the same.

## Rules

- The toolchain is pinned in `rust-toolchain.toml`. Dependencies are pinned exactly (`=x.y.z`); justify each new one (maintenance, licence compatible with MIT).
- No `unsafe` (`unsafe_code` is forbidden).
- No panics outside tests: `unwrap`, `expect`, `panic!`, `todo!`, `unimplemented!` are denied. Indexing is allowed where the index is built by the same data structure (person and group indices).
- Applications depend on `gpui-kit` alone for UI; `gpui-pre-reqwest-client` is the one exception, for avatar and icon images.
- The plugin never reads the Discord token; it uses Discord's own client modules (`RestAPI`, stores) and sends data only to `127.0.0.1`.
- No backwards-compatibility machinery before the first tagged release; change the snapshot format, saved state and names freely (`storage::VERSION` drops old state).
- Nothing is pushed without the owner's go-ahead. Commits: one line, conventional (`feat(graph): ...`, `fix(plugin): ...`, `docs: ...`).
- Releases: set `version` in `Cargo.toml`, commit, then push a `v<version>` tag; `release.yml` refuses a tag that does not match. Run it by hand (`gh workflow run release.yml`) to build the artifacts without publishing.

## Naming

- Rust API Guidelines naming; acronyms are one word (`Http`, not `HTTP`).
- Names say what a thing is in the domain (`person`, `friend`, `group`, `server`, `radius`), not `data`, `info`, `tmp`, `val`, `util`, `helper`; no modules named `utils`, `misc`, `helpers`, `common` or `types`.
- No single-letter names except `i`, `j`, `x`, `y`, `z`, `w`, `n` (`min_ident_chars`).
- Enforced by clippy (`pedantic` plus `module_name_repetitions`, `min_ident_chars`, `renamed_function_params`, `same_name_method`).

## Messages and strings

- Interface copy follows the GPUI Kit design guides: sentence case, short labels that name the result (`Fit everyone in view`, `Plugin setup`), an ellipsis (`…`) on commands that open a dialog, complete sentences with a period in explanations and errors, no exclamation marks, no internal jargon.
- Empty and waiting states stay calm and short: what is missing and one way to get it. No numbered instructions, ports or technical detail in the window; setup belongs in `plugin/README.md`.
- Errors (`anyhow` context, `eprintln!`): lowercase first word, no trailing period, `could not <verb>`, never `failed to`; printed as one chain with `{error:#}` and prefixed `dischound: `.
- Plugin text follows the same interface rules (`Collecting friend 3 of 120…`, `Stopped after 3 of 120 friends.`).

## Interface

- Compose `gpui-kit` components (`Button`, `Input`, `TabBar`, `ListItem`, `Avatar`, `TitleBar`, `StatusBar`, dialogs) before building custom surfaces; read the component source for its API instead of guessing.
- Colors come from `cx.theme()` by role; group colors from `Scene::group_color`. No raw hex or `rgb` values.
- Layout uses the rem scale helpers (`p_3`, `gap_2`, `text_sm`, `w_80`); raw `px` only for canvas world geometry in `graph_view.rs` and window sizes.
- Floating surfaces over the canvas (legend, zoom controls) use the popover tokens and `occlude()`; controls in the title bar `occlude()` so Windows does not treat their clicks as caption clicks.
- Every state is visible: selection, search matches, hidden groups, collection progress, listener errors. Check light and dark themes.

## Code style

- Code documents itself: names, types and small functions carry the meaning. No comments, no doc comments and no commented-out code in Rust. The plugin keeps only the licence header Vencord's linter requires.
- An `#[allow]` or `#[expect]` must give a `reason`.
- Modules use the 2018+ file layout; no `mod.rs` (`mod_module_files` is denied).
- One concept per module; public items first, private helpers after; `render_*` methods name the region they draw.
- State lives with its owner: `Workspace` owns selection, search and hidden groups; `GraphView` only renders what it is given and emits `GraphEvent`.
- Plugin TypeScript follows Vencord's `oxlint` configuration: double quotes, semicolons, sorted imports, path aliases (`@api`, `@utils`, `@webpack/common`).

## Tests

- Unit tests live in the file they test, in `#[cfg(test)] mod tests { use super::*; ... }` at the end of the file.
- Test the data and geometry layers (`graph`, `layout`, `hull`, `scene`) directly; names state the behaviour (`streamed_updates_keep_people_in_place`).
- UI changes are verified in a running window, in both themes, with data streamed the way the plugin sends it.
