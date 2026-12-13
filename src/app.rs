//! State of the channel list and what each key does. No terminal or network
//! code, so it can be tested directly.

use std::{collections::HashSet, process::Child, time::Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::{
    launch::{Launch, Status},
    target::Target,
    twitch::{Follow, LiveStream},
};

/// What the main loop has to do after a key press.
#[derive(Debug, PartialEq)]
pub enum Action {
    Open(Target),
    Chat(Target),
    ToggleFavourite(String),
    Refresh,
    Quit,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Channel {
        login: String,
        name: String,
        favourite: bool,
        /// Index into `App::live`.
        live: Option<usize>,
    },
    /// The typed text itself, for something that is not in the list.
    Typed(Target),
}

impl Row {
    /// Identifies the row across list updates; also the label of its launch.
    pub fn key(&self) -> &str {
        match self {
            Row::Channel { login, .. } => login,
            Row::Typed(target) => &target.label,
        }
    }
}

#[derive(Default)]
pub struct App {
    pub follows: Vec<Follow>,
    pub live: Vec<LiveStream>,
    pub favourites: Vec<String>,
    pub filter: String,
    pub filtering: bool,
    pub hide_offline: bool,
    pub loading: bool,
    pub need_login: bool,
    pub updated: Option<Instant>,
    /// Shown in place of the stream title until the next key press.
    pub message: Option<String>,
    pub launches: Vec<(Launch, Status)>,
    /// Chat programs that were started, by target label.
    pub chats: Vec<(String, Child)>,
    index: usize,
    /// Row the user moved to, so updates do not move the selection.
    selected: Option<String>,
}

impl App {
    /// Live favourites, other live channels by viewers, then offline ones.
    pub fn rows(&self) -> Vec<Row> {
        let follows = self.follows.iter().map(|f| (&f.login, &f.name));
        let live = self.live.iter().map(|s| (&s.login, &s.name));
        let favourites = self.favourites.iter().map(|f| (f, f));
        let mut seen = HashSet::new();

        let filter = self.filter.trim().to_lowercase();
        let mut rows: Vec<Row> = follows
            .chain(live)
            .chain(favourites)
            .filter(|(login, _)| seen.insert(*login))
            .filter_map(|(login, name)| {
                let live = self.live.iter().position(|s| s.login == *login);
                let game = live.map_or(String::new(), |i| self.live[i].game.to_lowercase());
                let found = [login, &name.to_lowercase(), &game]
                    .iter()
                    .any(|s| s.contains(&filter));
                let hidden = live.is_none() && self.hide_offline && filter.is_empty();
                (found && !hidden).then(|| Row::Channel {
                    login: login.clone(),
                    name: name.clone(),
                    favourite: self.favourites.contains(login),
                    live,
                })
            })
            .collect();
        rows.sort_by_cached_key(|row| match row {
            Row::Channel {
                login,
                favourite,
                live,
                ..
            } => {
                let viewers = live.map_or(0, |i| self.live[i].viewers);
                (
                    live.is_none(),
                    !favourite,
                    u64::MAX - viewers,
                    login.clone(),
                )
            }
            Row::Typed(_) => (true, true, u64::MAX, String::new()),
        });

        if !filter.is_empty()
            && let Ok(target) = Target::parse(&self.filter)
            && !rows.iter().any(|r| r.key() == target.label)
        {
            rows.push(Row::Typed(target));
        }
        rows
    }

    pub fn selected_index(&self, rows: &[Row]) -> Option<usize> {
        let last = rows.len().checked_sub(1)?;
        let kept = self
            .selected
            .as_ref()
            .and_then(|key| rows.iter().position(|r| r.key() == key));
        Some(kept.unwrap_or(self.index.min(last)))
    }

    pub fn launch_status(&self, key: &str) -> Option<&Status> {
        self.launches
            .iter()
            .find(|(launch, _)| launch.target.label == key)
            .map(|(_, status)| status)
    }

    /// Updates the state of opened streams and drops the closed ones. Returns
    /// the streams that have just started playing.
    pub fn poll_launches(&mut self) -> Vec<Target> {
        let mut started = Vec::new();
        for (launch, status) in &mut self.launches {
            let new = launch.status();
            if new == Status::Playing && *status != Status::Playing {
                started.push(launch.target.clone());
            }
            if let Status::Failed(reason) = &new {
                self.message = Some(format!("{}: {reason}", launch.target.label));
            }
            *status = new;
        }
        self.launches
            .retain(|(_, s)| matches!(s, Status::Opening(_) | Status::Playing));
        started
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
        let rows = self.rows();
        match key.code {
            KeyCode::Char('c') if ctrl => return Some(Action::Quit),
            KeyCode::Char('f') if ctrl => return self.favourite(&rows),
            KeyCode::Char(_) if ctrl => {}
            KeyCode::Up => self.step(&rows, -1),
            KeyCode::Down => self.step(&rows, 1),
            KeyCode::PageUp => self.step(&rows, -10),
            KeyCode::PageDown => self.step(&rows, 10),
            KeyCode::Home => self.step(&rows, isize::MIN),
            KeyCode::End => self.step(&rows, isize::MAX),
            KeyCode::Enter => return self.open(&rows),
            KeyCode::Tab => return self.chat(&rows),
            KeyCode::Esc => self.clear_filter(),
            KeyCode::Backspace if self.filtering => {
                if self.filter.pop().is_none() {
                    self.filtering = false;
                }
                self.select_first();
            }
            KeyCode::Char(c) if self.filtering => {
                self.filter.push(c);
                self.select_first();
            }
            KeyCode::Char('q') => return Some(Action::Quit),
            KeyCode::Char('/') => self.filtering = true,
            KeyCode::Char('j') => self.step(&rows, 1),
            KeyCode::Char('k') => self.step(&rows, -1),
            KeyCode::Char('g') => self.step(&rows, isize::MIN),
            KeyCode::Char('G') => self.step(&rows, isize::MAX),
            KeyCode::Char('c') => return self.chat(&rows),
            KeyCode::Char('f') => return self.favourite(&rows),
            KeyCode::Char('o') => self.hide_offline = !self.hide_offline,
            KeyCode::Char('r') => return Some(Action::Refresh),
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

    fn clear_filter(&mut self) {
        if self.filtering || !self.filter.is_empty() {
            self.filter.clear();
            self.filtering = false;
            self.select_first();
        }
    }

    fn selected_target(&self, rows: &[Row]) -> Option<Target> {
        match &rows[self.selected_index(rows)?] {
            Row::Channel { login, .. } => Target::twitch(login).ok(),
            Row::Typed(target) => Some(target.clone()),
        }
    }

    fn chat(&self, rows: &[Row]) -> Option<Action> {
        self.selected_target(rows).map(Action::Chat)
    }

    fn open(&mut self, rows: &[Row]) -> Option<Action> {
        let target = self.selected_target(rows)?;
        self.clear_filter();
        self.selected = Some(target.label.clone());
        if self.launch_status(&target.label).is_some() {
            self.message = Some(format!("{} is already open", target.label));
            return None;
        }
        Some(Action::Open(target))
    }

    fn favourite(&mut self, rows: &[Row]) -> Option<Action> {
        let login = match &rows[self.selected_index(rows)?] {
            Row::Channel { login, .. } => login.clone(),
            Row::Typed(t) if Target::twitch(&t.label).is_ok() => t.label.clone(),
            Row::Typed(_) => {
                self.message = Some("only Twitch channels can be favourites".into());
                return None;
            }
        };
        // Keep the cursor on the channel when it moves in the list.
        self.selected = Some(login.clone());
        Some(Action::ToggleFavourite(login))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn sample() -> App {
        let stream = |login: &str, name: &str, game: &str, viewers, hours: i64| LiveStream {
            login: login.into(),
            name: name.into(),
            game: game.into(),
            title: format!("{name} plays {game}"),
            viewers,
            started_at: jiff::Timestamp::now() - jiff::SignedDuration::from_mins(hours * 60 + 5),
        };
        let follow = |name: &str| Follow {
            login: name.to_lowercase(),
            name: name.into(),
        };
        App {
            follows: ["Alpha", "Bravo", "Charlie", "Delta"].map(follow).into(),
            live: vec![
                stream("bravo", "Bravo", "Chess", 900, 2),
                stream("charlie", "Charlie", "Just Chatting", 41_700, 11),
                stream("delta", "Delta", "Counter-Strike", 1_250, 0),
            ],
            favourites: vec!["bravo".into()],
            ..App::default()
        }
    }

    fn keys(app: &App) -> Vec<String> {
        app.rows().iter().map(|r| r.key().to_owned()).collect()
    }

    fn press(app: &mut App, code: KeyCode) -> Option<Action> {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn type_text(app: &mut App, text: &str) {
        for c in text.chars() {
            assert_eq!(press(app, KeyCode::Char(c)), None);
        }
    }

    #[test]
    fn order_and_offline_toggle() {
        let mut app = sample();
        assert_eq!(keys(&app), ["bravo", "charlie", "delta", "alpha"]);
        press(&mut app, KeyCode::Char('o'));
        assert_eq!(keys(&app), ["bravo", "charlie", "delta"]);
    }

    #[test]
    fn selection_survives_updates() {
        let mut app = sample();
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        app.live.retain(|s| s.login != "charlie");
        let rows = app.rows();
        assert_eq!(rows[app.selected_index(&rows).unwrap()].key(), "delta");
        // Even when the selected channel and most others disappear.
        app.follows.clear();
        app.live.clear();
        assert_eq!(app.selected_index(&app.rows()), Some(0));
    }

    #[test]
    fn filter_and_open() {
        let mut app = sample();
        type_text(&mut app, "/COUNTER");
        assert_eq!(app.rows()[0].key(), "delta");
        let action = press(&mut app, KeyCode::Enter);
        let delta = Target::twitch("delta").unwrap();
        assert_eq!(action, Some(Action::Open(delta)));
        assert!(app.filter.is_empty() && !app.filtering);
    }

    #[test]
    fn typed_channel_or_link() {
        let mut app = sample();
        type_text(&mut app, "/quin69");
        assert_eq!(keys(&app), ["quin69"]);
        let action = app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
        assert_eq!(action, Some(Action::ToggleFavourite("quin69".into())));

        press(&mut app, KeyCode::Esc);
        type_text(&mut app, "/https://youtu.be/W7pvTphFYrA");
        match press(&mut app, KeyCode::Enter) {
            Some(Action::Open(t)) => assert!(t.url.ends_with("watch?v=W7pvTphFYrA")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn chat_for_the_selected_row() {
        let mut app = sample();
        let chat = |name| Some(Action::Chat(Target::parse(name).unwrap()));
        press(&mut app, KeyCode::End); // offline channels have a chat too
        assert_eq!(press(&mut app, KeyCode::Char('c')), chat("alpha"));
        // While typing, "c" is text and Tab opens the chat.
        type_text(&mut app, "/clintstevens");
        assert_eq!(press(&mut app, KeyCode::Tab), chat("clintstevens"));
        assert_eq!(app.filter, "clintstevens");
    }

    #[test]
    fn altgr_types_characters() {
        let mut app = sample();
        press(&mut app, KeyCode::Char('/'));
        let altgr = KeyModifiers::CONTROL | KeyModifiers::ALT;
        app.on_key(KeyEvent::new(KeyCode::Char('@'), altgr));
        assert_eq!(app.filter, "@");
    }

    #[test]
    fn empty_list_is_safe() {
        let mut app = App::default();
        for code in [
            KeyCode::Enter,
            KeyCode::Down,
            KeyCode::End,
            KeyCode::Char('f'),
            KeyCode::Esc,
        ] {
            assert_eq!(press(&mut app, code), None);
        }
        assert_eq!(press(&mut app, KeyCode::Char('q')), Some(Action::Quit));
    }
}
