//! `stream live`, `top` and `search`, and how all commands print: short lines
//! for reading, or JSON for scripts.

use std::{
    fmt::{self, Write as _},
    io::{self, ErrorKind, Write as _},
};

use anyhow::{Result, bail};
use clap::{Args, ValueEnum};
use jiff::Timestamp;
use serde_json::{Map, Value, json};

use crate::{
    app::App,
    store::{Config, State},
    twitch::{Client, Follow, Game, LiveStream},
    ui::{count, uptime},
};

/// What to print of a list.
#[derive(Debug, Default, Args)]
pub struct Show {
    /// At most this many
    #[arg(short = 'n', long)]
    limit: Option<usize>,
    /// Only these, separated by commas
    #[arg(short, long, value_delimiter = ',')]
    fields: Vec<Field>,
    /// As JSON, with everything unless --fields is given
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, ValueEnum)]
#[value(rename_all = "snake_case")]
enum Field {
    Channel,
    Name,
    Category,
    Viewers,
    Uptime,
    Title,
    StartedAt,
    Url,
}

const SHORT: &[Field] = &[
    Field::Channel,
    Field::Category,
    Field::Viewers,
    Field::Uptime,
];

impl Field {
    fn text(self, row: &Row, now: Timestamp) -> String {
        let live = row.live.as_ref();
        let of = |text: fn(&LiveStream) -> String| live.map(text).unwrap_or_default();
        match self {
            Self::Channel => row.login.clone(),
            Self::Name => row.name.clone(),
            Self::Category => of(|s| s.game.clone()),
            Self::Viewers => live.map_or("offline".into(), |s| count(s.viewers)),
            Self::Uptime => live.map_or(String::new(), |s| {
                uptime((now.as_second() - s.started_at.as_second()).max(0))
            }),
            Self::Title => of(|s| s.title.clone()),
            Self::StartedAt => of(|s| s.started_at.to_string()),
            Self::Url => url(&row.login),
        }
    }

    fn json(self, row: &Row, now: Timestamp) -> Value {
        let live = row.live.as_ref();
        match self {
            Self::Viewers => json!(live.map(|s| s.viewers)),
            Self::Channel | Self::Name | Self::Url => json!(self.text(row, now)),
            // `null` for an offline channel.
            _ => json!(live.map(|_| self.text(row, now))),
        }
    }

    fn name(self) -> String {
        let name = self.to_possible_value().map(|v| v.get_name().to_owned());
        name.unwrap_or_default()
    }
}

/// A channel, live or not.
struct Row {
    login: String,
    name: String,
    live: Option<LiveStream>,
}

impl From<LiveStream> for Row {
    fn from(live: LiveStream) -> Self {
        Self {
            login: live.login.clone(),
            name: live.name.clone(),
            live: Some(live),
        }
    }
}

impl From<Follow> for Row {
    fn from(channel: Follow) -> Self {
        Self {
            login: channel.login,
            name: channel.name,
            live: None,
        }
    }
}

fn url(login: &str) -> String {
    format!("https://www.twitch.tv/{login}")
}

/// `stream live`: the same channels as in the list.
pub fn live(category: Option<&str>, show: &Show) -> Result<()> {
    let channels = App::new(Config::default(), State::load()?).extra_channels();
    let mut live = Client::open()?.live(&channels)?;
    live.retain(|s| in_category(s, category));
    live.sort_by_key(|s| u64::MAX - s.viewers);
    if live.is_empty() {
        eprintln!("none of your channels are live{}", in_text(category));
    }
    print(live.into_iter().map(Row::from).collect(), show)
}

/// `stream top`: the most watched streams of Twitch or one category.
pub fn top(category: Option<&str>, show: &Show) -> Result<()> {
    let limit = show.limit.unwrap_or(20);
    let mut client = Client::open()?;
    let game = match category {
        Some(name) => Some(find(name, client.games(name, None)?.0)?),
        None => None,
    };
    let id = game.as_ref().map(|g| g.id.as_str());
    let mut live: Vec<LiveStream> = Vec::new();
    let mut after = None;
    while live.len() < limit {
        let (page, next) = client.streams(id, after.as_deref())?;
        live.extend(page);
        after = next;
        if after.is_none() {
            break;
        }
    }
    live.truncate(limit);
    if live.is_empty() {
        eprintln!("nobody is live{}", in_text(category));
    }
    print(live.into_iter().map(Row::from).collect(), show)
}

