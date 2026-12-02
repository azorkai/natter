<p align="center">
  <img src="docs/art/banner.png" width="800" alt="natter, a lightweight native Slack desktop client in Rust: a channel with threads, reactions and files, in a dark window over a warm blurred backdrop">
</p>

<h1 align="center">natter</h1>

<p align="center">
  <b>A lightweight native Slack desktop client written in Rust.</b><br>
  No Electron. No WebView. One small binary for Windows, macOS and Linux.
</p>

<p align="center">
  <a href="https://github.com/azorkai/natter/actions/workflows/ci.yml"><img src="https://github.com/azorkai/natter/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue" alt="License: MIT OR Apache-2.0"></a>
  <img src="https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux-informational" alt="Platforms">
</p>

**natter is a lightweight native Slack desktop client written in Rust: an Electron-free Slack
alternative client** for people who keep Slack open all day and want it to stop competing with
their editor, browser and games for memory. It talks to the official Slack Web API and receives
messages in real time over Socket Mode, using a Slack app you create in your own workspace from
the manifest in this repository. The interface is drawn with [egui](https://github.com/emilk/egui)
on the GPU; there is no browser engine inside.

![natter showing a channel with threads, reactions, an image preview and a code block (dark theme)](docs/screens/channel-dark.png)

| Thread panel | Search | Light theme |
|---|---|---|
| ![Thread panel](docs/screens/thread-dark.png) | ![Search results](docs/screens/search-light.png) | ![Light theme](docs/screens/channel-light.png) |

| Profile card | Emoji picker | Sign-in |
|---|---|---|
| ![Profile card](docs/screens/profile-dark.png) | ![Emoji picker](docs/screens/picker-light.png) | ![Sign-in screen](docs/screens/signin-dark.png) |

*Screenshots use a made-up demo workspace (`natter --demo`); every name and message in them is fictional.*

## Contents

- [Features](#features)
- [Install](#install)
- [Set up your Slack app](#set-up-your-slack-app)
- [Sign in](#sign-in)
- [Memory and size](#memory-and-size)
- [Build from source](#build-from-source)
- [How it works](#how-it-works)
- [FAQ](#faq)
- [Limitations](#limitations)
- [Check it against your own workspace](#check-it-against-your-own-workspace)
- [License](#license)

## Features

- **Sidebar** with channels, private channels, direct messages and group DMs; unread and mention
  counts, starred conversations, recent DMs first, presence dots, one tile per workspace.
- **Message history** with paged loading (`conversations.history` cursors), day separators,
  grouping of consecutive messages from the same person, an *(edited)* marker, bot names.
- **Slack formatting (mrkdwn)**: bold, italic, strikethrough, `inline code`, code blocks, quotes,
  lists, links, `@user` and `#channel` mentions, `@here`, user groups, and `:emoji:` short codes,
  including your workspace's **custom emoji as images**. Block Kit `rich_text` and `section`
  blocks are rendered too.
- **Threads**: reply counts with the people who replied, a thread panel, replying in a thread.
- **Send, edit and delete** your own messages (optimistic, with retry on failure); `@name` and
  `#channel` are turned into real mentions.
- **Reactions**: add or remove with one click, an emoji picker with search and custom emoji.
- **Files and images**: authenticated previews of images (`url_private` with your token), file
  cards for everything else, an image cache with a hard texture ceiling, uploads via the
  `files.getUploadURLExternal` flow (button or drag and drop).
- **Search** across messages (`search.messages`), **profile cards** with status and presence.
- **Desktop notifications** for DMs and mentions that never steal focus.
- **Real time** over Socket Mode with automatic reconnects and envelope acknowledgements.
- **Rate-limit aware**: per-method pacing by Slack's rate-limit tiers, `Retry-After` honoured on
  429, user and channel caches.
- **Several workspaces** side by side, **light and dark themes**, an original look (not a Slack clone).
- **Tokens stay in your OS keychain** (Windows Credential Manager, macOS Keychain, Secret Service).

## Install

Download the archive for your platform from the
[latest release](https://github.com/azorkai/natter/releases/latest):

| Platform | File | Notes |
|---|---|---|
| Windows 10/11 (x64) | `natter-<version>-x86_64-pc-windows-msvc.zip` | Unzip, run `natter.exe`. |
| macOS 11+ (Apple Silicon) | `natter-<version>-aarch64-apple-darwin.zip` | Unzip, move `natter.app` to Applications. The build is not notarized: right-click → Open the first time. |
| macOS 11+ (Intel) | `natter-<version>-x86_64-apple-darwin.zip` | Same as above. |
| Linux (x64, X11/Wayland) | `natter-<version>-x86_64-unknown-linux-gnu.tar.gz` | Extract and run `./natter`. A `.desktop` file and icon are included. A Secret Service provider (GNOME Keyring, KWallet) is needed to store tokens. |

Every archive has a `.sha256` checksum next to it. Want to look around first? Run
`natter --demo` for the made-up workspace from the screenshots; it needs no account and no network.

## Set up your Slack app

natter uses only official, documented Slack APIs. To get tokens, you create a small Slack app in
your workspace. It takes about two minutes and the app only ever acts as you.

1. Open <https://api.slack.com/apps> and choose **Create New App → From a manifest**.
2. Pick your workspace, choose YAML, and paste the contents of
   [`slack-app-manifest.yaml`](slack-app-manifest.yaml) (natter's sign-in screen also has a
   **Copy manifest** button). Review and create.
3. **Install the app**: *OAuth & Permissions → Install to Workspace*, then allow. If your workspace
   requires approval, this sends a request to your admins (see the [FAQ](#faq)).
4. Copy the **User OAuth Token** (starts with `xoxp-`) from *OAuth & Permissions*.
5. Create the **App-Level Token**: *Basic Information → App-Level Tokens → Generate Token and
   Scopes*, add the `connections:write` scope, generate, and copy the token (starts with `xapp-`).
   Socket Mode, which delivers new messages in real time, needs it.

What the manifest asks for, and why:

| Setting | Purpose |
|---|---|
| User scopes `channels/groups/im/mpim:history` and `:read` | List your conversations and read their history. |
| `channels/groups/im/mpim:write` | Mark conversations as read (`conversations.mark`). |
| `chat:write` | Send, edit and delete your messages. |
| `reactions:read`, `reactions:write` | Show and change reactions. |
| `files:read`, `files:write` | Image previews and uploads. |
| `users:read`, `users.profile:read`, `team:read` | Names, avatars, status, presence, workspace name. |
| `search:read` | Message search. |
| `emoji:read` | Custom emoji. |
| Socket Mode + user event subscriptions | New messages, edits, deletions, reactions and channel changes, without a public URL. |
| `pkce_enabled` + `http://localhost:47823/natter/callback` | Only for **Sign in with Slack** (below). Slack makes PKCE a one-way switch for an app; delete that line before creating the app if you will only paste tokens. |

There is no bot user and no bot scope: natter reads and writes exactly what your own account can.

## Sign in

natter offers two ways, both on the first screen (and under the **+** tile to add more workspaces):

- **Paste tokens.** Paste the `xoxp-` User OAuth Token and the `xapp-` App-Level Token, then
  **Connect**. natter checks them with `auth.test` and stores them in the OS keychain.
- **Sign in with Slack.** Enter your app's **Client ID** (*Basic Information*) and the `xapp-`
  token, then **Open Slack sign-in**. Your browser opens Slack's consent page; natter receives the
  answer on `http://localhost:47823` and exchanges it with
  [PKCE](https://docs.slack.dev/authentication/using-pkce), so no client secret is ever embedded.
  Tokens issued this way rotate; natter refreshes them before they expire. The app-level token
  still has to be pasted because Slack only issues it in the app settings.

Each workspace needs its own app (create it from the same manifest). Workspaces appear as tiles
on the left; click one to switch.

Keyboard: **Enter** sends, **Shift+Enter** adds a line, **Esc** cancels an edit or closes the
emoji picker, **Enter** in the sidebar search box searches.

## Memory and size

The goal is a Slack client that costs a fraction of the official Electron app. Numbers below are
only the ones that were actually measured; everything else is marked *to be measured*.

| | Slack desktop (Electron) | natter |
|---|---|---|
| Windows installer / download | 166,857,792 bytes (`SlackSetup.exe` 4.53.292, x64, checked 2026-12-02) | 5,823,132 bytes (zip of the v0.1.0 release build with docs, measured 2026-12-02) |
| Installed program | to be measured | 13,251,072 bytes (one `natter.exe`, x64 release build, 2026-12-02) |
| RAM, one workspace, idle 5 min | to be measured | to be measured |
| RAM, three workspaces, idle 5 min | to be measured | to be measured |
| Processes | to be measured | 1 |

How to measure it yourself on Windows (same account, same workspaces, both apps idle for five
minutes with one channel open):

```powershell
# private bytes and working set of all processes of an app, in MB
foreach ($name in 'slack', 'natter') {
  $p = Get-Process $name -ErrorAction SilentlyContinue
  if ($p) {
    '{0,-7} processes: {1,2}  working set: {2,6:N0} MB  private: {3,6:N0} MB' -f $name, $p.Count,
      (($p | Measure-Object WorkingSet64 -Sum).Sum / 1MB), (($p | Measure-Object PrivateMemorySize64 -Sum).Sum / 1MB)
  }
}
```

On macOS use Activity Monitor's *Memory* column (sum all *Slack Helper* processes); on Linux
`ps -o rss= -C slack | paste -sd+ | bc`. Results are welcome in an issue.

## Build from source

You need a recent stable Rust toolchain (1.85 or newer).

```sh
git clone https://github.com/azorkai/natter
cd natter
cargo run --release            # or: cargo run --release -- --demo
```

On Linux install the windowing libraries first, e.g. on Debian/Ubuntu:

```sh
sudo apt install libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev libgl1-mesa-dev
```

Development checks (the same as CI):

```sh
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The UI tests render the demo workspace offscreen and compare it with the images in
`tests/snapshots/` (on Windows; other platforms skip the pixel comparison because fonts differ).
After an intended visual change run `UPDATE_SNAPSHOTS=1 cargo test --test ui`; add
`NATTER_SCREENS=1` to also refresh the README screenshots in `docs/screens/`.

## How it works

```
 egui UI thread ──Command──▶ backend dispatcher ──▶ API worker pool ──HTTPS──▶ slack.com/api
      ▲                            │                image pool ─────HTTPS──▶ files.slack.com
      └────────────Event───────────┘                Socket Mode thread ─WSS─▶ wss-primary.slack.com
```

- **UI**: [eframe/egui](https://github.com/emilk/egui) with the OpenGL (glow) backend. Drawing
  happens only when something changes, so an idle window uses no CPU.
- **Backend**: plain threads and channels, no async runtime. All HTTP goes through a small `Http`
  trait (blocking [`ureq`](https://github.com/algesten/ureq) + rustls in the app, scripted
  responses in tests); the WebSocket goes through a `Connector` trait
  ([`tungstenite`](https://github.com/snapview/tungstenite-rs) + rustls in the app).
- **Real time**: `apps.connections.open` with the app-level token, then Socket Mode envelopes are
  acknowledged immediately, retried deliveries are de-duplicated by `event_id`, and the client
  reconnects on `disconnect` / dropped connections with exponential backoff.
- **Rate limits**: every Web API method is paced with a sliding one-minute window for its tier
  (Tier 1-4, `chat.postMessage` ~1/s); a 429 blocks that method for exactly `Retry-After` seconds.
- **State**: a pure, unit-tested model (`src/state.rs`) handles ordering, grouping, unread
  counts, optimistic sends and live edits; the UI only draws it.
- **Secrets**: [`keyring`](https://crates.io/crates/keyring) for tokens; the JSON config holds
  only workspace names, theme and starred conversations. Tokens are redacted from all `Debug`
  output and are only sent to `slack.com` and Slack's file hosts (never to avatar CDNs or links).

## FAQ

**Is this allowed? Is it an official Slack client?**
natter is an independent, unofficial project. It uses only Slack's public, documented APIs
through an app you create and install in your own workspace, the same way any internal
integration does. It does not scrape browser cookies or use the private `xoxc` session tokens
of the official client.

**Do I need my workspace admin's permission?**
That depends on your workspace. Many workspaces let members install apps; others require
**app approval**, in which case *Install to Workspace* sends a request to the admins and natter
works once they approve it. Enterprise Grid organisations may restrict custom apps entirely.
If your admins have questions, the manifest in this repository lists every permission and why.

**Is it secure? Where do my tokens go?**
Tokens are stored in your operating system's credential store and are sent only to Slack
(`slack.com` for API calls, Slack's file hosts for previews and downloads). There is no natter
server, no telemetry and no analytics. The app you create has no bot user; its token can do what
your account can do, so treat it like a password: revoke it any time under *OAuth & Permissions*
or by removing the app. Sign out in natter (*Settings → Sign out*) deletes the stored tokens.

**Why do I need two tokens?**
The user token (`xoxp-`) reads and writes on your behalf through the Web API. The app-level
token (`xapp-`) opens the Socket Mode WebSocket that delivers new messages instantly without a
public server.

**Why don't my unread counts match the official app exactly?**
Slack's public API has no "all unread counts" call. natter reads each conversation's last-read
position after connecting and counts newer messages (up to 100), then keeps counts live from
Socket Mode. Threads you follow and *Saved* items are not part of the public API.

**Will Slack rate-limit me?**
natter paces itself to Slack's published tiers and waits when told to. Slack applies stricter
limits on `conversations.history` to *commercially distributed* non-Marketplace apps; an app you
create for your own workspace is an internal app and keeps the regular tier.

**Calls, huddles, canvases, workflows?**
Not supported; there are no public APIs for most of them. See [Limitations](#limitations).

## Limitations

- No huddles/calls, canvases, lists, workflows or Slack Connect invitations.
- Animated GIFs and custom emoji show their first frame.
- Threads you follow, *Saved for later*, drafts and reminders are not available through the
  public API. "Starred" in natter is a local list (Slack's stars API is deprecated).
- Unread counts are computed (see the FAQ), so they can differ slightly from the official app.
- `@mention` autocompletion in the composer is not there yet; typing `@handle` still produces a
  real mention when the handle is known.
- The macOS build is not notarized.

## Check it against your own workspace

The automated tests run against recorded Slack responses and a scripted Socket Mode server, not
a live workspace. With your own workspace, these steps verify the whole path:

1. Create the app from the manifest, install it, and sign in with pasted tokens. The sidebar
   lists your channels and DMs; the status under the workspace name disappears once Socket Mode
   says hello.
2. Open a busy channel and scroll up: older pages load; day separators and grouping look right.
3. From the official app or your phone, post a message, edit it, react to it and delete it: each
   change appears in natter within a second or two.
4. In natter, send a message with `*bold*`, `@someone` and `:tada:`; edit and delete it; add and
   remove a reaction; reply in a thread. Check the result in the official app.
5. Attach an image (button or drag and drop) and open a channel with images: previews load.
6. Search for a word you know exists; open a profile from an avatar.
7. Have someone DM you while natter is in the background: a notification appears and the window
   does not come to the front.
8. Disconnect the network for a minute and reconnect: natter shows *Reconnecting…* and resumes.
9. Optional: create a second app in another workspace and add it with the **+** tile; try
   **Sign in with Slack** with the Client ID.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option. The bundled Inter font is under the SIL Open Font
License 1.1 (see [`assets/CREDITS.md`](assets/CREDITS.md)).

natter is an unofficial client. It is not affiliated with, endorsed by or sponsored by
Slack Technologies, LLC or Salesforce, Inc. "Slack" is a trademark of Slack Technologies, LLC,
used here only to describe what natter connects to.
