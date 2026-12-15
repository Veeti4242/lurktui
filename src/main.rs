mod app;
mod browser;
mod chat;
mod cover;
mod doctor;
mod extras;
mod irc;
mod launch;
mod list;
mod notify;
mod panel;
mod player;
mod print;
mod store;
mod system;
mod target;
mod twitch;
mod ui;
mod watch;

use std::{
    fmt,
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
    print::{ReaderGone, Show},
    store::{Config, State},
    target::Target,
    twitch::NeedLogin,
};

/// Watch Twitch, YouTube, TikTok and Kick livestreams in mpv.
///
/// Without arguments, shows your Twitch channels as a list to browse.
#[derive(Parser)]
#[command(
    name = "stream",
    version,
    args_conflicts_with_subcommands = true,
    after_help = EXAMPLES
)]
struct Cli {
    /// Twitch channel, @tiktokname, or a Twitch/YouTube/TikTok/Kick link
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

const EXAMPLES: &str = "\
Examples:
  stream xqc -q 720p                                   open a stream
  stream live --category chess                         who of your channels plays it
  stream top -n 3 --fields channel,title               the most watched streams
  stream watch xqc --category chess -n 1               wait until xqc plays chess
  stream chat xqc --seconds 30                         read along for a while

Exit codes: 0 done, 1 failed, 2 wrong usage, 3 the stream is offline, 4 not logged in.
A channel that is named like a command can be opened by its link.";

#[derive(Subcommand)]
enum Cmd {
    /// Print which of your Twitch channels are live
    Live {
        /// Only this category; part of the name is enough
        #[arg(short, long)]
        category: Option<String>,
        #[command(flatten)]
        show: Show,
    },
    /// Print the most watched streams on Twitch (20 unless --limit is given)
    Top {
        /// Only this category
        #[arg(short, long)]
        category: Option<String>,
        #[command(flatten)]
        show: Show,
    },
    /// Find Twitch channels by name, live or not (10 unless --limit is given)
    Search {
        text: String,
        #[command(flatten)]
        show: Show,
    },
    /// Print what is playing, for how long, and mpv's control pipe
    Status {
        /// As JSON
        #[arg(long)]
        json: bool,
    },
    /// Close a stream, or all of them without a name
    Stop { target: Option<String> },
    /// Print a line when a channel goes live, changes category or goes offline
    Watch {
        /// Twitch channels, or links of YouTube, TikTok and Kick channels; your
        /// Twitch channels and extras if there are none. Those named are also
        /// reported if they are live already
        channels: Vec<String>,
        /// Only report channels that start this category; part of the name is enough
        #[arg(short, long)]
        category: Option<String>,
        /// Stop after this many lines
        #[arg(short = 'n', long)]
        limit: Option<usize>,
        /// Each line as JSON
        #[arg(long)]
        json: bool,
    },
    /// Print a Twitch channel's chat as it is written
    Chat {
        channel: String,
        /// Stop after this many messages
        #[arg(short = 'n', long)]
        limit: Option<usize>,
        /// Stop after this time
        #[arg(short, long)]
        seconds: Option<u64>,
        /// Each message as JSON
        #[arg(long)]
        json: bool,
    },
    /// Print or change your favourite channels, which are shown first
    Fav {
        #[command(subcommand)]
        change: Option<Change>,
    },
    /// Print or change the channels that notify you while the list is open
    Bell {
        #[command(subcommand)]
        change: Option<Change>,
    },
    /// Print your own list of streams from YouTube, TikTok and Kick and which
    /// are live, or change it
    Extra {
        /// As JSON
        #[arg(long)]
        json: bool,
        #[command(subcommand)]
        change: Option<extras::Change>,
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
    /// Check what lurktui needs, and tell what to do about what is missing
    Doctor,
}

#[derive(Subcommand)]
enum Change {
    /// Add Twitch channels
    Add {
        #[arg(required = true)]
        channels: Vec<String>,
    },
    /// Remove Twitch channels
    Remove {
        #[arg(required = true)]
        channels: Vec<String>,
    },
}

/// The stream is not live.
#[derive(Debug)]
struct Offline(String);

impl fmt::Display for Offline {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: offline", self.0)
    }
}

impl std::error::Error for Offline {}

fn main() -> ExitCode {
    let result = if browser::is_caller(std::env::args_os().nth(1).as_deref()) {
        browser::serve()
    } else {
        run(Cli::parse())
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if e.is::<ReaderGone>() => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("stream: {e:#}");
            // clap uses 2.
            ExitCode::from(match () {
                () if e.is::<Offline>() => 3,
                () if e.is::<NeedLogin>() => 4,
                () => 1,
            })
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    if let Some(command) = cli.command {
        return run_command(command);
    }
    let mut config = Config::load()?;
    config.open_chat |= cli.chat;
    match cli.target {
        Some(text) => open_and_wait(&Target::parse(&text)?, &config, cli.quality),
        None if !io::stdout().is_terminal() => {
            bail!("the list needs a terminal (stream --help shows the other commands)")
        }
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

fn run_command(command: Cmd) -> Result<()> {
    match command {
        Cmd::Live { category, show } => print::live(category.as_deref(), &show),
        Cmd::Top { category, show } => print::top(category.as_deref(), &show),
        Cmd::Search { text, show } => print::search(&text, &show),
        Cmd::Status { json } => player::status(json),
        Cmd::Stop { target } => player::stop(target.as_deref()),
        Cmd::Watch {
            channels,
            category,
            limit,
            json,
        } => watch::run(&channels, category.as_deref(), limit, json),
        Cmd::Chat {
            channel,
            limit,
            seconds,
            json,
        } => irc::run(&channel, limit, seconds, json),
        Cmd::Fav { change } => change_list(change, |s| &mut s.favourites),
        Cmd::Bell { change } => change_list(change, |s| &mut s.bells),
        Cmd::Extra { json, change } => extras::run(change, json),
        Cmd::Login { own_app } => twitch::login(own_app),
        Cmd::Logout => twitch::logout(),
        Cmd::Extension => browser::install(),
        Cmd::Doctor => doctor::run(),
    }
}

/// Makes the change, if any, and prints the list.
fn change_list(change: Option<Change>, list: fn(&mut State) -> &mut Vec<String>) -> Result<()> {
    let (channels, add) = match change {
        Some(Change::Add { channels }) => (channels, true),
        Some(Change::Remove { channels }) => (channels, false),
        None => (Vec::new(), true),
    };
    let logins = channels
        .iter()
        .map(|c| Target::twitch_login(c))
        .collect::<Result<Vec<String>>>()?;
    let mut state = if logins.is_empty() {
        State::load()?
    } else {
        State::update(|state| {
            let list = list(state);
            for login in logins {
                if !add {
                    list.retain(|l| *l != login);
                } else if !list.contains(&login) {
                    list.push(login);
                }
            }
        })?
    };
    let lines = list(&mut state).iter().map(|login| format!("{login}\n"));
    print::out(&lines.collect::<String>())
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
                if launch.status() == Status::Playing {
                    // So `stream status` and `stream stop` know it from here on.
                    player::wait_for(&launch.pipe);
                    println!("playing {}", target.label);
                }
                if config.open_chat {
                    chat::open(target, &config.chat)?;
                }
                return Ok(());
            }
            Status::Failed(reason) if reason == "offline" => {
                return Err(Offline(target.label.clone()).into());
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