/// `stream search`: an exact match first, then live channels by viewers.
pub fn search(text: &str, show: &Show) -> Result<()> {
    let (mut live, offline) = Client::open()?.search(text)?;
    live.sort_by_key(|s| u64::MAX - s.viewers);
    let live = live.into_iter().map(Row::from);
    let mut rows: Vec<Row> = live.chain(offline.into_iter().map(Row::from)).collect();
    rows.sort_by_key(|r| !r.login.eq_ignore_ascii_case(text)); // keeps the order otherwise
    rows.truncate(show.limit.unwrap_or(10));
    if rows.is_empty() {
        eprintln!("no channel found for '{text}'");
    }
    print(rows, show)
}

/// Whether the stream is in the category, of which a part of the name is enough.
pub fn in_category(stream: &LiveStream, category: Option<&str>) -> bool {
    category.is_none_or(|c| stream.game.to_lowercase().contains(&c.to_lowercase()))
}

fn in_text(category: Option<&str>) -> String {
    category.map(|c| format!(" in '{c}'")).unwrap_or_default()
}

/// The category with exactly this name.
fn find(name: &str, found: Vec<Game>) -> Result<Game> {
    let lower = name.to_lowercase();
    let exact = found.iter().position(|g| g.name.to_lowercase() == lower);
    if let Some(i) = exact {
        return Ok(found[i].clone());
    }
    let names: Vec<&str> = found.iter().take(5).map(|g| g.name.as_str()).collect();
    if names.is_empty() {
        bail!("there is no category '{name}'");
    }
    bail!(
        "there is no category '{name}'; did you mean: {}?",
        names.join(", ")
    );
}

fn print(mut rows: Vec<Row>, show: &Show) -> Result<()> {
    rows.truncate(show.limit.unwrap_or(usize::MAX));
    out(&text(&rows, show, Timestamp::now()))
}

fn text(rows: &[Row], show: &Show, now: Timestamp) -> String {
    if show.json {
        let all = Field::value_variants().iter().copied();
        let fields: Vec<Field> = match show.fields.as_slice() {
            // The start time says the same as the uptime.
            [] => all.filter(|f| *f != Field::Uptime).collect(),
            fields => fields.to_vec(),
        };
        return json_lines(rows.iter().map(|row| {
            let values = fields.iter().map(|f| (f.name(), f.json(row, now)));
            Value::Object(values.collect::<Map<_, _>>())
        }));
    }
    let fields = match show.fields.as_slice() {
        [] => SHORT,
        fields => fields,
    };
    let right: Vec<usize> = (0..fields.len())
        .filter(|i| matches!(fields[*i], Field::Viewers | Field::Uptime))
        .collect();
    let rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| fields.iter().map(|f| f.text(row, now)).collect())
        .collect();
    columns(&rows, &right)
}

/// Lines the columns up; those in `right` are aligned to the right.
pub fn columns(rows: &[Vec<String>], right: &[usize]) -> String {
    let count = rows.first().map_or(0, Vec::len);
    let rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| row.iter().map(|cell| plain(cell)).collect())
        .collect();
    let widths: Vec<usize> = (0..count)
        .map(|i| rows.iter().map(|r| r[i].chars().count()).max().unwrap_or(0))
        .collect();
    let mut text = String::new();
    for row in &rows {
        let mut line = String::new();
        for (i, (cell, width)) in row.iter().zip(&widths).enumerate() {
            if i > 0 {
                line.push_str("  ");
            }
            let _ = if right.contains(&i) {
                write!(line, "{cell:>width$}")
            } else {
                write!(line, "{cell:<width$}")
            };
        }
        text.push_str(line.trim_end());
        text.push('\n');
    }
    text
}

