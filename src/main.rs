mod app;
mod browser;
mod chat;
mod cover;
mod launch;
mod list;
mod live;
mod notify;
mod panel;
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
    },
    thread,
    time::Duration,
};

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};

use crate::{
    launch::{Launch, Status},
    store::{Config, State},
    target::Target,
};

/// Watch Twitch, YouTube and TikTok livestreams in mpv.
///
/// Without arguments, lists your Twitch channels.
#[derive(Parser)]
#[command(name = "stream", version, args_conflicts_with_subcommands = true)]
struct Cli {
    /// Twitch channel, @tiktokname, or a Twitch/YouTube/TikTok link
    target: Option<String>,
    /// Stream quality, e.g. 720p for at most 720p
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
    /// Print which of your Twitch channels are live
    Live {
        /// As JSON, with titles and links
        #[arg(long)]
        json: bool,
    },
    /// Connect your Twitch account
    Login {
        /// Use a Twitch app of your own instead of the built-in one
        #[arg(long)]
        own_app: bool,
    },
    /// Disconnect your Twitch account
    Logout,
    /// Set up the browser extension
    Extension,
}

fn main() -> ExitCode {
    let result = if browser::is_caller(std::env::args_os().nth(1).as_deref()) {
        browser::serve()
    } else {
        run(Cli::parse())
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("stream: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Some(Cmd::Login { own_app }) => return twitch::login(own_app),
        Some(Cmd::Live { json }) => return live::print(json),
        Some(Cmd::Logout) => return twitch::logout(),
        Some(Cmd::Extension) => return browser::install(),
        None => {}
    }
    let mut config = Config::load()?;
    config.open_chat |= cli.chat;
    match cli.target {
        Some(text) => open_and_wait(&Target::parse(&text)?, &config, cli.quality),
        None if !io::stdout().is_terminal() => bail!("the channel list needs a terminal"),
        None => {
            let saved = State::load()?;
            config.quality = cli.quality.unwrap_or(config.quality);
            let mut terminal = ratatui::init();
            let result = list::run(&mut terminal, config, saved);
            ratatui::restore();
            result
        }
    }
}

/// `stream NAME`: returns once the player is open, so the terminal is free again.
fn open_and_wait(target: &Target, config: &Config, quality: Option<String>) -> Result<()> {
    let mut playback = State::load()?.playback(target, config);
    if quality.is_some() {
        playback.quality = quality;
    }
    let cancelled = Arc::new(AtomicBool::new(false));
    let flag = cancelled.clone();
    ctrlc::set_handler(move || flag.store(true, Ordering::Relaxed))?;

    println!("opening {}", target.label);
    let mut launch = Launch::start(target, &playback)?;
    let mut shown = String::new();
    loop {
        match launch.status() {
            Status::Opening(step) if step != shown => {
                println!("  {step}");
                shown = step;
            }
            Status::Opening(_) => {}
            Status::Playing | Status::Closed | Status::Ended => {
                if config.open_chat {
                    chat::open(target, &config.chat)?;
                }
                return Ok(());
            }
            Status::Failed(reason) => bail!("{}: {reason}", target.label),
        }
        if cancelled.load(Ordering::Relaxed) {
            launch.close()?;
            bail!("cancelled");
        }
        thread::sleep(Duration::from_millis(100));
    }
}
