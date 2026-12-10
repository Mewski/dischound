# Dischound Vesktop plugin

A [Vencord](https://vencord.dev) user plugin that collects your friend graph from inside Vesktop and sends it to the Dischound desktop app. It uses Discord's own client to make requests, so your token is never read or copied.

## What it sends

For every friend: username, display name, avatar, mutual friends, and mutual servers (with your nickname there). It also sends the name and icon of every server you are in. Data goes only to the Dischound app on this computer (`http://127.0.0.1:<port>/api/ingest`).

## Installing

Vencord only loads plugins that are built into it, so the plugin comes as a Vencord build that Vesktop loads instead of its own.

### Download

1. Download `dischound-vencord-<version>.zip` from the [latest release](https://github.com/Mewski/dischound/releases/latest) and extract it to a folder you keep.
2. In Vesktop, go to **Vesktop Settings**, click **Open Developer Settings** at the bottom, and under **Vencord Location** press **Change** and select that folder. Fully close and restart Vesktop.
3. In **Vencord > Plugins**, enable **Dischound**.

This build does not update itself; download the new file with each release.

### Nix

`nix run github:Mewski/dischound#vesktop` starts Vesktop with the plugin built in. `nix build github:Mewski/dischound#vencord` builds only the Vencord folder.

### From source

You need [git](https://git-scm.com/downloads), [Node.js](https://nodejs.org/en/download/) and [pnpm](https://pnpm.io/installation).

1. Clone Vencord and install its dependencies:

   ```sh
   git clone https://github.com/Vendicated/Vencord
   cd Vencord
   pnpm install --frozen-lockfile
   ```

2. Copy the `dischound` folder from this directory to `Vencord/src/userplugins/dischound` (create `src/userplugins` if it does not exist).

3. Build Vencord:

   ```sh
   pnpm build
   ```

4. Select the `dist` folder inside your Vencord folder as the **Vencord Location**, as in step 2 of **Download**, and enable **Dischound**.

After updating Vencord or this plugin, copy the folder again and rerun `pnpm build`, then restart Vesktop.

## Collecting

1. Start the Dischound app first.
2. In Vesktop, open the Dischound plugin settings and click **Collect new friends** or **Collect all friends**. If the **VencordToolbox** plugin is enabled, the same actions are in its toolbox menu.
   - **Collect new friends** keeps everyone Dischound already has and collects only the friends it is missing, so it also continues a stopped collection.
   - **Collect all friends** collects everyone again, refreshing mutual friends and servers.
3. The graph fills in live in Dischound as friends are collected. Click **Stop** to cancel at any time, including while Discord is rate limiting requests.

Settings:

- **Port**: the port the Dischound app listens on (default `7331`).
- **Request delay**: milliseconds between profile requests (default `1200`). After each rate limit the delay doubles for the rest of the collection, up to 10 seconds, and the settings show a countdown while the rate limit is waited out.