/// Strangers write titles and chat: without control characters they can
/// neither start a new line nor send commands to the terminal.
pub fn plain(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// A JSON list with one item per line.
pub fn json_lines(items: impl Iterator<Item = Value>) -> String {
    let items: Vec<String> = items.map(|item| json_line(&item)).collect();
    if items.is_empty() {
        return "[]\n".into();
    }
    format!("[\n{}\n]\n", items.join(",\n"))
}

/// Windows PowerShell does not read piped text as UTF-8, so only ASCII.
pub fn json_line(value: &Value) -> String {
    let mut text = String::new();
    for c in value.to_string().chars() {
        if c.is_ascii() {
            text.push(c);
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                let _ = write!(text, "\\u{unit:04x}");
            }
        }
    }
    text
}

/// Whatever reads the output has seen enough, such as `head`. Not a failure.
#[derive(Debug)]
pub struct ReaderGone;

impl fmt::Display for ReaderGone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("nothing reads the output any more")
    }
}

impl std::error::Error for ReaderGone {}

pub fn out(text: &str) -> Result<()> {
    let mut stdout = io::stdout().lock();
    match stdout
        .write_all(text.as_bytes())
        .and_then(|()| stdout.flush())
    {
        Err(e) if e.kind() == ErrorKind::BrokenPipe => Err(ReaderGone.into()),
        result => Ok(result?),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{game, stream};

    fn rows() -> Vec<Row> {
        let offline = Follow {
            login: "charlie".into(),
            name: "Charlie".into(),
        };
        vec![
            stream("Bravo", "Pokémon 🎮", 41_700, 2).into(),
            stream("Al", "Chess", 9, 0).into(),
            offline.into(),
        ]
    }

    fn show(fields: &[Field], json: bool) -> Show {
        Show {
            fields: fields.to_vec(),
            json,
            ..Show::default()
        }
    }

    #[test]
    fn lines_up() {
        let text = |rows: &[Row], fields: &[Field]| {
            super::text(rows, &show(fields, false), Timestamp::now())
        };
        assert_eq!(
            text(&rows(), &[]),
            "bravo    Pokémon 🎮    41.7k  2h05m\n\
             al       Chess            9     5m\n\
             charlie             offline\n"
        );
        assert_eq!(
            text(&rows()[..2], &[Field::Title, Field::Channel]),
            "Bravo plays Pokémon 🎮  bravo\nAl plays Chess         al\n"
        );
        assert_eq!(text(&[], &[]), "");
    }

    #[test]
    fn json_is_ascii_and_complete() {
        let read = |fields: &[Field]| -> Value {
            let text = super::text(&rows(), &show(fields, true), Timestamp::now());
            assert!(text.is_ascii());
            assert_eq!(text.lines().count(), 5);
            serde_json::from_str(&text).unwrap()
        };
        let all = read(&[]);
        assert_eq!(all[0].as_object().unwrap().len(), 7);
        assert_eq!(all[0]["category"], "Pokémon 🎮");
        assert_eq!(all[0]["viewers"], 41_700);
        assert_eq!(all[0]["url"], "https://www.twitch.tv/bravo");
        assert!(all[0]["started_at"].is_string());
        assert_eq!(all[2]["viewers"], Value::Null);
        assert_eq!(all[2]["title"], Value::Null);
        let few = read(&[Field::Channel, Field::StartedAt]);
        assert_eq!(few[1].as_object().unwrap().len(), 2);
        assert_eq!(json_lines([].into_iter()), "[]\n");
    }

    #[test]
    fn titles_cannot_control_the_terminal() {
        let row = vec!["a\u{1b}[2J\nb\u{9b}c".to_owned()];
        assert_eq!(columns(&[row], &[]), "a [2J b c\n");
    }

    #[test]
    fn finds_categories() {
        let games = || vec![game("Chess Royale"), game("Chess")];
        assert_eq!(find("chess", games()).unwrap().name, "Chess");
        let error = find("ches", games()).unwrap_err().to_string();
        assert!(error.ends_with("did you mean: Chess Royale, Chess?"));
        let s = stream("Bravo", "Path of Exile 2", 1, 0);
        assert!(in_category(&s, Some("path of exile")));
        assert!(!in_category(&s, Some("chess")));
        assert!(in_category(&s, None));
    }
}
