# stream

Watch Twitch, YouTube and TikTok livestreams in mpv from the terminal, through streamlink.

```text
stream                  list your Twitch channels, live ones first
stream xqc              open a Twitch channel
stream @name            open a TikTok live
stream <link>           open a Twitch, YouTube or TikTok link
stream xqc -q 720p60    choose the quality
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

| Key | Action |
|---|---|
| Enter | watch |
| Up/Down, j/k, PgUp/PgDn, g/G | move |
| / | filter by channel or game; a name or link that is not listed can be opened too |
| c (Tab while typing) | open the chat, also of offline channels |
| f (Ctrl+F while typing) | add or remove a favourite, shown first |
| o | hide or show offline channels |
| r | refresh now, including newly followed channels |
| Esc | clear the filter |
| q, Ctrl+C | quit |

Marks: `●` live, `○` offline, `…` opening, `▶` playing, `★` favourite.

## Chat

Twitch chat opens in [Chatterino](https://chatterino.com) if it is installed (`winget install ChatterinoTeam.Chatterino`, or its 7TV version), otherwise as a popout in the browser. Reading works without logging in to Chatterino; to write, log in there.

Each chat gets its own Chatterino window with just that channel, even if Chatterino is already open. Your own tabs are not changed.

YouTube chat opens in the browser and needs the link of the video. There is no chat for TikTok.

## Files

| What | Where |
|---|---|
| Settings (optional, written by you) | `%APPDATA%\stream\config.toml` |
| Favourites and Client ID | `%APPDATA%\stream\state.json` |
| Twitch login | Windows Credential Manager, `twitch.stream-tui` |
| streamlink logs, kept for 7 days | `%LOCALAPPDATA%\stream\logs` |

`config.toml`, with the defaults:

```toml
quality = "best"      # anything streamlink accepts, e.g. "720p60,720p,best"
refresh_secs = 60     # how often the list updates, at least 15
chat = "auto"         # or "chatterino", "browser", or a command (see below)
open_chat = false     # true: open the chat with every stream
```

`chat` can also be another Twitch chat program, with `{channel}` for the channel name:

```toml
chat = ["chatuino", "--tab", "anonymous@{channel}"]
```

Player and low-latency options stay in streamlink's own config.

## Code

| File | Purpose |
|---|---|
| `src/target.rs` | turns a name or link into a stream URL; only these three sites are accepted |
| `src/launch.rs` | starts streamlink in the background and reads its log for the status |
| `src/chat.rs` | opens the chat in Chatterino, the browser or another program |
| `src/twitch.rs` | Twitch login and API |
| `src/app.rs`, `src/ui.rs` | the list: state and keys, and drawing |
| `src/store.rs` | settings and favourites |

`cargo test` needs no network or account.

## Next

A browser extension (Opera GX) that sends the current page or a link to `stream`, using native messaging.
