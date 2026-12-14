# lurktui

Watch Twitch, YouTube and TikTok livestreams in [mpv](https://mpv.io), without keeping a heavy browser tab open. Pick a channel from a list in your terminal, press Enter, and it plays.

![The most watched streams, with the category's cover drawn in the terminal](docs/top.png)

- **Your Twitch follows in one list**, live ones first, with viewers, category and uptime
- **Browse and search** the top streams, categories and all channels
- **Notifications** when the channels you choose go live
- **Quality and delay** remembered per channel
- **Chat** in [Chatterino](https://chatterino.com), the browser or another program
- **A browser extension** that opens the page or link you are on in mpv

lurktui is the list and the controls. [streamlink](https://streamlink.github.io) fetches the stream and mpv plays it, so streams keep playing when you close the terminal.

It runs on Windows 10 and 11. Linux and macOS are not supported yet; [help is welcome](CONTRIBUTING.md#linux-and-macos).

## Install

1. Install streamlink and mpv:

   ```powershell
   winget install Streamlink.Streamlink
   winget install shinchiro.mpv
   ```

2. Download the zip from the [latest release](https://github.com/Veeti4242/lurktui/releases/latest) and put `stream.exe` in a folder that is on your `PATH`.

   Or, with [Rust](https://rustup.rs) installed, build it yourself:

   ```powershell
   cargo install --git https://github.com/Veeti4242/lurktui
   ```

3. Open a new terminal and connect your Twitch account:

   ```powershell
   stream login
   ```

   This shows a code to confirm on Twitch. lurktui can then see which channels you follow, and nothing else.

4. Run `stream`.

The program is not signed, so Windows may warn about the downloaded file the first time: choose "More info", then "Run anyway".

Use a terminal with 24-bit colour, such as Windows Terminal, to see the covers.

## Use

```text
stream                  the list
stream xqc              open a Twitch channel
stream @name            open a TikTok live
stream <link>           open a Twitch, YouTube or TikTok link
stream xqc -q 720p      at most 720p, this time only
stream xqc --chat       open the chat too
stream live             print who is live, for scripts (see below)
stream logout           disconnect your Twitch account
```

Opening streams by name or link works without a Twitch login. The list is for Twitch; YouTube and TikTok streams are opened by name, link or the browser extension.

### Keys

| Key | Action |
|---|---|
| Enter | watch, or open the category |
| c | open the chat |
| x | close the stream |
| Q | quality, low latency and segments for this channel |
| b | bell: notify when the channel goes live |
| f | favourite channel or category: shown first |
| y | copy the link |
| Ctrl+Enter, Ctrl+O | open in the browser |
| 1 2 3 4, Tab | Following, Top, Categories, Search |
| / | filter or search; in Following it also opens any name or link you type |
| Esc | clear the text, leave the category |
| Up/Down, j/k, PgUp/PgDn, g/G | move |
| l | show or hide streamlink's output |
| i | show or hide the cover |
| o | show or hide offline channels |
| r | refresh |
| ? | show the keys |
| q, Ctrl+C | quit; streams keep playing |

While typing, Tab opens the chat, and Ctrl with b, f, l, x or y does the same as the letter.

Marks: `●` live, `○` offline, `…` opening, `▶` playing, `★` favourite, `🔔` bell.

![Categories](docs/categories.png)

### Notifications

Press `b` on a channel to get a Windows notification when it goes live. Clicking it opens the stream. This works only while the list is open.

### Quality and delay

`Q` saves these for one channel, and reopens the stream if it is playing:

- **Quality**: "up to 720p" picks the best one that is not higher.
- **Low latency**: less delay on Twitch, but it buffers sooner on a bad connection.
- **Segments**: how many pieces behind live to start. Fewer means less delay and more buffering. With low latency, streamlink uses at most 2.

### Chat

Twitch chat opens in Chatterino if it is installed (`winget install ChatterinoTeam.Chatterino`, or its 7TV version), in a window with just that channel. Otherwise it opens in the browser. You can read without logging in to Chatterino. To write, and to see badges, log in there under Settings, Accounts; until then it shows "Failed to load channel badges - OAuth token is missing", which is harmless.

YouTube chat opens in the browser and needs the link of the video. There is no chat for TikTok.

### Scripts

`stream live` prints your live channels, most viewers first, with category, viewers and uptime. `stream live --json` adds the title, link and start time, with exact viewer numbers. In PowerShell:

```powershell
# Only one category
stream live | Select-String "Path of Exile"

# Open the most watched stream of a category
$live = stream live --json | Out-String | ConvertFrom-Json
stream ($live | Where-Object category -eq "Path of Exile 2" | Select-Object -First 1).channel
```

`stream NAME` returns once the stream plays, and fails with a message if it cannot be opened.

## Browser extension

For Opera, Chrome, Edge and Brave.

1. Run `stream extension`. It saves the extension in `%LOCALAPPDATA%\lurktui\extension` and tells the browsers where `stream.exe` is.
2. Open your browser's extensions page, turn on Developer mode, choose "Load unpacked" and select that folder.

On a Twitch, YouTube or TikTok page, use the toolbar button or Alt+W, or right-click the page or a link and choose "Open in mpv". The page's own video is paused once mpv plays. If the stream cannot be opened, a notification says why.

The extension sees a page only when you use it there. Run `stream extension` again after updating or moving `stream.exe`, then reload the extension.

## Settings

Optional, in `%APPDATA%\lurktui\config.toml`. These are the defaults:

```toml
quality = "best"      # "720p" for at most 720p, or any streamlink quality
# low_latency = true  # not set: as in streamlink's config
# live_edge = 3       # segments; not set: as in streamlink's config
refresh_secs = 60     # how often the list updates, at least 15
chat = "auto"         # or "chatterino", "browser", or a command (see below)
open_chat = false     # true: open the chat with every stream
covers = true         # false: no category covers
```

`chat` can also be another Twitch chat program, with `{channel}` for the channel name:

```toml
chat = ["chatuino", "--tab", "anonymous@{channel}"]
```

Everything in [streamlink's own config](https://streamlink.github.io/cli/config.html) applies too. To use another player or pass options to mpv, set `player` and `player-args` there.

## If something does not work

- **A stream does not open**: press `l` to see what streamlink says, including the exact command. Updating streamlink fixes most problems after a site has changed.
- **"mpv was not found"**: install it as above, or set `player` in streamlink's config to its full path.
- **"not logged in to Twitch"**: run `stream login`. A login expires after 30 days without use.
- **The extension cannot find the program**: run `stream extension` again.

Otherwise, [open an issue](https://github.com/Veeti4242/lurktui/issues) with the output of `l`.

## Privacy

lurktui has no server and collects nothing. It talks to Twitch for the lists and covers, and streamlink talks to the site you watch. Your Twitch login is kept in the Windows Credential Manager.

<details>
<summary>What it saves, and where</summary>

| What | Where |
|---|---|
| Your settings | `%APPDATA%\lurktui\config.toml` |
| Favourites, bells and channel settings | `%APPDATA%\lurktui\state.json` |
| Twitch login | Windows Credential Manager, `twitch.lurktui` |
| streamlink logs, kept for 7 days | `%LOCALAPPDATA%\lurktui\logs` |
| Browser extension | `%LOCALAPPDATA%\lurktui\extension`, `native-host.json` |
| Registry: name for notifications | `HKCU\Software\Classes\AppUserModelId\lurktui` |
| Registry: the extension's connection | `NativeMessagingHosts\lurktui` under `HKCU\Software\Google\Chrome`, `Microsoft\Edge` and `Chromium` |

To remove it all, run `stream logout`, then delete these and `stream.exe`.

</details>

## Contributing

Bug reports, ideas, pull requests and forks are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) explains how the code is laid out and what a fork should change.

## License

[MIT](LICENSE). Not affiliated with Twitch, YouTube, TikTok, streamlink, mpv or Chatterino.
