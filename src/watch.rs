//! `stream watch`: prints a line when something changes, so a script or an
//! agent can wait instead of asking again and again.

use std::{collections::HashMap, fmt, thread, time::Duration};

use anyhow::Result;
use jiff::Zoned;
use serde_json::json;

use crate::{
    app::App,
    print::{self, in_category, json_line, plain},
    store::{Config, State},
    target::Target,
    twitch::{Client, LiveStream, NeedLogin},
};

/// Twitch sometimes leaves a live stream out of one reply.
const MISSES: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Event {
    Live,
    Category,
    Offline,
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::Live => "live",
            Self::Category => "category",
            Self::Offline => "offline",
        })
    }
}

/// The live streams seen so far, and in how many updates each was missing.
struct Watcher {
    seen: HashMap<String, (LiveStream, u8)>,
}

impl Watcher {
    /// Takes the live streams and returns what has changed.
    fn update(&mut self, live: Vec<LiveStream>) -> Vec<(Event, LiveStream)> {
        let mut events = Vec::new();
        for (_, misses) in self.seen.values_mut() {
            *misses += 1;
        }
        for stream in live {
            let before = self.seen.insert(stream.login.clone(), (stream.clone(), 0));
            match before {
                Some((old, _)) if old.started_at == stream.started_at => {
                    if old.game_id != stream.game_id {
                        events.push((Event::Category, stream));
                    }
                }
                _ => events.push((Event::Live, stream)),
            }
        }
        self.seen.retain(|_, (stream, misses)| {
            let gone = *misses >= MISSES;
            if gone {
                events.push((Event::Offline, stream.clone()));
            }
            !gone
        });
        events
    }
}

/// Watches these channels, or those of the list if there are none. With a
/// category, only tells when a channel starts to stream it.
pub fn run(
    names: &[String],
    category: Option<&str>,
    limit: Option<usize>,
    as_json: bool,
) -> Result<()> {
    let names = names
        .iter()
        .map(|name| Target::twitch_login(name))
        .collect::<Result<Vec<String>>>()?;
    let wait = Duration::from_secs(Config::load()?.refresh_secs);
    let mut left = limit.unwrap_or(usize::MAX);
    let mut watcher = Watcher {
        seen: HashMap::new(),
    };
    // Who is live already is only news for channels that were asked for.
    let first = watcher.update(load(&names)?);
    let mut events = if names.is_empty() { Vec::new() } else { first };
    let mut problem = String::new();
    loop {
        for (event, stream) in events {
            let starts = event != Event::Offline && in_category(&stream, category);
            if left == 0 || (category.is_some() && !starts) {
                continue;
            }
            print::out(&line(event, &stream, as_json, &Zoned::now()))?;
            left -= 1;
        }
        if left == 0 {
            return Ok(());
        }
        thread::sleep(wait);
        events = match load(&names) {
            Ok(live) => {
                problem.clear();
                watcher.update(live)
            }
            Err(e) if e.is::<NeedLogin>() => return Err(e),
            // Such as no network for a while. Says so once.
            Err(e) => {
                let text = format!("{e:#}");
                if text != problem {
                    eprintln!("stream: {text}; still trying");
                    problem = text;
                }
                Vec::new()
            }
        };
    }
}

/// The client is opened each time, so a login from another terminal is picked up.
fn load(names: &[String]) -> Result<Vec<LiveStream>> {
    let mut client = Client::open()?;
    if names.is_empty() {
        // Loaded each time too, for new favourites and bells.
        client.live(&App::new(Config::default(), State::load()?).extra_channels())
    } else {
        client.live_of(names)
    }
}

fn line(event: Event, stream: &LiveStream, as_json: bool, now: &Zoned) -> String {
    if as_json {
        let value = json!({
            "at": now.timestamp().round(jiff::Unit::Second).unwrap_or(now.timestamp()),
            "event": event.to_string(),
            "channel": stream.login,
            "category": stream.game,
            "title": stream.title,
        });
        return json_line(&value) + "\n";
    }
    let at = now.strftime("%H:%M");
    let text = format!(
        "{at}  {event:<8}  {}  {}",
        stream.login,
        plain(&stream.game)
    );
    text.trim_end().to_owned() + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::stream;

    #[test]
    fn tells_changes_once() {
        let bravo = stream("Bravo", "Chess", 900, 2);
        let mut watcher = Watcher {
            seen: HashMap::new(),
        };
        let mut update = |live: &[&LiveStream]| -> Vec<(Event, String)> {
            let events = watcher.update(live.iter().copied().cloned().collect());
            events.into_iter().map(|(e, s)| (e, s.game)).collect()
        };
        assert_eq!(update(&[&bravo]), [(Event::Live, "Chess".into())]);
        assert_eq!(update(&[&bravo]), []);
        let mut other = bravo.clone();
        (other.game_id, other.game) = ("2".into(), "Go".into());
        assert_eq!(update(&[&other]), [(Event::Category, "Go".into())]);

        // Missing once is nothing yet.
        assert_eq!(update(&[]), []);
        assert_eq!(update(&[&other]), []);
        assert_eq!(update(&[]), []);
        assert_eq!(update(&[]), [(Event::Offline, "Go".into())]);
        assert_eq!(update(&[]), []);

        // A new stream of the same channel.
        assert_eq!(update(&[&other]), [(Event::Live, "Go".into())]);
        let again = stream("Bravo", "Go", 1, 0);
        assert_eq!(update(&[&again]), [(Event::Live, "Go".into())]);
    }

    #[test]
    fn lines() {
        let now: Zoned = "2026-12-14T21:05:09.5+02:00[+02:00]".parse().unwrap();
        let bravo = stream("Bravo", "Chess", 900, 2);
        assert_eq!(
            line(Event::Live, &bravo, false, &now),
            "21:05  live      bravo  Chess\n"
        );
        let json = line(Event::Offline, &bravo, true, &now);
        let read: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(read["event"], "offline");
        assert_eq!(read["title"], "Bravo plays Chess");
        assert_eq!(read["at"].as_str().unwrap().len(), 20);
        assert_eq!(json.lines().count(), 1);
    }
}
