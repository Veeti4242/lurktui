//! The user's own list of streams from any supported site: `extras.txt`, with
//! a link on each line and a name after it. The user may edit it, so a change
//! made here leaves the other lines as they are.
//!
//! YouTube, TikTok and Kick are asked through streamlink, which finds out
//! whether a stream is live as if it was going to play it. That needs no login.

use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use serde::Deserialize;
use serde_json::json;

use crate::{
    print,
    store::{self, State},
    system,
    target::{Chat, Target},
};

/// Checks that run at the same time. Each one is a streamlink of its own.
pub const PARALLEL: usize = 4;

const HEADER: &str = "\
# Streams that lurktui shows under Extras, from YouTube, TikTok, Kick or Twitch.
# One link per line, then a name if you like:
# https://www.youtube.com/@NASA/live  NASA
";

#[derive(Debug, Clone, PartialEq)]
pub struct Extra {
    pub target: Target,
    pub name: String,
}

/// What a check has found.
#[derive(Debug, Clone, PartialEq)]
pub enum Check {
    Live(Info),
    Offline,
    Failed(String),
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Info {
    /// Differs between two streams of a channel.
    pub id: Option<String>,
    pub title: Option<String>,
    pub category: Option<String>,
}

impl Extra {
    pub fn new(target: Target, name: &str) -> Self {
        let name = match name.trim() {
            // "youtube @NASA" without the site, which is shown anyway.
            "" => target.label.rsplit(' ').next().unwrap_or_default(),
            name => name,
        };
        Self {
            name: name.to_owned(),
            target,
        }
    }

    /// Asks streamlink whether it is live, which takes a few seconds.
    pub fn check(&self) -> Check {
        self.ask()
            .unwrap_or_else(|e| Check::Failed(format!("{e:#}")))
    }

    fn ask(&self) -> Result<Check> {
        let program = system::find_program("streamlink", &["Streamlink/bin"]);
        let mut command = Command::new(program.unwrap_or("streamlink".into()));
        command
            .args(["--json", "--http-timeout", "15", &self.target.url])
            .env("PYTHONUTF8", "1")
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        let output = system::detach(&mut command)
            .output()
            .context("cannot run streamlink")?;
        read_check(&output.stdout)
    }

    /// The link without `https://www.`, which `stream` takes as well.
    pub fn short_link(&self) -> &str {
        let url = self.target.url.trim_start_matches("https://");
        url.trim_start_matches("www.")
    }

    /// The target, with the chat that only a live YouTube stream has.
    pub fn live_target(&self, check: Option<&Check>) -> Target {
        let mut target = self.target.clone();
        if let Some(Check::Live(Info { id: Some(id), .. })) = check
            && target.site() == "youtube"
            && let Ok(video) = Target::parse(&format!("youtu.be/{id}"))
        {
            target.chat = video.chat;
        }
        target
    }
}

/// Checks them, a few at a time, and returns the checks in their order.
pub fn check_all(extras: &[Extra]) -> Vec<Check> {
    let mut checks = Vec::new();
    for group in extras.chunks(PARALLEL) {
        thread::scope(|scope| {
            let running: Vec<_> = group.iter().map(|e| scope.spawn(|| e.check())).collect();
            for check in running {
                let failed = |_| Check::Failed("the check stopped".into());
                checks.push(check.join().unwrap_or_else(failed));
            }
        });
    }
    checks
}

/// What Twitch calls a category of another site, in lower case.
pub fn twitch_category(name: &str) -> String {
    let name = name.to_lowercase();
    match name.as_str() {
        "slots & casino" => "virtual casino".into(),
        "pools, hot tubs & bikinis" => "pools, hot tubs, and beaches".into(),
        // Such as "Grand Theft Auto V (GTA)".
        _ => match name.split_once(" (") {
            Some((start, _)) => start.to_owned(),
            None => name,
        },
    }
}

/// Reads what `streamlink --json` prints.
fn read_check(output: &[u8]) -> Result<Check> {
    #[derive(Deserialize)]
    struct Reply {
        error: Option<String>,
        metadata: Option<Info>,
    }
    let reply: Reply = serde_json::from_slice(output).context("streamlink gave no answer")?;
    Ok(match reply.error {
        None => Check::Live(reply.metadata.unwrap_or_default()),
        Some(e) if e.starts_with("No playable streams found") => Check::Offline,
        Some(e) => Check::Failed(e),
    })
}

fn path() -> Result<PathBuf> {
    Ok(store::dir()?.join("extras.txt"))
}

fn read() -> Result<String> {
    let path = path()?;
    match fs::read_to_string(&path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
    }
}

pub fn load() -> Result<Vec<Extra>> {
    parse(&read()?)
}

/// The stream of one line, if it has one.
fn parse_line(line: &str) -> Result<Option<Extra>> {
    // Some editors put this mark at the start of a file.
    let line = line.trim_start_matches('\u{feff}').trim();
    if line.is_empty() || line.starts_with('#') {
        return Ok(None);
    }
    let (link, name) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    Ok(Some(Extra::new(Target::parse(link)?, name)))
}

fn parse(text: &str) -> Result<Vec<Extra>> {
    let mut extras: Vec<Extra> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let extra = parse_line(line).with_context(|| format!("extras.txt, line {}", n + 1))?;
        if let Some(extra) = extra
            && !extras.iter().any(|e| e.target.url == extra.target.url)
        {
            extras.push(extra);
        }
    }
    Ok(extras)
}

