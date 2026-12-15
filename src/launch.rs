//! Starts streamlink in the background and follows its log to tell whether
//! the stream is opening, playing or failed.

use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, anyhow};

use crate::{
    player,
    store::{self, Playback},
    system,
    target::Target,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Not playing yet, with streamlink's latest message.
    Opening(String),
    Playing,
    /// The user closed the player.
    Closed,
    /// The stream ended by itself.
    Ended,
    Failed(String),
}

pub struct Launch {
    pub target: Target,
    child: Child,
    pub log: PathBuf,
    /// Name of the player's control pipe.
    pub pipe: String,
}

impl Launch {
    /// `playback` has the config's values filled in already.
    pub fn start(target: &Target, playback: &Playback) -> Result<Self> {
        let dir = store::local_dir()?.join("logs");
        fs::create_dir_all(&dir)?;
        remove_old_logs(&dir);
        let name: String = target
            .label
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
        let log = dir.join(format!("{name}-{stamp}.log"));
        let mut out = File::create(&log)?;
        let mut args = vec!["--loglevel".to_owned(), "info".to_owned()];
        if playback.low_latency == Some(false)
            && let Some(config) = config_without_low_latency()?
        {
            args.extend(["--config".to_owned(), config]);
        }
        let pipe = player::pipe_name(&target.label, stamp);
        args.extend(player_args(&pipe)?);
        args.extend(playback_args(playback, &target.url));
        writeln!(out, "$ streamlink {}", args.join(" "))?;

        let streamlink = system::find_program("streamlink", &["Streamlink/bin"]);
        let mut cmd = Command::new(streamlink.unwrap_or("streamlink".into()));
        cmd.args(&args)
            // Titles can hold any character; without this Python may fail to log them.
            .env("PYTHONUTF8", "1")
            .stdin(Stdio::null())
            .stderr(out.try_clone()?)
            .stdout(out);
        let child = system::detach(&mut cmd)
            .spawn()
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => anyhow!(
                    "streamlink was not found ({})",
                    system::install_hint("Streamlink.Streamlink", "streamlink")
                ),
                _ => anyhow!(e).context("cannot start streamlink"),
            })?;
        Ok(Self {
            target: target.clone(),
            child,
            log,
            pipe,
        })
    }

    pub fn status(&mut self) -> Status {
        // Check for the exit first, so the log read after it is complete.
        let exited = !matches!(self.child.try_wait(), Ok(None));
        let log = fs::read(&self.log).unwrap_or_default();
        read_status(&String::from_utf8_lossy(&log), exited)
    }

    /// Stops streamlink and the player.
    pub fn close(&mut self) -> Result<()> {
        if let Ok(None) = self.child.try_wait() {
            system::stop_all(&self.child);
        }
        // On Linux streamlink is asked to stop and may have a pipe to remove.
        for _ in 0..20 {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(50));
        }
        if let Ok(None) = self.child.try_wait() {
            self.child.kill().context("cannot stop streamlink")?;
        }
        Ok(())
    }
}

/// Makes streamlink use mpv, unless its own config names a player, and gives
/// mpv its control pipe.
fn player_args(pipe: &str) -> Result<Vec<String>> {
    let config = streamlink_config().and_then(|path| fs::read_to_string(path).ok());
    let config = config.unwrap_or_default();
    // streamlink uses the last one too.
    let option = |name: &str| config.lines().rev().find_map(|l| option_value(l, name));
    let mut args = Vec::new();
    let player = match option("player") {
        Some(player) => PathBuf::from(player),
        None => {
            let mpv = system::find_program("mpv", &["MPV Player", "mpv"]).with_context(|| {
                let hint = system::install_hint("shinchiro.mpv", "mpv");
                format!("mpv was not found ({hint})")
            })?;
            args.extend(["--player".into(), mpv.to_string_lossy().into_owned()]);
            mpv
        }
    };
    if let Some(all) = with_pipe(
        &player,
        option("player-args").unwrap_or_default(),
        &system::pipe_argument(pipe),
    ) {
        // One argument, as the value starts with dashes itself.
        args.push(format!("--player-args={all}"));
    }
    // mpv 0.40 and 0.41 lose their standard input on Linux while they look for
    // a graphics driver and there is none, as in virtual machines.
    let other_way = ["player-continuous-http", "player-external-http"];
    if cfg!(unix) && is_mpv(&player) && !other_way.iter().any(|o| option(o).is_some()) {
        args.push("--player-fifo".into());
    }
    Ok(args)
}

