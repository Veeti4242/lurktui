//! `stream watch`: prints a line when something changes, so a script or an
//! agent can wait instead of asking again and again.
//!
//! Twitch is asked through its API. YouTube, TikTok and Kick are checked with
//! streamlink, which takes a few seconds each, so less often.

use std::{
    collections::HashMap,
    fmt, thread,
    time::{Duration, Instant},
};

use anyhow::{Result, bail};
use jiff::Zoned;
use serde_json::json;

use crate::{
    app::App,
    extras::{self, Check, Extra},
    print::{self, json_line, plain},
    store::{Config, State},
    target::{Chat, Target},
    twitch::{Client, LiveStream, NeedLogin},
};

/// Twitch sometimes leaves a live stream out of one reply.
const MISSES: u8 = 2;

/// How often the other sites are checked, as in the list.
const EXTRA_WAIT: Duration = Duration::from_secs(120);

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

/// A live stream on any site.
#[derive(Debug, Clone, PartialEq)]
struct Live {
    /// What `stream` takes to open it: a Twitch channel, or a short link.
    channel: String,
    site: &'static str,
    /// Differs between two streams of a channel; may be empty.
    stream_id: String,
    category_id: String,
    category: String,
    title: String,
}

impl From<LiveStream> for Live {
    fn from(stream: LiveStream) -> Self {
        Self {
            channel: stream.login,
            site: "twitch",
            stream_id: stream.started_at.to_string(),
            category_id: stream.game_id,
            category: stream.game,
            title: stream.title,
        }
    }
}

impl Live {
    fn of_extra(extra: &Extra, info: &extras::Info) -> Self {
        let category = info.category.clone().unwrap_or_default();
        Self {
            channel: extra.short_link().to_owned(),
            site: extra.target.site(),
            stream_id: info.id.clone().unwrap_or_default(),
            category_id: category.clone(),
            category,
            title: info.title.clone().unwrap_or_default(),
        }
    }

    /// Part of the category's name is enough.
    fn in_category(&self, category: Option<&str>) -> bool {
        category.is_none_or(|c| self.category.to_lowercase().contains(&c.to_lowercase()))
    }
}

/// The live streams seen so far, and in how many updates each was missing.
struct Watcher {
    seen: HashMap<String, (Live, u8)>,
}