/// The text with a line added at the end, or as it is if the link is there.
fn with(text: &str, extra: &Extra) -> Result<String> {
    let known = |e: &Extra| e.target.url == extra.target.url;
    if parse(text)?.iter().any(known) {
        return Ok(text.to_owned());
    }
    let mut text = if text.is_empty() { HEADER } else { text }.to_owned();
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!("{}  {}\n", extra.target.url, extra.name));
    Ok(text)
}

fn without(text: &str, url: &str) -> String {
    let is_it = |line: &&str| matches!(parse_line(line), Ok(Some(e)) if e.target.url == url);
    text.split_inclusive('\n').filter(|l| !is_it(l)).collect()
}

/// The channel of a link. That of a YouTube video is its channel, as the next
/// stream will be another video.
pub fn channel(target: &Target, name: &str) -> Result<Extra> {
    Ok(match &target.chat {
        Chat::YouTube(_) => {
            let (channel, own_name) = youtube_channel(&target.url)?;
            let given = !name.trim().is_empty();
            Extra::new(channel, if given { name } else { &own_name })
        }
        _ if target.url.contains("/videos/") => bail!("{} is not a channel", target.label),
        _ => Extra::new(target.clone(), name),
    })
}

/// Adds a link, or the channel of a video.
pub fn add(target: &Target, name: &str) -> Result<Extra> {
    let mut extra = channel(target, name)?;
    // It has to stay on its line.
    extra.name = print::plain(&extra.name);
    store::write(&path()?, &with(&read()?, &extra)?)?;
    Ok(extra)
}

pub fn remove(url: &str) -> Result<()> {
    store::write(&path()?, &without(&read()?, url))
}

