//! Runs the list: reads keys, loads from Twitch and carries out the actions.

use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use ratatui::{
    DefaultTerminal,
    crossterm::event::{self, Event, KeyEventKind},
    widgets::TableState,
};

use crate::{
    app::{Action, App, Page, Query},
    chat, cover,
    extras::{self, Check, Extra},
    launch::Launch,
    notify::{self, News},
    store::{Config, Playback, State},
    target::Target,
    twitch::{self, Follow, LiveStream, NeedLogin},
    ui,
};

enum Request {
    Following { extra: Vec<String>, follows: bool },
    Page { query: Query, after: Option<String> },
}

enum Update {
    Live {
        live: Vec<LiveStream>,
        extra: Vec<String>,
    },
    Follows(Vec<Follow>),
    Failed(anyhow::Error),
    Page {
        query: Query,
        more: bool,
        result: Result<Page>,
    },
}

/// Talks to Twitch on its own thread so the list never freezes.
fn start_worker() -> (mpsc::Sender<Request>, mpsc::Receiver<Update>) {
    let (requests, inbox) = mpsc::channel::<Request>();
    let (outbox, updates) = mpsc::channel();
    thread::spawn(move || {
        // Sending fails only when the list is closed, which also ends this loop.
        for request in inbox {
            match request {
                Request::Following { extra, follows } => {
                    if let Err(e) = load_following(extra, follows, &outbox) {
                        let _ = outbox.send(Update::Failed(e));
                    }
                }
                Request::Page { query, after } => {
                    let result = load_page(&query, after.as_deref());
                    let more = after.is_some();
                    let _ = outbox.send(Update::Page {
                        query,
                        more,
                        result,
                    });
                }
            }
        }
    });
    (requests, updates)
}

// The client is opened each time, so a login from another terminal is picked up.
fn load_following(extra: Vec<String>, follows: bool, outbox: &mpsc::Sender<Update>) -> Result<()> {
    let mut client = twitch::Client::open()?;
    let live = client.live(&extra)?;
    let _ = outbox.send(Update::Live { live, extra });
    if follows {
        let _ = outbox.send(Update::Follows(client.follows()?));
    }
    Ok(())
}

fn load_page(query: &Query, after: Option<&str>) -> Result<Page> {
    let mut client = twitch::Client::open()?;
    let mut page = Page::default();
    match query {
        Query::Streams(game) => {
            let game = game.as_ref().map(|g| g.id.as_str());
            (page.live, page.cursor) = client.streams(game, after)?;
        }
        Query::Games(text) => (page.games, page.cursor) = client.games(text, after)?,
        Query::Channels(text) => (page.live, page.offline) = client.search(text)?,
    }
    page.at = Instant::now();
    Ok(page)
}

pub fn run(terminal: &mut DefaultTerminal, config: Config, saved: State) -> Result<()> {
    let refresh_every = Duration::from_secs(config.refresh_secs);
    let mut app = App::new(config, saved);
    let mut table = TableState::default();
    let (requests, updates) = start_worker();
    let (wanted_covers, covers) = cover::start_loader();
    let (clicked, clicks) = mpsc::channel();
    let (checked, checks) = mpsc::channel();
    let mut have_follows = false;
    let mut asked: Option<Instant> = None;
    let mut refresh = false;

    loop {
        while let Ok(update) = updates.try_recv() {
            match update {
                Update::Live { live, extra } => {
                    app.loading = false;
                    for stream in app.set_live(live, extra) {
                        let news = News {
                            target: Target::twitch(&stream.login)?,
                            name: stream.name,
                            title: stream.title,
                            category: stream.game,
                        };
                        tell(&mut app, &news, &clicked);
                    }
                }
                Update::Follows(follows) => {
                    app.follows = follows;
                    have_follows = true;
                }
                Update::Failed(e) => {
                    app.loading = false;
                    if e.is::<NeedLogin>() {
                        app.need_login = true;
                    } else {
                        app.message = Some(format!("{e:#}"));
                    }
                }
                Update::Page {
                    query,
                    more,
                    result,
                } => app.add_page(query, more, result),
            }
        }
        while let Ok((id, cover)) = covers.try_recv() {
            app.add_cover(id, cover);
        }
        while let Ok((extra, check)) = checks.try_recv() {
            if let Some(news) = app.set_check(&extra, check) {
                tell(&mut app, &news, &clicked);
            }
        }
        while let Ok(target) = clicks.try_recv() {
            open(&mut app, &target);
        }
        for target in app.poll_launches() {
            if app.config.open_chat {
                open_chat(&mut app, &target);
            }
        }

        let due = refresh || asked.is_none_or(|at| at.elapsed() >= refresh_every);
        if due && !app.loading {
            app.loading = true;
            // `stream fav` and `stream bell` may have changed it.
            if let Ok(saved) = State::load() {
                app.saved = saved;
            }
            load_extras(&mut app);
            requests.send(Request::Following {
                extra: app.extra_channels(),
                follows: refresh || !have_follows,
            })?;
            asked = Some(Instant::now());
            refresh = false;
        }
        for extra in app.needed_checks() {
            app.pending_checks.insert(extra.target.url.clone());
            start_check(extra, checked.clone());
        }
        if let Some((query, after)) = app.needed() {
            app.pending = Some(query.clone());
            requests.send(Request::Page { query, after })?;
        }
        if ui::has_room_for_cover(terminal.size()?.width) {
            for id in app.needed_covers() {
                app.pending_covers.insert(id.clone());
                wanted_covers.send(id)?;
            }
        }
        terminal.draw(|frame| ui::draw(frame, &app, &mut table))?;

        // A cover arrives soon after it was asked for.
        let wait = if app.pending_covers.is_empty() {
            200
        } else {
            30
        };
        let mut wait = Duration::from_millis(wait);
        // All keys that are waiting, so a held key does not outrun the drawing.
        while event::poll(wait)? {
            wait = Duration::ZERO;
            let Event::Key(key) = event::read()? else {
                continue;
            };
            if key.kind == KeyEventKind::Release {
                continue;
            }
            match app.on_key(key) {
                Some(Action::Quit) => return Ok(()),
                Some(Action::Refresh) => refresh = true,
                Some(action) => {
                    if let Err(e) = act(&mut app, action) {
                        app.message = Some(format!("{e:#}"));
                    }
                }
                None => {}
            }
        }
    }
}

