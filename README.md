# stream

Watch Twitch, YouTube and TikTok livestreams in mpv from the terminal, through streamlink.

```text
stream                  list your Twitch channels, live ones first
stream xqc              open a Twitch channel
stream @name            open a TikTok live
stream <link>           open a Twitch, YouTube or TikTok link
stream xqc -q 720p60    choose the quality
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
| f (Ctrl+F while typing) | add or remove a favourite, shown first |
| o | hide or show offline channels |
| r | refresh now, including newly followed channels |
| Esc | clear the filter |
| q, Ctrl+C | quit |

Marks: `●` live, `○` offline, `…` opening, `▶` playing, `★` favourite.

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
```

Player and low-latency options stay in streamlink's own config.

## Code

| File | Purpose |
|---|---|
| `src/target.rs` | turns a name or link into a stream URL; only these three sites are accepted |
| `src/launch.rs` | starts streamlink in the background and reads its log for the status |
| `src/twitch.rs` | Twitch login and API |
| `src/app.rs`, `src/ui.rs` | the list: state and keys, and drawing |
| `src/store.rs` | settings and favourites |

`cargo test` needs no network or account.

## Next

A browser extension (Opera GX) that sends the current page or a link to `stream`, using native messaging.