/// The channel of a YouTube video and its name.
fn youtube_channel(video: &str) -> Result<(Target, String)> {
    #[derive(Deserialize)]
    struct Reply {
        author_name: String,
        author_url: String,
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let reply: Reply = agent
        .get("https://www.youtube.com/oembed")
        .query("format", "json")
        .query("url", video)
        .call()
        .and_then(|mut reply| reply.body_mut().read_json())
        .context("cannot find the channel of this video")?;
    Ok((Target::parse(&reply.author_url)?, reply.author_name))
}

#[derive(Subcommand)]
pub enum Change {
    /// Add a channel by its link; that of a YouTube video adds its channel
    Add {
        link: String,
        /// What to call it in the list
        name: Vec<String>,
    },
    /// Remove a channel by its link or name
    Remove {
        #[arg(required = true)]
        channel: Vec<String>,
    },
}

/// `stream extra`
pub fn run(change: Option<Change>, as_json: bool) -> Result<()> {
    match change {
        Some(Change::Add { link, name }) => {
            let extra = add(&Target::parse(&link)?, &name.join(" "))?;
            print::out(&format!("added {}  {}\n", extra.name, extra.target.url))
        }
        Some(Change::Remove { channel }) => {
            let channel = channel.join(" ");
            let url = Target::parse(&channel).map(|t| t.url).unwrap_or_default();
            let is_it = |e: &Extra| e.target.url == url || e.name.eq_ignore_ascii_case(&channel);
            let Some(extra) = load()?.into_iter().find(is_it) else {
                bail!("'{channel}' is not in the list (stream extra shows it)");
            };
            let url = &extra.target.url;
            remove(url)?;
            State::update(|s| s.forget_extra(url))?;
            print::out(&format!("removed {}\n", extra.name))
        }
        None => show(as_json),
    }
}

/// Checks all of them and prints the result in the order of the list.
fn show(as_json: bool) -> Result<()> {
    let extras = load()?;
    let favourites = State::load()?.extra_favourites;
    if extras.is_empty() {
        eprintln!("no extras yet (stream extra add LINK)");
    }
    let mut checked: Vec<(&Extra, Check)> = extras.iter().zip(check_all(&extras)).collect();
    checked.sort_by_key(|(extra, check)| {
        let live = matches!(check, Check::Live(_));
        (!live, !favourites.contains(&extra.target.url))
    });
    if as_json {
        return print::out(&print::json_lines(checked.iter().map(|(extra, check)| {
            // `null` if it could not be found out.
            let (live, info) = match check {
                Check::Live(info) => (Some(true), info.clone()),
                Check::Offline => (Some(false), Info::default()),
                Check::Failed(_) => (None, Info::default()),
            };
            json!({
                "name": extra.name,
                "site": extra.target.site(),
                "url": extra.target.url,
                "favourite": favourites.contains(&extra.target.url),
                "live": live,
                "title": info.title,
                "category": info.category,
            })
        })));
    }
    let rows: Vec<Vec<String>> = checked
        .into_iter()
        .map(|(extra, check)| {
            let (state, text) = match check {
                Check::Live(info) => ("live", info.title.unwrap_or_default()),
                Check::Offline => ("offline", String::new()),
                Check::Failed(reason) => ("unknown", reason),
            };
            let site = extra.target.site().to_owned();
            vec![extra.name.clone(), site, state.into(), text]
        })
        .collect();
    print::out(&print::columns(&rows, &[]))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn extra(link: &str, name: &str) -> Extra {
        Extra::new(Target::parse(link).unwrap(), name)
    }

    #[test]
    fn reads_the_list() {
        let text = "\u{feff}# mine\r\n\r\nyoutube.com/@NASA   Space  station \r\n\
                    https://kick.com/Train\n@someone\nyoutube.com/@NASA again";
        let names: Vec<String> = parse(text).unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["Space  station", "train", "@someone"]);
        let error = parse("# a\nhttps://evil.com/x").unwrap_err();
        assert!(format!("{error:#}").starts_with("extras.txt, line 2: "));
    }

    #[test]
    fn changes_only_its_own_line() {
        let nasa = extra("youtube.com/@NASA", "");
        let new = with("", &nasa).unwrap();
        assert!(new.ends_with("\nhttps://www.youtube.com/@NASA/live  @NASA\n"));
        assert_eq!(parse(&new).unwrap(), std::slice::from_ref(&nasa));
        assert_eq!(with(&new, &nasa).unwrap(), new, "added twice");

        let own = "# mine\r\nkick.com/a  A\r\n\r\n# space\r\nyoutube.com/@NASA x";
        let train = extra("kick.com/train", "Train");
        let more = with(own, &train).unwrap();
        assert_eq!(more, format!("{own}\nhttps://kick.com/train  Train\n"));
        let less = without(&more, &nasa.target.url);
        let left = "# mine\r\nkick.com/a  A\r\n\r\n# space\r\n";
        assert_eq!(less, format!("{left}https://kick.com/train  Train\n"));
    }

    #[test]
    fn reads_checks() {
        let check = |text: &str| read_check(text.as_bytes()).ok();
        let live = r#"{"plugin":"x","metadata":{"id":"1","author":null,"title":"T"},"streams":{}}"#;
        let info = Info {
            id: Some("1".into()),
            title: Some("T".into()),
            category: None,
        };
        assert_eq!(check(live), Some(Check::Live(info)));
        let offline = r#"{"error":"No playable streams found on this URL: https://x"}"#;
        assert_eq!(check(offline), Some(Check::Offline));
        let failed = Some(Check::Failed("Unable to open URL".into()));
        assert_eq!(check(r#"{"error":"Unable to open URL"}"#), failed);
        assert_eq!(check(""), None);
    }

    #[test]
    fn a_live_youtube_stream_has_a_chat() {
        let live = Check::Live(Info {
            id: Some("W7pvTphFYrA".into()),
            ..Info::default()
        });
        let nasa = extra("youtube.com/@NASA", "");
        let chat = Chat::YouTube("W7pvTphFYrA".into());
        assert_eq!(nasa.live_target(Some(&live)).chat, chat);
        assert_eq!(nasa.live_target(Some(&Check::Offline)).chat, Chat::None);
        assert_eq!(nasa.short_link(), "youtube.com/@NASA/live");
        assert_eq!(Target::parse(nasa.short_link()).unwrap(), nasa.target);
        let kick = extra("kick.com/a", "");
        assert_eq!(kick.live_target(Some(&live)).chat, Chat::Kick("a".into()));
    }

    #[test]
    fn finds_the_category_on_twitch() {
        let name = twitch_category("Grand Theft Auto V (GTA)");
        assert_eq!(name, "grand theft auto v");
        assert_eq!(twitch_category("Just Chatting"), "just chatting");
    }
}