/// Each check is mostly waiting for streamlink, so it gets its own thread.
fn start_check(extra: Extra, checked: mpsc::Sender<(Extra, Check)>) {
    thread::spawn(move || {
        let check = extra.check();
        // Fails only when the list is closed.
        let _ = checked.send((extra, check));
    });
}

/// The user may have edited the file. With a mistake in it, the list stays.
fn load_extras(app: &mut App) {
    match extras::load() {
        Ok(extras) => app.extras = extras,
        Err(e) => app.message = Some(format!("{e:#}")),
    }
}

fn tell(app: &mut App, news: &News, clicked: &mpsc::Sender<Target>) {
    if let Err(e) = notify::live(news, clicked) {
        app.message = Some(format!("{} is live ({e:#})", news.name));
    }
}

fn act(app: &mut App, action: Action) -> Result<()> {
    match action {
        Action::Open(target) => open(app, &target),
        Action::Chat(target) => open_chat(app, &target),
        Action::Browse(url) => {
            open::that_detached(&url).context("cannot open the browser")?;
            app.message = Some(format!("opened {url}"));
        }
        Action::Copy(url) => {
            // Kept, because on Linux the text is gone with the clipboard.
            let clipboard = match &mut app.clipboard {
                Some(clipboard) => clipboard,
                none => none.insert(arboard::Clipboard::new().context("cannot copy")?),
            };
            clipboard.set_text(&url).context("cannot copy")?;
            app.message = Some(format!("copied {url}"));
        }
        Action::ToggleFavourite(login) => {
            app.saved = State::update(|s| {
                toggle(&mut s.favourites, &login);
            })?;
        }
        Action::ToggleCategory(game) => {
            app.saved = State::update(|s| {
                let before = s.categories.len();
                s.categories.retain(|g| g.id != game.id);
                if s.categories.len() == before {
                    s.categories.push(game);
                }
            })?;
        }
        Action::ToggleBell(login) => {
            let mut on = false;
            app.saved = State::update(|s| on = toggle(&mut s.bells, &login))?;
            app.message = Some(bell_text(on, &login));
        }
        Action::AddExtra(target) => {
            let extra = extras::add(&target, "")?;
            app.message = Some(format!("added {} to the extras", extra.name));
            load_extras(app);
        }
        Action::RemoveExtra(extra) => {
            let url = &extra.target.url;
            extras::remove(url)?;
            app.saved = State::update(|s| s.forget_extra(url))?;
            app.message = Some(format!("removed {} from the extras", extra.name));
            load_extras(app);
        }
        Action::ToggleExtraFavourite(extra) => {
            app.saved = State::update(|s| {
                toggle(&mut s.extra_favourites, &extra.target.url);
            })?;
        }
        Action::ToggleExtraBell(extra) => {
            let mut on = false;
            let url = &extra.target.url;
            app.saved = State::update(|s| on = toggle(&mut s.extra_bells, url))?;
            app.message = Some(bell_text(on, &extra.name));
        }
        Action::SavePlayback(target, playback) => save_playback(app, &target, playback)?,
        Action::Refresh | Action::Quit => {}
    }
    Ok(())
}

fn open(app: &mut App, target: &Target) {
    if app.launch_status(&target.label).is_some() {
        return;
    }
    match Launch::start(target, &app.saved.playback(target, &app.config)) {
        Ok(launch) => app.add_launch(launch),
        Err(e) => app.message = Some(format!("{e:#}")),
    }
}

fn open_chat(app: &mut App, target: &Target) {
    if app.chat_is_open(&target.label) {
        app.message = Some(format!("the chat of {} is already open", target.label));
        return;
    }
    app.message = Some(match chat::open(target, &app.config.chat) {
        Ok(child) => {
            app.chats.extend(child.map(|c| (target.label.clone(), c)));
            format!("opened the chat of {}", target.label)
        }
        Err(e) => format!("{e:#}"),
    });
}

/// Saves the settings and applies them at once if the stream is open.
fn save_playback(app: &mut App, target: &Target, playback: Playback) -> Result<()> {
    let before = app.saved.playback(target, &app.config);
    app.saved = State::update(|s| {
        if playback == Playback::default() {
            s.channels.remove(&target.label);
        } else {
            s.channels.insert(target.label.clone(), playback);
        }
    })?;
    let changed = app.saved.playback(target, &app.config) != before;
    if changed && app.close(&target.label) {
        open(app, target);
        app.message = None; // the progress is shown instead
    } else {
        app.message = Some(format!("saved for {}", target.label));
    }
    Ok(())
}

fn bell_text(on: bool, name: &str) -> String {
    if on {
        format!("bell on: you are told when {name} goes live while this is open")
    } else {
        format!("bell off for {name}")
    }
}

/// Adds or removes the entry; `true` if it is now in the list.
fn toggle(list: &mut Vec<String>, login: &str) -> bool {
    match list.iter().position(|l| l == login) {
        Some(i) => {
            list.remove(i);
            false
        }
        None => {
            list.push(login.to_owned());
            true
        }
    }
}