/// The user's own player arguments and the control pipe; `None` if the player
/// is not mpv or has a control pipe already.
fn with_pipe(player: &Path, own: &str, pipe: &str) -> Option<String> {
    (is_mpv(player) && !own.contains("input-ipc-server")).then(|| {
        format!("--input-ipc-server={pipe} {own}")
            .trim_end()
            .to_owned()
    })
}

fn is_mpv(player: &Path) -> bool {
    let name = player.file_stem().unwrap_or_default();
    name.eq_ignore_ascii_case("mpv")
}

fn playback_args(playback: &Playback, url: &str) -> Vec<String> {
    let mut args = Vec::new();
    if playback.low_latency == Some(true) {
        args.push("--twitch-low-latency".to_owned());
    }
    if let Some(edge) = playback.live_edge {
        args.extend(["--hls-live-edge".to_owned(), edge.to_string()]);
    }
    let quality = playback.quality.as_deref().unwrap_or("best");
    // "720p" means at most 720p, as the exact names differ between streams.
    let height = quality
        .strip_suffix('p')
        .filter(|h| h.parse::<u16>().is_ok());
    let quality = match height {
        Some(height) => {
            let mut above = format!(">{height}p60");
            // There, this compares only with other 60 fps qualities. Elsewhere
            // the second one would rule out the height itself at 60 fps.
            if url.starts_with("https://www.youtube.com/") {
                above.push_str(&format!(",>{height}p"));
            }
            args.extend(["--stream-sorting-excludes".to_owned(), above]);
            // The second one is for streams that only have higher qualities.
            "best,worst-unfiltered"
        }
        None => quality,
    };
    args.extend([url.to_owned(), quality.to_owned()]);
    args
}

/// Low latency and live edge as set in streamlink's own config.
pub fn streamlink_defaults() -> (bool, u8) {
    let text = streamlink_config()
        .and_then(|path| fs::read_to_string(path).ok())
        .unwrap_or_default();
    let option = |name: &str| text.lines().find_map(|l| option_value(l, name));
    let edge = option("hls-live-edge").and_then(|v| v.parse().ok());
    (option(LOW_LATENCY).is_some(), edge.unwrap_or(3))
}

const LOW_LATENCY: &str = "twitch-low-latency";

/// The value of a `name=value` or `name` line of streamlink's config.
fn option_value<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let rest = line.trim().trim_start_matches('-').strip_prefix(name)?;
    let value = rest.trim_start();
    match value.strip_prefix('=') {
        Some(value) => Some(value.trim()),
        None => (value.is_empty() || value.len() < rest.len()).then_some(value),
    }
}

/// An option of streamlink's config; the last one counts, as in streamlink.
pub fn streamlink_option(name: &str) -> Option<String> {
    let text = streamlink_config().and_then(|path| fs::read_to_string(path).ok())?;
    let found = text.lines().rev().find_map(|l| option_value(l, name));
    found.map(str::to_owned)
}

pub fn streamlink_config() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("streamlink").join("config"))
}

/// streamlink has no option to turn low latency off again, so if its config
/// turns it on, it gets a copy of the config without that line.
fn config_without_low_latency() -> Result<Option<String>> {
    let Some(text) = streamlink_config().and_then(|path| fs::read_to_string(path).ok()) else {
        return Ok(None);
    };
    let kept: Vec<&str> = text
        .lines()
        .filter(|l| option_value(l, LOW_LATENCY).is_none())
        .collect();
    if kept.len() == text.lines().count() {
        return Ok(None);
    }
    let copy = store::local_dir()?.join("streamlink-config");
    fs::write(&copy, kept.join("\n")).context("cannot write streamlink-config")?;
    Ok(Some(copy.to_string_lossy().into_owned()))
}

/// The last lines of a log, for showing to the user.
pub fn log_tail(log: &Path, lines: usize) -> Vec<String> {
    let text = fs::read(log).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..]
        .iter()
        .map(|l| (*l).to_owned())
        .collect()
}

fn read_status(log: &str, exited: bool) -> Status {
    let playing = log.lines().any(|l| l.contains("[info] Starting player: "));
    let error = log.lines().rev().find_map(|l| l.strip_prefix("error: "));
    match (playing, exited) {
        (true, false) => Status::Playing,
        (true, true) => match error {
            Some(e) if e.starts_with("Failed to start player") => Status::Failed(e.into()),
            _ if log.contains("[info] Player closed") => Status::Closed,
            _ => Status::Ended,
        },
        (false, true) => Status::Failed(match error {
            Some(e) if e.starts_with("No playable streams found") => "offline".into(),
            Some(e) => e.into(),
            None => last_message(log)
                .unwrap_or("streamlink stopped without a message")
                .into(),
        }),
        (false, false) => {
            Status::Opening(last_message(log).unwrap_or("starting streamlink").into())
        }
    }
}

