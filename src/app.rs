//! State of the list and what each key does. No terminal or network code, so
//! it can be tested directly.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    process::Child,
    time::{Duration, Instant},
};

use anyhow::Result;
use jiff::Timestamp;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::{
    cover::{self, Cover},
    extras::{self, Check, Extra},
    launch::{Launch, Status},
    notify::News,
    panel::{Panel, PanelKey},
    store::{Config, Playback, State},
    target::{Chat, Target},
    twitch::{Follow, Game, LiveStream, NeedLogin},
};

#[cfg(test)]
pub mod tests;

/// Pause in typing after which a search is sent.
const TYPING_PAUSE: Duration = Duration::from_millis(300);
/// Age after which a page is loaded again when it is shown the next time.
const PAGE_AGE: Duration = Duration::from_secs(120);
/// Age after which an extra is checked again. A check is heavier than asking
/// Twitch, so it is not part of every refresh.
const CHECK_AGE: Duration = Duration::from_secs(120);
/// The same after a failed check, while the extras are shown.
const RETRY_AGE: Duration = Duration::from_secs(30);
/// Covers kept in memory, about 80 kB each.
const MAX_COVERS: usize = 300;

/// What the main loop has to do after a key press.
#[derive(Debug, PartialEq)]
pub enum Action {
    Open(Target),
    Chat(Target),
    /// Open a page in the browser.
    Browse(String),
    Copy(String),
    ToggleFavourite(String),
    ToggleCategory(Game),
    ToggleBell(String),
    AddExtra(Target),
    ToggleExtraFavourite(Extra),
    RemoveExtra(Extra),
    ToggleExtraBell(Extra),
    SavePlayback(Target, Playback),
    Refresh,
    Quit,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum View {
    #[default]
    Following,
    Top,
    Categories,
    Category(Game),
    Search,
    Extras,
}

/// Something to load from Twitch for the views other than Following.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Query {
    Streams(Option<Game>),
    /// The most watched categories if the text is empty.
    Games(String),
    Channels(String),
}

