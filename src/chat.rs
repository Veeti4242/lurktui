//! Opens a stream's chat in Chatterino, the browser or a program of the
//! user's choice.

use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::{
    system,
    target::{Chat, Target},
};

/// The `chat` setting.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(
    untagged,
    expecting = "chat must be \"auto\", \"chatterino\", \"browser\" or a command like [\"program\", \"{channel}\"]"
)]
pub enum ChatApp {
    Named(Named),
    /// Program and arguments; `{channel}` is replaced by the Twitch channel.
    Command(Vec<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Named {
    /// Chatterino if it is installed, otherwise the browser.
    Auto,
    Chatterino,
    Browser,
}

/// Opens the chat. Returns the started program, except for the browser, which
/// cannot be followed.
pub fn open(target: &Target, app: &ChatApp) -> Result<Option<Child>> {
    let channel = match &target.chat {
        Chat::Twitch(channel) => channel,
        // Chat programs are for Twitch, so the others always use the browser.
        Chat::YouTube(video) => {
            let url = format!("https://www.youtube.com/live_chat?is_popout=1&v={video}");
            return browser(&url);
        }
        Chat::Kick(channel) => {
            return browser(&format!("https://kick.com/popout/{channel}/chat"));
        }
        Chat::None if target.url.starts_with("https://www.youtube.com/") => {
            bail!("YouTube chat needs the link of the video, not the channel")
        }
        Chat::None => bail!("no chat available for {}", target.label),
    };
    match app {
        ChatApp::Command(command) => custom(command, channel).map(Some),
        ChatApp::Named(Named::Browser) => twitch_popout(channel),
        ChatApp::Named(named) => match chatterino(channel)? {
            Some(child) => Ok(Some(child)),
            None if *named == Named::Auto => twitch_popout(channel),
            None => bail!(
                "Chatterino was not found ({})",
                system::install_hint("ChatterinoTeam.Chatterino", "Chatterino")
            ),
        },
    }
}

fn twitch_popout(channel: &str) -> Result<Option<Child>> {
    browser(&format!("https://www.twitch.tv/popout/{channel}/chat"))
}

fn browser(url: &str) -> Result<Option<Child>> {
    open::that_detached(url).context("cannot open the browser")?;
    Ok(None)
}

pub fn find_chatterino() -> Option<PathBuf> {
    system::find_program("chatterino", &["Chatterino", "Chatterino 7TV"])
        // As a Flatpak, the usual way to get it on Linux.
        .or_else(|| system::find_program("com.chatterino.chatterino", &[]))
}

/// Starts Chatterino with only this channel; `None` if it is not installed.
fn chatterino(channel: &str) -> Result<Option<Child>> {
    // `--channels` leaves the user's own tabs and settings as they are.
    let args = ["--channels".to_owned(), format!("t:{channel}")];
    let Some(program) = find_chatterino() else {
        return Ok(None);
    };
    let mut cmd = Command::new(program);
    cmd.args(&args);
    // Until Chatterino has saved a window position, `--channels` makes it
    // ask about "windows out of bounds". This variable skips that check.
    if !chatterino_layouts().iter().any(|l| l.exists()) {
        cmd.env("I3SOCK", "1");
    }
    let child = quiet(&mut cmd).spawn();
    child.map(Some).context("cannot start Chatterino")
}

/// Where Chatterino may have saved its windows.
fn chatterino_layouts() -> Vec<PathBuf> {
    let folders = if cfg!(windows) {
        vec![dirs::config_dir().map(|d| d.join("Chatterino2"))]
    } else {
        let flatpak = ".var/app/com.chatterino.chatterino/data/chatterino";
        vec![
            dirs::data_dir().map(|d| d.join("chatterino")),
            dirs::home_dir().map(|d| d.join(flatpak)),
        ]
    };
    let layout = |folder: PathBuf| folder.join("Settings/window-layout.json");
    folders.into_iter().flatten().map(layout).collect()
}

fn custom(command: &[String], channel: &str) -> Result<Child> {
    let Some((program, args)) = command.split_first() else {
        bail!("the chat command in config.toml is empty");
    };
    let mut cmd = Command::new(program);
    cmd.args(args.iter().map(|a| a.replace("{channel}", channel)));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Terminal chat programs get their own window instead of fighting
        // the list for this one.
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        cmd.creation_flags(CREATE_NEW_CONSOLE);
    }
    // There is no way to ask for a window here, so terminal programs need
    // theirs in the command, such as ["foot", "chatuino"].
    #[cfg(not(windows))]
    quiet(&mut cmd);
    cmd.spawn()
        .with_context(|| format!("cannot start the chat program '{program}'"))
}

fn quiet(cmd: &mut Command) -> &mut Command {
    system::detach(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Deserialize)]
    struct Setting {
        chat: ChatApp,
    }

    #[test]
    fn reads_the_setting() {
        let parse = |s: &str| toml::from_str::<Setting>(s).map(|s| s.chat);
        assert_eq!(parse("chat = 'auto'").unwrap(), ChatApp::Named(Named::Auto));
        let command = vec!["chatuino".to_owned(), "{channel}".to_owned()];
        assert_eq!(
            parse("chat = ['chatuino', '{channel}']").unwrap(),
            ChatApp::Command(command)
        );
        let error = parse("chat = 'mirc'").unwrap_err().to_string();
        assert!(error.contains("\"chatterino\""), "{error}");
    }

    #[test]
    fn reports_missing_chat() {
        let browser = ChatApp::Named(Named::Browser);
        let tiktok = Target::parse("@someone").unwrap();
        assert!(open(&tiktok, &browser).is_err());
        let twitch = Target::parse("xqc").unwrap();
        assert!(open(&twitch, &ChatApp::Command(vec![])).is_err());
    }
}