/// The last log line without its `[cli][info] ` prefix. Leaves out the command
/// line, and errors: those are reported once streamlink has exited.
fn last_message(log: &str) -> Option<&str> {
    let line = log
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("error: ") && !l.starts_with("$ "))?;
    Some(match line.split_once("] ") {
        Some((prefix, rest)) if prefix.starts_with('[') => rest,
        _ => line,
    })
}

fn remove_old_logs(dir: &Path) {
    const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|age| age > KEEP));
        if old && entry.path().extension().is_some_and(|e| e == "log") {
            // A log still held open by a running stream cannot be removed; that is fine.
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOUND: &str =
        "[cli][info] Found matching plugin twitch for URL https://www.twitch.tv/x\n";

    #[test]
    fn follows_the_log() {
        assert_eq!(
            read_status("$ streamlink x best\n", false),
            Status::Opening("starting streamlink".into())
        );
        let ads = format!("{FOUND}[plugins.twitch][info] Waiting for pre-roll ads to finish\n");
        assert_eq!(
            read_status(&ads, false),
            Status::Opening("Waiting for pre-roll ads to finish".into())
        );
        let playing = format!("{FOUND}[cli][info] Starting player: C:\\mpv.exe\n");
        assert_eq!(read_status(&playing, false), Status::Playing);
        assert_eq!(
            read_status(&format!("{playing}[cli][info] Player closed\n"), true),
            Status::Closed
        );
        let ended = format!("{playing}[cli][info] Stream ended\n");
        assert_eq!(read_status(&ended, true), Status::Ended);
    }

    #[test]
    fn builds_arguments() {
        let args = |quality: &str, low_latency, live_edge| {
            let playback = Playback {
                quality: Some(quality.into()),
                low_latency,
                live_edge,
            };
            playback_args(&playback, "URL").join(" ")
        };
        assert_eq!(args("best", None, None), "URL best");
        assert_eq!(args("720p60,best", Some(false), None), "URL 720p60,best");
        let playback = Playback {
            quality: Some("720p".into()),
            ..Playback::default()
        };
        let youtube = playback_args(&playback, "https://www.youtube.com/@x/live");
        assert_eq!(youtube[1], ">720p60,>720p");
        assert_eq!(
            args("480p", Some(true), Some(1)),
            "--twitch-low-latency --hls-live-edge 1 \
             --stream-sorting-excludes >480p60 URL best,worst-unfiltered"
        );
    }

    #[test]
    fn adds_the_control_pipe() {
        let args = |player: &str, own: &str| with_pipe(Path::new(player), own, "PIPE");
        let all = "--input-ipc-server=PIPE --mute --x={playerinput}";
        let own = "--mute --x={playerinput}";
        assert_eq!(args("C:/My Programs/MPV.exe", own).unwrap(), all);
        assert_eq!(args("mpv", "").unwrap(), "--input-ipc-server=PIPE");
        assert_eq!(args("mpv", "--input-ipc-server=mine"), None);
        assert_eq!(args("C:/vlc.exe", ""), None);
    }

    #[test]
    fn reads_streamlink_options() {
        assert_eq!(option_value("twitch-low-latency", LOW_LATENCY), Some(""));
        assert_eq!(
            option_value(" hls-live-edge = 4 ", "hls-live-edge"),
            Some("4")
        );
        assert_eq!(option_value("# twitch-low-latency", LOW_LATENCY), None);
        assert_eq!(option_value("hls-live-edge-x=4", "hls-live-edge"), None);
        assert_eq!(option_value("player-args=--mute", "player"), None);
    }

    #[test]
    fn reports_failures() {
        let offline = format!("{FOUND}error: No playable streams found on this URL: https://x\n");
        assert_eq!(
            read_status(&offline, true),
            Status::Failed("offline".into())
        );
        let Status::Opening(step) = read_status(&offline, false) else {
            panic!("still running")
        };
        assert!(step.starts_with("Found"), "{step}");
        let other = format!("{FOUND}error: Unable to open URL\n");
        assert_eq!(
            read_status(&other, true),
            Status::Failed("Unable to open URL".into())
        );
        let player =
            "[cli][info] Starting player: mpv\nerror: Failed to start player: mpv (gone)\n";
        assert!(matches!(read_status(player, true), Status::Failed(_)));
    }
}