#[derive(Debug, Clone)]
pub struct Page {
    pub live: Vec<LiveStream>,
    pub offline: Vec<Follow>,
    pub games: Vec<Game>,
    /// Where the next page starts, if there is one.
    pub cursor: Option<String>,
    pub at: Instant,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            live: Vec::new(),
            offline: Vec::new(),
            games: Vec::new(),
            cursor: None,
            at: Instant::now(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Row {
    Channel {
        login: String,
        name: String,
        favourite: bool,
        bell: bool,
        live: Option<LiveStream>,
    },
    Category(Game),
    Extra {
        extra: Extra,
        favourite: bool,
        bell: bool,
        check: Option<Check>,
        /// Its category on Twitch or its YouTube video, for the cover.
        picture: Option<Game>,
    },
    /// The typed text itself, for something that is not in the list.
    Typed(Target),
}

impl Row {
    /// Identifies the row across list updates; also the label of its launch.
    pub fn key(&self) -> &str {
        match self {
            Row::Channel { login, .. } => login,
            Row::Category(game) => &game.id,
            Row::Extra { extra, .. } => &extra.target.label,
            Row::Typed(target) => &target.label,
        }
    }

    /// Id and name of the category whose cover is shown. The id is empty while
    /// it is not known.
    pub fn category(&self) -> Option<(&str, &str)> {
        let (id, name) = match self {
            Row::Channel { live, .. } => {
                let stream = live.as_ref()?;
                (&stream.game_id, &stream.game)
            }
            Row::Category(game) => (&game.id, &game.name),
            Row::Extra { picture, .. } => {
                let picture = picture.as_ref()?;
                (&picture.id, &picture.name)
            }
            Row::Typed(_) => return None,
        };
        (!id.is_empty() || !name.is_empty()).then_some((id, name))
    }

    fn target(&self) -> Option<Target> {
        match self {
            Row::Channel { login, .. } => Target::twitch(login).ok(),
            Row::Category(_) => None,
            Row::Extra { extra, check, .. } => Some(extra.live_target(check.as_ref())),
            Row::Typed(target) => Some(target.clone()),
        }
    }
}

#[derive(Default)]
pub struct App {
    pub config: Config,
    pub saved: State,

    pub view: View,
    pub follows: Vec<Follow>,
    pub live: Vec<LiveStream>,
    /// When `live` was last updated.
    pub updated: Option<Instant>,
    pub loading: bool,
    pub need_login: bool,
    pub pages: HashMap<Query, Page>,
    pub pending: Option<Query>,
    /// By category id; `None` if it has no cover.
    covers: HashMap<String, Option<Cover>>,
    pub pending_covers: HashSet<String>,

    pub extras: Vec<Extra>,
    /// By link, with the time; without one it is due again.
    checks: HashMap<String, (Check, Option<Instant>)>,
    pub pending_checks: HashSet<String>,

    pub filter: String,
    pub filtering: bool,
    typed_at: Option<Instant>,
    hide_offline: bool,
    index: usize,
    /// Row the user moved to, so updates do not move the selection.
    selected: Option<String>,
    /// Text and selection of Categories while a category is open.
    parent: Option<(String, Option<String>)>,

    pub launches: Vec<(Launch, Status)>,
    /// Logs of all streams opened so far, by target label.
    logs: Vec<(String, PathBuf)>,
    /// Chat programs that were started, by target label.
    pub chats: Vec<(String, Child)>,

    /// Opened when something is copied.
    pub clipboard: Option<arboard::Clipboard>,

    /// Shown in place of the stream title until the next key press.
    pub message: Option<String>,
    pub show_log: bool,
    pub show_help: bool,
    pub panel: Option<Panel>,
    /// The extra to remove once the user has said yes.
    pub removing: Option<Extra>,

    /// Streams seen so far, so each one is announced once.
    seen: HashSet<(String, Timestamp)>,
    /// The same for the extras, by link and stream ID.
    seen_extras: HashSet<(String, String)>,
    /// Channels outside the follows that the last update included.
    polled: Vec<String>,
}

impl App {
    pub fn new(config: Config, saved: State) -> Self {
        Self {
            config,
            saved,
            ..Self::default()
        }
    }

    pub fn rows(&self) -> Vec<Row> {
        let filter = self.filter.trim().to_lowercase();
        let page = self.query().and_then(|q| self.pages.get(&q));
        let mut rows = match &self.view {
            View::Following => self.following(&filter),
            View::Top | View::Category(_) => page
                .into_iter()
                .flat_map(|p| &p.live)
                .filter(|s| matches(s, &filter))
                .map(|s| self.channel(&s.login, &s.name, Some(s)))
                .collect(),
            View::Categories => {
                let own = &self.saved.categories;
                let found = page.into_iter().flat_map(|p| &p.games);
                let mut games: Vec<&Game> = own
                    .iter()
                    .filter(|g| g.name.to_lowercase().contains(&filter))
                    .chain(found.filter(|g| !self.is_favourite(g)))
                    .collect();
                // Twitch puts the exact match anywhere. Keeps the order otherwise.
                games.sort_by_cached_key(|g| {
                    let name = g.name.to_lowercase();
                    let exact = name == filter;
                    (!exact, !self.is_favourite(g), !name.starts_with(&filter))
                });
                games.into_iter().cloned().map(Row::Category).collect()
            }
            View::Search => self.found(page, &filter),
            View::Extras => self.extra_rows(&filter),
        };
        if matches!(self.view, View::Following | View::Search | View::Extras)
            && !filter.is_empty()
            && let Ok(target) = Target::parse(&self.filter)
            && !rows.iter().any(|r| r.key() == target.label)
            // There a name is only meant to find something in the list.
            && (self.view != View::Extras || target.site() != "twitch")
        {
            rows.push(Row::Typed(target));
        }
        rows
    }

    /// Live favourites, other live channels by viewers, then offline ones.
    fn following(&self, filter: &str) -> Vec<Row> {
        let follows = self.follows.iter().map(|f| (&f.login, &f.name));
        let live = self.live.iter().map(|s| (&s.login, &s.name));
        let extra = self.saved.favourites.iter().chain(&self.saved.bells);
        let mut seen = HashSet::new();
        let mut rows: Vec<Row> = follows
            .chain(live)
            .chain(extra.map(|login| (login, login)))
            .filter(|(login, _)| seen.insert(*login))
            .filter_map(|(login, name)| {
                let live = self.live.iter().find(|s| s.login == *login);
                let found = login.contains(filter)
                    || name.to_lowercase().contains(filter)
                    || live.is_some_and(|s| matches(s, filter));
                let hidden = live.is_none() && self.hide_offline && filter.is_empty();
                (found && !hidden).then(|| self.channel(login, name, live))
            })
            .collect();
        rows.sort_by_cached_key(|row| match row {
            Row::Channel {
                login,
                favourite,
                live,
                ..
            } => {
                let viewers = live.as_ref().map_or(0, |s| s.viewers);
                let order = (live.is_none(), !favourite, u64::MAX - viewers);
                (order, login.clone())
            }
            _ => ((true, true, u64::MAX), String::new()),
        });
        rows
    }

    /// Search results: an exact match first, then live ones by viewers.
    fn found(&self, page: Option<&Page>, filter: &str) -> Vec<Row> {
        let Some(page) = page else { return Vec::new() };
        let mut live: Vec<&LiveStream> = page.live.iter().collect();
        live.sort_by_key(|s| u64::MAX - s.viewers);
        let live = live
            .iter()
            .map(|s| self.channel(&s.login, &s.name, Some(s)));
        let offline = page
            .offline
            .iter()
            .map(|f| self.channel(&f.login, &f.name, None));
        let mut rows: Vec<Row> = live.chain(offline).collect();
        rows.sort_by_key(|row| row.key() != filter); // keeps the order otherwise
        rows
    }

    /// Live ones first, then favourites, or else in the order of the file.
    fn extra_rows(&self, filter: &str) -> Vec<Row> {
        let mut rows: Vec<((bool, bool), Row)> = Vec::new();
        for extra in &self.extras {
            let url = &extra.target.url;
            let check = self.checks.get(url).map(|(check, _)| check.clone());
            let title = match &check {
                Some(Check::Live(info)) => info.title.as_deref(),
                _ => None,
            };
            let texts = [&extra.name, &extra.target.label, title.unwrap_or_default()];
            let found = texts.iter().any(|t| t.to_lowercase().contains(filter));
            let offline = check == Some(Check::Offline);
            let hidden = offline && self.hide_offline && filter.is_empty();
            if found && !hidden {
                let live = matches!(check, Some(Check::Live(_)));
                let favourite = self.saved.extra_favourites.contains(url);
                let row = Row::Extra {
                    extra: extra.clone(),
                    favourite,
                    bell: self.saved.extra_bells.contains(url),
                    picture: self.picture(extra, check.as_ref()),
                    check,
                };
                rows.push(((!live, !favourite), row));
            }
        }
        rows.sort_by_key(|(order, _)| *order);
        rows.into_iter().map(|(_, row)| row).collect()
    }

    /// What to show next to a live extra: the thumbnail of a YouTube video, or
    /// Twitch's cover of the same category, as Kick's are not open to others.
    fn picture(&self, extra: &Extra, check: Option<&Check>) -> Option<Game> {
        let Some(Check::Live(info)) = check else {
            return None;
        };
        if let Chat::YouTube(video) = extra.live_target(check).chat {
            return Some(Game {
                id: format!("{}{video}", cover::YOUTUBE),
                name: info.category.clone().unwrap_or_default(),
            });
        }
        let name = info.category.clone()?;
        let wanted = extras::twitch_category(&name);
        let page = self.pages.get(&Query::Games(wanted.clone()));
        let mut games = page.into_iter().flat_map(|p| &p.games);
        let found = games.find(|g| g.name.to_lowercase() == wanted);
        let id = found.map(|g| g.id.clone()).unwrap_or_default();
        Some(Game { id, name })
    }

    /// The next category of an extra to look up on Twitch.
    fn needed_category(&self) -> Option<Query> {
        if self.view != View::Extras || self.need_login || !self.config.covers {
            return None;
        }
        let rows = self.rows();
        let mut names = rows.iter().filter_map(|row| match row.category()? {
            ("", name) => Some(Query::Games(extras::twitch_category(name))),
            _ => None,
        });
        names.find(|query| !self.pages.contains_key(query))
    }

    /// The extras to check now: all while they are shown, or else only those
    /// with a bell.
    pub fn needed_checks(&self) -> Vec<Extra> {
        let free = extras::PARALLEL.saturating_sub(self.pending_checks.len());
        let due = |extra: &&Extra| {
            let url = &extra.target.url;
            let shown = self.view == View::Extras;
            let wanted = shown || self.saved.extra_bells.contains(url);
            let recent = self.checks.get(url).is_some_and(|(check, at)| {
                let failed = matches!(check, Check::Failed(_));
                let age = if shown && failed {
                    RETRY_AGE
                } else {
                    CHECK_AGE
                };
                at.is_some_and(|at| at.elapsed() < age)
            });
            wanted && !recent && !self.pending_checks.contains(url)
        };
        self.extras.iter().filter(due).take(free).cloned().collect()
    }

    /// Takes the result of a check; returns the stream to notify about if it
    /// has a bell and has started since the last one.
    pub fn set_check(&mut self, extra: &Extra, check: Check) -> Option<News> {
        let url = &extra.target.url;
        self.pending_checks.remove(url);
        let mut news = None;
        if let Check::Live(info) = &check {
            let id = info.id.clone().unwrap_or_default();
            let new = self.seen_extras.insert((url.clone(), id));
            let known = self.checks.contains_key(url);
            if new && known && self.saved.extra_bells.contains(url) {
                news = Some(News {
                    target: extra.live_target(Some(&check)),
                    name: extra.name.clone(),
                    title: info.title.clone().unwrap_or_default(),
                    category: info.category.clone().unwrap_or_default(),
                });
            }
        }
        let checked = (check, Some(Instant::now()));
        self.checks.insert(url.clone(), checked);
        news
    }

    pub fn is_favourite(&self, game: &Game) -> bool {
        self.saved.categories.iter().any(|g| g.id == game.id)
    }

    fn channel(&self, login: &str, name: &str, live: Option<&LiveStream>) -> Row {
        Row::Channel {
            login: login.to_owned(),
            name: name.to_owned(),
            favourite: self.saved.favourites.iter().any(|f| f == login),
            bell: self.saved.bells.iter().any(|f| f == login),
            live: live.cloned(),
        }
    }

    pub fn selected_index(&self, rows: &[Row]) -> Option<usize> {
        let last = rows.len().checked_sub(1)?;
        let kept = self
            .selected
            .as_ref()
            .and_then(|key| rows.iter().position(|r| r.key() == key));
        Some(kept.unwrap_or(self.index.min(last)))
    }

    /// What the current view shows; `None` for Following, which is updated
    /// on its own, and for an empty search.
    pub fn query(&self) -> Option<Query> {
        let text = self.filter.trim().to_lowercase();
        match &self.view {
            View::Following | View::Extras => None,
            View::Top => Some(Query::Streams(None)),
            View::Category(game) => Some(Query::Streams(Some(game.clone()))),
            View::Categories => Some(Query::Games(text)),
            View::Search => (!text.is_empty()).then_some(Query::Channels(text)),
        }
    }

    /// What has to be loaded now, with the cursor if it is a further page.
    pub fn needed(&self) -> Option<(Query, Option<String>)> {
        if self.pending.is_some() {
            return None;
        }
        let category = || self.needed_category().map(|query| (query, None));
        self.needed_here().or_else(category).or_else(|| {
            // Loaded ahead, so these views and their covers are there at once.
            let ahead = [Query::Games(String::new()), Query::Streams(None)];
            let next = ahead.into_iter().find(|q| !self.pages.contains_key(q));
            let ready = self.updated.is_some() && !self.need_login;
            next.filter(|_| ready).map(|query| (query, None))
        })
    }

    fn needed_here(&self) -> Option<(Query, Option<String>)> {
        let query = self.query()?;
        match self.pages.get(&query) {
            None => {
                let typing = self.typed_at.is_some_and(|t| t.elapsed() < TYPING_PAUSE);
                (!typing).then_some((query, None))
            }
            Some(page) => {
                let cursor = page.cursor.clone()?;
                let rows = self.rows();
                let near_end = self.selected_index(&rows)? + 10 >= rows.len();
                (near_end && self.filter.is_empty()).then_some((query, Some(cursor)))
            }
        }
    }

    /// Takes a loaded page; `more` if it continues the one already shown.
    pub fn add_page(&mut self, query: Query, more: bool, result: Result<Page>) {
        self.pending = None;
        let page = match result {
            Ok(page) => {
                self.need_login = false;
                page
            }
            Err(e) => {
                if e.is::<NeedLogin>() {
                    self.need_login = true;
                } else {
                    self.message = Some(format!("{e:#}"));
                }
                // An empty page keeps it from being asked for again at once.
                Page::default()
            }
        };
        match self.pages.get_mut(&query) {
            Some(shown) if more => {
                // Streams move between pages while they are being read.
                for stream in page.live {
                    if !shown.live.iter().any(|s| s.login == stream.login) {
                        shown.live.push(stream);
                    }
                }
                for game in page.games {
                    if !shown.games.contains(&game) {
                        shown.games.push(game);
                    }
                }
                shown.cursor = page.cursor;
            }
            _ => {
                if self.pages.len() >= 50 {
                    self.pages.clear();
                }
                self.pages.insert(query, page);
            }
        }
    }

    pub fn cover(&self, row: &Row) -> Option<&Cover> {
        self.covers.get(row.category()?.0)?.as_ref()
    }

    /// The categories whose covers have to be loaded now: the selected one,
    /// then those closest to it, then those of the other views.
    pub fn needed_covers(&self) -> Vec<String> {
        let free = cover::PARALLEL.saturating_sub(self.pending_covers.len());
        if !self.config.covers || free == 0 {
            return Vec::new();
        }
        let rows = self.rows();
        let at = self.selected_index(&rows).unwrap_or(0);
        let mut near: Vec<(usize, &str)> = rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| Some((i.abs_diff(at), row.category()?.0)))
            .collect();
        near.sort_by_key(|(distance, _)| *distance);

        let page = |query| self.pages.get(&query).into_iter();
        let games = page(Query::Games(String::new())).flat_map(|p| &p.games);
        let top = page(Query::Streams(None)).flat_map(|p| &p.live);
        let streams = self.live.iter().chain(top).map(|s| s.game_id.as_str());
        let ahead = games.map(|g| g.id.as_str()).chain(streams);

        // Loading ahead must not push out covers, or it would never end.
        let room = MAX_COVERS.saturating_sub(self.covers.len() + self.pending_covers.len());
        let mut needed: Vec<String> = Vec::new();
        for (distance, id) in near.into_iter().chain(ahead.map(|id| (usize::MAX, id))) {
            if needed.len() >= free {
                break;
            }
            let known = id.is_empty()
                || self.covers.contains_key(id)
                || self.pending_covers.contains(id)
                || needed.iter().any(|n| n == id);
            if !known && (distance == 0 || needed.len() < room) {
                needed.push(id.to_owned());
            }
        }
        needed
    }

    pub fn add_cover(&mut self, id: String, cover: Option<Cover>) {
        self.pending_covers.remove(&id);
        if self.covers.len() >= MAX_COVERS {
            self.covers.clear();
        }
        self.covers.insert(id, cover);
    }

    /// Channels to ask about besides the followed ones.
    pub fn extra_channels(&self) -> Vec<String> {
        let mut extra = self.saved.favourites.clone();
        extra.extend(self.saved.bells.iter().cloned());
        extra.sort();
        extra.dedup();
        extra
    }

    /// Takes the live channels and returns the streams to notify about: those
    /// with a bell that have started since the last update.
    pub fn set_live(&mut self, live: Vec<LiveStream>, polled: Vec<String>) -> Vec<LiveStream> {
        let first = self.updated.is_none();
        let mut started = Vec::new();
        for stream in &live {
            let new = self.seen.insert((stream.login.clone(), stream.started_at));
            // A channel that was not part of the last update may have been
            // live for long.
            let watched = self.follows.iter().any(|f| f.login == stream.login)
                || self.polled.contains(&stream.login);
            if new && !first && watched && self.saved.bells.contains(&stream.login) {
                started.push(stream.clone());
            }
        }
        self.live = live;
        self.polled = polled;
        self.updated = Some(Instant::now());
        self.need_login = false;
        started
    }

    pub fn launch_status(&self, key: &str) -> Option<&Status> {
        self.launches
            .iter()
            .find(|(launch, _)| launch.target.label == key)
            .map(|(_, status)| status)
    }

    pub fn add_launch(&mut self, launch: Launch) {
        let label = launch.target.label.clone();
        self.logs.push((label, launch.log.clone()));
        let status = Status::Opening("starting streamlink".into());
        self.launches.push((launch, status));
    }

    /// The log to show: the selected stream's, or else the latest one.
    pub fn log(&self, selected: Option<&Row>) -> Option<&(String, PathBuf)> {
        let own = selected.and_then(|row| {
            let mut latest_first = self.logs.iter().rev();
            latest_first.find(|(label, _)| label == row.key())
        });
        own.or(self.logs.last())
    }

    /// Updates the state of opened streams and drops the closed ones. Returns
    /// the streams that have just started playing.
    pub fn poll_launches(&mut self) -> Vec<Target> {
        let mut started = Vec::new();
        for (launch, status) in &mut self.launches {
            let new = launch.status();
            let label = &launch.target.label;
            match &new {
                Status::Playing if *status != Status::Playing => {
                    started.push(launch.target.clone());
                }
                Status::Failed(reason) => self.message = Some(format!("{label}: {reason}")),
                Status::Ended => self.message = Some(format!("{label}: the stream ended")),
                _ => {}
            }
            *status = new;
        }
        self.launches
            .retain(|(_, s)| matches!(s, Status::Opening(_) | Status::Playing));
        started
    }

    /// Closes the stream; `false` if it was not open.
    pub fn close(&mut self, key: &str) -> bool {
        let open = |(launch, _): &(Launch, Status)| launch.target.label == key;
        let Some(at) = self.launches.iter().position(open) else {
            return false;
        };
        let (mut launch, _) = self.launches.remove(at);
        self.message = Some(match launch.close() {
            Ok(()) => format!("closed {key}"),
            Err(e) => format!("{e:#}"),
        });
        true
    }

    /// Whether a chat program started for this target is still running.
    pub fn chat_is_open(&mut self, key: &str) -> bool {
        self.chats
            .retain_mut(|(_, child)| matches!(child.try_wait(), Ok(None)));
        self.chats.iter().any(|(label, _)| label == key)
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Option<Action> {
        self.message = None;
        // AltGr arrives as Ctrl+Alt, and types characters such as '@'.
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL)
            && !key.modifiers.contains(KeyModifiers::ALT);
        if ctrl && key.code == KeyCode::Char('c') {
            return Some(Action::Quit);
        }
        if self.show_help {
            self.show_help = false;
            return None;
        }
        if let Some(extra) = self.removing.take() {
            // Any other key means no.
            let yes = matches!(key.code, KeyCode::Char('y' | 'Y'));
            return yes.then_some(Action::RemoveExtra(extra));
        }
        if let Some(panel) = &mut self.panel {
            match panel.on_key(key.code) {
                PanelKey::Stay => return None,
                PanelKey::Cancel => {
                    self.panel = None;
                    return None;
                }
                PanelKey::Save => {
                    let panel = self.panel.take()?;
                    return Some(Action::SavePlayback(panel.target, panel.playback));
                }
            }
        }

        let rows = self.rows();
        match key.code {
            KeyCode::Enter | KeyCode::Char('o') if ctrl => return self.browse(&rows),
            KeyCode::Char(c @ ('b' | 'f' | 'l' | 'x' | 'y')) if ctrl => {
                return self.command(c, &rows);
            }
            KeyCode::Char(_) if ctrl => {}
            KeyCode::Delete => return self.command('d', &rows),
            KeyCode::Up => self.step(&rows, -1),
            KeyCode::Down => self.step(&rows, 1),
            KeyCode::PageUp => self.step(&rows, -10),
            KeyCode::PageDown => self.step(&rows, 10),
            KeyCode::Home => self.step(&rows, isize::MIN),
            KeyCode::End => self.step(&rows, isize::MAX),
            KeyCode::Enter => return self.open(&rows),
            KeyCode::Esc => self.back(),
            KeyCode::Backspace if self.filtering => {
                if self.filter.pop().is_none() {
                    self.filtering = false;
                }
                self.typed();
            }
            KeyCode::Backspace => self.back(),
            KeyCode::Tab if self.filtering => return self.command('c', &rows),
            KeyCode::Char(c) if self.filtering => {
                self.filter.push(c);
                self.typed();
            }
            KeyCode::Tab => self.next_view(1),
            KeyCode::BackTab => self.next_view(4),
            KeyCode::Char(c) => return self.command(c, &rows),
            _ => {}
        }
        None
    }

    /// The single-letter keys.
    fn command(&mut self, c: char, rows: &[Row]) -> Option<Action> {
        let row = self.selected_index(rows).map(|i| &rows[i]);
        let target = row.and_then(Row::target);
        match c {
            'q' => return Some(Action::Quit),
            'r' => {
                if let Some(query) = self.query() {
                    self.pages.remove(&query);
                }
                if self.view == View::Extras {
                    self.checks.values_mut().for_each(|(_, at)| *at = None);
                    // Categories that were not found, perhaps without a login.
                    self.pages.retain(|query, page| {
                        !matches!(query, Query::Games(_)) || !page.games.is_empty()
                    });
                }
                self.covers.retain(|_, cover| cover.is_some());
                return Some(Action::Refresh);
            }
            '1' => self.show(View::Following),
            '2' => self.show(View::Top),
            '3' => self.show(View::Categories),
            '4' => self.show(View::Search),
            '5' => self.show(View::Extras),
            '/' => self.filtering = true,
            'j' => self.step(rows, 1),
            'k' => self.step(rows, -1),
            'g' => self.step(rows, isize::MIN),
            'G' => self.step(rows, isize::MAX),
            'o' => self.hide_offline = !self.hide_offline,
            'l' => self.show_log = !self.show_log,
            'i' => self.config.covers = !self.config.covers,
            '?' => self.show_help = true,
            'c' => return target.map(Action::Chat),
            'y' => return target.map(|t| Action::Copy(t.url)),
            'x' => {
                let target = target?;
                if !self.close(&target.label) {
                    self.message = Some(format!("{} is not open", target.label));
                }
            }
            'Q' => {
                let target = target?;
                let saved = self.saved.channels.get(&target.label);
                let saved = saved.cloned().unwrap_or_default();
                self.panel = Some(Panel::new(target, saved, &self.config));
            }
            'f' if let Some(Row::Category(game)) = row => {
                self.selected = Some(game.id.clone());
                return Some(Action::ToggleCategory(game.clone()));
            }
            'f' | 'b' if let Some(Row::Extra { extra, .. }) = row => {
                self.selected = Some(extra.target.label.clone());
                return Some(match c {
                    'f' => Action::ToggleExtraFavourite(extra.clone()),
                    _ => Action::ToggleExtraBell(extra.clone()),
                });
            }
            'd' if let Some(Row::Extra { extra, .. }) = row => {
                self.removing = Some(extra.clone());
            }
            'f' | 'b' => {
                let target = target?;
                let Chat::Twitch(login) = target.chat else {
                    if c == 'f' {
                        return Some(Action::AddExtra(target));
                    }
                    self.message = Some("add it to the extras with f first".into());
                    return None;
                };
                // Keep the cursor on the channel when it moves in the list.
                self.selected = Some(login.clone());
                return Some(match c {
                    'f' => Action::ToggleFavourite(login),
                    _ => Action::ToggleBell(login),
                });
            }
            _ => {}
        }
        None
    }

    fn step(&mut self, rows: &[Row], by: isize) {
        if let Some(at) = self.selected_index(rows) {
            self.index = at.saturating_add_signed(by).min(rows.len() - 1);
            self.selected = Some(rows[self.index].key().to_owned());
        }
    }

    fn select_first(&mut self) {
        self.index = 0;
        self.selected = None;
    }

    fn typed(&mut self) {
        self.typed_at = Some(Instant::now());
        self.select_first();
    }

    fn clear_filter(&mut self) {
        self.filter.clear();
        self.filtering = false;
        self.typed_at = None;
        self.select_first();
    }

    fn next_view(&mut self, by: usize) {
        const VIEWS: [View; 5] = [
            View::Following,
            View::Top,
            View::Categories,
            View::Search,
            View::Extras,
        ];
        let now = match &self.view {
            View::Category(_) => &View::Categories,
            view => view,
        };
        let at = VIEWS.iter().position(|v| v == now).unwrap_or(0);
        self.show(VIEWS[(at + by) % VIEWS.len()].clone());
    }

    fn show(&mut self, view: View) {
        if self.view != view {
            self.clear_filter();
        }
        self.view = view;
        self.filtering = self.view == View::Search;
        let old = |page: &Page| page.at.elapsed() > PAGE_AGE;
        if let Some(query) = self.query()
            && self.pages.get(&query).is_some_and(old)
        {
            self.pages.remove(&query);
        }
    }

    /// Esc: clears the text, or else leaves the category.
    fn back(&mut self) {
        if self.filtering || !self.filter.is_empty() {
            self.clear_filter();
        } else if let View::Category(_) = self.view {
            self.show(View::Categories);
            if let Some((filter, selected)) = self.parent.take() {
                self.filter = filter;
                self.selected = selected;
            }
        }
    }

    fn open(&mut self, rows: &[Row]) -> Option<Action> {
        // In these views the text is a search: Enter first ends the typing.
        let searching = matches!(self.view, View::Search | View::Categories);
        if searching && self.filtering {
            self.filtering = false;
            return None;
        }
        let row = &rows[self.selected_index(rows)?];
        if let Row::Category(game) = row {
            let parent = (self.filter.clone(), Some(game.id.clone()));
            self.show(View::Category(game.clone()));
            self.parent = Some(parent);
            return None;
        }
        let target = row.target()?;
        if !searching {
            self.clear_filter();
        }
        self.selected = Some(target.label.clone());
        if self.launch_status(&target.label).is_some() {
            self.message = Some(format!("{} is already open", target.label));
            return None;
        }
        Some(Action::Open(target))
    }

    fn browse(&self, rows: &[Row]) -> Option<Action> {
        let row = &rows[self.selected_index(rows)?];
        row.target().map(|t| Action::Browse(t.url))
    }
}

fn matches(stream: &LiveStream, filter: &str) -> bool {
    stream.login.contains(filter)
        || stream.name.to_lowercase().contains(filter)
        || stream.game.to_lowercase().contains(filter)
}
