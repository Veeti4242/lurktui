//! `stream live`: prints who is live, for reading or for scripts.

use std::{
    fmt::Write as _,
    io::{self, ErrorKind, Write as _},
};

use anyhow::Result;
use jiff::Timestamp;
use serde_json::{Value, json};

use crate::{
    app::App,
    store::{Config, State},
    target::Target,
    twitch::{Client, LiveStream},
    ui::{count, uptime},
};

pub fn print(as_json: bool) -> Result<()> {
    // The same channels as in the list.
    let channels = App::new(Config::default(), State::load()?).extra_channels();
    let mut live = Client::open()?.live(&channels)?;
    live.sort_by_key(|s| u64::MAX - s.viewers);
    let text = if as_json {
        json_text(&live)?
    } else {
        if live.is_empty() {
            eprintln!("none of your channels are live");
        }
        table(&live, Timestamp::now())
    };
    match io::stdout().write_all(text.as_bytes()) {
        // Whatever reads this has seen enough, such as `head`.
        Err(e) if e.kind() == ErrorKind::BrokenPipe => Ok(()),
        result => Ok(result?),
    }
}

/// Channel, category, viewers and uptime.
fn table(live: &[LiveStream], now: Timestamp) -> String {
    let width = |text: fn(&LiveStream) -> &str| {
        let widths = live.iter().map(|s| text(s).chars().count());
        widths.max().unwrap_or(0)
    };
    let (login, game) = (width(|s| &s.login), width(|s| &s.game));
    let mut text = String::new();
    for s in live {
        let up = uptime((now.as_second() - s.started_at.as_second()).max(0));
        let viewers = count(s.viewers);
        let _ = writeln!(
            text,
            "{:<login$}  {:<game$}  {viewers:>6}  {up:>7}",
            s.login, s.game
        );
    }
    text
}

fn json_text(live: &[LiveStream]) -> Result<String> {
    let streams = live
        .iter()
        .map(|s| {
            Ok(json!({
                "channel": s.login,
                "name": s.name,
                "category": s.game,
                "title": s.title,
                "viewers": s.viewers,
                "started_at": s.started_at,
                "url": Target::twitch(&s.login)?.url,
            }))
        })
        .collect::<Result<Vec<Value>>>()?;
    let mut text = String::new();
    // Windows PowerShell does not read piped text as UTF-8, so only ASCII.
    for c in serde_json::to_string_pretty(&streams)?.chars() {
        if c.is_ascii() {
            text.push(c);
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                let _ = write!(text, "\\u{unit:04x}");
            }
        }
    }
    text.push('\n');
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::stream;

    #[test]
    fn lines_up() {
        let live = [
            stream("Bravo", "Pokémon", 41_700, 2),
            stream("Al", "Chess", 9, 0),
        ];
        assert_eq!(
            table(&live, Timestamp::now()),
            "bravo  Pokémon   41.7k    2h05m\nal     Chess         9       5m\n"
        );
        assert_eq!(table(&[], Timestamp::now()), "");
    }

    #[test]
    fn json_is_ascii_and_complete() {
        let text = json_text(&[stream("Bravo", "Pokémon 🎮", 9, 0)]).unwrap();
        assert!(text.is_ascii());
        let read: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(read[0]["category"], "Pokémon 🎮");
        assert_eq!(read[0]["url"], "https://www.twitch.tv/bravo");
        assert_eq!(json_text(&[]).unwrap(), "[]\n");
    }
}
