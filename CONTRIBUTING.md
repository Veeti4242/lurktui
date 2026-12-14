# Contributing

For a bug, open an issue with what you did, what happened, and streamlink's output (`l` in the list). For a larger change, open an issue first so we can agree on it before you write it.

lurktui should stay small: a list that opens streams quickly. Playing video belongs to mpv, sites to streamlink, and chat to chat programs.

A new feature should work as a command first; the list is one way to use it. If it can be done by combining the commands, mpv and streamlink, it is better as an example in the README. Commands print little unless asked, never ask questions, and keep their fields and exit codes, because scripts and agents depend on them. When you change one, update `skills/lurktui/SKILL.md` too.

## Build and check

You need a current stable [Rust](https://rustup.rs).

```powershell
cargo run                  # the list
cargo run -- xqc           # open a channel
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test                 # needs no network or account
```

Pull requests are checked with the last three.

## Code

| File | Purpose |
|---|---|
| `src/main.rs` | the commands |
| `src/target.rs` | turns a name or link into a stream URL; only the three sites are accepted |
| `src/launch.rs` | starts streamlink and reads its log for the status |
| `src/chat.rs` | opens the chat |
| `src/twitch.rs` | Twitch login and API |
| `src/app.rs`, `src/panel.rs` | the list and its settings popup: state and keys |
| `src/ui.rs` | drawing |
| `src/cover.rs` | loads category covers and draws them as characters |
| `src/list.rs` | the loop that loads data and carries out the actions |
| `src/print.rs` | `stream live`, `top` and `search`, and how all commands print |
| `src/player.rs` | `stream status` and `stop`: finds mpv by its control pipe |
| `src/watch.rs` | `stream watch` |
| `src/irc.rs` | `stream chat` |
| `src/notify.rs` | Windows notifications |
| `src/browser.rs`, `extension/` | the browser extension, and the part that answers it |
| `src/store.rs` | settings and saved state |

`app.rs` has no terminal or network code, so what a key does can be tested directly; see `src/app/tests.rs`.

For the extension, change the files in `extension/`, then run `cargo run -- extension` and reload it in the browser. This connects the browser to the program in `target\debug`; run `stream extension` to switch back.

## Linux and macOS

Most of the code does not depend on the system. These parts do:

- `src/launch.rs`: finding streamlink and mpv, and closing streamlink together with the player (`taskkill`)
- `src/player.rs`: the control pipes; elsewhere mpv uses a socket file
- `src/twitch.rs`: the login is kept with the `keyring` crate, which is set to Windows only in `Cargo.toml`
- `src/notify.rs`: notifications
- `src/browser.rs`: connecting the browsers, and taking over the pipes to them

## Forks

Change these if you publish a fork:

- `CLIENT_ID` in `src/twitch.rs`: register your own free app at <https://dev.twitch.tv/console/apps/create>, with Client Type "Public" and the OAuth Redirect URL `http://localhost:3000`
- the name `lurktui` in `Cargo.toml`, `src/store.rs`, `src/twitch.rs`, `src/notify.rs`, `src/browser.rs`, `src/player.rs` and `extension/`, so both can be installed
- `key` in `extension/manifest.json`, and the extension ID that follows from it in `src/browser.rs`

## Release

Set the version in `Cargo.toml` and `extension/manifest.json`, commit, and push a tag such as `v0.2.0`. GitHub then builds the zip and publishes the release.