impl Watcher {
    /// Takes the live streams and returns what has changed. Those for which
    /// `unknown` is true were not asked this time, so are not missing.
    fn update(&mut self, live: Vec<Live>, unknown: impl Fn(&Live) -> bool) -> Vec<(Event, Live)> {
        let mut events = Vec::new();
        for (stream, misses) in self.seen.values_mut() {
            if !unknown(stream) {
                *misses += 1;
            }
        }
        for stream in live {
            let before = self
                .seen
                .insert(stream.channel.clone(), (stream.clone(), 0));
            match before {
                Some((old, _)) if old.stream_id == stream.stream_id => {
                    if old.category_id != stream.category_id {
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

/// What to watch.
struct Watched {
    /// None for the user's own channels.
    twitch: Option<Vec<String>>,
    extras: Vec<Extra>,
}

impl Watched {
    /// Twitch channels by name or link, the others by link. Without any, the
    /// user's Twitch channels and extras.
    fn new(names: &[String]) -> Result<Self> {
        if names.is_empty() {
            return Ok(Self {
                twitch: None,
                extras: extras::load()?,
            });
        }
        let mut twitch = Vec::new();
        let mut extras = Vec::new();
        for name in names {
            let target = Target::parse(name)?;
            match &target.chat {
                Chat::Twitch(login) => twitch.push(login.clone()),
                _ if target.site() == "twitch" => bail!("{} is not a channel", target.label),
                _ => extras.push(extras::channel(&target, "")?),
            }
        }
        Ok(Self {
            twitch: Some(twitch),
            extras,
        })
    }

    fn has_twitch(&self) -> bool {
        self.twitch.as_ref().is_none_or(|names| !names.is_empty())
    }

    /// Asks Twitch. The client is opened each time, so a login from another
    /// terminal is picked up.
    fn load_twitch(&self) -> Result<Vec<Live>> {
        let mut client = Client::open()?;
        let live = match &self.twitch {
            Some(names) => client.live_of(names)?,
            None => {
                // Loaded each time too, for new favourites and bells. Twitch
                // channels in the extras are asked here as well.
                let mut extra = App::new(Config::default(), State::load()?).extra_channels();
                for e in &self.extras {
                    if let Chat::Twitch(login) = &e.target.chat {
                        extra.push(login.clone());
                    }
                }
                client.live(&extra)?
            }
        };
        Ok(live.into_iter().map(Live::from).collect())
    }

    /// Checks the extras of other sites; also returns those that could not be
    /// checked, with the reason.
    fn check_extras(&self) -> (Vec<Live>, Vec<(String, String)>) {
        let others: Vec<Extra> = self
            .extras
            .iter()
            .filter(|e| !matches!(e.target.chat, Chat::Twitch(_)))
            .cloned()
            .collect();
        let mut live = Vec::new();
        let mut failed = Vec::new();
        for (extra, check) in others.iter().zip(extras::check_all(&others)) {
            match check {
                Check::Live(info) => live.push(Live::of_extra(extra, &info)),
                Check::Offline => {}
                Check::Failed(reason) => failed.push((extra.short_link().to_owned(), reason)),
            }
        }
        (live, failed)
    }

    fn has_others(&self) -> bool {
        let other = |e: &Extra| !matches!(e.target.chat, Chat::Twitch(_));
        self.extras.iter().any(other)
    }
}

/// Watches these channels, or the user's if there are none. With a category,
/// only tells when a channel starts to stream it.
pub fn run(
    names: &[String],
    category: Option<&str>,
    limit: Option<usize>,
    as_json: bool,
) -> Result<()> {
    let watched = Watched::new(names)?;
    let twitch_wait = Duration::from_secs(Config::load()?.refresh_secs);
    let wait = if watched.has_twitch() {
        twitch_wait
    } else {
        EXTRA_WAIT
    };
    let mut left = limit.unwrap_or(usize::MAX);
    let mut watcher = Watcher {
        seen: HashMap::new(),
    };
    let mut problems = Problems::default();
    let mut checked_at: Option<Instant> = None;
    let mut first = true;
    loop {
        let mut live = Vec::new();
        let mut twitch_failed = false;
        if watched.has_twitch() {
            match watched.load_twitch() {
                Ok(found) => {
                    problems.clear("twitch");
                    live.extend(found);
                }
                Err(e) if e.is::<NeedLogin>() => return Err(e),
                // Such as no network for a while.
                Err(e) => {
                    if first {
                        return Err(e);
                    }
                    problems.tell("twitch", &format!("{e:#}"));
                    twitch_failed = true;
                }
            }
        }
        // A second less, as the Twitch call takes some time too.
        let due = checked_at.is_none_or(|t| t.elapsed() + Duration::from_secs(1) >= EXTRA_WAIT);
        let check_now = watched.has_others() && due;
        let mut failed = Vec::new();
        if check_now {
            let (found, not_checked) = watched.check_extras();
            live.extend(found);
            for (channel, reason) in &not_checked {
                problems.tell(channel, reason);
            }
            for extra in &watched.extras {
                if !not_checked.iter().any(|(c, _)| c == extra.short_link()) {
                    problems.clear(extra.short_link());
                }
            }
            failed = not_checked.into_iter().map(|(c, _)| c).collect();
            checked_at = Some(Instant::now());
        }
        let events = watcher.update(live, |stream| {
            if stream.site == "twitch" {
                twitch_failed
            } else {
                !check_now || failed.contains(&stream.channel)
            }
        });
        // Who is live already is only news for channels that were asked for.
        let show = !first || !names.is_empty();
        first = false;
        for (event, stream) in events.into_iter().filter(|_| show) {
            let starts = event != Event::Offline && stream.in_category(category);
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
    }
}

/// Problems that are said once, until they are gone.
#[derive(Default)]
struct Problems(HashMap<String, String>);

impl Problems {
    fn tell(&mut self, about: &str, text: &str) {
        if self.0.get(about).is_none_or(|told| told != text) {
            let name = if about == "twitch" { "" } else { about };
            let sep = if name.is_empty() { "" } else { ": " };
            eprintln!("stream: {name}{sep}{text}; still trying");
            self.0.insert(about.to_owned(), text.to_owned());
        }
    }

    fn clear(&mut self, about: &str) {
        self.0.remove(about);
    }
}

fn line(event: Event, stream: &Live, as_json: bool, now: &Zoned) -> String {
    if as_json {
        let value = json!({
            "at": now.timestamp().round(jiff::Unit::Second).unwrap_or(now.timestamp()),
            "event": event.to_string(),
            "channel": stream.channel,
            "site": stream.site,
            "category": stream.category,
            "title": stream.title,
        });
        return json_line(&value) + "\n";
    }
    let at = now.strftime("%H:%M");
    let text = format!(
        "{at}  {event:<8}  {}  {}",
        stream.channel,
        plain(&stream.category)
    );
    text.trim_end().to_owned() + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::tests::stream, extras::tests::extra};

    #[test]
    fn tells_changes_once() {
        let bravo = Live::from(stream("Bravo", "Chess", 900, 2));
        let mut watcher = Watcher {
            seen: HashMap::new(),
        };
        let mut update = |live: &[&Live]| -> Vec<(Event, String)> {
            let events = watcher.update(live.iter().copied().cloned().collect(), |_| false);
            events.into_iter().map(|(e, s)| (e, s.category)).collect()
        };
        assert_eq!(update(&[&bravo]), [(Event::Live, "Chess".into())]);
        assert_eq!(update(&[&bravo]), []);
        let mut other = bravo.clone();
        (other.category_id, other.category) = ("2".into(), "Go".into());
        assert_eq!(update(&[&other]), [(Event::Category, "Go".into())]);

        // Missing once is nothing yet.
        assert_eq!(update(&[]), []);
        assert_eq!(update(&[&other]), []);
        assert_eq!(update(&[]), []);
        assert_eq!(update(&[]), [(Event::Offline, "Go".into())]);
        assert_eq!(update(&[]), []);

        // A new stream of the same channel.
        assert_eq!(update(&[&other]), [(Event::Live, "Go".into())]);
        let again = Live::from(stream("Bravo", "Go", 1, 0));
        assert_eq!(update(&[&again]), [(Event::Live, "Go".into())]);
    }

    #[test]
    fn not_asked_is_not_missing() {
        let kick = extra("kick.com/train", "");
        let info = extras::Info {
            id: Some("1".into()),
            title: Some("Slots".into()),
            category: Some("Slots & Casino".into()),
        };
        let train = Live::of_extra(&kick, &info);
        assert_eq!(train.channel, "kick.com/train");
        assert!(train.in_category(Some("casino")));
        let mut watcher = Watcher {
            seen: HashMap::new(),
        };
        let found = watcher.update(vec![train.clone()], |_| false);
        assert_eq!(found, [(Event::Live, train.clone())]);
        for _ in 0..5 {
            assert_eq!(watcher.update(Vec::new(), |s| s.site == "kick"), []);
        }
        assert_eq!(watcher.update(Vec::new(), |_| false), []);
        let gone = watcher.update(Vec::new(), |_| false);
        assert_eq!(gone, [(Event::Offline, train)]);
    }

    #[test]
    fn reads_what_to_watch() {
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let watched = Watched::new(&names(&["xqc", "kick.com/Train", "@someone"])).unwrap();
        assert_eq!(watched.twitch, Some(vec!["xqc".to_owned()]));
        let links: Vec<&str> = watched.extras.iter().map(Extra::short_link).collect();
        assert_eq!(links, ["kick.com/train", "tiktok.com/@someone/live"]);
        let only_kick = Watched::new(&names(&["kick.com/train"])).unwrap();
        assert!(!only_kick.has_twitch() && only_kick.has_others());
        assert!(Watched::new(&names(&["twitch.tv/videos/1"])).is_err());
    }

    #[test]
    fn lines() {
        let now: Zoned = "2026-12-14T21:05:09.5+02:00[+02:00]".parse().unwrap();
        let bravo = Live::from(stream("Bravo", "Chess", 900, 2));
        assert_eq!(
            line(Event::Live, &bravo, false, &now),
            "21:05  live      bravo  Chess\n"
        );
        let json = line(Event::Offline, &bravo, true, &now);
        let read: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(read["event"], "offline");
        assert_eq!(read["site"], "twitch");
        assert_eq!(read["title"], "Bravo plays Chess");
        assert_eq!(read["at"].as_str().unwrap().len(), 20);
        assert_eq!(json.lines().count(), 1);
    }
}
