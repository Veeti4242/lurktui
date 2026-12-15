# lurktui

Watch Twitch, YouTube, TikTok and Kick livestreams in [mpv](https://mpv.io), without keeping a heavy browser tab open. Pick a channel from a list in your terminal, press Enter, and it plays.

![The most watched streams, with the category's cover drawn in the terminal](docs/top.png)

- **Your Twitch follows in one list**, live ones first, with viewers, category and uptime
- **Your own list of streams** from YouTube, TikTok and Kick, with who is live
- **Browse and search** the top streams, categories and all channels
- **Notifications** when the channels you choose go live
- **Quality and delay** remembered per channel
- **Chat** in [Chatterino](https://chatterino.com), the browser or another program
- **A browser extension** that opens the page or link you are on in mpv
- **Commands for scripts and AI agents** to find, open, follow and close streams

lurktui is the list and the controls. [streamlink](https://streamlink.github.io) fetches the stream and mpv plays it, so streams keep playing when you close the terminal.

It runs on Windows 10 and 11, and on [Linux](#linux), which is new and less tested. macOS is not supported yet; [help is welcome](CONTRIBUTING.md#linux-and-macos).

## Install

1. Install streamlink and mpv:

   ```powershell
   winget install Streamlink.Streamlink
   winget install shinchiro.mpv
   ```

2. Download the Windows zip from the [latest release](https://github.com/Veeti4242/lurktui/releases/latest) and put `stream.exe` in a folder that is on your `PATH`.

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

### Linux

```bash
curl -fsSL https://raw.githubusercontent.com/Veeti4242/lurktui/main/install.sh | sh
```

This puts `stream` in `~/.local/bin` and installs what is missing: mpv and `notify-send` with your package manager, which asks for your password, and a current streamlink with pipx or uv, as some distributions have an old one that no longer works with every site. With `LURKTUI_NO_DEPS=1` before `sh`, it only says what is missing. Run it again to update lurktui. Then run `stream login`, then `stream`.

By hand: install mpv and a current streamlink (`pipx install streamlink`), and put `stream` from the `linux-x64.tar.xz` of the [latest release](https://github.com/Veeti4242/lurktui/releases/latest) in a folder on your `PATH`. For another processor, build it with [Rust](https://rustup.rs) and a C compiler (`build-essential` on Debian and Ubuntu): `cargo install --git https://github.com/Veeti4242/lurktui`.

What is different from Windows:

- Notifications need `notify-send`, from the package `libnotify-bin` or `libnotify`.
- The Twitch login is kept in a file that only your user can read, `~/.local/share/lurktui/login.json`.
- The other files are in `~/.config/lurktui` and `~/.local/share/lurktui`.
- A link copied with `y` is gone when you quit the list, unless your desktop has a clipboard manager.
- A terminal chat program needs a terminal in its command: `chat = ["foot", "chatuino", "--tab", "anonymous@{channel}"]`.
- The browser extension does not work with browsers installed as a Flatpak or Snap.
- In WSL, these lines in `~/.config/streamlink/config` make mpv use the graphics card:

  ```ini
  player-env=GALLIUM_DRIVER=d3d12
  player-args=--gpu-context=x11egl --opengl-swapinterval=0
  ```

## Use

```text
stream                  the list
stream xqc              open a Twitch channel
stream @name            open a TikTok live
stream <link>           open a Twitch, YouTube, TikTok or Kick link
stream xqc -q 720p      at most 720p, this time only
stream xqc --chat       open the chat too
stream logout           disconnect your Twitch account
```

A channel that is named like a command, such as `top`, can be opened by its link.

Opening streams by name or link works without a Twitch login. Streams from the other sites can be kept under [Extras](#extras).

### Keys

| Key | Action |
|---|---|
| Enter | watch, or open the category |
| c | open the chat |
| x | close the stream |
| Q | quality, low latency and segments for this channel |
| b | bell: notify when the channel goes live |
| f | favourite channel or category: shown first. On a link from another site: add it to Extras |
| d, Delete | remove from Extras; asks first |
| y | copy the link |
| Ctrl+Enter, Ctrl+O | open in the browser |
| 1 2 3 4 5, Tab | Following, Top, Categories, Search, Extras |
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

### Extras

Extras (`5`) is your own list of streams from YouTube, TikTok and Kick, and shows which are live. To add one:

- in the browser, right-click its page or a link to it and choose "Add to my list"
- in the list, press `/`, paste the link and press Ctrl+F
- in a terminal, `stream extra add LINK NAME`
- or write it in `%APPDATA%\lurktui\extras.txt`, one per line:

  ```text
  # link, then a name if you like
  https://www.youtube.com/@federalreserve  Federal Reserve
  https://kick.com/trainwreckstv
  ```

The link of a YouTube video adds its channel, so the next stream is found too. Favourites and bells work here as well. Next to the list is the thumbnail of a YouTube stream, or Twitch's cover for the category of a Kick stream, which needs the Twitch login.

No login or API key is needed to see who is live: streamlink looks at each one, which takes a few seconds. This happens every two minutes while Extras is shown, and otherwise only for those with a bell.

### Notifications

Press `b` on a channel to get a Windows notification when it goes live. Clicking it opens the stream. This works only while the list is open.

### Quality and delay

`Q` saves these for one channel, and reopens the stream if it is playing:

- **Quality**: "up to 720p" picks the best one that is not higher.
- **Low latency**: less delay on Twitch, but it buffers sooner on a bad connection.
- **Segments**: how many pieces behind live to start. Fewer means less delay and more buffering. With low latency, streamlink uses at most 2.

### Chat

Twitch chat opens in Chatterino if it is installed (`winget install ChatterinoTeam.Chatterino`, or its 7TV version), in a window with just that channel. Otherwise it opens in the browser. You can read without logging in to Chatterino. To write, and to see badges, open Chatterino once from the Start menu and log in under Settings, Accounts. Do not log in from a chat window opened by lurktui: Chatterino forgets it when that window closes. Until you are logged in, it shows "Failed to load channel badges - OAuth token is missing", which is harmless.

YouTube chat opens in the browser and needs the link of the video. From Extras it opens once the channel is live. Kick chat opens in the browser too. There is no chat for TikTok.

## For scripts and agents

Most of what the list does can also be done with a command. These print short lines, never ask a question, and say what went wrong with their exit code, so a script or an AI agent can use them without reading the screen.

```text
stream live             who of your channels is live
stream top              the most watched streams on Twitch
stream search quin      find channels by name
stream status           what is playing, and mpv's control pipe
stream stop quin69      close a stream, or all without a name
stream watch            a line when a channel goes live, changes category or ends,
                        on Twitch or, by link, on YouTube, TikTok and Kick
stream chat quin69      a Twitch channel's chat as text
stream fav add quin69   change the favourites (or `bell`, for notifications)
stream extra            your own list from other sites, and who of it is live
stream doctor           checks the setup and says what to fix
```

They work together, and with other programs:

```powershell
# Open the most watched stream of a category
stream (stream top -c "Path of Exile 2" -n 1 -f channel)

# Open a channel as soon as it plays something
stream watch quin69 -c "path of exile" -n 1; if ($?) { stream quin69 }

# Give the chat to a program of your own, one JSON object per line
stream chat quin69 --json | python my_script.py
```

`-c` picks a category, `-n` limits the number, `-f` picks the fields, and `--json` is for programs. `stream --help` and `stream live --help` list the rest.

lurktui stays out of the rest on purpose. mpv's control pipe does volume, pause and [everything else a player can](https://mpv.io/manual/stable/#json-ipc), and `streamlink --stdout` gives the video and audio. With those, the events and the chat, you can build things like summaries or highlights without changing lurktui.

For AI agents, [SKILL.md](skills/lurktui/SKILL.md) is a one-page guide. Copy the folder `skills/lurktui` to where your agent looks for skills, such as `~/.claude/skills`.

`status` and `stop` know the streams opened by lurktui in mpv, whether from the list, a command or the browser extension.

## Browser extension

For Opera, Chrome, Edge and Brave.

1. Run `stream extension`. It saves the extension in `%LOCALAPPDATA%\lurktui\extension` and tells the browsers where `stream.exe` is.
2. Open your browser's extensions page, turn on Developer mode, choose "Load unpacked" and select that folder.

On a Twitch, YouTube, TikTok or Kick page, use the toolbar button or Alt+W, or right-click the page or a link and choose "Open in mpv". The page's own video is paused once mpv plays. If the stream cannot be opened, a notification says why.

"Add to my list", in the same menu and in some browsers also on a right-click of the toolbar button, keeps the channel: a Twitch one as a favourite, others under [Extras](#extras).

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

Run `stream doctor` first. It checks streamlink, mpv, the Twitch login, the settings and the extension, and says what to do about each problem.

- **A stream does not open**: press `l` to see what streamlink says, including the exact command. Updating streamlink fixes most problems after a site has changed.
- **"mpv was not found"**: install it as above, or set `player` in streamlink's config to its full path.
- **"not logged in to Twitch"**: run `stream login`. A login expires after 30 days without use.
- **The extension cannot find the program**: run `stream extension` again.

Otherwise, [open an issue](https://github.com/Veeti4242/lurktui/issues) with the output of `l`.

## Privacy

lurktui has no server and collects nothing. It talks to Twitch for the lists, covers and `stream chat`, and to YouTube for the thumbnails of your extras and the channel of a video you add. `stream doctor` asks GitHub and PyPI for the newest lurktui and streamlink. streamlink talks to the sites you watch and those of your extras. Your Twitch login is kept in the Windows Credential Manager, or on Linux in a file only you can read.

<details>
<summary>What it saves on Windows, and where</summary>

| What | Where |
|---|---|
| Your settings | `%APPDATA%\lurktui\config.toml` |
| Extras | `%APPDATA%\lurktui\extras.txt` |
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

[MIT](LICENSE). Not affiliated with Twitch, YouTube, TikTok, Kick, streamlink, mpv or Chatterino.
