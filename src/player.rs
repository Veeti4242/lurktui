//! Finds, shows and closes the open players.
//!
//! mpv gets a control pipe named after the stream. The pipe exists as long as
//! mpv runs, so nothing has to be saved to know what is playing, whichever way
//! it was opened.

use std::{
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use serde_json::json;

use crate::{
    print::{self, columns, json_lines},
    system,
    target::Target,
    ui::uptime,
};

const PREFIX: &str = "lurktui-";
/// Linux allows about 100 characters for the whole path of a socket. Only
/// YouTube handles in other alphabets come near this.
const MAX_LABEL: usize = 50;

#[derive(Debug, PartialEq)]
struct Player {
    label: String,
    opened_at: Timestamp,
    pipe: String,
}

/// The name of the control pipe, without the folder of all pipes.
pub fn pipe_name(label: &str, opened_ms: u128) -> String {
    // Labels have no "+", and streamlink would split the name at a space.
    format!("{PREFIX}{opened_ms}-{}", short(label).replace(' ', "+"))
}

fn short(label: &str) -> &str {
    let end = label.char_indices().nth(MAX_LABEL).map(|(i, _)| i);
    &label[..end.unwrap_or(label.len())]
}

fn read_name(name: &str) -> Option<Player> {
    let (opened, label) = name.strip_prefix(PREFIX)?.split_once('-')?;
    Some(Player {
        label: label.replace('+', " "),
        opened_at: Timestamp::from_millisecond(opened.parse().ok()?).ok()?,
        pipe: system::pipe_path(name),
    })
}

/// The open players, oldest first.
fn players() -> Result<Vec<Player>> {
    let mut players: Vec<Player> = system::pipes(PREFIX)?
        .iter()
        .filter_map(|name| read_name(name))
        .collect();
    players.sort_by_key(|p| p.opened_at);
    Ok(players)
}

/// Waits until the player of this pipe can be found, as it takes a moment to
/// open. Gives up quietly, because the player may not be mpv.
pub fn wait_for(pipe: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let path = system::pipe_path(pipe);
    while Instant::now() < deadline {
        if players().is_ok_and(|all| all.iter().any(|p| p.pipe == path)) {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// `stream status`
pub fn status(as_json: bool) -> Result<()> {
    let players = players()?;
    if as_json {
        return print::out(&json_lines(players.iter().map(|p| {
            json!({
                "channel": p.label,
                "opened_at": p.opened_at,
                "mpv": p.pipe,
            })
        })));
    }
    if players.is_empty() {
        eprintln!("nothing is playing");
    }
    let now = Timestamp::now().as_second();
    let rows = players
        .iter()
        .map(|p| {
            let open = uptime((now - p.opened_at.as_second()).max(0));
            vec![p.label.clone(), open, p.pipe.clone()]
        })
        .collect::<Vec<_>>();
    print::out(&columns(&rows, &[1]))
}

/// `stream stop`: closes the players of one stream, or all if there is no name.
pub fn stop(name: Option<&str>) -> Result<()> {
    let mut players = players()?;
    if let Some(name) = name {
        // A label such as "youtube abc" is not something `parse` accepts.
        let label = Target::parse(name).map_or(name.to_owned(), |t| t.label);
        players.retain(|p| p.label == short(&label));
        if players.is_empty() {
            bail!("{label} is not playing");
        }
    } else if players.is_empty() {
        eprintln!("nothing is playing");
    }
    for player in &players {
        // streamlink ends by itself once its player is gone.
        system::write_pipe(&player.pipe, "{\"command\":[\"quit\"]}\n")
            .with_context(|| format!("cannot close {}", player.label))?;
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while self::players()?.iter().any(|p| players.contains(p)) {
        if Instant::now() > deadline {
            bail!("the player does not close");
        }
        thread::sleep(Duration::from_millis(50));
    }
    for player in &players {
        print::out(&format!("stopped {}\n", player.label))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipe_names_hold_the_label() {
        for input in [
            "xqc",
            "youtube.com/@Some-One",
            "youtu.be/W7pvT-hFYrA",
            "twitch.tv/videos/123",
        ] {
            let target = Target::parse(input).unwrap();
            let name = pipe_name(&target.label, 1_765_000_000_123);
            assert!(!name.contains([' ', '\\', '"', '\'']), "{name}");
            let player = read_name(&name).unwrap();
            assert_eq!(player.label, target.label);
            assert_eq!(player.opened_at.as_millisecond(), 1_765_000_000_123);
            assert_eq!(player.pipe, system::pipe_path(&name));
        }
        let long = "youtube @".to_owned() + &"%E3%81%82".repeat(30);
        assert!(pipe_name(&long, 1_765_000_000_123).len() < 80);
        assert_eq!(read_name("mpv"), None);
        assert_eq!(read_name("lurktui-x-y"), None);
    }
}
