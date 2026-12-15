//! `stream doctor`: checks what lurktui needs and says what to do about what
//! is missing, one line each.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

use anyhow::{Result, bail};
use serde_json::Value;

use crate::{
    chat::{self, ChatApp, Named},
    extras, launch, print,
    store::{self, Config},
    system,
    twitch::{Client, NeedLogin},
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES: &str = "https://github.com/Veeti4242/lurktui/releases/latest";

#[derive(Clone, Copy, PartialEq)]
enum State {
    Ok,
    /// Works, but worth knowing.
    Note,
    /// Something does not work until it is fixed.
    Problem,
}

struct Line {
    state: State,
    what: &'static str,
    text: String,
}

fn line(state: State, what: &'static str, text: impl Into<String>) -> Line {
    Line {
        state,
        what,
        text: text.into(),
    }
}

/// Prints a line for each thing; fails if any of them is a problem.
pub fn run() -> Result<()> {
    let config = Config::load();
    let mut lines = lurktui();
    lines.extend([streamlink(), player(), twitch()]);
    lines.push(match &config {
        Ok(_) => line(State::Ok, "config", "fine"),
        Err(e) => line(State::Problem, "config", format!("{e:#}")),
    });
    lines.push(match extras::load() {
        Ok(extras) => line(State::Ok, "extras", format!("{} channels", extras.len())),
        Err(e) => line(State::Problem, "extras", format!("{e:#}")),
    });
    lines.push(chat(config.as_ref().ok()));
    lines.extend(extension());
    lines.extend(notifications());
    let rows: Vec<Vec<String>> = lines
        .iter()
        .map(|l| {
            let state = match l.state {
                State::Ok => "ok",
                State::Note => "note",
                State::Problem => "problem",
            };
            vec![state.into(), l.what.into(), print::plain(&l.text)]
        })
        .collect();
    print::out(&print::columns(&rows, &[]))?;
    match lines.iter().filter(|l| l.state == State::Problem).count() {
        0 => Ok(()),
        1 => bail!("1 problem"),
        n => bail!("{n} problems"),
    }
}

/// This program, whether it is the one on `PATH`, and whether there is a newer one.
fn lurktui() -> Vec<Line> {
    let mut lines = Vec::new();
    let here = std::env::current_exe().ok();
    let found = on_path(if cfg!(windows) {
        "stream.exe"
    } else {
        "stream"
    });
    let same = |a: &Path, b: &Path| fs::canonicalize(a).ok() == fs::canonicalize(b).ok();
    let place = here
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    lines.push(
        match newest("https://api.github.com/repos/Veeti4242/lurktui/releases/latest") {
            Some(new) if newer(&new, VERSION) => line(
                State::Note,
                "lurktui",
                format!("{VERSION}, {new} is out: {RELEASES}"),
            ),
            _ => line(State::Ok, "lurktui", format!("{VERSION}  {place}")),
        },
    );
    match (found, here) {
        (None, _) => lines.push(line(
            State::Note,
            "path",
            "stream is not in a folder on PATH, so it has to be started by its full path",
        )),
        (Some(found), Some(here)) if !same(&found, &here) => lines.push(line(
            State::Note,
            "path",
            format!("`stream` starts another copy: {}", found.display()),
        )),
        _ => {}
    }
    lines
}

fn streamlink() -> Line {
    let program = system::find_program("streamlink", &["Streamlink/bin"]);
    let Some(program) = program else {
        let hint = system::install_hint("Streamlink.Streamlink", "a current streamlink");
        return line(State::Problem, "streamlink", format!("not found ({hint})"));
    };
    let version = version_of(&program, "--version");
    let place = program.display();
    let Some(version) = version else {
        return line(
            State::Problem,
            "streamlink",
            format!("does not start: {place}"),
        );
    };
    match newest("https://pypi.org/pypi/streamlink/json") {
        Some(new) if newer(&new, &version) => line(
            State::Note,
            "streamlink",
            format!("{version}, {new} is out; an old one may not work with every site  {place}"),
        ),
        _ => line(State::Ok, "streamlink", format!("{version}  {place}")),
    }
}

/// mpv, or the player that streamlink's own config names.
fn player() -> Line {
    if let Some(player) = launch::streamlink_option("player") {
        let path = PathBuf::from(&player);
        let is_mpv = path
            .file_stem()
            .is_some_and(|s| s.eq_ignore_ascii_case("mpv"));
        if !is_mpv {
            return line(
                State::Note,
                "player",
                format!("streamlink's config uses {player}; stream status and stop need mpv"),
            );
        }
        if path.is_absolute() && !path.is_file() {
            return line(
                State::Problem,
                "player",
                format!("streamlink's config names {player}, which is not there"),
            );
        }
    }
    let Some(mpv) = system::find_program("mpv", &["MPV Player", "mpv"]) else {
        let hint = system::install_hint("shinchiro.mpv", "mpv");
        return line(State::Problem, "mpv", format!("not found ({hint})"));
    };
    let version = version_of(&mpv, "--version").unwrap_or_else(|| "found".into());
    line(State::Ok, "mpv", format!("{version}  {}", mpv.display()))
}

fn twitch() -> Line {
    let login = Client::open().and_then(|mut client| client.user_login());
    match login {
        Ok(name) => line(State::Ok, "twitch", format!("logged in as {name}")),
        Err(e) if e.is::<NeedLogin>() => line(
            State::Problem,
            "twitch",
            "not logged in, so the lists are empty (run: stream login)",
        ),
        Err(e) => line(State::Problem, "twitch", format!("{e:#}")),
    }
}

fn chat(config: Option<&Config>) -> Line {
    let app = config
        .map(|c| c.chat.clone())
        .unwrap_or(ChatApp::Named(Named::Auto));
    match app {
        ChatApp::Named(Named::Browser) => line(State::Ok, "chat", "in the browser"),
        ChatApp::Named(_) => match chat::find_chatterino() {
            Some(found) => line(
                State::Ok,
                "chat",
                format!("Chatterino  {}", found.display()),
            ),
            None => line(
                State::Ok,
                "chat",
                "in the browser, as Chatterino is not installed",
            ),
        },
        ChatApp::Command(command) => {
            let program = command.first().cloned().unwrap_or_default();
            let found = Path::new(&program).is_file() || on_path(&program).is_some();
            match found || on_path(&format!("{program}.exe")).is_some() {
                true => line(State::Ok, "chat", program),
                false => line(
                    State::Problem,
                    "chat",
                    format!("{program} from config.toml is not found"),
                ),
            }
        }
    }
}

/// Whether the extension's files are from this version, and whether the
/// browser would start this copy of the program.
fn extension() -> Vec<Line> {
    let Ok(dir) = store::local_dir() else {
        return Vec::new();
    };
    let folder = dir.join("extension");
    let read =
        |path: PathBuf| -> Option<Value> { serde_json::from_slice(&fs::read(path).ok()?).ok() };
    let Some(manifest) = read(folder.join("manifest.json")) else {
        return vec![line(
            State::Note,
            "extension",
            "not set up (run: stream extension)",
        )];
    };
    let mut lines = Vec::new();
    let version = manifest["version"].as_str().unwrap_or("?").to_owned();
    let host = read(dir.join("native-host.json"));
    let host_path = host
        .as_ref()
        .and_then(|h| h["path"].as_str())
        .map(PathBuf::from);
    let here = std::env::current_exe().ok();
    let same = match (&host_path, &here) {
        (Some(a), Some(b)) => fs::canonicalize(a).ok() == fs::canonicalize(b).ok(),
        _ => false,
    };
    if version != VERSION {
        lines.push(line(
            State::Note,
            "extension",
            format!(
                "its files are from {version}; run stream extension, then reload it in the browser"
            ),
        ));
    } else if !same {
        lines.push(line(
            State::Problem,
            "extension",
            "the browser would start another copy of stream (run: stream extension)",
        ));
    } else {
        lines.push(line(
            State::Ok,
            "extension",
            format!("{version}  {}", folder.display()),
        ));
    }
    // From before lurktui had its name.
    let old = dir.with_file_name("stream").join("extension");
    if old.join("manifest.json").is_file() {
        lines.push(line(
            State::Note,
            "extension",
            format!(
                "an old copy is in {}; the browser should load the one above",
                old.display()
            ),
        ));
    }
    lines
}

/// Linux needs a program for them.
fn notifications() -> Option<Line> {
    if cfg!(windows) || on_path("notify-send").is_some() {
        return None;
    }
    Some(line(
        State::Note,
        "notify",
        "no notify-send, so no notifications (package libnotify-bin or libnotify)",
    ))
}

fn on_path(file: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(file))
        .find(|p| p.is_file())
}

