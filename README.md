# stream

Watch Twitch, YouTube and TikTok livestreams in mpv from the terminal, through streamlink.

```text
stream                  list your Twitch channels, live ones first
stream xqc              open a Twitch channel
stream @name            open a TikTok live
stream <link>           open a Twitch, YouTube or TikTok link
stream xqc -q 720p      at most 720p, this time only
stream xqc --chat       open the chat too
stream login            connect your Twitch account
stream logout           disconnect it
```

mpv opens in its own window and keeps playing when the list or the terminal is closed.

## Setup

Needs [Rust](https://rustup.rs), and [streamlink](https://streamlink.github.io) on `PATH` with mpv set as its player in `%APPDATA%\streamlink\config`.

```powershell
cargo install --path .
stream login
```

`stream login` asks for a Twitch Client ID the first time and explains how to create one. The login only allows reading the list of followed channels. It is renewed automatically, and expires if unused for 30 days.

## Keys

`?` shows them in the list.

| Key | Action |
|---|---|
| Enter | watch, or open the category |
| c | open the chat, also of offline channels |
| x | close the stream |
| Q | quality, low latency and segments for this channel |
| b | bell: notify when the channel goes live |
| f | favourite channel or category: shown first |
| y | copy the link |
| Ctrl+Enter, Ctrl+O | open in the browser |
| l | show or hide streamlink's output |
| i | show or hide the cover |
| 1 2 3 4, Tab | Following, Top, Categories, Search |
| / | filter or search; in Following also opens any name or link typed |
| Esc | clear the text, leave the category |
| Up/Down, j/k, PgUp/PgDn, g/G | move |
| o | hide or show offline channels |
| r | refresh now, including newly followed channels |
| q, Ctrl+C | quit; streams keep playing |

While typing, Tab opens the chat, and Ctrl with b, f, l, x or y does the same as the letter.

Marks: `●` live, `○` offline, `…` opening, `▶` playing, `★` favourite, `🔔` bell.

The cover of the selected category or stream is drawn with coloured block characters if the terminal is at least 87 columns wide. It needs a terminal with 24-bit colour, such as Windows Terminal.

## Notifications

A channel with a bell gives a Windows notification when it goes live; clicking it opens the stream. This works only while the list is open.

## Quality and delay

`Q` saves these for one channel, and reopens the stream if it is playing. "default" uses `config.toml`, and then streamlink's own config.

- **Quality**: "up to 720p" picks the best one that is not higher.
- **Low latency**: less delay on Twitch, but buffers sooner on a bad connection.
- **Segments**: how many pieces before the live position to start from (streamlink's `--hls-live-edge`). Fewer means less delay and more buffering. With low latency streamlink uses at most 2.

## Chat

Twitch chat opens in [Chatterino](https://chatterino.com) if it is installed (`winget install ChatterinoTeam.Chatterino`, or its 7TV version), otherwise as a popout in the browser. Reading works without logging in to Chatterino; to write, log in there.

Each chat gets its own Chatterino window with just that channel, even if Chatterino is already open. Your own tabs are not changed.

YouTube chat opens in the browser and needs the link of the video. There is no chat for TikTok.

## Browser extension

For Opera, Chrome, Edge and Brave. It opens the page or link you are on in mpv, for all three sites.

1. Run `stream extension`. It writes the extension to `%LOCALAPPDATA%\stream\extension` and tells the browsers where `stream` is.
2. Open the browser's extensions page, turn on Developer mode, choose "Load unpacked" and that folder.

Then use the toolbar button, Alt+W, or right-click a page or link and choose "Open in mpv". The page's own video is paused once mpv plays. The button shows `…` while opening, `▶` when it plays and `!` if it failed, with the reason in a notification.

It uses the same quality and chat settings as the list. It sees a page only when you use it there. After updating `stream`, run `stream extension` again and reload the extension.

## Files

| What | Where |
|---|---|
| Settings (optional, written by you) | `%APPDATA%\stream\config.toml` |
| Favourites, bells, channel settings and Client ID | `%APPDATA%\stream\state.json` |
| Twitch login | Windows Credential Manager, `twitch.stream-tui` |
| Name for notifications | registry, `HKCU\Software\Classes\AppUserModelId\stream-tui` |
| Browser extension, and the file that names this program to browsers | `%LOCALAPPDATA%\stream\extension`, `native-host.json` |
| Its registration | registry, `NativeMessagingHosts\stream_tui` under `HKCU\Software\Google\Chrome`, `Microsoft\Edge` and `Chromium` |
| streamlink logs, kept for 7 days | `%LOCALAPPDATA%\stream\logs` |

`config.toml`, with the defaults:

```toml
quality = "best"      # "720p" for at most 720p, or any streamlink quality
# low_latency = true  # not set: as in streamlink's config
# live_edge = 3       # not set: as in streamlink's config
refresh_secs = 60     # how often the list updates, at least 15
chat = "auto"         # or "chatterino", "browser", or a command (see below)
open_chat = false     # true: open the chat with every stream
covers = true         # false: no category covers
```

`chat` can also be another Twitch chat program, with `{channel}` for the channel name:

```toml
chat = ["chatuino", "--tab", "anonymous@{channel}"]
```

Player options stay in streamlink's own config.

## Code

| File | Purpose |
|---|---|
| `src/target.rs` | turns a name or link into a stream URL; only these three sites are accepted |
| `src/launch.rs` | starts streamlink in the background and reads its log for the status |
| `src/chat.rs` | opens the chat in Chatterino, the browser or another program |
| `src/twitch.rs` | Twitch login and API |
| `src/app.rs`, `src/panel.rs` | the list and its settings popup: state and keys |
| `src/ui.rs` | drawing |
| `src/cover.rs` | loads category covers and draws them as characters |
| `src/list.rs` | the loop that loads data and carries out the actions |
| `src/notify.rs` | Windows notifications |
| `extension/` | the browser extension |
| `src/browser.rs` | installs the extension and answers it |
| `src/store.rs` | settings and favourites |

`cargo test` needs no network or account.
