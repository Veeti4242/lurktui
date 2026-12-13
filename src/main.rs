mod app;
mod chat;
mod launch;
mod store;
mod target;
mod twitch;
mod ui;

use std::{
    io::{self, IsTerminal},
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use ratatui::{
    DefaultTerminal,
    crossterm::event::{self, Event, KeyEventKind},
    widgets::TableState,
};

use crate::{
    app::{Action, App},
    launch::{Launch, Status},
    store::{Config, State},
    target::Target,
    twitch::{Follow, LiveStream, NeedLogin},
};

/// Watch Twitch, YouTube and TikTok livestreams in mpv.
///
/// Without arguments, lists your Twitch channels.
#[derive(Parser)]
#[command(version, args_conflicts_with_subcommands = true)]
struct Cli {
    /// Twitch channel, @tiktokname, or a Twitch/YouTube/TikTok link
    target: Option<String>,
    /// Stream quality, e.g. 720p60 (default: best, or the one in config.toml)
    #[arg(short, long)]
    quality: Option<String>,
    /// Open the chat too
    #[arg(short, long)]
    chat: bool,
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Connect your Twitch account
    Login {
        /// Enter a new Client ID instead of the saved one
        #[arg(long)]
        new_app: bool,
    },
    /// Disconnect your Twitch account
    Logout,
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("stream: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Some(Cmd::Login { new_app }) => return twitch::login(new_app),
        Some(Cmd::Logout) => return twitch::logout(),
        None => {}
    }
    let mut config = Config::load()?;
    if let Some(quality) = cli.quality {
        config.quality = quality;
    }
    config.open_chat |= cli.chat;
    match cli.target {
        Some(text) => open_and_wait(&Target::parse(&text)?, &config),
        None if !io::stdout().is_terminal() => bail!("the channel list needs a terminal"),
        None => {
            let favourites = State::load()?.favourites;
            let mut terminal = ratatui::init();
            let result = show_list(&mut terminal, &config, favourites);
            ratatui::restore();
            result
        }
    }
}

/// `stream NAME`: returns once the player is open, so the terminal is free again.
fn open_and_wait(target: &Target, config: &Config) -> Result<()> {
    let cancelled = Arc::new(AtomicBool::new(false));
    let flag = cancelled.clone();
    ctrlc::set_handler(move || flag.store(true, Ordering::Relaxed))?;

    println!("opening {}", target.label);
    let mut launch = Launch::start(target, &config.quality)?;
    let mut shown = String::new();
    loop {
        match launch.status() {
            Status::Opening(step) if step != shown => {
                println!("  {step}");
                shown = step;
            }
            Status::Opening(_) => {}
            Status::Playing | Status::Ended => {
                if config.open_chat {
                    chat::open(target, &config.chat)?;
                }
                return Ok(());
            }
            Status::Failed(reason) => bail!("{}: {reason}", target.label),
        }
        if cancelled.load(Ordering::Relaxed) {
            launch.cancel()?;
            bail!("cancelled");
        }
        thread::sleep(Duration::from_millis(100));
    }
}

struct Request {
    favourites: Vec<String>,
    follows: bool,
}

enum Update {
    Live(Vec<LiveStream>),
    Follows(Vec<Follow>),
    Failed(anyhow::Error),
}

/// Talks to Twitch on its own thread so the list never freezes.
fn start_worker() -> (mpsc::Sender<Request>, mpsc::Receiver<Update>) {
    let (requests, inbox) = mpsc::channel::<Request>();
    let (outbox, updates) = mpsc::channel();
    thread::spawn(move || {
        for request in inbox {
            if let Err(e) = answer(&request, &outbox) {
                // Fails only when the list is closed, which also ends this loop.
                let _ = outbox.send(Update::Failed(e));
            }
        }
    });
    (requests, updates)
}

fn answer(request: &Request, outbox: &mpsc::Sender<Update>) -> Result<()> {
    // Opened each time, so a login from another terminal is picked up.
    let mut client = twitch::Client::open()?;
    let _ = outbox.send(Update::Live(client.live(&request.favourites)?));
    if request.follows {
        let _ = outbox.send(Update::Follows(client.follows()?));
    }
    Ok(())
}

fn show_list(
    terminal: &mut DefaultTerminal,
    config: &Config,
    favourites: Vec<String>,
) -> Result<()> {
    let mut app = App::default();
    app.favourites = favourites;
    app.loading = true;
    let mut table = TableState::default();
    let (requests, updates) = start_worker();
    let mut have_follows = false;
    let mut asked = Instant::now();
    requests.send(Request {
        favourites: app.favourites.clone(),
        follows: true,
    })?;

    loop {
        while let Ok(update) = updates.try_recv() {
            app.loading = false;
            match update {
                Update::Live(live) => {
                    app.live = live;
                    app.updated = Some(Instant::now());
                    app.need_login = false;
                }
                Update::Follows(follows) => {
                    app.follows = follows;
                    have_follows = true;
                }
                Update::Failed(e) if e.is::<NeedLogin>() => app.need_login = true,
                Update::Failed(e) => app.message = Some(format!("{e:#}")),
            }
        }
        for target in app.poll_launches() {
            if config.open_chat {
                open_chat(&mut app, &target, config);
            }
        }
        terminal.draw(|frame| ui::draw(frame, &app, &mut table))?;

        let mut refresh = asked.elapsed() >= Duration::from_secs(config.refresh_secs);
        let mut follows = !have_follows;
        if event::poll(Duration::from_millis(200))?
            && let Event::Key(key) = event::read()?
            && key.kind != KeyEventKind::Release
        {
            match app.on_key(key) {
                Some(Action::Quit) => return Ok(()),
                Some(Action::Refresh) => (refresh, follows) = (true, true),
                Some(Action::Open(target)) => match Launch::start(&target, &config.quality) {
                    Ok(launch) => {
                        let status = Status::Opening("starting streamlink".into());
                        app.launches.push((launch, status));
                    }
                    Err(e) => app.message = Some(format!("{e:#}")),
                },
                Some(Action::Chat(target)) => open_chat(&mut app, &target, config),
                Some(Action::ToggleFavourite(login)) => match toggle_favourite(&login) {
                    Ok(favourites) => app.favourites = favourites,
                    Err(e) => app.message = Some(format!("{e:#}")),
                },
                None => {}
            }
        }
        if refresh && !app.loading {
            asked = Instant::now();
            app.loading = true;
            requests.send(Request {
                favourites: app.favourites.clone(),
                follows,
            })?;
        }
    }
}

fn open_chat(app: &mut App, target: &Target, config: &Config) {
    if app.chat_is_open(&target.label) {
        app.message = Some(format!("the chat of {} is already open", target.label));
        return;
    }
    app.message = Some(match chat::open(target, &config.chat) {
        Ok(child) => {
            app.chats.extend(child.map(|c| (target.label.clone(), c)));
            format!("opened the chat of {}", target.label)
        }
        Err(e) => format!("{e:#}"),
    });
}

fn toggle_favourite(login: &str) -> Result<Vec<String>> {
    let state = State::update(|s| match s.favourites.iter().position(|f| f == login) {
        Some(i) => {
            s.favourites.remove(i);
        }
        None => s.favourites.push(login.to_owned()),
    })?;
    Ok(state.favourites)
}