/// The version a program prints, such as "streamlink 8.6.3" or "mpv v0.41.0-dev".
fn version_of(program: &Path, flag: &str) -> Option<String> {
    let output = Command::new(program)
        .arg(flag)
        .env("PYTHONUTF8", "1")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let word = text.split_whitespace().nth(1)?;
    Some(word.trim_start_matches('v').to_owned())
}

/// The newest version, from GitHub's or PyPI's answer; `None` without network.
fn newest(url: &str) -> Option<String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .into();
    let reply: Value = agent.get(url).call().ok()?.body_mut().read_json().ok()?;
    let version = reply["tag_name"]
        .as_str()
        .or(reply["info"]["version"].as_str())?;
    Some(version.trim_start_matches('v').to_owned())
}

/// Whether `a` is a later version than `b`. Builds like "0.41.0-dev" count by
/// their numbers.
fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> {
        v.split(['.', '-', '+'])
            .map_while(|p| p.parse().ok())
            .collect()
    };
    parts(a) > parts(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(newer("0.5.0", "0.4.0"));
        assert!(newer("8.10.0", "8.9.1"));
        assert!(!newer("8.6.3", "8.6.3"));
        assert!(!newer("0.41.0", "0.41.0-dev"));
        assert!(!newer("1.0", "1.0.1"));
    }
}
